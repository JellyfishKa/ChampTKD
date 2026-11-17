//! From the reader thread to the consumer. The thread never waits on the consumer.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use champ_bout::{tul_stage, BoutState, ClockTime, DeviceEvent, DeviceRaw, LinkEvent, Mode};

use crate::link::{LineClock, SystemLineClock};

pub const QUEUE_CAPACITY: usize = 4096;
/// The latency histogram has one bin per millisecond up to this; slower ones count in the last.
const LATENCY_BINS: usize = 5_000;

/// How long events waited between the read that completed their frame and `pop`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LatencyStats {
    pub samples: u64,
    pub p50_ms: u32,
    pub p99_ms: u32,
    pub max_ms: u32,
}

/// Fixed histogram in 1 ms bins up to 5 s, so that taking a sample never allocates.
#[derive(Debug)]
struct Latency {
    bins: Vec<u64>,
    samples: u64,
    max_ms: u32,
}

impl Latency {
    fn new() -> Latency {
        Latency {
            bins: vec![0; LATENCY_BINS + 1],
            samples: 0,
            max_ms: 0,
        }
    }

    fn record(&mut self, waited: std::time::Duration) {
        let ms = u32::try_from(waited.as_millis()).unwrap_or(u32::MAX);
        self.bins[(ms as usize).min(LATENCY_BINS)] += 1;
        self.samples += 1;
        self.max_ms = self.max_ms.max(ms);
    }

    /// The smallest bin that holds at least `percent` of the samples.
    fn percentile(&self, percent: u64) -> u32 {
        let wanted = (self.samples * percent).div_ceil(100).max(1);
        let mut seen = 0;
        for (ms, count) in self.bins.iter().enumerate() {
            seen += count;
            if seen >= wanted {
                return ms as u32;
            }
        }
        0
    }

    fn stats(&self) -> LatencyStats {
        if self.samples == 0 {
            return LatencyStats::default();
        }
        LatencyStats {
            samples: self.samples,
            p50_ms: self.percentile(50),
            p99_ms: self.percentile(99),
            max_ms: self.max_ms,
        }
    }
}

/// The line clock's millisecond of the read; `None`: made by the queue itself (a drop notice), not
/// by a frame.
type Entry = (Option<u64>, DeviceEvent);

#[derive(Debug)]
struct Inner {
    events: VecDeque<Entry>,
    /// Dropped and not yet said so in the queue.
    dropped: u32,
    latency: Latency,
}

#[derive(Debug)]
pub struct EventQueue {
    capacity: usize,
    inner: Mutex<Inner>,
    clock: Arc<dyn LineClock>,
}

impl EventQueue {
    /// On the system clock.
    pub fn new(capacity: usize) -> EventQueue {
        EventQueue::with_clock(capacity, Arc::new(SystemLineClock::new()))
    }

    /// Latency is read on `clock`, the reader's own.
    pub fn with_clock(capacity: usize, clock: Arc<dyn LineClock>) -> EventQueue {
        EventQueue {
            clock,
            capacity,
            inner: Mutex::new(Inner {
                events: VecDeque::new(),
                dropped: 0,
                latency: Latency::new(),
            }),
        }
    }

    /// Never blocks. When full: drops the oldest `State` a later one holds (`is_droppable_state`);
    /// failing that the oldest `Raw`; `Link` and `Sound` stay, even past the capacity, and so does a
    /// `State` when no other is left to drop: the newest board is never lost, and it is the one the
    /// next state replaces. Frames are totals, so a later state holds what an earlier one said. The
    /// next push after a drop adds `Raw(EventsDropped { count })`.
    pub fn push(&self, event: DeviceEvent) {
        self.push_read_at(event, self.clock.now_ms());
    }

    /// As `push`; `read_at_ms` is when the read that completed the event's frame returned, on the
    /// queue's clock.
    pub fn push_read_at(&self, event: DeviceEvent, read_at_ms: u64) {
        let mut inner = self.lock();
        inner.report_dropped(self.capacity);
        let keeps_its_place = matches!(
            event,
            DeviceEvent::Link(_) | DeviceEvent::Sound(_) | DeviceEvent::State(_)
        );
        if inner.make_room(self.capacity) || keeps_its_place {
            inner.events.push_back((Some(read_at_ms), event));
        } else {
            inner.dropped = inner.dropped.saturating_add(1);
        }
    }

    pub fn pop(&self) -> Option<DeviceEvent> {
        let now_ms = self.clock.now_ms();
        let mut inner = self.lock();
        if let Some((read_at, event)) = inner.events.pop_front() {
            if let Some(read_at) = read_at {
                inner
                    .latency
                    .record(Duration::from_millis(now_ms.saturating_sub(read_at)));
            }
            return Some(event);
        }
        let count = std::mem::take(&mut inner.dropped);
        (count > 0).then_some(DeviceEvent::Raw(DeviceRaw::EventsDropped { count }))
    }

    pub fn latency(&self) -> LatencyStats {
        self.lock().latency.stats()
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
            .or_else(|| self.events.iter().position(|(_, e)| is_droppable_raw(e)));
        let Some(at) = oldest else {
            return false;
        };
        self.events.remove(at);
        self.dropped = self.dropped.saturating_add(1);
        true
    }

