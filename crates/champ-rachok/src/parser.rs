//! Turns the raw bytes of the line into frames. See `docs/legacy/10-rachok-capture.md`.

use crate::frame::{StateFrame, FRAME_END, STATE_FRAME_LEN};

const START_STATE: u8 = 0xB0;
const START_REQUEST: u8 = 0xB2;
/// The first byte of a sound frame.
pub(crate) const START_SOUND: u8 = 0xB6;
const START_COUNTERS: u8 = 0xBC;
const FILLER: u8 = 0xFF;
/// `BC`, 60 bytes, `BC`.
const COUNTERS_LEN: usize = 62;
/// An unknown run longer than this is flushed as its own `Frame::Unknown`.
const UNKNOWN_LIMIT: usize = 256;
/// Bytes of the firmware dump after the copy of a short frame: 31 minus the copy, which is 3 or 2.
const RESIDUE_AFTER_SOUND: usize = 28;
const RESIDUE_AFTER_REQUEST: usize = 29;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    State(StateFrame),
    /// One event: a `B6 n B3` and its adjacent copy are one `Sound`.
    Sound(u8),
    /// `B2 B3`, the device asking the PC. Proof of life only; nothing answers it.
    PcRequest,
    /// `BC`, 60 bytes, `BC`.
    TulCounters(Vec<u8>),
    /// Bytes no frame explains. Flushed before the next frame. Never includes filler or residue.
    Unknown(Vec<u8>),
}

/// Hunts frames in a byte stream, however it is cut into reads.
#[derive(Debug, Default)]
pub struct Parser {
    buf: Vec<u8>,
    unknown: Vec<u8>,
    /// The short frame just emitted, whose adjacent copy may follow.
    copy: Option<Vec<u8>>,
    /// Bytes of firmware residue still to drop; only a checksum-valid `B0` is believed meanwhile.
    residue: usize,
}

impl Parser {
    pub fn new() -> Parser {
        Parser::default()
    }

    pub fn feed(&mut self, bytes: &[u8], out: &mut Vec<Frame>) {
        self.buf.extend_from_slice(bytes);
        let mut at = 0;
        while at < self.buf.len() {
            match self.step(at, out) {
                Some(used) => at += used,
                None => break,
            }
        }
        self.buf.drain(..at);
    }

    /// The line has paused longer than any send takes: what the parser is waiting for will not come.
    /// A stray `BC` waits for 62 bytes, more than a whole 55-byte `B0` send behind it, and in idle the
    /// next bytes may be a long way off. So the bytes held go to the hunt with nothing left to wait for,
    /// and no copy or residue of the last send is expected in the next. Nothing else ever waits on time.
    pub fn line_quiet(&mut self, out: &mut Vec<Frame>) {
        self.copy = None;
        self.residue = 0;
        while !self.buf.is_empty() {
            let byte = self.buf.remove(0);
            self.stray(byte, out);
            self.feed(&[], out);
        }
        if !self.unknown.is_empty() {
            out.push(Frame::Unknown(std::mem::take(&mut self.unknown)));
        }
    }

