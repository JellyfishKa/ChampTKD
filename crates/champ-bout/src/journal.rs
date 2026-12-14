use serde::{Deserialize, Serialize};

use crate::diff::{apply, diff as diff_states};
use crate::guesses::DEVICE_POINT_STORAGE;
use crate::rules::{
    derive, derive_captured_tul, derive_team_match, derive_tul, DerivedResult, TeamMatchResult,
    TulCards, TulMeeting,
};
use crate::{
    effective, effective_in, BoutSetup, BoutState, Change, ClockTime, DeviceRaw, JudgeId,
    LinkEvent, ManualAction, Mode, RoundKind, Side, SideState, SoundCue, StateDiff, WinBy,
    VOTING_JUDGES,
};

/// Milliseconds since the Unix epoch; supplied by the caller, never read here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct UnixMillis(pub i64);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OperatorAction {
    BoutSelected {
        bout_number: u16,
    },
    WinnerConfirmed {
        winner: Side,
        by: WinBy,
    },
    ResultCancelled,
    Manual(ManualAction),
    /// Points in panel units (tenths for tul), red first. No remote identifiers or credentials.
    JudgeSourceChanged {
        judge: JudgeId,
        phone: bool,
        before: Option<[u8; 2]>,
        after: Option<[u8; 2]>,
    },
    TulCaptureStarted,
    TulCaptured {
        stage: u8,
        cards: TulCards,
    },
    TulChosen {
        number: u8,
        name: String,
        /// A journal written before it reads as `Manual`.
        #[serde(default)]
        selection: TulChoice,
    },
    ExtraBoutFighters {
        red: String,
        blue: String,
    },
    /// Stable roster entry IDs for a regular fight, independent of spelling and namesakes.
    TeamBoutFighters {
        fight: u8,
        red: i64,
        blue: i64,
    },
    /// Software carry-over only. The physical unit still counts from zero.
    PanelResumed {
        saved: Box<BoutState>,
        panel: Box<BoutState>,
    },
    PanelCarryEnded,
}

/// How a tul was chosen, as `champ_core::TulSelection`: kept in the journal so that a drawn tul
/// keeps its seed after a restart of the program.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TulChoice {
    Assigned,
    Drawn {
        seed: u64,
    },
    /// The paper cards.
    #[default]
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecordBody {
    Setup(BoutSetup),
    Snapshot { state: BoutState, diff: StateDiff },
    Operator(OperatorAction),
    Link(LinkEvent),
    Sound(SoundCue),
    DeviceRaw(DeviceRaw),
}

/// `seq` starts at 1 and grows by 1 per record; the order of records is the order of `seq`,
/// whatever `at` says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalRecord {
    pub seq: u64,
    pub at: UnixMillis,
    pub body: RecordBody,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum ReplayError {
    #[error("record {found} found where {expected} was expected")]
    SeqGap { expected: u64, found: u64 },
    #[error("record {seq} is a snapshot before any setup")]
    SnapshotBeforeSetup { seq: u64 },
    #[error("the stored diff of record {seq} does not match the snapshots")]
    DiffMismatch { seq: u64 },
}

/// Append-only: records are only ever added at the end.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journal {
    records: Vec<JournalRecord>,
}

impl Journal {
    pub fn new() -> Journal {
        Journal::default()
    }

    fn push(&mut self, at: UnixMillis, body: RecordBody) -> &JournalRecord {
        let seq = self.records.len() as u64 + 1;
        self.records.push(JournalRecord { seq, at, body });
        &self.records[self.records.len() - 1]
    }

    pub fn record_setup(&mut self, at: UnixMillis, setup: BoutSetup) -> &JournalRecord {
        self.push(at, RecordBody::Setup(setup))
    }

    /// The diff is taken against the previous snapshot, or against the blank board of the
    /// state's mode for the first. A snapshot before any setup is allowed here; `replay`
    /// rejects it.
    pub fn record_snapshot(&mut self, at: UnixMillis, state: BoutState) -> &JournalRecord {
        let diff = match self.last_state() {
            Some(prev) => diff_states(prev, &state),
            None => diff_states(&BoutState::blank(state.mode), &state),
        };
        self.push(at, RecordBody::Snapshot { state, diff })
    }

    pub fn record_operator(&mut self, at: UnixMillis, action: OperatorAction) -> &JournalRecord {
        self.push(at, RecordBody::Operator(action))
    }

    pub fn record_link(&mut self, at: UnixMillis, event: LinkEvent) -> &JournalRecord {
        self.push(at, RecordBody::Link(event))
    }

    pub fn record_sound(&mut self, at: UnixMillis, cue: SoundCue) -> &JournalRecord {
        self.push(at, RecordBody::Sound(cue))
    }

    /// Kept, never read for a result; `replay` and `protocol` skip it.
    pub fn record_device_raw(&mut self, at: UnixMillis, raw: DeviceRaw) -> &JournalRecord {
        self.push(at, RecordBody::DeviceRaw(raw))
    }

