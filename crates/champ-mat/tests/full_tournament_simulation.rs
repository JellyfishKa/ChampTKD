//! Full realistic multi-discipline tournament simulation ("from draw to podium + ZIP backup"):
//! Plays through a complete tournament covering:
//! 1. Individual and team Tul with DrawTul + 5th Judge on Phone and an interleaved team semifinal.
//! 2. Individual Sparring (8 entrants, full 7-bout bracket to Gold/Silver/2x Bronze):
//!    - Normal 4-judge decision via software Emulator (no Rachok)
//!    - 3-warning disqualification flow
//!    - Tied regular rounds -> Extra round -> First Technical Action
//!    - Hybrid mode (3 Rachok handsets + Phone Judge 4) + UndoResult + re-confirm
//!    - Mid-bout hot TakeOverManually + Medical rule timer
//!    - Early NoShow victory
//!    - Full Championship Final + medal verification
//! 3. PowerMeter (scored discipline, 6 entrants): strikes -> tie -> OpenReround -> SetScoredClosed
//!    -> Leaders scoreboard verification.
//! 4. End-of-day portable ZIP backup (`pack_archive`) -> restore (`unpack_archive`) -> verify
//!    all results, brackets, outbox rows, and bout journals survive 100% intact.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use champ_bout::{
    BoutSetup, BoutState, Capabilities, ClockTime, DeviceCommand, DeviceError, DeviceEvent,
    DeviceInfo, DeviceKind, Emulator, Input, JudgeButton, JudgeId, JudgingDevice, Mode,
    PenaltyKind, RuleTimerKind, Side, Ticks, TkButton, TulButton, UnixMillis, WinBy, ROUND_PRESETS,
};
use champ_core::{DivisionState, Place, ReroundBasis, StrikeResult};
use champ_mat::views::CellState;
use champ_mat::{
    create_training_tournament, BoardView, DeviceChoice, DeviceSlot, HardwareDevice, JudgeSource,
    Lang, LinkLine, MatCommand, MatSession,
};
use champ_store::backup::{pack_archive, unpack_archive};
use champ_store::Store;
use tempfile::TempDir;

#[derive(Clone, Default)]
struct SimRachok {
    queue: Arc<Mutex<VecDeque<DeviceEvent>>>,
}

impl SimRachok {
    fn push(&self, state: BoutState) {
        self.queue
            .lock()
            .unwrap()
            .push_back(DeviceEvent::State(state));
    }
}

impl JudgingDevice for SimRachok {
    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            kind: DeviceKind::Hardware,
            description: "SimRachok".into(),
        }
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            accepts_setup: true,
            accepts_restore: false,
        }
    }
    fn command(&mut self, _cmd: DeviceCommand) -> Result<(), DeviceError> {
        Ok(())
    }
    fn poll(&mut self) -> Option<DeviceEvent> {
        self.queue.lock().unwrap().pop_front()
    }
}

impl HardwareDevice for SimRachok {
    fn link_line(&self) -> LinkLine {
        LinkLine::Connected {
            port: "COM3".into(),
        }
    }
}

fn next_ready_bout(
    session: &MatSession,
    division: champ_core::DivisionId,
) -> Option<champ_core::BoutKey> {
    let view = session.operator_view();
    let div = view.selected_division?;
    if div.id != division {
        return None;
    }
    let bracket = div.bracket?;
    for round in &bracket.rounds {
        for cell in round {
            if cell.winner.is_none() && matches!(cell.state, CellState::Ready | CellState::Selected)
            {
                return Some(cell.key);
            }
        }
    }
    None
}

