//! Import only journals that belong to results already recorded in the secretary database.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

use champ_bout::{Journal, OperatorAction, RecordBody, Side, UnixMillis, WinBy};
use champ_store::bout_journal::{self, journal_file_name};
use champ_store::{OutboxItem, Store};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

#[derive(Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub imported: usize,
    pub already_present: usize,
    pub missing: usize,
    pub conflicts: usize,
    pub invalid: usize,
    pub issues: Vec<ImportIssue>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct ImportIssue {
    division: i64,
    file: String,
    kind: IssueKind,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum IssueKind {
    Conflict,
    Invalid,
}

const MAX_REPORTED_ISSUES: usize = 30;
// The journal reader owns parsed records in memory. Bound the amount accepted from dropped
// media while leaving ample room for long bouts and revisions of their recording format.
const MAX_IMPORTED_JOURNAL_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Deserialize)]
struct Confirmation {
    winner: Side,
    by: WinBy,
}

#[derive(Deserialize)]
struct ResultEvidence {
    kind: String,
    confirmed: Option<Confirmation>,
}

enum Import {
    Imported,
    AlreadyPresent,
    Missing,
    Conflict,
    Invalid,
}

pub fn import(db: &Path, source: &Path) -> Result<ImportReport, String> {
    let store = Store::open_read_only(db).map_err(|error| error.to_string())?;
    let outbox = store.load_outbox().map_err(|error| error.to_string())?;
    let mut references = BTreeMap::<_, Vec<_>>::new();
    for row in &outbox {
        if !row.journal.is_empty() {
            references
                .entry((row.division.0, row.journal.as_str()))
                .or_default()
                .push(row);
        }
    }
    let source = source.canonicalize().map_err(|error| error.to_string())?;
    let destination =
        crate::mat::journals_dir(&db.canonicalize().map_err(|error| error.to_string())?);
    let mut report = ImportReport::default();
    for ((division, name), rows) in references {
        let Some((bout, started)) = journal_name(name) else {
            report.invalid += 1;
            continue;
        };
        let outcome = import_one(&source, &destination, division, name, bout, started, &rows)
            .map_err(|error| error.to_string())?;
        let issue = match outcome {
            Import::Imported => {
                report.imported += 1;
                None
            }
            Import::AlreadyPresent => {
                report.already_present += 1;
                None
            }
            Import::Missing => {
                report.missing += 1;
                None
            }
            Import::Conflict => {
                report.conflicts += 1;
                Some(IssueKind::Conflict)
            }
            Import::Invalid => {
                report.invalid += 1;
                Some(IssueKind::Invalid)
            }
        };
        if let Some(kind) = issue.filter(|_| report.issues.len() < MAX_REPORTED_ISSUES) {
            report.issues.push(ImportIssue {
                division,
                file: name.to_owned(),
                kind,
            });
        }
    }
    Ok(report)
}

/// Insist on the filename emitted by the mat. Besides binding the bout number, this rejects
/// alternate streams, separators, Windows device names and filenames with trailing aliases.
fn journal_name(name: &str) -> Option<(u16, UnixMillis)> {
    let (number, started) = name
        .strip_prefix("bout-")?
        .strip_suffix(".jnl")?
        .split_once('-')?;
    let bout = number.parse().ok()?;
    let started = UnixMillis(started.parse().ok()?);
    (name == journal_file_name(bout, started)).then_some((bout, started))
}

fn not_found(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound
}

fn regular_file(path: &Path) -> io::Result<Option<File>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() && path.canonicalize()? == path => {
            File::open(path).map(Some)
        }
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "journal file is not regular",
        )),
        Err(error) if not_found(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

fn import_one(
    source: &Path,
    destination: &Path,
    division: i64,
    name: &str,
    bout: u16,
    started: UnixMillis,
    rows: &[&OutboxItem],
) -> io::Result<Import> {
    let dir = division.to_string();
    let input = source.join(&dir).join(name);
    let target_dir = destination.join(&dir);
    let target = target_dir.join(name);

    let existing = match regular_file(&target) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::InvalidData => return Ok(Import::Conflict),
        Err(error) => return Err(error),
    };
    let Some(input) = (match regular_file(&input) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::InvalidData => return Ok(Import::Invalid),
        Err(error) => return Err(error),
    }) else {
        return Ok(if existing.is_some() {
            Import::AlreadyPresent
        } else {
            Import::Missing
        });
    };

    if let Some(existing) = existing {
        return compare(existing, input);
    }
    if input.metadata()?.len() > MAX_IMPORTED_JOURNAL_BYTES {
        return Ok(Import::Invalid);
    }
    // Refuse redirected destination directories, including junctions. Use the tournament's
    // canonical parent, and never create, overwrite or copy through a redirected journal folder.
    match ensure_directory(destination).and_then(|_| ensure_directory(&target_dir)) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::InvalidData => return Ok(Import::Conflict),
        Err(error) => return Err(error),
    }
    let mut temp = NamedTempFile::new_in(&target_dir)?;
    let copied = io::copy(
        &mut input.take(MAX_IMPORTED_JOURNAL_BYTES + 1),
        temp.as_file_mut(),
    )?;
    if copied > MAX_IMPORTED_JOURNAL_BYTES || !valid_journal(temp.path(), bout, started, rows) {
        return Ok(Import::Invalid);
    }
    temp.as_file().sync_all()?;
    match temp.persist_noclobber(&target) {
        Ok(_) => Ok(Import::Imported),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            match regular_file(&target)? {
                Some(existing) => compare(existing, error.file.reopen()?),
                None => Err(error.error),
            }
        }
        Err(error) => Err(error.error),
    }
}