    pub fn records(&self) -> &[JournalRecord] {
        &self.records
    }

    /// The latest setup record.
    pub fn setup(&self) -> Option<&BoutSetup> {
        self.records.iter().rev().find_map(|r| match &r.body {
            RecordBody::Setup(setup) => Some(setup),
            _ => None,
        })
    }

    pub fn last_state(&self) -> Option<&BoutState> {
        self.records.iter().rev().find_map(|r| match &r.body {
            RecordBody::Snapshot { state, .. } => Some(state),
            _ => None,
        })
    }

    /// The last snapshot before the last `Link(Restarted)`: after a reset `last_state` is the blank
    /// board. `last_state` when there was no restart.
    pub fn state_before_restart(&self) -> Option<&BoutState> {
        let restart = self
            .records
            .iter()
            .rposition(|r| matches!(r.body, RecordBody::Link(LinkEvent::Restarted)));
        self.records[..restart.unwrap_or(self.records.len())]
            .iter()
            .rev()
            .find_map(|r| match &r.body {
                RecordBody::Snapshot { state, .. } => Some(state),
                _ => None,
            })
    }

    /// In `seq` order.
    pub fn snapshots(&self) -> Vec<BoutState> {
        self.records
            .iter()
            .filter_map(|r| match &r.body {
                RecordBody::Snapshot { state, .. } => Some(state.clone()),
                _ => None,
            })
            .collect()
    }

    /// None before a setup.
    pub fn derived(&self) -> Option<DerivedResult> {
        let setup = self.setup()?;
        Some(derive(setup, DEVICE_POINT_STORAGE, &self.snapshots()))
    }

    /// The match by its tally; None before a setup and outside a team match.
    pub fn derived_team_match(&self) -> Option<TeamMatchResult> {
        let setup = self.setup().filter(|s| s.mode == Mode::TeamSparring)?;
        Some(derive_team_match(
            setup,
            DEVICE_POINT_STORAGE,
            &self.snapshots(),
        ))
    }

    /// The most recent correction wins for this fight alone. Older journals carry no pair.
    pub fn team_bout_fighters(&self, fight: u8) -> Option<(i64, i64)> {
        self.records.iter().rev().find_map(|r| match &r.body {
            RecordBody::Operator(OperatorAction::TeamBoutFighters {
                fight: n,
                red,
                blue,
            }) if *n == fight => Some((*red, *blue)),
            _ => None,
        })
    }

    /// The tul-like meeting by its stages; None before a setup and outside the tul-like modes. The
    /// last attempt holds the cards of the attempt in progress.
    pub fn derived_tul(&self) -> Option<TulMeeting> {
        let setup = self.setup().filter(|s| s.mode.is_tul_like())?;
        if self.uses_tul_capture() {
            return Some(derive_captured_tul(setup, self.captured_tuls()));
        }
        Some(derive_tul(setup, &self.snapshots()))
    }

    pub fn uses_tul_capture(&self) -> bool {
        self.records.iter().any(|record| {
            matches!(
                record.body,
                RecordBody::Operator(OperatorAction::TulCaptureStarted)
            )
        })
    }

