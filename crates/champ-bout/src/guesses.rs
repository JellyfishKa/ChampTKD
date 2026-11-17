//! Every rule or firmware assumption lives here as a `pub const`, in two sections: what the hardware
//! capture of 2026-11-06 confirmed, and what stays open.
//!
//! The capture's own list of open checks: 1 whether `B2` is applied, 2 whether `B1` changes mode and
//! time, 3 `BC` index to judge number, 4 points while the timer is stopped
//! (`POINTS_ACCEPTED_WHEN_TIMER_STOPPED`), 5 other firmware (1 to 3 `Stop` presses to clear, so
//! nothing here may count presses), 6 `TECH_PAUSE_SECONDS`, 7 first-technical window length
//! (`FIRST_TECHNICAL_WINDOW_TICKS`).

use crate::rules::DevicePointStorage;
use crate::tul::TulEffect;
use crate::types::SoundCue;

// ---- Confirmed by the capture of 2026-11-06 ----

/// Frame side A is the red competitor; stage 2b reads this. Confirmed by `03-sparring-2`.
pub const SIDE_A_IS_RED: bool = true;

/// Index into `EXTRA_TIMER_PRESETS` that is active at power-on: `9 11`. Confirmed by the capture's
/// journal, 16:17.
pub const EXTRA_TIMER_DEFAULT_INDEX: usize = 0;

/// Cue when a round starts: `B6 00`, not `D5`. Confirmed by `03-sparring-2`, `-4`, `-5`.
pub const ROUND_START_CUE: Option<SoundCue> = Some(SoundCue::Silence);

/// Cue when a non-final round, a tied final round or a tied extra round ends: `B6 00`. On the device
/// `D4` comes only from the `Stop` button and a first-technical finish. Confirmed by `03-sparring-2`,
/// `-4`, `-5` and `06-team` 155.5.
pub const ROUND_END_CUE: Option<SoundCue> = Some(SoundCue::Silence);

/// `Start` during a break makes the next round number and the round length and runs it. Confirmed
/// by `03-sparring-2` 204.8 and `06-team` 159.3. Not recorded: a break running out by itself; the
/// engine moves to `Ready` with the next round and the length on the board.
pub const START_SKIPS_BREAK: bool = true;

/// `Start` after the bout has finished begins a new bout, silently; the next `Start` runs round 1.
/// Confirmed by `03-sparring-5` and `06-team` 63.4.
pub const START_AFTER_FINISH_RESETS: bool = true;

/// `BoutState::votes` follows every scoring change during a round. Confirmed by `03-sparring-2`.
pub const VOTES_UPDATED_LIVE: bool = true;

/// The round number on the board during an extra round. Confirmed by `03-sparring-4` 141.9.
pub const EXTRA_ROUND_DISPLAY_NUMBER: u8 = 2;

/// The round number on the board while a tied final round waits for the extra round. Confirmed by
/// `03-sparring-4` 109.1.
pub const EXTRA_WAIT_DISPLAY_NUMBER: u8 = 1;

/// The main timer stands at 0:00 in a first-technical round; no code reads this. Confirmed by
/// `03-sparring-4` 203.4 to 249.8.
pub const FIRST_TECHNICAL_TIMER_RUNS: bool = false;

/// Ticks between the 9 and 0 changes of the round number while the first technical waits for
/// `Start`. Confirmed by `03-sparring-4` 203.4 to 211.1: about 0.35 s.
pub const FIRST_TECHNICAL_ROUND_TOGGLE_TICKS: u64 = 35;

/// Remarks and warnings do not survive the zeroing before extra time. Confirmed by `03-sparring-4`
/// 113.7.
pub const PENALTIES_CARRY_INTO_EXTRA_TIME: bool = false;

/// The device keeps its point cells raw: a penalty does not change them. The rules layer takes it
/// as an argument; stage 2b passes this. Confirmed by `03-sparring-2`.
pub const DEVICE_POINT_STORAGE: DevicePointStorage = DevicePointStorage::Raw;

/// Cue when the stopwatch stops itself at the limit: `DB`. Confirmed by `05-trad` 7.2, 101.9, 338.6.
pub const TRADITIONAL_AUTOSTOP_CUE: Option<SoundCue> = Some(SoundCue::TulB);

/// Cue at 0:00 of a team fight, ahead of `ROUND_END_CUE`: `D8`, 0.18 s before `B6 00`. Confirmed by
/// `06-team` 155.3 and 219.8. The extra bout was not recorded and goes the same way.
pub const TEAM_FIGHT_END_CUE: Option<SoundCue> = Some(SoundCue::LastSeconds);

// ---- Open ----

