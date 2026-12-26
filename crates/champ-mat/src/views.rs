//! What the screens show, built from the session's state alone: the hall's board and the
//! operator's screen. The windows draw these as they are and compute nothing. Red and blue stay
//! named fields: only the UI puts them left or right.

use std::collections::BTreeMap;

use champ_bout::guesses::EXTRA_TIMER_AT_ZERO_IS_TIED_WAIT;
use champ_bout::{
    decide, tul_stage, tul_votes, BoutSetup, BoutState, ClockTime, DeviceKind, Journal, Mode,
    Outcome, Prompt, RoundKind, RuleTimerKind, Side, TeamTally, TulMeeting, Verdict, Votes, WinBy,
    EXTRA_ROUND_SECONDS, TEAM_EXTRA_BOUT_ROUND, TEAM_EXTRA_BOUT_SECONDS, TUL_RESULT_STAGE,
    TUL_START_TENTHS,
};
use champ_core::{
    places, AthleteEntry, BoutKey, BoutPosition, Bracket, Delegation, Discipline, Division,
    DivisionEntryId, DivisionId, DivisionState, EntryId, Participant, Place, PlannedTul,
    Qualification, ReroundBasis, RoundStage, ScoredList, StrikeResult, Team, TeamBoutResult,
    TeamExtraResult, TeamMatch, TulName, VoteTally, TEAM_REGULAR_BOUTS,
};
use champ_store::{Store, StoreError};
use serde::Serialize;

use crate::device_slot::LinkLine;
use crate::hybrid::JudgeSource;
use crate::recovery::Banner;
use crate::results::ground_changed;
use crate::session::{Hint, MatSession, PromptId};
use crate::{board_category, bout_setup, category_label, Lang, Roster};

// ---- the hall's board ----

/// «Полуфинал, бой 1 из 2»: the round and the place among its bouts. No bout number and no
/// discipline word (spec 7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardHeader {
    pub mat: Option<u16>,
    pub category: String,
    pub position: Option<BoutPositionView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoutPositionView {
    pub stage: StageView,
    /// 1-based, among the round's real bouts.
    pub index: u32,
    pub count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum StageView {
    Final,
    Semifinal,
    Quarterfinal,
    /// 1/8 of the final and below.
    Fraction {
        denominator: u32,
    },
    ThirdPlace,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonLine {
    pub name: String,
    pub club: String,
}

/// An entrant in a bracket cell: the draw number as the old program printed it beside the name.
/// Only the operator's bracket carries it: the hall's board shows no numbers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntrantLine {
    #[serde(skip)]
    pub entry_id: DivisionEntryId,
    /// `None` before the draw.
    pub number: Option<u16>,
    pub name: String,
    pub club: String,
    /// A team's name stays whole; a person's is shortened to the surname and initials.
    pub team: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub coach: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub region: String,
}

/// One side of the board. `cells` has a place for each of the five judges: `None` for the fifth
/// in sparring, whose cell is no judge's; tenths in the tul-like modes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardSide {
    pub name: String,
    pub club: String,
    pub cells: Vec<Option<u16>>,
    pub remarks: u8,
    pub warnings: u8,
    /// The sum of the cells in the tul-like modes; `None` where the votes are the total.
    pub total: Option<i16>,
}

/// «2-Й РАУНД»: round `index` of `count`; `index` is `None` in the extra round and the first
/// technical.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundLine {
    pub kind: RoundKind,
    pub index: Option<u8>,
    pub count: u8,
}

/// The next pair on the waiting screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairLine {
    pub header: BoardHeader,
    pub red: PersonLine,
    pub blue: PersonLine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TulStage {
    /// Before the first tul, or between attempts.
    Ready,
    FirstTul,
    SecondTul,
    Result,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TulStageView {
    pub stage: TulStage,
    /// 1 for the meeting's tuls, 2 and on for each tie-break.
    pub attempt: u8,
    pub tie_break: bool,
    pub tuls: u8,
}

/// Summary of a completed tul pass (votes and chosen tul name) for board history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TulPassScoreView {
    pub pass: u8,
    pub tul_name: Option<String>,
    pub red_votes: u8,
    pub blue_votes: u8,
    pub draw_votes: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TraditionalStageView {
    Ready,
    Running,
    Ended,
}

/// A closed fight of a team match. `differences` are the judges' points, red minus blue
/// (`FightResult::judge_differences`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FightLine {
    pub fight: u8,
    pub votes: Votes,
    pub winner: Option<Side>,
    pub differences: [i16; 4],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeaderRow {
    pub rank: Option<u16>,
    pub name: String,
    pub club: String,
    pub total: u32,
    pub strikes_done: u8,
    pub strikes_total: u8,
    pub finished: bool,
    pub eliminated: bool,
    pub withdrawn: bool,
    pub in_reround: bool,
}

/// The board in the hall. `paused` says only «ПАУЗА»: the reason and the doctor's timer are the
/// operator's (`OperatorView::rule_timers`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "screen",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum BoardView {
    Waiting {
        tournament: String,
        next: Option<PairLine>,
    },
    Sparring {
        header: BoardHeader,
        time: String,
        round: RoundLine,
        paused: bool,
        in_break: bool,
        red: BoardSide,
        blue: BoardSide,
        votes: Option<Votes>,
        winner: Option<Side>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        winner_hidden: bool,
    },
    Tul {
        header: BoardHeader,
        team: bool,
        tul_name: Option<String>,
        stage: TulStageView,
        red: BoardSide,
        blue: BoardSide,
        votes: Option<Votes>,
        winner: Option<Side>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        pass_scores: Vec<TulPassScoreView>,
    },
    Traditional {
        header: BoardHeader,
        time: String,
        stage: TraditionalStageView,
        red: BoardSide,
        blue: BoardSide,
        winner: Option<Side>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        winner_hidden: bool,
    },
    TeamSparring {
        header: BoardHeader,
        time: String,
        fight: u8,
        paused: bool,
        in_break: bool,
        red: BoardSide,
        blue: BoardSide,
        tally: TeamTally,
        fights: Vec<FightLine>,
        winner: Option<Side>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        winner_hidden: bool,
    },
    Leaders {
        header: BoardHeader,
        rows: Vec<LeaderRow>,
    },
}