    pub fn captured_tuls(&self) -> impl Iterator<Item = TulCards> + '_ {
        self.records.iter().filter_map(|record| match &record.body {
            RecordBody::Operator(OperatorAction::TulCaptured { cards, .. }) => Some(cards.clone()),
            _ => None,
        })
    }

    /// Use a running or stopped performance board, never the device's aggregate result.
    /// Another capture requires a device transition away from the previously saved stage.
    pub fn available_tul_capture(&self) -> Option<(u8, TulCards)> {
        let latest = self.last_state()?;
        let stage = latest.timer.seconds;
        if latest.mode != Mode::Tul || latest.timer.minutes != 0 || !matches!(stage, 1 | 2) {
            return None;
        }
        let mut new_performance = false;
        let mut initialized = false;
        for record in self.records.iter().rev() {
            match &record.body {
                RecordBody::Operator(OperatorAction::TulCaptured {
                    stage: previous, ..
                }) => {
                    if !new_performance && *previous == stage {
                        return None;
                    }
                    break;
                }
                RecordBody::Snapshot { state, .. } if state.mode == Mode::Tul => {
                    if state.timer != latest.timer {
                        new_performance = true;
                    } else if !new_performance
                        && (state.red.points != [0; crate::JUDGE_COUNT]
                            || state.blue.points != [0; crate::JUDGE_COUNT])
                    {
                        initialized = true;
                    }
                }
                _ => {}
            }
        }
        initialized.then_some((
            stage,
            TulCards {
                red: latest.red.points,
                blue: latest.blue.points,
            },
        ))
    }

    pub fn protocol(&self) -> Protocol {
        let mut rows = Vec::new();
        let mut first = true;
        for r in &self.records {
            let RecordBody::Snapshot { state, diff } = &r.body else {
                continue;
            };
            if first || diff.touches_scoring() {
                rows.push(ProtocolRow {
                    seq: r.seq,
                    at: r.at,
                    round: state.round,
                    round_kind: state.round_kind,
                    time: state.timer,
                    red: state.red,
                    blue: state.blue,
                    red_total: total(self.setup(), state, &state.red),
                    blue_total: total(self.setup(), state, &state.blue),
                    changes: diff.changes.clone(),
                });
            }
            first = false;
        }
        // The later of a confirmation and a cancellation stands.
        let outcome = self
            .records
            .iter()
            .rev()
            .find_map(|r| match &r.body {
                RecordBody::Operator(OperatorAction::WinnerConfirmed { winner, by }) => {
                    Some(Some((*winner, *by)))
                }
                RecordBody::Operator(OperatorAction::ResultCancelled) => Some(None),
                _ => None,
            })
            .flatten();
        Protocol {
            setup: self.setup().cloned(),
            rows,
            outcome,
            derived: self.derived(),
            derived_team: self.derived_team_match(),
        }
    }

    /// Rebuilds a journal from stored records, checking that `seq` is dense from 1, that no
    /// snapshot precedes a setup and that every stored diff is the one recomputed from the
    /// snapshots.
    pub fn replay(records: Vec<JournalRecord>) -> Result<Journal, ReplayError> {
        let mut prev: Option<&BoutState> = None;
        let mut seen_setup = false;
        for (i, r) in records.iter().enumerate() {
            let expected = i as u64 + 1;
            if r.seq != expected {
                return Err(ReplayError::SeqGap {
                    expected,
                    found: r.seq,
                });
            }
            match &r.body {
                RecordBody::Setup(_) => seen_setup = true,
                RecordBody::Snapshot { state, diff } => {
                    if !seen_setup {
                        return Err(ReplayError::SnapshotBeforeSetup { seq: r.seq });
                    }
                    let base = prev
                        .cloned()
                        .unwrap_or_else(|| BoutState::blank(state.mode));
                    if diff_states(&base, state) != *diff || apply(&base, diff) != *state {
                        return Err(ReplayError::DiffMismatch { seq: r.seq });
                    }
                    prev = Some(state);
                }
                RecordBody::Operator(_)
                | RecordBody::Link(_)
                | RecordBody::Sound(_)
                | RecordBody::DeviceRaw(_) => {}
            }
        }
        Ok(Journal { records })
    }
}

