use champ_core::{
    places, BoutKey, Bracket, DivisionEntryId, Place, ReroundBasis, RevertCause, ScoredFormat,
    ScoredList, Side, SideStats, SlotRef, StrikeResult, TeamBout, TeamBoutResult, TeamMatch,
    TiedThird, VoteTally, WinMethod,
};

fn e(id: i64) -> DivisionEntryId {
    DivisionEntryId(id)
}

#[test]
fn cascade_reopen_reverts_quarterfinal_semifinal_and_final_cleanly() {
    // 7.1: 8-entrant bracket (depth = 3): decide QF, SF, and Final, then cascade-reopen QF #0.
    let mut bracket = Bracket::empty(3);
    for (position, id) in (1..=8).enumerate() {
        bracket
            .place_entrant(
                SlotRef {
                    round: 3,
                    position: position as u32,
                },
                e(id),
            )
            .unwrap();
    }

    // Quarterfinals (round 3)
    for pair in 0..4 {
        bracket
            .decide(
                BoutKey::Main { round: 3, pair },
                Side::Red,
                WinMethod::ManualEntry,
            )
            .unwrap();
    }
    // Semifinals (round 2)
    for pair in 0..2 {
        bracket
            .decide(
                BoutKey::Main { round: 2, pair },
                Side::Red,
                WinMethod::ManualEntry,
            )
            .unwrap();
    }
    // Final (round 1)
    bracket
        .decide(
            BoutKey::Main { round: 1, pair: 0 },
            Side::Red,
            WinMethod::ManualEntry,
        )
        .unwrap();
    assert_eq!(places(&bracket).get(&e(1)), Some(&Place::Exact(1)));

    // Protest upheld on QF pair 0 -> cascade reopen reverts QF(3,0), SF(2,0), and Final(1,0)
    let reverted = bracket
        .reopen_bout(BoutKey::Main { round: 3, pair: 0 }, RevertCause::Correction)
        .unwrap();
    assert!(reverted.contains(&BoutKey::Main { round: 3, pair: 0 }));
    assert!(reverted.contains(&BoutKey::Main { round: 2, pair: 0 }));
    assert!(reverted.contains(&BoutKey::Main { round: 1, pair: 0 }));
    assert!(!reverted.contains(&BoutKey::Main { round: 2, pair: 1 }));

    // New winner (Blue = entrant 2) wins QF, SF, and Final
    bracket
        .decide(
            BoutKey::Main { round: 3, pair: 0 },
            Side::Blue,
            WinMethod::ManualEntry,
        )
        .unwrap();
    bracket
        .decide(
            BoutKey::Main { round: 2, pair: 0 },
            Side::Red,
            WinMethod::ManualEntry,
        )
        .unwrap();
    bracket
        .decide(
            BoutKey::Main { round: 1, pair: 0 },
            Side::Red,
            WinMethod::ManualEntry,
        )
        .unwrap();
    assert_eq!(places(&bracket).get(&e(2)), Some(&Place::Exact(1)));
}

#[test]
fn team_sparring_four_vs_five_applies_absent_penalty_and_completes() {
    // 8.1: Team sparring 4 vs 5 (1 absent fighter on Red) with absent_penalty = 2.
    let mut tm = TeamMatch {
        coin_winner: Some(Side::Red),
        first_out: Some(Side::Red),
        red_absent: 1,
        blue_absent: 0,
        absent_penalty: 2,
        bouts: Vec::new(),
        extra: Vec::new(),
    };
    let tallies = [
        VoteTally {
            red: 4,
            tie: 0,
            blue: 0,
        },
        VoteTally {
            red: 4,
            tie: 0,
            blue: 0,
        },
        VoteTally {
            red: 0,
            tie: 0,
            blue: 4,
        },
        VoteTally {
            red: 0,
            tie: 0,
            blue: 4,
        },
        VoteTally {
            red: 2,
            tie: 0,
            blue: 2,
        },
    ];
    for (i, tally) in tallies.into_iter().enumerate() {
        tm.bouts.push(TeamBout {
            seq: (i + 1) as u8,
            red_fighter: None,
            blue_fighter: None,
            result: TeamBoutResult::Voted {
                judges: Vec::new(),
                red: SideStats::default(),
                blue: SideStats::default(),
                tally,
            },
        });
    }
    let score = tm.score();
    assert_eq!(score.red, 10);
    assert_eq!(score.blue, 12);
}

