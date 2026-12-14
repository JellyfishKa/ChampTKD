//! The reader thread: finds the device among the FTDI ports, reads it, says when the link comes and
//! goes. Spec 6.2. Everything the device says goes through `Parser` and `Tracker`.

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use champ_bout::{DeviceEvent, DeviceInfo, DeviceKind, DeviceRaw, LinkEvent, SoundCue};

use crate::frame::StateFrame;
use crate::parser::{Frame, Parser};
use crate::queue::EventQueue;
use crate::tracker::Tracker;
use crate::tx::{port_label, write_logged, PendingSetup, SetupStatus};

pub const FTDI_USB_IDS: [(u16, u16); 5] = [
    (0x0403, 0x6001),
    (0x0403, 0x6010),
    (0x0403, 0x6011),
    (0x0403, 0x6014),
    (0x0403, 0x6015),
];
/// Between tries to open the ports; the last repeats.
pub const BACKOFF_MS: [u64; 4] = [250, 500, 1_000, 2_000];
pub const READ_TIMEOUT_MS: u64 = 20;
/// While a timer runs frames come twice a second (03-sparring-2). No frame for this long is a lost link.
pub const SILENCE_LOST_MS: u64 = 3_000;
/// Longer than any pause inside a send in the recordings, which is what a test holds it to, and far
/// shorter than the half second between sends. Bytes the parser still holds after this are no frame.
pub const LINE_QUIET_MS: u64 = 250;

/// Listen across two half-second running ticks and the once-per-second
/// pause request before treating a manually selected panel as entirely quiet.
const MANUAL_SILENCE_MS: u64 = 1_250;

const READ_BUFFER: usize = 1024;
pub(crate) const DEVICE_NAME: &str = "Рачок";

/// The reader's time, in milliseconds from its start: every timer of the line reads it (the
/// tracker's windows, silence, the open backoff, latency). The system clock outside tests; a
/// replay of a recording sets it to each packet's recorded time.
pub trait LineClock: Send + Sync + std::fmt::Debug {
    fn now_ms(&self) -> u64;
}

/// Wall time since it was made.
#[derive(Debug)]
pub struct SystemLineClock {
    began: Instant,
}

impl SystemLineClock {
    pub fn new() -> SystemLineClock {
        SystemLineClock {
            began: Instant::now(),
        }
    }
}

impl Default for SystemLineClock {
    fn default() -> SystemLineClock {
        SystemLineClock::new()
    }
}