// ---- the operator's screen ----

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceLine {
    pub kind: DeviceKind,
    /// `None` for the emulator and manual entry.
    pub link: Option<LinkLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DivisionRow {
    pub id: DivisionId,
    pub label: String,
    pub state: DivisionState,
    pub played: u32,
    pub bouts: u32,
    pub scored: bool,
    pub selected: bool,
    pub on_board: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DivisionDetail {
    pub id: DivisionId,
    pub label: String,
    pub bracket: Option<BracketView>,
    pub scored: Option<ScoredView>,
}

/// The rounds from the first to the final; red is the upper entrant of every pair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BracketView {
    pub rounds: Vec<Vec<BracketCell>>,
    pub third_place: Option<BracketCell>,
    /// The medal places known so far, best first.
    pub places: Vec<PlaceLine>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CellState {
    /// The pair is not complete yet.
    Waiting,
    Ready,
    Selected,
    OnBoard,
    Played,
    /// A pair with one entrant: no bout, nothing to select.
    Bye,
}

/// `number` is the bout's number once its pair is complete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BracketCell {
    pub key: BoutKey,
    pub number: Option<u32>,
    pub position: Option<BoutPositionView>,
    pub red: Option<EntrantLine>,
    pub blue: Option<EntrantLine>,
    pub winner: Option<Side>,
    pub state: CellState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceLine {
    pub place: Place,
    pub entrant: PersonLine,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScoredView {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub can_close: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub power_meter: bool,
    pub rows: Vec<LeaderRow>,
    /// The places a re-round is due for.
    pub rerounds: Vec<u16>,
    pub rounds: Vec<ScoredRoundView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScoredRoundView {
    pub round_no: u16,
    pub contested_place: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub basis: Option<ReroundBasis>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_boards: Option<u8>,
    pub strike_labels: Vec<StrikeLabel>,
    pub entries: Vec<StrikeEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StrikeLabel {
    pub number: u8,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StrikeEntry {
    pub entrant: DivisionEntryId,
    pub name: String,
    pub withdrawn: bool,
    pub strikes: Vec<Option<StrikeResult>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revisions: Vec<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<EntrantLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TulPick {
    pub pass_no: u8,
    pub tie_break: bool,
    pub chosen: Option<TulName>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<TulName>,
    pub available: Vec<TulName>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamMatchView {
    pub started: bool,
    pub red_absent: u8,
    pub blue_absent: u8,
    pub absent_penalty: u16,
    pub regular_fights: u8,
    pub tally: TeamTally,
    pub fights: Vec<FightLine>,
    pub extra_due: bool,
    pub red_fighters: Vec<String>,
    pub blue_fighters: Vec<String>,
    pub extra_fighters: Option<(String, String)>,
    pub red_roster: Vec<TeamFighter>,
    pub blue_roster: Vec<TeamFighter>,
    pub lineup: Vec<FightPair>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TeamFighter {
    pub id: EntryId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FightPair {
    pub fight: u8,
    pub red: EntryId,
    pub blue: EntryId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BoutPhase {
    /// Selected, not on the board.
    Selected,
    /// On the board while the box still shows the last bout.
    StaleBoard,
    Ready,
    Running,
    Paused,
    Break,
    /// A tie that goes on: the wait for the extra round or the first technical, or another tul.
    /// The board shows no pause for it.
    TiedWait,
    Ended,
}

/// The selected bout, or the one on the board. `board` is the same picture as the hall's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoutPanel {
    pub division: DivisionId,
    pub key: BoutKey,
    pub number: u32,
    pub on_board: bool,
    pub phase: BoutPhase,
    pub board: BoardView,
}

/// A prompt of the rules layer, each once; it decides nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptView {
    pub id: PromptId,
    pub prompt: Prompt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveRuleTimer {
    pub kind: RuleTimerKind,
    pub side: Side,
    pub seconds: u16,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MedicalLeft {
    pub red: u16,
    pub blue: u16,
}

/// The doctor's and the equipment timers: the operator's alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleTimersView {
    pub active: Option<ActiveRuleTimer>,
    /// Seconds of medical time left per athlete in this bout.
    pub medical_left: MedicalLeft,
}

/// The one main action of the screen (spec 8.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PrimaryAction {
    ShowOnBoard,
    /// The rules layer's winner. `stored_as` is the ground the bracket gets when it is not `by`:
    /// an earlier period the rules layer decides, though the box went on from it.
    ConfirmWinner {
        winner: Side,
        by: WinBy,
        name: String,
        stored_as: Option<WinBy>,
    },
    /// Nothing to play in the selected division: the next bout elsewhere, for `SelectBout`.
    NextBout {
        division: DivisionId,
        key: BoutKey,
    },
    /// The box did not take the setup: set it up by hand. `time` is the round's length in the
    /// countdown modes.
    SetUpBox {
        mode: Mode,
        time: Option<String>,
    },
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperatorView {
    pub result_revision: u64,
    pub last_result_target: Option<crate::BoutTarget>,
    /// Mat-scoped, immutable source for on-demand phone requests. Never sent to a webview.
    #[serde(skip)]
    pub mat_brackets: MatBrackets,
    #[serde(skip)]
    pub phone_attempt: Option<u64>,
    #[serde(skip)]
    pub judge_attempts: [Option<u64>; 5],
    /// Blocks judge keys only. A timekeeper can still resume a paused bout.
    #[serde(skip)]
    pub judge_locked: bool,
    /// Native shell context. The operator's board payload stays independent of the secretary.
    #[serde(skip)]
    pub tournament_name: String,
    pub device: DeviceLine,
    pub banner: Option<Banner>,
    /// Results saved whose journal file is behind them: with `JournalFailed` while the bout's
    /// journal writes, the next bout can still be confirmed (`MatError::JournalBehind` is no
    /// refusal).
    pub results_behind: u32,
    pub hints: Vec<Hint>,
    pub divisions: Vec<DivisionRow>,
    pub selected_division: Option<DivisionDetail>,
    pub bout: Option<BoutPanel>,
    pub prompts: Vec<PromptView>,
    pub rule_timers: RuleTimersView,
    pub primary_action: PrimaryAction,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_recovery: Option<crate::queue::FinalRecovery>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra_pair: Option<crate::queue::ExtraPair>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel_resume: Option<crate::session::PanelResumeOffer>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub panel_carry_active: bool,
    /// `UndoResult` has something to take back.
    pub can_undo: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub winner_display: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tul_picker: Vec<TulPick>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tul_capture: Option<TulCaptureStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team_match: Option<TeamMatchView>,
    #[serde(skip_serializing_if = "is_default_hybrid")]
    pub hybrid_judges: [JudgeSource; 5],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub source_changes: Vec<crate::hybrid::JudgeSourceChange>,
}

fn is_default_hybrid(judges: &[JudgeSource; 5]) -> bool {
    judges.iter().all(|s| *s == JudgeSource::Default)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TulCaptureStatus {
    pub captured: u8,
    pub required: u8,
    pub can_capture: bool,
}

// ---- builders ----

impl MatSession {
    /// The bout on the board; the finished bout with an operator-controlled winner overlay;
    /// leaders explicitly shown by the operator; else the waiting screen.
    pub fn board_view(&self) -> BoardView {
        if let Some(screen) = self.bout_screen() {
            return without_winner(screen);
        }
        if let Some((finished, visible)) = self.finished_board() {
            return if visible {
                finished.clone()
            } else {
                without_winner(finished.clone())
            };
        }
        let data = self.view_data();
        if let Some(leaders) = self.leaders_on_board().and_then(|d| self.leaders(data, d)) {
            return leaders;
        }
        BoardView::Waiting {
            tournament: data.name.clone(),
            next: self.next_pair(data),
        }
    }

    pub fn operator_view(&self) -> OperatorView {
        let data = self.view_data();
        let rule_clock = self.rule_clock();
        OperatorView {
            result_revision: self.result_revision(),
            last_result_target: self.last_result_target(),
            mat_brackets: MatBrackets {
                data: self.shared_view_data(),
                lang: self.lang(),
                selected: self.selected(),
                on_board: self.on_board(),
            },
            final_recovery: self.final_recovery(),
            extra_pair: self.extra_pair(),
            panel_resume: self.panel_resume_offer(),
            panel_carry_active: self.panel_carry_active(),
            phone_attempt: self.phone_attempt(),
            judge_attempts: champ_bout::JudgeId::ALL.map(|judge| self.judge_attempt(judge)),
            judge_locked: self.judge_locked(),
            tournament_name: data.name.clone(),
            device: DeviceLine {
                kind: self.device().kind(),
                link: self.device().link_line(),
            },
            banner: self.banner(),
            results_behind: u32::try_from(self.results_behind()).unwrap_or(u32::MAX),
            hints: self.hints().to_vec(),
            divisions: self.division_rows(data),
            selected_division: self.division_detail(data),
            bout: self.bout_panel(data),
            prompts: self
                .prompts()
                .iter()
                .map(|p| PromptView {
                    id: p.id,
                    prompt: p.prompt.clone(),
                })
                .collect(),
            rule_timers: RuleTimersView {
                active: rule_clock
                    .active()
                    .map(|(kind, side, seconds)| ActiveRuleTimer {
                        kind,
                        side,
                        seconds,
                        paused: rule_clock.paused(),
                    }),
                medical_left: MedicalLeft {
                    red: rule_clock.medical_remaining(Side::Red),
                    blue: rule_clock.medical_remaining(Side::Blue),
                },
            },
            primary_action: self.primary_action(data),
            can_undo: self.can_undo(),
            winner_display: self.finished_board().map(|(_, visible)| visible),
            tul_picker: self.tul_picker(),
            tul_capture: self.tul_capture_status(),
            team_match: self.team_match_view(data),
            hybrid_judges: self.hybrid_config().judges,
            source_changes: self.source_changes(),
        }
    }

    pub(crate) fn tul_picker(&self) -> Vec<TulPick> {
        let Some((division, Some(key))) = self.selected() else {
            return Vec::new();
        };
        let data = self.view_data();
        let Some(cached) = data.division(division) else {
            return Vec::new();
        };
        let d = &cached.division;
        let Some(b) = cached.bracket.as_ref() else {
            return Vec::new();
        };
        if d.discipline != champ_core::Discipline::Tul {
            return Vec::new();
        }
        let Ok((Some(red), Some(blue))) = b.bout_entrants(key) else {
            return Vec::new();
        };
        let Ok(count) = b.tuls_for(key, d.tuls_at(b, key)) else {
            return Vec::new();
        };
        let count = match count {
            champ_core::TulsPerMeeting::One => 1u8,
            champ_core::TulsPerMeeting::Two => 2u8,
        };
        let journal = self.journal();
        let meeting = journal.and_then(Journal::derived_tul);
        let stage = journal
            .and_then(Journal::last_state)
            .map_or(0, |s| tul_stage(s.timer));
        let extra = meeting.as_ref().and_then(|m| {
            let pass = tul_pass_count(m);
            if m.another_tul_due {
                pass.checked_add(1)
            } else if stage == 2 && m.winner.is_none() && m.attempts.len() > 1 {
                Some(pass)
            } else {
                None
            }
        });
        let pass_numbers = if let Some(extra) = extra {
            extra..=extra
        } else {
            let next = match stage {
                0 if meeting.as_ref().is_none_or(|m| m.attempts.is_empty()) => 1,
                1 if meeting.as_ref().is_some_and(|m| m.attempts.len() == 1) => 2,
                _ => return Vec::new(),
            };
            next..=count
        };
        let qual = |id| data.tul_qualification(d, id);
        let (red, blue) = (qual(red), qual(blue));
        pass_numbers
            .map(|pass_no| {
                let tie_break = extra.is_some();
                let pool = champ_core::meeting_pool_for_pass(red, blue, pass_no, tie_break);
                let used: Vec<String> = (1..=pass_no.max(count))
                    .filter(|&n| n != pass_no)
                    .filter_map(|n| self.chosen_tul(n))
                    .map(|t| t.0.to_lowercase())
                    .collect();
                let filtered: Vec<_> = pool
                    .iter()
                    .filter(|t| !used.contains(&t.0.to_lowercase()))
                    .cloned()
                    .collect();
                // Forbid repeating a tul while unused tuls remain in the pool; fall back only
                // when the pool itself is exhausted (e.g. single-tul 10 gup or extended tie-break).
                let available = if filtered.is_empty() { pool } else { filtered };
                TulPick {
                    pass_no,
                    tie_break,
                    chosen: self.chosen_tul(pass_no).cloned(),
                    preview: self
                        .previewed_tul(pass_no)
                        .map(|row| &row.tul)
                        .filter(|tul| available.contains(tul))
                        .cloned(),
                    available,
                }
            })
            .collect()
    }

    fn team_match_view(&self, data: &ViewData) -> Option<TeamMatchView> {
        let (division, Some(key)) = self.selected()? else {
            return None;
        };
        let cached = data.division(division)?;
        let d = &cached.division;
        if crate::device_mode(d).ok()? != Mode::TeamSparring {
            return None;
        }
        let b = cached.bracket.as_ref()?;
        let (Some(red), Some(blue)) = b.bout_entrants(key).ok()? else {
            return None;
        };
        let setup = b.bout(key).ok()?.team.as_ref();
        let red_absent = setup.map_or(0, |t| t.red_absent);
        let blue_absent = setup.map_or(0, |t| t.blue_absent);
        let absent_penalty = setup.map_or(self.absent_penalty(), |t| t.absent_penalty);
        let journal = self
            .journal()
            .filter(|_| self.on_board() == Some((division, key)));
        let result = journal.and_then(Journal::derived_team_match);
        let extra_due = result
            .as_ref()
            .is_some_and(|r| r.extra_bout_due || r.fight_numbers.contains(&TEAM_EXTRA_BOUT_ROUND))
            || self.frame().is_some_and(|s| {
                journal.is_some()
                    && s.mode == Mode::TeamSparring
                    && (s.round == TEAM_EXTRA_BOUT_ROUND
                        || s.round_kind == RoundKind::FirstTechnical)
            });
        let red_roster = data.team_roster(d, red);
        let blue_roster = data.team_roster(d, blue);
        let lineup = (1..=TEAM_REGULAR_BOUTS)
            .filter_map(|fight| {
                let (red, blue) = if let Some(j) = journal {
                    let (r, b) = j.team_bout_fighters(fight)?;
                    (EntryId(r), EntryId(b))
                } else {
                    let bout = setup?.bouts.iter().find(|bout| bout.seq == fight)?;
                    (bout.red_fighter?, bout.blue_fighter?)
                };
                Some(FightPair { fight, red, blue })
            })
            .collect();
        let saved = setup.filter(|_| journal.is_none());
        let extra_due = extra_due || saved.is_some_and(|team| !team.extra.is_empty());
        let extra_names = |members: &[TeamFighter]| {
            if extra_due {
                members.iter().map(|e| e.name.clone()).collect()
            } else {
                Vec::new()
            }
        };
        let tally = result.map_or_else(
            || {
                let score = setup.map(TeamMatch::score).unwrap_or_default();
                let capped = |v| u8::try_from(v).unwrap_or(u8::MAX);
                TeamTally {
                    red: capped(score.red),
                    blue: capped(score.blue),
                    draws: capped(score.tie),
                }
            },
            |r| r.tally,
        );
        let fights = match (journal, saved) {
            (Some(j), _) => fight_lines(j),
            (_, Some(team)) => data
                .team_protocol(team)
                .into_iter()
                .filter_map(|row| {
                    let votes = row.votes?;
                    // The operator's summary uses votes only. The hall board always uses live cards.
                    Some(FightLine {
                        fight: row.fight,
                        votes,
                        winner: decide(votes),
                        differences: [0; 4],
                    })
                })
                .collect(),
            _ => Vec::new(),
        };
        Some(TeamMatchView {
            started: setup.is_some(),
            red_absent,
            blue_absent,
            absent_penalty,
            regular_fights: TEAM_REGULAR_BOUTS,
            tally,
            fights,
            extra_due,
            red_fighters: extra_names(&red_roster),
            blue_fighters: extra_names(&blue_roster),
            red_roster,
            blue_roster,
            lineup,
            extra_fighters: if let Some(extra) = saved.and_then(|team| team.extra.first()) {
                data.fighter_name(Some(extra.red_fighter))
                    .zip(data.fighter_name(Some(extra.blue_fighter)))
            } else {
                journal
                    .and_then(|_| self.selected_extra_fighters())
                    .map(|(r, b)| (r.into(), b.into()))
            },
        })
    }

    // ---- the bout ----

    /// The bout's header; with its division unknown to the views, no category and no position.
    fn header(&self, data: &ViewData, division: DivisionId, key: BoutKey) -> BoardHeader {
        let found = data.division(division);
        BoardHeader {
            mat: self.mat(),
            category: found
                .map(|c| board_category(&c.division, self.lang()))
                .unwrap_or_default(),
            position: found
                .and_then(|c| c.bracket.as_ref())
                .and_then(|b| b.bout_position(key).ok())
                .map(position_view),
        }
    }

    /// The bout on the board as the box shows it, from the first frame after the box was cleared;
    /// before it, the bout's start. After a power cut nobody took over yet, the board before the
    /// cut, not the blank box.
    fn on_board_reading(&self) -> Option<(&BoutSetup, Reading<'_>)> {
        let setup = self.board_setup()?;
        let journal = self.journal()?;
        let frame = self
            .restarted_board()
            .or_else(|| self.frame())
            .filter(|f| self.gate_open() && f.mode == setup.mode);
        let mut reading = Reading::new(setup, frame, Some(journal));
        if self.restarted_board().is_some() && reading.shown {
            // The bout stands still until the operator takes over.
            reading.state.flags.main_timer_running = false;
            reading.paused = true;
        }
        Some((setup, reading))
    }

    /// `None` only when no bout is on the board.
    pub(crate) fn bout_screen(&self) -> Option<BoardView> {
        let (division, key) = self.on_board()?;
        let (setup, reading) = self.on_board_reading()?;
        Some(self.screen(self.view_data(), division, key, setup, &reading))
    }

    fn screen(
        &self,
        data: &ViewData,
        division: DivisionId,
        key: BoutKey,
        setup: &BoutSetup,
        r: &Reading,
    ) -> BoardView {
        let header = self.header(data, division, key);
        let s = &r.state;
        let winner = r.winner.map(|o| o.winner);
        match setup.mode {
            Mode::Sparring => BoardView::Sparring {
                header,
                time: clock(r.time),
                round: r.round_line(setup),
                paused: r.paused,
                in_break: s.flags.in_break,
                red: sparring_side(setup, s, Side::Red),
                blue: sparring_side(setup, s, Side::Blue),
                votes: r.sparring_votes,
                winner,
                winner_hidden: false,
            },
            Mode::TeamSparring => BoardView::TeamSparring {
                header,
                time: clock(r.time),
                fight: s.round,
                paused: r.paused,
                in_break: s.flags.in_break,
                red: sparring_side(setup, s, Side::Red),
                blue: sparring_side(setup, s, Side::Blue),
                tally: r
                    .journal
                    .and_then(hybrid_team_tally)
                    .or(s.team)
                    .unwrap_or(TeamTally {
                        red: 0,
                        blue: 0,
                        draws: 0,
                    }),
                fights: r.journal.map(fight_lines).unwrap_or_default(),
                winner,
                winner_hidden: false,
            },
            Mode::Tul | Mode::TeamTul => {
                let meeting = r.journal.and_then(Journal::derived_tul);
                let captured = self.tul_capture_status();
                let (pass, stage, cells) =
                    if let (Some(status), Some(meeting)) = (captured, meeting.as_ref()) {
                        let next_pass = status.captured.saturating_add(1);
                        let next_selected = status.captured > 0
                            && meeting.winner.is_none()
                            && self.chosen_tul(next_pass).is_some();
                        r.captured_tul_screen(setup, &status, meeting, next_selected)
                    } else {
                        let pass = meeting.as_ref().map_or(1, tul_pass_count).max(1);
                        (
                            pass,
                            r.tul_stage(setup, meeting.as_ref(), pass),
                            r.tul_cells(meeting.as_ref()),
                        )
                    };
                let pass_scores = self.tul_pass_scores(
                    meeting.as_ref(),
                    r.journal.is_some_and(Journal::uses_tul_capture),
                );
                BoardView::Tul {
                    header,
                    team: setup.mode == Mode::TeamTul,
                    tul_name: self.chosen_tul(pass).map(|t| t.0.clone()),
                    stage,
                    red: tul_side(setup, s, Side::Red, cells.map(|c| c[0])),
                    blue: tul_side(setup, s, Side::Blue, cells.map(|c| c[1])),
                    votes: cells.map(|[red, blue]| tul_votes(&red, &blue)),
                    winner,
                    pass_scores,
                }
            }
            Mode::TraditionalSparring => BoardView::Traditional {
                header,
                time: clock(s.timer),
                stage: r.traditional_stage(),
                red: tul_side(setup, s, Side::Red, None),
                blue: tul_side(setup, s, Side::Blue, None),
                winner,
                winner_hidden: false,
            },
        }
    }

    fn tul_pass_scores(
        &self,
        meeting: Option<&TulMeeting>,
        uses_capture: bool,
    ) -> Vec<TulPassScoreView> {
        let Some(meeting) = meeting else {
            return Vec::new();
        };
        let decisive = meeting.decisive_attempt().map(|(index, _)| index);
        let mut scores = Vec::new();
        let mut pass = 0u8;
        for (index, attempt) in meeting.attempts.iter().enumerate() {
            if decisive.is_some_and(|last| index > last) {
                break;
            }
            let tie_break = index > 0;
            let completed: &[champ_bout::TulCards] = if attempt.concluded || decisive == Some(index)
            {
                attempt.scored_performances(tie_break)
            } else if uses_capture {
                &attempt.performances[..]
            } else if attempt.performances.len() > 1 {
                &attempt.performances[..attempt.performances.len() - 1]
            } else {
                &[]
            };
            for cards in completed {
                pass = pass.saturating_add(1);
                let red = cards.red.map(u16::from);
                let blue = cards.blue.map(u16::from);
                let votes = tul_votes(&red, &blue);
                scores.push(TulPassScoreView {
                    pass,
                    tul_name: self.chosen_tul(pass).map(|t| t.0.clone()),
                    red_votes: votes.red,
                    blue_votes: votes.blue,
                    draw_votes: votes.draw,
                });
            }
        }
        scores
    }

    /// The selected bout, or the one on the board, for the operator's panel.
    fn bout_panel(&self, data: &ViewData) -> Option<BoutPanel> {
        if let Some((division, key)) = self.on_board() {
            let (setup, reading) = self.on_board_reading()?;
            let phase = if self.gate_open() {
                reading.phase(setup)
            } else {
                BoutPhase::StaleBoard
            };
            return Some(BoutPanel {
                division,
                key,
                number: u32::from(setup.bout_number),
                on_board: true,
                phase,
                board: self.screen(data, division, key, setup, &reading),
            });
        }
        let (division, key) = self.selected()?;
        let key = key?;
        let cached = data.division(division)?;
        let b = cached.bracket.as_ref()?;
        let roster = data.roster(&cached.division);
        let setup = bout_setup(&cached.division, b, key, &roster, self.lang()).ok()?;
        let reading = Reading::new(&setup, None, None);
        Some(BoutPanel {
            division,
            key,
            number: b.bout(key).ok()?.number,
            on_board: false,
            phase: BoutPhase::Selected,
            board: self.screen(data, division, key, &setup, &reading),
        })
    }

    fn primary_action(&self, data: &ViewData) -> PrimaryAction {
        if self.on_board().is_some() {
            return self.action_on_board();
        }
        if let Some((_, Some(_))) = self.selected() {
            return PrimaryAction::ShowOnBoard;
        }
        for cached in &data.divisions {
            if let Some(key) = cached.bracket.as_ref().and_then(next_bout) {
                return PrimaryAction::NextBout {
                    division: cached.division.id,
                    key,
                };
            }
        }
        PrimaryAction::None
    }

    fn action_on_board(&self) -> PrimaryAction {
        let (Some(journal), Some((setup, reading))) = (self.journal(), self.on_board_reading())
        else {
            return PrimaryAction::None;
        };
        let refused = self.hints().iter().any(|h| {
            matches!(
                h,
                Hint::SetupNotSent(_)
                    | Hint::SetUpTheBox(_)
                    | Hint::PanelSetup {
                        status: crate::SetupStatus::WriteFailed
                            | crate::SetupStatus::Uncertain
                            | crate::SetupStatus::Refused,
                        ..
                    }
            )
        });
        if refused && !self.bout_played() {
            return set_up_box(setup);
        }
        // Before the box is cleared nothing on it is the bout's.
        if !self.gate_open() {
            return PrimaryAction::None;
        }
        match reading.winner {
            Some(outcome)
                if !reading.state.flags.main_timer_running
                    || matches!(setup.mode, Mode::Tul | Mode::TeamTul) =>
            {
                PrimaryAction::ConfirmWinner {
                    winner: outcome.winner,
                    by: outcome.by,
                    name: participant(setup, outcome.winner).name,
                    stored_as: if setup.mode == Mode::Sparring {
                        ground_changed(journal, outcome.by)
                    } else {
                        None
                    },
                }
            }
            _ => PrimaryAction::None,
        }
    }

    // ---- the waiting and the leaders' screens ----

    fn next_pair(&self, data: &ViewData) -> Option<PairLine> {
        let (division, key) = self.selected()?;
        let key = key?;
        let cached = data.division(division)?;
        let (red, blue) = cached.bracket.as_ref()?.bout_entrants(key).ok()?;
        let roster = data.roster(&cached.division);
        Some(PairLine {
            header: self.header(data, division, key),
            red: person(&roster, red?),
            blue: person(&roster, blue?),
        })
    }

    fn leaders(&self, data: &ViewData, division: DivisionId) -> Option<BoardView> {
        let cached = data.division(division)?;
        let list = cached.list.as_ref()?;
        Some(BoardView::Leaders {
            header: BoardHeader {
                mat: self.mat(),
                category: board_category(&cached.division, self.lang()),
                position: None,
            },
            rows: leader_rows(list, &data.roster(&cached.division)),
        })
    }

    // ---- divisions and the bracket ----

    fn division_rows(&self, data: &ViewData) -> Vec<DivisionRow> {
        let selected = self.selected().map(|(d, _)| d);
        let on_board = self.on_board().map(|(d, _)| d);
        data.divisions
            .iter()
            .map(|cached| {
                let d = &cached.division;
                let (state, played, bouts) = match (&cached.bracket, &cached.list) {
                    (Some(b), _) => {
                        let (played, bouts) = bout_counts(b);
                        (b.state(), played, bouts)
                    }
                    (None, Some(list)) => (scored_state(list, d.discipline), 0, 0),
                    (None, None) => (DivisionState::Draft, 0, 0),
                };
                DivisionRow {
                    id: d.id,
                    label: category_label(d, self.lang()),
                    state,
                    played,
                    bouts,
                    scored: cached.list.is_some(),
                    selected: selected == Some(d.id),
                    on_board: on_board == Some(d.id),
                }
            })
            .collect()
    }

    fn division_detail(&self, data: &ViewData) -> Option<DivisionDetail> {
        let (division, selected_key) = self.selected()?;
        data.detail(division, self.lang(), selected_key, self.on_board())
    }
}

/// Reuse precisely the mat's queue. A refresh replaces the underlying Arc,
/// including for assignment changes with the same IDs and athlete edits.
#[derive(Clone)]
pub struct MatBrackets {
    data: std::sync::Arc<ViewData>,
    lang: Lang,
    selected: Option<(DivisionId, Option<BoutKey>)>,
    on_board: Option<(DivisionId, BoutKey)>,
}

impl std::fmt::Debug for MatBrackets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MatBrackets")
            .field("count", &self.data.divisions.len())
            .finish()
    }
}

impl PartialEq for MatBrackets {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.data, &other.data)
            && self.lang == other.lang
            && self.selected == other.selected
            && self.on_board == other.on_board
    }
}

impl Eq for MatBrackets {}

impl MatBrackets {
    /// Validate a marshalling action against the actual queue rather than the
    /// short public code, the selected bout or the athlete's display name.
    pub fn attendance_identity(&self, division: i64, entry: i64) -> Option<(i64, bool)> {
        let cached = self.data.division(DivisionId(division))?;
        cached.bracket.as_ref()?;
        let entrant = cached.division.entrants.iter().find(|e| e.id.0 == entry)?;
        Some(match entrant.participant {
            Participant::Athlete(id) => (id.0, false),
            Participant::Team(id) => (id.0, true),
        })
    }

    pub fn choices(&self) -> Vec<(String, String)> {
        self.data
            .divisions
            .iter()
            .filter(|c| c.bracket.is_some())
            .map(|c| {
                (
                    c.division.id.0.to_string(),
                    category_label(&c.division, self.lang),
                )
            })
            .collect()
    }

    pub fn current(&self) -> Option<String> {
        self.on_board
            .map(|(id, _)| id)
            .or(self.selected.map(|(id, _)| id))
            .map(|id| id.0.to_string())
    }

    pub fn get(&self, key: &str) -> Option<DivisionDetail> {
        let id = DivisionId(key.parse().ok()?);
        self.data.division(id)?.bracket.as_ref()?;
        let selected = self
            .selected
            .filter(|(d, _)| *d == id)
            .and_then(|(_, key)| key);
        self.data.detail(id, self.lang, selected, self.on_board)
    }
}

impl ViewData {
    fn detail(
        &self,
        division: DivisionId,
        lang: Lang,
        selected_key: Option<BoutKey>,
        on_board: Option<(DivisionId, BoutKey)>,
    ) -> Option<DivisionDetail> {
        let cached = self.division(division)?;
        let roster = self.roster(&cached.division);
        let on_board = on_board
            .filter(|(id, _)| *id == division)
            .map(|(_, key)| key);
        Some(DivisionDetail {
            id: division,
            label: category_label(&cached.division, lang),
            bracket: cached
                .bracket
                .as_ref()
                .map(|b| bracket_view(b, &roster, selected_key, on_board)),
            scored: cached.list.as_ref().map(|list| {
                let power_meter = matches!(
                    cached.division.discipline,
                    Discipline::PowerMeter | Discipline::ChildPower
                );
                ScoredView {
                    closed: power_meter && list.closed,
                    can_close: power_meter && list.can_close(),
                    power_meter,
                    rows: leader_rows(list, &roster),
                    rerounds: list
                        .available_rerounds()
                        .into_iter()
                        .map(|r| r.contested_place)
                        .collect(),
                    rounds: strike_rounds(division, list, &roster, &self.strike_revisions),
                }
            }),
        })
    }
}

/// A division as the views read it.
#[derive(Debug, Clone)]
pub(crate) struct CachedDivision {
    division: Division,
    bracket: Option<Bracket>,
    list: Option<ScoredList>,
}

/// What the views read from the store: the divisions in their order and who stands behind their
/// entries. The session keeps it and reads it again after its own writes.
#[derive(Debug, Clone, Default)]
pub(crate) struct ViewData {
    name: String,
    divisions: Vec<CachedDivision>,
    entries: Vec<AthleteEntry>,
    teams: Vec<Team>,
    delegations: Vec<Delegation>,
    strike_revisions: BTreeMap<(DivisionId, u16, DivisionEntryId, u8), u64>,
}

impl ViewData {
    pub(crate) fn load(
        store: &Store,
        ids: Vec<DivisionId>,
        mat: Option<u16>,
    ) -> Result<ViewData, StoreError> {
        let mut divisions = Vec::new();
        for id in ids {
            let (division, bracket, list) = store.load_division(id)?;
            divisions.push(CachedDivision {
                division,
                bracket,
                list,
            });
        }
        // Standalone, unnumbered training programs keep their authored sequence.
        if mat.is_some() || divisions.iter().any(|c| c.division.code.is_some()) {
            divisions.sort_by_key(|c| crate::setup::queue_order(&c.division));
        } else {
            divisions.sort_by_key(|c| (c.division.seq, c.division.id));
        }
        let name = match store.load_settings() {
            Ok(settings) => settings.name,
            Err(StoreError::NotFound(_)) => String::new(),
            Err(e) => return Err(e),
        };
        let mut strike_revisions = BTreeMap::new();
        if divisions.iter().any(|c| c.list.is_some()) {
            for item in store.load_outbox()? {
                if let Some((div_s, rest)) = item.id.split_once("-strike-") {
                    let mut parts = rest.split('-');
                    if let (
                        Ok(div),
                        Some(round_s),
                        Some(entrant_s),
                        Some(strike_s),
                        Some(rev_s),
                        None,
                    ) = (
                        div_s.parse::<i64>(),
                        parts.next(),
                        parts.next(),
                        parts.next(),
                        parts.next(),
                        parts.next(),
                    ) {
                        if let (Ok(round_no), Ok(entrant), Ok(strike_no), Ok(rev)) = (
                            round_s.parse::<u16>(),
                            entrant_s.parse::<i64>(),
                            strike_s.parse::<u8>(),
                            rev_s.parse::<u64>(),
                        ) {
                            let entry = strike_revisions
                                .entry((
                                    DivisionId(div),
                                    round_no,
                                    DivisionEntryId(entrant),
                                    strike_no,
                                ))
                                .or_insert(0);
                            if rev > *entry {
                                *entry = rev;
                            }
                        }
                    }
                }
            }
        }
        Ok(ViewData {
            name,
            divisions,
            entries: store.load_entries()?,
            teams: store.load_teams()?,
            delegations: store.load_delegations()?,
            strike_revisions,
        })
    }

    fn division(&self, id: DivisionId) -> Option<&CachedDivision> {
        self.divisions.iter().find(|c| c.division.id == id)
    }

    pub(crate) fn has_configured_rounds(&self, id: DivisionId, key: BoutKey) -> bool {
        self.division(id)
            .and_then(|entry| entry.division.round_rules_at(entry.bracket.as_ref()?, key))
            .is_some()
    }

    pub(crate) fn bout_winner(&self, id: DivisionId, key: BoutKey) -> Option<Side> {
        self.division(id)?
            .bracket
            .as_ref()?
            .bout(key)
            .ok()?
            .winner
            .map(bout_side)
    }

    pub(crate) fn planned_tuls(&self, id: DivisionId, key: BoutKey) -> Option<&[PlannedTul]> {
        Some(
            &self
                .division(id)?
                .bracket
                .as_ref()?
                .bout(key)
                .ok()?
                .planned_tuls,
        )
    }

    pub(crate) fn is_scored(&self, id: DivisionId) -> bool {
        self.division(id).is_some_and(|d| d.list.is_some())
    }

    pub(crate) fn team_roster(&self, d: &Division, id: DivisionEntryId) -> Vec<TeamFighter> {
        team_roster_in(d, id, &self.entries, &self.teams)
    }

    fn fighter_name(&self, id: Option<EntryId>) -> Option<String> {
        fighter_name_in(&self.entries, id?)
    }

    // The .champ file travels to the secretary without the mat's per-press journal.
    fn team_protocol(&self, team: &TeamMatch) -> Vec<TeamProtocolFight> {
        let votes = |t: VoteTally| Votes {
            red: t.red,
            draw: t.tie,
            blue: t.blue,
        };
        let regular = team.bouts.iter().map(|bout| {
            let (votes, winner) = match &bout.result {
                TeamBoutResult::Voted { tally, .. } => (Some(votes(*tally)), None),
                TeamBoutResult::Forfeit { loser, .. } => (None, Some(bout_side(loser.other()))),
            };
            TeamProtocolFight {
                fight: bout.seq,
                red: self.fighter_name(bout.red_fighter),
                blue: self.fighter_name(bout.blue_fighter),
                votes,
                winner,
                first_technique: false,
            }
        });
        let extra = team.extra.iter().map(|bout| {
            let (votes, winner, first_technique) = match &bout.result {
                TeamExtraResult::Votes { tally, .. } => (Some(votes(*tally)), None, false),
                TeamExtraResult::FirstTechnique { winner } => {
                    (None, Some(bout_side(*winner)), true)
                }
                TeamExtraResult::Forfeit { loser, .. } => {
                    (None, Some(bout_side(loser.other())), false)
                }
            };
            TeamProtocolFight {
                fight: bout.seq,
                red: self.fighter_name(Some(bout.red_fighter)),
                blue: self.fighter_name(Some(bout.blue_fighter)),
                votes,
                winner,
                first_technique,
            }
        });
        regular.chain(extra).collect()
    }

    fn tul_qualification(&self, d: &Division, id: DivisionEntryId) -> Qualification {
        entrant_tul_qualification(d, id, &self.entries, &self.teams)
    }

    fn roster(&self, d: &Division) -> Roster {
        Roster::build(d, &self.entries, &self.teams, &self.delegations)
    }
}

pub(crate) fn team_members_in<'a>(
    d: &Division,
    id: DivisionEntryId,
    entries: &'a [AthleteEntry],
    teams: &'a [Team],
) -> impl Iterator<Item = &'a AthleteEntry> {
    let team = d
        .entrants
        .iter()
        .find(|e| e.id == id)
        .and_then(|e| match e.participant {
            Participant::Team(id) => teams.iter().find(|t| t.id == id),
            Participant::Athlete(_) => None,
        });
    team.into_iter()
        .flat_map(|t| &t.members)
        .filter_map(move |m| entries.iter().find(|e| e.id == m.entry_id))
}

pub(crate) fn team_roster_in(
    d: &Division,
    id: DivisionEntryId,
    entries: &[AthleteEntry],
    teams: &[Team],
) -> Vec<TeamFighter> {
    team_members_in(d, id, entries, teams)
        .filter_map(|member| {
            fighter_name_in(entries, member.id).map(|name| TeamFighter {
                id: member.id,
                name,
            })
        })
        .collect()
}

fn fighter_name_in(entries: &[AthleteEntry], id: EntryId) -> Option<String> {
    let member = entries.iter().find(|e| e.id == id)?;
    Some(
        if entries
            .iter()
            .any(|e| e.id != id && e.full_name == member.full_name)
        {
            format!("{} #{}", member.full_name, id.0)
        } else {
            member.full_name.clone()
        },
    )
}

/// Qualification used by the operator's tul picker and by the secretary before the draw.
pub fn entrant_tul_qualification(
    division: &Division,
    entrant: DivisionEntryId,
    entries: &[AthleteEntry],
    teams: &[Team],
) -> Qualification {
    let fallback = |range: &champ_core::QualRange| range.from.or(range.to);
    let athlete = |id| {
        entries
            .iter()
            .find(|entry| entry.id == id)?
            .qual_for(Discipline::Tul)
    };
    let known = division
        .entrants
        .iter()
        .find(|entry| entry.id == entrant)
        .and_then(|entry| match entry.participant {
            Participant::Athlete(id) => athlete(id),
            Participant::Team(id) => {
                let team = teams.iter().find(|team| team.id == id)?;
                team.members
                    .iter()
                    .filter_map(|member| athlete(member.entry_id))
                    .min()
                    .or_else(|| team.qual.as_ref().and_then(fallback))
            }
        });
    known
        .or_else(|| division.qual.as_ref().and_then(fallback))
        .unwrap_or_else(|| Qualification::gup(10).expect("valid base qualification"))
}

/// The pending bout with the lowest number, as `SelectDivision` picks it.
fn next_bout(b: &Bracket) -> Option<BoutKey> {
    b.pending_bouts()
        .into_iter()
        .min_by_key(|&key| b.bout(key).map_or(u32::MAX, |bout| bout.number))
}

/// The board of a confirmed bout, with the winner the operator confirmed.
pub(crate) fn with_winner(mut view: BoardView, side: Side) -> BoardView {
    match &mut view {
        BoardView::Sparring { winner, paused, .. }
        | BoardView::TeamSparring { winner, paused, .. } => {
            *winner = Some(side);
            *paused = false;
        }
        BoardView::Tul { winner, .. } | BoardView::Traditional { winner, .. } => {
            *winner = Some(side);
        }
        BoardView::Waiting { .. } | BoardView::Leaders { .. } => {}
    }
    view
}

fn without_winner(mut view: BoardView) -> BoardView {
    match &mut view {
        BoardView::Sparring {
            winner,
            winner_hidden,
            ..
        }
        | BoardView::TeamSparring {
            winner,
            winner_hidden,
            ..
        }
        | BoardView::Traditional {
            winner,
            winner_hidden,
            ..
        } => {
            *winner_hidden = winner.take().is_some();
        }
        BoardView::Tul { winner, .. } => *winner = None,
        BoardView::Waiting { .. } | BoardView::Leaders { .. } => {}
    }
    view
}

/// What the frame says, read once for the board, the operator's phase and the main action.
struct Reading<'a> {
    /// The frame, or the bout's start before the box shows it.
    state: BoutState,
    /// The box shows the bout: not a start made up from the setup.
    shown: bool,
    journal: Option<&'a Journal>,
    /// The main time; during a pause of the second timer, the last one seen without it.
    time: ClockTime,
    paused: bool,
    /// A tied round waits for the extra round or the first technical: the box's second timer
    /// blinks at 0:00, and that is no pause for the hall.
    wait: bool,
    started: bool,
    /// The rules layer's winner, once the box shows the bout.
    winner: Option<Outcome>,
    sparring_votes: Option<Votes>,
}

impl<'a> Reading<'a> {
    fn new(setup: &BoutSetup, frame: Option<&BoutState>, journal: Option<&'a Journal>) -> Self {
        let state = frame.cloned().unwrap_or_else(|| start_board(setup));
        let shown = frame.is_some();
        let countdown = matches!(setup.mode, Mode::Sparring | Mode::TeamSparring);
        let flags = state.flags;
        let wait = countdown
            && EXTRA_TIMER_AT_ZERO_IS_TIED_WAIT
            && flags.extra_timer_running
            && state.timer == ClockTime::ZERO;
        let second_timer = countdown && flags.extra_timer_running && !wait;
        let snapshots = journal.map(Journal::snapshots).unwrap_or_default();
        let time = if second_timer {
            snapshots
                .iter()
                .rev()
                .find(|s| !s.flags.extra_timer_running)
                .map_or_else(|| start_board(setup).timer, |s| s.timer)
        } else {
            state.timer
        };
        let started = snapshots.iter().any(|s| s.flags.main_timer_running);
        let stopped_with_time_left = !flags.main_timer_running
            && !flags.in_break
            && state.timer != ClockTime::ZERO
            && Some(state.timer.total_seconds()) != period_seconds(setup, &state);
        let visible_journal = journal.filter(|journal| shown || journal.uses_tul_capture());
        let (winner, sparring_votes) = if setup.mode == Mode::Sparring {
            let derived = visible_journal.and_then(Journal::derived);
            let winner = derived.as_ref().and_then(|result| match result.verdict {
                Verdict::Winner(outcome) => Some(outcome),
                _ => None,
            });
            // The hardware floors cards at zero. Use the signed rules tally as soon as
            // that hides a negative score, including during a pause in the current round.
            let live_votes = derived
                .filter(|result| {
                    result.verdict == Verdict::Undecided
                        && !flags.in_break
                        && result
                            .true_points
                            .iter()
                            .flatten()
                            .any(|&points| points < 0)
                })
                .map_or(state.votes, |result| result.votes);
            (winner, shown.then_some(live_votes))
        } else {
            (
                visible_journal.and_then(|j| rules_winner(setup.mode, j)),
                None,
            )
        };
        // A decided bout stands still for its result, not for a pause.
        let paused = countdown
            && shown
            && winner.is_none()
            && (second_timer || (started && stopped_with_time_left));
        Reading {
            state,
            shown,
            journal,
            time,
            paused,
            wait,
            started,
            winner,
            sparring_votes,
        }
    }

    fn round_line(&self, setup: &BoutSetup) -> RoundLine {
        // Before the first `Start` the box shows the number of rounds, and 1 while a tied last
        // round waits.
        let index = match self.state.round_kind {
            RoundKind::Regular if !self.started => Some(1),
            RoundKind::Regular if self.wait => Some(setup.rounds),
            RoundKind::Regular => Some(self.state.round.clamp(1, setup.rounds)),
            RoundKind::Extra | RoundKind::FirstTechnical => None,
        };
        RoundLine {
            kind: self.state.round_kind,
            index,
            count: setup.rounds,
        }
    }

    fn tul_stage(&self, setup: &BoutSetup, meeting: Option<&TulMeeting>, pass: u8) -> TulStageView {
        let attempt = meeting.map_or(1, |meeting| tul_attempt_number(meeting, pass));
        let stage = match (self.winner.is_some(), tul_stage(self.state.timer)) {
            (true, _) | (_, TUL_RESULT_STAGE) => TulStage::Result,
            (_, 1) => TulStage::FirstTul,
            (_, 2) => TulStage::SecondTul,
            _ => TulStage::Ready,
        };
        TulStageView {
            stage,
            attempt,
            tie_break: attempt > 1,
            tuls: setup.tuls_per_meeting,
        }
    }

    fn captured_tul_screen(
        &self,
        setup: &BoutSetup,
        status: &TulCaptureStatus,
        meeting: &TulMeeting,
        next_selected: bool,
    ) -> (u8, TulStageView, Option<[[u16; 5]; 2]>) {
        let last = meeting.attempts.last();
        // Some boxes send live cards at 0:00. After a capture, require evidence
        // of a fresh performance before replacing the saved cards on screen.
        let aggregate =
            self.state.mode == setup.mode && tul_stage(self.state.timer) == TUL_RESULT_STAGE;
        let live_state = if aggregate && status.captured == 0 {
            // An aggregate can arrive before the secretary saves the first tul.
            // Keep the individual cards last seen for this bout, never the aggregate.
            self.journal.and_then(|journal| {
                journal
                    .records()
                    .iter()
                    .rev()
                    .find_map(|record| match &record.body {
                        champ_bout::RecordBody::Snapshot { state, .. }
                            if state.mode == setup.mode
                                && tul_stage(state.timer) != TUL_RESULT_STAGE =>
                        {
                            Some(state)
                        }
                        _ => None,
                    })
            })
        } else {
            Some(&self.state)
        };
        let live_uncaptured = live_state.filter(|state| {
            self.shown
                && state.mode == setup.mode
                && (state.red.points != [0; 5] || state.blue.points != [0; 5])
                && meeting.winner.is_none()
                && (status.captured == 0
                    || (state.timer.minutes == 0
                        && matches!(state.timer.seconds, 0 | 1)
                        && self.zero_stage_tul_restarted()))
        });
        let showing_next = status.can_capture || next_selected || live_uncaptured.is_some();
        let pass = if showing_next {
            status.captured.saturating_add(1)
        } else {
            status.captured.max(1)
        };
        let attempt = if showing_next && meeting.another_tul_due {
            last.map_or(1, |last| last.number.saturating_add(1))
        } else {
            last.map_or(1, |last| last.number)
        };
        let stage = if !showing_next && last.is_some_and(|attempt| attempt.concluded) {
            TulStage::Result
        } else if showing_next && pass == 2 && attempt == 1 {
            TulStage::SecondTul
        } else if showing_next || status.captured > 0 {
            TulStage::FirstTul
        } else {
            TulStage::Ready
        };
        let cells = if let Some(state) =
            live_uncaptured.or_else(|| status.can_capture.then_some(&self.state))
        {
            Some([
                state.red.points.map(u16::from),
                state.blue.points.map(u16::from),
            ])
        } else if showing_next || (aggregate && status.captured == 0) {
            // No individual cards to show yet.
            Some([[u16::from(TUL_START_TENTHS); 5]; 2])
        } else {
            last.map(|last| last.result_cells(attempt > 1))
        };
        (
            pass,
            TulStageView {
                stage,
                attempt,
                tie_break: attempt > 1,
                tuls: setup.tuls_per_meeting,
            },
            cells,
        )
    }

    fn zero_stage_tul_restarted(&self) -> bool {
        self.journal.is_some_and(zero_stage_tul_restarted)
    }

    /// At the result, the per-judge regular sum or the cards of the deciding extra tul.
    fn tul_cells(&self, meeting: Option<&TulMeeting>) -> Option<[[u16; 5]; 2]> {
        let meeting = meeting?;
        if let Some((index, _)) = meeting.decisive_attempt() {
            return Some(meeting.attempts[index].result_cells(index > 0));
        }
        if tul_stage(self.state.timer) != TUL_RESULT_STAGE {
            return None;
        }
        let attempt = meeting.attempts.last().filter(|a| a.concluded)?;
        Some(attempt.result_cells(meeting.attempts.len() > 1))
    }

    fn traditional_stage(&self) -> TraditionalStageView {
        if self.state.flags.main_timer_running {
            return TraditionalStageView::Running;
        }
        let ended = self
            .journal
            .and_then(Journal::derived_tul)
            .is_some_and(|m| m.attempts.last().is_some_and(|a| a.concluded));
        if ended {
            TraditionalStageView::Ended
        } else {
            TraditionalStageView::Ready
        }
    }

    /// The bout on the board as the operator follows it; the stale board is the caller's.
    fn phase(&self, setup: &BoutSetup) -> BoutPhase {
        let flags = self.state.flags;
        let tie_goes_on = self
            .journal
            .and_then(Journal::derived_tul)
            .is_some_and(|m| m.another_tul_due);
        if !self.shown {
            BoutPhase::Ready
        } else if flags.in_break {
            BoutPhase::Break
        } else if self.wait || (setup.mode.is_tul_like() && tie_goes_on) {
            BoutPhase::TiedWait
        } else if matches!(setup.mode, Mode::Tul | Mode::TeamTul) && self.winner.is_some() {
            BoutPhase::Ended
        } else if flags.main_timer_running {
            BoutPhase::Running
        } else if self.paused {
            BoutPhase::Paused
        } else if self.winner.is_some() {
            BoutPhase::Ended
        } else if self.started
            || self
                .journal
                .is_some_and(|j| j.derived_tul().is_some_and(|m| !m.attempts.is_empty()))
        {
            BoutPhase::Running
        } else {
            BoutPhase::Ready
        }
    }
}

fn tul_pass_count(meeting: &TulMeeting) -> u8 {
    let decisive = meeting.decisive_attempt().map(|(index, _)| index);
    let total: usize = meeting
        .attempts
        .iter()
        .enumerate()
        .take_while(|(index, _)| decisive.is_none_or(|last| *index <= last))
        .map(|(index, attempt)| {
            if attempt.concluded || decisive == Some(index) {
                attempt.scored_performances(index > 0).len()
            } else {
                attempt.performances.len()
            }
        })
        .sum();
    u8::try_from(total).unwrap_or(u8::MAX)
}

fn tul_attempt_number(meeting: &TulMeeting, pass: u8) -> u8 {
    let Some(regular) = meeting
        .attempts
        .first()
        .filter(|_| meeting.attempts.len() > 1)
    else {
        return 1;
    };
    let regular_count = u8::try_from(regular.performances.len()).unwrap_or(u8::MAX);
    pass.saturating_sub(regular_count).saturating_add(1)
}

/// Evidence of a fresh performance on a panel that keeps the same tul stage.
pub(crate) fn zero_stage_tul_restarted(journal: &Journal) -> bool {
    use champ_bout::{OperatorAction, RecordBody};

    let mut saw_clear = false;
    let mut saw_start = false;
    for record in journal.records().iter().rev() {
        match &record.body {
            RecordBody::Operator(OperatorAction::TulCaptured { cards, .. }) => {
                let captured_at_start =
                    cards.red == [TUL_START_TENTHS; 5] && cards.blue == [TUL_START_TENTHS; 5];
                return saw_clear || (saw_start && !captured_at_start);
            }
            RecordBody::Snapshot { state, .. } if state.mode == Mode::Tul => {
                if tul_stage(state.timer) == TUL_RESULT_STAGE {
                    return false;
                }
                saw_clear |= state.red.points == [0; 5] && state.blue.points == [0; 5];
                saw_start |= state.red.points == [TUL_START_TENTHS; 5]
                    && state.blue.points == [TUL_START_TENTHS; 5];
            }
            _ => {}
        }
    }
    false
}

/// The rules layer's winner of the bout in `j`.
pub(crate) fn rules_winner(mode: Mode, j: &Journal) -> Option<Outcome> {
    match mode {
        Mode::Sparring => match j.derived()?.verdict {
            Verdict::Winner(outcome) => Some(outcome),
            Verdict::Undecided | Verdict::ExtraRoundDue | Verdict::FirstTechnicalDue => None,
        },
        Mode::TeamSparring => j.derived_team_match()?.winner.map(|winner| Outcome {
            winner,
            by: WinBy::MatchScore,
        }),
        Mode::Tul | Mode::TeamTul | Mode::TraditionalSparring => {
            j.derived_tul()?.winner.map(|winner| Outcome {
                winner,
                by: WinBy::Votes,
            })
        }
    }
}

/// The board a bout starts from, before the box shows it: the round's full time, zero cards; a
/// tul-like board shows 10.0 on every cell, as the idle box does.
fn start_board(setup: &BoutSetup) -> BoutState {
    let mut state = BoutState::blank(setup.mode);
    if setup.mode.is_tul_like() {
        state.red.points = [TUL_START_TENTHS; 5];
        state.blue.points = [TUL_START_TENTHS; 5];
    } else {
        state.timer = ClockTime::from_seconds(setup.round_seconds);
    }
    state
}

/// The length a period starts with, so that a stopped clock at its start is no pause. `None` for
/// the first technical, which has no clock of its own.
fn period_seconds(setup: &BoutSetup, state: &BoutState) -> Option<u16> {
    match state.round_kind {
        RoundKind::Regular
            if setup.mode == Mode::TeamSparring && state.round == TEAM_EXTRA_BOUT_ROUND =>
        {
            Some(TEAM_EXTRA_BOUT_SECONDS)
        }
        RoundKind::Regular => Some(setup.round_seconds),
        RoundKind::Extra => Some(EXTRA_ROUND_SECONDS),
        RoundKind::FirstTechnical => None,
    }
}

fn participant(setup: &BoutSetup, side: Side) -> champ_bout::Participant {
    match side {
        Side::Red => setup.red.clone(),
        Side::Blue => setup.blue.clone(),
    }
}

/// Judges 1 to 4, and no judge in the fifth cell.
fn sparring_side(setup: &BoutSetup, state: &BoutState, side: Side) -> BoardSide {
    let s = state.side(side);
    let who = participant(setup, side);
    BoardSide {
        name: who.name,
        club: who.club,
        cells: s.points[..4]
            .iter()
            .map(|&p| Some(u16::from(p)))
            .chain(std::iter::once(None))
            .collect(),
        remarks: s.remarks,
        warnings: s.warnings,
        total: None,
    }
}

/// All five judges in tenths, from `cells` when given (the rules layer's sums), else the frame.
fn tul_side(
    setup: &BoutSetup,
    state: &BoutState,
    side: Side,
    cells: Option<[u16; 5]>,
) -> BoardSide {
    let s = state.side(side);
    let who = participant(setup, side);
    let cells = cells.unwrap_or(s.points.map(u16::from));
    let total: u16 = cells.iter().sum();
    BoardSide {
        name: who.name,
        club: who.club,
        cells: cells.iter().map(|&c| Some(c)).collect(),
        remarks: s.remarks,
        warnings: s.warnings,
        total: Some(i16::try_from(total).unwrap_or(i16::MAX)),
    }
}

/// A panel cannot include phone votes in its fifth cell. Once a judge has
/// scored separately, keep showing the journal tally even after takeover.
fn hybrid_team_tally(journal: &Journal) -> Option<TeamTally> {
    use champ_bout::{Input, ManualAction, OperatorAction, RecordBody};
    let separate_judge = journal.records().iter().any(|r| {
        matches!(
            r.body,
            RecordBody::Operator(OperatorAction::Manual(ManualAction::Press(
                Input::Judge { .. }
            )))
        )
    });
    if separate_judge {
        journal.derived_team_match().map(|m| m.tally)
    } else {
        None
    }
}

/// Each closed fight from the board as it ended: its last frame of that number with cards on it.
fn fight_lines(journal: &Journal) -> Vec<FightLine> {
    let Some(team) = journal.derived_team_match() else {
        return Vec::new();
    };
    let states = journal.snapshots();
    let carded = |s: &BoutState| {
        s.red.points[..4] != [0; 4]
            || s.blue.points[..4] != [0; 4]
            || s.red.remarks + s.red.warnings + s.blue.remarks + s.blue.warnings > 0
    };
    team.fight_numbers
        .iter()
        .zip(&team.fight_votes)
        .map(|(&fight, &votes)| {
            let of_fight = |s: &&BoutState| s.round == fight;
            let last = states
                .iter()
                .rev()
                .filter(of_fight)
                .find(|s| carded(s))
                .or_else(|| states.iter().rev().find(of_fight));
            let blank = BoutState::blank(Mode::TeamSparring);
            let board = last.unwrap_or(&blank);
            let result = champ_bout::FightResult {
                fight,
                winner: decide(votes),
                by: None,
                votes,
                red: board.red,
                blue: board.blue,
            };
            FightLine {
                fight,
                votes,
                winner: result.winner,
                differences: result.judge_differences(),
            }
        })
        .collect()
}

fn set_up_box(setup: &BoutSetup) -> PrimaryAction {
    let countdown = matches!(setup.mode, Mode::Sparring | Mode::TeamSparring);
    PrimaryAction::SetUpBox {
        mode: setup.mode,
        time: countdown.then(|| clock(ClockTime::from_seconds(setup.round_seconds))),
    }
}

/// «1:12»; a traditional run counts its seconds past 59 («0:75»).
fn clock(time: ClockTime) -> String {
    format!("{}:{:02}", time.minutes, time.seconds)
}

fn position_view(p: BoutPosition) -> BoutPositionView {
    BoutPositionView {
        stage: match p.stage {
            RoundStage::Final => StageView::Final,
            RoundStage::Semifinal => StageView::Semifinal,
            RoundStage::Quarterfinal => StageView::Quarterfinal,
            RoundStage::Fraction { denominator } => StageView::Fraction { denominator },
            RoundStage::ThirdPlace => StageView::ThirdPlace,
        },
        index: p.index,
        count: p.count,
    }
}

fn person(roster: &Roster, id: DivisionEntryId) -> PersonLine {
    let p = roster.participant(id);
    PersonLine {
        name: p.name,
        club: p.club,
    }
}

fn entrant(roster: &Roster, id: DivisionEntryId) -> EntrantLine {
    let p = roster.participant(id);
    let region = roster.region(id);
    let region = if region == p.club {
        String::new()
    } else {
        region
    };
    EntrantLine {
        entry_id: id,
        number: roster.draw_number(id),
        name: p.name,
        club: p.club,
        team: roster.is_team(id),
        coach: roster.coach(id),
        region,
    }
}

fn bout_side(side: champ_core::Side) -> Side {
    match side {
        champ_core::Side::Red => Side::Red,
        champ_core::Side::Blue => Side::Blue,
    }
}

/// Bouts with a winner, and every real bout of the bracket.
fn bout_counts(b: &Bracket) -> (u32, u32) {
    let played = b
        .bouts
        .values()
        .filter(|bout| bout.winner.is_some())
        .count();
    let mains = (1..=b.depth)
        .flat_map(|round| (0..1u32 << (round - 1)).map(move |pair| BoutKey::Main { round, pair }));
    let real = mains
        .chain(std::iter::once(BoutKey::ThirdPlace))
        .filter(|&key| b.bout_position(key).is_ok())
        .count();
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    (count(played), count(real))
}

fn scored_state(list: &ScoredList, discipline: Discipline) -> DivisionState {
    let rows = list.leaderboard();
    let requires_closure = matches!(discipline, Discipline::PowerMeter | Discipline::ChildPower);
    if list.closed
        || (!requires_closure && !rows.is_empty() && rows.iter().all(|r| r.finished || r.withdrawn))
    {
        DivisionState::Finished
    } else if rows.iter().any(|r| r.strikes_done > 0 || r.withdrawn) {
        DivisionState::Running
    } else {
        DivisionState::Drawn
    }
}

/// A saved bracket laid out for printing, without highlighting the operator's current selection.
pub fn printable_bracket(bracket: &Bracket, roster: &Roster) -> BracketView {
    bracket_view(bracket, roster, None, None)
}

fn bracket_view(
    b: &Bracket,
    roster: &Roster,
    selected: Option<BoutKey>,
    on_board: Option<BoutKey>,
) -> BracketView {
    let pending = b.pending_bouts();
    let cell = |key: BoutKey| {
        let (red, blue) = b.bout_entrants(key).unwrap_or((None, None));
        let bout = b.bouts.get(&key);
        let position = b.bout_position(key).ok();
        let winner = bout.and_then(|bout| bout.winner).map(bout_side);
        let state = if position.is_none() {
            CellState::Bye
        } else if winner.is_some() {
            CellState::Played
        } else if on_board == Some(key) {
            CellState::OnBoard
        } else if selected == Some(key) {
            CellState::Selected
        } else if pending.contains(&key) {
            CellState::Ready
        } else {
            CellState::Waiting
        };
        BracketCell {
            key,
            number: bout.map(|bout| bout.number),
            position: position.map(position_view),
            red: red.map(|id| entrant(roster, id)),
            blue: blue.map(|id| entrant(roster, id)),
            winner,
            state,
        }
    };
    let rounds = (1..=b.depth)
        .rev()
        .map(|round| {
            (0..1u32 << (round - 1))
                .map(|pair| cell(BoutKey::Main { round, pair }))
                .collect()
        })
        .collect();
    let mut medals: Vec<(Place, DivisionEntryId)> = places(b)
        .into_iter()
        .filter(|(_, place)| place.medal().is_some())
        .map(|(id, place)| (place, id))
        .collect();
    medals.sort_by_key(|(place, id)| (place.sort_key(), *id));
    BracketView {
        rounds,
        third_place: b.third_place.as_ref().map(|_| cell(BoutKey::ThirdPlace)),
        places: medals
            .into_iter()
            .map(|(place, id)| PlaceLine {
                place,
                entrant: person(roster, id),
            })
            .collect(),
    }
}

fn leader_rows(list: &ScoredList, roster: &Roster) -> Vec<LeaderRow> {
    list.leaderboard()
        .into_iter()
        .map(|row| {
            let who = person(roster, row.id);
            LeaderRow {
                rank: row.rank,
                name: who.name,
                club: who.club,
                total: row.total,
                strikes_done: row.strikes_done,
                strikes_total: row.strikes_total,
                finished: row.finished,
                eliminated: row.eliminated,
                withdrawn: row.withdrawn,
                in_reround: row.in_reround,
            }
        })
        .collect()
}

fn strike_rounds(
    division: DivisionId,
    list: &ScoredList,
    roster: &Roster,
    strike_revisions: &BTreeMap<(DivisionId, u16, DivisionEntryId, u8), u64>,
) -> Vec<ScoredRoundView> {
    let label = |number: u8| StrikeLabel {
        number,
        name: list
            .format
            .strike_names
            .get(usize::from(number - 1))
            .cloned(),
    };
    list.rounds
        .iter()
        .map(|round| {
            let count = if round.contested_place.is_some() {
                1
            } else {
                list.format.strikes
            };
            let strike_labels = match round.basis {
                Some(ReroundBasis::DrawnStrike(number)) => vec![label(number)],
                Some(ReroundBasis::ChairChoice(_)) => vec![StrikeLabel {
                    number: 1,
                    name: None,
                }],
                _ => (1..=count).map(label).collect(),
            };
            ScoredRoundView {
                round_no: round.round_no,
                contested_place: round.contested_place,
                basis: round.basis.clone(),
                target_boards: round.target_boards,
                strike_labels,
                entries: round
                    .participants
                    .iter()
                    .filter_map(|id| {
                        let scored_entrant = list.entrants.iter().find(|e| e.id == *id)?;
                        let row = list
                            .rows
                            .iter()
                            .find(|r| r.round_no == round.round_no && r.entrant == *id)?;
                        let revs: Vec<u64> = (1..=count)
                            .map(|i| {
                                strike_revisions
                                    .get(&(division, round.round_no, *id, i))
                                    .copied()
                                    .unwrap_or(0)
                            })
                            .collect();
                        let revisions = if revs.iter().any(|&r| r > 0) {
                            revs
                        } else {
                            Vec::new()
                        };
                        Some(StrikeEntry {
                            entrant: *id,
                            name: roster.participant(*id).name,
                            withdrawn: scored_entrant.withdrawn,
                            strikes: (1..=count).map(|i| row.strikes.get(&i).cloned()).collect(),
                            revisions,
                            details: {
                                let details = entrant(roster, *id);
                                (!details.coach.is_empty() || !details.region.is_empty())
                                    .then_some(details)
                            },
                        })
                    })
                    .collect(),
            }
        })
        .collect()
}

// ---- the call sheet ----

/// Which way a pair's empty place is filled from a bout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SourceKind {
    Winner,
    /// The third-place bout takes the semifinals' losers.
    Loser,
}

/// «победитель боя 45»: the bout a place of a pair comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoutSource {
    pub from: SourceKind,
    pub number: u32,
}

/// A place of a pair on the sheet. With the `entrant` known, `source` says which bout sent him
/// (the winner who advanced); with him unknown, it says which bout he is to come from. `None` in
/// both: the first round, or a pair that does not exist yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallSlot {
    pub entrant: Option<EntrantLine>,
    pub source: Option<BoutSource>,
    /// With the entrant unknown: the two who fight the bout it comes from, when both are known
    /// («Петров М. или Иванов К.»); empty otherwise.
    pub candidates: Vec<EntrantLine>,
}

/// A bout still to be fought. The sheet's columns for the colour and kit, who is there, the
/// winner and the notes are blank paper: the judges fill them in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallPair {
    pub key: BoutKey,
    /// The bout's number once its pair is complete.
    pub number: Option<u32>,
    pub position: Option<BoutPositionView>,
    pub red: CallSlot,
    pub blue: CallSlot,
    pub on_board: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallCategory {
    pub division: DivisionId,
    pub label: String,
    pub pairs: Vec<CallPair>,
}

/// The mat's queue for the judges at the participants' area: the bouts not yet won, by category in
/// the order of the divisions and by bout number within a category (bouts with no number yet, whose
/// pair is not complete, after those with one). Red is the upper entrant of every pair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallSheetView {
    pub tournament: String,
    pub mat: Option<u16>,
    pub categories: Vec<CallCategory>,
    /// Pairs of the queue left off the sheet by its limit.
    pub more: u32,
}

