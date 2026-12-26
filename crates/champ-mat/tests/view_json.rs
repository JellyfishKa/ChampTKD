//! The data of the hall's board and of the operator's screen, and the UI fixtures written from
//! them: `UPDATE_FIXTURES=1 cargo test -p champ-mat --test view_json` writes them, a plain run
//! compares. Names are invented.

use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use champ_bout::{
    BoutState, Capabilities, ClockTime, DeviceCommand, DeviceError, DeviceEvent, DeviceInfo,
    DeviceKind, FightResult, Journal, JudgingDevice, LinkEvent, RoundKind, RuleTimerKind, Side,
    TeamTally, Votes, WinBy,
};
use champ_core::{
    draw, Affiliation, AthleteEntry, BoutKey, Bracket, Delegation, DelegationId, Discipline,
    Division, DivisionEntry, DivisionEntryId, DivisionFormat, DivisionId, DrawEntrant, DrawMode,
    EntryId, Participant, Reporting, ScoredFormat, ScoredList, Sex, SparringVariant, StrikeResult,
    Team, TeamId, TeamMember, TiedThird, TournamentSettings, TulFormat, TulsPerMeeting, WinMethod,
};
use champ_mat::views::{BoardView, BoutPhase, CellState, PrimaryAction};
use champ_mat::{DeviceSlot, HardwareDevice, LinkLine, MatCommand, MatSession};
use champ_store::Store;
use serde_json::Value;
use tempfile::TempDir;

const T0: i64 = 1_762_300_000_000;
const FINAL: BoutKey = BoutKey::Main { round: 1, pair: 0 };

#[test]
fn a_private_tul_draw_reaches_the_board_only_after_confirmation() {
    let mut mat = Mat::open(tul_store(TulsPerMeeting::One));
    mat.cmd(MatCommand::ShowOnBoard);
    mat.cmd(MatCommand::PreviewTulDraw {
        pass_no: 1,
        seed: 15,
    });
    let draw = mat.operator_json()["tulPicker"][0]["preview"].clone();
    assert!(draw.is_string());
    assert!(mat.operator_json()["tulPicker"][0]["chosen"].is_null());
    assert!(mat.board_json()["tulName"].is_null());

    mat.cmd(MatCommand::ConfirmTulDraw { pass_no: 1 });
    assert_eq!(mat.board_json()["tulName"], draw);
    assert_eq!(mat.operator_json()["tulPicker"][0]["chosen"], draw);
    assert!(mat.operator_json()["tulPicker"][0].get("preview").is_none());
}

#[test]
fn drawn_tul_reaches_the_board() {
    let mut mat = Mat::open(tul_store(TulsPerMeeting::One));
    mat.cmd(
        serde_json::from_value(serde_json::json!({
            "DrawTul": {"pass_no": 1, "seed": 15}
        }))
        .unwrap(),
    );
    let selected = mat.operator_json()["tulPicker"][0]["chosen"].clone();
    assert!(selected.is_string());
    assert_eq!(mat.board_json()["screen"], "waiting");
    mat.cmd(MatCommand::ShowOnBoard);
    assert_eq!(mat.board_json()["tulName"], selected);
}

#[test]
fn selected_second_hardware_tul_is_announced_before_new_scores_arrive() {
    let mut store = tul_store(TulsPerMeeting::Two);
    let mut entries = store.load_entries().unwrap();
    for entry in &mut entries {
        entry.tul_qual = champ_core::Qualification::gup(6);
    }
    store.save_entries(&entries).unwrap();
    let mut mat = Mat::open(store);
    mat.session = mat.session.with_explicit_hardware_tul();
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(tul_board(0, [0; 5], [0; 5]));
    mat.cmd(MatCommand::DrawTul {
        pass_no: 1,
        seed: 15,
    });
    let first = mat.operator_json()["tulPicker"][0]["chosen"].clone();
    assert_eq!(mat.board_json()["tulName"], first);
    mat.frame(tul_board(1, [100; 5], [90; 5]));
    mat.cmd(MatCommand::CaptureTul);

    let second = mat.operator_json()["tulPicker"][0]["available"][0]
        .as_str()
        .unwrap()
        .to_owned();
    mat.cmd(MatCommand::ChooseTul {
        pass_no: 2,
        tul: champ_core::TulName(second.clone()),
        selection: champ_core::TulSelection::Manual,
    });
    let board = mat.board_json();
    assert_eq!(board["tulName"], second);
    assert_eq!(board["stage"]["stage"], "secondTul");
    assert_eq!(
        board["votes"],
        serde_json::json!({"red": 0, "draw": 5, "blue": 0})
    );
    assert_eq!(
        board["red"]["cells"],
        serde_json::json!([100, 100, 100, 100, 100])
    );
    assert_eq!(
        board["blue"]["cells"],
        serde_json::json!([100, 100, 100, 100, 100])
    );
}

#[test]
fn second_hardware_tul_at_zero_stage_displays_changing_cards_without_capturing() {
    let mut mat = Mat::open(tul_store(TulsPerMeeting::Two));
    mat.session = mat.session.with_explicit_hardware_tul();
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(tul_board(0, [0; 5], [0; 5]));
    mat.frame(tul_board(1, [100; 5], [90; 5]));
    mat.cmd(MatCommand::CaptureTul);

    // A late copy of the previous scores preserves the saved performance.
    mat.frame(tul_board(0, [100; 5], [90; 5]));
    assert_eq!(mat.board_json()["stage"]["stage"], "firstTul");

    mat.frame(tul_board(0, [100; 5], [100; 5]));
    assert_eq!(mat.board_json()["stage"]["stage"], "secondTul");
    for card in [40, 38] {
        mat.frame(tul_board(0, [100, 100, card, 100, 100], [100; 5]));
        let board = mat.board_json();
        assert_eq!(board["stage"]["stage"], "secondTul");
        assert_eq!(board["red"]["cells"][2], card);
        assert_eq!(
            board["votes"],
            serde_json::json!({"red": 0, "draw": 4, "blue": 1})
        );
        assert!(board["winner"].is_null());
        assert_eq!(mat.operator_json()["tulCapture"]["captured"], 1);
        assert_eq!(mat.operator_json()["tulCapture"]["canCapture"], false);
    }
}

#[test]
fn hybrid_two_tuls_show_live_votes_below_four_after_a_direct_return_to_ten() {
    use champ_bout::{Input, JudgeButton, JudgeId, TulButton};
    let mut mat = Mat::open(tul_store(TulsPerMeeting::Two));
    mat.session = mat.session.with_explicit_hardware_tul();
    mat.cmd(MatCommand::ShowOnBoard);
    let judge = JudgeId::ALL[4];
    mat.cmd(MatCommand::SetJudgeSource {
        judge,
        source: champ_mat::JudgeSource::Phone,
    });
    let full = [100, 100, 100, 100, 0];
    mat.frame(tul_board(1, full, full));
    let phone_deduction = |mat: &mut Mat| {
        let attempt = mat.session.operator_view().judge_attempts[judge.index()].unwrap();
        mat.cmd(MatCommand::PhonePress {
            seat: None,
            attempt,
            input: Input::Judge {
                judge,
                button: JudgeButton::Tul {
                    performer: Side::Blue,
                    button: TulButton::B1,
                },
            },
        });
    };
    phone_deduction(&mut mat);
    mat.cmd(MatCommand::CaptureTul);
    mat.frame(tul_board(0, full, full));
    assert!(!mat.session.operator_view().judge_locked);
    assert_eq!(mat.board_json()["blue"]["cells"][4], 100);
    phone_deduction(&mut mat);
    for score in [42, 40, 38, 2, 0] {
        mat.frame(tul_board(0, [score, 100, 100, 100, 0], full));
        let board = mat.board_json();
        assert_eq!(board["red"]["cells"][0], score);
        assert_eq!(board["blue"]["cells"][4], 98);
        assert_eq!(
            board["votes"],
            serde_json::json!({"red": 1, "draw": 3, "blue": 1})
        );
        assert_eq!(board["stage"]["stage"], "secondTul");
    }
    mat.frame(tul_board(1, [0, 100, 100, 100, 0], full));
    mat.cmd(MatCommand::CaptureTul);
    let cards: Vec<_> = mat.session.journal().unwrap().captured_tuls().collect();
    assert_eq!(cards.len(), 2);
    assert_eq!((cards[0].blue[4], cards[1].blue[4]), (98, 98));
    assert_eq!(cards[1].red[0], 0);
}

#[test]
fn exhausted_tul_pool_does_not_offer_or_accept_a_repeat() {
    let mut mat = Mat::open(tul_store(TulsPerMeeting::One));
    mat.cmd(MatCommand::DrawTul {
        pass_no: 1,
        seed: 15,
    });
    let chosen = mat.operator_json()["tulPicker"][0]["chosen"]
        .as_str()
        .unwrap()
        .to_owned();
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(tul_board(1, [100; 5], [100; 5]));
    mat.frame(tul_board(
        3,
        [100, 100, 100, 100, 0],
        [100, 100, 100, 100, 0],
    ));

    let pick = &mat.operator_json()["tulPicker"][0];
    assert_eq!(pick["passNo"], 2);
    assert_eq!(pick["tieBreak"], true);
    assert_eq!(pick["available"], serde_json::json!([]));
    for command in [
        MatCommand::DrawTul {
            pass_no: 2,
            seed: 16,
        },
        MatCommand::ChooseTul {
            pass_no: 2,
            tul: champ_core::TulName(chosen),
            selection: champ_core::TulSelection::Manual,
        },
    ] {
        assert!(matches!(
            mat.session.handle(command, at(100)),
            Err(champ_mat::MatError::TulUnavailable)
        ));
    }
}

#[test]
fn a_saved_duplicate_tul_plan_is_only_carried_onto_the_board_once() {
    let mut store = tul_store(TulsPerMeeting::Two);
    let (division, bracket, _) = store.load_division(DivisionId(5)).unwrap();
    let mut bracket = bracket.unwrap();
    let key = bracket.pending_bouts()[0];
    for pass_no in 1..=2 {
        bracket
            .plan_tul(
                key,
                champ_core::PlannedTul {
                    pass_no,
                    tul: champ_core::TulName("Са Джу Джириги".into()),
                    selection: champ_core::TulSelection::Manual,
                },
            )
            .unwrap();
    }
    store
        .save_division(&division, Some(&bracket), None)
        .unwrap();
    let mut mat = Mat::open(store);
    mat.cmd(MatCommand::ShowOnBoard);
    assert_eq!(
        mat.operator_json()["tulPicker"][0]["chosen"],
        "Са Джу Джириги"
    );
    assert!(mat.operator_json()["tulPicker"][1]["chosen"].is_null());
}

#[test]
fn two_tul_meeting_keeps_consecutive_choices_through_two_tie_breaks() {
    let mut store = tul_store(TulsPerMeeting::Two);
    let mut entries = store.load_entries().unwrap();
    for entry in &mut entries {
        entry.tul_qual = champ_core::Qualification::gup(6);
    }
    store.save_entries(&entries).unwrap();
    let mut mat = Mat::open(store);
    mat.cmd(MatCommand::ShowOnBoard);
    let show = |mat: &mut Mat, round, stage, cards| {
        let mut state = tul_board(stage, cards, cards);
        state.round = round;
        mat.frame(state);
    };
    show(&mut mat, 1, 1, [100; 5]);
    show(&mut mat, 1, 2, [100; 5]);
    show(&mut mat, 1, 3, [200, 200, 200, 200, 0]);

    for (pass, attempt, name) in [(3, 2, "Дан-Гун"), (4, 3, "До-Сан")] {
        assert_eq!(mat.operator_json()["tulPicker"][0]["passNo"], pass);
        mat.cmd(MatCommand::ChooseTul {
            pass_no: pass,
            tul: champ_core::TulName(name.into()),
            selection: champ_core::TulSelection::Manual,
        });
        if pass == 3 {
            show(&mut mat, 2, 1, [100; 5]);
        }
        let board = mat.board_json();
        assert_eq!(board["stage"]["attempt"], attempt);
        assert_eq!(board["tulName"], name);

        if pass == 3 {
            show(&mut mat, 2, 2, [100; 5]);
        }
    }
    show(&mut mat, 2, 3, [200, 200, 200, 200, 0]);
    assert_eq!(mat.operator_json()["tulPicker"][0]["passNo"], 5);
}