impl LineClock for SystemLineClock {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.began.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

/// A clock moved by hand: for replays of recordings and for tests.
#[derive(Debug, Default)]
pub struct ManualLineClock {
    ms: AtomicU64,
}

impl ManualLineClock {
    pub fn set_ms(&self, ms: u64) {
        self.ms.store(ms, Ordering::SeqCst);
    }
}

impl LineClock for ManualLineClock {
    fn now_ms(&self) -> u64 {
        self.ms.load(Ordering::SeqCst)
    }
}

pub trait Port: Send {
    /// `Ok(0)` or `TimedOut`: nothing yet. Any other error: the port is gone.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize>;
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()>;
}

pub trait Ports: Send {
    /// FTDI VID:PID only.
    fn candidates(&self) -> Vec<String>;
    fn open(&self, name: &str) -> io::Result<Box<dyn Port>>;
    /// Only a deliberate operator selection can authorize a silent port.
    fn selected(&self) -> Option<String> {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkStatus {
    Searching,
    PortOpenSilent { port: String },
    Connected { port: String },
}

/// Says when silence means a lost link. `Tracker::expects_traffic` cannot be asked at the moment of
/// silence: `Tracker::tick` reads a stopped blink as a stopped timer after `BLINK_WINDOW_MS`, so past
/// that it is false on any silence. What counts is whether traffic was due when the last frame came.
/// A real stop goes on with `B2 B3` about once a second, and that frame clears the promise. The
/// recordings hold this to one `Lost`, at the power cycle in 04-tul-2.
#[derive(Debug, Clone, Copy)]
pub struct SilenceWatch {
    last_frame_ms: u64,
    traffic_due: bool,
}

impl SilenceWatch {
    /// A state resumed from the journal promises traffic until a frame says otherwise.
    pub fn new(now_ms: u64, tracker: &Tracker) -> SilenceWatch {
        SilenceWatch {
            last_frame_ms: now_ms,
            traffic_due: tracker.expects_traffic(),
        }
    }

    /// Any frame but `Frame::Unknown`: noise is no sign of the device.
    pub fn on_frame(&mut self, now_ms: u64, tracker: &Tracker) {
        *self = SilenceWatch::new(now_ms, tracker);
    }

    pub fn is_silent(&self, now_ms: u64) -> bool {
        self.traffic_due && now_ms.saturating_sub(self.last_frame_ms) >= SILENCE_LOST_MS
    }
}

/// What the device object and the thread both touch. The lock is held for short steps only, never
/// across a read or a write, so `command` and `link_status` do not wait on the line.
#[derive(Debug)]
pub(crate) struct Shared {
    pub(crate) tracker: Tracker,
    pub(crate) status: LinkStatus,
    pub(crate) setup: Option<PendingSetup>,
    pub(crate) setup_status: SetupStatus,
    /// Kept with the command status, even when a failed write retires its bytes.
    pub(crate) setup_category: Option<crate::PanelCategory>,
    /// A `B2` accepted by `command`, only while `DEVICE_APPLIES_RESTORE` holds.
    pub(crate) restore: Option<PendingRestore>,
}

/// A restore frame on its way: written once while nothing runs, then checked against the next frames.
#[derive(Debug, Clone)]
pub(crate) struct PendingRestore {
    pub(crate) id: u64,
    queued_at: Instant,
    bytes: [u8; 21],
    /// The board `bytes` asks for.
    sent: StateFrame,
    written: bool,
    /// State frames seen since the write that did not show `sent`.
    missed: u8,
}

impl PendingRestore {
    pub(crate) fn new(id: u64, bytes: [u8; 21], sent: StateFrame) -> PendingRestore {
        PendingRestore {
            id,
            queued_at: Instant::now(),
            bytes,
            sent,
            written: false,
            missed: 0,
        }
    }

    /// What `B2` carries and the device shows back: time, cells, penalties, round.
    fn shown_by(&self, f: &StateFrame) -> bool {
        let sent = &self.sent;
        (f.minutes, f.seconds, f.a, f.b, f.round)
            == (sent.minutes, sent.seconds, sent.a, sent.b, sent.round)
    }
}

pub(crate) fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

struct OpenPort {
    name: String,
    port: Box<dyn Port>,
    /// Starts clean on every open.
    parser: Parser,
    last_bytes_ms: u64,
    bytes_read: u64,
    seen_state: bool,
    unknown_runs: u64,
    requests: u64,
    /// The parser has been told of the pause since the last bytes.
    told_quiet: bool,
    /// A short frame seen before this port has won, waiting for a second one.
    held: Vec<Frame>,
}

pub(crate) struct Reader {
    ports: Box<dyn Ports>,
    selected: Option<String>,
    queue: Arc<EventQueue>,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    clock: Arc<dyn LineClock>,
    /// When the last read returned, on `clock`: the start of the latency of what that read
    /// completed.
    read_at: u64,
    /// With `won`, the one entry is the device.
    open: Vec<OpenPort>,
    won: bool,
    next_try_ms: u64,
    tries: usize,
    watch: SilenceWatch,
    /// `Lost` is out and no `Connected` has followed.
    lost_reported: bool,
}

impl Reader {
    pub(crate) fn new(
        ports: Box<dyn Ports>,
        queue: Arc<EventQueue>,
        shared: Arc<Mutex<Shared>>,
        stop: Arc<AtomicBool>,
        clock: Arc<dyn LineClock>,
    ) -> Reader {
        let now = clock.now_ms();
        let watch = SilenceWatch::new(now, &lock(&shared).tracker);
        Reader {
            selected: ports.selected(),
            ports,
            queue,
            shared,
            stop,
            clock,
            read_at: now,
            open: Vec::new(),
            won: false,
            next_try_ms: 0,
            tries: 0,
            watch,
            lost_reported: false,
        }
    }

    /// Borrows the reader, so that it outlives a panic in here (`RachokDevice`, `after_panic`).
    pub(crate) fn run(&mut self) {
        while !self.stop.load(Ordering::Relaxed) {
            self.check_selection();
            self.open_when_due();
            self.write_setup();
            self.write_restore();
            if self.open.is_empty() {
                std::thread::sleep(Duration::from_millis(READ_TIMEOUT_MS));
                self.tick();
            }
            self.read_all();
            if self.watch.is_silent(self.now_ms()) && !self.lost_reported {
                tracing::warn!(
                    limit_ms = SILENCE_LOST_MS,
                    "panel traffic overdue while running"
                );
                self.lost();
            }
        }
    }

    fn now_ms(&self) -> u64 {
        self.clock.now_ms()
    }

    fn check_selection(&mut self) {
        let selection = self.ports.selected();
        if self.selected == selection {
            return;
        }
        tracing::info!(
            from = self.selected.as_deref().map(port_label).unwrap_or("auto"),
            to = selection.as_deref().map(port_label).unwrap_or("auto"),
            "panel selection changed"
        );
        {
            let mut shared = lock(&self.shared);
            // Choosing a port while auto-discovery is waiting is useful. A request
            // already bound to another explicit selection must not follow it.
            if self.selected.is_some() && shared.setup.is_some() {
                shared.interrupt_setup("selection_changed");
            }
            shared.cancel_restore("selection_changed");
        }
        self.selected = selection;
        if self.won {
            self.lost();
        }
        self.open.clear();
        self.tries = 0;
        self.next_try_ms = 0;
        self.update_status();
    }

    /// The whole candidate list each time, until a port has won: the device may be plugged in while a
    /// stranger's adapter sits open and silent.
    fn open_when_due(&mut self) {
        let now = self.now_ms();
        if self.won || now < self.next_try_ms {
            return;
        }
        let mut opened = false;
        let attempt = self.tries.saturating_add(1);
        let candidates = self.ports.candidates();
        if candidates.is_empty() && attempt.is_power_of_two() {
            tracing::info!(attempt, "panel discovery found no candidates");
        }
        for name in candidates {
            if self.open.iter().any(|o| o.name == name) {
                continue;
            }
            let started = Instant::now();
            let result = self.ports.open(&name);
            let elapsed_ms = started.elapsed().as_millis() as u64;
            match result {
                Ok(port) => {
                    tracing::info!(
                        port = port_label(&name),
                        attempt,
                        elapsed_ms,
                        selected = self.selected.is_some(),
                        "panel port opened, listening"
                    );
                    self.open.push(OpenPort {
                        name,
                        port,
                        parser: Parser::new(),
                        last_bytes_ms: self.now_ms(),
                        bytes_read: 0,
                        seen_state: false,
                        unknown_runs: 0,
                        requests: 0,
                        told_quiet: false,
                        held: Vec::new(),
                    });
                    opened = true;
                }
                Err(e) if attempt.is_power_of_two() => {
                    tracing::warn!(port = port_label(&name), attempt, elapsed_ms,
                        kind = ?e.kind(), os_code = ?e.raw_os_error(), "panel port open failed");
                }
                Err(_) => {}
            }
        }
        if opened {
            lock(&self.shared).tracker.new_connection();
        }
        self.next_try_ms = now + BACKOFF_MS[self.tries.min(BACKOFF_MS.len() - 1)];
        self.tries = attempt;
        self.update_status();
    }

    fn update_status(&self) {
        let status = match self.open.first() {
            None => LinkStatus::Searching,
            Some(open) if self.won => LinkStatus::Connected {
                port: open.name.clone(),
            },
            Some(open) => LinkStatus::PortOpenSilent {
                port: open.name.clone(),
            },
        };
        lock(&self.shared).status = status;
    }

    /// A single FTDI device can still be an unrelated adapter. In auto mode require
    /// a checked state on this connection. A manually selected port may remain
    /// entirely silent at rest, so listen first and allow that case only.
    fn write_setup(&mut self) {
        let now = self.now_ms();
        let [open] = self.open.as_mut_slice() else {
            let mut shared = lock(&self.shared);
            if shared.setup_status != SetupStatus::Written {
                shared.waiting(SetupStatus::WaitingForPort, "no_unique_port");
            }
            return;
        };
        let (id, attempt, queued_at, frame) = {
            let mut shared = lock(&self.shared);
            let Some(pending) = shared.setup.as_mut() else {
                return;
            };
            if pending.written_to.as_deref() == Some(open.name.as_str()) {
                pending.observe(now, None);
                shared.setup_status = SetupStatus::Written;
                return;
            }
            let silent_selected = self.selected.as_deref() == Some(open.name.as_str())
                && open.bytes_read == 0
                && open.told_quiet
                && now.saturating_sub(open.last_bytes_ms) >= MANUAL_SILENCE_MS
                && pending.attempt == 0;
            if !open.seen_state && !silent_selected {
                shared.waiting(SetupStatus::WaitingForPort, "awaiting_panel_state");
                return;
            }
            if shared.tracker.bout_in_progress() {
                shared.waiting(SetupStatus::WaitingForIdle, "bout_in_progress");
                return;
            }
            if self.selected != self.ports.selected() || self.stop.load(Ordering::Relaxed) {
                return;
            }
            let pending = shared
                .setup
                .as_mut()
                .expect("checked above under same lock");
            pending.attempt = pending.attempt.saturating_add(1);
            if silent_selected {
                tracing::info!(
                    id = pending.id,
                    command = "B1",
                    port = port_label(&open.name),
                    "using manually selected silent port"
                );
            }
            (
                pending.id,
                pending.attempt,
                pending.queued_at,
                pending.bytes,
            )
        };
        let result = write_logged(
            &mut *open.port,
            &open.name,
            "B1",
            id,
            attempt,
            queued_at,
            &frame,
        );
        {
            let mut shared = lock(&self.shared);
            // A cancellation or newer setup can arrive while the driver is writing.
            if let Some(pending) = shared.setup.as_mut().filter(|p| p.id == id) {
                if result.is_ok() {
                    pending.written(&open.name, self.clock.now_ms());
                    shared.setup_status = SetupStatus::Written;
                } else {
                    shared.setup = None;
                    shared.setup_status = SetupStatus::WriteFailed;
                }
            } else {
                tracing::warn!(id, command = "B1", "panel command retired during write");
            }
        }
        if result.is_err() {
            self.port_failed(0);
        }
    }

    /// After a caught panic: every port closed and looked for again after `backoff_ms`, the silence
    /// watch started over. `Lost` has gone out from the caller.
    pub(crate) fn after_panic(&mut self, backoff_ms: u64) {
        {
            let mut shared = lock(&self.shared);
            if shared.setup.is_some() {
                shared.interrupt_setup("reader_panic");
            }
            shared.cancel_restore("reader_panic");
        }
        self.open.clear();
        self.won = false;
        self.tries = 1;
        self.lost_reported = true;
        let now = self.now_ms();
        self.next_try_ms = now + backoff_ms;
        self.watch = SilenceWatch::new(now, &lock(&self.shared).tracker);
        self.update_status();
    }

    /// `B2` once, to the won port only, and never while a bout runs on the device.
    fn write_restore(&mut self) {
        if !self.won || !self.open[0].seen_state || self.stop.load(Ordering::Relaxed) {
            return;
        }
        let (id, queued_at, bytes) = {
            let mut shared = lock(&self.shared);
            let in_progress = shared.tracker.bout_in_progress();
            let Some(pending) = shared.restore.as_mut().filter(|p| !p.written) else {
                return;
            };
            if in_progress {
                shared.cancel_restore("bout_in_progress");
                return;
            }
            if self.selected != self.ports.selected() {
                shared.cancel_restore("selection_changed");
                return;
            }
            pending.written = true;
            (pending.id, pending.queued_at, pending.bytes)
        };
        let open = &mut self.open[0];
        if write_logged(&mut *open.port, &open.name, "B2", id, 1, queued_at, &bytes).is_err() {
            self.port_failed(0);
        }
    }

    /// A written `B2` the device does not show keeps the fallback: the operator gets the power-cut
    /// prompt again and continues by hand.
    fn check_restore(shared: &mut Shared, frame: &Frame, events: &mut Vec<DeviceEvent>) {
        let Frame::State(f) = frame else {
            return;
        };
        let Some(pending) = shared.restore.as_mut().filter(|p| p.written) else {
            return;
        };
        if pending.shown_by(f) {
            tracing::info!(
                command = "B2",
                id = pending.id,
                missed = pending.missed,
                "observed panel state matches restore fields"
            );
            shared.restore = None;
            return;
        }
        pending.missed += 1;
        tracing::warn!(
            command = "B2",
            id = pending.id,
            missed = pending.missed,
            "observed panel state differs from restore fields"
        );
        if pending.missed >= champ_bout::guesses::RESTORE_CHECK_FRAMES {
            shared.restore = None;
            events.push(DeviceEvent::Link(LinkEvent::Restarted));
        }
    }

    fn read_all(&mut self) {
        let mut buf = [0u8; READ_BUFFER];
        let mut at = 0;
        while at < self.open.len() {
            let started = Instant::now();
            match self.open[at].port.read(&mut buf) {
                Ok(0) => self.nothing_read(at),
                Ok(n) => {
                    let now = self.now_ms();
                    self.read_at = now;
                    let open = &mut self.open[at];
                    if open.bytes_read == 0 {
                        tracing::info!(
                            port = port_label(&open.name),
                            len = n,
                            elapsed_ms = started.elapsed().as_millis() as u64,
                            "first bytes from panel candidate"
                        );
                    }
                    open.bytes_read = open.bytes_read.saturating_add(n as u64);
                    open.last_bytes_ms = now;
                    open.told_quiet = false;
                    let mut frames = Vec::new();
                    open.parser.feed(&buf[..n], &mut frames);
                    if self.take_frames(at, frames) {
                        at = 0;
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
                    ) =>
                {
                    self.nothing_read(at);
                }
                Err(e) => {
                    let open = &self.open[at];
                    tracing::warn!(port = port_label(&open.name), bytes_read = open.bytes_read,
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        kind = ?e.kind(), os_code = ?e.raw_os_error(), "panel read failed");
                    self.port_failed(at);
                    continue;
                }
            }
            at += 1;
        }
    }

    fn nothing_read(&mut self, at: usize) {
        let now = self.now_ms();
        self.read_at = now;
        let open = &mut self.open[at];
        if !open.told_quiet && now.saturating_sub(open.last_bytes_ms) >= LINE_QUIET_MS {
            open.told_quiet = true;
            let mut frames = Vec::new();
            open.parser.line_quiet(&mut frames);
            self.take_frames(at, frames);
        }
        self.tick();
    }

    fn tick(&mut self) {
        let now = self.now_ms();
        let mut events = Vec::new();
        lock(&self.shared).tracker.tick(now, &mut events);
        self.send(events);
    }

    /// Returns whether a port won here, which leaves it the only entry.
    fn take_frames(&mut self, at: usize, frames: Vec<Frame>) -> bool {
        let mut won_here = false;
        let mut at = at;
        for frame in frames {
            let open = &mut self.open[at];
            match &frame {
                Frame::State(_) if !open.seen_state => {
                    open.seen_state = true;
                    tracing::info!(port = port_label(&open.name), "first valid panel state");
                }
                Frame::Unknown(bytes) => {
                    open.unknown_runs = open.unknown_runs.saturating_add(1);
                    if open.unknown_runs.is_power_of_two() {
                        tracing::warn!(
                            port = port_label(&open.name),
                            len = bytes.len(),
                            count = open.unknown_runs,
                            "unrecognized panel input"
                        );
                    }
                }
                Frame::PcRequest => {
                    open.requests = open.requests.saturating_add(1);
                    if open.requests.is_power_of_two() {
                        tracing::info!(
                            port = port_label(&open.name),
                            count = open.requests,
                            "panel PC request, proof of life only"
                        );
                    }
                }
                Frame::Sound(code)
                    if SoundCue::from_device_code(*code) == Some(SoundCue::FrameFromPc) =>
                {
                    tracing::info!(
                        port = port_label(&open.name),
                        "panel FrameFromPc cue, not an acknowledgement"
                    );
                }
                _ => {}
            }
            if !self.won {
                let held = &mut self.open[at].held;
                match frame {
                    // Before a win noise is a stranger's, not worth a journal.
                    Frame::Unknown(_) => {
                        held.clear();
                        continue;
                    }
                    Frame::State(_) => {}
                    // `B2 B3` is two bytes, and a stranger's stream holds them sooner or later. Two with
                    // no noise between are the device; a `B0` carries a checksum and needs no second.
                    short if held.is_empty() => {
                        held.push(short);
                        continue;
                    }
                    _ => {}
                }
                self.win(at);
                at = 0;
                won_here = true;
                for early in std::mem::take(&mut self.open[0].held) {
                    self.deliver(&early);
                }
            }
            self.deliver(&frame);
        }
        won_here
    }

    /// The others close; `Connected` goes out at the frame that proved the port.
    fn win(&mut self, at: usize) {
        let winner = self.open.swap_remove(at);
        tracing::info!(
            port = port_label(&winner.name),
            state_seen = winner.seen_state,
            "panel link recognized"
        );
        let description = format!("{DEVICE_NAME}, {}", winner.name);
        self.open = vec![winner];
        self.won = true;
        self.tries = 0;
        self.lost_reported = false;
        self.update_status();
        let connected = DeviceEvent::Link(LinkEvent::Connected(DeviceInfo {
            kind: DeviceKind::Hardware,
            description,
        }));
        self.queue.push_read_at(connected, self.read_at);
    }

    fn deliver(&mut self, frame: &Frame) {
        let now = self.now_ms();
        let mut events = Vec::new();
        {
            let mut shared = lock(&self.shared);
            shared.tracker.on_frame(frame, now, &mut events);
            if matches!(frame, Frame::State(_)) {
                let Shared { tracker, setup, .. } = &mut *shared;
                if let Some(pending) = setup {
                    pending.observe(now, tracker.state());
                }
            }
            let restarted = events.contains(&DeviceEvent::Link(LinkEvent::Restarted));
            if restarted {
                shared.cancel_restore("panel_restart");
            }
            Self::check_restore(&mut shared, frame, &mut events);
            // A power cut erased the names and the preset: the stored setup goes again once the
            // device is quiet, on the same port too.
            if restarted {
                tracing::warn!("panel restart detected");
                if let Some(pending) = &mut shared.setup {
                    pending.written_to = None;
                    shared.setup_status = SetupStatus::Queued;
                }
            }
            if !matches!(frame, Frame::Unknown(_)) {
                self.watch.on_frame(now, &shared.tracker);
            }
        }
        self.send(events);
    }

    fn send(&self, events: Vec<DeviceEvent>) {
        for event in events {
            self.queue.push_read_at(event, self.read_at);
        }
    }

    /// A stranger's failure is no lost link: it just leaves the list.
    fn port_failed(&mut self, at: usize) {
        if self.won {
            self.lost();
        } else {
            if let Some(pending) = lock(&self.shared).setup.as_mut() {
                if pending.written_to.as_deref() == Some(self.open[at].name.as_str()) {
                    pending.disconnected();
                }
            }
            self.open.remove(at);
            self.update_status();
        }
    }

    /// Goes out once. A won port is closed and looked for again; before a win (a state resumed from
    /// the journal with a silent port) the search just goes on.
    fn lost(&mut self) {
        tracing::warn!(
            port = self
                .open
                .first()
                .map(|o| port_label(&o.name))
                .unwrap_or("-"),
            recognized = self.won,
            "panel link lost"
        );
        {
            let mut shared = lock(&self.shared);
            shared.cancel_restore("link_lost");
            if let Some(pending) = &mut shared.setup {
                pending.disconnected();
            }
        }
        if self.won {
            // What the parser still held is the last of this connection.
            let mut frames = Vec::new();
            for mut open in std::mem::take(&mut self.open) {
                open.parser.line_quiet(&mut frames);
            }
            for frame in &frames {
                self.deliver(frame);
            }
            self.won = false;
            self.next_try_ms = self.now_ms() + BACKOFF_MS[0];
            self.tries = 1;
            self.update_status();
            // The tracker's own notice said 1 when the cap was reached.
            let count = lock(&self.shared).tracker.unknown_dropped();
            if count > 1 {
                self.queue
                    .push(DeviceEvent::Raw(DeviceRaw::EventsDropped { count }));
            }
        }
        self.lost_reported = true;
        self.queue.push(DeviceEvent::Link(LinkEvent::Lost));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::RachokDevice;
    use crate::frame::{SideCells, StateFrame};
    use champ_bout::guesses::DEVICE_APPLIES_RESTORE;
    use champ_bout::{
        BoutSetup, BoutState, Capabilities, ClockTime, DeviceCommand, DeviceError, DeviceEvent,
        DeviceKind, DeviceRaw, JudgingDevice, LinkEvent, Mode, ROUND_PRESETS, TEAM_ROUND_PRESETS,
    };
    use std::collections::VecDeque;
    use std::io;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use Script::{Bytes, Fail, Refuse, Silence};

    enum Script {
        Bytes(Vec<u8>),
        Silence(u64),
        Fail,
        RejectWrite,
        /// As the first step: this open fails, as for a port not plugged in yet.
        Refuse,
    }

    type Written = Arc<Mutex<Vec<Vec<u8>>>>;

    struct FakePort {
        script: VecDeque<Script>,
        silent_until: Option<Instant>,
        written: Written,
    }

    impl Port for FakePort {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match self.script.front_mut() {
                Some(Bytes(bytes)) => {
                    let n = bytes.len().min(buf.len());
                    buf[..n].copy_from_slice(&bytes[..n]);
                    bytes.drain(..n);
                    if bytes.is_empty() {
                        self.script.pop_front();
                    }
                    Ok(n)
                }
                Some(Silence(ms)) => {
                    let ms = *ms;
                    let until = *self
                        .silent_until
                        .get_or_insert_with(|| Instant::now() + Duration::from_millis(ms));
                    std::thread::sleep(Duration::from_millis(READ_TIMEOUT_MS));
                    if Instant::now() >= until {
                        self.script.pop_front();
                        self.silent_until = None;
                    }
                    Err(io::ErrorKind::TimedOut.into())
                }
                Some(Fail) => Err(io::ErrorKind::BrokenPipe.into()),
                Some(Refuse | Script::RejectWrite) | None => {
                    std::thread::sleep(Duration::from_millis(READ_TIMEOUT_MS));
                    Ok(0)
                }
            }
        }

        fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.written.lock().unwrap().push(bytes.to_vec());
            if matches!(self.script.front(), Some(Script::RejectWrite)) {
                return Err(io::Error::from_raw_os_error(5));
            }
            Ok(())
        }
    }

    /// Each name has one script per open; an open past the last one fails.
    struct FakePorts {
        ports: Mutex<Vec<(String, VecDeque<Vec<Script>>)>>,
        written: Written,
        selected: Option<String>,
    }

    impl FakePorts {
        fn new(ports: Vec<(&str, Vec<Vec<Script>>)>) -> Box<FakePorts> {
            Box::new(FakePorts {
                ports: Mutex::new(
                    ports
                        .into_iter()
                        .map(|(name, scripts)| (name.to_string(), scripts.into()))
                        .collect(),
                ),
                written: Written::default(),
                selected: None,
            })
        }
        fn one(name: &str, script: Vec<Script>) -> Box<FakePorts> {
            FakePorts::new(vec![(name, vec![script])])
        }
        fn many<const N: usize>(ports: [(&str, Vec<Script>); N]) -> Box<FakePorts> {
            FakePorts::new(ports.into_iter().map(|(n, s)| (n, vec![s])).collect())
        }
        fn sequence(name: &str, scripts: Vec<Vec<Script>>) -> Box<FakePorts> {
            FakePorts::new(vec![(name, scripts)])
        }
        fn recording(name: &str, script: Vec<Script>) -> (Box<FakePorts>, Written) {
            let ports = FakePorts::one(name, script);
            let written = ports.written.clone();
            (ports, written)
        }
    }

    impl Ports for FakePorts {
        fn selected(&self) -> Option<String> {
            self.selected.clone()
        }

        fn candidates(&self) -> Vec<String> {
            let ports = self.ports.lock().unwrap();
            ports.iter().map(|(name, _)| name.clone()).collect()
        }

        fn open(&self, name: &str) -> io::Result<Box<dyn Port>> {
            let mut ports = self.ports.lock().unwrap();
            let script = ports
                .iter_mut()
                .find(|(n, _)| n == name)
                .and_then(|(_, scripts)| scripts.pop_front())
                .ok_or(io::ErrorKind::NotFound)?;
            if matches!(script.first(), Some(Refuse)) {
                return Err(io::ErrorKind::NotFound.into());
            }
            Ok(Box::new(FakePort {
                script: script.into(),
                silent_until: None,
                written: self.written.clone(),
            }))
        }
    }

    /// One `B0` send as the line carries it.
    fn send_of(f: StateFrame) -> Vec<u8> {
        let raw = f.encode();
        let mut bytes = raw.to_vec();
        bytes.extend(raw);
        bytes.push(0xB3);
        bytes.extend([0xFF; 6]);
        bytes
    }

    fn frame(minutes: u8, seconds: u8, round: u8) -> StateFrame {
        let empty = SideCells {
            cells: [0; 5],
            remarks: 0,
            warnings: 0,
        };
        StateFrame {
            minutes,
            seconds,
            a: empty,
            b: empty,
            round,
            votes: [0; 3],
            flags: 0,
        }
    }

    /// 2:00, round 2: the board at rest.
    fn idle_send() -> Vec<u8> {
        send_of(frame(2, 0, 2))
    }

    /// `n` sends of a running timer, its bit toggling.
    fn running_sends(n: u8) -> Vec<u8> {
        (0..n)
            .flat_map(|i| {
                let mut f = frame(1, 50 - i, 1);
                f.flags = (i % 2) * 2;
                send_of(f)
            })
            .collect()
    }

    fn setup() -> BoutSetup {
        BoutSetup::sparring(ROUND_PRESETS[0])
    }

    fn team_setup() -> BoutSetup {
        BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring)
    }

    fn wait_for(d: &mut RachokDevice, pred: impl Fn(&DeviceEvent) -> bool) -> Vec<DeviceEvent> {
        let began = Instant::now();
        let mut seen = vec![];
        while began.elapsed() < Duration::from_secs(5) {
            while let Some(event) = d.poll() {
                let hit = pred(&event);
                seen.push(event);
                if hit {
                    return seen;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("not seen in 5 s: {seen:#?}");
    }

    fn drain_for(d: &mut RachokDevice, ms: u64) -> Vec<DeviceEvent> {
        let began = Instant::now();
        let mut seen = vec![];
        while began.elapsed() < Duration::from_millis(ms) {
            while let Some(event) = d.poll() {
                seen.push(event);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        seen
    }

    fn wait_until(what: impl Fn() -> bool) {
        let began = Instant::now();
        while !what() {
            assert!(began.elapsed() < Duration::from_secs(5), "not in 5 s");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn connected(e: &DeviceEvent) -> bool {
        matches!(e, DeviceEvent::Link(LinkEvent::Connected(_)))
    }

    fn lost(e: &DeviceEvent) -> bool {
        *e == DeviceEvent::Link(LinkEvent::Lost)
    }

    fn running(e: &DeviceEvent) -> bool {
        matches!(e, DeviceEvent::State(s) if s.flags.main_timer_running)
    }

    fn on(port: &str) -> LinkStatus {
        LinkStatus::Connected { port: port.into() }
    }

    fn setups_in(written: &Written) -> usize {
        let written = written.lock().unwrap();
        written
            .iter()
            .filter(|w| w[0] == 0xB1 && w.len() == 50)
            .count()
    }

    #[test]
    fn connected_comes_with_the_first_valid_frame_not_with_the_port() {
        let mut d = RachokDevice::start_with(
            FakePorts::one("COM3", vec![Silence(100), Bytes(idle_send())]),
            None,
        );
        assert!(matches!(
            d.link_status(),
            LinkStatus::Searching | LinkStatus::PortOpenSilent { .. }
        ));
        wait_for(&mut d, connected);
        assert_eq!(d.link_status(), on("COM3"));
    }

    #[test]
    fn a_silent_open_port_reads_as_silent() {
        let d = RachokDevice::start_with(FakePorts::one("COM3", vec![Silence(5000)]), None);
        wait_until(|| {
            d.link_status()
                == LinkStatus::PortOpenSilent {
                    port: "COM3".into(),
                }
        });
    }

    #[test]
    fn the_port_with_a_valid_frame_wins() {
        let ports = FakePorts::many([
            ("COM1", vec![Bytes(vec![0x55; 200]), Silence(5000)]),
            ("COM3", vec![Bytes(idle_send()), Silence(5000)]),
        ]);
        let mut d = RachokDevice::start_with(ports, None);
        wait_for(&mut d, connected);
        assert_eq!(d.link_status(), on("COM3"));
    }

    #[test]
    fn a_noisy_stranger_does_not_win_on_a_two_byte_accident() {
        // A real request stream has nothing between its frames but its own residue.
        let noise = [vec![0x55; 40], vec![0xB2, 0xB3]].concat().repeat(50);
        let ports = FakePorts::many([
            ("COM1", vec![Bytes(noise), Silence(5000)]),
            (
                "COM3",
                vec![Silence(300), Bytes(idle_send()), Silence(5000)],
            ),
        ]);
        let mut d = RachokDevice::start_with(ports, None);
        wait_for(&mut d, connected);
        assert_eq!(d.link_status(), on("COM3"));
    }

    #[test]
    fn requests_alone_win_for_a_device_found_in_a_pause() {
        // 03-sparring-2 opens on `B2 B3`: no `B0` comes until something changes.
        let mut request = [0xB2, 0xB3, 0xB2, 0xB3].to_vec();
        request.extend([0xFF; 29]);
        let ports = FakePorts::one(
            "COM3",
            vec![
                Bytes(request.clone()),
                Silence(100),
                Bytes(request),
                Silence(5000),
            ],
        );
        let mut d = RachokDevice::start_with(ports, None);
        wait_for(&mut d, connected);
    }

    #[test]
    fn silence_is_lost_only_while_the_timer_runs() {
        let idle = FakePorts::one(
            "COM3",
            vec![Bytes(idle_send()), Silence(SILENCE_LOST_MS + 1000)],
        );
        let mut d = RachokDevice::start_with(idle, None);
        let seen = drain_for(&mut d, SILENCE_LOST_MS + 500);
        assert!(!seen.contains(&DeviceEvent::Link(LinkEvent::Lost)));

        let running = FakePorts::one(
            "COM3",
            vec![Bytes(running_sends(4)), Silence(SILENCE_LOST_MS + 1000)],
        );
        let mut d = RachokDevice::start_with(running, None);
        let seen = drain_for(&mut d, SILENCE_LOST_MS + 500);
        assert!(seen.contains(&DeviceEvent::Link(LinkEvent::Lost)));
    }

    #[test]
    fn lost_goes_out_once() {
        let ports = FakePorts::one(
            "COM3",
            vec![Bytes(running_sends(4)), Silence(SILENCE_LOST_MS * 3)],
        );
        let mut d = RachokDevice::start_with(ports, None);
        let seen = drain_for(&mut d, SILENCE_LOST_MS + 1500);
        assert_eq!(seen.iter().filter(|e| lost(e)).count(), 1, "{seen:#?}");
    }

    #[test]
    fn a_break_is_no_silence() {
        // 03-sparring-2 199.648 to 204.830: a break reads as running and sends nothing.
        let mut brk = frame(0, 30, 1);
        brk.flags = 1;
        let ports = FakePorts::one(
            "COM3",
            vec![Bytes(send_of(brk)), Silence(SILENCE_LOST_MS + 1000)],
        );
        let mut d = RachokDevice::start_with(ports, None);
        wait_for(
            &mut d,
            |e| matches!(e, DeviceEvent::State(s) if s.flags.in_break && s.flags.main_timer_running),
        );
        let seen = drain_for(&mut d, SILENCE_LOST_MS + 500);
        assert!(!seen.iter().any(lost), "{seen:#?}");
        assert_eq!(
            d.command(DeviceCommand::SetupBout(setup())),
            Err(DeviceError::BoutInProgress)
        );
    }

    fn resumed_running() -> BoutState {
        let mut last = BoutState::blank(Mode::Sparring);
        last.timer.minutes = 1;
        last.round = 1;
        last.flags.main_timer_running = true;
        last
    }

    #[test]
    fn the_line_keeps_the_time_of_the_clock_it_is_given() {
        let ports = FakePorts::one("COM3", vec![Silence(SILENCE_LOST_MS * 3)]);
        let clock = Arc::new(ManualLineClock::default());
        let mut d = RachokDevice::start_with_clock(ports, Some(resumed_running()), clock.clone());
        let seen = drain_for(&mut d, 300);
        assert!(!seen.iter().any(lost), "no time has passed on the clock");
        let began = Instant::now();
        clock.set_ms(SILENCE_LOST_MS);
        wait_for(&mut d, lost);
        assert!(
            began.elapsed().as_millis() < 1_000,
            "lost on the clock, not the wall"
        );
    }

    #[test]
    fn a_resumed_running_state_with_a_silent_port_is_lost() {
        let ports = FakePorts::one("COM3", vec![Silence(SILENCE_LOST_MS * 3)]);
        let mut d = RachokDevice::start_with(ports, Some(resumed_running()));
        let began = Instant::now();
        let seen = wait_for(&mut d, lost);
        assert!(began.elapsed().as_millis() >= u128::from(SILENCE_LOST_MS) - 100);
        assert!(!seen.iter().any(connected));
        assert!(!drain_for(&mut d, 500).iter().any(lost), "once");
    }

    #[test]
    fn a_resumed_running_state_with_no_port_at_all_is_lost() {
        let mut d = RachokDevice::start_with(FakePorts::new(vec![]), Some(resumed_running()));
        wait_for(&mut d, lost);
        assert_eq!(d.link_status(), LinkStatus::Searching);
    }

    #[test]
    fn a_resumed_idle_state_is_never_lost_by_silence() {
        let last = BoutState {
            timer: ClockTime {
                minutes: 2,
                seconds: 0,
            },
            round: 2,
            ..BoutState::blank(Mode::Sparring)
        };
        let ports = FakePorts::one("COM3", vec![Silence(SILENCE_LOST_MS * 3)]);
        let mut d = RachokDevice::start_with(ports, Some(last));
        assert!(!drain_for(&mut d, SILENCE_LOST_MS + 300).iter().any(lost));
    }

    #[test]
    fn a_stray_counters_byte_does_not_hold_a_real_frame_back() {
        // `BC` wants 62 bytes and a send has 55: without the line's pause the frame waits forever.
        let bytes = [vec![0xBC], idle_send()].concat();
        let ports = FakePorts::one("COM3", vec![Bytes(bytes), Silence(5000)]);
        let mut d = RachokDevice::start_with(ports, None);
        wait_for(&mut d, connected);
    }

    #[test]
    fn a_held_frame_does_not_read_as_silence() {
        let stray_then_send = [vec![0xBC], send_of(frame(1, 46, 1))].concat();
        let ports = FakePorts::one(
            "COM3",
            vec![
                Bytes(running_sends(4)),
                Silence(SILENCE_LOST_MS - 500),
                Bytes(stray_then_send),
                Silence(SILENCE_LOST_MS),
            ],
        );
        let mut d = RachokDevice::start_with(ports, None);
        let seen = drain_for(&mut d, SILENCE_LOST_MS + 500);
        assert!(!seen.iter().any(lost), "{seen:#?}");
    }

    #[test]
    fn read_error_is_lost_then_reconnect_is_connected() {
        let ports = FakePorts::sequence(
            "COM3",
            vec![vec![Bytes(idle_send()), Fail], vec![Bytes(idle_send())]],
        );
        let mut d = RachokDevice::start_with(ports, None);
        let seen = wait_for(&mut d, connected);
        let seen = [seen, wait_for(&mut d, lost)].concat();
        assert!(seen.iter().any(connected));
        wait_for(&mut d, connected);
        // The dashboard must be able to confirm the same idle B0 after the
        // cable was reattached, without requiring anyone to press a key.
        wait_for(&mut d, |e| matches!(e, DeviceEvent::State(_)));
    }

    #[test]
    fn a_stranger_failing_before_any_win_is_no_lost_link() {
        let ports = FakePorts::many([
            ("COM1", vec![Fail]),
            (
                "COM3",
                vec![Silence(200), Bytes(idle_send()), Silence(5000)],
            ),
        ]);
        let mut d = RachokDevice::start_with(ports, None);
        let seen = wait_for(&mut d, connected);
        assert!(!seen.iter().any(lost), "{seen:#?}");
    }

    #[test]
    fn a_port_plugged_in_later_is_found() {
        let ports = FakePorts::sequence("COM3", vec![vec![Refuse], vec![Bytes(idle_send())]]);
        let mut d = RachokDevice::start_with(ports, None);
        wait_for(&mut d, connected);
    }

    #[test]
    fn garbage_never_kills_the_thread() {
        let ports = FakePorts::one(
            "COM3",
            vec![
                Bytes((0..=255).cycle().take(8192).collect()),
                Bytes(idle_send()),
            ],
        );
        let mut d = RachokDevice::start_with(ports, None);
        wait_for(&mut d, |e| matches!(e, DeviceEvent::State(_)));
    }

    #[test]
    fn the_dropped_count_is_flushed_at_loss_and_the_cap_is_per_connection() {
        let first = vec![
            Bytes(idle_send()),
            Bytes(vec![0x55; 300 * 1024]),
            Bytes(idle_send()),
            Fail,
        ];
        let second = vec![
            Bytes(idle_send()),
            Bytes(vec![0x55; 300]),
            Bytes(idle_send()),
        ];
        let ports = FakePorts::sequence("COM3", vec![first, second]);
        let mut d = RachokDevice::start_with(ports, None);

        let seen = wait_for(&mut d, lost);
        let counts: Vec<u32> = seen
            .iter()
            .filter_map(|e| match e {
                DeviceEvent::Raw(DeviceRaw::EventsDropped { count }) => Some(*count),
                _ => None,
            })
            .collect();
        assert_eq!(counts.first(), Some(&1), "the cap's own notice");
        assert!(counts.last().is_some_and(|c| *c > 1), "{counts:?}");

        wait_for(&mut d, connected);
        wait_for(&mut d, |e| {
            matches!(e, DeviceEvent::Raw(DeviceRaw::Unknown { .. }))
        });
    }

    #[test]
    fn no_setup_on_an_unproven_adapter_or_two_short_requests() {
        for script in [vec![], vec![Bytes(vec![0xB2, 0xB3, 0xB2, 0xB3])]] {
            let (ports, written) = FakePorts::recording("COM8", script);
            let mut d = RachokDevice::start_with(ports, None);
            d.command(DeviceCommand::SetupBout(setup())).unwrap();
            drain_for(&mut d, LINE_QUIET_MS + 100);
            assert_eq!(d.setup_status(), SetupStatus::WaitingForPort);
            assert_eq!(setups_in(&written), 0);
        }
    }

    #[test]
    fn silent_manually_selected_port_allows_one_write_but_no_ack() {
        let (mut ports, written) = FakePorts::recording("COM8", vec![]);
        ports.selected = Some("COM8".to_owned());
        let mut d = RachokDevice::start_with(ports, None);
        d.command(DeviceCommand::SetupBout(setup())).unwrap();
        wait_until(|| d.setup_status() == SetupStatus::Written);
        assert_eq!(setups_in(&written), 1);
        assert!(matches!(d.link_status(), LinkStatus::PortOpenSilent { .. }));
    }

    #[test]
    fn a_manual_port_is_listened_to_for_at_least_one_running_tick() {
        let (mut ports, written) =
            FakePorts::recording("COM8", vec![Silence(500), Bytes(running_sends(4))]);
        ports.selected = Some("COM8".to_owned());
        let mut d = RachokDevice::start_with(ports, None);
        d.command(DeviceCommand::SetupBout(setup())).unwrap();
        wait_for(&mut d, running);
        wait_until(|| d.setup_status() == SetupStatus::WaitingForIdle);
        assert_eq!(setups_in(&written), 0);
    }

    #[test]
    fn a_manual_port_switch_retires_the_old_request_until_reissued() {
        struct Switchable {
            host: Box<FakePorts>,
            choice: crate::serial::SelectedPorts,
        }
        impl Ports for Switchable {
            fn selected(&self) -> Option<String> {
                self.choice.selected()
            }
            fn candidates(&self) -> Vec<String> {
                self.selected().into_iter().collect()
            }
            fn open(&self, name: &str) -> io::Result<Box<dyn Port>> {
                self.host.open(name)
            }
        }
        let host = FakePorts::many([("COM8", vec![]), ("COM9", vec![Bytes(idle_send())])]);
        let written = host.written.clone();
        let choice = crate::serial::SelectedPorts::new(Some("COM8".to_owned()));
        let ports = Box::new(Switchable {
            host,
            choice: choice.clone(),
        });
        let mut d = RachokDevice::start_with(ports, None);
        d.command(DeviceCommand::SetupBout(setup())).unwrap();
        wait_until(|| d.setup_status() == SetupStatus::WaitingForPort);
        choice.select(Some("COM9".to_owned()));
        wait_for(&mut d, connected);
        assert_eq!(d.setup_status(), SetupStatus::Uncertain);
        assert_eq!(setups_in(&written), 0);
        d.command(DeviceCommand::SetupBout(setup())).unwrap();
        wait_until(|| d.setup_status() == SetupStatus::Written);
        assert_eq!(setups_in(&written), 1);
    }

    #[test]
    fn failed_write_is_visible_and_reconnect_does_not_repeat_it() {
        let ports = FakePorts::sequence(
            "COM9",
            vec![
                vec![Bytes(idle_send()), Script::RejectWrite],
                vec![Bytes(idle_send())],
            ],
        );
        let written = ports.written.clone();
        let mut d = RachokDevice::start_with(ports, None);
        let mut bout = setup();
        bout.category = "10102 · Туль".into();
        d.command(DeviceCommand::SetupBout(bout)).unwrap();
        wait_for(&mut d, lost);
        wait_for(&mut d, connected);
        drain_for(&mut d, 100);
        assert_eq!(d.setup_status(), SetupStatus::WriteFailed);
        assert_eq!(
            d.setup_category(),
            Some(crate::PanelCategory {
                full: 10102,
                local: 2
            })
        );
        assert_eq!(setups_in(&written), 1);
        let mut new_bout = setup();
        new_bout.category = "10202 · Туль".into();
        d.command(DeviceCommand::SetupBout(new_bout)).unwrap();
        wait_until(|| d.setup_status() == SetupStatus::Written);
        assert_eq!(setups_in(&written), 2);
        assert_eq!(
            d.setup_category(),
            Some(crate::PanelCategory {
                full: 10202,
                local: 2
            })
        );
        d.cancel_setup();
        assert_eq!(d.setup_category(), None);
    }

    #[test]
    fn cancelled_or_rejected_meeting_never_reaches_a_late_port() {
        for reject in [false, true] {
            let (ports, written) =
                FakePorts::recording("COM6", vec![Silence(200), Bytes(idle_send())]);
            let mut d = RachokDevice::start_with(ports, None);
            d.command(DeviceCommand::SetupBout(setup())).unwrap();
            let expected = if reject {
                let mut invalid = setup();
                invalid.rounds = 0;
                assert!(d.command(DeviceCommand::SetupBout(invalid)).is_err());
                SetupStatus::Refused
            } else {
                d.cancel_setup();
                SetupStatus::Idle
            };
            wait_for(&mut d, connected);
            drain_for(&mut d, 100);
            assert_eq!(d.setup_status(), expected);
            assert_eq!(setups_in(&written), 0);
        }
    }

    #[test]
    fn setup_is_written_once_a_port_is_open_and_refused_in_a_bout() {
        let (ports, written) =
            FakePorts::recording("COM3", vec![Silence(200), Bytes(idle_send()), Silence(200)]);
        let mut d = RachokDevice::start_with(ports, None);
        d.command(DeviceCommand::SetupBout(setup())).unwrap();
        wait_until(|| {
            written
                .lock()
                .unwrap()
                .iter()
                .any(|w| w[0] == 0xB1 && w.len() == 50)
        });

        let (ports, _) = FakePorts::recording("COM3", vec![Bytes(running_sends(4)), Silence(500)]);
        let mut d = RachokDevice::start_with(ports, None);
        wait_for(&mut d, running);
        assert_eq!(
            d.command(DeviceCommand::SetupBout(setup())),
            Err(DeviceError::BoutInProgress)
        );
    }

    #[test]
    fn a_refused_setup_changes_nothing() {
        let mut more = frame(1, 40, 1);
        more.flags = 2;
        let (ports, written) = FakePorts::recording(
            "COM3",
            vec![
                Bytes(running_sends(4)),
                Silence(300),
                Bytes(send_of(more)),
                Silence(300),
            ],
        );
        let mut d = RachokDevice::start_with(ports, None);
        wait_for(&mut d, running);
        assert_eq!(
            d.command(DeviceCommand::SetupBout(team_setup())),
            Err(DeviceError::BoutInProgress)
        );
        let seen = wait_for(
            &mut d,
            |e| matches!(e, DeviceEvent::State(s) if s.timer.seconds == 40),
        );
        let Some(DeviceEvent::State(last)) = seen.last() else {
            panic!("{seen:#?}");
        };
        assert_eq!(last.mode, Mode::Sparring, "the setup's mode was not taken");
        drain_for(&mut d, 100);
        assert_eq!(setups_in(&written), 0);
    }

    #[test]
    fn an_accepted_setup_sets_the_expected_mode() {
        let ports = FakePorts::one(
            "COM3",
            vec![
                Bytes(idle_send()),
                Silence(400),
                Bytes(running_sends(2)),
                Silence(200),
            ],
        );
        let mut d = RachokDevice::start_with(ports, None);
        wait_for(&mut d, connected);
        d.command(DeviceCommand::SetupBout(team_setup())).unwrap();
        wait_for(
            &mut d,
            |e| matches!(e, DeviceEvent::State(s) if s.mode == Mode::TeamSparring),
        );
    }

    #[test]
    fn an_invalid_setup_is_refused() {
        let (ports, written) = FakePorts::recording("COM3", vec![Silence(300)]);
        let mut d = RachokDevice::start_with(ports, None);
        let mut bad = setup();
        bad.rounds = 0;
        assert!(matches!(
            d.command(DeviceCommand::SetupBout(bad)),
            Err(DeviceError::InvalidSetup(_))
        ));
        drain_for(&mut d, 150);
        assert_eq!(setups_in(&written), 0);
    }

    #[test]
    fn setup_waits_while_two_ports_are_open_and_goes_to_the_winner() {
        let ports = FakePorts::many([
            ("COM1", vec![Silence(5000)]),
            (
                "COM3",
                vec![Silence(300), Bytes(idle_send()), Silence(5000)],
            ),
        ]);
        let written = ports.written.clone();
        let mut d = RachokDevice::start_with(ports, None);
        d.command(DeviceCommand::SetupBout(setup())).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(setups_in(&written), 0, "two ports open, none has won");
        wait_for(&mut d, connected);
        wait_until(|| setups_in(&written) == 1);
        drain_for(&mut d, 100);
        assert_eq!(setups_in(&written), 1);
    }

    #[test]
    fn setup_is_not_written_again_on_the_same_port() {
        let ports = FakePorts::sequence(
            "COM3",
            vec![
                vec![Bytes(idle_send()), Silence(200), Fail],
                vec![Bytes(idle_send()), Silence(5000)],
            ],
        );
        let written = ports.written.clone();
        let mut d = RachokDevice::start_with(ports, None);
        d.command(DeviceCommand::SetupBout(setup())).unwrap();
        wait_for(&mut d, lost);
        wait_for(&mut d, connected);
        drain_for(&mut d, 100);
        assert_eq!(setups_in(&written), 1);
    }

    #[test]
    fn a_changed_port_gets_the_setup_again_once_the_device_is_quiet() {
        let ports = FakePorts::new(vec![
            (
                "COM3",
                vec![vec![
                    Silence(50),
                    Bytes(idle_send()),
                    Silence(200),
                    Bytes(running_sends(4)),
                    Fail,
                ]],
            ),
            (
                "COM4",
                vec![
                    vec![Refuse],
                    vec![
                        Bytes(running_sends(2)),
                        Silence(500),
                        Bytes(idle_send()),
                        Silence(5000),
                    ],
                ],
            ),
        ]);
        let written = ports.written.clone();
        let mut d = RachokDevice::start_with(ports, None);
        d.command(DeviceCommand::SetupBout(setup())).unwrap();
        wait_until(|| setups_in(&written) == 1);
        wait_for(&mut d, lost);
        wait_for(&mut d, connected);
        assert_eq!(d.link_status(), on("COM4"));
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(setups_in(&written), 1, "never mid-bout");
        wait_until(|| setups_in(&written) == 2);
    }

    #[test]
    fn restore_is_unsupported_until_the_capture_check() {
        let mut d = RachokDevice::start_with(FakePorts::one("COM3", vec![]), None);
        assert_eq!(
            d.command(DeviceCommand::RestoreState(BoutState::blank(
                Mode::Sparring
            ))),
            Err(DeviceError::Unsupported)
        );
        const { assert!(!DEVICE_APPLIES_RESTORE) };
    }

    #[test]
    fn poll_never_blocks_and_drop_stops_the_thread() {
        let mut d = RachokDevice::start_with(FakePorts::one("COM3", vec![Silence(60_000)]), None);
        let began = Instant::now();
        for _ in 0..1000 {
            let _ = d.poll();
        }
        assert!(began.elapsed().as_millis() < 100);
        drop(d);
    }

    #[test]
    fn trait_object_and_capabilities() {
        let d: Box<dyn JudgingDevice> = Box::new(RachokDevice::start_with(
            FakePorts::one("COM3", vec![]),
            None,
        ));
        assert_eq!(d.info().kind, DeviceKind::Hardware);
        assert_eq!(
            d.capabilities(),
            Capabilities {
                accepts_setup: true,
                accepts_restore: DEVICE_APPLIES_RESTORE
            }
        );
    }

    /// A running board with the red first cell at `n`.
    fn points(n: u8) -> Vec<u8> {
        let mut f = frame(1, 50, 1);
        f.a.cells[0] = n;
        f.flags = 2;
        send_of(f)
    }

    #[test]
    fn seven_points_at_thirty_two_ms_all_reach_the_consumer() {
        // 03-sparring-3: 7 new points in one frame, 32 ms from the one before.
        let script = vec![
            Bytes(points(0)),
            Silence(32),
            Bytes(points(7)),
            Silence(32),
            Bytes(points(14)),
        ];
        let mut d = RachokDevice::start_with(FakePorts::one("COM3", script), None);
        let seen = wait_for(
            &mut d,
            |e| matches!(e, DeviceEvent::State(s) if s.red.points[0] == 14),
        );
        assert!(seen
            .iter()
            .any(|e| matches!(e, DeviceEvent::State(s) if s.red.points[0] == 7)));
    }

    #[test]
    fn frame_to_poll_latency_is_small_on_a_fake_line() {
        let script: Vec<_> = (0..200)
            .flat_map(|i| [Bytes(points(i % 90)), Silence(32)])
            .collect();
        let mut d = RachokDevice::start_with(FakePorts::one("COM3", script), None);
        drain_for(&mut d, 8_000);
        let l = d.latency();
        assert!(l.samples > 100, "{l:?}");
        assert!(l.p99_ms < 100, "{l:?}");
        assert!(l.p50_ms <= l.p99_ms && l.p99_ms <= l.max_ms, "{l:?}");
    }
}
