//! Reopening a mat after a crash, and the journal file brought back after the disk failed. Only
//! files and outbox rows are read here; the session decides what the operator sees.

use std::io;
use std::path::{Path, PathBuf};

use champ_bout::{BoutState, Journal, OperatorAction, RecordBody, Side, WinBy};
use champ_store::bout_journal::{self, JournalWriter};
use champ_store::OutboxItem;
use serde::Serialize;

/// What stops the operator's eye, one at a time; `MatSession::banner` picks the first that holds,
/// in this order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Banner {
    /// «Журнал боя не пишется»: the result cannot be confirmed until the file is back.
    JournalFailed,
    /// «Прибор перезапустился. Продолжить бой вручную с последнего состояния»: `last` is the board
    /// before the power went, which `TakeOverManually` brings back.
    DeviceRestarted { last: BoutState },
    /// «Нет связи с прибором»: the bout stays on the board.
    LinkLost,
    /// The program was restarted on a bout on the board. `damaged` is the old journal kept under
    /// a new name when it could not be read: the bout goes on in a new journal from the box's
    /// next frame.
    Resumed { damaged: Option<PathBuf> },
}

/// The journal of the bout on the board, as found after a restart.
pub(crate) enum Found {
    /// Read whole, a torn tail dropped; the writer at its end, or the error of opening it.
    Read {
        journal: Journal,
        writer: io::Result<JournalWriter>,
    },
    /// A bad record with more after it: the file is kept as `kept`, never written again.
    Damaged { kept: PathBuf },
    /// No file to read.
    Missing,
}

pub(crate) fn find_journal(path: &Path) -> Found {
    let report = match bout_journal::read(path) {
        Ok(report) => report,
        Err(e) if e.kind() == io::ErrorKind::InvalidData => return damaged(path),
        Err(_) => return Found::Missing,
    };
    match Journal::replay(report.records) {
        Ok(journal) => Found::Read {
            journal,
            writer: JournalWriter::open_append(path),
        },
        Err(_) => damaged(path),
    }
}

fn damaged(path: &Path) -> Found {
    // A rename that fails leaves the file where it is: a new journal has a name of its own.
    let kept = keep_damaged(path).unwrap_or_else(|_| path.to_path_buf());
    Found::Damaged { kept }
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
/// does not hold yet written to it. A file that is not the start of `journal` is kept as damaged
/// and the whole journal written anew.
pub(crate) fn reopen_writer(path: &Path, journal: &Journal) -> io::Result<JournalWriter> {
    if path.exists() {
        match bout_journal::read(path) {
            Ok(report) if journal.records().starts_with(&report.records) => {
                let mut writer = JournalWriter::open_append(path)?;
                for record in &journal.records()[report.records.len()..] {
                    writer.append(record)?;
                }
                return Ok(writer);
            }
            Ok(_) => {
                keep_damaged(path)?;
            }
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                keep_damaged(path)?;
            }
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
    Ok(writer)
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

/// The winner and ground confirmed in a closed journal file; `None` when it cannot be read or
/// holds no standing confirmation.
pub(crate) fn confirmed_in(path: &Path) -> Option<(Side, WinBy)> {
    let report = bout_journal::read(path).ok()?;
    last_word(&Journal::replay(report.records).ok()?).flatten()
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
        .find(|i| cancelled_ids(&i.payload_json).is_none())
        .filter(|i| !cancelled.contains(&i.id))
}