    /// Decides the head of `buf[at..]`. `Some(n)`: n bytes consumed. `None`: wait for more bytes.
    fn step(&mut self, at: usize, out: &mut Vec<Frame>) -> Option<usize> {
        let head = &self.buf[at..];
        if let Some(copy) = &self.copy {
            let n = head.len().min(copy.len());
            if head[..n] != copy[..n] {
                self.copy = None;
            } else if n < copy.len() {
                return None;
            } else {
                let used = copy.len();
                self.copy = None;
                return Some(used);
            }
        }
        let first = head[0];
        if self.residue > 0 {
            if first == START_STATE {
                if head.len() < STATE_FRAME_LEN {
                    return None;
                }
                if let Some(state) = StateFrame::parse(&head[..STATE_FRAME_LEN]) {
                    self.residue = 0;
                    self.emit(Frame::State(state), out);
                    return Some(STATE_FRAME_LEN);
                }
            }
            self.residue -= 1;
            return Some(1);
        }
        match first {
            FILLER | FRAME_END => Some(1),
            START_STATE => {
                if head.len() < STATE_FRAME_LEN {
                    return None;
                }
                match StateFrame::parse(&head[..STATE_FRAME_LEN]) {
                    Some(state) => {
                        self.emit(Frame::State(state), out);
                        Some(STATE_FRAME_LEN)
                    }
                    None => Some(self.stray(first, out)),
                }
            }
            START_SOUND => {
                if head.len() < 3 {
                    return None;
                }
                if head[1] != FRAME_END && head[2] == FRAME_END {
                    let frame = head[..3].to_vec();
                    let n = frame[1];
                    self.emit(Frame::Sound(n), out);
                    self.copy = Some(frame);
                    self.residue = RESIDUE_AFTER_SOUND;
                    Some(3)
                } else {
                    Some(self.stray(first, out))
                }
            }
            START_REQUEST => {
                if head.len() < 2 {
                    return None;
                }
                if head[1] == FRAME_END {
                    let frame = head[..2].to_vec();
                    self.emit(Frame::PcRequest, out);
                    self.copy = Some(frame);
                    self.residue = RESIDUE_AFTER_REQUEST;
                    Some(2)
                } else {
                    Some(self.stray(first, out))
                }
            }
            START_COUNTERS => {
                if head.len() < COUNTERS_LEN {
                    return None;
                }
                if head[COUNTERS_LEN - 1] == START_COUNTERS {
                    let body = head[1..COUNTERS_LEN - 1].to_vec();
                    self.emit(Frame::TulCounters(body), out);
                    Some(COUNTERS_LEN)
                } else {
                    Some(self.stray(first, out))
                }
            }
            other => Some(self.stray(other, out)),
        }
    }

    /// The byte explains no frame: it joins the unknown run, and the hunt moves on by one.
    fn stray(&mut self, byte: u8, out: &mut Vec<Frame>) -> usize {
        self.unknown.push(byte);
        if self.unknown.len() > UNKNOWN_LIMIT {
            out.push(Frame::Unknown(std::mem::take(&mut self.unknown)));
        }
        1
    }