    /// A `State`, unless no later state holds what it says:
    /// - the last board before a `Restarted`, which the journal's `state_before_restart` takes
    ///   over from;
    /// - the last board of a tul stage, whose cards `rules::staged_attempts` reads;
    /// - the traditional all-zero board at 0:00, through which `rules::ends_a_run` reads a stop
    ///   (05-trad 250.602).
    fn is_droppable_state(&self, at: usize) -> bool {
        let DeviceEvent::State(state) = &self.events[at].1 else {
            return false;
        };
        if state.mode == Mode::TraditionalSparring
            && state.timer == ClockTime::ZERO
            && state.red.points == [0; 5]
            && state.blue.points == [0; 5]
        {
            return false;
        }
        let next = self.events.iter().skip(at + 1).map(|(_, e)| e).find(|e| {
            matches!(
                e,
                DeviceEvent::State(_) | DeviceEvent::Link(LinkEvent::Restarted)
            )
        });
        match next {
            Some(DeviceEvent::Link(LinkEvent::Restarted)) => false,
            Some(DeviceEvent::State(next)) if matches!(state.mode, Mode::Tul | Mode::TeamTul) => {
                let stage = |s: &BoutState| (s.mode, s.round, tul_stage(s.timer));
                stage(state) == stage(next)
            }
            _ => true,
        }
    }

    /// Adds to a notice still in the queue, so that notices never crowd out events or each other.
    fn report_dropped(&mut self, capacity: usize) {
        if self.dropped == 0 {
            return;
        }
        let waiting = self.events.iter_mut().find_map(|(_, e)| match e {
            DeviceEvent::Raw(DeviceRaw::EventsDropped { count }) => Some(count),
            _ => None,
        });
        if let Some(count) = waiting {
            *count = count.saturating_add(std::mem::take(&mut self.dropped));
        } else if self.make_room(capacity) {
            let count = std::mem::take(&mut self.dropped);
            let notice = DeviceEvent::Raw(DeviceRaw::EventsDropped { count });
            self.events.push_back((None, notice));
        }
    }
}

fn is_droppable_raw(event: &DeviceEvent) -> bool {
    matches!(event, DeviceEvent::Raw(raw) if !matches!(raw, DeviceRaw::EventsDropped { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_bout::SoundCue;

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

    fn board(mode: Mode, seconds: u8, cards: u8) -> DeviceEvent {
        let mut s = BoutState::blank(mode);
        s.timer.seconds = seconds;
        s.round = 1;
        s.red.points = [cards; 5];
        s.blue.points = [cards; 5];
        DeviceEvent::State(s)
    }

    #[test]
    fn the_last_board_of_a_tul_stage_is_never_dropped() {
        // `rules::staged_attempts` reads each stage's cards from its last board.
        let q = EventQueue::new(4);
        q.push(board(Mode::Tul, 1, 100));
        q.push(board(Mode::Tul, 1, 97));
        for cards in 90..100 {
            q.push(board(Mode::Tul, 2, cards));
        }
        let all = drain(&q);
        assert!(all.contains(&board(Mode::Tul, 1, 97)), "{all:?}");
        assert!(!all.contains(&board(Mode::Tul, 1, 100)));
        assert!(
            all.contains(&board(Mode::Tul, 2, 99)),
            "the newest stays too"
        );
    }

    #[test]
    fn the_traditional_zero_board_is_never_dropped() {
        // `rules::ends_a_run` reads a stop through the all-zero board at 0:00 (05-trad 250.602).
        let q = EventQueue::new(4);
        q.push(board(Mode::TraditionalSparring, 65, 98));
        q.push(board(Mode::TraditionalSparring, 0, 0));
        for _ in 0..10 {
            q.push(board(Mode::TraditionalSparring, 0, 98));
        }
        let all = drain(&q);
        let zero = board(Mode::TraditionalSparring, 0, 0);
        assert!(all.contains(&zero), "{all:?}");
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

    #[test]
    fn latency_is_read_from_the_stamp_to_the_pop() {
        let clock = Arc::new(crate::link::ManualLineClock::default());
        let q = EventQueue::with_clock(8, clock.clone());
        assert_eq!(q.latency(), LatencyStats::default());
        clock.set_ms(100);
        q.push_read_at(state(1), 60);
        q.push(state(2));
        assert_eq!(q.latency().samples, 0, "nothing waits until it is popped");
        drain(&q);
        let l = q.latency();
        assert_eq!(l.samples, 2);
        assert!((40..1000).contains(&l.max_ms), "{l:?}");
        assert!(l.p50_ms < 40, "the fresh one is the median: {l:?}");
        assert_eq!(l.p99_ms, l.max_ms);
    }

    #[test]
    fn drop_notices_are_no_latency_sample() {
        let q = EventQueue::new(2);
        for second in 0..10 {
            q.push(state(second));
        }
        let all = drain(&q);
        assert!(dropped_count(&all) > 0);
        let states = all
            .iter()
            .filter(|e| matches!(e, DeviceEvent::State(_)))
            .count();
        assert_eq!(q.latency().samples, states as u64, "the notice is not one");
    }

    #[test]
    fn the_histogram_puts_percentiles_in_their_bins() {
        let mut h = Latency::new();
        for ms in 1..=100 {
            h.record(std::time::Duration::from_millis(ms));
        }
        h.record(std::time::Duration::from_secs(60));
        let l = h.stats();
        assert_eq!(l.samples, 101);
        assert_eq!(l.p50_ms, 51);
        assert_eq!(l.p99_ms, 100);
        assert_eq!(
            l.max_ms, 60_000,
            "the exact maximum, though it is binned at 5 s"
        );
    }
}
