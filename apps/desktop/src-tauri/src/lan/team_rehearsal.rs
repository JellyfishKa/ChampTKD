//! A full team meeting sent by the mat through the same local network path as a tournament.
use super::{join, tests::assign_sql, Host};
use champ_bout::{
    BoutSetup, Emulator, Input, JudgeButton, JudgeId, Side, Ticks, TkButton, UnixMillis, WinBy,
    ROUND_PRESETS,
};
use champ_core::{Discipline, Mode, TeamBoutResult};
use champ_mat::{create_training_tournament, DeviceSlot, Lang, MatCommand, MatSession};
use champ_store::Store;
use std::net::TcpListener;

#[test]
fn five_named_fights_and_one_cancellation_reach_the_head_once() {
    let dir = tempfile::tempdir().unwrap();
    let head = dir.path().join("head.champ");
    let mat = dir.path().join("mat.champ");
    create_training_tournament(&head, Lang::Ru, 2026).unwrap();
    let division = {
        let store = Store::open(&head).unwrap();
        store
            .list_divisions()
            .unwrap()
            .into_iter()
            .find(|&id| {
                let d = store.load_division(id).unwrap().0;
                d.mode == Mode::Team && matches!(d.discipline, Discipline::Sparring(_))
            })
            .unwrap()
    };
    assign_sql(&head, division, Some(2)).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let host = Host::serve(head.clone(), listener, address.ip()).unwrap();
    let client = join(&host.info.address, &host.info.code, 2, mat.clone()).unwrap();
    let mut device = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
    device.power_on(Ticks(0));
    let mut now = UnixMillis(1_762_300_000_000);
    let mut s = MatSession::open(
        Store::open(&mat).unwrap(),
        crate::mat::journals_dir(&mat),
        DeviceSlot::Emulator(device),
        Box::new(|_| unreachable!()),
        now,
    )
    .unwrap();
    let cmd = |s: &mut MatSession, now: &mut UnixMillis, action| {
        now.0 += 10;
        s.handle(action, *now).unwrap();
        s.pump(*now);
    };
    cmd(
        &mut s,
        &mut now,
        MatCommand::SelectDivision {
            division,
            confirmed: false,
        },
    );
    cmd(
        &mut s,
        &mut now,
        MatCommand::StartTeamMatch {
            coin_winner: Some(Side::Blue),
            first_out: Some(Side::Red),
            red_absent: 1,
            blue_absent: 0,
            absent_penalty: 5,
        },
    );
    cmd(&mut s, &mut now, MatCommand::ShowOnBoard);
    let (_, key) = s.on_board().unwrap();
    let team = s.operator_view().team_match.unwrap();
    // Red starts a member short and fields its first member twice.
    let pairs: Vec<_> = (0..5)
        .map(|i| (&team.red_roster[i % 4], &team.blue_roster[4 - i]))
        .collect();
    for (i, (red, blue)) in pairs.iter().enumerate() {
        cmd(
            &mut s,
            &mut now,
            MatCommand::TeamBoutFighters {
                fight: i as u8 + 1,
                red: red.id,
                blue: blue.id,
            },
        );
        cmd(
            &mut s,
            &mut now,
            MatCommand::Press(Input::Timekeeper(TkButton::Start)),
        );
        for judge in &JudgeId::ALL[..2 + i % 3] {
            cmd(
                &mut s,
                &mut now,
                MatCommand::Press(Input::Judge {
                    judge: *judge,
                    button: JudgeButton::Point {
                        side: Side::Red,
                        value: 1,
                    },
                }),
            );
        }
        now.0 += 122_000;
        s.pump(now);
    }
    cmd(
        &mut s,
        &mut now,
        MatCommand::ConfirmResult {
            winner: Side::Red,
            by: WinBy::MatchScore,
            target: None,
        },
    );
    assert_eq!(client.send().unwrap(), 5);
    assert_eq!(client.send().unwrap(), 0);
    let head_bout = |count| {
        let store = Store::open(&head).unwrap();
        assert_eq!(store.load_outbox().unwrap().len(), count);
        store
            .load_division(division)
            .unwrap()
            .1
            .unwrap()
            .bout(key)
            .unwrap()
            .clone()
    };
    let received = head_bout(5);
    assert_eq!(received.winner, Some(champ_core::Side::Red));
    let remote = received.team.unwrap();
    let local = s.store().load_division(division).unwrap().1.unwrap();
    assert_eq!(Some(&remote), local.bout(key).unwrap().team.as_ref());
    assert_eq!(remote.bouts.len(), 5);
    let names = Store::open(&head).unwrap().load_entries().unwrap();
    for (i, (bout, (red, blue))) in remote.bouts.iter().zip(pairs).enumerate() {
        assert_eq!(bout.seq as usize, i + 1);
        for (athlete, id) in [(red, bout.red_fighter), (blue, bout.blue_fighter)] {
            assert_eq!(id, Some(athlete.id));
            assert_eq!(
                names.iter().find(|e| e.id == athlete.id).unwrap().full_name,
                athlete.name
            );
        }
        let TeamBoutResult::Voted { tally, .. } = &bout.result else {
            panic!("expected votes")
        };
        assert_eq!(tally.red as usize, 2 + i % 3);
    }
    cmd(
        &mut s,
        &mut now,
        MatCommand::UndoResult {
            confirmed: true,
            scope: None,
            target: None,
        },
    );
    assert_eq!(client.send().unwrap(), 1);
    assert_eq!(client.send().unwrap(), 0);
    let undone = head_bout(6);
    assert!(undone.winner.is_none() && undone.team.is_none() && undone.attempts.is_empty());
}
