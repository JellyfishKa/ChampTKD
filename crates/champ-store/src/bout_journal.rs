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

#[derive(Debug)]
pub struct JournalWriter {
    file: File,
    /// Length of the file up to the last fully written and synced record.
    good_len: u64,
    /// Set after a failed append; the writer refuses further appends until the file is
    /// reopened with `open_append`.
    poisoned: bool,
    #[cfg(any(test, feature = "test-support"))]
    fail_next_write: bool,
}

impl JournalWriter {
    fn new(file: File, good_len: u64) -> JournalWriter {
        JournalWriter {
            file,
            good_len,
            poisoned: false,
            #[cfg(any(test, feature = "test-support"))]
            fail_next_write: false,
        }
    }

    /// Tests only: the next append writes half its record and fails, as a full disk does.
    #[cfg(any(test, feature = "test-support"))]
    pub fn fail_next_write(&mut self) {
        self.fail_next_write = true;
    }

    /// Fails with `AlreadyExists` when the file is there.
    pub fn create(path: &Path) -> io::Result<JournalWriter> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        file.write_all(JOURNAL_MAGIC)?;
        file.sync_all()?;
        Ok(JournalWriter::new(file, JOURNAL_MAGIC.len() as u64))
    }

    /// Validates the file, cuts off a torn tail and positions at the end. The cut is silent:
    /// call `read` first to learn whether there was a torn tail.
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
        let end = file.seek(SeekFrom::End(0))?;
        Ok(JournalWriter::new(file, end))
    }

    /// On a failed write or sync the file is cut back to the last good record and the writer
    /// is poisoned: later appends fail until the file is reopened with `open_append`.
    pub fn append(&mut self, rec: &JournalRecord) -> io::Result<()> {
        if self.poisoned {
            return Err(io::Error::other(
                "journal writer failed earlier; reopen the file",
            ));
        }
        let json = serde_json::to_vec(rec).map_err(io::Error::other)?;
        let len = u32::try_from(json.len())
            .ok()
            .filter(|len| *len <= MAX_RECORD_LEN)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "record too large"))?;
        let mut buf = Vec::with_capacity(HEADER_LEN + json.len());
        buf.extend_from_slice(&len.to_le_bytes());
        buf.extend_from_slice(&crc32fast::hash(&json).to_le_bytes());
        buf.extend_from_slice(&json);
        match self.write_frame(&buf) {
            Ok(()) => {
                self.good_len += buf.len() as u64;
                Ok(())
            }
            Err(e) => {
                self.poisoned = true;
                // Best effort: the error being returned is the one that matters.
                if self.file.set_len(self.good_len).is_ok() {
                    let _ = self.file.seek(SeekFrom::Start(self.good_len));
                }
                Err(e)
            }
        }
    }

    fn write_frame(&mut self, buf: &[u8]) -> io::Result<()> {
        #[cfg(any(test, feature = "test-support"))]
        if self.fail_next_write {
            self.file.write_all(&buf[..buf.len() / 2])?;
            return Err(io::Error::other("injected write failure"));
        }
        self.file.write_all(buf)?;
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

/// Read a transferred journal only if every byte belongs to a complete record. Import callers
/// do not salvage torn tails, so a malformed length stops parsing without searching the bytes
/// after it for another frame.
pub fn read_complete(path: &Path) -> io::Result<Vec<JournalRecord>> {
    let bytes = std::fs::read(path)?;
    let (scan, damage) = scan_prefix(&bytes, false);
    match damage {
        Some((_, error)) => Err(error),
        None if scan.torn_tail => Err(invalid("journal ends with an incomplete record")),
        None => Ok(scan.records),
    }
}

/// Write one compact JSON line per verified record. An empty or damaged
/// journal yields only its valid prefix and `false`. I/O failures remain errors.
pub fn write_json_lines(mut source: impl Read, mut target: impl Write) -> io::Result<bool> {
    // At a record boundary EOF is normal. Inside a header or body it is a torn tail.
    fn fill(source: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
        let mut n = 0;
        while n < buf.len() {
            match source.read(&mut buf[n..]) {
                Ok(0) => break,
                Ok(count) => n += count,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(n)
    }

    let mut source = io::BufReader::new(&mut source);
    let mut magic = [0; JOURNAL_MAGIC.len()];
    if fill(&mut source, &mut magic)? != magic.len() || &magic != JOURNAL_MAGIC {
        return Ok(false);
    }
    let mut frame = Vec::new();
    let mut wrote_record = false;
    let complete = loop {
        let mut header = [0; HEADER_LEN];
        match fill(&mut source, &mut header)? {
            0 => break wrote_record,
            HEADER_LEN => {}
            _ => break false,
        }
        let len = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let crc = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
        if !(1..=MAX_RECORD_LEN).contains(&len) {
            break false;
        }
        frame.resize(len as usize, 0);
        if fill(&mut source, &mut frame)? != frame.len() || crc32fast::hash(&frame) != crc {
            break false;
        }
        let Ok(record) = serde_json::from_slice::<JournalRecord>(&frame) else {
            break false;
        };
        frame.clear();
        serde_json::to_writer(&mut frame, &record).map_err(io::Error::other)?;
        frame.push(b'\n');
        target.write_all(&frame)?;
        wrote_record = true;
    };
    target.flush()?;
    Ok(complete)
}

/// The whole, valid records before the first damage, and the byte the damage starts at; `None`
/// when the file has none (a torn tail is no damage). `read` refuses a damaged file whole; this is
/// for keeping what came before the damage.
pub fn read_until_damage(path: &Path) -> io::Result<(Vec<JournalRecord>, Option<usize>)> {
    let bytes = std::fs::read(path)?;
    let (scan, damage) = scan_prefix(&bytes, true);
    Ok((scan.records, damage.map(|(at, _)| at)))
}

struct Scan {
    records: Vec<JournalRecord>,
    /// Length of the part of the file that holds only whole, valid records.
    valid_len: usize,
    torn_tail: bool,
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// True when `bytes` holds, at any offset, a complete frame with a plausible length and a
/// matching checksum. Used to tell a damaged length field in the middle of the file from a
/// record that power loss cut short at the end.
fn contains_valid_frame(bytes: &[u8]) -> bool {
    (0..bytes.len()).any(|at| {
        let rest = &bytes[at..];
        if rest.len() < HEADER_LEN {
            return false;
        }
        let len = u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]);
        let crc = u32::from_le_bytes([rest[4], rest[5], rest[6], rest[7]]);
        if len == 0 || len > MAX_RECORD_LEN {
            return false;
        }
        let end = HEADER_LEN + len as usize;
        rest.len() >= end && crc32fast::hash(&rest[HEADER_LEN..end]) == crc
    })
}

fn scan(bytes: &[u8]) -> io::Result<Scan> {
    let (scan, damage) = scan_prefix(bytes, true);
    match damage {
        Some((_, e)) => Err(e),
        None => Ok(scan),
    }
}

/// The whole, valid records up to the first damage, and the damage: its byte and the error `read`
/// gives for it. A torn tail is no damage.
fn scan_prefix(
    bytes: &[u8],
    search_after_truncated_frame: bool,
) -> (Scan, Option<(usize, io::Error)>) {
    let magic_len = JOURNAL_MAGIC.len();
    let empty = |torn_tail| Scan {
        records: Vec::new(),
        valid_len: 0,
        torn_tail,
    };
    if bytes.len() < magic_len {
        return if JOURNAL_MAGIC.starts_with(bytes) {
            (empty(true), None)
        } else {
            (empty(false), Some((0, invalid("bad journal magic"))))
        };
    }
    if &bytes[..magic_len] != JOURNAL_MAGIC {
        return (empty(false), Some((0, invalid("bad journal magic"))));
    }
    let mut records = Vec::new();
    let mut pos = magic_len;
    let mut torn_tail = false;
    let mut damage = None;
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
            } else {
                damage = Some(invalid("empty record inside the journal"));
            }
            break;
        }
        if len > MAX_RECORD_LEN {
            damage = Some(invalid("record length out of range"));
            break;
        }
        let end = HEADER_LEN + len as usize;
        if rest.len() < end {
            if search_after_truncated_frame && contains_valid_frame(&rest[HEADER_LEN..]) {
                damage = Some(invalid(format!(
                    "record at byte {pos} claims {len} bytes but a valid record follows inside them"
                )));
            } else {
                torn_tail = true;
            }
            break;
        }
        let body = &rest[HEADER_LEN..end];
        if crc32fast::hash(body) != crc {
            if rest[end..].iter().all(|b| *b == 0) {
                torn_tail = true;
            } else {
                damage = Some(invalid(format!(
                    "checksum mismatch in the record at byte {pos}"
                )));
            }
            break;
        }
        match serde_json::from_slice(body) {
            Ok(rec) => records.push(rec),
            Err(e) => {
                damage = Some(invalid(format!("unreadable record at byte {pos}: {e}")));
                break;
            }
        }
        pos += end;
    }
    let scan = Scan {
        records,
        valid_len: pos,
        torn_tail,
    };
    (scan, damage.map(|e| (pos, e)))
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

    fn exported(bytes: &[u8]) -> (bool, Vec<JournalRecord>) {
        let mut lines = Vec::new();
        let complete = write_json_lines(bytes, &mut lines).unwrap();
        assert!(lines.is_empty() || lines.ends_with(b"\n"));
        let records = std::str::from_utf8(&lines)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        (complete, records)
    }

    #[test]
    fn json_lines_exports_each_record_and_stops_before_a_torn_or_corrupt_frame() {
        let (_d, p) = written(3);
        let mut bytes = std::fs::read(&p).unwrap();
        let starts = offsets(&bytes);
        assert_eq!(exported(&bytes), (true, recs(3)));
        for empty in [&bytes[..0], &bytes[..4], JOURNAL_MAGIC, b"wrong-id"] {
            assert_eq!(exported(empty), (false, vec![]));
        }
        for end in [starts[1] + 3, starts[2] - 1] {
            assert_eq!(exported(&bytes[..end]), (false, recs(1)));
        }
        bytes[starts[1] + 4] ^= 1;
        assert_eq!(exported(&bytes), (false, recs(1)));
        for len in [0, MAX_RECORD_LEN + 1] {
            bytes[starts[1]..starts[1] + 4].copy_from_slice(&len.to_le_bytes());
            assert_eq!(exported(&bytes), (false, recs(1)));
        }
        bytes.truncate(starts[1]);
        let body = b"{}";
        bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&crc32fast::hash(body).to_le_bytes());
        bytes.extend_from_slice(body);
        assert_eq!(exported(&bytes), (false, recs(1)));
    }

    #[test]
    fn json_lines_propagates_read_and_write_errors_after_streaming_complete_records() {
        struct Fault;
        impl Read for Fault {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(ErrorKind::ConnectionReset.into())
            }
        }
        let (_d, p) = written(1);
        let bytes = std::fs::read(&p).unwrap();
        let mut written = Vec::new();
        let source = bytes.as_slice().chain(Fault);
        let error = write_json_lines(source, &mut written).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ConnectionReset);
        assert_eq!(
            serde_json::from_slice::<JournalRecord>(&written).unwrap(),
            recs(1)[0]
        );
        let error = write_json_lines(bytes.as_slice(), &mut [0u8; 3][..]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::WriteZero);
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
            JournalWriter::open_append(&p).unwrap_err().kind(),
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
            JournalWriter::open_append(&p).unwrap_err().kind(),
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
            JournalWriter::create(&p).unwrap_err().kind(),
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

    fn assert_refused_and_untouched(p: &Path) {
        let before = std::fs::read(p).unwrap();
        assert_eq!(kind(read(p)), ErrorKind::InvalidData);
        assert_eq!(
            JournalWriter::open_append(p).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(std::fs::read(p).unwrap(), before);
    }

    #[test]
    fn raised_length_mid_file_is_an_error_and_keeps_the_file() {
        let (_d, p) = written(3);
        let mut bytes = std::fs::read(&p).unwrap();
        let ends = offsets(&bytes);
        bytes[ends[1]..ends[1] + 4].copy_from_slice(&0x0010_0000u32.to_le_bytes());
        std::fs::write(&p, &bytes).unwrap();
        assert_refused_and_untouched(&p);
    }

    #[test]
    fn flipped_high_length_bit_in_record_2_of_100_is_an_error() {
        let (_d, p) = written(100);
        let mut bytes = std::fs::read(&p).unwrap();
        let ends = offsets(&bytes);
        bytes[ends[1] + 2] ^= 0x01;
        std::fs::write(&p, &bytes).unwrap();
        assert_refused_and_untouched(&p);
    }

    #[test]
    fn crc_mismatch_followed_only_by_zeros_is_a_torn_tail() {
        let (_d, p) = written(3);
        let mut bytes = std::fs::read(&p).unwrap();
        let ends = offsets(&bytes);
        bytes[ends[2] + 8 + 3] ^= 0x01;
        bytes.extend_from_slice(&[0u8; 9]);
        std::fs::write(&p, &bytes).unwrap();
        let rep = read(&p).unwrap();
        assert_eq!(rep.records.len(), 2);
        assert!(rep.torn_tail);
    }

    #[test]
    fn zero_byte_file_is_a_torn_tail_and_is_repaired() {
        let (_d, p) = written(0);
        std::fs::write(&p, b"").unwrap();
        let rep = read(&p).unwrap();
        assert!(rep.records.is_empty());
        assert!(rep.torn_tail);
        let mut w = JournalWriter::open_append(&p).unwrap();
        w.append(&recs(1)[0]).unwrap();
        drop(w);
        assert_eq!(read(&p).unwrap().records, recs(1));
    }

    #[test]
    fn open_append_refuses_oversized_length_and_bad_json_and_keeps_the_file() {
        let (_d, p) = written(1);
        let good = std::fs::read(&p).unwrap();

        let mut bytes = good.clone();
        bytes.extend_from_slice(&(16 * 1024 * 1024 + 1u32).to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        std::fs::write(&p, &bytes).unwrap();
        assert_refused_and_untouched(&p);

        let body = b"{not json";
        let mut bytes = good;
        bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&crc32fast::hash(body).to_le_bytes());
        bytes.extend_from_slice(body);
        std::fs::write(&p, &bytes).unwrap();
        assert_refused_and_untouched(&p);
        let msg = read(&p).unwrap_err().to_string();
        assert!(msg.contains("at byte"), "{msg}");
        assert!(msg.contains("key must be a string"), "{msg}");
    }

    #[test]
    fn failed_append_cuts_back_poisons_and_recovers_after_reopen() {
        let (_d, p) = written(2);
        let before = std::fs::read(&p).unwrap();
        let mut w = JournalWriter::open_append(&p).unwrap();
        w.fail_next_write = true;
        assert!(w.append(&recs(3)[2]).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), before);
        w.fail_next_write = false;
        assert!(w.append(&recs(3)[2]).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), before);
        drop(w);
        let mut w = JournalWriter::open_append(&p).unwrap();
        w.append(&recs(3)[2]).unwrap();
        drop(w);
        let rep = read(&p).unwrap();
        assert_eq!(rep.records, recs(3));
        assert!(!rep.torn_tail);
    }

    #[test]
    fn read_until_damage_keeps_the_records_before_it() {
        let (_d, p) = written(3);
        let mut bytes = std::fs::read(&p).unwrap();
        let first_len =
            HEADER_LEN + u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
        let second = JOURNAL_MAGIC.len() + first_len;
        bytes[second + HEADER_LEN + 2] ^= 0x20;
        std::fs::write(&p, &bytes).unwrap();
        assert!(read(&p).is_err());
        let (records, damage) = read_until_damage(&p).unwrap();
        assert_eq!(records, recs(1));
        assert_eq!(damage, Some(second));
        // A torn tail is no damage.
        let (_d, p) = written(2);
        let mut bytes = std::fs::read(&p).unwrap();
        bytes.extend_from_slice(&[9, 0, 0, 0, 1]);
        std::fs::write(&p, &bytes).unwrap();
        assert_eq!(read_until_damage(&p).unwrap(), (recs(2), None));
    }

    #[test]
    fn file_name_is_stable() {
        assert_eq!(
            journal_file_name(42, UnixMillis(1_762_300_000_000)),
            "bout-00042-1762300000000.jnl"
        );
    }
}