fn ensure_directory(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    if path.canonicalize()? == path && fs::symlink_metadata(path)?.is_dir() {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "journal directory is redirected",
        ))
    }
}

fn compare(a: File, b: File) -> io::Result<Import> {
    let mut remaining = a.metadata()?.len();
    if remaining != b.metadata()?.len() {
        return Ok(Import::Conflict);
    }
    let mut a = BufReader::new(a);
    let mut b = BufReader::new(b);
    let mut left = [0; 8192];
    let mut right = [0; 8192];
    while remaining > 0 {
        let len = remaining.min(left.len() as u64) as usize;
        a.read_exact(&mut left[..len])?;
        b.read_exact(&mut right[..len])?;
        if left[..len] != right[..len] {
            return Ok(Import::Conflict);
        }
        remaining -= len as u64;
    }
    if !a.fill_buf()?.is_empty() || !b.fill_buf()?.is_empty() {
        return Ok(Import::Conflict);
    }
    Ok(Import::AlreadyPresent)
}

fn valid_journal(path: &Path, bout: u16, started: UnixMillis, rows: &[&OutboxItem]) -> bool {
    let Ok(records) = bout_journal::read_complete(path) else {
        return false;
    };
    let Ok(journal) = Journal::replay(records) else {
        return false;
    };
    let Some(first) = journal.records().first() else {
        return false;
    };
    if !matches!(&first.body, RecordBody::Setup(setup) if setup.bout_number == bout && setup.validate().is_ok())
    {
        return false;
    }
    let Some((at, winner, by)) =
        journal
            .records()
            .iter()
            .rev()
            .find_map(|record| match &record.body {
                RecordBody::Operator(OperatorAction::WinnerConfirmed { winner, by }) => {
                    Some((record.at, *winner, *by))
                }
                _ => None,
            })
    else {
        return false;
    };
    // A recovered journal may have a later filename; a journal reopened to complete its
    // confirmation can likewise carry a later confirmation timestamp. Require the exact
    // result timestamp, or a matching original filename timestamp and confirmed outcome.
    rows.iter().any(|row| {
        let Ok(result) = serde_json::from_str::<ResultEvidence>(&row.payload_json) else {
            return false;
        };
        if result.kind == "cancelled" {
            return false;
        }
        match result.confirmed {
            Some(confirmed) if (confirmed.winner, confirmed.by) == (winner, by) => {
                row.at == at
                    || (started
                        .0
                        .checked_sub(first.at.0)
                        .is_some_and(|delta| (0..1_000).contains(&delta))
                        && row.at <= at)
            }
            None => row.at == at,
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_bout::{BoutSetup, RoundPreset};
    use champ_store::bout_journal::JournalWriter;

    const NAME: &str = "bout-00001-1000.jnl";
    const CONFIRMED: &str = r#"{"kind":"decided","confirmed":{"winner":"Red","by":"Votes"}}"#;

    fn create_store(root: &Path) -> std::path::PathBuf {
        let path = root.join("cup.champ");
        drop(Store::open(&path).unwrap());
        path
    }

    fn reference(db: &Path, id: &str, division: i64, name: &str, at: i64, result: &str) {
        let connection = rusqlite::Connection::open(db).unwrap();
        connection
            .execute(
                "INSERT INTO mat_outbox (id, \"at\", division_id, bout, attempt_seq, journal, payload_json)
                 VALUES (?1, ?2, ?3, '1:0', 1, ?4, ?5)",
                (id, at, division, name, result),
            )
            .unwrap();
    }

    fn write_journal(
        root: &Path,
        division: i64,
        bout: u16,
        started: i64,
        at: i64,
        winner: Side,
    ) -> std::path::PathBuf {
        let path = root.join(division.to_string()).join(NAME);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut journal = Journal::new();
        let mut setup = BoutSetup::sparring(RoundPreset {
            seconds: 60,
            rounds: 1,
        });
        setup.bout_number = bout;
        journal.record_setup(UnixMillis(started), setup);
        journal.record_operator(
            UnixMillis(started),
            OperatorAction::BoutSelected { bout_number: bout },
        );
        journal.record_operator(
            UnixMillis(at),
            OperatorAction::WinnerConfirmed {
                winner,
                by: WinBy::Votes,
            },
        );
        let mut writer = JournalWriter::create(&path).unwrap();
        for record in journal.records() {
            writer.append(record).unwrap();
        }
        path
    }

    #[test]
    fn import_copies_only_linked_journals_and_can_be_repeated_without_changing_results() {
        let root = tempfile::tempdir().unwrap();
        let db = create_store(root.path());
        let source = root.path().join("mat.champ.journals");
        reference(&db, "round", 17, NAME, 2000, CONFIRMED);
        reference(&db, "decision", 17, NAME, 2000, CONFIRMED);
        reference(&db, "other", 18, NAME, 2000, CONFIRMED);
        let journal = write_journal(&source, 17, 1, 1000, 2000, Side::Red);
        write_journal(&source, 999, 1, 1000, 2000, Side::Red);
        let original_db = fs::read(&db).unwrap();
        let original_file = fs::read(&journal).unwrap();

        let report = import(&db, &source).unwrap();
        assert_eq!(
            report,
            ImportReport {
                imported: 1,
                missing: 1,
                ..ImportReport::default()
            }
        );
        let destination = crate::mat::journals_dir(&db);
        assert_eq!(
            fs::read(destination.join("17").join(NAME)).unwrap(),
            original_file
        );
        assert!(!destination.join("999").exists());
        assert_eq!(
            import(&db, &source).unwrap(),
            ImportReport {
                already_present: 1,
                missing: 1,
                ..ImportReport::default()
            }
        );
        assert_eq!(fs::read(&db).unwrap(), original_db);
        assert_eq!(fs::read(&journal).unwrap(), original_file);
    }

    #[test]
    fn import_preserves_conflicts_and_rejects_wrong_result_wrong_bout_and_torn_tail() {
        let root = tempfile::tempdir().unwrap();
        let db = create_store(root.path());
        let source = root.path().join("mat.champ.journals");
        for division in 11..=14 {
            reference(&db, &division.to_string(), division, NAME, 2000, CONFIRMED);
        }
        reference(&db, "unsafe", 15, "../foreign.jnl", 2000, CONFIRMED);
        let destination = crate::mat::journals_dir(&db);
        let retained = write_journal(&destination, 11, 1, 1000, 2000, Side::Red);
        let retained_bytes = fs::read(&retained).unwrap();
        let conflict = write_journal(&source, 11, 1, 1000, 2000, Side::Blue);
        let conflict_bytes = fs::read(&conflict).unwrap();
        write_journal(&source, 12, 1, 1000, 2000, Side::Blue);
        write_journal(&source, 13, 2, 1000, 2000, Side::Red);
        let torn = write_journal(&source, 14, 1, 1000, 2000, Side::Red);
        use std::io::Write;
        fs::OpenOptions::new()
            .append(true)
            .open(torn)
            .unwrap()
            .write_all(b"bad")
            .unwrap();

        let report = import(&db, &source).unwrap();
        assert_eq!(
            (
                report.imported,
                report.conflicts,
                report.invalid,
                report.issues.len()
            ),
            (0, 1, 4, 4)
        );
        assert_eq!(
            report.issues[0],
            ImportIssue {
                division: 11,
                file: NAME.into(),
                kind: IssueKind::Conflict
            }
        );
        assert_eq!(fs::read(retained).unwrap(), retained_bytes);
        assert_eq!(fs::read(conflict).unwrap(), conflict_bytes);
        for division in 12..=15 {
            assert!(!destination.join(division.to_string()).join(NAME).exists());
        }
    }

    #[test]
    fn an_oversize_file_does_not_block_smaller_imports() {
        let root = tempfile::tempdir().unwrap();
        let db = create_store(root.path());
        let source = root.path().join("mat.champ.journals");
        reference(&db, "oversize", 11, NAME, 2000, CONFIRMED);
        reference(&db, "valid", 12, NAME, 2000, CONFIRMED);
        let oversize = write_journal(&source, 11, 1, 1000, 2000, Side::Red);
        fs::OpenOptions::new()
            .write(true)
            .open(oversize)
            .unwrap()
            .set_len(MAX_IMPORTED_JOURNAL_BYTES + 1)
            .unwrap();
        write_journal(&source, 12, 1, 1000, 2000, Side::Red);
        let report = import(&db, &source).unwrap();
        assert_eq!((report.imported, report.invalid), (1, 1));
    }

    #[test]
    fn accepts_delayed_confirmation_on_original_filename_and_reports_missing_sources() {
        let root = tempfile::tempdir().unwrap();
        let db = create_store(root.path());
        let source = root.path().join("mat.champ.journals");
        let empty_source = root.path().join("empty.champ.journals");
        fs::create_dir(&empty_source).unwrap();
        reference(&db, "recovered", 17, NAME, 2000, CONFIRMED);
        reference(&db, "renamed", 18, NAME, 2000, CONFIRMED);
        write_journal(&source, 17, 1, 1000, 2400, Side::Red);
        write_journal(&source, 18, 1, 1100, 2400, Side::Red);
        let report = import(&db, &source).unwrap();
        assert_eq!((report.imported, report.invalid), (1, 1));
        let report = import(&db, &empty_source).unwrap();
        assert_eq!((report.already_present, report.missing), (1, 1));
    }
}