#[test]
fn manual_tul_is_recorded() {
    let mut mat = Mat::open(tul_store(TulsPerMeeting::One));
    mat.cmd(MatCommand::ChooseTul {
        pass_no: 1,
        tul: champ_core::TulName("Са Джу Джириги".into()),
        selection: champ_core::TulSelection::Manual,
    });
    let (d, b, _) = mat.session.store().load_division(DivisionId(5)).unwrap();
    let b = b.unwrap();
    let key = b.pending_bouts()[0];
    let plan = &b.bout(key).unwrap().planned_tuls;
    assert_eq!(plan[0].tul.0, "Са Джу Джириги");
    assert_eq!(plan[0].selection, champ_core::TulSelection::Manual);
    assert_eq!(d.discipline, Discipline::Tul);
    mat.cmd(MatCommand::ShowOnBoard);
    assert!(mat
        .session
        .journal()
        .unwrap()
        .records()
        .iter()
        .any(|r| matches!(
            &r.body,
            champ_bout::RecordBody::Operator(champ_bout::OperatorAction::TulChosen {
                number: 1, name, selection: champ_bout::TulChoice::Manual,
            }) if name == "Са Джу Джириги"
        )));
}

#[test]
fn traditional_asks_no_tul() {
    let mut mat = Mat::open(traditional_store());
    assert!(mat.operator_json()["tulPicker"].is_null());
    let choice = MatCommand::ChooseTul {
        pass_no: 1,
        tul: champ_core::TulName("Чон-Джи".into()),
        selection: champ_core::TulSelection::Manual,
    };
    assert!(mat.session.handle(choice, at(1)).is_err());
}

fn team_setup(absent: u8) -> MatCommand {
    MatCommand::StartTeamMatch {
        coin_winner: Some(Side::Red),
        first_out: Some(Side::Blue),
        red_absent: absent,
        blue_absent: 0,
        absent_penalty: 5,
    }
}

#[test]
fn absent_member_adds_the_penalty() {
    let mut mat = Mat::open(team_store());
    assert_eq!(mat.operator_json()["teamMatch"]["absentPenalty"], 5);
    mat.cmd(team_setup(1));
    mat.cmd(MatCommand::ShowOnBoard);
    assert_eq!(mat.operator_json()["teamMatch"]["tally"]["blue"], 5);
}

#[test]
fn more_than_two_absent_is_refused() {
    let mut mat = Mat::open(team_store());
    assert!(matches!(
        mat.session.handle(team_setup(3), at(1)),
        Err(champ_mat::MatError::Bracket(
            champ_core::BracketError::TooManyAbsent { absent: 3 }
        ))
    ));
    assert_eq!(mat.operator_json()["teamMatch"]["started"], false);
}

#[test]
fn tally_runs_through_fights() {
    let mut mat = Mat::open(team_store());
    mat.cmd(team_setup(1));
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(team_fight(5, [0; 4], [0; 4], (0, 0)));
    mat.frame(team_fight(1, [2, 1, 0, 2], [0, 0, 1, 1], (15, 0)));
    mat.frame(team_fight(2, [0; 4], [0; 4], (15, 0)));
    let team = &mat.operator_json()["teamMatch"];
    assert_eq!(
        team["fights"][0]["votes"],
        serde_json::json!({"red": 3, "draw": 0, "blue": 1})
    );
    assert_eq!(
        team["tally"],
        serde_json::json!({"red": 3, "draws": 0, "blue": 6})
    );
}

#[test]
fn strike_entry_updates_leaders() {
    let mut store = scored_store();
    let other = division(9, 2, Discipline::Sparring(SparringVariant::Standard), &[]);
    store.save_division(&other, None, None).unwrap();
    let mut mat = Mat::open(store);
    mat.cmd(MatCommand::SelectDivision {
        division: DivisionId(8),
        confirmed: false,
    });
    assert_eq!(mat.board_json()["screen"], "waiting");
    assert_eq!(
        mat.operator_json()["selectedDivision"]["scored"]["rows"][0]["total"],
        255
    );
    mat.cmd(serde_json::from_value(serde_json::json!({"ShowLeaders": {"division": 8}})).unwrap());
    assert_eq!(mat.board_json()["screen"], "leaders");
    mat.cmd(MatCommand::SetStrike {
        division: DivisionId(8),
        entrant: DivisionEntryId(801),
        round_no: 1,
        strike_no: 3,
        result: StrikeResult::Points(25),
        expected_revision: None,
    });
    assert_eq!(mat.board_json()["rows"][0]["total"], 280);
    let operator = mat.operator_json();
    let entry = &operator["selectedDivision"]["scored"]["rounds"][0]["entries"][0];
    assert_eq!(
        entry["strikes"],
        serde_json::json!([{"Points": 120}, {"Points": 135}, {"Points": 25}])
    );
    for division in [DivisionId(9), DivisionId(8)] {
        mat.cmd(MatCommand::SelectDivision {
            division,
            confirmed: false,
        });
        assert_eq!(mat.board_json()["screen"], "waiting");
    }
}

#[test]
fn reround_is_offered() {
    let mut mat = Mat::open(scored_store());
    mat.cmd(MatCommand::SelectDivision {
        division: DivisionId(8),
        confirmed: false,
    });
    for (id, points) in [(801, 10), (802, 10), (803, 4), (804, 1)] {
        for strike_no in 1..=3 {
            mat.cmd(MatCommand::SetStrike {
                division: DivisionId(8),
                entrant: DivisionEntryId(id),
                round_no: 1,
                strike_no,
                result: StrikeResult::Points(points),
                expected_revision: None,
            });
        }
    }
    assert_eq!(
        mat.operator_json()["selectedDivision"]["scored"]["rerounds"],
        serde_json::json!([1])
    );
    mat.cmd(serde_json::from_value(serde_json::json!({
        "OpenReround": {"division": 8, "contested_place": 1, "basis": {"DrawnStrike": 2}, "target_boards": null}
    })).unwrap());
    let scored = &mat.operator_json()["selectedDivision"]["scored"];
    assert!(scored.get("canClose").is_none());
    let close = MatCommand::SetScoredClosed {
        division: DivisionId(8),
        closed: true,
    };
    assert!(mat.session.handle(close.clone(), at(mat.now + 1)).is_err());
    assert_eq!(scored["rerounds"], serde_json::json!([]));
    assert_eq!(scored["rounds"][1]["entries"].as_array().unwrap().len(), 2);
    assert_eq!(
        scored["rounds"][1]["strikeLabels"],
        serde_json::json!([{"number": 2, "name": null}])
    );
    for (id, points) in [(801, 8), (802, 9)] {
        mat.cmd(MatCommand::SetStrike {
            division: DivisionId(8),
            entrant: DivisionEntryId(id),
            round_no: 2,
            strike_no: 1,
            result: StrikeResult::Points(points),
            expected_revision: None,
        });
    }
    let scored = &mat.operator_json()["selectedDivision"]["scored"];
    assert_eq!(scored["canClose"], true);
    assert_eq!(mat.operator_json()["divisions"][0]["state"], "Running");
    mat.cmd(close.clone());
    mat.cmd(close);
    let scored = &mat.operator_json()["selectedDivision"]["scored"];
    assert_eq!(scored["closed"], true);
    assert!(scored.get("canClose").is_none());
    assert_eq!(mat.operator_json()["divisions"][0]["state"], "Finished");
    let store = mat.session.store();
    assert!(
        store
            .load_division(DivisionId(8))
            .unwrap()
            .2
            .unwrap()
            .closed
    );
    let rows = store.load_outbox().unwrap();
    assert_eq!(
        rows.iter()
            .filter(|row| row.id.contains("-scored-closed-"))
            .count(),
        1
    );
    let payload: Value = serde_json::from_str(&rows.last().unwrap().payload_json).unwrap();
    assert_eq!(
        payload,
        serde_json::json!({"kind": "scored_closed", "closed": true})
    );
    let score_change = MatCommand::SetStrike {
        division: DivisionId(8),
        entrant: DivisionEntryId(801),
        round_no: 2,
        strike_no: 1,
        result: StrikeResult::Points(10),
        expected_revision: None,
    };
    assert!(mat
        .session
        .handle(score_change.clone(), at(mat.now + 1))
        .is_err());
    mat.cmd(MatCommand::SetScoredClosed {
        division: DivisionId(8),
        closed: false,
    });
    mat.cmd(score_change);
    let ranked = mat.operator_json();
    let scored = &ranked["selectedDivision"]["scored"];
    assert_eq!(
        scored["rounds"][1]["entries"][0]["strikes"][0],
        serde_json::json!({"Points": 10})
    );
    assert!(scored.get("closed").is_none());
}

#[test]
fn scored_results_write_outbox_rows() {
    let mut mat = Mat::open(scored_store());
    mat.cmd(MatCommand::SelectDivision {
        division: DivisionId(8),
        confirmed: false,
    });
    for (id, points) in [(801, 10), (802, 10), (803, 4), (804, 1)] {
        for strike_no in 1..=3 {
            mat.cmd(MatCommand::SetStrike {
                division: DivisionId(8),
                entrant: DivisionEntryId(id),
                round_no: 1,
                strike_no,
                result: StrikeResult::Points(points),
                expected_revision: None,
            });
        }
    }
    mat.cmd(serde_json::from_value(serde_json::json!({
        "OpenReround": {"division": 8, "contested_place": 1, "basis": {"DrawnStrike": 2}, "target_boards": null}
    })).unwrap());
    let outbox = mat.session.store().load_outbox().unwrap();
    let kinds: Vec<String> = outbox
        .iter()
        .map(|row| {
            let payload: Value = serde_json::from_str(&row.payload_json).unwrap();
            payload["kind"].as_str().unwrap().to_string()
        })
        .collect();
    assert_eq!(kinds.len(), 13, "{kinds:?}");
    assert!(kinds[..12].iter().all(|k| k == "strike"));
    assert_eq!(kinds[12], "reround");
    assert!(outbox.iter().all(|row| row.division == DivisionId(8)));
    let ids: std::collections::BTreeSet<&String> = outbox.iter().map(|row| &row.id).collect();
    assert_eq!(ids.len(), 13, "every row its own id");
    let first: Value = serde_json::from_str(&outbox[0].payload_json).unwrap();
    assert_eq!(first["entrant"], 801);
    assert_eq!(first["result"], serde_json::json!({"Points": 10}));
    // A scored row is no bout result: nothing to undo.
    assert!(matches!(
        mat.session.handle(
            MatCommand::UndoResult {
                confirmed: true,
                scope: None,
                target: None
            },
            at(mat.now + 10)
        ),
        Err(champ_mat::MatError::NothingToConfirm)
    ));
}

#[test]
fn a_saved_chair_choice_retains_the_limb_and_target_boards() {
    let mut store = scored_store();
    let (division, _, list) = store.load_division(DivisionId(8)).unwrap();
    let mut list = list.unwrap();
    list.format.strike_names = vec!["Roundhouse kick".into()];
    for (id, points) in [(801, 10), (802, 10), (803, 4), (804, 1)] {
        for strike in 1..=3 {
            list.set_strike(DivisionEntryId(id), 1, strike, StrikeResult::Points(points))
                .unwrap();
        }
    }
    list.open_reround(
        1,
        champ_core::ReroundBasis::ChairChoice(champ_core::Limb::Hand),
        Some(4),
    )
    .unwrap();
    store.save_division(&division, None, Some(&list)).unwrap();
    let mut mat = Mat::open(store);
    mat.cmd(MatCommand::SelectDivision {
        division: DivisionId(8),
        confirmed: false,
    });
    let view = mat.operator_json();
    let round = &view["selectedDivision"]["scored"]["rounds"][1];
    assert_eq!(round["basis"], serde_json::json!({"ChairChoice": "Hand"}));
    assert_eq!(round["targetBoards"], 4);
    assert_eq!(
        round["strikeLabels"],
        serde_json::json!([{"number": 1, "name": null}])
    );
}

fn at(ms: i64) -> champ_bout::UnixMillis {
    champ_bout::UnixMillis(T0 + ms)
}

// ---- a scripted box ----

#[derive(Clone, Default)]
struct Fake {
    queue: Arc<Mutex<VecDeque<DeviceEvent>>>,
    refuse: Option<DeviceError>,
    /// What the shell reports of the link; connected on COM3 when `None`.
    link: Arc<Mutex<Option<LinkLine>>>,
}

impl Fake {
    fn push(&self, event: DeviceEvent) {
        self.queue.lock().unwrap().push_back(event);
    }

    fn set_link(&self, link: LinkLine) {
        *self.link.lock().unwrap() = Some(link);
    }
}

impl JudgingDevice for Fake {
    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            kind: DeviceKind::Hardware,
            description: "scripted box".into(),
        }
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            accepts_setup: true,
            accepts_restore: false,
        }
    }
    fn command(&mut self, _cmd: DeviceCommand) -> Result<(), DeviceError> {
        self.refuse.map_or(Ok(()), Err)
    }
    fn poll(&mut self) -> Option<DeviceEvent> {
        self.queue.lock().unwrap().pop_front()
    }
}