// ---- the protocol of a bout ----

/// How much of the journal could be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ProtocolStatus {
    Whole,
    /// The file is damaged: the protocol is what stands before the damage, `records` of them.
    Damaged {
        records: u32,
    },
    /// No journal of the bout: it was not played here, or its file is gone.
    Missing,
    /// The file is there and could not be read (the disk, a lock, rights): not the same as none.
    Unreadable,
}

/// Where in the bout a change was made. Tul-like bouts count attempts by their place in the
/// meeting, whatever the box showed: 1 the meeting's own tuls, 2 the first tie-break, 3 the second.
/// The box and the tracker count a tie-break after an early stop differently (the box's round 3
/// against the tracker's 2), so the engine's round is never printed for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ProtocolPeriod {
    /// A round of sparring, or a fight of a team match.
    Round { round_kind: RoundKind, round: u8 },
    /// `stage` is the tul of the attempt (1 or 2) in a tul, `None` in a traditional run.
    Attempt { attempt: u8, stage: Option<u8> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ProtocolChange {
    /// A judge's points (tenths in a tul-like mode).
    Points {
        side: Side,
        judge: u8,
        from: u8,
        to: u8,
    },
    Remarks {
        side: Side,
        from: u8,
        to: u8,
    },
    Warnings {
        side: Side,
        from: u8,
        to: u8,
    },
    /// The round went on to an extra round or the first technical action. A change of the round's
    /// number is no line: the period of each line says it.
    RoundKind {
        from: RoundKind,
        to: RoundKind,
    },
    Team {
        from: Option<TeamTally>,
        to: Option<TeamTally>,
    },
}

/// Who, when and how much: one change of the score, with both sides' totals after it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolLine {
    pub seq: u64,
    /// Milliseconds since the Unix epoch: the window writes the time of day.
    pub at: i64,
    /// The box's clock in the countdown modes.
    pub time: Option<String>,
    pub period: ProtocolPeriod,
    pub change: ProtocolChange,
    pub red_total: i16,
    pub blue_total: i16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolOutcome {
    pub winner: Side,
    pub by: WinBy,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamProtocolFight {
    pub fight: u8,
    pub red: Option<String>,
    pub blue: Option<String>,
    pub votes: Option<Votes>,
    /// Only for a decision without a vote (forfeit or first technique).
    pub winner: Option<Side>,
    pub first_technique: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolView {
    pub division: DivisionId,
    pub key: BoutKey,
    pub number: u32,
    pub category: String,
    pub status: ProtocolStatus,
    pub mode: Option<Mode>,
    pub red: Option<PersonLine>,
    pub blue: Option<PersonLine>,
    pub lines: Vec<ProtocolLine>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub team_fights: Vec<TeamProtocolFight>,
    /// What the operator confirmed; `None` while none stands.
    pub outcome: Option<ProtocolOutcome>,
    /// What the rules layer reads from the cards, next to the operator's word.
    pub rules_winner: Option<Side>,
}

impl MatSession {
    /// The whole queue of the mat.
    pub fn call_sheet(&self) -> CallSheetView {
        self.call_sheet_first(None)
    }

    /// The first `limit` pairs of the queue («Сколько пар на листе»); `None` for all of them.
    pub fn call_sheet_first(&self, limit: Option<usize>) -> CallSheetView {
        let data = self.view_data();
        Self::build_call_sheet(data, self.lang(), self.mat(), self.on_board(), limit)
    }

    /// Reads a call sheet in the secretary without starting a mat or opening a device.
    pub fn tournament_call_sheet(
        store: &Store,
        lang: Lang,
        mat: Option<u16>,
        limit: Option<usize>,
    ) -> Result<CallSheetView, StoreError> {
        let ids = match mat {
            Some(mat) => store.list_divisions_on_mat(mat)?,
            None => store.list_divisions()?,
        };
        let data = ViewData::load(store, ids, mat)?;
        let on_board = store
            .load_mat_state()?
            .filter(|state| state.on_board)
            .map(|state| (state.division, state.bout));
        Ok(Self::build_call_sheet(&data, lang, mat, on_board, limit))
    }

    fn build_call_sheet(
        data: &ViewData,
        lang: Lang,
        mat: Option<u16>,
        on_board: Option<(DivisionId, BoutKey)>,
        limit: Option<usize>,
    ) -> CallSheetView {
        let mut categories = Vec::new();
        let mut left = limit.unwrap_or(usize::MAX);
        let mut more = 0usize;
        for cached in &data.divisions {
            let Some(bracket) = &cached.bracket else {
                continue;
            };
            let roster = data.roster(&cached.division);
            let mut pairs = call_pairs(bracket, &roster, |key| {
                on_board == Some((cached.division.id, key))
            });
            more += pairs.len().saturating_sub(left);
            pairs.truncate(left);
            left -= pairs.len();
            if !pairs.is_empty() {
                categories.push(CallCategory {
                    division: cached.division.id,
                    label: category_label(&cached.division, lang),
                    pairs,
                });
            }
        }
        CallSheetView {
            tournament: data.name.clone(),
            mat,
            categories,
            more: u32::try_from(more).unwrap_or(u32::MAX),
        }
    }

    /// The protocol of a bout from its journal: the one held in memory while the bout is on the
    /// board or its file is behind, else the newest file of the bout. A file that does not read to
    /// its end gives what stands before the damage, and says so.
    pub fn bout_protocol(
        &self,
        division: DivisionId,
        key: BoutKey,
    ) -> Result<ProtocolView, crate::MatError> {
        let data = self.view_data();
        let no_bout = champ_core::BracketError::NoSuchBout(key);
        let cached = data.division(division).ok_or(no_bout.clone())?;
        let bracket = cached.bracket.as_ref().ok_or(no_bout)?;
        let number = bracket.bout(key)?.number;
        let (journal, status) = match self.bout_journal(division, key, number)? {
            Some(crate::session::FoundJournal::Held(journal)) => {
                (Some(journal.clone()), ProtocolStatus::Whole)
            }
            Some(crate::session::FoundJournal::File(path)) => read_for_protocol(&path),
            None => (None, ProtocolStatus::Missing),
        };
        let roster = data.roster(&cached.division);
        let (red, blue) = bracket.bout_entrants(key).unwrap_or((None, None));
        let setup = journal.as_ref().and_then(Journal::setup);
        let side_line = |side: Side, entrant: Option<DivisionEntryId>| match setup {
            Some(setup) => {
                let who = participant(setup, side);
                Some(PersonLine {
                    name: who.name,
                    club: who.club,
                })
            }
            None => entrant.map(|id| person(&roster, id)),
        };
        let protocol = journal.as_ref().map(Journal::protocol);
        let team = bracket.bout(key)?.team.as_ref();
        let recorded_outcome = bracket.bout(key)?.attempts.last().and_then(|attempt| {
            let champ_core::AttemptOutcome::Winner { side, method } = attempt.outcome else {
                return None;
            };
            let by = if method == champ_core::WinMethod::ProtestDecision {
                WinBy::ProtestDecision
            } else if team.is_some() && protocol.as_ref().and_then(|p| p.outcome).is_none() {
                win_by(method)
            } else {
                return None;
            };
            let winner = bout_side(side);
            let who = side_line(winner, if winner == Side::Red { red } else { blue })?;
            Some(ProtocolOutcome {
                winner,
                by,
                name: who.name,
            })
        });
        Ok(ProtocolView {
            division,
            key,
            number,
            category: category_label(&cached.division, self.lang()),
            status,
            mode: setup.map(|s| s.mode),
            red: side_line(Side::Red, red),
            blue: side_line(Side::Blue, blue),
            lines: journal
                .as_ref()
                .zip(protocol.as_ref())
                .map(|(j, p)| protocol_lines(j, p))
                .unwrap_or_default(),
            team_fights: team.map(|t| data.team_protocol(t)).unwrap_or_default(),
            outcome: recorded_outcome.or_else(|| {
                protocol
                    .as_ref()
                    .zip(setup)
                    .and_then(|(p, setup)| p.outcome.map(|o| (o, setup)))
                    .map(|((winner, by), setup)| ProtocolOutcome {
                        winner,
                        by,
                        name: participant(setup, winner).name,
                    })
            }),
            rules_winner: journal
                .as_ref()
                .zip(setup)
                .and_then(|(j, setup)| rules_winner(setup.mode, j))
                .map(|o| o.winner),
        })
    }
}

/// Inverse of [`crate::bridge::win_method`].
fn win_by(method: champ_core::WinMethod) -> WinBy {
    use champ_core::WinMethod as W;
    match method {
        W::JudgesVotes => WinBy::Votes,
        W::ExtraRound => WinBy::ExtraRound,
        W::FirstTechnique => WinBy::FirstTechnical,
        W::OpponentAccumulatedPenalties => WinBy::Warnings,
        W::OpponentDisqualified => WinBy::Disqualification,
        W::OpponentNoShow => WinBy::NoShow,
        W::OpponentEquipmentNotReplaced => WinBy::EquipmentNotReplaced,
        W::OpponentCoachNotReplaced => WinBy::CoachNotReplaced,
        W::OpponentMedicalTimeExceeded => WinBy::MedicalTimeExceeded,
        W::InjuredByOpponentFault => WinBy::CannotContinueOpponentAtFault,
        W::OpponentUnableToContinue => WinBy::CannotContinueOwnFault,
        W::BothInjuredPointsAtStop => WinBy::BothInjuredOnPoints,
        W::OpponentRefusedMedicalOrders => WinBy::RefusedOfficials,
        W::ProtestDecision => WinBy::ProtestDecision,
        W::TeamVotes | W::TeamExtraBout => WinBy::MatchScore,
        W::BothInjuredBrigadeDecision
        | W::OpponentWithdrew
        | W::OpponentRemovedAtWeighIn
        | W::ManualEntry => WinBy::Operator,
    }
}

/// The journal in a file as far as it reads: before its first damage, and cut back to the
/// records that replay. A torn tail is no damage: the box's power went.
fn read_for_protocol(path: &std::path::Path) -> (Option<Journal>, ProtocolStatus) {
    let (records, damage) = match champ_store::bout_journal::read_until_damage(path) {
        Ok(read) => read,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return (None, ProtocolStatus::Missing)
        }
        Err(e) => {
            tracing::warn!("the journal {} could not be read: {e}", path.display());
            return (None, ProtocolStatus::Unreadable);
        }
    };
    let read = records.len();
    let journal = crate::recovery::valid_prefix(records);
    let kept = journal.records().len();
    let status = if damage.is_some() || kept < read {
        ProtocolStatus::Damaged {
            records: u32::try_from(kept).unwrap_or(u32::MAX),
        }
    } else {
        ProtocolStatus::Whole
    };
    (Some(journal), status)
}

/// The scoring changes of the journal's protocol rows, one line each. A tul-like journal gets
/// the attempt's place in the meeting for each row (the rules layer read up to that row), never
/// the engine's round; the board's first look at the start tenths is no change.
fn protocol_lines(journal: &Journal, protocol: &champ_bout::Protocol) -> Vec<ProtocolLine> {
    let Some(setup) = &protocol.setup else {
        return Vec::new();
    };
    let tul_like = setup.mode.is_tul_like();
    let snapshots: Vec<(u64, BoutState)> = journal
        .records()
        .iter()
        .filter_map(|r| match &r.body {
            champ_bout::RecordBody::Snapshot { state, .. } => Some((r.seq, state.clone())),
            _ => None,
        })
        .collect();
    let first = protocol.rows.first().map(|r| r.seq);
    let mut lines = Vec::new();
    for row in &protocol.rows {
        let period = if tul_like {
            let upto: Vec<BoutState> = snapshots
                .iter()
                .take_while(|(seq, _)| *seq <= row.seq)
                .map(|(_, s)| s.clone())
                .collect();
            let meeting = champ_bout::derive_tul(setup, &upto);
            let attempt = if setup.mode == Mode::TraditionalSparring {
                u8::try_from(meeting.attempts.len())
                    .unwrap_or(u8::MAX)
                    .max(1)
            } else {
                tul_attempt_number(&meeting, tul_pass_count(&meeting))
            };
            let stage = (setup.mode != Mode::TraditionalSparring)
                .then(|| tul_stage(row.time))
                .filter(|&stage| stage != 0);
            ProtocolPeriod::Attempt { attempt, stage }
        } else {
            ProtocolPeriod::Round {
                round_kind: row.round_kind,
                round: row.round,
            }
        };
        for change in &row.changes {
            let change = match *change {
                champ_bout::Change::Points {
                    side,
                    judge,
                    from,
                    to,
                } => {
                    if Some(row.seq) == first && tul_like && to == TUL_START_TENTHS {
                        continue;
                    }
                    ProtocolChange::Points {
                        side,
                        judge: judge.number(),
                        from,
                        to,
                    }
                }
                champ_bout::Change::Remarks { side, from, to } => {
                    ProtocolChange::Remarks { side, from, to }
                }
                champ_bout::Change::Warnings { side, from, to } => {
                    ProtocolChange::Warnings { side, from, to }
                }
                champ_bout::Change::RoundKind { from, to } if !tul_like => {
                    ProtocolChange::RoundKind { from, to }
                }
                champ_bout::Change::Team { from, to } => ProtocolChange::Team { from, to },
                _ => continue,
            };
            lines.push(ProtocolLine {
                seq: row.seq,
                at: row.at.0,
                time: (!tul_like).then(|| clock(row.time)),
                period,
                change,
                red_total: row.red_total,
                blue_total: row.blue_total,
            });
        }
    }
    lines
}

/// The pairs of a bracket not yet won, in the order of the sheet. A bye has no bout and is left
/// out.
fn call_pairs(b: &Bracket, roster: &Roster, on_board: impl Fn(BoutKey) -> bool) -> Vec<CallPair> {
    // The bout for third place is fought before the final.
    let mains = |rounds: std::ops::RangeInclusive<u8>| {
        rounds.rev().flat_map(|round| {
            (0..1u32 << (round - 1)).map(move |pair| BoutKey::Main { round, pair })
        })
    };
    let keys = mains(2..=b.depth)
        .chain(b.third_place.as_ref().map(|_| BoutKey::ThirdPlace))
        .chain(mains(1..=1));
    let mut pairs: Vec<CallPair> = keys
        .filter(|&key| b.bout_position(key).is_ok())
        .filter(|&key| b.bouts.get(&key).is_none_or(|bout| bout.winner.is_none()))
        .map(|key| {
            let (red, blue) = b.bout_entrants(key).unwrap_or((None, None));
            let [from_red, from_blue] = feeders(b, key);
            let slot = |who: Option<DivisionEntryId>, from: Option<(BoutKey, BoutSource)>| {
                let candidates = match (who, from) {
                    (None, Some((feeder, _))) => match b.bout_entrants(feeder) {
                        Ok((Some(a), Some(c))) => vec![entrant(roster, a), entrant(roster, c)],
                        _ => Vec::new(),
                    },
                    _ => Vec::new(),
                };
                CallSlot {
                    entrant: who.map(|id| entrant(roster, id)),
                    source: from.map(|(_, source)| source),
                    candidates,
                }
            };
            CallPair {
                key,
                number: b.bouts.get(&key).map(|bout| bout.number),
                position: b.bout_position(key).ok().map(position_view),
                red: slot(red, from_red),
                blue: slot(blue, from_blue),
                on_board: on_board(key),
            }
        })
        .collect();
    // Numbered bouts by number, the rest after them in the tree's order (the sort is stable).
    pairs.sort_by_key(|p| p.number.unwrap_or(u32::MAX));
    pairs
}

/// The bouts that send an entrant to each place of a pair: the winners of the two pairs before
/// it, the losers of the semifinals for the third place. `None` for the first round, for a feeder
/// that is a bye, and for a feeder not numbered yet.
fn feeders(b: &Bracket, key: BoutKey) -> [Option<(BoutKey, BoutSource)>; 2] {
    let (round, pairs, from) = match key {
        BoutKey::Main { round, pair } if round < b.depth => {
            (round + 1, [2 * pair, 2 * pair + 1], SourceKind::Winner)
        }
        BoutKey::ThirdPlace if b.depth >= 2 => (2, [0, 1], SourceKind::Loser),
        _ => return [None, None],
    };
    pairs.map(|pair| {
        let feeder = BoutKey::Main { round, pair };
        b.bouts.get(&feeder).map(|bout| {
            (
                feeder,
                BoutSource {
                    from,
                    number: bout.number,
                },
            )
        })
    })
}

#[cfg(test)]
mod tests {
    //! The protocol's numbering of a tul tie-break, from journals made of frames. Invented.

    use champ_bout::{UnixMillis, ROUND_PRESETS};

    use super::*;

    #[test]
    fn bracket_directory_works_without_a_selected_bout_and_reloads_same_ids() {
        let dir = tempfile::tempdir().unwrap();
        let mut store =
            crate::create_training_tournament(&dir.path().join("brackets.champ"), Lang::En, 11)
                .unwrap();
        let ids = store.list_divisions().unwrap();
        let load = |store: &Store| MatBrackets {
            data: ViewData::load(store, vec![ids[0], ids[2]], Some(2))
                .unwrap()
                .into(),
            lang: Lang::En,
            selected: None,
            on_board: None,
        };
        let first = load(&store);
        assert_eq!(first, first.clone());
        assert_eq!(first.current(), None);
        assert_eq!(first.choices().len(), 2);
        assert!(first.get(&ids[1].0.to_string()).is_none());
        let key = ids[2].0.to_string();
        let old = first.get(&key).unwrap();
        assert!(old.bracket.is_some());
        let (mut div, bracket, scores) = store.load_division(ids[2]).unwrap();
        div.name = Some("Updated division".into());
        store
            .save_division(&div, bracket.as_ref(), scores.as_ref())
            .unwrap();
        let second = load(&store);
        assert_ne!(first, second);
        drop(store);
        assert_eq!(first.get(&key).unwrap().label, old.label);
        assert_ne!(second.get(&key).unwrap().label, old.label);
    }

    fn tul_setup() -> BoutSetup {
        BoutSetup::sparring(ROUND_PRESETS[0])
            .with_mode(Mode::Tul)
            .with_tuls(2)
    }

    #[test]
    fn live_zero_stage_tul_cards_are_visible_without_becoming_captured_results() {
        let setup = tul_setup();
        let mut journal = Journal::new();
        journal.record_setup(UnixMillis(1), setup.clone());
        journal.record_operator(UnixMillis(2), champ_bout::OperatorAction::TulCaptureStarted);
        // Shape observed in the 22 November hardware journal: 0:00 throughout
        // the performance, while the individual judge cards keep changing.
        let state = board(0, 1, [100, 100, 98, 100, 100], [100; 5]);
        journal.record_snapshot(UnixMillis(3), state.clone());
        assert!(journal.available_tul_capture().is_none());
        let meeting = journal.derived_tul().unwrap();
        let reading = Reading::new(&setup, Some(&state), Some(&journal));
        let (_, stage, cells) = reading.captured_tul_screen(
            &setup,
            &TulCaptureStatus {
                captured: 0,
                required: 2,
                can_capture: false,
            },
            &meeting,
            false,
        );
        assert!(matches!(stage.stage, TulStage::FirstTul));
        let [red, blue] = cells.unwrap();
        assert_eq!(red, [100, 100, 98, 100, 100]);
        assert_eq!(
            tul_votes(&red, &blue),
            Votes {
                red: 0,
                draw: 4,
                blue: 1
            }
        );
        assert!(meeting.winner.is_none());
        assert_eq!(journal.captured_tuls().count(), 0);
        let next = board(0, 1, [100, 100, 98, 100, 100], [100, 98, 100, 100, 100]);
        journal.record_snapshot(UnixMillis(4), next.clone());
        let meeting = journal.derived_tul().unwrap();
        let reading = Reading::new(&setup, Some(&next), Some(&journal));
        let (_, stage, cells) = reading.captured_tul_screen(
            &setup,
            &TulCaptureStatus {
                captured: 0,
                required: 2,
                can_capture: false,
            },
            &meeting,
            false,
        );
        assert!(matches!(stage.stage, TulStage::FirstTul));
        let [red, blue] = cells.unwrap();
        assert_eq!(
            tul_votes(&red, &blue),
            Votes {
                red: 1,
                draw: 3,
                blue: 1
            }
        );
        assert!(journal.available_tul_capture().is_none());
    }

    #[test]
    fn an_uncaptured_aggregate_does_not_replace_individual_cards_or_votes() {
        let setup = tul_setup();
        let mut journal = Journal::new();
        journal.record_setup(UnixMillis(1), setup.clone());
        journal.record_operator(UnixMillis(2), champ_bout::OperatorAction::TulCaptureStarted);
        let aggregate = board(3, 1, [30; 5], [20; 5]);
        let cards = board(0, 1, [100, 100, 38, 100, 100], [100; 5]);

        let reset = board(0, 1, [0; 5], [0; 5]);
        let cases = [
            (None, [[100; 5]; 2]),
            (
                Some(cards.clone()),
                [
                    cards.red.points.map(u16::from),
                    cards.blue.points.map(u16::from),
                ],
            ),
            (Some(reset), [[100; 5]; 2]),
        ];
        for (offset, (prior, expected)) in cases.into_iter().enumerate() {
            let at = 3 + 2 * i64::try_from(offset).unwrap();
            if let Some(prior) = prior {
                journal.record_snapshot(UnixMillis(at), prior);
            }
            journal.record_snapshot(UnixMillis(at + 1), aggregate.clone());
            assert!(journal.available_tul_capture().is_none());
            let meeting = journal.derived_tul().unwrap();
            let reading = Reading::new(&setup, Some(&aggregate), Some(&journal));
            let (_, _, cells) = reading.captured_tul_screen(
                &setup,
                &TulCaptureStatus {
                    captured: 0,
                    required: 2,
                    can_capture: false,
                },
                &meeting,
                false,
            );
            assert_eq!(cells, Some(expected));
            assert!(meeting.winner.is_none());
        }
    }

    #[test]
    fn recorded_individual_tul_card_below_four_is_preserved_in_the_live_view() {
        // 22 November tournament, division 142056, bout-00001-1795331566952.jnl,
        // snapshot 330. Judge 3's red card crossed from 4.0 to 3.8 at stage 0:00.
        let setup = tul_setup();
        let mut journal = Journal::new();
        journal.record_setup(UnixMillis(1), setup.clone());
        journal.record_operator(UnixMillis(2), champ_bout::OperatorAction::TulCaptureStarted);
        let state = board(0, 1, [60, 78, 38, 66, 72], [64, 56, 66, 66, 48]);
        journal.record_snapshot(UnixMillis(3), state.clone());
        let meeting = journal.derived_tul().unwrap();
        let reading = Reading::new(&setup, Some(&state), Some(&journal));
        let (_, _, cells) = reading.captured_tul_screen(
            &setup,
            &TulCaptureStatus {
                captured: 0,
                required: 2,
                can_capture: false,
            },
            &meeting,
            false,
        );
        let red = tul_side(&setup, &state, Side::Red, cells.map(|sides| sides[0]));
        let serialized = serde_json::to_value(red).unwrap();
        assert_eq!(serialized["cells"][2], 38);
        assert_eq!(serialized["total"], 314);
        assert!(meeting.winner.is_none());
        assert_eq!(journal.captured_tuls().count(), 0);
    }

    /// A tul board: `stage` on the timer, `round` as the box counts it.
    fn board(stage: u8, round: u8, red: [u8; 5], blue: [u8; 5]) -> BoutState {
        let mut s = BoutState::blank(Mode::Tul);
        s.timer = ClockTime {
            minutes: 0,
            seconds: stage,
        };
        s.round = round;
        s.red.points = red;
        s.blue.points = blue;
        s
    }

    /// The attempt of each line of the protocol, one per distinct row.
    fn attempts_of(states: &[BoutState]) -> Vec<u8> {
        let mut journal = Journal::new();
        journal.record_setup(UnixMillis(1), tul_setup());
        for (i, s) in states.iter().enumerate() {
            journal.record_snapshot(UnixMillis(2 + i as i64), s.clone());
        }
        let lines = protocol_lines(&journal, &journal.protocol());
        let mut seen: Vec<(u64, u8)> = Vec::new();
        for line in &lines {
            let ProtocolPeriod::Attempt { attempt, .. } = line.period else {
                panic!("a tul line has an attempt, got {:?}", line.period);
            };
            if seen.last().is_none_or(|&(seq, _)| seq != line.seq) {
                seen.push((line.seq, attempt));
            }
        }
        seen.into_iter().map(|(_, attempt)| attempt).collect()
    }

    #[test]
    fn a_tie_break_is_attempt_two_in_the_boxs_round_three() {
        let tie = [200, 200, 200, 200, 0];
        let states = [
            board(1, 1, [100; 5], [100; 5]),
            board(2, 2, [100; 5], [100; 5]),
            board(3, 2, tie, tie),
            board(1, 3, [100; 5], [90; 5]),
            board(3, 3, [100, 100, 100, 100, 0], [90, 90, 90, 90, 0]),
        ];
        let attempts = attempts_of(&states);
        assert_eq!(attempts.first(), Some(&1));
        assert_eq!(attempts.last(), Some(&2));
    }

    #[test]
    fn the_meetings_second_tul_stays_attempt_one() {
        let mut journal = Journal::new();
        journal.record_setup(UnixMillis(1), tul_setup());
        let states = [
            board(1, 1, [100; 5], [100; 5]),
            board(1, 1, [98; 5], [100; 5]),
            board(2, 2, [98; 5], [100; 5]),
            board(2, 2, [96; 5], [99; 5]),
            board(3, 2, [194, 194, 194, 194, 0], [199, 199, 199, 199, 0]),
        ];
        for (i, s) in states.iter().enumerate() {
            journal.record_snapshot(UnixMillis(2 + i as i64), s.clone());
        }
        let lines = protocol_lines(&journal, &journal.protocol());
        let periods: Vec<_> = lines.iter().map(|l| l.period).collect();
        assert!(!periods.is_empty());
        assert!(periods
            .iter()
            .all(|p| matches!(p, ProtocolPeriod::Attempt { attempt: 1, .. })));
        // Its tul is told apart by the stage, not by an attempt.
        assert!(periods
            .iter()
            .any(|p| matches!(p, ProtocolPeriod::Attempt { stage: Some(2), .. })));
    }

    #[test]
    fn a_tie_break_after_an_early_stop_is_attempt_two_in_the_boxs_round_two() {
        let tied = [100, 100, 100, 100, 0];
        let states = [
            board(1, 1, [100; 5], [100; 5]),
            board(3, 1, tied, tied),
            board(2, 2, [98; 5], [100; 5]),
            board(3, 2, [98, 98, 98, 98, 0], tied),
        ];
        let attempts = attempts_of(&states);
        assert_eq!(attempts.first(), Some(&1));
        assert_eq!(attempts.last(), Some(&2));
    }

    #[test]
    fn win_by_inverts_bridge_win_method() {
        for by in [
            WinBy::Votes,
            WinBy::ExtraRound,
            WinBy::FirstTechnical,
            WinBy::Warnings,
            WinBy::Disqualification,
            WinBy::NoShow,
            WinBy::EquipmentNotReplaced,
            WinBy::CoachNotReplaced,
            WinBy::MedicalTimeExceeded,
            WinBy::CannotContinueOpponentAtFault,
            WinBy::CannotContinueOwnFault,
            WinBy::BothInjuredOnPoints,
            WinBy::RefusedOfficials,
            WinBy::ProtestDecision,
            WinBy::MatchScore,
            WinBy::Operator,
        ] {
            assert_eq!(win_by(crate::bridge::win_method(by)), by);
        }
        assert_eq!(
            win_by(crate::bridge::win_method(WinBy::PenaltySum)),
            WinBy::Warnings
        );
    }

    #[test]
    fn team_roster_and_fighter_name_share_tournament_wide_disambiguation() {
        let entry = |id: i64, name: &str| AthleteEntry {
            id: EntryId(id),
            delegation_id: champ_core::DelegationId(1),
            full_name: name.into(),
            sex: champ_core::Sex::Male,
            birth_date: None,
            sport_rank: None,
            tech_qual: None,
            tul_qual: None,
            weight: None,
            weight_text: String::new(),
            affiliation: champ_core::Affiliation::default(),
            is_judge: false,
            document: None,
            source_file: None,
            disciplines: std::collections::BTreeSet::new(),
        };
        let team = |id: i64, members: &[i64]| Team {
            id: champ_core::TeamId(id),
            delegation_id: champ_core::DelegationId(1),
            mode: champ_core::Mode::Team,
            name: format!("Team {id}"),
            sex: None,
            age: None,
            qual: None,
            disciplines: std::collections::BTreeSet::new(),
            members: members
                .iter()
                .map(|&entry_id| champ_core::TeamMember {
                    entry_id: EntryId(entry_id),
                    is_captain: false,
                    is_reserve: false,
                })
                .collect(),
            affiliation: champ_core::Affiliation::default(),
        };
        let d = Division {
            id: DivisionId(1),
            code: None,
            name: Some("Team Sparring".into()),
            source_category: None,
            mode: champ_core::Mode::Team,
            discipline: Discipline::Sparring(champ_core::SparringVariant::Standard),
            sex: Some(champ_core::Sex::Male),
            age: None,
            qual: None,
            weight: None,
            round_rules: None,
            format: champ_core::DivisionFormat::Bracket,
            reporting: champ_core::Reporting::NonReporting,
            stage_format: None,
            tuls_per_meeting: champ_core::TulsPerMeeting::One,
            tul_format: champ_core::TulFormat::Standard,
            scored_format: None,
            third_place_match: false,
            entrants: vec![
                champ_core::DivisionEntry {
                    id: DivisionEntryId(1),
                    participant: Participant::Team(champ_core::TeamId(1)),
                    draw_number: None,
                },
                champ_core::DivisionEntry {
                    id: DivisionEntryId(2),
                    participant: Participant::Team(champ_core::TeamId(2)),
                    draw_number: None,
                },
            ],
            seq: 1,
        };
        let data = ViewData {
            name: String::new(),
            divisions: vec![CachedDivision {
                division: d.clone(),
                bracket: None,
                list: None,
            }],
            entries: vec![
                entry(11, "Ivan Ivanov"),
                entry(21, "Ivan Ivanov"),
                entry(22, "Petr Petrov"),
            ],
            teams: vec![team(1, &[11]), team(2, &[21, 22])],
            delegations: Vec::new(),
            strike_revisions: BTreeMap::new(),
        };
        let roster = data.team_roster(&d, DivisionEntryId(1));
        assert_eq!(roster.len(), 1);
        assert_eq!(roster[0].name, "Ivan Ivanov #11");
        assert_eq!(
            data.fighter_name(Some(EntryId(11))),
            Some("Ivan Ivanov #11".into())
        );
        assert_eq!(
            data.fighter_name(Some(EntryId(22))),
            Some("Petr Petrov".into())
        );
    }
}
