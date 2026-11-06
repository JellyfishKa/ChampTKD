//! Every rule or firmware assumption lives here as a `pub const`, in two sections: what the hardware
//! capture of 2026-11-06 confirmed, and what stays open.
//!
//! The capture's own list of open checks: 1 whether `B2` is applied, 2 whether `B1` changes mode and
//! time, 3 `BC` index to judge number, 4 points while the timer is stopped
//! (`POINTS_ACCEPTED_WHEN_TIMER_STOPPED`), 5 other firmware (1 to 3 `Stop` presses to clear, so
//! nothing here may count presses), 6 `TECH_PAUSE_SECONDS`, 7 first-technical window length
//! (`FIRST_TECHNICAL_WINDOW_TICKS`).

use crate::input::TkButton;
use crate::rules::DevicePointStorage;
use crate::tul::TulEffect;
use crate::types::SoundCue;

// ---- Confirmed by the capture of 2026-11-06 ----

/// Frame side A is the red competitor. Confirmed by `03-sparring-2`.
pub const SIDE_A_IS_RED: bool = true;

/// Index into `EXTRA_TIMER_PRESETS` that is active at power-on: `9 11`. Confirmed by the capture's
/// journal, 16:17.
pub const EXTRA_TIMER_DEFAULT_INDEX: usize = 0;

/// Cue when a round starts: `B6 00`, not `D5`. Confirmed by `03-sparring-2`, `-4`, `-5`.
pub const ROUND_START_CUE: Option<SoundCue> = Some(SoundCue::Silence);

/// Cue when a non-final round, a tied final round or a tied extra round ends: `B6 00`. `D4` comes
/// only from the `Stop` button and a first-technical finish. Confirmed by `03-sparring-2`, `-4`.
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

// ---- Open ----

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

/// While a loss holds, a penalty that would take the winner over the limit too. `false`: it is
/// refused as `Finished`, so that one side is ever over the limit, the rules layer can read the loss
/// from a single frame, and `true` would leave it reading Red first.
/// Open question: not recorded.
pub const OPPONENT_CAN_LOSE_AFTER_LOSS: bool = false;

/// Doctor, equipment and technical pause can start during a break, freezing its countdown.
/// Open question: not recorded; the journal only rules them out of a pause.
pub const EXTRA_TIMERS_IN_BREAK: bool = true;

/// The manual's Старт is firmware key 20h. Only stage 2b and the emulator's button labels read this.
/// Open question: the manual says Старт starts the round, 07-firmware-analysis 6 tentatively put
/// Старт on 40h and Пуск on 20h, and the older manual has Пуск start the bout and Старт clear the
/// board; the extract lost the icons.
pub const START_IS_FIRMWARE_20H: bool = true;

/// Judges' points count while the timer is stopped in `Setup`, `Ready` and `Break`
/// (07-firmware-analysis 8: points are rejected only during a pause, marked [Ф]).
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

/// What each handset button does, by scoring level and button.
/// Open question: the old press model read the buttons as 0.5, 1.0, 0 (03, handset labels); that
/// matches level two (0.5 step, double step, whole level to zero). The firmware does not show
/// increments (07-firmware-analysis 6: codes C0-C5, C6 is the cancel prefix). Level one follows
/// the rules: 0.2, double step, gross. Resolved by the `BC` block at capture.
pub const TUL_BUTTON_EFFECTS: [[TulEffect; 3]; 2] = [
    [TulEffect::Deduct(2), TulEffect::Deduct(4), TulEffect::Gross],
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

/// A gross error in team tul and traditional sparring zeroes the whole score. `false`: it takes
/// only the level-one part to `LEVEL_ONE_CAP_TENTHS`, level-two deductions still apply. Individual
/// tul always gives 0 on a gross error.
/// Open question: 09-judging-rules 5.3 (SP4 b) lists under level one "до −6 с шагом 0,2 (или 0 за
/// грубую)" and does not say whether that 0 is the level's part or the whole score.
pub const TEAM_GROSS_ZEROES_WHOLE_SCORE: bool = true;

/// Firmware start values of the three tul modes (07-firmware-analysis 7: 64h, 96h, AAh). Read by
/// nothing in this stage: the engine uses 10.0 in all three (manual, SP3, SP4 b).
/// Open question: stage 2b checks them against the capture.
pub const TUL_FIRMWARE_START_TENTHS: [u8; 3] = [100, 150, 170];

/// The button that ends a tul.
/// Open question: the manual's icon in "по окончании туля нажмите …" is lost.
pub const TUL_ADVANCE_BUTTON: TkButton = TkButton::Start;

/// The button that clears the current tul.
/// Open question: the manual's icon in "по окончании туля нажмите …" is lost.
pub const TUL_CLEAR_BUTTON: TkButton = TkButton::Stop;

/// Cue when a tie asks for another tul (07-firmware-analysis 4.5, `DA`, marked [Г]).
/// Open question: which of the tul cues sounds here is unconfirmed.
pub const TUL_REPEAT_CUE: SoundCue = SoundCue::TulA;

/// After a tie, votes come from the new tul only, not added to the earlier sums.
/// Open question: T27 "ничья" and T28 e-g do not say.
pub const TUL_TIEBREAK_COUNTS_ALONE: bool = true;

/// Reaching `TRADITIONAL_MAX_SECONDS` zeroes the score of a team that ran out of time alone.
/// The owner's rule settles the case of both teams out of time (both 0 and they perform again) and
/// does not read this constant.
/// Open question: one team out of time alone. The manual says both that over 75 s zeroes the score
/// and that the system stops itself at 75 s. A timekeeper who has not stopped by then means the
/// team ran over, so reaching the limit zeroes; confirmed at hardware capture.
pub const TRADITIONAL_AUTOSTOP_ZEROES: bool = true;

/// Cue when the stopwatch stops itself at the limit (07-firmware-analysis 4.5, `DA`-`DD`, marked
/// [Г]).
/// Open question: which of the tul cues, if any, sounds for the automatic stop is unconfirmed.
pub const TRADITIONAL_AUTOSTOP_CUE: Option<SoundCue> = Some(SoundCue::Stop);

/// The fights of absent members are not held: `fights_to_hold` is `TEAM_FIGHTS` minus the larger
/// shortage of the two teams.
/// Open question: 09-judging-rules 5.2 [вывод]; how a team of 3 or 4 fights is a question to the
/// owner.
pub const TEAM_FIGHTS_REDUCED_BY_MISSING: bool = true;

/// The extra bout's votes go into the match tally; the extra bout decides the match either way.
/// Open question: T32 b.ii and SP6 b say the extra bout is won on votes, not whether those votes
/// join the sum shown on the board (09-judging-rules 5.2).
pub const TEAM_EXTRA_BOUT_VOTES_ADDED: bool = true;