impl HardwareDevice for Fake {
    fn link_line(&self) -> LinkLine {
        self.link
            .lock()
            .unwrap()
            .clone()
            .unwrap_or(LinkLine::Connected {
                port: "COM3".into(),
            })
    }
}

struct Mat {
    session: MatSession,
    fake: Fake,
    dir: TempDir,
    now: i64,
}

impl Mat {
    fn open(store: Store) -> Mat {
        Mat::open_with(store, Fake::default())
    }

    fn open_with(store: Store, fake: Fake) -> Mat {
        Mat::open_in(tempfile::tempdir().unwrap(), store, fake, 0)
    }

    /// The journals in `dir` itself.
    fn open_in(dir: TempDir, store: Store, fake: Fake, now: i64) -> Mat {
        let factory = {
            let fake = fake.clone();
            Box::new(move |_: Option<&Journal>| Box::new(fake.clone()) as Box<dyn HardwareDevice>)
        };
        let mut session = MatSession::open(
            store,
            dir.path().to_path_buf(),
            DeviceSlot::Hardware(Box::new(fake.clone())),
            factory,
            at(now),
        )
        .unwrap();
        session.set_mat(Some(3));
        Mat {
            session,
            fake,
            dir,
            now,
        }
    }

    fn cmd(&mut self, cmd: MatCommand) {
        self.now += 10;
        self.session.handle(cmd, at(self.now)).unwrap();
    }

    fn frame(&mut self, state: BoutState) {
        self.event(DeviceEvent::State(state));
    }

    fn event(&mut self, event: DeviceEvent) {
        self.fake.push(event);
        self.now += 10;
        self.session.pump(at(self.now));
    }

    fn board(&self) -> BoardView {
        self.session.board_view()
    }

    fn board_json(&self) -> Value {
        serde_json::to_value(self.board()).unwrap()
    }

    fn operator_json(&self) -> Value {
        // The atomic sequence depends on test order. Preserve the wire shape and
        // check that the undo target belongs to this snapshot before normalizing.
        let mut view = self.session.operator_view();
        if let Some(target) = &mut view.last_result_target {
            assert_eq!(target.revision, view.result_revision);
            target.revision = 1;
        }
        view.result_revision = 1;
        serde_json::to_value(view).unwrap()
    }
}

// ---- frames ----

fn sparring(red: [u8; 4], blue: [u8; 4], seconds: u16, running: bool) -> BoutState {
    let mut s = BoutState::blank(champ_bout::Mode::Sparring);
    s.timer = ClockTime::from_seconds(seconds);
    s.red.points[..4].copy_from_slice(&red);
    s.blue.points[..4].copy_from_slice(&blue);
    s.flags.main_timer_running = running;
    s.votes = votes_of(&red, &blue);
    s
}

fn votes_of(red: &[u8; 4], blue: &[u8; 4]) -> Votes {
    let mut v = Votes {
        red: 0,
        draw: 0,
        blue: 0,
    };
    for (r, b) in red.iter().zip(blue) {
        match r.cmp(b) {
            std::cmp::Ordering::Greater => v.red += 1,
            std::cmp::Ordering::Less => v.blue += 1,
            std::cmp::Ordering::Equal => v.draw += 1,
        }
    }
    v
}

/// The box between bouts, before the first `Start`: 2:00, round 2 of 2.
fn idle() -> BoutState {
    let mut s = sparring([0; 4], [0; 4], 120, false);
    s.round = 2;
    s.votes = Votes {
        red: 0,
        draw: 0,
        blue: 0,
    };
    s
}

fn tul_board(seconds: u8, red: [u8; 5], blue: [u8; 5]) -> BoutState {
    let mut s = BoutState::blank(champ_bout::Mode::Tul);
    s.timer = ClockTime {
        minutes: 0,
        seconds,
    };
    s.round = 1;
    s.red.points = red;
    s.blue.points = blue;
    s
}

fn team_fight(round: u8, red: [u8; 4], blue: [u8; 4], tally: (u8, u8)) -> BoutState {
    let mut s = BoutState::blank(champ_bout::Mode::TeamSparring);
    s.red.points[..4].copy_from_slice(&red);
    s.blue.points[..4].copy_from_slice(&blue);
    s.red.points[4] = tally.0;
    s.blue.points[4] = tally.1;
    s.timer = ClockTime::from_seconds(60);
    s.round = round;
    s.team = Some(TeamTally {
        red: tally.0,
        blue: tally.1,
        draws: 0,
    });
    s
}

// ---- the tournament, invented ----

fn entry(id: i64, name: &str, delegation: i64) -> AthleteEntry {
    AthleteEntry {
        id: EntryId(id),
        delegation_id: DelegationId(delegation),
        full_name: name.into(),
        sex: Sex::Male,
        birth_date: None,
        sport_rank: None,
        tech_qual: None,
        tul_qual: None,
        weight: None,
        weight_text: String::new(),
        affiliation: Affiliation::default(),
        is_judge: false,
        document: None,
        source_file: None,
        disciplines: Default::default(),
    }
}

fn delegation(id: i64, region: &str) -> Delegation {
    Delegation {
        id: DelegationId(id),
        name: format!("Сборная {region}"),
        affiliation: Affiliation {
            federation: String::new(),
            region: region.into(),
            ..Affiliation::default()
        },
    }
}

const NAMES: [&str; 8] = [
    "Выдумкин Арсений",
    "Примеров Глеб",
    "Сочинёнов Тимур",
    "Небывалов Илья",
    "Задумкина Вера",
    "Образцова Нина",
    "Придумова Лада",
    "Тестова Ада",
];
const REGIONS: [&str; 4] = ["Северная обл.", "Южный край", "Озёрная обл.", "Горный край"];

fn division(id: i64, seq: u32, discipline: Discipline, entrants: &[DivisionEntryId]) -> Division {
    Division {
        id: DivisionId(id),
        code: None,
        name: None,
        source_category: None,
        mode: champ_core::Mode::Individual,
        discipline,
        sex: Some(Sex::Male),
        age: Some(champ_core::AgeRange {
            from: 14,
            to: Some(15),
        }),
        qual: None,
        weight: None,
        round_rules: None,
        format: DivisionFormat::Bracket,
        reporting: Reporting::NonReporting,
        stage_format: None,
        tuls_per_meeting: TulsPerMeeting::One,
        tul_format: TulFormat::Standard,
        scored_format: None,
        third_place_match: false,
        // Draw numbers in the entrants' order, so the bracket cells show them.
        entrants: entrants
            .iter()
            .zip(1..)
            .map(|(&id, number)| DivisionEntry {
                id,
                participant: Participant::Athlete(EntryId(id.0)),
                draw_number: Some(number),
            })
            .collect(),
        seq,
    }
}

fn drawn(ids: &[DivisionEntryId]) -> Bracket {
    let entrants: Vec<DrawEntrant> = ids
        .iter()
        .map(|&id| DrawEntrant {
            id,
            key: None,
            seed: None,
        })
        .collect();
    draw(&entrants, DrawMode::Spread, 1).unwrap().0
}

fn ids(base: i64, n: i64) -> Vec<DivisionEntryId> {
    (1..=n).map(|i| DivisionEntryId(base + i)).collect()
}

/// Entries `base+1 ..= base+n` with invented names, in four regions.
fn people(store: &mut Store, base: i64, n: i64) {
    let mut entries = store.load_entries().unwrap();
    for i in 1..=n {
        let at = usize::try_from(i - 1).unwrap();
        entries.push(entry(
            base + i,
            NAMES[at % NAMES.len()],
            1 + i64::try_from(at % REGIONS.len()).unwrap(),
        ));
    }
    store.save_entries(&entries).unwrap();
}

fn base_store() -> Store {
    base_in(Store::open_in_memory().unwrap())
}

fn base_in(mut store: Store) -> Store {
    store
        .save_settings(&TournamentSettings {
            name: "Кубок Вымышленного края".into(),
            ..TournamentSettings::default()
        })
        .unwrap();
    let delegations: Vec<Delegation> = (1..=4)
        .map(|i| delegation(i, REGIONS[usize::try_from(i - 1).unwrap()]))
        .collect();
    store.save_delegations(&delegations).unwrap();
    store
}

/// Division 1 finished, division 2: four entrants, two semifinals and a final.
fn two_divisions() -> Store {
    two_divisions_in(Store::open_in_memory().unwrap())
}

fn two_divisions_in(store: Store) -> Store {
    let mut store = base_in(store);
    let standard = Discipline::Sparring(SparringVariant::Standard);
    people(&mut store, 100, 2);
    let first = ids(100, 2);
    let mut done = drawn(&first);
    done.decide(FINAL, champ_core::Side::Red, WinMethod::ManualEntry)
        .unwrap();
    store
        .save_division(&division(1, 1, standard, &first), Some(&done), None)
        .unwrap();
    people(&mut store, 200, 4);
    let second = ids(200, 4);
    store
        .save_division(
            &division(2, 2, standard, &second),
            Some(&drawn(&second)),
            None,
        )
        .unwrap();
    store
}

fn bracket_of(session: &MatSession, id: i64) -> Bracket {
    session
        .store()
        .load_division(DivisionId(id))
        .unwrap()
        .1
        .unwrap()
}

fn name_of(session: &MatSession, id: Option<DivisionEntryId>) -> String {
    let id = id.unwrap();
    session
        .store()
        .load_entries()
        .unwrap()
        .into_iter()
        .find(|e| e.id.0 == id.0)
        .unwrap()
        .full_name
}

/// Division 2's first semifinal on the board, the box cleared, 1:12 left and red ahead.
fn sparring_running() -> Mat {
    let mut mat = Mat::open(two_divisions());
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(idle());
    mat.frame(sparring([1, 0, 0, 0], [0, 0, 0, 0], 119, true));
    let mut mid = sparring([3, 2, 4, 3], [2, 3, 2, 3], 72, true);
    mid.red.remarks = 1;
    mat.frame(mid);
    mat
}

/// The doctor called at 1:12: the box stops the main timer and runs its own, showing 0:47.
fn doctor_frame() -> BoutState {
    let mut s = sparring([3, 2, 4, 3], [2, 3, 2, 3], 47, false);
    s.red.remarks = 1;
    s.flags.extra_timer_running = true;
    s
}

fn red_won() -> Mat {
    let mut mat = sparring_running();
    mat.frame(sparring([5, 4, 6, 3], [2, 3, 2, 3], 0, false));
    mat
}

fn json_text(value: &Value) -> String {
    serde_json::to_string(value).unwrap()
}

fn lower(value: &Value) -> String {
    json_text(value).to_lowercase()
}

// ---- the tests ----

#[test]
fn operator_bracket_carries_the_full_name_coach_and_region() {
    let mut store = two_divisions();
    let mut entries = store.load_entries().unwrap();
    for entry in &mut entries {
        entry.affiliation.coach = "Тренер по записи".into();
        entry.affiliation.region = "Область по записи".into();
    }
    store.save_entries(&entries).unwrap();
    let mat = Mat::open(store);
    let json = mat.operator_json();
    let bracket = &json["selectedDivision"]["bracket"];
    let first = &bracket["rounds"][0][0];
    assert_eq!(first["red"]["coach"], "Тренер по записи");
    assert_eq!(first["red"]["region"], "Область по записи");
    assert!(first["red"]["name"].as_str().unwrap().contains(' '));
}

#[test]
fn scored_entry_details_carry_the_full_name_coach_and_region() {
    let mut store = scored_store();
    let mut entries = store.load_entries().unwrap();
    for entry in &mut entries {
        entry.affiliation.coach = "Тренер оценочного вида".into();
        entry.affiliation.region = "Регион участника".into();
    }
    store.save_entries(&entries).unwrap();
    let mut mat = Mat::open(store);
    mat.cmd(MatCommand::SelectDivision {
        division: DivisionId(8),
        confirmed: false,
    });
    let json = mat.operator_json();
    let entry = &json["selectedDivision"]["scored"]["rounds"][0]["entries"][0];
    assert_eq!(entry["details"]["coach"], "Тренер оценочного вида");
    assert_eq!(entry["details"]["region"], "Регион участника");
    assert_eq!(entry["details"]["name"], entry["name"]);
}

