//! From the reader thread to the consumer. The thread never waits on the consumer.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use champ_bout::{DeviceEvent, DeviceRaw, LinkEvent};

pub const QUEUE_CAPACITY: usize = 4096;

#[derive(Debug, Default)]
struct Inner {
    events: VecDeque<DeviceEvent>,
    /// Dropped and not yet said so in the queue.
    dropped: u32,
}

#[derive(Debug)]
pub struct EventQueue {
    capacity: usize,
    inner: Mutex<Inner>,
}

impl EventQueue {
    pub fn new(capacity: usize) -> EventQueue {
        EventQueue {
            capacity,
            inner: Mutex::default(),
        }
    }

    /// Never blocks. When full: drops the oldest `State`; failing that the oldest `Raw`; `Link` and
    /// `Sound` stay, even past the capacity, and so does a `State` when no other is left to drop: the
    /// newest board is never lost, and it is the one the next state replaces. Frames are totals, so a
    /// later state holds what an earlier one said. The next push after a drop adds
    /// `Raw(EventsDropped { count })`.
    pub fn push(&self, event: DeviceEvent) {
        let mut inner = self.lock();
        inner.report_dropped(self.capacity);
        let keeps_its_place = matches!(
            event,
            DeviceEvent::Link(_) | DeviceEvent::Sound(_) | DeviceEvent::State(_)
        );
        if inner.make_room(self.capacity) || keeps_its_place {
            inner.events.push_back(event);
        } else {
            inner.dropped = inner.dropped.saturating_add(1);
        }
    }