/// The second-timer bit with the clock at 0:00 in sparring and team sparring is the box waiting
/// after a tied round, not a doctor or equipment pause: the bit blinks through that wait
/// (`03-sparring-4` 108.887 to 142.461), and the board shows no «ПАУЗА» for it. Open question:
/// whether a doctor or equipment timer started at 0:00 sends the same frame; it would then show no
/// pause in the hall. Add it to the doctor-timer run of the hardware checks.
pub const EXTRA_TIMER_AT_ZERO_IS_TIED_WAIT: bool = true;

/// Technical pause length (07-firmware-analysis 4.5, key D0, "по умолчанию 1:00", marked [Г]).
/// Open question: capture check 6; the default is read from the manual text only.
pub const TECH_PAUSE_SECONDS: u16 = 60;

/// Cue when the time decides a bout: a final or extra round with a winner on the cards, or a clock
/// running out on a decided loss.
/// Open question: not recorded in personal sparring.
pub const TIMED_WIN_END_CUE: Option<SoundCue> = Some(SoundCue::Silence);

/// Ticks after the tied final round's end until points and penalties zero by themselves.
/// Open question: `03-sparring-4` 109.1 to 113.7 shows about 4.6 s; the exact value is not known.
pub const EXTRA_ROUND_ZERO_DELAY_TICKS: u64 = 460;

/// A cancel that takes the count below the limit clears a decided loss and the votes go live again.
/// Open question: not recorded.
pub const PENALTY_CANCEL_LIFTS_LOSS: bool = true;

/// Points still change the cells after a decided loss; the votes stay fixed.
/// Open question: not recorded.
pub const POINTS_ACCEPTED_AFTER_LOSS: bool = true;

/// Doctor, equipment and technical pause can start during a break, freezing its countdown.
/// Open question: not recorded; the journal only rules them out of a pause.
pub const EXTRA_TIMERS_IN_BREAK: bool = true;

/// The manual's Старт is firmware key 20h. Only stage 2b and the emulator's button labels read this.
/// Open question: the manual says Старт starts the round, 07-firmware-analysis 6 tentatively put
/// Старт on 40h and Пуск on 20h, and the older manual has Пуск start the bout and Старт clear the
/// board; the extract lost the icons.
pub const START_IS_FIRMWARE_20H: bool = true;

/// Judges' points count while the timer is stopped in `Setup`, `Ready` and `Break`, a team break apart
/// (`TEAM_BREAK_TAKES_SCORE`) (07-firmware-analysis 8: points are rejected only during a pause, marked
/// [Ф]).
/// Open question: capture check 4.
pub const POINTS_ACCEPTED_WHEN_TIMER_STOPPED: bool = true;

/// `Start` of a first-technical round clears the board.
/// Open question: the manual names zeroing only for the extra round; `03-sparring-4` reached it with
/// a board already zero.
pub const FIRST_TECHNICAL_ZEROES_BOARD: bool = true;

/// Ticks a press stays in its cell in a first-technical round before it clears itself.
/// Open question: capture check 7. About 1 s shown in `03-sparring-4` 220.0 to 221.0; 0.3 s apart
/// ended the bout at 249.4 to 249.7.
pub const FIRST_TECHNICAL_WINDOW_TICKS: u64 = 100;

/// What each handset button does, by scoring level and button. Level one is confirmed by `04-tul-1`
/// and `04-tul-2`: 0.5 takes two tenths, 1.0 changes no score and only its press counter, 0 gives 0.
/// Open question: level two was not recorded.
pub const TUL_BUTTON_EFFECTS: [[TulEffect; 3]; 2] = [
    [TulEffect::Deduct(2), TulEffect::Deduct(0), TulEffect::Gross],
    [
        TulEffect::Deduct(5),
        TulEffect::Deduct(10),
        TulEffect::Deduct(40),
    ],
];

/// `F4` cycles the indicator in individual tul, which still scores on level one.
/// Open question: the manual gives individual tul three indicator levels, the rules one scoring
/// level. `true` is not a complete switch: `level_two_deduction` is 0 in `Tul`, so presses on the
/// higher levels would count for nothing until that formula changes too.
pub const INDIVIDUAL_TUL_LEVELS_CHANGE_SCORING: bool = false;

/// `Start` during a traditional run stops its stopwatch, as `Stop` does.
/// Open question: `05-trad` records only `Stop` ending a run; `false` would refuse `Start` there.
pub const TRADITIONAL_START_STOPS_RUN: bool = true;

/// The board a traditional run leaves when it stops by a press, with the cards standing. A run ends on a
/// stopped frame straight from the running clock: at 0:00 for `ClockToZero`, at a valid time for
/// `KeepsSeconds`, and at the 0:75 autostop for both. The engine, the rules layer
/// (`rules::traditional_attempts`) and the tracker all read this one value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TraditionalStopShape {
    /// The clock goes back to 0:00 through the all-zero board every recorded stop passes (`05-trad`
    /// 196.011, 250.602), then the cards stand; the stopwatch's seconds stay in the engine. A drop to
    /// 0:00 ends a run only through that board: a `Start` shows 0:00 too, after an abort that kept the
    /// seconds. A clock standing at its seconds is a pause or an abort, never an end.
    ClockToZero,
    /// The clock stands at the stopwatch's seconds, as at the autostop. A pause at a valid time then
    /// reads as an end until the clock moves again.
    KeepsSeconds,
}