#[test]
fn medical_and_equipment_timers_pause_resume_and_end_without_resetting_the_remainder() {
    for kind in [RuleTimerKind::Medical, RuleTimerKind::Equipment] {
        let mut mat = sparring_running();
        let start = mat.now + 100;
        mat.session
            .handle(
                MatCommand::RuleTimer {
                    kind,
                    side: Side::Red,
                },
                at(start),
            )
            .unwrap();
        mat.session.pump(at(start + 10_500));
        mat.session
            .handle(
                MatCommand::SetRuleTimerPaused { paused: true },
                at(start + 10_500),
            )
            .unwrap();
        mat.session.pump(at(start + 70_500));
        assert_eq!(
            mat.session.rule_clock().active(),
            Some((kind, Side::Red, 170))
        );
        assert!(
            mat.session
                .operator_view()
                .rule_timers
                .active
                .unwrap()
                .paused
        );
        mat.session
            .handle(
                MatCommand::SetRuleTimerPaused { paused: false },
                at(start + 70_500),
            )
            .unwrap();
        mat.session.pump(at(start + 71_000));
        assert_eq!(
            mat.session.rule_clock().active(),
            Some((kind, Side::Red, 169))
        );
        mat.session
            .handle(MatCommand::StopRuleTimer, at(start + 71_000))
            .unwrap();
        assert_eq!(mat.session.rule_clock().active(), None);
        mat.session
            .handle(
                MatCommand::RuleTimer {
                    kind,
                    side: Side::Red,
                },
                at(start + 72_000),
            )
            .unwrap();
        let remaining = if kind == RuleTimerKind::Medical {
            169
        } else {
            180
        };
        assert_eq!(
            mat.session.rule_clock().active(),
            Some((kind, Side::Red, remaining))
        );
    }
}

#[test]
fn the_next_bout_restores_the_operators_medical_allowance() {
    let mut mat = red_won();
    let start = mat.now + 100;
    mat.session
        .handle(
            MatCommand::RuleTimer {
                kind: RuleTimerKind::Medical,
                side: Side::Red,
            },
            at(start),
        )
        .unwrap();
    mat.session.pump(at(start + 25_000));
    assert_eq!(mat.session.rule_clock().medical_remaining(Side::Red), 155);
    mat.session
        .handle(
            MatCommand::ConfirmResult {
                winner: Side::Red,
                by: WinBy::Votes,
                target: None,
            },
            at(start + 25_000),
        )
        .unwrap();
    mat.session
        .handle(MatCommand::ShowOnBoard, at(start + 26_000))
        .unwrap();
    assert_eq!(mat.session.rule_clock().active(), None);
    assert_eq!(mat.session.rule_clock().medical_remaining(Side::Red), 180);
    assert_eq!(mat.session.rule_clock().medical_remaining(Side::Blue), 180);
}

#[test]
fn pause_reason_never_reaches_the_board() {
    for kind in [RuleTimerKind::Medical, RuleTimerKind::Equipment] {
        let mut mat = sparring_running();
        let before = mat.board();
        let BoardView::Sparring { time, paused, .. } = &before else {
            panic!("a sparring board, got {before:?}");
        };
        assert_eq!(time, "1:12");
        assert!(!paused);

        mat.cmd(MatCommand::RuleTimer {
            kind,
            side: Side::Red,
        });
        mat.frame(doctor_frame());
        let board = mat.board();
        let BoardView::Sparring { time, paused, .. } = &board else {
            panic!("a sparring board, got {board:?}");
        };
        assert_eq!(
            time, "1:12",
            "the main time stays, not the box's second timer"
        );
        assert!(paused);
        let text = lower(&mat.board_json());
        for word in ["doctor", "medical", "equipment", "врач", "экипиров"] {
            assert!(!text.contains(word), "{word} on the board: {text}");
        }
        // The operator sees the timer and its kind.
        let operator = mat.operator_json();
        assert_eq!(
            operator["ruleTimers"]["active"]["kind"],
            serde_json::to_value(kind).unwrap()
        );
        assert_eq!(operator["bout"]["phase"], "paused");
    }
}

#[test]
fn the_tied_wait_is_no_pause_on_the_board() {
    let mut mat = sparring_running();
    // The last round ends level, and the box blinks its second timer while it waits for the
    // extra round.
    let mut wait = sparring([3, 3, 3, 3], [3, 3, 3, 3], 0, false);
    wait.round = 1;
    wait.flags.extra_timer_running = true;
    mat.frame(wait);
    let board = mat.board();
    let BoardView::Sparring { time, paused, .. } = &board else {
        panic!("a sparring board, got {board:?}");
    };
    assert_eq!(time, "0:00");
    assert!(!paused);
    assert_eq!(mat.operator_json()["bout"]["phase"], "tiedWait");
}

#[test]
fn a_power_cut_keeps_the_last_board_in_the_hall() {
    let mut mat = sparring_running();
    let before = mat.board();
    mat.event(DeviceEvent::Link(LinkEvent::Restarted));
    mat.frame(idle());
    let board = mat.board();
    let (
        BoardView::Sparring {
            red, time, paused, ..
        },
        BoardView::Sparring {
            red: red_before, ..
        },
    ) = (&board, &before)
    else {
        panic!("sparring boards, got {board:?}");
    };
    assert_eq!(red, red_before, "the scores stay, not the blank box");
    assert_eq!(time, "1:12");
    assert!(paused);
    assert_eq!(mat.operator_json()["bout"]["phase"], "paused");
    assert_eq!(
        mat.operator_json()["banner"]["DeviceRestarted"]["last"]["timer"]["seconds"],
        12
    );
}

#[test]
fn board_has_no_bout_number_or_discipline() {
    // Bout numbers no other value on the board can take.
    let mut store = two_divisions();
    let (d, b, _) = store.load_division(DivisionId(2)).unwrap();
    let mut b = b.unwrap();
    for bout in b.bouts.values_mut() {
        bout.number += 4400;
    }
    store.save_division(&d, Some(&b), None).unwrap();
    let mut mat = Mat::open(store);
    let waiting = mat.board_json();
    assert_eq!(waiting["screen"], "waiting");
    assert_eq!(waiting["tournament"], "Кубок Вымышленного края");
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(idle());
    let (division, key) = mat.session.on_board().unwrap();
    let number = bracket_of(&mat.session, division.0)
        .bout(key)
        .unwrap()
        .number;
    assert!(number > 4400);
    for board in [waiting, mat.board_json()] {
        let header = if board["screen"] == "waiting" {
            &board["next"]["header"]
        } else {
            &board["header"]
        };
        let keys: BTreeSet<&str> = header
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, BTreeSet::from(["mat", "category", "position"]));
        assert_eq!(header["category"], "Юниоры, 14-15 лет");
        assert_eq!(header["mat"], 3);
        assert_eq!(header["position"]["stage"]["kind"], "semifinal");
        assert_eq!(header["position"]["count"], 2);
        let text = lower(&board);
        // The screen's tag names the layout; no word of the discipline is shown.
        assert!(!text.contains("спарринг"), "{text}");
        assert!(!text.contains("number"), "{text}");
        assert!(!text.contains(&number.to_string()), "{text}");
        assert!(!json_text(header).contains(&number.to_string()));
    }
}

#[test]
fn hybrid_team_board_counts_phone_votes_through_the_last_panel_clear() {
    use champ_bout::{Input, JudgeButton, JudgeId};
    let mut mat = Mat::open(team_store());
    mat.cmd(MatCommand::ShowOnBoard);
    let judge = JudgeId::ALL[0];
    mat.cmd(MatCommand::SetJudgeSource {
        judge,
        source: champ_mat::JudgeSource::Phone,
    });
    mat.frame(team_fight(5, [0; 4], [0; 4], (0, 0)));
    for fight in 1..=5 {
        let mut frame = team_fight(fight, [0; 4], [0; 4], (0, 0));
        frame.flags.main_timer_running = true;
        frame.votes.draw = 4;
        mat.frame(frame.clone());
        assert_eq!(mat.session.frame().unwrap().red.points[0], 0);
        mat.cmd(MatCommand::PhonePress {
            seat: None,
            attempt: mat.session.operator_view().judge_attempts[judge.index()].unwrap(),
            input: Input::Judge {
                judge,
                button: JudgeButton::Point {
                    side: Side::Red,
                    value: 1,
                },
            },
        });
        frame.flags.main_timer_running = false;
        frame.timer = ClockTime::ZERO;
        if fight < 5 {
            frame.flags.in_break = true;
        } else {
            frame.votes.draw = 0;
        }
        mat.frame(frame);
        let team = mat.session.operator_view().team_match.unwrap();
        assert_eq!(team.tally.red, fight);
        assert_eq!(team.fights.len(), usize::from(fight));
        assert_eq!(mat.board_json()["tally"]["red"], fight);
    }
    mat.cmd(MatCommand::ConfirmResult {
        winner: Side::Red,
        by: WinBy::MatchScore,
        target: None,
    });
    assert_eq!(mat.session.store().load_outbox().unwrap().len(), 5);
}

#[test]
fn tally_hold_reaches_the_board() {
    let mut mat = Mat::open(team_store());
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(team_fight(5, [0; 4], [0; 4], (0, 0)));
    // Fight 1 closed 3 votes to 1 for red, fight 2 running. The box holds 9 : 4 in its judge-5
    // cell (the absent penalty pressed on the box), which the board shows as it is.
    mat.frame(team_fight(1, [2, 2, 2, 0], [1, 1, 1, 1], (0, 0)));
    mat.frame(team_fight(2, [1, 0, 0, 0], [0, 0, 0, 0], (9, 4)));
    let board = mat.board();
    let BoardView::TeamSparring {
        tally, fight, red, ..
    } = &board
    else {
        panic!("a team board, got {board:?}");
    };
    assert_eq!((tally.red, tally.blue), (9, 4));
    assert_eq!(*fight, 2);
    // The fifth cell is the tally, not a judge.
    assert_eq!(red.cells, vec![Some(1), Some(0), Some(0), Some(0), None]);
}

#[test]
fn team_after_fight_shows_judge_differences() {
    let mut mat = Mat::open(team_store());
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(team_fight(5, [0; 4], [0; 4], (0, 0)));
    let mut closing = team_fight(1, [4, 1, 3, 0], [1, 1, 0, 2], (0, 0));
    closing.blue.warnings = 1;
    mat.frame(closing.clone());
    mat.frame(team_fight(2, [0, 0, 0, 0], [0, 0, 0, 0], (3, 1)));
    let board = mat.board();
    let BoardView::TeamSparring { fights, .. } = &board else {
        panic!("a team board, got {board:?}");
    };
    assert_eq!(fights.len(), 1);
    let expected = FightResult {
        fight: 1,
        winner: Some(Side::Red),
        by: None,
        votes: fights[0].votes,
        red: closing.red,
        blue: closing.blue,
    }
    .judge_differences();
    assert_eq!(fights[0].fight, 1);
    assert_eq!(fights[0].differences, expected);
    // Red minus blue, the warning taken off blue's cards.
    assert_eq!(fights[0].differences, [4, 1, 4, -1]);
}

#[test]
fn sparring_has_four_judges_tul_has_five() {
    let mat = sparring_running();
    let board = mat.board();
    let BoardView::Sparring { red, blue, .. } = &board else {
        panic!("a sparring board, got {board:?}");
    };
    assert_eq!(red.cells, vec![Some(3), Some(2), Some(4), Some(3), None]);
    assert_eq!(blue.cells, vec![Some(2), Some(3), Some(2), Some(3), None]);
    assert_eq!(red.remarks, 1);

    let mut mat = Mat::open(tul_store(TulsPerMeeting::One));
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(tul_board(1, [100; 5], [100; 5]));
    mat.frame(tul_board(1, [97, 98, 96, 99, 95], [100; 5]));
    let board = mat.board();
    let BoardView::Tul { red, blue, .. } = &board else {
        panic!("a tul board, got {board:?}");
    };
    assert_eq!(
        red.cells,
        vec![Some(97), Some(98), Some(96), Some(99), Some(95)]
    );
    assert_eq!(blue.cells.len(), 5);
    assert!(blue.cells.iter().all(|c| *c == Some(100)));
}

#[test]
fn bracket_cell_red_is_upper() {
    let mat = Mat::open(two_divisions());
    let view = mat.session.operator_view();
    let detail = view.selected_division.unwrap();
    assert_eq!(detail.id, DivisionId(2));
    let bracket = detail.bracket.unwrap();
    let b = bracket_of(&mat.session, 2);
    // Semifinals first, the final last.
    assert_eq!(bracket.rounds.len(), 2);
    assert_eq!(bracket.rounds[0].len(), 2);
    for cell in &bracket.rounds[0] {
        let (red, blue) = b.bout_entrants(cell.key).unwrap();
        assert_eq!(cell.red.as_ref().unwrap().name, name_of(&mat.session, red));
        assert_eq!(
            cell.blue.as_ref().unwrap().name,
            name_of(&mat.session, blue)
        );
        assert_eq!(cell.number, Some(b.bout(cell.key).unwrap().number));
    }
    let final_cell = &bracket.rounds[1][0];
    assert_eq!(final_cell.key, FINAL);
    assert_eq!(final_cell.state, CellState::Waiting);
    assert!(final_cell.red.is_none() && final_cell.blue.is_none());
}

