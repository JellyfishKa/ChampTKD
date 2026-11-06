//! The device state frame (`B0`) and the restore frame (`B2`).

/// Line speed, 8N1, no flow control.
pub const LINE_BAUD: u32 = 14_400;
/// Last byte of every frame.
pub const FRAME_END: u8 = 0xB3;
/// Length of a state frame on the line.
pub const STATE_FRAME_LEN: usize = 24;

const STATE_START: u8 = 0xB0;
const RESTORE_START: u8 = 0xB2;

/// One side's cells, remarks and warnings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SideCells {
    pub cells: [u8; 5],
    pub remarks: u8,
    pub warnings: u8,
}

/// The decoded state frame. Side A is red (`champ_bout::guesses::SIDE_A_IS_RED`, read in the tracker).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateFrame {
    pub minutes: u8,
    pub seconds: u8,
    pub a: SideCells,
    pub b: SideCells,
    pub round: u8,
    pub votes: [u8; 3],
    pub flags: u8,
}

/// S = sum of bytes 1..=21 mod 256. S == B0 sends B1; else S - B0, and if that is B3 it sends B4.
/// `payload` is the bytes between the start byte and the checksum.
pub fn checksum(payload: &[u8]) -> u8 {
    let s = payload.iter().fold(0u8, |acc, b| acc.wrapping_add(*b));
    if s == STATE_START {
        return 0xB1;
    }
    let c = s.wrapping_sub(STATE_START);
    if c == FRAME_END {
        0xB4
    } else {
        c
    }
}

fn side(raw: &[u8], first: usize) -> SideCells {
    SideCells {
        cells: [
            raw[first],
            raw[first + 1],
            raw[first + 2],
            raw[first + 3],
            raw[first + 4],
        ],
        remarks: raw[first + 5],
        warnings: raw[first + 6],
    }
}

fn put_side(out: &mut [u8], first: usize, s: &SideCells) {
    out[first..first + 5].copy_from_slice(&s.cells);
    out[first + 5] = s.remarks;
    out[first + 6] = s.warnings;
}

impl StateFrame {
    /// Exactly 24 bytes, B0 first, B3 last, checksum holds.
    pub fn parse(raw: &[u8]) -> Option<StateFrame> {
        if raw.len() != STATE_FRAME_LEN
            || raw[0] != STATE_START
            || raw[STATE_FRAME_LEN - 1] != FRAME_END
            || raw[22] != checksum(&raw[1..22])
        {
            return None;
        }
        Some(StateFrame {
            minutes: raw[1],
            seconds: raw[2],
            a: side(raw, 3),
            b: side(raw, 10),
            round: raw[17],
            votes: [raw[18], raw[19], raw[20]],
            flags: raw[21],
        })
    }

    pub fn encode(&self) -> [u8; STATE_FRAME_LEN] {
        let mut raw = [0u8; STATE_FRAME_LEN];
        raw[0] = STATE_START;
        raw[1] = self.minutes;
        raw[2] = self.seconds;
        put_side(&mut raw, 3, &self.a);
        put_side(&mut raw, 10, &self.b);
        raw[17] = self.round;
        raw[18..21].copy_from_slice(&self.votes);
        raw[21] = self.flags;
        raw[22] = checksum(&raw[1..22]);
        raw[23] = FRAME_END;
        raw
    }

    /// 2:00, round 2, every cell and vote 0, flags 0.
    pub fn is_power_on(&self) -> bool {
        let zero_side = |s: &SideCells| s.cells == [0; 5] && s.remarks == 0 && s.warnings == 0;
        self.minutes == 2
            && self.seconds == 0
            && self.round == 2
            && zero_side(&self.a)
            && zero_side(&self.b)
            && self.votes == [0; 3]
            && self.flags == 0
    }
}

/// `B2`, 19 state bytes (time, cells, penalties, round, red and draw votes), `B3`. Only sent by Task 11's
/// const path and the bring-up tool. `None` if a value equals `B3`, which would end the frame early.
pub fn encode_restore(f: &StateFrame) -> Option<[u8; 21]> {
    let full = f.encode();
    let mut raw = [0u8; 21];
    raw[0] = RESTORE_START;
    raw[1..20].copy_from_slice(&full[1..20]);
    raw[20] = FRAME_END;
    if raw[1..20].contains(&FRAME_END) {
        return None;
    }
    Some(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn power_on() -> [u8; 24] {
        [
            0xB0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0x54, 0xB3,
        ]
    }

    #[test]
    fn checksum_rule_and_its_escapes() {
        assert_eq!(checksum(&[0xB0]), 0xB1);
        assert_eq!(checksum(&[0x63]), 0xB4);
        assert_eq!(checksum(&[0x60]), 0xB0);
        assert_eq!(checksum(&[0x02, 0x02]), 0x54);
    }

    #[test]
    fn power_on_frame_bytes() {
        let raw = power_on();
        let f = StateFrame::parse(&raw).unwrap();
        assert!(f.is_power_on());
        assert_eq!(f.encode(), raw);
    }

    #[test]
    fn layout_matches_the_capture() {
        let mut raw = [0u8; 24];
        raw[0] = 0xB0;
        raw[1] = 1;
        raw[2] = 28;
        raw[3] = 6;
        raw[4] = 3;
        raw[8] = 1;
        raw[9] = 1;
        raw[15] = 1;
        raw[17] = 1;
        raw[18] = 2;
        raw[19] = 2;
        raw[21] = 2;
        raw[22] = checksum(&raw[1..22]);
        raw[23] = 0xB3;
        let f = StateFrame::parse(&raw).unwrap();
        assert_eq!((f.minutes, f.seconds, f.round, f.flags), (1, 28, 1, 2));
        assert_eq!(f.a.cells, [6, 3, 0, 0, 0]);
        assert_eq!(
            (f.a.remarks, f.a.warnings, f.b.remarks, f.b.warnings),
            (1, 1, 1, 0)
        );
        assert_eq!(f.votes, [2, 2, 0]);
    }

    #[test]
    fn bad_checksum_or_end_is_refused() {
        let mut raw = StateFrame::parse(&power_on()).unwrap().encode();
        raw[22] ^= 1;
        assert!(StateFrame::parse(&raw).is_none());
        let mut raw = power_on();
        raw[23] = 0xFF;
        assert!(StateFrame::parse(&raw).is_none());
        assert!(StateFrame::parse(&power_on()[..23]).is_none());
    }

    #[test]
    fn restore_frame_layout_matches_the_recording() {
        // 03-sparring-3 23.807, values shortened: time, cells, penalties, round, two votes.
        let mut f = StateFrame::parse(&power_on()).unwrap();
        f.minutes = 1;
        f.seconds = 46;
        f.a.cells[0] = 20;
        f.a.cells[1] = 3;
        f.round = 2;
        let raw = encode_restore(&f).unwrap();
        assert_eq!(
            (raw[0], raw[1], raw[2], raw[3], raw[4], raw[20]),
            (0xB2, 1, 46, 20, 3, 0xB3)
        );
        // The recording has the round in byte 17, the same place as in the state frame.
        assert_eq!(raw[17], 2);
        f.a.cells[4] = 0xB3;
        assert_eq!(encode_restore(&f), None);
    }
}
