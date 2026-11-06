//! Append-only bout journal file.
//!
//! Layout: the 8 magic bytes, then records of `u32 LE len`, `u32 LE crc32(json)`, `json`.
//! Every append is flushed to disk before it returns. After a power loss the file may end in
//! a partial record, a record with a wrong checksum, or zero bytes added by the file system;
//! all of these are a torn tail and are dropped. A bad record followed by more data is
//! corruption and is reported, never skipped.

use champ_bout::{JournalRecord, UnixMillis};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

pub const JOURNAL_MAGIC: &[u8; 8] = b"CHTKJNL1";

const HEADER_LEN: usize = 8;
const MAX_RECORD_LEN: u32 = 16 * 1024 * 1024;

pub fn journal_file_name(bout_number: u16, started: UnixMillis) -> String {
    format!("bout-{bout_number:05}-{}.jnl", started.0)
}

pub struct JournalWriter {
    file: File,
}

impl JournalWriter {
    /// Fails with `AlreadyExists` when the file is there.
    pub fn create(path: &Path) -> io::Result<JournalWriter> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        file.write_all(JOURNAL_MAGIC)?;
        file.sync_all()?;
        Ok(JournalWriter { file })
    }

    /// Validates the file, cuts off a torn tail and positions at the end.
    pub fn open_append(path: &Path) -> io::Result<JournalWriter> {
        let mut file = OpenOptions::new().read(true).write(true).open(path)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let scan = scan(&bytes)?;
        if bytes.len() < JOURNAL_MAGIC.len() {
            file.set_len(0)?;
            file.seek(SeekFrom::Start(0))?;
            file.write_all(JOURNAL_MAGIC)?;
            file.sync_all()?;
        } else if scan.torn_tail {
            file.set_len(scan.valid_len as u64)?;
            file.sync_all()?;
        }
        file.seek(SeekFrom::End(0))?;
        Ok(JournalWriter { file })
    }

    pub fn append(&mut self, rec: &JournalRecord) -> io::Result<()> {
        let json = serde_json::to_vec(rec).map_err(io::Error::other)?;
        let len = u32::try_from(json.len())
            .ok()
            .filter(|len| *len <= MAX_RECORD_LEN)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "record too large"))?;
        let mut buf = Vec::with_capacity(HEADER_LEN + json.len());
        buf.extend_from_slice(&len.to_le_bytes());
        buf.extend_from_slice(&crc32fast::hash(&json).to_le_bytes());
        buf.extend_from_slice(&json);
        self.file.write_all(&buf)?;
        self.file.sync_data()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadReport {
    pub records: Vec<JournalRecord>,
    pub torn_tail: bool,
}

pub fn read(path: &Path) -> io::Result<ReadReport> {
    let bytes = std::fs::read(path)?;
    let scan = scan(&bytes)?;
    Ok(ReadReport {
        records: scan.records,
        torn_tail: scan.torn_tail,
    })
}

struct Scan {
    records: Vec<JournalRecord>,
    /// Length of the part of the file that holds only whole, valid records.
    valid_len: usize,
    torn_tail: bool,
}

fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