#[test]
fn bye_cell_is_not_selectable() {
    let mut store = base_store();
    people(&mut store, 300, 3);
    let entrants = ids(300, 3);
    store
        .save_division(
            &division(
                3,
                1,
                Discipline::Sparring(SparringVariant::Standard),
                &entrants,
            ),
            Some(&drawn(&entrants)),
            None,
        )
        .unwrap();
    let mat = Mat::open(store);
    let bracket = mat
        .session
        .operator_view()
        .selected_division
        .unwrap()
        .bracket
        .unwrap();
    let first: Vec<&champ_mat::views::BracketCell> = bracket.rounds[0].iter().collect();
    let bye = first
        .iter()
        .find(|c| c.state == CellState::Bye)
        .expect("one pair of the first round has no bout");
    assert_eq!(bye.number, None);
    assert!(bye.red.is_some() != bye.blue.is_some());
    // The real bout of the round is the selected one, the bye never.
    let real = first.iter().find(|c| c.state != CellState::Bye).unwrap();
    assert_eq!(real.state, CellState::Selected);
    assert!(real.number.is_some());
}

#[test]
fn primary_action_follows_the_bout() {
    let mut mat = Mat::open(two_divisions());
    let action = |mat: &Mat| mat.session.operator_view().primary_action;
    assert_eq!(action(&mat), PrimaryAction::ShowOnBoard);
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(idle());
    assert_eq!(action(&mat), PrimaryAction::None);
    mat.frame(sparring([1, 0, 0, 0], [0, 0, 0, 0], 100, true));
    assert_eq!(action(&mat), PrimaryAction::None);
    mat.frame(sparring([2, 2, 1, 0], [0, 0, 1, 1], 0, false));
    let PrimaryAction::ConfirmWinner {
        winner,
        by,
        name,
        stored_as,
    } = action(&mat)
    else {
        panic!("confirm, got {:?}", action(&mat));
    };
    assert_eq!((winner, by, stored_as), (Side::Red, WinBy::Votes, None));
    let (division, key) = mat.session.on_board().unwrap();
    let (red, _) = bracket_of(&mat.session, division.0)
        .bout_entrants(key)
        .unwrap();
    assert_eq!(name, name_of(&mat.session, red));
    mat.cmd(MatCommand::ConfirmResult {
        winner: Side::Red,
        by: WinBy::Votes,
        target: None,
    });
    // The next semifinal is selected: shown with one press.
    assert_eq!(action(&mat), PrimaryAction::ShowOnBoard);

    // A finished division chosen while another has bouts: the next bout is offered.
    mat.cmd(MatCommand::SelectDivision {
        division: DivisionId(1),
        confirmed: false,
    });
    let PrimaryAction::NextBout { division, .. } = action(&mat) else {
        panic!("next bout, got {:?}", action(&mat));
    };
    assert_eq!(division, DivisionId(2));

    // A box that refused the setup is set up by hand first.
    let fake = Fake {
        refuse: Some(DeviceError::BoutInProgress),
        ..Fake::default()
    };
    let mut mat = Mat::open_with(two_divisions(), fake);
    mat.cmd(MatCommand::ShowOnBoard);
    let PrimaryAction::SetUpBox { mode, time } = action(&mat) else {
        panic!("set up the box, got {:?}", action(&mat));
    };
    assert_eq!(mode, champ_bout::Mode::Sparring);
    assert_eq!(time.as_deref(), Some("2:00"));
}

#[test]
fn confirm_says_when_an_earlier_period_decides() {
    let mut mat = Mat::open(two_divisions());
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(idle());
    mat.frame(sparring([0; 4], [0; 4], 100, true));
    // 0:0 with a warning on red: the box shows 0-4-0 and goes to the extra round, while the rules
    // layer gives the regular rounds to blue.
    let mut ends = sparring([0; 4], [0; 4], 0, false);
    ends.red.warnings = 1;
    mat.frame(ends);
    let mut extra = sparring([0; 4], [1, 1, 1, 0], 30, true);
    extra.round_kind = RoundKind::Extra;
    extra.red.warnings = 1;
    mat.frame(extra.clone());
    extra.timer = ClockTime::ZERO;
    extra.flags.main_timer_running = false;
    mat.frame(extra);
    let action = mat.session.operator_view().primary_action;
    let PrimaryAction::ConfirmWinner {
        winner,
        by,
        stored_as,
        ..
    } = action
    else {
        panic!("confirm, got {action:?}");
    };
    assert_eq!(winner, Side::Blue);
    assert_eq!(by, WinBy::ExtraRound);
    assert_eq!(stored_as, Some(WinBy::Votes));
}

#[test]
fn operator_sees_the_bout_and_the_device() {
    let mat = sparring_running();
    let view = mat.session.operator_view();
    assert_eq!(view.device.kind, DeviceKind::Hardware);
    let bout = view.bout.unwrap();
    assert!(bout.on_board);
    assert_eq!(bout.phase, BoutPhase::Running);
    // The mini board is the hall's picture.
    assert_eq!(bout.board, mat.board());
    let rows = &view.divisions;
    assert_eq!(rows.len(), 2);
    assert!(rows[1].on_board && !rows[0].on_board);
    assert_eq!((rows[0].played, rows[0].bouts), (1, 1));
}

#[test]
fn the_finished_bout_stays_on_the_board_until_the_next_is_shown() {
    let mut mat = red_won();
    let before = mat.board();
    assert!(mat.session.operator_view().winner_display.is_none());
    assert!(matches!(
        before,
        BoardView::Sparring {
            winner: None,
            winner_hidden: true,
            ..
        }
    ));
    assert!(matches!(
        mat.session
            .handle(MatCommand::SetWinnerDisplay { visible: true }, at(5_000)),
        Err(champ_mat::MatError::WinnerDisplayUnavailable),
    ));
    mat.cmd(MatCommand::ConfirmResult {
        winner: Side::Red,
        by: WinBy::Votes,
        target: None,
    });
    assert_eq!(mat.session.on_board(), None);
    let board = mat.board();
    let (
        BoardView::Sparring {
            winner,
            winner_hidden,
            red,
            time,
            ..
        },
        BoardView::Sparring {
            red: red_before, ..
        },
    ) = (&board, &before)
    else {
        panic!("the finished bout, got {board:?}");
    };
    assert_eq!(*winner, None);
    assert!(*winner_hidden);
    assert_eq!(red, red_before);
    assert_eq!(time, "0:00");
    assert_eq!(mat.session.operator_view().winner_display, Some(false));
    let result = mat.session.store().load_outbox().unwrap();
    mat.cmd(MatCommand::SetWinnerDisplay { visible: true });
    assert_eq!(mat.session.operator_view().winner_display, Some(true));
    assert!(matches!(
        mat.board(),
        BoardView::Sparring {
            winner: Some(Side::Red),
            winner_hidden: false,
            ..
        }
    ));
    mat.cmd(MatCommand::SetWinnerDisplay { visible: false });
    assert_eq!(mat.session.operator_view().winner_display, Some(false));
    assert_eq!(mat.board(), board);
    mat.cmd(MatCommand::SetWinnerDisplay { visible: true });
    assert_eq!(mat.session.store().load_outbox().unwrap(), result);
    // The operator already has the next bout to show.
    assert_eq!(
        mat.session.operator_view().primary_action,
        PrimaryAction::ShowOnBoard
    );
    mat.cmd(MatCommand::ShowOnBoard);
    let BoardView::Sparring { winner, red, .. } = mat.board() else {
        panic!("the next bout");
    };
    assert_eq!(winner, None);
    assert!(mat.session.operator_view().winner_display.is_none());
    assert_ne!(&red.name, &red_before.name);
}

#[test]
fn an_undone_result_leaves_the_board() {
    let mut mat = red_won();
    mat.cmd(MatCommand::ConfirmResult {
        winner: Side::Red,
        by: WinBy::Votes,
        target: None,
    });
    mat.cmd(MatCommand::SetWinnerDisplay { visible: true });
    mat.cmd(MatCommand::UndoResult {
        confirmed: true,
        scope: None,
        target: None,
    });
    assert_eq!(mat.board_json()["screen"], "waiting");
    assert!(mat.session.operator_view().winner_display.is_none());
}

#[test]
fn reopening_a_confirmed_bout_clears_its_winner_overlay() {
    let mut mat = red_won();
    let (_, key) = mat.session.on_board().unwrap();
    mat.cmd(MatCommand::ConfirmResult {
        winner: Side::Red,
        by: WinBy::Votes,
        target: None,
    });
    mat.cmd(MatCommand::SetWinnerDisplay { visible: true });
    mat.cmd(MatCommand::ReopenBout {
        key,
        confirmed: true,
    });
    assert_eq!(mat.board_json()["screen"], "waiting");
    assert!(mat.session.operator_view().winner_display.is_none());
}

#[test]
fn a_view_after_a_confirm_shows_the_new_result() {
    let mut mat = red_won();
    let (_, key) = mat.session.on_board().unwrap();
    mat.cmd(MatCommand::ConfirmResult {
        winner: Side::Red,
        by: WinBy::Votes,
        target: None,
    });
    let view = mat.session.operator_view();
    let bracket = view.selected_division.unwrap().bracket.unwrap();
    let played = bracket.rounds[0].iter().find(|c| c.key == key).unwrap();
    assert_eq!(played.state, CellState::Played);
    assert_eq!(played.winner, Some(Side::Red));
    let final_cell = &bracket.rounds[1][0];
    assert_eq!(final_cell.red.as_ref(), played.red.as_ref());
    assert_eq!(view.divisions[1].played, 1);
}

#[test]
fn a_store_that_cannot_be_read_keeps_the_last_view() {
    let mut mat = sparring_running();
    let board = mat.board();
    let operator = mat.session.operator_view();
    mat.session.store().fail_reads(true);
    // Commands that write read the store again for the views; both reads fail here.
    let refused = mat.session.handle(
        MatCommand::StartTeamMatch {
            coin_winner: None,
            first_out: None,
            red_absent: 0,
            blue_absent: 0,
            absent_penalty: 5,
        },
        at(5_000),
    );
    assert!(refused.is_err());
    assert!(mat
        .session
        .handle(
            MatCommand::ConfirmResult {
                winner: Side::Red,
                by: WinBy::Votes,
                target: None
            },
            at(5_010),
        )
        .is_err());
    assert_eq!(mat.board(), board);
    let now = mat.session.operator_view();
    assert_eq!(now.divisions, operator.divisions);
    assert_eq!(now.selected_division, operator.selected_division);
    assert_eq!(now.bout, operator.bout);
    // A frame during the failure still reaches the hall.
    mat.frame(sparring([4, 2, 4, 3], [2, 3, 2, 3], 60, true));
    let BoardView::Sparring { red, header, .. } = mat.board() else {
        panic!("still the bout, never the waiting screen");
    };
    assert_eq!(red.cells[0], Some(4));
    assert_eq!(header.category, "Юниоры, 14-15 лет");
    mat.session.store().fail_reads(false);
}

#[test]
fn a_winner_is_no_pause() {
    let mut mat = sparring_running();
    // Three warnings stop the bout with time left: decided, not paused.
    let mut out = sparring([3, 2, 4, 3], [2, 3, 2, 3], 40, false);
    out.red.remarks = 1;
    out.blue.warnings = 3;
    mat.frame(out);
    let board = mat.board();
    let BoardView::Sparring {
        paused,
        winner,
        winner_hidden,
        ..
    } = &board
    else {
        panic!("a sparring board, got {board:?}");
    };
    assert_eq!(*winner, None, "{board:?}");
    assert!(*winner_hidden);
    assert!(!paused);
}

// ---- more of the tournament, invented ----

