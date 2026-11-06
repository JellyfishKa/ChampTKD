//! Every unconfirmed rule or firmware guess lives here as a `pub const`.

use crate::input::TkButton;
use crate::rules::DevicePointStorage;
use crate::tul::TulEffect;
use crate::types::SoundCue;

/// Frame side A corresponds to the red competitor (07-firmware-analysis 4.3, marked [Г]).
/// Open question: which physical side of the frame is red is unconfirmed.
/// Used only by stage 2b; declared here so all guesses live in one file.
pub const SIDE_A_IS_RED: bool = true;

/// Technical pause length (07-firmware-analysis 4.5, key D0, "по умолчанию 1:00", marked [Г]).
/// Open question: the default is read from the manual text only, not confirmed on a device.
pub const TECH_PAUSE_SECONDS: u16 = 60;

/// Index into `EXTRA_TIMER_PRESETS` that is active at power-on.
/// Open question: the manual gives only the cycle, not the starting preset; the old plan's `9 11` is kept.
pub const EXTRA_TIMER_DEFAULT_INDEX: usize = 3;

/// Cue when a round starts (07-firmware-analysis 4.5, `D5`, marked [Г]).
/// Open question: whether the device sounds this cue at every round start is unconfirmed.
pub const ROUND_START_CUE: Option<SoundCue> = Some(SoundCue::RoundStart);

/// Cue when a round ends (07-firmware-analysis 4.5, `D4`: [В] for the end of the bout, [Г] for
/// the end of a non-final round).
/// Open question: whether a non-final round end sounds the same cue is unconfirmed.
pub const ROUND_END_CUE: Option<SoundCue> = Some(SoundCue::Stop);

/// `LastSeconds` sounds after a decrement to a time in `1..LAST_SECONDS_BELOW` seconds
/// (07-firmware-analysis 4.5, `D8`: [Ф] for the threshold, [Г] for the lower end).
/// Open question: whether 0 also sounds; the default is that it does not.
pub const LAST_SECONDS_BELOW: u16 = 12;

/// The manual's Старт is firmware key 20h. Only stage 2b and the emulator's button labels read this.
/// Open question: the manual says Старт starts the round, 07-firmware-analysis 6 tentatively put
/// Старт on 40h and Пуск on 20h, and the older manual has Пуск start the bout and Старт clear the
/// board; the extract lost the icons.
pub const START_IS_FIRMWARE_20H: bool = true;

/// `Start` during a break ends the break and starts the next round.
/// Open question: for the next round the manual says "also press Старт" without saying whether
/// the break must end first.
pub const START_SKIPS_BREAK: bool = true;

/// `Start` after the bout has finished begins a new bout (07-firmware-analysis 8,
/// "до нажатия Пуск/Стоп, потом сброс").
/// Open question: which of the two lost-icon buttons does this on a device is unconfirmed.
pub const START_AFTER_FINISH_RESETS: bool = true;

/// Judges' points count while the timer is stopped in `Setup`, `Ready` and `Break`
/// (07-firmware-analysis 8: points are rejected only during a pause, marked [Ф]).
/// Open question: whether `Ready` and `Break` accept points on a device is unconfirmed [Г].
pub const POINTS_ACCEPTED_WHEN_TIMER_STOPPED: bool = true;

/// The handset whose presses are remarks and warnings, not points: the referee's.
/// Open question: 07-firmware-analysis 6 only shows that they reach DA3 from DA4; the handset
/// number is confirmed at hardware capture.
pub const PENALTY_HANDSET: u8 = 5;

/// Which button of the penalty handset gives a remark.
/// Open question: confirmed at hardware capture.
pub const REFEREE_REMARK_VALUE: u8 = 1;

/// Which button of the penalty handset gives a warning.
/// Open question: confirmed at hardware capture.
pub const REFEREE_WARNING_VALUE: u8 = 2;

/// `BoutState::votes` follows every scoring change during a round (frame fields 18-20).
/// Open question: whether the device refreshes those fields during a round or only at its end [Г].
pub const VOTES_UPDATED_LIVE: bool = true;

/// The round number on the board during an extra round (07-firmware-analysis 8 [Ф], "раунд = 1").
/// Open question: read from the firmware only, not yet seen on a device.
pub const EXTRA_ROUND_DISPLAY_NUMBER: u8 = 1;

/// The main timer in a first-technical round.
/// Open question: 07-firmware-analysis 8 [В] says only that the bout ends when votes diverge;
/// whether a clock runs meanwhile is unknown. If it does, it counts up from 0:00.
pub const FIRST_TECHNICAL_TIMER_RUNS: bool = false;

/// `Start` of a first-technical round clears the board.
/// Open question: the manual names zeroing only for the extra round; without it a 1-3-0 tie
/// carries over and one more judge would finish.
pub const FIRST_TECHNICAL_ZEROES_BOARD: bool = true;

/// First technical ends as soon as `decide` on the cumulative cards has a winner, also through a
/// warning, a third remark or a cancel. Documents the behaviour; no code reads it.
/// Open question: 09-judging-rules 2.1 (T32) says at least two judges simultaneously and gives no
/// window; 07-firmware-analysis 8 says the bout ends when votes diverge.
pub const FIRST_TECHNICAL_FINISH_IS_CUMULATIVE: bool = true;

/// Ticks between the 9 and 0 changes of the round number in a first-technical round.
/// Open question: the manual gives "номер раунда меняется 0/9" but not the speed [Г].
pub const FIRST_TECHNICAL_ROUND_TOGGLE_TICKS: u64 = 50;

/// Remarks and warnings survive the zeroing of the board before extra time.
/// Open question: T40 a.v and ФЛ24 п. 10 say they are not carried; the device's behaviour is
/// unknown (09-judging-rules 10), hardware capture decides.
pub const PENALTIES_CARRY_INTO_EXTRA_TIME: bool = false;

/// How the device keeps its point cells: `Raw` leaves penalties out of them. The rules layer takes
/// it as an argument; stage 2b passes this.
/// Open question: 07-firmware-analysis 8 says the firmware subtracts in the comparison and 4.3 lists
/// points and remarks apart, but the spec's "система в минус не уходит" may mean the cells or only
/// the comparison; hardware capture decides.
pub const DEVICE_POINT_STORAGE: DevicePointStorage = DevicePointStorage::Raw;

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