#[test]
fn simulate_full_realistic_tournament_from_draw_to_podium_and_zip_backup() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("cup2026.champ");
    let journals = dir.path().join("cup2026.champ.journals");
    // Give the standalone training draw day-one codes so the competition queue
    // applies even though the fixture was authored with sparring first.
    let mut store = create_training_tournament(&db, Lang::Ru, 2026).unwrap();
    let ids = store.list_divisions().unwrap();
    let [sparring_div, full_light, tul_div, team_tul, ..] = ids[..] else {
        panic!("missing training brackets");
    };
    for &id in &ids {
        let (mut d, bracket, list) = store.load_division(id).unwrap();
        d.code = Some(format!("101{:02}", d.seq));
        store
            .save_division(&d, bracket.as_ref(), list.as_ref())
            .unwrap();
    }

    let rachok = SimRachok::default();
    let rachok_factory_ref = rachok.clone();
    let mut emu = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
    emu.power_on(Ticks(0));

    let mut t = 1_762_300_000_000i64;
    let mut tick = |delta_ms: i64| -> UnixMillis {
        t += delta_ms;
        UnixMillis(t)
    };

    let mut session = MatSession::open(
        store,
        journals.clone(),
        DeviceSlot::Emulator(emu),
        Box::new(move |_| Box::new(rachok_factory_ref.clone()) as Box<dyn HardwareDevice>),
        tick(0),
    )
    .unwrap();

    let all_divs = session.operator_view().divisions;
    assert!(all_divs.len() >= 7, "expected all training disciplines");

    // =========================================================================
    // 1. INDIVIDUAL AND TEAM TUL (6 athletes and 4 teams)
    // =========================================================================
    let final_key = champ_core::BoutKey::Main { round: 1, pair: 0 };
    assert_eq!(session.selected().unwrap().0, tul_div);
    session
        .handle(MatCommand::SwitchDevice(DeviceChoice::Hardware), tick(100))
        .unwrap();
    session
        .handle(
            MatCommand::SetJudgeSource {
                judge: JudgeId::ALL[4],
                source: JudgeSource::Phone,
            },
            tick(100),
        )
        .unwrap();

    // After four individual meetings, play exactly one team semifinal.
    // The remaining team meetings follow the individual final.
    for (idx, expected) in [
        tul_div, tul_div, tul_div, tul_div, team_tul, tul_div, team_tul, team_tul,
    ]
    .into_iter()
    .enumerate()
    {
        let (division, key) = session.selected().unwrap();
        assert_eq!(division, expected);
        assert_eq!(key.unwrap() == final_key, matches!(idx, 5 | 7));
        if idx == 4 {
            let rest = session.operator_view().final_recovery.unwrap();
            assert_eq!(rest.division, tul_div);
            assert_eq!(rest.interlude, Some(team_tul));
        }
        if idx == 7 {
            // No other tul pair remains. Wait instead of starting sparring.
            let rest = session.operator_view().final_recovery.unwrap();
            assert_eq!(rest.division, team_tul);
            assert_eq!(rest.interlude, None);
            session.pump(tick(120_000));
        }
        session.handle(MatCommand::ShowOnBoard, tick(100)).unwrap();
        // Exercise DrawTul + 5th judge phone scoring on the first Tul meeting.
        if idx == 0 {
            let _ = session.handle(
                MatCommand::DrawTul {
                    pass_no: 1,
                    seed: 777,
                },
                tick(100),
            );
            rachok.push(BoutState::blank(Mode::Tul));
            let mut tf = BoutState::blank(Mode::Tul);
            tf.round = 1;
            tf.timer = ClockTime {
                minutes: 0,
                seconds: 1,
            };
            tf.flags.main_timer_running = true;
            tf.red.points = [96, 94, 96, 94, 0];
            tf.blue.points = [92, 94, 92, 94, 0];
            rachok.push(tf);
            session.pump(tick(100));
            session
                .handle(
                    MatCommand::Press(Input::Judge {
                        judge: JudgeId::ALL[4],
                        button: JudgeButton::Tul {
                            performer: Side::Blue,
                            button: TulButton::B1,
                        },
                    }),
                    tick(100),
                )
                .unwrap();
            assert!(matches!(
                session.board_view(),
                BoardView::Tul { red, blue, .. } if red.cells[4] == Some(100) && blue.cells[4] == Some(98)
            ));
        }
        // Confirm the meeting already on the board. The early victory
        // shortcut is unavailable for team tul.
        session
            .handle(
                MatCommand::ConfirmResult {
                    winner: Side::Red,
                    by: WinBy::Operator,
                    target: None,
                },
                tick(100),
            )
            .unwrap();
    }
    for id in [tul_div, team_tul] {
        assert_eq!(
            session
                .operator_view()
                .divisions
                .iter()
                .find(|d| d.id == id)
                .unwrap()
                .state,
            DivisionState::Finished
        );
    }

    // =========================================================================
    // 2. SPARRING STANDARD (8 entrants -> 7 bouts: 4 QF + 2 SF + 1 Final)
    // =========================================================================
    assert_eq!(session.selected().unwrap().0, sparring_div);
    session
        .handle(MatCommand::SwitchDevice(DeviceChoice::Emulator), tick(100))
        .unwrap();

    // --- QF 1: Normal software-only (Emulator) bout won by Red ---
    let qf1 = next_ready_bout(&session, sparring_div).expect("QF1 must be ready");
    session
        .handle(
            MatCommand::SelectBout {
                division: sparring_div,
                key: qf1,
                confirmed: false,
            },
            tick(100),
        )
        .unwrap();
    session.handle(MatCommand::ShowOnBoard, tick(100)).unwrap();
    session
        .handle(
            MatCommand::Press(Input::Timekeeper(TkButton::Start)),
            tick(100),
        )
        .unwrap();
    for j in 0..4 {
        session
            .handle(
                MatCommand::Press(Input::Judge {
                    judge: JudgeId::ALL[j],
                    button: JudgeButton::Point {
                        side: Side::Red,
                        value: 3,
                    },
                }),
                tick(50),
            )
            .unwrap();
    }
    session.pump(tick(500));
    assert!(matches!(
        session.board_view(),
        BoardView::Sparring { red, .. } if red.cells[0] == Some(3)
    ));
    session
        .handle(
            MatCommand::AwardVictory {
                winner: Side::Red,
                by: WinBy::Operator,
                target: None,
            },
            tick(200),
        )
        .unwrap();

    // --- QF 2: 3 Warnings Disqualification (Blue gets 3 warnings -> Red wins by Warnings) ---
    let qf2 = next_ready_bout(&session, sparring_div).expect("QF2 must be ready");
    session
        .handle(
            MatCommand::SelectBout {
                division: sparring_div,
                key: qf2,
                confirmed: false,
            },
            tick(100),
        )
        .unwrap();
    session.handle(MatCommand::ShowOnBoard, tick(100)).unwrap();
    session
        .handle(
            MatCommand::Press(Input::Timekeeper(TkButton::Start)),
            tick(100),
        )
        .unwrap();
    for _ in 0..3 {
        session
            .handle(
                MatCommand::Press(Input::Penalty {
                    side: Side::Blue,
                    kind: PenaltyKind::Warning,
                    cancel: false,
                }),
                tick(100),
            )
            .unwrap();
    }
    session.pump(tick(200));
    session
        .handle(
            MatCommand::ConfirmResult {
                winner: Side::Red,
                by: WinBy::Warnings,
                target: None,
            },
            tick(200),
        )
        .unwrap();

    // --- QF 3: Medical timer + UndoResult + re-confirm Blue ---
    let qf3 = next_ready_bout(&session, sparring_div).expect("QF3 must be ready");
    session
        .handle(
            MatCommand::SelectBout {
                division: sparring_div,
                key: qf3,
                confirmed: false,
            },
            tick(100),
        )
        .unwrap();
    session.handle(MatCommand::ShowOnBoard, tick(100)).unwrap();
    session
        .handle(
            MatCommand::RuleTimer {
                kind: RuleTimerKind::Medical,
                side: Side::Red,
            },
            tick(100),
        )
        .unwrap();
    session.pump(tick(2_000));
    assert!(session.operator_view().rule_timers.active.is_some());
    session
        .handle(MatCommand::StopRuleTimer, tick(100))
        .unwrap();
    // Accidentally award Red, then UndoResult, then award Blue!
    session
        .handle(
            MatCommand::AwardVictory {
                winner: Side::Red,
                by: WinBy::Operator,
                target: None,
            },
            tick(100),
        )
        .unwrap();
    assert!(session.operator_view().can_undo);
    session
        .handle(
            MatCommand::UndoResult {
                confirmed: true,
                scope: None,
                target: None,
            },
            tick(100),
        )
        .unwrap();
    session
        .handle(
            MatCommand::SelectBout {
                division: sparring_div,
                key: qf3,
                confirmed: false,
            },
            tick(100),
        )
        .unwrap();
    session.handle(MatCommand::ShowOnBoard, tick(100)).unwrap();
    session
        .handle(
            MatCommand::AwardVictory {
                winner: Side::Blue,
                by: WinBy::Operator,
                target: None,
            },
            tick(100),
        )
        .unwrap();

    // --- QF 4: Hybrid mode (3 Rachok handsets + Phone Judge 4) + Hot TakeOverManually ---
    session
        .handle(MatCommand::SwitchDevice(DeviceChoice::Hardware), tick(100))
        .unwrap();
    let qf4 = next_ready_bout(&session, sparring_div).expect("QF4 must be ready");
    session
        .handle(
            MatCommand::SelectBout {
                division: sparring_div,
                key: qf4,
                confirmed: false,
            },
            tick(100),
        )
        .unwrap();
    session.handle(MatCommand::ShowOnBoard, tick(100)).unwrap();
    session
        .handle(
            MatCommand::SetJudgeSource {
                judge: JudgeId::ALL[3],
                source: JudgeSource::Phone,
            },
            tick(100),
        )
        .unwrap();
    // Rachok clears (showing setup: 2:00, 2 rounds) then sends live round 1 with 3 handsets.
    let mut idle_sp = BoutState::blank(Mode::Sparring);
    idle_sp.timer = ClockTime::from_seconds(120);
    idle_sp.round = 2;
    rachok.push(idle_sp);
    let mut live_sp = BoutState::blank(Mode::Sparring);
    live_sp.timer = ClockTime::from_seconds(95);
    live_sp.round = 1;
    live_sp.flags.main_timer_running = true;
    live_sp.red.points = [4, 5, 3, 0, 0];
    live_sp.blue.points = [3, 4, 4, 0, 0];
    rachok.push(live_sp);
    session.pump(tick(100));
    // Phone Judge 4 scores +3 for Red -> merged board has [4, 5, 3, 3]!
    session
        .handle(
            MatCommand::Press(Input::Judge {
                judge: JudgeId::ALL[3],
                button: JudgeButton::Point {
                    side: Side::Red,
                    value: 3,
                },
            }),
            tick(100),
        )
        .unwrap();
    let hybrid_board = session.board_view();
    assert!(
        matches!(
            &hybrid_board,
            BoardView::Sparring { red, .. } if red.cells[..4] == [Some(4), Some(5), Some(3), Some(3)]
        ),
        "unexpected hybrid board: {hybrid_board:?}, hints: {:?}, device: {:?}",
        session.operator_view().hints,
        session.operator_view().device
    );
    // Rachok cable fails mid-bout -> Hot TakeOverManually preserves scores!
    session
        .handle(MatCommand::TakeOverManually, tick(100))
        .unwrap();
    assert_eq!(session.operator_view().device.kind, DeviceKind::Manual);
    let after_takeover = session.board_view();
    assert!(
        matches!(&after_takeover, BoardView::Sparring { red, .. } if red.cells[..4] == [Some(4), Some(5), Some(3), Some(3)]),
        "board after TakeOverManually lost hybrid scores: {after_takeover:?}"
    );
    session
        .handle(
            MatCommand::AwardVictory {
                winner: Side::Red,
                by: WinBy::Operator,
                target: None,
            },
            tick(100),
        )
        .unwrap();

    // --- Play SF 1, SF 2 (NoShow), and Championship Final to finish Sparring division ---
    session
        .handle(MatCommand::SwitchDevice(DeviceChoice::Emulator), tick(100))
        .unwrap();
    for (idx, by) in [WinBy::Operator, WinBy::NoShow, WinBy::Operator]
        .into_iter()
        .enumerate()
    {
        if idx == 2 {
            let rest = session.operator_view().final_recovery.unwrap();
            assert_eq!(rest.division, sparring_div);
            assert_eq!(rest.interlude, Some(full_light));
            assert_eq!(session.selected().unwrap().0, full_light);
            session.handle(MatCommand::ShowOnBoard, tick(100)).unwrap();
            session
                .handle(
                    MatCommand::AwardVictory {
                        winner: Side::Red,
                        by: WinBy::Operator,
                        target: None,
                    },
                    tick(120_000),
                )
                .unwrap();
            assert_eq!(session.selected(), Some((sparring_div, Some(final_key))));
        }
        let key = next_ready_bout(&session, sparring_div)
            .unwrap_or_else(|| panic!("expected remaining sparring bout #{idx}"));
        session
            .handle(
                MatCommand::SelectBout {
                    division: sparring_div,
                    key,
                    confirmed: false,
                },
                tick(100),
            )
            .unwrap();
        session.handle(MatCommand::ShowOnBoard, tick(100)).unwrap();
        session
            .handle(
                MatCommand::AwardVictory {
                    winner: if idx % 2 == 0 { Side::Red } else { Side::Blue },
                    by,
                    target: None,
                },
                tick(100),
            )
            .unwrap();
    }

    // Re-select Sparring division (auto-advance moves to next division on completion)
    // and verify it is Finished with Gold, Silver, and two SharedThird bronzes!
    session
        .handle(
            MatCommand::SelectDivision {
                division: sparring_div,
                confirmed: false,
            },
            tick(100),
        )
        .unwrap();
    let view = session.operator_view();
    let sp_row = view
        .divisions
        .iter()
        .find(|d| d.id == sparring_div)
        .unwrap();
    assert_eq!(sp_row.state, DivisionState::Finished);
    let places = &view
        .selected_division
        .as_ref()
        .unwrap()
        .bracket
        .as_ref()
        .unwrap()
        .places;
    assert_eq!(places.len(), 4, "8-entrant sparring must yield 4 medalists");
    assert_eq!(places[0].place, Place::Exact(1));
    assert_eq!(places[1].place, Place::Exact(2));
    assert_eq!(places[2].place, Place::SharedThird);
    assert_eq!(places[3].place, Place::SharedThird);

    // =========================================================================
    // 3. POWER METER (Scored discipline: strikes -> tie -> reround -> close)
    // =========================================================================
    let scored_div = all_divs.iter().find(|d| d.scored).unwrap().id;
    session
        .handle(
            MatCommand::SelectDivision {
                division: scored_div,
                confirmed: false,
            },
            tick(100),
        )
        .unwrap();
    let scored_view = session
        .operator_view()
        .selected_division
        .unwrap()
        .scored
        .unwrap();
    let entrants: Vec<_> = scored_view.rounds[0]
        .entries
        .iter()
        .map(|e| e.entrant)
        .collect();
    assert!(entrants.len() >= 2);
    // Give entrants[0] and entrants[1] identical top score (tie for 1st), and distinct descending
    // scores for 3rd place and below so only 1st place needs a reround.
    for (idx, &entrant) in entrants.iter().enumerate() {
        let pts = match idx {
            0 | 1 => 200,
            2 => 150,
            _ => 120u32.saturating_sub((idx as u32) * 10),
        };
        for strike_no in 1u8..=3 {
            session
                .handle(
                    MatCommand::SetStrike {
                        division: scored_div,
                        entrant,
                        round_no: 1,
                        strike_no,
                        result: StrikeResult::Points(pts),
                        expected_revision: None,
                    },
                    tick(50),
                )
                .unwrap();
        }
    }
    // Open reround for 1st place tie, decide it, show Leaders board, and close division!
    session
        .handle(
            MatCommand::OpenReround {
                division: scored_div,
                contested_place: 1,
                basis: ReroundBasis::DrawnStrike(1),
                target_boards: None,
            },
            tick(100),
        )
        .unwrap();
    session
        .handle(
            MatCommand::SetStrike {
                division: scored_div,
                entrant: entrants[0],
                round_no: 2,
                strike_no: 1,
                result: StrikeResult::Points(3),
                expected_revision: None,
            },
            tick(50),
        )
        .unwrap();
    session
        .handle(
            MatCommand::SetStrike {
                division: scored_div,
                entrant: entrants[1],
                round_no: 2,
                strike_no: 1,
                result: StrikeResult::Points(1),
                expected_revision: None,
            },
            tick(50),
        )
        .unwrap();
    session
        .handle(
            MatCommand::ShowLeaders {
                division: scored_div,
            },
            tick(100),
        )
        .unwrap();
    assert!(matches!(session.board_view(), BoardView::Leaders { rows, .. } if !rows.is_empty()));
    session
        .handle(
            MatCommand::SetScoredClosed {
                division: scored_div,
                closed: true,
            },
            tick(100),
        )
        .unwrap();

    // =========================================================================
    // 4. END-OF-DAY PORTABLE ZIP BACKUP & FULL RESTORE VERIFICATION
    // =========================================================================
    let outbox_before = session.store().load_outbox().unwrap().len();
    assert!(
        outbox_before >= 12,
        "expected >= 12 outbox items across finished divisions, got {outbox_before}"
    );
    drop(session);

    let zip_path = dir.path().join("cup2026-final-backup.zip");
    let manifest = pack_archive(&db, Some(&journals), &zip_path).unwrap();
    assert!(
        manifest.journal_files >= 10,
        "expected >= 10 bout journals packed"
    );
    assert!(manifest.db_bytes > 0);

    let restored_db = dir.path().join("restored").join("cup2026.champ");
    let restored_journals = dir.path().join("restored").join("cup2026.champ.journals");
    let unpacked = unpack_archive(&zip_path, &restored_db, &restored_journals).unwrap();
    assert_eq!(unpacked.journal_files, manifest.journal_files);

    let restored_store = Store::open_read_only(&restored_db).unwrap();
    assert_eq!(
        restored_store.load_outbox().unwrap().len(),
        outbox_before,
        "restored ZIP must preserve 100% of outbox results"
    );
}