/// Six entrants with the third place on: two byes in the first round. `decided` bouts are given
/// to red in the order of their numbers.
fn bracket_store(decided: usize) -> Store {
    let mut store = base_store();
    people(&mut store, 900, 6);
    let entrants = ids(900, 6);
    let mut d = division(
        9,
        1,
        Discipline::Sparring(SparringVariant::Standard),
        &entrants,
    );
    d.third_place_match = true;
    let mut b = drawn(&entrants);
    b.set_third_place_match(true).unwrap();
    for _ in 0..decided {
        let Some(key) = b
            .pending_bouts()
            .into_iter()
            .min_by_key(|&k| b.bout(k).unwrap().number)
        else {
            break;
        };
        b.decide(key, champ_core::Side::Red, WinMethod::ManualEntry)
            .unwrap();
    }
    store.save_division(&d, Some(&b), None).unwrap();
    store
}

/// Only the finished division: nothing left to play.
fn finished_only() -> Store {
    let mut store = base_store();
    let standard = Discipline::Sparring(SparringVariant::Standard);
    people(&mut store, 100, 2);
    let first = ids(100, 2);
    let mut done = drawn(&first);
    done.decide(FINAL, champ_core::Side::Red, WinMethod::ManualEntry)
        .unwrap();
    store
        .save_division(&division(1, 1, standard, &first), Some(&done), None)
        .unwrap();
    store
}

fn team_tul_store() -> Store {
    let mut store = team_store();
    let (mut d, b, _) = store.load_division(DivisionId(6)).unwrap();
    d.discipline = Discipline::Tul;
    store.save_division(&d, b.as_ref(), None).unwrap();
    store
}

/// A result saved whose journal lacks its confirmation and cannot be written: the mat opens with
/// the journal behind, and the next bout on the board writes a journal of its own.
fn journal_behind() -> (Mat, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("mat.db");
    let fake = Fake::default();
    let store = two_divisions_in(Store::open(&db).unwrap());
    let mut mat = Mat::open_in(dir, store, fake.clone(), 0);
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(idle());
    mat.frame(sparring([1, 1, 1, 0], [0, 0, 0, 1], 0, false));
    let path = mat.session.journal_path().unwrap().to_path_buf();
    mat.cmd(MatCommand::ConfirmResult {
        winner: Side::Red,
        by: WinBy::Votes,
        target: None,
    });
    let Mat { session, dir, .. } = mat;
    drop(session);
    let mut kept = champ_store::bout_journal::read(&path).unwrap().records;
    kept.pop();
    std::fs::remove_file(&path).unwrap();
    let mut writer = champ_store::bout_journal::JournalWriter::create(&path).unwrap();
    for record in &kept {
        writer.append(record).unwrap();
    }
    drop(writer);
    set_readonly(&path, true);
    let store = Store::open(&db).unwrap();
    let mut mat = Mat::open_in(dir, store, fake, 1_000);
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(idle());
    (mat, path)
}

fn set_readonly(path: &std::path::Path, readonly: bool) {
    let mut permissions = std::fs::metadata(path).unwrap().permissions();
    permissions.set_readonly(readonly);
    std::fs::set_permissions(path, permissions).unwrap();
}

#[test]
fn a_result_behind_its_journal_is_told_apart() {
    let (mat, path) = journal_behind();
    let view = mat.session.operator_view();
    assert_eq!(view.banner, Some(champ_mat::Banner::JournalFailed));
    assert_eq!(view.results_behind, 1);
    assert!(mat.session.journal_writing());
    set_readonly(&path, false);
}

// ---- fixtures ----

fn tul_store(tuls: TulsPerMeeting) -> Store {
    let mut store = base_store();
    people(&mut store, 500, 2);
    let entrants = ids(500, 2);
    let mut d = division(5, 1, Discipline::Tul, &entrants);
    d.tuls_per_meeting = tuls;
    store
        .save_division(&d, Some(&drawn(&entrants)), None)
        .unwrap();
    store
}

fn team(id: i64, name: &str, delegation: i64, members: &[i64]) -> Team {
    Team {
        id: TeamId(id),
        delegation_id: DelegationId(delegation),
        mode: champ_core::Mode::Team,
        name: name.into(),
        sex: Some(Sex::Male),
        age: None,
        qual: None,
        disciplines: BTreeSet::from([Discipline::Sparring(SparringVariant::Standard)]),
        members: members
            .iter()
            .map(|&m| TeamMember {
                entry_id: EntryId(m),
                is_captain: false,
                is_reserve: false,
            })
            .collect(),
        affiliation: Affiliation::default(),
    }
}

fn team_store() -> Store {
    let mut store = base_store();
    people(&mut store, 10, 2);
    store
        .save_teams(&[
            team(1, "Северные ветры", 1, &[11]),
            team(2, "Южные огни", 2, &[12]),
        ])
        .unwrap();
    let entrants = ids(600, 2);
    let mut d = division(
        6,
        1,
        Discipline::Sparring(SparringVariant::Standard),
        &entrants,
    );
    d.mode = champ_core::Mode::Team;
    for (entry, team) in d.entrants.iter_mut().zip([1, 2]) {
        entry.participant = Participant::Team(TeamId(team));
    }
    store
        .save_division(&d, Some(&drawn(&entrants)), None)
        .unwrap();
    store
}

fn traditional_store() -> Store {
    let mut store = base_store();
    people(&mut store, 700, 2);
    let entrants = ids(700, 2);
    let mut d = division(7, 1, Discipline::Traditional, &entrants);
    d.mode = champ_core::Mode::Pair;
    store
        .save_division(&d, Some(&drawn(&entrants)), None)
        .unwrap();
    store
}

fn scored_store() -> Store {
    let mut store = base_store();
    people(&mut store, 800, 4);
    let entrants = ids(800, 4);
    let format = ScoredFormat {
        strikes: 3,
        strike_names: Vec::new(),
    };
    let mut d = division(8, 1, Discipline::PowerMeter, &entrants);
    d.format = DivisionFormat::ScoredList;
    d.scored_format = Some(format.clone());
    let mut list = ScoredList::from_order(format, TiedThird::ShareTwoBronzes, &entrants);
    for (strike, points) in [(1, 120), (2, 135)] {
        list.set_strike(entrants[0], 1, strike, StrikeResult::Points(points))
            .unwrap();
    }
    list.set_strike(entrants[1], 1, 1, StrikeResult::Points(140))
        .unwrap();
    store.save_division(&d, None, Some(&list)).unwrap();
    store
}