impl TraditionalStopShape {
    /// The other shape: the one the rules never read as an end.
    pub const fn other(self) -> TraditionalStopShape {
        match self {
            TraditionalStopShape::ClockToZero => TraditionalStopShape::KeepsSeconds,
            TraditionalStopShape::KeepsSeconds => TraditionalStopShape::ClockToZero,
        }
    }
}

/// `05-trad` 195.9 and 250.5: a `Stop` takes the clock to 0:00.
/// Open question: both recorded stops were out of time. That a stop in time shows the same, with both
/// sides' cards and the live votes, is not recorded; no pause was recorded either.
pub const TRADITIONAL_STOP_SHAPE: TraditionalStopShape = TraditionalStopShape::ClockToZero;

/// The board a round abort leaves in a traditional run: the other shape than a stop's, so the rules
/// never read it as the run's end, and the cut-short run is forgotten when the team starts again. The
/// engine keeps the seconds under `ClockToZero`.
/// Open question: no abort was recorded in `05-trad`. A `Stop` during a pause leaves the frames of an
/// abort and the next `Start`, and is read as one: the run goes again.
pub const TRADITIONAL_ABORT_SHAPE: TraditionalStopShape = TRADITIONAL_STOP_SHAPE.other();

/// A clear by `Stop` with no run on (`05-trad` 198.1) brings Red's cards back to 100 at 0:00, and the
/// rules layer starts the runs over when Red's cards had gone below. After a Red run with nothing taken
/// from Red the clear shows 0:00 and 100 on every card, as Blue's start does, so the next run may be
/// Red's again: `true` holds the winner of such an attempt for the operator
/// (`Prompt::TraditionalWinnerHeld`) instead of offering it.
/// Open question: frames cannot tell the two apart; the device's sounds were not compared for it.
pub const TRADITIONAL_UNMARKED_CLEAR_HOLDS_WINNER: bool = true;

/// A fight lost by a third warning or a disqualification keeps its cards through the break, as a fight
/// closed by the time does (`06-team` 155.9 to 159.3). `false`: they clear as the fight closes.
/// Open question: no lost fight was recorded in team sparring. Unrecorded with it: the third warning
/// keeps `Sound(Stop)` and closes the fight.
pub const TEAM_LOST_FIGHT_KEEPS_CARDS: bool = true;

/// The device's board after the last team fight: cleared, the tally in the fifth cells, as the
/// decision reads it; no code reads this. It is about the device's frame, not the program's display,
/// which shows `FightResult::judge_differences` after a fight (ответ заказчика).
/// Open question: not recorded, `06-team` held two fights and then `Stop`.
pub const TEAM_LAST_FIGHT_CLEARS_BOARD: bool = true;

/// Presses, panel buttons and typed cards count during a team break. `false`: they are refused, as the
/// board holds the closed fight, its votes are in the tally and `Start` wipes it. `true` would change
/// cards that no tally follows, and the rules layer reads the last frame before `Start`.
/// Open question: not recorded, like capture check 4.
pub const TEAM_BREAK_TAKES_SCORE: bool = false;

/// The extra bout's votes go into the match tally; the extra bout decides the match either way.
/// Open question: T32 b.ii and SP6 b say the extra bout is won on votes, not whether those votes
/// join the sum shown on the board (09-judging-rules 5.2).
pub const TEAM_EXTRA_BOUT_VOTES_ADDED: bool = true;

/// The device applies a restored state sent to it. Capture check 1. `false` until it is run;
/// `Capabilities::accepts_restore` of the real device reads this and nothing else does.
pub const DEVICE_APPLIES_RESTORE: bool = false;

/// How many state frames after a written restore (`B2`) may still show the board before it, in
/// flight, before the restore counts as not applied. Open question: capture check 1 shows how many
/// frames the device sends between taking a `B2` and showing it; 2 is a guess from the frame rate.
pub const RESTORE_CHECK_FRAMES: u8 = 2;

/// A bout setup sent to an idle device changes its mode and time. Capture check 2.
pub const DEVICE_SETUP_SETS_MODE_AND_TIME: bool = false;

/// `BC` counter group index for judges 1 to 5. Capture check 3. Stored raw, never used for score.
pub const TUL_COUNTER_INDEX_TO_JUDGE: Option<[u8; 5]> = None;

/// A team tul's result frame can be compared with the sums of its stages. `false`: the one recorded
/// result holds cells nobody pressed (`06-team` 319.764, judges 4 and 5 read 98). Hardware item H11.
pub const TEAM_TUL_RESULT_CELLS_COMPARABLE: bool = false;