/// Sparring modes: the sum of the effective points of judges 1-4, under the setup's rules when
/// there is one. Tul-like modes: the sum of all five judges' tenths, shown but never deciding.
fn total(setup: Option<&BoutSetup>, state: &BoutState, side: &SideState) -> i16 {
    if state.mode.is_tul_like() {
        JudgeId::ALL
            .iter()
            .map(|j| i16::from(side.points[j.index()]))
            .sum()
    } else {
        VOTING_JUDGES
            .iter()
            .map(|j| {
                let points = side.points[j.index()];
                match setup {
                    Some(setup) => effective_in(setup, points, side.remarks, side.warnings),
                    None => effective(points, side.remarks, side.warnings),
                }
            })
            .sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolRow {
    pub seq: u64,
    pub at: UnixMillis,
    pub round: u8,
    pub round_kind: RoundKind,
    pub time: ClockTime,
    pub red: SideState,
    pub blue: SideState,
    pub red_total: i16,
    pub blue_total: i16,
    pub changes: Vec<Change>,
}

/// One row per scoring snapshot (and the first), the operator's confirmed winner, and the
/// true result next to the device's: the winner stays whatever the operator confirmed. A team
/// match has its true result in `derived_team`; its `derived` stays `Undecided`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Protocol {
    pub setup: Option<BoutSetup>,
    pub rows: Vec<ProtocolRow>,
    pub outcome: Option<(Side, WinBy)>,
    pub derived: Option<DerivedResult>,
    pub derived_team: Option<TeamMatchResult>,
}

#[cfg(test)]
mod tests {
    use crate::*;

    fn setup() -> BoutSetup {
        BoutSetup::sparring(ROUND_PRESETS[0])
    }

    /// Sparring board with red's judge-1 points and the timer at 0:`secs`.
    fn s(points_red_j1: u8, secs: u16) -> BoutState {
        let mut st = BoutState::blank(Mode::Sparring);
        st.red.points[0] = points_red_j1;
        st.timer = ClockTime::from_seconds(secs);
        st
    }

    #[test]
    fn first_snapshot_diffs_against_blank() {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1), setup());
        let r = j.record_snapshot(UnixMillis(2), s(2, 119));
        match &r.body {
            RecordBody::Snapshot { diff, .. } => assert_eq!(diff.changes.len(), 2),
            other => panic!("expected a snapshot, got {other:?}"),
        }
    }

    #[test]
    fn later_snapshot_diffs_against_the_previous_one() {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1), setup());
        j.record_snapshot(UnixMillis(2), s(2, 119));
        let r = j.record_snapshot(UnixMillis(3), s(2, 118));
        match &r.body {
            RecordBody::Snapshot { diff, .. } => assert_eq!(
                diff.changes,
                vec![Change::Timer {
                    from: ClockTime::from_seconds(119),
                    to: ClockTime::from_seconds(118)
                }]
            ),
            other => panic!("expected a snapshot, got {other:?}"),
        }
    }

    #[test]
    fn snapshot_without_setup_is_recorded() {
        let mut j = Journal::new();
        j.record_snapshot(UnixMillis(2), s(1, 100));
        assert_eq!(j.records().len(), 1);
        assert_eq!(j.setup(), None);
        assert_eq!(j.derived(), None);
        assert_eq!(j.last_state().unwrap().red.points[0], 1);
    }

    #[test]
    fn seq_is_dense_and_last_state_is_latest() {
        let mut j = Journal::new();
        assert_eq!(j.last_state(), None);
        j.record_setup(UnixMillis(1), setup());
        j.record_snapshot(UnixMillis(2), s(1, 119));
        j.record_snapshot(UnixMillis(3), s(2, 118));
        j.record_snapshot(UnixMillis(4), s(3, 117));
        j.record_operator(UnixMillis(5), OperatorAction::ResultCancelled);
        let seqs: Vec<u64> = j.records().iter().map(|r| r.seq).collect();
        assert_eq!(seqs, vec![1, 2, 3, 4, 5]);
        assert_eq!(j.last_state(), Some(&s(3, 117)));
        assert_eq!(j.snapshots(), vec![s(1, 119), s(2, 118), s(3, 117)]);
        assert_eq!(j.setup(), Some(&setup()));
    }

    #[test]
    fn backwards_timestamp_is_kept_in_seq_order() {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1_000), setup());
        j.record_snapshot(UnixMillis(5_000), s(1, 110));
        j.record_snapshot(UnixMillis(4_000), s(2, 109));
        assert_eq!(j.last_state().unwrap().red.points[0], 2);
        let p = j.protocol();
        assert_eq!(p.rows.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![2, 3]);
        assert_eq!(p.rows[1].at, UnixMillis(4_000));
    }

    #[test]
    fn protocol_rows_only_for_scoring_changes() {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1), setup());
        j.record_snapshot(UnixMillis(2), s(0, 120));
        j.record_snapshot(UnixMillis(3), s(2, 119));
        // Timer only.
        j.record_snapshot(UnixMillis(4), s(2, 118));
        let mut remarked = s(2, 118);
        remarked.blue.remarks = 3;
        j.record_snapshot(UnixMillis(5), remarked);
        let p = j.protocol();
        assert_eq!(
            p.rows.iter().map(|r| r.seq).collect::<Vec<_>>(),
            vec![2, 3, 5]
        );
        assert_eq!(p.rows[1].red_total, 2);
        assert_eq!(p.rows[1].blue_total, 0);
        assert_eq!(p.rows[1].time, ClockTime::from_seconds(119));
        assert_eq!(p.rows[1].round, 1);
        assert_eq!(p.rows[1].round_kind, RoundKind::Regular);
        // Three remarks cost one point at each of judges 1-4.
        assert_eq!(p.rows[2].blue_total, -4);
        assert_eq!(p.rows[2].blue.remarks, 3);
        assert_eq!(p.rows[2].changes.len(), 1);
    }

    #[test]
    fn protocol_total_sums_judges_one_to_four_only() {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1), setup());
        let mut st = s(1, 100);
        st.red.points = [1, 2, 3, 4, 9];
        j.record_snapshot(UnixMillis(2), st);
        assert_eq!(j.protocol().rows[0].red_total, 10);
    }

    #[test]
    fn protocol_total_of_tul_modes_sums_all_five_judges() {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1), setup().with_mode(Mode::Tul));
        let mut st = BoutState::blank(Mode::Tul);
        st.red.points = [90, 85, 80, 95, 100];
        j.record_snapshot(UnixMillis(2), st);
        assert_eq!(j.protocol().rows[0].red_total, 450);
    }

    #[test]
    fn protocol_shows_true_result_when_device_clips() {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1), setup());
        let mut st = BoutState::blank(Mode::Sparring);
        st.red.warnings = 1;
        st.votes = Votes {
            red: 0,
            draw: 4,
            blue: 0,
        };
        j.record_snapshot(UnixMillis(2), st);
        let p = j.protocol();
        assert_eq!(p.rows.last().unwrap().red_total, -4);
        assert_eq!(
            p.derived.unwrap().votes,
            Votes {
                red: 0,
                draw: 0,
                blue: 4
            }
        );
    }

    #[test]
    fn protocol_outcome_is_the_last_confirmed_winner() {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1), setup());
        assert_eq!(j.protocol().outcome, None);
        j.record_operator(
            UnixMillis(2),
            OperatorAction::WinnerConfirmed {
                winner: Side::Red,
                by: WinBy::Votes,
            },
        );
        j.record_operator(UnixMillis(3), OperatorAction::ResultCancelled);
        j.record_operator(
            UnixMillis(4),
            OperatorAction::WinnerConfirmed {
                winner: Side::Blue,
                by: WinBy::Warnings,
            },
        );
        let p = j.protocol();
        assert_eq!(p.outcome, Some((Side::Blue, WinBy::Warnings)));
        assert_eq!(p.setup, Some(setup()));
        assert!(p.rows.is_empty());
    }

    #[test]
    fn derived_uses_the_setups_rule_set() {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1), setup().with_rules(RuleSet::FullLight));
        let mut st = BoutState::blank(Mode::Sparring);
        st.blue.remarks = 3;
        st.blue.warnings = 2;
        j.record_snapshot(UnixMillis(2), st);
        let d = j.derived().unwrap();
        assert!(d.prompts.iter().any(|p| matches!(
            p,
            Prompt::DisqualifyNow {
                side: Side::Blue,
                ..
            }
        )));
    }

    #[test]
    fn state_before_restart_is_the_bout_not_the_blank() {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(0), BoutSetup::sparring(ROUND_PRESETS[0]));
        let mut mid = BoutState::blank(Mode::Sparring);
        mid.red.points[0] = 4;
        mid.round = 1;
        j.record_snapshot(UnixMillis(1), mid.clone());
        j.record_link(UnixMillis(2), LinkEvent::Restarted);
        j.record_snapshot(UnixMillis(2), BoutState::blank(Mode::Sparring));
        assert_eq!(j.state_before_restart(), Some(&mid));
        assert_ne!(j.last_state(), Some(&mid));
    }

    #[test]
    fn state_before_restart_is_the_last_state_with_no_restart() {
        let mut j = Journal::new();
        assert_eq!(j.state_before_restart(), None);
        j.record_setup(UnixMillis(0), setup());
        j.record_snapshot(UnixMillis(1), s(1, 100));
        j.record_link(UnixMillis(2), LinkEvent::Lost);
        j.record_snapshot(UnixMillis(3), s(2, 99));
        assert_eq!(j.state_before_restart(), Some(&s(2, 99)));
    }

    #[test]
    fn derived_is_none_before_setup() {
        assert_eq!(Journal::new().derived(), None);
        assert_eq!(Journal::new().protocol().derived, None);
    }

    #[test]
    fn a_tul_chosen_before_its_selection_was_journaled_reads_as_manual() {
        let old = r#"{"TulChosen":{"number":1,"name":"Чон-Джи"}}"#;
        let action: OperatorAction = serde_json::from_str(old).unwrap();
        assert_eq!(
            action,
            OperatorAction::TulChosen {
                number: 1,
                name: "Чон-Джи".to_string(),
                selection: TulChoice::Manual,
            }
        );
    }

    #[test]
    fn regular_team_pairs_are_optional_and_replay_the_last_edit_per_fight() {
        let mut j = team_journal();
        let old = serde_json::to_string(j.records()).unwrap();
        let legacy = Journal::replay(serde_json::from_str(&old).unwrap()).unwrap();
        assert_eq!(legacy.team_bout_fighters(1), None);
        for (fight, red, blue) in [(1, 10, 20), (2, 11, 21), (1, 12, 22)] {
            j.record_operator(
                UnixMillis(900),
                OperatorAction::TeamBoutFighters { fight, red, blue },
            );
        }
        let saved = serde_json::to_string(j.records()).unwrap();
        let restored = Journal::replay(serde_json::from_str(&saved).unwrap()).unwrap();
        assert_eq!(restored.team_bout_fighters(1), Some((12, 22)));
        assert_eq!(restored.team_bout_fighters(2), Some((11, 21)));
        assert_eq!(restored.team_bout_fighters(3), None);
        assert_eq!(restored.derived_team_match(), legacy.derived_team_match());
    }

    #[test]
    fn operator_records_tul_and_extra_bout_fighters() {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1), setup().with_mode(Mode::Tul));
        let tul = OperatorAction::TulChosen {
            number: 2,
            name: "Дан-Гун".to_string(),
            selection: TulChoice::Drawn { seed: 7 },
        };
        let fighters = OperatorAction::ExtraBoutFighters {
            red: "Иван Тестов".to_string(),
            blue: "Пётр Образцов".to_string(),
        };
        j.record_operator(UnixMillis(2), tul.clone());
        j.record_operator(UnixMillis(3), fighters.clone());
        j.record_operator(
            UnixMillis(4),
            OperatorAction::BoutSelected { bout_number: 7 },
        );
        assert_eq!(j.records()[1].body, RecordBody::Operator(tul));
        assert_eq!(j.records()[2].body, RecordBody::Operator(fighters));
        assert!(j.protocol().rows.is_empty());
        assert_eq!(j.last_state(), None);
    }

    #[test]
    fn link_and_sound_records_make_no_rows() {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1), setup());
        j.record_link(UnixMillis(2), LinkEvent::Lost);
        j.record_sound(UnixMillis(3), SoundCue::RoundStart);
        j.record_operator(
            UnixMillis(4),
            OperatorAction::Manual(ManualAction::Edit(Edit::Round(2))),
        );
        assert!(j.protocol().rows.is_empty());
        assert_eq!(j.records().len(), 4);
    }

    fn four_snapshot_journal() -> Journal {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1), setup());
        j.record_snapshot(UnixMillis(2), s(0, 120));
        j.record_snapshot(UnixMillis(3), s(2, 119));
        j.record_operator(UnixMillis(4), OperatorAction::ResultCancelled);
        j.record_snapshot(UnixMillis(5), s(2, 118));
        j.record_snapshot(UnixMillis(6), s(3, 117));
        j
    }

    #[test]
    fn replay_reproduces_the_journal() {
        let j = four_snapshot_journal();
        let again = Journal::replay(j.records().to_vec()).unwrap();
        assert_eq!(again, j);
        assert_eq!(Journal::replay(Vec::new()).unwrap(), Journal::new());
    }

    #[test]
    fn replay_rejects_a_tampered_diff() {
        let j = four_snapshot_journal();
        let mut records = j.records().to_vec();
        match &mut records[2].body {
            RecordBody::Snapshot { diff, .. } => diff.changes.clear(),
            other => panic!("expected a snapshot, got {other:?}"),
        }
        assert_eq!(
            Journal::replay(records),
            Err(ReplayError::DiffMismatch { seq: 3 })
        );
        // A changed state with its old diff is caught too.
        let mut records = j.records().to_vec();
        match &mut records[1].body {
            RecordBody::Snapshot { state, .. } => state.red.points[1] = 4,
            other => panic!("expected a snapshot, got {other:?}"),
        }
        assert_eq!(
            Journal::replay(records),
            Err(ReplayError::DiffMismatch { seq: 2 })
        );
    }

    #[test]
    fn replay_rejects_a_gap_and_a_wrong_start() {
        let j = four_snapshot_journal();
        let mut records = j.records().to_vec();
        records.remove(2);
        assert_eq!(
            Journal::replay(records),
            Err(ReplayError::SeqGap {
                expected: 3,
                found: 4
            })
        );
        let tail = j.records()[1..].to_vec();
        assert_eq!(
            Journal::replay(tail),
            Err(ReplayError::SeqGap {
                expected: 1,
                found: 2
            })
        );
    }

    #[test]
    fn replay_rejects_a_snapshot_before_setup() {
        let mut j = Journal::new();
        j.record_snapshot(UnixMillis(1), s(1, 100));
        assert_eq!(
            Journal::replay(j.records().to_vec()),
            Err(ReplayError::SnapshotBeforeSetup { seq: 1 })
        );
    }

    #[test]
    fn record_serde_round_trip() {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1), setup());
        j.record_snapshot(UnixMillis(2), s(2, 119));
        j.record_operator(UnixMillis(3), OperatorAction::ResultCancelled);
        j.record_link(
            UnixMillis(4),
            LinkEvent::Connected(DeviceInfo {
                kind: DeviceKind::Emulator,
                description: "test".to_string(),
            }),
        );
        j.record_sound(UnixMillis(5), SoundCue::LastSeconds);
        for r in j.records() {
            let text = serde_json::to_string(r).unwrap();
            let back: JournalRecord = serde_json::from_str(&text).unwrap();
            assert_eq!(&back, r);
        }
        let text = serde_json::to_string(&j).unwrap();
        assert_eq!(serde_json::from_str::<Journal>(&text).unwrap(), j);
    }

    /// A closed fight's board: one card per voter, `r` for Red, `b` for Blue, else level.
    fn team_fight(round: u8, votes: &str) -> BoutState {
        let mut st = BoutState::blank(Mode::TeamSparring);
        st.round = round;
        for (i, c) in votes.chars().enumerate() {
            match c {
                'r' => st.red.points[i] = 1,
                'b' => st.blue.points[i] = 1,
                _ => {}
            }
        }
        st
    }

    /// PR p. 74-75: 1-1-2, 3-1-0, 1-2-1, 1-0-3, 1-3-0 gives 7 : 6.
    fn team_journal() -> Journal {
        let mut j = Journal::new();
        j.record_setup(
            UnixMillis(1),
            BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring),
        );
        let fights = ["r-bb", "rrr-", "r--b", "rbbb", "r---"];
        for (i, votes) in fights.iter().enumerate() {
            let round = i as u8 + 1;
            j.record_snapshot(UnixMillis(i64::from(round) + 1), team_fight(round, votes));
        }
        j
    }

    #[test]
    fn a_team_match_is_derived_by_its_tally_and_not_by_its_last_fight() {
        let j = team_journal();
        let derived = j.derived().unwrap();
        assert_eq!(derived.verdict, Verdict::Undecided);
        assert_eq!(
            derived.votes,
            Votes {
                red: 0,
                draw: 0,
                blue: 0
            }
        );
        assert!(derived.prompts.is_empty());
        let team = j.derived_team_match().unwrap();
        assert_eq!(
            team.tally,
            TeamTally {
                red: 7,
                blue: 6,
                draws: 7
            }
        );
        assert_eq!(team.winner, Some(Side::Red));
        let p = j.protocol();
        assert_eq!(p.derived, Some(derived));
        assert_eq!(p.derived_team, Some(team));
    }

    #[test]
    fn only_a_team_match_has_a_team_result() {
        assert_eq!(Journal::new().derived_team_match(), None);
        assert_eq!(Journal::new().protocol().derived_team, None);
        let j = four_snapshot_journal();
        assert_eq!(j.derived_team_match(), None);
        assert_eq!(j.protocol().derived_team, None);
    }

    #[test]
    fn a_tul_is_derived_by_its_stages_and_nothing_else_is() {
        assert_eq!(Journal::new().derived_tul(), None);
        assert_eq!(four_snapshot_journal().derived_tul(), None);

        let board = |seconds, red, blue| {
            let mut state = BoutState::blank(Mode::Tul);
            state.timer = ClockTime {
                minutes: 0,
                seconds,
            };
            state.round = 1;
            state.red.points = red;
            state.blue.points = blue;
            state
        };
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1), setup().with_mode(Mode::Tul));
        j.record_snapshot(UnixMillis(2), board(1, [100; 5], [90; 5]));
        j.record_snapshot(
            UnixMillis(3),
            board(3, [100, 100, 100, 100, 0], [90, 90, 90, 90, 0]),
        );
        let meeting = j.derived_tul().unwrap();
        assert_eq!(meeting.winner, Some(Side::Red));
        assert_eq!(meeting.attempts[0].sums[1], [90; 5]);
    }

    #[test]
    fn captured_tuls_survive_device_reset_require_two_and_resolve_a_tie_separately() {
        let board = |seconds, red, blue| {
            let mut state = BoutState::blank(Mode::Tul);
            state.timer = ClockTime::from_seconds(seconds);
            state.red.points = red;
            state.blue.points = blue;
            state
        };
        let mut j = Journal::new();
        let now = UnixMillis(1);
        j.record_setup(now, setup().with_mode(Mode::Tul).with_tuls(2));
        j.record_operator(now, OperatorAction::TulCaptureStarted);
        j.record_snapshot(now, board(1, [100; 5], [90; 5]));
        let (stage, cards) = j.available_tul_capture().unwrap();
        j.record_operator(now, OperatorAction::TulCaptured { stage, cards });
        j.record_snapshot(now, board(1, [100; 5], [88; 5]));
        assert!(
            j.available_tul_capture().is_none(),
            "same complex cannot be saved twice"
        );
        j.record_snapshot(now, board(3, [100; 5], [88; 5]));
        assert!(j.available_tul_capture().is_none());
        j.record_snapshot(now, board(0, [0; 5], [0; 5]));
        j = Journal::replay(j.records().to_vec()).unwrap();
        let first = j.derived_tul().unwrap();
        assert_eq!(first.winner, None);
        assert!(!first.attempts[0].concluded);
        assert_eq!(first.attempts[0].performances[0].blue, [90; 5]);

        j.record_snapshot(now, board(1, [90; 5], [100; 5]));
        let (stage, cards) = j.available_tul_capture().unwrap();
        j.record_operator(now, OperatorAction::TulCaptured { stage, cards });
        let tied = j.derived_tul().unwrap();
        assert!(tied.another_tul_due);
        assert_eq!(tied.attempts[0].sums, [[190; 5]; 2]);
        j.record_snapshot(now, board(0, [0; 5], [0; 5]));
        j.record_snapshot(now, board(1, [100; 5], [82; 5]));
        let (stage, cards) = j.available_tul_capture().unwrap();
        j.record_operator(now, OperatorAction::TulCaptured { stage, cards });
        let decided = j.derived_tul().unwrap();
        assert_eq!(decided.winner, Some(Side::Red));
        assert_eq!(decided.attempts[1].sums, [[100; 5], [82; 5]]);
    }

    fn confirmed(winner: Side) -> OperatorAction {
        OperatorAction::WinnerConfirmed {
            winner,
            by: WinBy::Votes,
        }
    }

    #[test]
    fn a_cancelled_result_leaves_the_protocol_without_a_winner() {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1), setup());
        j.record_operator(UnixMillis(2), confirmed(Side::Red));
        assert_eq!(j.protocol().outcome, Some((Side::Red, WinBy::Votes)));
        j.record_operator(UnixMillis(3), OperatorAction::ResultCancelled);
        assert_eq!(j.protocol().outcome, None);
        j.record_operator(UnixMillis(4), confirmed(Side::Blue));
        assert_eq!(j.protocol().outcome, Some((Side::Blue, WinBy::Votes)));
    }

    /// Everything the engine reports goes into one journal, after one setup.
    struct Recorder {
        engine: Engine,
        journal: Journal,
        at: i64,
    }

    impl Recorder {
        fn new() -> Recorder {
            let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TraditionalSparring);
            let mut journal = Journal::new();
            journal.record_setup(UnixMillis(1), setup.clone());
            Recorder {
                engine: Engine::new(setup).unwrap(),
                journal,
                at: 1,
            }
        }

        fn record(&mut self, outputs: Vec<Output>) {
            for output in outputs {
                if let Output::StateChanged(state) = output {
                    self.at += 1;
                    self.journal.record_snapshot(UnixMillis(self.at), state);
                }
            }
        }

        fn start(&mut self) {
            let out = self.engine.apply(Input::Timekeeper(TkButton::Start));
            self.record(out);
        }

        fn run_for(&mut self, seconds: u64) {
            let out = self
                .engine
                .advance(Ticks(self.engine.now().0 + seconds * 100));
            self.record(out);
        }

        fn blue_deduction(&mut self, judge: u8) {
            let out = self.engine.apply(Input::Judge {
                judge: JudgeId::new(judge).unwrap(),
                button: JudgeButton::Tul {
                    performer: Side::Blue,
                    button: TulButton::B1,
                },
            });
            self.record(out);
        }
    }

    #[test]
    fn double_time_out_is_kept_as_attempts_of_one_bout() {
        let mut r = Recorder::new();
        // Attempt 1: both teams run to the limit.
        r.start();
        r.run_for(75);
        r.start();
        r.run_for(75);
        assert_eq!(r.engine.phase(), Phase::Awaiting(Awaiting::AnotherTul));
        // Attempt 2: a valid run decides.
        r.start();
        r.start();
        r.run_for(60);
        r.start();
        r.start();
        r.blue_deduction(1);
        r.blue_deduction(2);
        r.run_for(60);
        r.start();
        assert_eq!(r.engine.phase(), Phase::Finished);

        let journal = Journal::replay(r.journal.records().to_vec()).unwrap();
        assert_eq!(journal, r.journal);
        let rounds: Vec<u8> = journal.snapshots().iter().map(|s| s.round).collect();
        assert_eq!(rounds.first(), Some(&1));
        assert_eq!(rounds.last(), Some(&2));
        assert!(rounds.windows(2).all(|w| w[0] <= w[1]));
        assert!(rounds.iter().all(|round| (1..=2).contains(round)));
        let protocol = journal.protocol();
        for round in [1, 2] {
            assert!(
                protocol.rows.iter().any(|row| row.round == round),
                "round {round}"
            );
        }
        let last = journal.last_state().unwrap();
        assert_eq!(last, r.engine.state());
        assert_eq!(last.round, 2);
        assert_eq!(
            last.votes,
            Votes {
                red: 2,
                draw: 3,
                blue: 0
            }
        );
        assert_eq!(last.blue.points, [98, 98, 100, 100, 100]);
    }
}

#[cfg(test)]
mod raw_tests {
    use super::*;
    use crate::ROUND_PRESETS;

    #[test]
    fn raw_records_round_trip_and_stay_out_of_the_protocol() {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(1), BoutSetup::sparring(ROUND_PRESETS[0]));
        j.record_device_raw(UnixMillis(2), DeviceRaw::TulCounters { hex: "0102".into() });
        j.record_snapshot(UnixMillis(3), BoutState::blank(Mode::Sparring));
        j.record_device_raw(UnixMillis(4), DeviceRaw::Unknown { hex: "ff".into() });
        let json = serde_json::to_string(j.records()).unwrap();
        let back: Vec<JournalRecord> = serde_json::from_str(&json).unwrap();
        let replayed = Journal::replay(back).unwrap();
        assert_eq!(replayed.records(), j.records());
        assert_eq!(replayed.protocol().rows.len(), 1);
        assert_eq!(replayed.snapshots().len(), 1);
    }

    #[test]
    fn a_journal_from_before_the_variant_still_reads() {
        let old = r#"{"seq":1,"at":5,"body":{"Sound":"Stop"}}"#;
        assert_eq!(serde_json::from_str::<JournalRecord>(old).unwrap().seq, 1);
    }
}