fn scan(bytes: &[u8]) -> io::Result<Scan> {
    let magic_len = JOURNAL_MAGIC.len();
    if bytes.len() < magic_len {
        return if JOURNAL_MAGIC.starts_with(bytes) {
            Ok(Scan {
                records: Vec::new(),
                valid_len: 0,
                torn_tail: true,
            })
        } else {
            Err(invalid("bad journal magic"))
        };
    }
    if &bytes[..magic_len] != JOURNAL_MAGIC {
        return Err(invalid("bad journal magic"));
    }
    let mut records = Vec::new();
    let mut pos = magic_len;
    let mut torn_tail = false;
    while pos < bytes.len() {
        let rest = &bytes[pos..];
        if rest.len() < HEADER_LEN {
            torn_tail = true;
            break;
        }
        let len = u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]);
        let crc = u32::from_le_bytes([rest[4], rest[5], rest[6], rest[7]]);
        if len == 0 && crc == 0 {
            if rest.iter().all(|b| *b == 0) {
                torn_tail = true;
                break;
            }
            return Err(invalid("empty record inside the journal"));
        }
        if len > MAX_RECORD_LEN {
            return Err(invalid("record length out of range"));
        }
        let end = HEADER_LEN + len as usize;
        if rest.len() < end {
            torn_tail = true;
            break;
        }
        let body = &rest[HEADER_LEN..end];
        if crc32fast::hash(body) != crc {
            if rest.len() == end {
                torn_tail = true;
                break;
            }
            return Err(invalid("checksum mismatch inside the journal"));
        }
        let rec = serde_json::from_slice(body).map_err(|_| invalid("unreadable record"))?;
        records.push(rec);
        pos += end;
    }
    Ok(Scan {
        records,
        valid_len: pos,
        torn_tail,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_bout::{BoutState, Journal, Mode};
    use std::io::ErrorKind;
    use std::path::PathBuf;

    fn recs(n: usize) -> Vec<JournalRecord> {
        let mut j = Journal::new();
        for i in 0..n {
            j.record_snapshot(
                UnixMillis(1_000 + i as i64),
                BoutState::blank(Mode::Sparring),
            );
        }
        j.records().to_vec()
    }

    fn written(n: usize) -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("Ковёр 3").join("bout.jnl");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut w = JournalWriter::create(&p).unwrap();
        for r in recs(n) {
            w.append(&r).unwrap();
        }
        (d, p)
    }

    /// Byte offset where each record starts, followed by the end of the file.
    fn offsets(bytes: &[u8]) -> Vec<usize> {
        let mut at = vec![8];
        while *at.last().unwrap() < bytes.len() {
            let p = *at.last().unwrap();
            let len = u32::from_le_bytes(bytes[p..p + 4].try_into().unwrap()) as usize;
            at.push(p + 8 + len);
        }
        at
    }

    fn kind(r: io::Result<ReadReport>) -> ErrorKind {
        r.unwrap_err().kind()
    }

    #[test]
    fn append_then_read_round_trips() {
        let (_d, p) = written(5);
        let rep = read(&p).unwrap();
        assert_eq!(rep.records, recs(5));
        assert!(!rep.torn_tail);
    }

    #[test]
    fn empty_journal_reads_as_no_records() {
        let (_d, p) = written(0);
        let rep = read(&p).unwrap();
        assert!(rep.records.is_empty());
        assert!(!rep.torn_tail);
    }

    #[test]
    fn torn_last_record_is_dropped_earlier_kept() {
        let (_d, p) = written(3);
        let bytes = std::fs::read(&p).unwrap();
        std::fs::write(&p, &bytes[..bytes.len() - 7]).unwrap();
        let rep = read(&p).unwrap();
        assert_eq!(rep.records.len(), 2);
        assert!(rep.torn_tail);
        let mut w = JournalWriter::open_append(&p).unwrap();
        w.append(&recs(4)[3]).unwrap();
        drop(w);
        let rep = read(&p).unwrap();
        assert_eq!(rep.records.len(), 3);
        assert!(!rep.torn_tail);
        assert_eq!(rep.records[2].seq, 4);
    }

    #[test]
    fn open_append_truncates_the_torn_tail_on_disk() {
        let (_d, p) = written(3);
        let bytes = std::fs::read(&p).unwrap();
        let ends = offsets(&bytes);
        std::fs::write(&p, &bytes[..bytes.len() - 7]).unwrap();
        drop(JournalWriter::open_append(&p).unwrap());
        assert_eq!(std::fs::metadata(&p).unwrap().len() as usize, ends[2]);
    }

    #[test]
    fn torn_header_only_is_dropped() {
        let (_d, p) = written(3);
        let bytes = std::fs::read(&p).unwrap();
        let ends = offsets(&bytes);
        std::fs::write(&p, &bytes[..ends[2] + 3]).unwrap();
        let rep = read(&p).unwrap();
        assert_eq!(rep.records.len(), 2);
        assert!(rep.torn_tail);
    }

    #[test]
    fn crc_mismatch_in_the_last_record_is_a_torn_tail() {
        let (_d, p) = written(3);
        let mut bytes = std::fs::read(&p).unwrap();
        let n = bytes.len();
        bytes[n - 2] ^= 0x55;
        std::fs::write(&p, &bytes).unwrap();
        let rep = read(&p).unwrap();
        assert_eq!(rep.records.len(), 2);
        assert!(rep.torn_tail);
    }

    #[test]
    fn mid_file_corruption_is_an_error() {
        let (_d, p) = written(3);
        let mut bytes = std::fs::read(&p).unwrap();
        let ends = offsets(&bytes);
        bytes[ends[1] + 8 + 5] ^= 0x01;
        std::fs::write(&p, &bytes).unwrap();
        assert_eq!(kind(read(&p)), ErrorKind::InvalidData);
        assert_eq!(
            JournalWriter::open_append(&p).err().unwrap().kind(),
            ErrorKind::InvalidData
        );
    }

    #[test]
    fn bad_magic_is_an_error() {
        let (_d, p) = written(0);
        std::fs::write(&p, b"garbage").unwrap();
        assert_eq!(kind(read(&p)), ErrorKind::InvalidData);
        std::fs::write(&p, b"garbage-longer-than-magic").unwrap();
        assert_eq!(kind(read(&p)), ErrorKind::InvalidData);
        assert_eq!(
            JournalWriter::open_append(&p).err().unwrap().kind(),
            ErrorKind::InvalidData
        );
    }

    #[test]
    fn oversized_length_is_an_error() {
        let (_d, p) = written(1);
        let mut bytes = std::fs::read(&p).unwrap();
        bytes.extend_from_slice(&(16 * 1024 * 1024 + 1u32).to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        std::fs::write(&p, &bytes).unwrap();
        assert_eq!(kind(read(&p)), ErrorKind::InvalidData);
    }

    #[test]
    fn create_refuses_existing_file() {
        let (_d, p) = written(1);
        assert_eq!(
            JournalWriter::create(&p).err().unwrap().kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(read(&p).unwrap().records.len(), 1);
    }

    #[test]
    fn short_prefix_of_magic_is_a_torn_tail_and_is_repaired() {
        let (_d, p) = written(0);
        std::fs::write(&p, &JOURNAL_MAGIC[..5]).unwrap();
        let rep = read(&p).unwrap();
        assert!(rep.records.is_empty());
        assert!(rep.torn_tail);
        let mut w = JournalWriter::open_append(&p).unwrap();
        w.append(&recs(1)[0]).unwrap();
        drop(w);
        let rep = read(&p).unwrap();
        assert_eq!(rep.records, recs(1));
        assert!(!rep.torn_tail);
    }

    #[test]
    fn zero_filled_tail_is_a_torn_tail() {
        for zeros in [1usize, 5, 8, 13, 4096] {
            let (_d, p) = written(2);
            let mut bytes = std::fs::read(&p).unwrap();
            bytes.extend(std::iter::repeat_n(0u8, zeros));
            std::fs::write(&p, &bytes).unwrap();
            let rep = read(&p).unwrap();
            assert_eq!(rep.records.len(), 2, "{zeros} zeros");
            assert!(rep.torn_tail, "{zeros} zeros");
            let mut w = JournalWriter::open_append(&p).unwrap();
            w.append(&recs(3)[2]).unwrap();
            drop(w);
            let rep = read(&p).unwrap();
            assert_eq!(rep.records.len(), 3, "{zeros} zeros");
            assert!(!rep.torn_tail);
        }
    }

    #[test]
    fn zeros_followed_by_data_are_not_a_torn_tail() {
        let (_d, p) = written(2);
        let mut bytes = std::fs::read(&p).unwrap();
        bytes.extend_from_slice(&[0u8; 16]);
        bytes.push(1);
        std::fs::write(&p, &bytes).unwrap();
        assert_eq!(kind(read(&p)), ErrorKind::InvalidData);
    }

    #[test]
    fn valid_crc_with_unparseable_json_is_an_error() {
        let (_d, p) = written(1);
        let body = b"{not json";
        let mut bytes = std::fs::read(&p).unwrap();
        bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&crc32fast::hash(body).to_le_bytes());
        bytes.extend_from_slice(body);
        std::fs::write(&p, &bytes).unwrap();
        assert_eq!(kind(read(&p)), ErrorKind::InvalidData);
    }

    #[test]
    fn file_name_is_stable() {
        assert_eq!(
            journal_file_name(42, UnixMillis(1_762_300_000_000)),
            "bout-00042-1762300000000.jnl"
        );
    }
}