/// Every fixture, by its file name: what the UI is built and tested against.
fn fixtures() -> Vec<(&'static str, Value)> {
    let mut out = Vec::new();

    let mat = Mat::open(two_divisions());
    out.push(("board-waiting", mat.board_json()));
    out.push(("operator-selected", mat.operator_json()));

    let mut mat = sparring_running();
    out.push(("board-sparring", mat.board_json()));
    out.push(("operator-running", mat.operator_json()));
    mat.cmd(MatCommand::RuleTimer {
        kind: RuleTimerKind::Medical,
        side: Side::Red,
    });
    mat.frame(doctor_frame());
    out.push(("board-sparring-paused", mat.board_json()));
    out.push(("operator-doctor", mat.operator_json()));

    let mut mat = red_won();
    out.push(("operator-confirm", mat.operator_json()));
    mat.cmd(MatCommand::ConfirmResult {
        winner: Side::Red,
        by: WinBy::Votes,
        target: None,
    });
    mat.cmd(MatCommand::SetWinnerDisplay { visible: true });
    out.push(("board-sparring-winner", mat.board_json()));

    let mut mat = sparring_running();
    mat.fake.set_link(LinkLine::Searching);
    mat.event(DeviceEvent::Link(LinkEvent::Lost));
    out.push(("operator-link-lost", mat.operator_json()));

    let mut mat = sparring_running();
    mat.event(DeviceEvent::Link(LinkEvent::Restarted));
    mat.frame(idle());
    let mut restarted = mat.operator_json();
    // The generation counter is process-wide. Other tests create boards
    // concurrently, so only its shape and nonzero value are stable here.
    let attempt = &mut restarted["panelResume"]["attempt"];
    assert!(attempt.as_u64().is_some_and(|id| id > 0));
    *attempt = Value::from(1);
    out.push(("operator-restarted", restarted));

    let mut store = tul_store(TulsPerMeeting::Two);
    let (mut division, bracket, _) = store.load_division(DivisionId(5)).unwrap();
    let grade = champ_core::Qualification::gup(4);
    division.qual = Some(champ_core::QualRange {
        from: grade,
        to: grade,
    });
    store
        .save_division(&division, bracket.as_ref(), None)
        .unwrap();
    let mut mat = Mat::open(store);
    mat.cmd(MatCommand::ChooseTul {
        pass_no: 1,
        tul: champ_core::TulName("До-Сан".into()),
        selection: champ_core::TulSelection::Manual,
    });
    mat.cmd(MatCommand::ChooseTul {
        pass_no: 2,
        tul: champ_core::TulName("Вон-Хё".into()),
        selection: champ_core::TulSelection::Manual,
    });
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(tul_board(1, [100; 5], [100; 5]));
    mat.frame(tul_board(1, [97, 98, 96, 99, 95], [99, 99, 98, 97, 96]));
    out.push(("board-tul", mat.board_json()));
    mat.frame(tul_board(2, [96, 97, 98, 95, 99], [98, 98, 97, 99, 97]));
    mat.frame(tul_board(
        3,
        [193, 195, 194, 194, 0],
        [197, 197, 195, 196, 0],
    ));
    out.push(("operator-tul", mat.operator_json()));
    mat.cmd(MatCommand::ConfirmResult {
        winner: Side::Blue,
        by: WinBy::Votes,
        target: None,
    });
    mat.cmd(MatCommand::SetWinnerDisplay { visible: true });
    out.push(("board-tul-result", mat.board_json()));

    let mut mat = Mat::open(team_store());
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(team_fight(5, [0; 4], [0; 4], (0, 0)));
    mat.frame(team_fight(1, [3, 2, 2, 1], [1, 2, 1, 1], (0, 0)));
    mat.frame(team_fight(2, [1, 2, 0, 3], [2, 2, 2, 2], (3, 0)));
    let mut third = team_fight(3, [1, 0, 0, 0], [0, 1, 0, 0], (4, 2));
    third.flags.main_timer_running = true;
    mat.frame(third);
    out.push(("board-team-sparring", mat.board_json()));
    let roster = mat.session.operator_view().team_match.unwrap();
    mat.cmd(MatCommand::TeamBoutFighters {
        fight: 1,
        red: roster.red_roster[0].id,
        blue: roster.blue_roster[0].id,
    });
    out.push(("operator-team", mat.operator_json()));

    let mut mat = Mat::open(traditional_store());
    mat.cmd(MatCommand::ShowOnBoard);
    let mut start = BoutState::blank(champ_bout::Mode::TraditionalSparring);
    start.red.points = [100; 5];
    start.blue.points = [100; 5];
    mat.frame(start.clone());
    let mut running = start;
    running.timer = ClockTime {
        minutes: 0,
        seconds: 64,
    };
    running.red.points = [95, 96, 94, 97, 95];
    running.flags.main_timer_running = true;
    mat.frame(running);
    out.push(("board-traditional", mat.board_json()));

    let mut mat = Mat::open(scored_store());
    mat.cmd(MatCommand::SelectDivision {
        division: DivisionId(8),
        confirmed: false,
    });
    mat.cmd(MatCommand::ShowLeaders {
        division: DivisionId(8),
    });
    out.push(("board-leaders", mat.board_json()));
    out.push(("operator-scored", mat.operator_json()));

    // ---- banners and hints ----

    let mut mat = Mat::open(two_divisions());
    // A file where the division's journal folder goes: the journal cannot be made.
    std::fs::write(mat.dir.path().join("2"), b"not a folder").unwrap();
    mat.cmd(MatCommand::ShowOnBoard);
    out.push(("operator-journal-failed", mat.operator_json()));

    let (mat, path) = journal_behind();
    out.push(("operator-journal-behind", mat.operator_json()));
    set_readonly(&path, false);

    let fake = Fake {
        refuse: Some(DeviceError::BoutInProgress),
        ..Fake::default()
    };
    let mut mat = Mat::open_with(two_divisions(), fake);
    mat.cmd(MatCommand::ShowOnBoard);
    out.push(("operator-setup-refused", mat.operator_json()));

    let mut mat = Mat::open(two_divisions());
    mat.cmd(MatCommand::ShowOnBoard);
    // The idle box set to 1:30 rounds.
    let mut other_time = idle();
    other_time.timer = ClockTime::from_seconds(90);
    mat.frame(other_time);
    out.push(("operator-set-up-the-box", mat.operator_json()));

    // ---- primary actions and divisions ----

    let mut mat = Mat::open(two_divisions());
    mat.cmd(MatCommand::SelectDivision {
        division: DivisionId(1),
        confirmed: false,
    });
    out.push(("operator-next-bout", mat.operator_json()));

    let mat = Mat::open(finished_only());
    out.push(("operator-no-ready-bouts", mat.operator_json()));
    out.push(("board-waiting-empty", mat.board_json()));

    // ---- device lines ----

    for (name, link) in [
        (
            "operator-device-silent",
            LinkLine::PortOpenSilent {
                port: "COM3".into(),
            },
        ),
        ("operator-device-no-driver", LinkLine::DriverMissing),
        ("operator-device-none", LinkLine::Searching),
    ] {
        let mat = Mat::open(two_divisions());
        mat.fake.set_link(link);
        out.push((name, mat.operator_json()));
    }
    for (name, choice) in [
        ("operator-device-manual", champ_mat::DeviceChoice::Manual),
        (
            "operator-device-emulator",
            champ_mat::DeviceChoice::Emulator,
        ),
    ] {
        let mut mat = Mat::open(two_divisions());
        mat.cmd(MatCommand::SwitchDevice(choice));
        out.push((name, mat.operator_json()));
    }

    // ---- brackets ----

    let mat = Mat::open(bracket_store(2));
    out.push(("operator-bracket", mat.operator_json()));
    let mut mat = Mat::open(bracket_store(usize::MAX));
    mat.cmd(MatCommand::SelectDivision {
        division: DivisionId(9),
        confirmed: false,
    });
    out.push(("operator-bracket-finished", mat.operator_json()));

    // ---- phases and boards ----

    let mut mat = Mat::open(two_divisions());
    mat.frame(sparring([3, 2, 2, 1], [0, 1, 0, 0], 0, false));
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(sparring([3, 2, 2, 1], [0, 1, 0, 0], 0, false));
    out.push(("operator-stale-board", mat.operator_json()));
    out.push(("board-stale", mat.board_json()));

    let mut mat = sparring_running();
    let mut rest = sparring([5, 4, 6, 3], [4, 3, 4, 5], 45, true);
    rest.flags.in_break = true;
    mat.frame(rest);
    out.push(("board-sparring-break", mat.board_json()));
    out.push(("operator-break", mat.operator_json()));

    let mut mat = sparring_running();
    let mut wait = sparring([3, 3, 3, 3], [3, 3, 3, 3], 0, false);
    wait.round = 1;
    wait.flags.extra_timer_running = true;
    mat.frame(wait);
    out.push(("board-sparring-tied-wait", mat.board_json()));
    out.push(("operator-tied-wait", mat.operator_json()));
    let mut extra = sparring([1, 0, 0, 0], [0, 0, 0, 0], 41, true);
    extra.round = 2;
    extra.round_kind = RoundKind::Extra;
    mat.frame(extra);
    out.push(("board-sparring-extra", mat.board_json()));

    let mut mat = red_won();
    mat.cmd(MatCommand::ConfirmResult {
        winner: Side::Red,
        by: WinBy::Votes,
        target: None,
    });
    out.push(("board-sparring-confirmed", mat.board_json()));
    out.push(("operator-after-confirm", mat.operator_json()));

    let mut mat = Mat::open(tul_store(TulsPerMeeting::One));
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(tul_board(1, [100; 5], [100; 5]));
    // The same cards for both: a tie, and a tie-break tul is due.
    mat.frame(tul_board(1, [97, 98, 96, 99, 95], [97, 98, 96, 99, 95]));
    mat.frame(tul_board(3, [97, 98, 96, 99, 0], [97, 98, 96, 99, 0]));
    out.push(("operator-tul-tied", mat.operator_json()));
    let mut again = tul_board(1, [96, 98, 97, 97, 96], [100; 5]);
    again.round = 2;
    mat.frame(again);
    out.push(("board-tul-tie-break", mat.board_json()));

    let mut mat = Mat::open(team_tul_store());
    mat.cmd(MatCommand::ShowOnBoard);
    let team_tul = |seconds: u8, red: [u8; 5], blue: [u8; 5]| {
        let mut s = tul_board(seconds, red, blue);
        s.mode = champ_bout::Mode::TeamTul;
        s
    };
    mat.frame(team_tul(1, [100; 5], [100; 5]));
    mat.frame(team_tul(1, [95, 96, 97, 94, 96], [97, 97, 98, 96, 95]));
    out.push(("board-team-tul", mat.board_json()));

    let mut mat = Mat::open(traditional_store());
    mat.cmd(MatCommand::ShowOnBoard);
    let trad = |seconds: u8, red: [u8; 5], blue: [u8; 5], running: bool| {
        let mut s = BoutState::blank(champ_bout::Mode::TraditionalSparring);
        s.timer = ClockTime {
            minutes: 0,
            seconds,
        };
        s.red.points = red;
        s.blue.points = blue;
        s.flags.main_timer_running = running;
        s
    };
    mat.frame(trad(0, [100; 5], [100; 5], false));
    mat.frame(trad(64, [95, 96, 94, 97, 95], [100; 5], true));
    mat.frame(trad(66, [95, 96, 94, 97, 95], [100; 5], false));
    mat.frame(trad(40, [95, 96, 94, 97, 95], [98, 97, 99, 96, 97], true));
    // Blue past 0:75: out of time, its score zeroed.
    mat.frame(trad(76, [95, 96, 94, 97, 95], [0; 5], false));
    out.push(("board-traditional-ended", mat.board_json()));
    out.push(("operator-traditional-ended", mat.operator_json()));

    let mat = Mat::open(bracket_store(0));
    out.push((
        "print/call-sheet",
        serde_json::to_value(mat.session.call_sheet()).unwrap(),
    ));
    let mut mat = Mat::open(bracket_store(0));
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(idle());
    mat.frame(sparring([3, 3, 3, 3], [0; 4], 0, false));
    mat.cmd(MatCommand::ConfirmResult {
        winner: Side::Red,
        by: WinBy::Votes,
        target: None,
    });
    out.push((
        "print/call-sheet-advanced",
        serde_json::to_value(mat.session.call_sheet()).unwrap(),
    ));
    for (name, n) in [
        ("print/bracket-16", 16),
        ("print/bracket-32", 32),
        ("print/bracket-64", 64),
    ] {
        let mat = Mat::open(sized_store(n));
        out.push((name, mat.operator_json()["selectedDivision"].clone()));
    }
    let (mat, key) = protocol_bout();
    let protocol = |mat: &Mat| {
        serde_json::to_value(mat.session.bout_protocol(DivisionId(2), key).unwrap()).unwrap()
    };
    out.push(("print/protocol", protocol(&mat)));
    damage_journal(&mat);
    out.push(("print/protocol-damaged", protocol(&mat)));
    let mat = Mat::open(two_divisions());
    out.push((
        "print/protocol-missing",
        serde_json::to_value(mat.session.bout_protocol(DivisionId(1), FINAL).unwrap()).unwrap(),
    ));

    out
}

const NAMES16: [&str; 16] = [
    "Выдумкин Арсений",
    "Примеров Глеб",
    "Сочинёнов Тимур",
    "Небывалов Илья",
    "Задумкина Вера",
    "Образцова Нина",
    "Придумова Лада",
    "Тестова Ада",
    "Мнимов Родион",
    "Кажущийся Пётр",
    "Условный Савва",
    "Гипотезов Лев",
    "Допустимова Алла",
    "Предположенко Яна",
    "Воображаев Семён-Иван",
    "Гипотетичная Ирина",
];
/// One division of `n` entrants, none played: a whole bracket. The first sixteen have the names
/// above, the rest invented ones.
fn sized_store(n: usize) -> Store {
    let mut store = base_store();
    let mut entries = Vec::new();
    for i in 0..n {
        let name = NAMES16
            .get(i)
            .map_or_else(|| format!("Условников{} Артём", i + 1), |n| (*n).to_owned());
        let id = 1_000 + i64::try_from(i).unwrap() + 1;
        entries.push(entry(
            id,
            &name,
            1 + i64::try_from(i % REGIONS.len()).unwrap(),
        ));
    }
    store.save_entries(&entries).unwrap();
    let entrants = ids(1_000, i64::try_from(n).unwrap());
    store
        .save_division(
            &division(
                10,
                1,
                Discipline::Sparring(SparringVariant::Standard),
                &entrants,
            ),
            Some(&drawn(&entrants)),
            None,
        )
        .unwrap();
    store
}

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/ui/src/fixtures")
}

#[test]
fn view_json_matches_fixtures() {
    let dir = fixture_dir();
    let update = std::env::var_os("UPDATE_FIXTURES").is_some_and(|v| v == "1");
    if update {
        std::fs::create_dir_all(&dir).unwrap();
    }
    for (name, value) in fixtures() {
        if name.starts_with("board-") {
            let text = lower(&value);
            for word in ["doctor", "medical", "equipment", "number"] {
                assert!(!text.contains(word), "{word} in {name}");
            }
        }
        let path = dir.join(format!("{name}.json"));
        let fresh = serde_json::to_string_pretty(&value).unwrap() + "\n";
        if update {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, fresh).unwrap();
            continue;
        }
        let stored = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: {e}; write it with UPDATE_FIXTURES=1", path.display()))
            .replace("\r\n", "\n");
        if stored != fresh {
            let line = stored
                .lines()
                .zip(fresh.lines())
                .position(|(a, b)| a != b)
                .unwrap_or_else(|| stored.lines().count().min(fresh.lines().count()));
            panic!(
                "{name} differs from line {}: run with UPDATE_FIXTURES=1 and read the diff",
                line + 1
            );
        }
    }
}

// ---- printing: the call sheet and the protocol of a bout ----

use champ_mat::views::{CallSheetView, ProtocolChange, ProtocolPeriod, ProtocolStatus, SourceKind};

fn numbers(sheet: &CallSheetView) -> Vec<Option<u32>> {
    sheet
        .categories
        .iter()
        .flat_map(|c| c.pairs.iter().map(|p| p.number))
        .collect()
}

#[test]
fn call_sheet_lists_next_pairs_in_order() {
    let mat = Mat::open(bracket_store(0));
    let sheet = mat.session.call_sheet();
    assert_eq!(sheet.tournament, "Кубок Вымышленного края");
    assert_eq!(sheet.mat, Some(3));
    assert_eq!(sheet.categories.len(), 1);
    assert_eq!(sheet.more, 0);
    let pairs = &sheet.categories[0].pairs;
    // The numbered bouts first, by number; then the semifinals, the third place and the final,
    // whose pairs are not complete. The byes are no bouts.
    assert_eq!(
        numbers(&sheet),
        [Some(1), Some(2), None, None, None, None],
        "{pairs:?}"
    );
    let keys: Vec<BoutKey> = pairs.iter().map(|p| p.key).collect();
    assert_eq!(
        keys,
        [
            BoutKey::Main { round: 3, pair: 0 },
            BoutKey::Main { round: 3, pair: 2 },
            BoutKey::Main { round: 2, pair: 0 },
            BoutKey::Main { round: 2, pair: 1 },
            BoutKey::ThirdPlace,
            FINAL,
        ]
    );
    // Red is the upper entrant, and the first pair is complete.
    let view = mat.session.operator_view();
    let bracket = view.selected_division.unwrap().bracket.unwrap();
    let cell = bracket
        .rounds
        .iter()
        .flatten()
        .find(|c| c.key == pairs[0].key)
        .unwrap();
    assert_eq!(pairs[0].red.entrant, cell.red);
    assert_eq!(pairs[0].blue.entrant, cell.blue);
    assert!(pairs[0].red.entrant.is_some() && pairs[0].blue.entrant.is_some());
    // The first pair is the selected one, not yet on the board.
    assert!(pairs.iter().all(|p| !p.on_board));
    // A semifinal waits for the winner of bout 1; its other place came by a bye.
    assert_eq!(pairs[2].red.entrant, None);
    assert_eq!(
        pairs[2].red.source.map(|s| (s.from, s.number)),
        Some((SourceKind::Winner, 1))
    );
    assert!(pairs[2].blue.entrant.is_some() && pairs[2].blue.source.is_none());
    // The names that may come from bout 1 are its two fighters, red first; none where the feeder
    // is not a complete pair yet.
    let names = |slot: &champ_mat::views::CallSlot| -> Vec<String> {
        slot.candidates.iter().map(|c| c.name.clone()).collect()
    };
    assert_eq!(
        names(&pairs[2].red),
        [
            pairs[0].red.entrant.clone().unwrap().name,
            pairs[0].blue.entrant.clone().unwrap().name
        ]
    );
    assert!(names(&pairs[0].red).is_empty() && names(&pairs[2].blue).is_empty());
    assert!(
        names(&pairs[4].red).is_empty(),
        "the third place waits for semifinals not yet pairs"
    );
}