    fn emit(&mut self, frame: Frame, out: &mut Vec<Frame>) {
        if !self.unknown.is_empty() {
            out.push(Frame::Unknown(std::mem::take(&mut self.unknown)));
        }
        out.push(frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn parse(bytes: &[u8]) -> Vec<Frame> {
        let mut p = Parser::new();
        let mut out = vec![];
        p.feed(bytes, &mut out);
        out
    }

    fn merge_unknown(frames: Vec<Frame>) -> Vec<Frame> {
        let mut merged: Vec<Frame> = vec![];
        for f in frames {
            match (merged.last_mut(), f) {
                (Some(Frame::Unknown(run)), Frame::Unknown(more)) => run.extend(more),
                (_, f) => merged.push(f),
            }
        }
        merged
    }

    /// 2:00, round 2, zeros.
    fn idle() -> StateFrame {
        StateFrame::parse(&[
            0xB0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0x54, 0xB3,
        ])
        .unwrap()
    }

    /// One `B0` send as the line carries it: frame, repeat, extra B3, FF up to 31 bytes after the frame.
    fn send(f: &StateFrame) -> Vec<u8> {
        let raw = f.encode();
        let mut v = raw.to_vec();
        v.extend(raw);
        v.push(0xB3);
        v.extend([0xFF; 6]);
        assert_eq!(v.len(), 55);
        v
    }

    /// One short send after `prev`: the frame, then 31 bytes of the buffer it overwrote the start of.
    fn short_send(frame: &[u8], prev: &StateFrame) -> Vec<u8> {
        let mut buffer = prev.encode().to_vec();
        buffer.push(0xB3);
        buffer.extend([0xFF; 6]);
        buffer[..frame.len()].copy_from_slice(frame);
        let mut v = frame.to_vec();
        v.extend(&buffer[..31]);
        v
    }

    #[test]
    fn one_send_is_two_state_frames_and_nothing_else() {
        assert_eq!(
            parse(&send(&idle())),
            vec![Frame::State(idle()), Frame::State(idle())]
        );
    }

    #[test]
    fn sound_and_its_copy_are_one_event() {
        assert_eq!(
            parse(&short_send(&[0xB6, 0xD4, 0xB3], &idle())),
            vec![Frame::Sound(0xD4)]
        );
    }

    #[test]
    fn two_sends_of_the_same_sound_are_two_events() {
        // 03-sparring-4, 108.919 and 109.015
        let one = short_send(&[0xB6, 0x00, 0xB3], &idle());
        let bytes = [one.clone(), one].concat();
        assert_eq!(parse(&bytes), vec![Frame::Sound(0), Frame::Sound(0)]);
    }

    #[test]
    fn request_and_its_copy_are_one() {
        assert_eq!(
            parse(&short_send(&[0xB2, 0xB3], &idle())),
            vec![Frame::PcRequest]
        );
    }

    #[test]
    fn residue_with_a_false_request_is_not_a_frame() {
        // A previous frame whose checksum is B2h leaves `B2 B3` in the residue.
        let mut f = idle();
        while f.encode()[22] != 0xB2 {
            f.a.cells[0] = f.a.cells[0].wrapping_add(1);
        }
        assert_eq!(
            parse(&short_send(&[0xB6, 0x00, 0xB3], &f)),
            vec![Frame::Sound(0)]
        );
    }

    #[test]
    fn counters_block_ends_by_its_own_byte() {
        let mut block = vec![0xBC];
        let mut body = vec![0u8; 60];
        body[16] = 5;
        body[18] = 3;
        block.extend(&body);
        block.push(0xBC);
        assert_eq!(parse(&block), vec![Frame::TulCounters(body)]);
    }

    #[test]
    fn start_byte_values_inside_a_frame_do_not_break_it() {
        for value in [0xB0, 0xB2, 0xB3, 0xB6, 0xBC] {
            // 17.6, 17.8, 17.9, 18.2, 18.8
            let mut f = idle();
            f.seconds = 3;
            f.round = 0x37;
            f.a.cells = [value; 5];
            f.b.cells[2] = value;
            assert_eq!(
                parse(&send(&f)),
                vec![Frame::State(f), Frame::State(f)],
                "{value:x}"
            );
        }
        let mut f = idle(); // a checksum of B0h
        while f.encode()[22] != 0xB0 {
            f.a.cells[0] = f.a.cells[0].wrapping_add(1);
        }
        assert_eq!(parse(&f.encode()), vec![Frame::State(f)]);
    }

    #[test]
    fn truncated_frame_does_not_eat_the_next() {
        let good = idle().encode();
        let bytes = [&good[..10], &good[..]].concat();
        let frames = parse(&bytes);
        assert_eq!(frames.last(), Some(&Frame::State(idle())));
        assert!(matches!(frames[0], Frame::Unknown(_)));
    }

    #[test]
    fn bad_checksum_loses_only_that_copy() {
        let mut bytes = send(&idle());
        bytes[22] ^= 1;
        let states = parse(&bytes)
            .iter()
            .filter(|f| matches!(f, Frame::State(_)))
            .count();
        assert_eq!(states, 1);
    }

    #[test]
    fn stray_bytes_are_unknown_and_filler_is_not() {
        assert_eq!(parse(&[0xFF, 0xB3, 0xFF]), vec![]);
        let mut bytes = vec![0x11, 0x22];
        bytes.extend(idle().encode());
        assert_eq!(
            parse(&bytes),
            vec![Frame::Unknown(vec![0x11, 0x22]), Frame::State(idle())]
        );
    }

    fn after_a_pause(bytes: &[u8]) -> Vec<Frame> {
        let mut p = Parser::new();
        let mut out = vec![];
        p.feed(bytes, &mut out);
        assert_eq!(out, vec![], "held until the line pauses");
        p.line_quiet(&mut out);
        out
    }

    #[test]
    fn a_pause_frees_a_real_send_held_by_a_stray_counters_byte() {
        let bytes = [&[0xBC][..], &send(&idle())].concat();
        assert_eq!(
            after_a_pause(&bytes),
            vec![
                Frame::Unknown(vec![0xBC]),
                Frame::State(idle()),
                Frame::State(idle())
            ]
        );
    }

    #[test]
    fn a_stray_state_byte_never_holds_a_whole_frame() {
        // A frame after it brings the 24 bytes that settle the stray.
        let bytes = [&[0xB0][..], &idle().encode()].concat();
        assert_eq!(
            parse(&bytes),
            vec![Frame::Unknown(vec![0xB0]), Frame::State(idle())]
        );
    }

    #[test]
    fn a_pause_turns_a_cut_frame_into_unknown() {
        let good = idle().encode();
        let frames = after_a_pause(&good[..10]);
        let bytes: Vec<u8> = frames
            .iter()
            .flat_map(|f| match f {
                Frame::Unknown(run) => run.clone(),
                other => panic!("{other:?}"),
            })
            .collect();
        // 00 cells are strays too; the B3-free cut leaves nothing behind.
        assert_eq!(bytes, good[..10].to_vec());
        let mut p = Parser::new();
        let mut out = vec![];
        p.feed(&good[..10], &mut out);
        p.line_quiet(&mut out);
        out.clear();
        p.feed(&good, &mut out);
        assert_eq!(out, vec![Frame::State(idle())]);
    }

    #[test]
    fn a_pause_ends_the_residue_of_a_cut_short_send() {
        let mut p = Parser::new();
        let mut out = vec![];
        p.feed(&[0xB6, 0xD4, 0xB3, 0xB6, 0xD4, 0xB3, 0x00, 0x00], &mut out);
        assert_eq!(out, vec![Frame::Sound(0xD4)]);
        p.line_quiet(&mut out);
        out.clear();
        p.feed(&[0xB6, 0xD4, 0xB3], &mut out);
        assert_eq!(out, vec![Frame::Sound(0xD4)]);
    }

    #[test]
    fn a_pause_on_a_clean_line_is_nothing() {
        let mut p = Parser::new();
        let mut out = vec![];
        p.feed(&send(&idle()), &mut out);
        out.clear();
        p.line_quiet(&mut out);
        assert_eq!(out, vec![]);
    }

    #[test]
    fn long_unknown_run_is_flushed_by_itself() {
        let mut p = Parser::new();
        let mut out = vec![];
        p.feed(&[0x11; 300], &mut out);
        assert_eq!(out, vec![Frame::Unknown(vec![0x11; 257])]);
    }

    proptest! {
        #[test]
        fn random_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..4096)) {
            parse(&bytes);
        }

        #[test]
        fn truncated_sends_never_panic(cut in 0usize..55, count in 1usize..8) {
            let mut bytes = vec![];
            for _ in 0..count {
                bytes.extend(send(&idle()));
                bytes.truncate(bytes.len() - cut);
            }
            parse(&bytes);
        }

        #[test]
        fn any_chunking_gives_the_same_frames(
            cuts in proptest::collection::vec(1usize..40, 1..40),
            noise in proptest::collection::vec(any::<u8>(), 0..64),
        ) {
            let bytes = [
                send(&idle()),
                noise,
                short_send(&[0xB6, 0xD4, 0xB3], &idle()),
                send(&idle()),
            ]
            .concat();
            let whole = parse(&bytes);
            let (mut p, mut out, mut at) = (Parser::new(), vec![], 0);
            for cut in cuts.iter().cycle() {
                if at >= bytes.len() {
                    break;
                }
                let end = (at + cut).min(bytes.len());
                p.feed(&bytes[at..end], &mut out);
                at = end;
            }
            prop_assert_eq!(merge_unknown(out), merge_unknown(whole));
        }
    }
}