#[test]
fn power_breaking_multi_level_reround_with_withdrawal_and_third_place_tie() {
    // 8.2a: 3-way tie for 1st (10 pts), e(3) withdraws during reround (keeps 3rd by main score),
    // remaining two tie again and resolve on 2nd reround.
    let entrants: Vec<_> = (1..=5).map(e).collect();
    let mut list = ScoredList::new(
        ScoredFormat {
            strikes: 1,
            strike_names: Vec::new(),
        },
        TiedThird::Reround,
        &entrants,
        1,
    );
    for (id, pts) in [(1, 10), (2, 10), (3, 10), (4, 6), (5, 4)] {
        list.set_strike(e(id), 1, 1, StrikeResult::Points(pts))
            .unwrap();
    }
    let r2 = list
        .open_reround(1, ReroundBasis::DrawnStrike(1), None)
        .unwrap();
    list.withdraw(e(3)).unwrap();
    list.set_strike(e(1), r2, 1, StrikeResult::Points(8))
        .unwrap();
    list.set_strike(e(2), r2, 1, StrikeResult::Points(8))
        .unwrap();
    let r3 = list
        .open_reround(1, ReroundBasis::DrawnStrike(1), None)
        .unwrap();
    list.set_strike(e(1), r3, 1, StrikeResult::Points(9))
        .unwrap();
    list.set_strike(e(2), r3, 1, StrikeResult::Points(5))
        .unwrap();
    list.closed = true;

    let placings: std::collections::BTreeMap<_, _> = list
        .placings()
        .into_iter()
        .filter_map(|p| p.place.map(|pl| (p.id, pl)))
        .collect();
    assert_eq!(placings.get(&e(1)), Some(&Place::Exact(1)));
    assert_eq!(placings.get(&e(2)), Some(&Place::Exact(2)));
    assert_eq!(placings.get(&e(3)), Some(&Place::Exact(3)));

    // 8.2b: Simultaneous 2-way tie for 1st AND 2-way tie for 3rd, plus post-reround score edit.
    let mut list2 = ScoredList::new(
        ScoredFormat {
            strikes: 1,
            strike_names: Vec::new(),
        },
        TiedThird::Reround,
        &entrants,
        2,
    );
    for (id, pts) in [(1, 10), (2, 10), (3, 6), (4, 6), (5, 2)] {
        list2
            .set_strike(e(id), 1, 1, StrikeResult::Points(pts))
            .unwrap();
    }
    let rr1 = list2
        .open_reround(1, ReroundBasis::DrawnStrike(1), None)
        .unwrap();
    list2
        .set_strike(e(1), rr1, 1, StrikeResult::Points(7))
        .unwrap();
    list2
        .set_strike(e(2), rr1, 1, StrikeResult::Points(9))
        .unwrap();
    let rr3 = list2
        .open_reround(3, ReroundBasis::DrawnStrike(1), None)
        .unwrap();
    list2
        .set_strike(e(3), rr3, 1, StrikeResult::Points(5))
        .unwrap();
    list2
        .set_strike(e(4), rr3, 1, StrikeResult::Points(8))
        .unwrap();
    // Correction after reround: flip winner of 3rd-place reround before closing
    list2
        .set_strike(e(3), rr3, 1, StrikeResult::Points(9))
        .unwrap();
    list2.closed = true;

    let placings2: std::collections::BTreeMap<_, _> = list2
        .placings()
        .into_iter()
        .filter_map(|p| p.place.map(|pl| (p.id, pl)))
        .collect();
    assert_eq!(placings2.get(&e(2)), Some(&Place::Exact(1)));
    assert_eq!(placings2.get(&e(1)), Some(&Place::Exact(2)));
    assert_eq!(placings2.get(&e(3)), Some(&Place::Exact(3)));
}