#[test]
fn call_sheet_stops_at_its_limit_and_counts_the_rest() {
    let mat = Mat::open(bracket_store(0));
    let sheet = mat.session.call_sheet_first(Some(2));
    assert_eq!(numbers(&sheet), [Some(1), Some(2)]);
    assert_eq!(sheet.more, 4);
    let sheet = mat.session.call_sheet_first(Some(100));
    assert_eq!(sheet.more, 0);
    assert_eq!(sheet, mat.session.call_sheet());
}

#[test]
fn call_sheet_marks_winners_and_who_advanced() {
    let mut mat = Mat::open(bracket_store(0));
    // Bout 1 on the board, won by red: it leaves the sheet, and its winner stands in the semifinal
    // with the bout he came from.
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(idle());
    mat.frame(sparring([3, 3, 3, 3], [0, 0, 0, 0], 0, false));
    let on_board = mat.session.call_sheet();
    assert!(on_board.categories[0].pairs[0].on_board);
    mat.cmd(MatCommand::ConfirmResult {
        winner: Side::Red,
        by: WinBy::Votes,
        target: None,
    });
    let sheet = mat.session.call_sheet();
    let pairs = &sheet.categories[0].pairs;
    assert_eq!(
        numbers(&sheet),
        [Some(2), Some(3), None, None, None],
        "bout 1 is played; the semifinal's pair is complete and numbered"
    );
    let semifinal = &pairs[1];
    assert_eq!(semifinal.key, BoutKey::Main { round: 2, pair: 0 });
    let winner = semifinal.red.entrant.as_ref().expect("the winner advanced");
    assert_eq!(winner.name, "Небывалов Илья", "red of bout 1 won it");
    assert_eq!(
        semifinal.red.source.map(|s| (s.from, s.number)),
        Some((SourceKind::Winner, 1))
    );
    // The other semifinal still waits for bout 2.
    assert_eq!(pairs[2].red.entrant, None);
    assert_eq!(
        pairs[2].red.source.map(|s| (s.from, s.number)),
        Some((SourceKind::Winner, 2))
    );
    // The third place waits for the losers of the semifinals, the final for their winners.
    assert_eq!(
        pairs[3].red.source.map(|s| (s.from, s.number)),
        Some((SourceKind::Loser, 3))
    );
    assert_eq!(
        pairs[4].blue.source.map(|s| (s.from, s.number)),
        None,
        "the other semifinal has no number yet"
    );
}

#[test]
fn a_finished_division_is_not_on_the_sheet() {
    let mat = Mat::open(finished_only());
    let sheet = mat.session.call_sheet();
    assert!(sheet.categories.is_empty());
    assert_eq!(sheet.more, 0);
}

/// Bout of division 2 played: red leads by judge 1, then blue gets two from judge 2, and red wins.
fn protocol_bout() -> (Mat, BoutKey) {
    play_protocol_bout(Mat::open(two_divisions()))
}

fn play_protocol_bout(mut mat: Mat) -> (Mat, BoutKey) {
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(idle());
    mat.frame(sparring([0; 4], [0; 4], 119, true));
    mat.frame(sparring([3, 0, 0, 0], [0; 4], 110, true));
    mat.frame(sparring([3, 0, 0, 0], [0, 2, 0, 0], 105, true));
    // A tick with no score in it: no line.
    mat.frame(sparring([3, 0, 0, 0], [0, 2, 0, 0], 100, true));
    mat.frame(sparring([3, 3, 3, 3], [0, 2, 0, 0], 0, false));
    let (_, key) = mat.session.on_board().unwrap();
    mat.cmd(MatCommand::ConfirmResult {
        winner: Side::Red,
        by: WinBy::Votes,
        target: None,
    });
    (mat, key)
}

#[test]
fn protocol_shows_who_when_how_much() {
    let (mat, key) = protocol_bout();
    let protocol = mat.session.bout_protocol(DivisionId(2), key).unwrap();
    assert_eq!(protocol.status, ProtocolStatus::Whole);
    assert_eq!(protocol.number, 1);
    assert!(protocol.red.is_some() && protocol.blue.is_some());
    let points: Vec<_> = protocol
        .lines
        .iter()
        .filter_map(|l| match l.change {
            ProtocolChange::Points {
                side,
                judge,
                from,
                to,
            } => Some((
                side,
                judge,
                from,
                to,
                l.time.clone(),
                l.red_total,
                l.blue_total,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        points[..2],
        [
            (Side::Red, 1, 0, 3, Some("1:50".to_owned()), 3, 0),
            (Side::Blue, 2, 0, 2, Some("1:45".to_owned()), 3, 2),
        ],
        "{points:?}"
    );
    // The last frame: judges 2 to 4 give red three each.
    assert_eq!(points.len(), 5, "{points:?}");
    // When: the moments of the records, in the order of the journal.
    let times: Vec<i64> = protocol.lines.iter().map(|l| l.at).collect();
    assert!(times.windows(2).all(|w| w[0] <= w[1]), "{times:?}");
    assert!(times[0] >= T0);
    assert!(protocol
        .lines
        .iter()
        .all(|l| matches!(l.period, ProtocolPeriod::Round { round: 1 | 2, .. })));
    // The operator's word, next to the rules layer's.
    let outcome = protocol.outcome.expect("the confirmed winner");
    assert_eq!(outcome.winner, Side::Red);
    assert_eq!(outcome.by, WinBy::Votes);
    assert_eq!(Some(outcome.name), protocol.red.map(|p| p.name));
    assert_eq!(protocol.rules_winner, Some(Side::Red));
}

/// The only journal file of division 2.
fn journal_file(mat: &Mat) -> PathBuf {
    std::fs::read_dir(mat.dir.path().join("2"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "jnl"))
        .unwrap()
}

#[test]
fn protocol_keeps_the_original_journal_in_the_archive_after_a_protest_ruling() {
    use champ_bout::UnixMillis;
    use champ_core::{Date, Protest, ProtestDecision, ProtestId, TimeOfDay, Timestamp};

    for decision in [
        ProtestDecision::RepeatBout,
        ProtestDecision::AwardWinToLoser,
    ] {
        let database = tempfile::tempdir().unwrap();
        let path = database.path().join("protest.champ");
        let store = two_divisions_in(Store::open(&path).unwrap());
        let (mut mat, key) = play_protocol_bout(Mat::open(store));
        let original = journal_file(&mat);
        assert!(mat.session.operator_view().can_undo);

        let division = DivisionId(2);
        let timestamp = Timestamp {
            date: Date::new(2025, 11, 5).unwrap(),
            time: TimeOfDay::new(12, 0).unwrap(),
        };
        let mut secretary = Store::open(&path).unwrap();
        let id = secretary
            .file_secretary_protest(
                Protest {
                    id: ProtestId(0),
                    division_id: division,
                    bout: Some(key),
                    match_ended_at: None,
                    filed_at: timestamp,
                    region_or_club: "Club".into(),
                    coach_name: "Coach".into(),
                    athletes: Vec::new(),
                    category_number: "10301".into(),
                    discipline_text: "Sparring".into(),
                    dojang: "3".into(),
                    chair_name: String::new(),
                    content: "Review of the score".into(),
                    coach_signed: false,
                    fee_paid: false,
                    ruling: None,
                },
                T0 + 1_000,
            )
            .unwrap();
        secretary
            .rule_secretary_protest(
                id,
                decision.clone(),
                "Commission".into(),
                timestamp,
                UnixMillis(T0 + 2_000),
                "The commission reviewed this bout",
            )
            .unwrap();

        mat.cmd(MatCommand::Refresh);
        assert!(!mat.session.operator_view().can_undo);
        let result = mat.session.bout_protocol(division, key).unwrap();
        assert_eq!(result.status, ProtocolStatus::Missing);
        assert!(result.lines.is_empty());
        if decision == ProtestDecision::RepeatBout {
            assert!(result.outcome.is_none());
        } else {
            let outcome = result.outcome.unwrap();
            assert_eq!(outcome.winner, Side::Blue);
            assert_eq!(outcome.by, WinBy::ProtestDecision);
        }
        let reopened = Mat::open_in(mat.dir, Store::open(&path).unwrap(), Fake::default(), 3_000);
        assert!(!reopened.session.operator_view().can_undo);
        assert!(original.is_file());
    }
}

/// A flipped byte inside the fourth record of the bout's journal in division 2, with more records
/// after it.
fn damage_journal(mat: &Mat) {
    let file = journal_file(mat);
    let mut bytes = std::fs::read(&file).unwrap();
    let mut at = 8;
    for _ in 0..3 {
        at += 8 + u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    }
    bytes[at + 8 + 5] ^= 0xFF;
    std::fs::write(&file, bytes).unwrap();
}

#[test]
fn protocol_of_a_damaged_journal_says_so() {
    let (mat, key) = protocol_bout();
    damage_journal(&mat);
    let protocol = mat.session.bout_protocol(DivisionId(2), key).unwrap();
    assert_eq!(protocol.status, ProtocolStatus::Damaged { records: 3 });
    // What stands before the damage is there; the confirmation behind it is not.
    assert!(protocol.mode.is_some());
    assert!(protocol.outcome.is_none());
    let whole = protocol_bout()
        .0
        .session
        .bout_protocol(DivisionId(2), key)
        .unwrap();
    assert!(protocol.lines.len() < whole.lines.len());
    assert_eq!(protocol.lines, whole.lines[..protocol.lines.len()]);
}

#[test]
fn protocol_prefers_the_standing_results_file_to_a_newer_cancelled_journal() {
    use champ_bout::{OperatorAction, UnixMillis};
    use champ_store::bout_journal::{self, JournalWriter};

    let (mat, key) = protocol_bout();
    let division = DivisionId(2);
    let original = journal_file(&mat);
    let newer = original.with_file_name(format!("bout-00001-{}.jnl", T0 + 30_000));
    std::fs::copy(&original, &newer).unwrap();
    let mut cancelled = Journal::replay(bout_journal::read(&newer).unwrap().records).unwrap();
    let cancel =
        cancelled.record_operator(UnixMillis(T0 + 31_000), OperatorAction::ResultCancelled);
    JournalWriter::open_append(&newer)
        .unwrap()
        .append(cancel)
        .unwrap();

    let result = mat.session.bout_protocol(division, key).unwrap();
    assert_eq!(result.status, ProtocolStatus::Whole);
    assert_eq!(result.outcome.unwrap().winner, Side::Red);

    std::fs::remove_file(&original).unwrap();
    let result = mat.session.bout_protocol(division, key).unwrap();
    assert_eq!(result.status, ProtocolStatus::Missing);
    assert!(result.outcome.is_none());
    assert!(newer.is_file());
}

#[test]
fn protocol_of_a_journal_that_cannot_be_read_is_not_a_missing_one() {
    let (mat, key) = protocol_bout();
    // A folder where the file was: it is there, and reading it fails.
    let file = journal_file(&mat);
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    let protocol = mat.session.bout_protocol(DivisionId(2), key).unwrap();
    assert_eq!(protocol.status, ProtocolStatus::Unreadable);
    assert!(protocol.lines.is_empty());
    // A file that is gone is another thing.
    std::fs::remove_dir(&file).unwrap();
    let protocol = mat.session.bout_protocol(DivisionId(2), key).unwrap();
    assert_eq!(protocol.status, ProtocolStatus::Missing);
}

#[test]
fn protocol_of_a_bout_with_no_journal_says_so() {
    let mat = Mat::open(two_divisions());
    let protocol = mat.session.bout_protocol(DivisionId(1), FINAL).unwrap();
    assert_eq!(protocol.status, ProtocolStatus::Missing);
    assert!(protocol.lines.is_empty() && protocol.outcome.is_none());
    // The pair is still named, from the bracket.
    assert!(protocol.red.is_some() && protocol.blue.is_some());
    assert!(mat.session.bout_protocol(DivisionId(77), FINAL).is_err());
}

#[test]
fn the_protocol_of_the_bout_on_the_board_is_read_from_memory() {
    let mut mat = Mat::open(two_divisions());
    mat.cmd(MatCommand::ShowOnBoard);
    mat.frame(idle());
    mat.frame(sparring([2, 0, 0, 0], [0; 4], 100, true));
    let (division, key) = mat.session.on_board().unwrap();
    let protocol = mat.session.bout_protocol(division, key).unwrap();
    assert_eq!(protocol.status, ProtocolStatus::Whole);
    assert!(protocol.outcome.is_none());
    assert!(protocol.lines.iter().any(|l| matches!(
        l.change,
        ProtocolChange::Points {
            side: Side::Red,
            judge: 1,
            from: 0,
            to: 2,
            ..
        }
    )));
}
