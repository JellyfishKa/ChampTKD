//! A successful serial write is not a panel acknowledgement. Keep the queue,
//! the driver's result and any later evidence from the panel separate.

use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use champ_bout::{BoutSetup, BoutState, Mode};

use crate::link::{Port, Shared, SILENCE_LOST_MS};
use crate::outgoing::{category_code, setup_frame, SETUP_FRAME_LEN};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SetupStatus {
    #[default]
    Idle,
    Queued,
    WaitingForPort,
    WaitingForIdle,
    /// The driver accepted the complete frame. B1 has no proven ACK.
    Written,
    WriteFailed,
    Refused,
    /// Reader interrupted. Retrying requires a fresh operator command.
    Uncertain,
}

pub(crate) fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Never put free-form paths, device descriptions, names or clubs in tracing.
pub(crate) fn port_label(name: &str) -> &str {
    if name.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("COM"))
        && (4..=8).contains(&name.len())
        && name[3..].bytes().all(|c| c.is_ascii_digit())
    {
        name
    } else {
        "other"
    }
}

#[derive(Debug)]
pub(crate) struct PendingSetup {
    pub id: u64,
    pub bytes: [u8; SETUP_FRAME_LEN],
    pub queued_at: Instant,
    pub attempt: u32,
    pub written_to: Option<String>,
    intended: Mode,
    observe_since: Option<u64>,
    silence_logged: bool,
}

impl PendingSetup {
    pub fn new(id: u64, setup: &BoutSetup) -> Self {
        let bytes = setup_frame(setup);
        tracing::info!(
            command = "B1", id, category = category_code(&setup.category).unwrap_or("-"),
            panel_category = bytes[42], bout = setup.bout_number,
            mode = ?setup.mode, seconds = setup.round_seconds, rounds = setup.rounds,
            sends_time = champ_bout::guesses::DEVICE_SETUP_SETS_MODE_AND_TIME && !setup.mode.is_tul_like(),
            len = bytes.len(), "panel command queued"
        );
        Self {
            id,
            bytes,
            queued_at: Instant::now(),
            attempt: 0,
            written_to: None,
            intended: setup.mode,
            observe_since: None,
            silence_logged: false,
        }
    }

    pub fn written(&mut self, port: &str, now: u64) {
        self.written_to = Some(port.to_owned());
        self.observe_since = Some(now);
        self.silence_logged = false;
    }

    pub fn disconnected(&mut self) {
        if self.observe_since.take().is_some() {
            tracing::warn!(
                command = "B1",
                id = self.id,
                "panel disconnected before next state"
            );
        }
    }

    pub fn observe(&mut self, now: u64, state: Option<&BoutState>) {
        let Some(since) = self.observe_since else {
            return;
        };
        let elapsed_ms = now.saturating_sub(since);
        if let Some(state) = state {
            tracing::info!(command = "B1", id = self.id, elapsed_ms,
                mode = ?state.mode, mode_matches = state.mode == self.intended,
                seconds = state.timer.total_seconds(), round = state.round,
                "first panel state after write, not an acknowledgement");
            self.observe_since = None;
        } else if elapsed_ms >= SILENCE_LOST_MS && !self.silence_logged {
            self.silence_logged = true;
            tracing::info!(
                command = "B1",
                id = self.id,
                elapsed_ms,
                "no state after write yet, an idle panel may stay silent"
            );
        }
    }
}

impl Shared {
    pub fn interrupt_setup(&mut self, reason: &'static str) {
        let category = self.setup_category;
        self.cancel_setup(reason);
        self.setup_category = category;
        self.setup_status = SetupStatus::Uncertain;
    }

    pub fn cancel_setup(&mut self, reason: &'static str) {
        if let Some(pending) = self.setup.take() {
            tracing::info!(command = "B1", id = pending.id, status = ?self.setup_status,
                reason, "panel command retired");
        }
        self.cancel_restore(reason);
        self.setup_status = SetupStatus::Idle;
        self.setup_category = None;
    }

    pub fn cancel_restore(&mut self, reason: &'static str) {
        if let Some(pending) = self.restore.take() {
            tracing::warn!(
                command = "B2",
                id = pending.id,
                reason,
                "panel restore cancelled"
            );
        }
    }

    pub fn waiting(&mut self, status: SetupStatus, reason: &'static str) {
        if self.setup_status != status {
            if let Some(pending) = self.setup.as_ref() {
                tracing::info!(
                    command = "B1",
                    id = pending.id,
                    ?status,
                    reason,
                    elapsed_ms = pending.queued_at.elapsed().as_millis() as u64,
                    "panel command waiting"
                );
                self.setup_status = status;
            }
        }
    }
}

pub(crate) fn write_logged(
    port: &mut dyn Port,
    name: &str,
    command: &'static str,
    id: u64,
    attempt: u32,
    queued_at: Instant,
    bytes: &[u8],
) -> io::Result<()> {
    let span = tracing::info_span!(
        "panel_write",
        command,
        id,
        attempt,
        port = port_label(name),
        len = bytes.len()
    );
    let _guard = span.enter();
    tracing::info!(
        queued_ms = queued_at.elapsed().as_millis() as u64,
        "panel write started"
    );
    let started = Instant::now();
    let result = port.write_all(bytes);
    let elapsed_ms = started.elapsed().as_millis() as u64;
    match &result {
        Ok(()) => tracing::info!(
            elapsed_ms,
            "panel write completed by driver, no ACK assumed"
        ),
        Err(e) => tracing::error!(elapsed_ms, kind = ?e.kind(), os_code = ?e.raw_os_error(),
            "panel write failed, no automatic retry"),
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_logging_allows_only_com_numbers() {
        assert_eq!(port_label("COM117"), "COM117");
        assert_eq!(port_label("com8"), "com8");
        for value in ["COM", "COM7\nother", "COM1-Иван", "имя", "/tmp/file"] {
            assert_eq!(port_label(value), "other");
        }
    }
}
