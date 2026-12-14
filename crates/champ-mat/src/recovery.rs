//! Reopening a mat after a crash, and the journal file brought back after the disk failed. Only
//! files, journals and outbox rows are handled here; the session decides what the operator sees.

use std::io;
use std::path::{Path, PathBuf};

use champ_bout::{
    BoutState, Journal, JournalRecord, LinkEvent, OperatorAction, RecordBody, ReplayError, Side,
    UnixMillis, WinBy,
};
use champ_store::bout_journal::{self, JournalWriter};
use champ_store::OutboxItem;
use serde::{Deserialize, Serialize};

use crate::session::board_idle;

/// What stops the operator's eye, one at a time; `MatSession::banner` picks the first that holds,
/// in this order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Banner {
    /// «Журнал боя не пишется»: the result cannot be confirmed until the file is back. Also while
    /// a confirmed result's journal is behind its saved result.
    JournalFailed,
    /// «Прибор перезапустился. Продолжить бой вручную с последнего состояния»: `last` is the board
    /// before the power went, which `TakeOverManually` brings back.
    DeviceRestarted { last: BoutState },
    /// «Нет связи с прибором»: the bout stays on the board.
    LinkLost,
    /// The program was restarted on a bout on the board. `damaged` is the old journal when it
    /// could not be read to its end: the bout goes on in a new journal from its good records.
    Resumed { damaged: Option<DamagedJournal> },
    /// The bout's journal file, back after a failure, was not the start of the bout's journal: it
    /// was kept under a new name and the whole journal written anew. Nothing was lost.
    JournalDamaged(DamagedJournal),
}

/// A journal file that is never written again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DamagedJournal {
    /// Its new name; its own name when the rename failed.
    pub kept: PathBuf,
    /// The `seq` of the first record the new journal does not hold, `None` when it holds them all.
    /// `Some(0)` for a journal that was not there at all: `kept` is where it was looked for.
    pub lost_from: Option<u64>,
}

/// The journal of the bout on the board, as found after a restart.
pub(crate) enum Found {
    /// Read whole, a torn tail dropped; the writer at its end, or the error of opening it.
    Read {
        journal: Journal,
        writer: io::Result<JournalWriter>,
    },
    /// A bad record with more after it, or records that do not replay: the file is kept under a
    /// new name, and `journal` holds the good records before the damage.
    Damaged {
        journal: Journal,
        damaged: DamagedJournal,
    },
    /// No file to read.
    Missing,
}

pub(crate) fn find_journal(path: &Path) -> Found {
    let Ok((records, damage)) = bout_journal::read_until_damage(path) else {
        return Found::Missing;
    };
    let whole = records.len();
    let journal = valid_prefix(records);
    if damage.is_none() && journal.records().len() == whole {
        return Found::Read {
            writer: JournalWriter::open_append(path),
            journal,
        };
    }
    let lost_from = Some(journal.records().len() as u64 + 1);
    // A rename that fails leaves the file where it is: a new journal has a name of its own.
    let kept = keep_damaged(path).unwrap_or_else(|_| path.to_path_buf());
    Found::Damaged {
        journal,
        damaged: DamagedJournal { kept, lost_from },
    }
}

/// The longest start of `records` that replays.
pub(crate) fn valid_prefix(mut records: Vec<JournalRecord>) -> Journal {
    loop {
        let keep = match Journal::replay(records.clone()) {
            Ok(journal) => return journal,
            Err(ReplayError::SeqGap { expected, .. }) => expected - 1,
            Err(ReplayError::SnapshotBeforeSetup { seq } | ReplayError::DiffMismatch { seq }) => {
                seq - 1
            }
        };
        records.truncate(usize::try_from(keep).unwrap_or(0));
    }
}

/// Renames `bout-...jnl` to `bout-...jnl.damaged`, or `.damaged-2` and on when that is taken.
fn keep_damaged(path: &Path) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    for n in 1..=DAMAGED_NAME_TRIES {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!("-{n}")
        };
        let kept = path.with_file_name(format!("{name}.damaged{suffix}"));
        if !kept.exists() {
            std::fs::rename(path, &kept)?;
            return Ok(kept);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free name for the damaged journal",
    ))
}