    pub fn pop(&self) -> Option<DeviceEvent> {
        let mut inner = self.lock();
        inner.events.pop_front().or_else(|| {
            let count = std::mem::take(&mut inner.dropped);
            (count > 0).then_some(DeviceEvent::Raw(DeviceRaw::EventsDropped { count }))
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Inner {
    /// Whether there is a free place, after dropping what may be dropped.
    fn make_room(&mut self, capacity: usize) -> bool {
        if self.events.len() < capacity {
            return true;
        }
        let oldest = (0..self.events.len())
            .find(|at| self.is_droppable_state(*at))
            .or_else(|| self.events.iter().position(is_droppable_raw));
        let Some(at) = oldest else {
            return false;
        };
        self.events.remove(at);
        self.dropped = self.dropped.saturating_add(1);
        true
    }

    /// A `State`, unless it is the last board before a `Restarted`: that one is what the journal's
    /// `state_before_restart` takes over from, and no later state holds it.
    fn is_droppable_state(&self, at: usize) -> bool {
        if !matches!(self.events[at], DeviceEvent::State(_)) {
            return false;
        }
        let next = self.events.iter().skip(at + 1).find(|e| {
            matches!(
                e,
                DeviceEvent::State(_) | DeviceEvent::Link(LinkEvent::Restarted)
            )
        });
        !matches!(next, Some(DeviceEvent::Link(LinkEvent::Restarted)))
    }

    /// Adds to a notice still in the queue, so that notices never crowd out events or each other.
    fn report_dropped(&mut self, capacity: usize) {
        if self.dropped == 0 {
            return;
        }
        let waiting = self.events.iter_mut().find_map(|e| match e {
            DeviceEvent::Raw(DeviceRaw::EventsDropped { count }) => Some(count),
            _ => None,
        });
        if let Some(count) = waiting {
            *count = count.saturating_add(std::mem::take(&mut self.dropped));
        } else if self.make_room(capacity) {
            let count = std::mem::take(&mut self.dropped);
            let notice = DeviceEvent::Raw(DeviceRaw::EventsDropped { count });
            self.events.push_back(notice);
        }
    }
}

fn is_droppable_raw(event: &DeviceEvent) -> bool {
    matches!(event, DeviceEvent::Raw(raw) if !matches!(raw, DeviceRaw::EventsDropped { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_bout::{BoutState, LinkEvent, Mode, SoundCue};

    fn state(second: u8) -> DeviceEvent {
        let mut s = BoutState::blank(Mode::Sparring);
        s.timer.seconds = second;
        DeviceEvent::State(s)
    }

    fn drain(q: &EventQueue) -> Vec<DeviceEvent> {
        std::iter::from_fn(|| q.pop()).collect()
    }

    fn dropped_count(events: &[DeviceEvent]) -> u32 {
        events
            .iter()
            .map(|e| match e {
                DeviceEvent::Raw(DeviceRaw::EventsDropped { count }) => *count,
                _ => 0,
            })
            .sum()
    }

    #[test]
    fn overflow_drops_oldest_states_only() {
        let q = EventQueue::new(4);
        q.push(DeviceEvent::Link(LinkEvent::Lost));
        q.push(DeviceEvent::Sound(SoundCue::Stop));
        for second in 0..10 {
            let mut s = BoutState::blank(Mode::Sparring);
            s.timer.seconds = second;
            q.push(DeviceEvent::State(s));
        }
        let all: Vec<_> = std::iter::from_fn(|| q.pop()).collect();
        assert!(all.contains(&DeviceEvent::Link(LinkEvent::Lost)));
        assert!(all.contains(&DeviceEvent::Sound(SoundCue::Stop)));
        assert!(matches!(
            all.iter().find_map(|e| match e {
                DeviceEvent::State(s) => Some(s.timer.seconds),
                _ => None,
            }),
            Some(s) if s >= 7
        ));
        assert!(all.iter().any(
            |e| matches!(e, DeviceEvent::Raw(DeviceRaw::EventsDropped { count }) if *count > 0)
        ));
    }

    #[test]
    fn fifo_when_not_full() {
        let q = EventQueue::new(4);
        for second in [1, 2, 3] {
            q.push(state(second));
        }
        assert_eq!(drain(&q), vec![state(1), state(2), state(3)]);
        assert_eq!(q.pop(), None);
    }

    #[test]
    fn every_dropped_event_is_counted_even_with_no_push_after_it() {
        let q = EventQueue::new(4);
        for second in 0..100 {
            q.push(state(second));
        }
        let all = drain(&q);
        let kept = all
            .iter()
            .filter(|e| matches!(e, DeviceEvent::State(_)))
            .count();
        assert_eq!(kept as u32 + dropped_count(&all), 100);
        assert!(all.contains(&state(99)), "the newest stays");
    }

    #[test]
    fn raw_goes_when_no_state_is_left_and_the_count_survives() {
        let q = EventQueue::new(3);
        let raw = |hex: &str| DeviceEvent::Raw(DeviceRaw::Unknown { hex: hex.into() });
        q.push(DeviceEvent::Sound(SoundCue::Stop));
        for hex in ["01", "02", "03", "04", "05", "06"] {
            q.push(raw(hex));
        }
        let all = drain(&q);
        assert!(!all.contains(&raw("01")), "{all:?}");
        assert!(all.contains(&raw("06")), "{all:?}");
        assert!(all.contains(&DeviceEvent::Sound(SoundCue::Stop)));
        let kept = all
            .iter()
            .filter(|e| matches!(e, DeviceEvent::Raw(DeviceRaw::Unknown { .. })))
            .count();
        assert_eq!(kept as u32 + dropped_count(&all), 6);
    }

    #[test]
    fn link_and_sound_are_never_dropped() {
        let q = EventQueue::new(2);
        for _ in 0..10 {
            q.push(DeviceEvent::Link(LinkEvent::Lost));
            q.push(DeviceEvent::Sound(SoundCue::Stop));
            q.push(state(1));
        }
        let all = drain(&q);
        let count = |wanted: &DeviceEvent| all.iter().filter(|e| *e == wanted).count();
        assert_eq!(count(&DeviceEvent::Link(LinkEvent::Lost)), 10);
        assert_eq!(count(&DeviceEvent::Sound(SoundCue::Stop)), 10);
        assert_eq!(count(&state(1)), 1, "the newest state stays");
        assert_eq!(dropped_count(&all), 9, "every other state, counted");
    }

    #[test]
    fn the_last_board_before_a_restart_is_never_dropped() {
        let q = EventQueue::new(4);
        q.push(state(40));
        q.push(state(41));
        q.push(DeviceEvent::Link(LinkEvent::Restarted));
        for second in 0..10 {
            q.push(state(second));
        }
        let all = drain(&q);
        let restart = all
            .iter()
            .position(|e| *e == DeviceEvent::Link(LinkEvent::Restarted))
            .unwrap();
        assert_eq!(all[restart - 1], state(41), "{all:?}");
        assert!(!all.contains(&state(40)));
        assert!(all.contains(&state(9)), "the newest stays too");
    }

    #[test]
    fn a_queue_full_of_links_and_sounds_keeps_the_newest_state() {
        let q = EventQueue::new(2);
        q.push(DeviceEvent::Link(LinkEvent::Lost));
        q.push(DeviceEvent::Sound(SoundCue::Stop));
        for second in 0..5 {
            q.push(state(second));
        }
        let all = drain(&q);
        let states: Vec<_> = all
            .iter()
            .filter(|e| matches!(e, DeviceEvent::State(_)))
            .collect();
        assert_eq!(states, vec![&state(4)], "{all:?}");
        assert_eq!(dropped_count(&all), 4);
    }
}
