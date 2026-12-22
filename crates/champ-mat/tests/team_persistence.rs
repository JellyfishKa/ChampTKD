//! One team meeting spans one journal but produces a result per closed fight.
use champ_bout::{
    BoutSetup, Emulator, Input, Journal, JudgeButton, JudgeId, Side, Ticks, TkButton, UnixMillis,
    WinBy, ROUND_PRESETS,
};
use champ_core::{Discipline, EntryId, Mode, Participant, TeamBoutResult, TeamMatch};
use champ_mat::{
    create_training_tournament,
    views::{ProtocolPeriod, ProtocolStatus},
    DeviceSlot, Lang, MatCommand, MatSession,
};
use champ_store::{bout_journal, Store};

fn command(s: &mut MatSession, now: &mut UnixMillis, cmd: MatCommand) {
    now.0 += 10;
    s.handle(cmd, *now).unwrap();
    s.pump(*now);
}

#[test]
fn team_fights_survive_an_interrupted_match_and_a_restart_after_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("teams.champ");
    create_training_tournament(&db, Lang::Ru, 2026).unwrap();
    let open_at = |now, root: &std::path::Path| {
        let mut emulator = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        emulator.power_on(Ticks(0));
        MatSession::open(
            Store::open(&root.join("teams.champ")).unwrap(),
            root.join("teams.champ.journals"),
            DeviceSlot::Emulator(emulator),
            Box::new(|_| unreachable!()),
            now,
        )
        .unwrap()
    };
    let open = |now| open_at(now, dir.path());
    let mut now = UnixMillis(1_762_300_000_000);
    let mut s = open(now);
    let division = s
        .store()
        .list_divisions()
        .unwrap()
        .into_iter()
        .find(|&id| {
            let d = s.store().load_division(id).unwrap().0;
            d.mode == Mode::Team && matches!(d.discipline, Discipline::Sparring(_))
        })
        .unwrap();
    command(
        &mut s,
        &mut now,
        MatCommand::SelectDivision {
            division,
            confirmed: false,
        },
    );
    command(&mut s, &mut now, MatCommand::ShowOnBoard);
    let (_, key) = s.on_board().unwrap();
    let (d, bracket, _) = s.store().load_division(division).unwrap();
    let (upper, lower) = bracket.unwrap().bout_entrants(key).unwrap();
    let teams = s.store().load_teams().unwrap();
    let athletes = s.store().load_entries().unwrap();
    let members = |entrant| {
        let Participant::Team(id) = d
            .entrants
            .iter()
            .find(|e| Some(e.id) == entrant)
            .unwrap()
            .participant
        else {
            panic!("team expected")
        };
        teams
            .iter()
            .find(|team| team.id == id)
            .unwrap()
            .members
            .iter()
            .map(|m| {
                let e = athletes.iter().find(|e| e.id == m.entry_id).unwrap();
                (e.id, e.full_name.clone())
            })
            .collect::<Vec<_>>()
    };
    let red_members = members(upper);
    let blue_members = members(lower);
    let pair = |fight, i: usize| MatCommand::TeamBoutFighters {
        fight,
        red: red_members[i].0,
        blue: blue_members[i].0,
    };
    let before = s.journal().unwrap().records().len();
    for bad in [
        pair(0, 0),
        pair(6, 0),
        MatCommand::TeamBoutFighters {
            fight: 1,
            red: blue_members[0].0,
            blue: red_members[0].0,
        },
        MatCommand::TeamBoutFighters {
            fight: 1,
            red: red_members[0].0,
            blue: EntryId(-1),
        },
        MatCommand::TeamBoutFighters {
            fight: 1,
            red: EntryId(-1),
            blue: blue_members[0].0,
        },
    ] {
        assert!(s.handle(bad, now).is_err());
    }
    assert_eq!(s.journal().unwrap().records().len(), before);
    let path = s.journal_path().unwrap().to_path_buf();
    let scores = [(3, 0), (0, 1), (2, 1), (1, 1), (1, 0)];
    for (index, (red, blue)) in scores.into_iter().enumerate() {
        // The first pair is corrected after all five fights but before confirmation.
        command(&mut s, &mut now, pair(index as u8 + 1, index.max(1)));
        command(
            &mut s,
            &mut now,
            MatCommand::Press(Input::Timekeeper(TkButton::Start)),
        );
        for seat in 1..=red + blue {
            let side = if seat <= red { Side::Red } else { Side::Blue };
            command(
                &mut s,
                &mut now,
                MatCommand::Press(Input::Judge {
                    judge: JudgeId::new(seat).unwrap(),
                    button: JudgeButton::Point { side, value: 1 },
                }),
            );
        }
        if index == 2 {
            now.0 += 1000;
            s.pump(now);
            let before = s.frame().unwrap().clone();
            assert_eq!(before.round, 3);
            assert!(before.flags.main_timer_running);
            let disk = Journal::replay(bout_journal::read_complete(&path).unwrap()).unwrap();
            assert_eq!(disk.derived_team_match().unwrap().fight_numbers, vec![1, 2]);
            assert_eq!(disk.last_state(), Some(&before));
            assert!(s.store().load_outbox().unwrap().is_empty());
            let bracket = s.store().load_division(division).unwrap().1.unwrap();
            assert!(bracket
                .bout(key)
                .unwrap()
                .team
                .as_ref()
                .is_none_or(|t| t.bouts.is_empty()));
            drop(s);
            // Power loss part-way through the next record, inside this test's TempDir.
            let mut bytes = std::fs::read(&path).unwrap();
            bytes.extend_from_slice(&[40, 0, 0, 0, 1, 2, 3, 4, 0x7b, 0x22]);
            std::fs::write(&path, bytes).unwrap();
            assert!(bout_journal::read(&path).unwrap().torn_tail);
            s = open(now);
            assert_eq!(s.on_board(), Some((division, key)));
            assert_eq!(s.journal_path(), Some(path.as_path()));
            let (EntryId(red_id), EntryId(blue_id)) = (red_members[2].0, blue_members[2].0);
            assert_eq!(
                s.journal().unwrap().team_bout_fighters(3),
                Some((red_id, blue_id))
            );
            assert_eq!(s.frame().unwrap().red.points, before.red.points);
            assert_eq!(s.frame().unwrap().blue.points, before.blue.points);
            assert_eq!(s.frame().unwrap().timer, before.timer);
            assert!(!s.frame().unwrap().flags.main_timer_running);
            command(
                &mut s,
                &mut now,
                MatCommand::Press(Input::Timekeeper(TkButton::Start)),
            );
        }
        for _ in 0..122 {
            now.0 += 1000;
            s.pump(now);
        }
    }
    assert_eq!(
        s.journal()
            .unwrap()
            .derived_team_match()
            .unwrap()
            .fight_numbers,
        vec![1, 2, 3, 4, 5]
    );
    assert!(s.store().load_outbox().unwrap().is_empty());
    command(&mut s, &mut now, pair(1, 0));
    command(
        &mut s,
        &mut now,
        MatCommand::ConfirmResult {
            winner: Side::Red,
            by: WinBy::MatchScore,
            target: None,
        },
    );
    drop(s);
    let mut s = open(now);
    assert!(s.on_board().is_none());
    assert!(s.handle(pair(1, 1), now).is_err());
    let bracket = s.store().load_division(division).unwrap().1.unwrap();
    let team = bracket.bout(key).unwrap().team.as_ref().unwrap();
    assert_eq!(team.bouts.len(), 5);
    for (i, bout) in team.bouts.iter().enumerate() {
        assert_eq!(bout.seq as usize, i + 1);
        assert_eq!(
            (bout.red_fighter, bout.blue_fighter),
            (Some(red_members[i].0), Some(blue_members[i].0))
        );
        let TeamBoutResult::Voted { tally, .. } = &bout.result else {
            panic!("expected votes")
        };
        assert_eq!((tally.red, tally.blue), scores[i]);
        assert_eq!(tally.tie, 4 - tally.red - tally.blue);
    }
    let outbox = s.store().load_outbox().unwrap();
    assert_eq!(outbox.len(), 5);
    assert!(outbox.iter().all(|row| row.journal == outbox[0].journal));
    let mut expected = team.clone();
    expected.bouts.clear();
    for row in &outbox {
        let payload: serde_json::Value = serde_json::from_str(&row.payload_json).unwrap();
        let setup: TeamMatch = serde_json::from_value(payload["setup"].clone()).unwrap();
        assert_eq!(setup, expected);
        assert_eq!(
            payload["bout"],
            serde_json::to_value(&team.bouts[usize::from(row.attempt_seq - 1)]).unwrap()
        );
    }
    let protocol = s.bout_protocol(division, key).unwrap();
    assert_eq!(protocol.status, ProtocolStatus::Whole);
    assert_eq!(protocol.team_fights.len(), 5);
    for (i, row) in protocol.team_fights.iter().enumerate() {
        assert_eq!(usize::from(row.fight), i + 1);
        assert_eq!(row.red.as_ref(), Some(&red_members[i].1));
        assert_eq!(row.blue.as_ref(), Some(&blue_members[i].1));
        let votes = row.votes.unwrap();
        assert_eq!((votes.red, votes.blue), scores[i]);
    }
    assert!(protocol.outcome.is_some());
    for fight in 1..=5 {
        assert!(protocol.lines.iter().any(
            |line| matches!(line.period, ProtocolPeriod::Round { round, .. } if round == fight)
        ));
    }
    // A readable prefix can be missing the last record confirming the winner.
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    let prefix = s.bout_protocol(division, key).unwrap();
    assert!(!prefix.lines.is_empty() && prefix.lines.len() < protocol.lines.len());
    assert_eq!(prefix.outcome, protocol.outcome);
    assert_eq!(prefix.team_fights, protocol.team_fights);
    // The closed database alone carries the tallies, but not the per-judge timeline.
    drop(s);
    let copy = tempfile::tempdir().unwrap();
    std::fs::copy(&db, copy.path().join("teams.champ")).unwrap();
    let copied = open_at(now, copy.path());
    let copied_bracket = copied.store().load_division(division).unwrap().1.unwrap();
    assert_eq!(copied_bracket.bout(key).unwrap().team.as_ref(), Some(team));
    let missing = copied.bout_protocol(division, key).unwrap();
    assert_eq!(missing.status, ProtocolStatus::Missing);
    assert_eq!(missing.team_fights, protocol.team_fights);
    assert_eq!(missing.outcome, protocol.outcome);
    assert!(missing.lines.is_empty());
}