const DAMAGED_NAME_TRIES: u32 = 1_000;

/// A writer for the bout's journal file after a failure, with every record of `journal` the file
/// does not hold yet written to it. A file that is not the start of `journal` is kept as damaged,
/// its new name returned, and the whole journal written anew.
pub(crate) fn reopen_writer(
    path: &Path,
    journal: &Journal,
) -> io::Result<(JournalWriter, Option<PathBuf>)> {
    let mut kept = None;
    if path.exists() {
        match bout_journal::read(path) {
            Ok(report) if journal.records().starts_with(&report.records) => {
                let mut writer = JournalWriter::open_append(path)?;
                for record in &journal.records()[report.records.len()..] {
                    writer.append(record)?;
                }
                return Ok((writer, None));
            }
            Ok(_) => kept = Some(keep_damaged(path)?),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => kept = Some(keep_damaged(path)?),
            Err(e) => return Err(e),
        }
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut writer = JournalWriter::create(path)?;
    for record in journal.records() {
        writer.append(record)?;
    }
    Ok((writer, kept))
}

/// The later of a confirmation and a cancellation in a journal, as `Journal::protocol` reads it.
pub(crate) fn last_word(journal: &Journal) -> Option<Option<(Side, WinBy)>> {
    journal.records().iter().rev().find_map(|r| match &r.body {
        RecordBody::Operator(OperatorAction::WinnerConfirmed { winner, by }) => {
            Some(Some((*winner, *by)))
        }
        RecordBody::Operator(OperatorAction::ResultCancelled) => Some(None),
        _ => None,
    })
}

fn read_journal(path: &Path) -> Option<Journal> {
    let report = bout_journal::read(path).ok()?;
    Journal::replay(report.records).ok()
}

/// The winner and ground confirmed in a closed journal file; `None` when it cannot be read or
/// holds no standing confirmation.
pub(crate) fn confirmed_in(path: &Path) -> Option<(Side, WinBy)> {
    last_word(&read_journal(path)?).flatten()
}

/// A closed journal whose result was saved and whose confirmation never reached it (a crash or a
/// failed write between the two) gets its `WinnerConfirmed` now. A journal that has its last word
/// already, or that cannot be read, is left as it is. When the write fails, the journal with its
/// confirmation in memory comes back with the error, for a later try.
pub(crate) fn complete_confirmation(
    path: &Path,
    (winner, by): (Side, WinBy),
    now: UnixMillis,
) -> Result<(), (Journal, io::Error)> {
    let Some(mut journal) = read_journal(path) else {
        return Ok(());
    };
    if last_word(&journal).is_some() {
        return Ok(());
    }
    let record = journal
        .record_operator(now, OperatorAction::WinnerConfirmed { winner, by })
        .clone();
    JournalWriter::open_append(path)
        .and_then(|mut writer| writer.append(&record))
        .map_err(|e| (journal, e))
}

/// A closed journal whose result was taken back in the outbox and whose `ResultCancelled` never
/// reached it (the cancellation is saved first) gets it now. A journal whose last word is a
/// cancellation already, or that cannot be read, is left as it is.
pub(crate) fn complete_cancellation(path: &Path, now: UnixMillis) -> io::Result<()> {
    let Some(mut journal) = read_journal(path) else {
        return Ok(());
    };
    if last_word(&journal) == Some(None) {
        return Ok(());
    }
    let record = journal
        .record_operator(now, OperatorAction::ResultCancelled)
        .clone();
    JournalWriter::open_append(path)?.append(&record)
}

/// The journals named by the outbox's cancellation rows, each once.
pub(crate) fn cancelled_journals(outbox: &[OutboxItem]) -> Vec<&OutboxItem> {
    let mut rows: Vec<&OutboxItem> = Vec::new();
    for item in outbox {
        let cancellation = cancelled_ids(&item.payload_json).is_some() && !item.journal.is_empty();
        let seen = rows
            .iter()
            .any(|r| r.division == item.division && r.journal == item.journal);
        if cancellation && !seen {
            rows.push(item);
        }
    }
    rows
}

/// Every result row of the outbox that still stands, one per journal: the results whose journals
/// must hold their confirmation.
pub(crate) fn standing_results(outbox: &[OutboxItem]) -> Vec<&OutboxItem> {
    let cancelled: Vec<String> = outbox
        .iter()
        .filter_map(|i| cancelled_ids(&i.payload_json))
        .flatten()
        .collect();
    let mut rows: Vec<&OutboxItem> = Vec::new();
    for item in outbox.iter().filter(|i| !scored(&i.payload_json)) {
        let standing = cancelled_ids(&item.payload_json).is_none() && !cancelled.contains(&item.id);
        let seen = rows
            .iter()
            .any(|r| r.division == item.division && r.journal == item.journal);
        if standing && !seen {
            rows.push(item);
        }
    }
    rows
}

#[derive(Serialize, Deserialize)]
struct ConfirmedAs {
    winner: Side,
    by: WinBy,
}

/// A result row's payload with the operator's confirmation in it, so that a journal the
/// confirmation never reached can be completed from the outbox.
pub(crate) fn with_confirmation(
    payload: &str,
    winner: Side,
    by: WinBy,
) -> Result<String, serde_json::Error> {
    let mut value: serde_json::Value = serde_json::from_str(payload)?;
    value["confirmed"] = serde_json::to_value(ConfirmedAs { winner, by })?;
    serde_json::to_string(&value)
}

/// The confirmation a result row carries; `None` for a row written before it was carried.
pub(crate) fn confirmation_of(payload: &str) -> Option<(Side, WinBy)> {
    let value: serde_json::Value = serde_json::from_str(payload).ok()?;
    let c: ConfirmedAs = serde_json::from_value(value.get("confirmed")?.clone()).ok()?;
    Some((c.winner, c.by))
}

/// The ids a cancellation row takes back; `None` for a row that is no cancellation.
pub(crate) fn cancelled_ids(payload: &str) -> Option<Vec<String>> {
    let value: serde_json::Value = serde_json::from_str(payload).ok()?;
    if value["kind"] != "cancelled" {
        return None;
    }
    Some(
        value["cancels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|id| id.as_str().map(str::to_string))
            .collect(),
    )
}

/// The newest result row of the outbox when it still stands: the result an undo takes back. A
/// newest result that was cancelled leaves nothing to undo, as in the session that cancelled it.
/// Rows are only read: a cancellation's id holds the time it was made, so no row is ever written
/// again from a journal.
pub(crate) fn last_result(outbox: &[OutboxItem]) -> Option<&OutboxItem> {
    let cancelled: Vec<String> = outbox
        .iter()
        .filter_map(|i| cancelled_ids(&i.payload_json))
        .flatten()
        .collect();
    outbox
        .iter()
        .rev()
        .find(|i| cancelled_ids(&i.payload_json).is_none() && !scored(&i.payload_json))
        .filter(|i| !cancelled.contains(&i.id))
}

/// A scored event's row, which is no bout's result.
fn scored(payload: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(payload)
        .ok()
        .and_then(|value| value["kind"].as_str().map(str::to_string))
        .is_some_and(|kind| crate::results::SCORED_KINDS.contains(&kind.as_str()))
}

/// The bout goes on on this board: the timer runs or something is on the cards.
pub(crate) fn going_on(state: &BoutState) -> bool {
    state.flags.main_timer_running || !board_idle(state)
}

/// A power cut not taken over yet: the last board the bout went on in, and the index of the first
/// `Restarted` after it. Later restarts (a flicker) and their power-on boards do not move it.
pub(crate) fn pending_restart(journal: &Journal) -> Option<(BoutState, usize)> {
    let records = journal.records();
    let (at, state) = records
        .iter()
        .enumerate()
        .rev()
        .find_map(|(i, r)| match &r.body {
            RecordBody::Snapshot { state, .. } if going_on(state) => Some((i, state.clone())),
            _ => None,
        })?;
    // Resuming with unchanged cards does not require a second snapshot.
    // A later process restart must not offer that same power cut again.
    let from = records[at..]
        .iter()
        .rposition(|r| {
            matches!(
                r.body,
                RecordBody::Operator(OperatorAction::PanelResumed { .. })
            )
        })
        .map_or(at, |offset| at + offset + 1);
    let restart = records[from..]
        .iter()
        .position(|r| matches!(r.body, RecordBody::Link(LinkEvent::Restarted)))?;
    Some((state, from + restart))
}

/// The journal manual entry takes over from: its first `until` records without the restarts, so
/// that `ManualDevice::take_over` restores the last board in them, whatever restarts came before.
pub(crate) fn journal_for_take_over(journal: &Journal, until: usize) -> Journal {
    let mut out = Journal::new();
    for r in &journal.records()[..until.min(journal.records().len())] {
        match &r.body {
            RecordBody::Setup(setup) => {
                out.record_setup(r.at, setup.clone());
            }
            RecordBody::Snapshot { state, .. } => {
                out.record_snapshot(r.at, state.clone());
            }
            RecordBody::Operator(action) => {
                out.record_operator(r.at, action.clone());
            }
            RecordBody::Link(LinkEvent::Restarted) => {}
            RecordBody::Link(event) => {
                out.record_link(r.at, event.clone());
            }
            RecordBody::Sound(cue) => {
                out.record_sound(r.at, *cue);
            }
            RecordBody::DeviceRaw(raw) => {
                out.record_device_raw(r.at, raw.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_bout::{BoutSetup, Mode, ROUND_PRESETS};

    fn journal(snapshots: usize) -> Journal {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1), BoutSetup::sparring(ROUND_PRESETS[0]));
        for i in 0..snapshots {
            let mut s = BoutState::blank(Mode::Sparring);
            s.red.points[0] = u8::try_from(i).unwrap();
            j.record_snapshot(UnixMillis(2 + i as i64), s);
        }
        j
    }

    fn write(path: &Path, records: &[JournalRecord]) {
        let mut w = JournalWriter::create(path).unwrap();
        for r in records {
            w.append(r).unwrap();
        }
    }

    #[test]
    fn reopen_writer_writes_what_the_file_misses_after_a_torn_half_record() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bout.jnl");
        let full = journal(4);
        let n = full.records().len() - 2;
        write(&path, &full.records()[..n]);
        // Half of the next record, as a failed write leaves it.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.extend_from_slice(&[60, 0, 0, 0, 1, 2, 3, 4, 0x7b]);
        std::fs::write(&path, bytes).unwrap();

        let (writer, kept) = reopen_writer(&path, &full).unwrap();
        drop(writer);
        assert_eq!(kept, None);
        let report = bout_journal::read(&path).unwrap();
        assert!(!report.torn_tail);
        assert_eq!(report.records, full.records());
    }

    #[test]
    fn reopen_writer_keeps_a_file_that_is_not_the_journals_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bout.jnl");
        let other = journal(1);
        let mut moved = other.clone();
        let mut s = BoutState::blank(Mode::Sparring);
        s.blue.points[0] = 9;
        moved.record_snapshot(UnixMillis(50), s);
        write(&path, journal(3).records());
        let before = std::fs::read(&path).unwrap();

        let (writer, kept) = reopen_writer(&path, &moved).unwrap();
        drop(writer);
        let kept = kept.unwrap();
        assert_eq!(std::fs::read(&kept).unwrap(), before);
        assert_eq!(bout_journal::read(&path).unwrap().records, moved.records());
    }

    #[test]
    fn a_flicker_after_the_cut_does_not_move_the_board_to_take_over_from() {
        let mut j = journal(3);
        let last = j.last_state().unwrap().clone();
        let blank = BoutState::blank(Mode::Sparring);
        j.record_link(UnixMillis(10), LinkEvent::Restarted);
        j.record_snapshot(UnixMillis(11), blank.clone());
        j.record_link(UnixMillis(12), LinkEvent::Restarted);
        j.record_snapshot(UnixMillis(13), blank);
        let (state, at) = pending_restart(&j).unwrap();
        assert_eq!(state, last);
        let cut = journal_for_take_over(&j, at);
        assert_eq!(cut.last_state(), Some(&last));
        assert_eq!(cut.state_before_restart(), Some(&last));
    }
}
