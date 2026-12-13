//! Team standings: medals and points per club, region, coach or other separation level.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{places, separation_key, Place};
use crate::{
    Affiliation, AthleteEntry, Bracket, Division, MatchKey, Participant, ScoredList,
    SeparationLevel, StandingsOrder, StandingsSettings, Team,
};

/// Medals of one row. `festival` stays 0 unless the settings count festival medals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Medals {
    pub gold: u32,
    pub silver: u32,
    pub bronze: u32,
    pub festival: u32,
}

/// `label` is the first-seen original spelling, never a `MatchKey`; `ClubAndRegion` is
/// `region + " / " + club`; `""` is the row of unknown affiliation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandingRow {
    pub label: String,
    pub medals: Medals,
    pub points: u32,
}

pub struct StandingsInput<'a> {
    pub divisions: &'a [(Division, Bracket)],
    pub scored: &'a [(Division, ScoredList)],
    pub entries: &'a [AthleteEntry],
    pub teams: &'a [Team],
}

/// Rows only for participants that earned a medal, a festival medal or points. A division with
/// fewer entrants than `medal_min_entrants` adds nothing. A team or pair is one participant, so it
/// counts as one medal.
pub fn standings(input: &StandingsInput, settings: &StandingsSettings) -> Vec<StandingRow> {
    let mut rows: BTreeMap<Option<MatchKey>, StandingRow> = BTreeMap::new();
    let counted =
        |division: &Division| division.entrants.len() >= usize::from(settings.medal_min_entrants);

    for (division, bracket) in input.divisions.iter().filter(|(d, _)| counted(d)) {
        let table = places(bracket);
        for entry in &division.entrants {
            if let Some(&place) = table.get(&entry.id) {
                credit(&mut rows, input, settings, entry.participant, |row| {
                    add_place(row, place, settings)
                });
            }
        }
        if settings.count_festival_medals {
            for medal in bracket.festival_medals() {
                let participant = division
                    .entrants
                    .iter()
                    .find(|e| e.id == medal.entrant)
                    .map(|e| e.participant);
                if let Some(participant) = participant {
                    credit(&mut rows, input, settings, participant, |row| {
                        row.medals.festival += 1
                    });
                }
            }
        }
    }
    for (division, list) in input.scored.iter().filter(|(d, _)| counted(d)) {
        for placing in list.placings() {
            let participant = division
                .entrants
                .iter()
                .find(|e| e.id == placing.id)
                .map(|e| e.participant);
            if let (Some(participant), Some(place)) = (participant, placing.place) {
                credit(&mut rows, input, settings, participant, |row| {
                    add_place(row, place, settings)
                });
            }
        }
    }

    let mut out: Vec<StandingRow> = rows.into_values().collect();
    out.sort_by(|a, b| {
        let by_rank = match settings.order {
            StandingsOrder::Medals => medal_order(a, b).then(b.points.cmp(&a.points)),
            StandingsOrder::Points => b.points.cmp(&a.points).then(medal_order(a, b)),
        };
        a.label
            .is_empty()
            .cmp(&b.label.is_empty())
            .then(by_rank)
            .then_with(|| a.label.cmp(&b.label))
    });
    out
}

fn medal_order(a: &StandingRow, b: &StandingRow) -> std::cmp::Ordering {
    let key = |r: &StandingRow| {
        (
            r.medals.gold,
            r.medals.silver,
            r.medals.bronze,
            r.medals.festival,
        )
    };
    key(b).cmp(&key(a))
}

fn add_place(row: &mut StandingRow, place: Place, settings: &StandingsSettings) {
    match place.medal() {
        Some(crate::Medal::Gold) => row.medals.gold += 1,
        Some(crate::Medal::Silver) => row.medals.silver += 1,
        Some(crate::Medal::Bronze) => row.medals.bronze += 1,
        None => {}
    }
    let key = place.sort_key();
    row.points += settings
        .points
        .iter()
        .find(|p| p.place == key)
        .map_or(0, |p| p.points);
}

/// Applies `earn` to the row of the participant's affiliation, creating it on first sight, and
/// drops the row again if nothing was earned.
fn credit(
    rows: &mut BTreeMap<Option<MatchKey>, StandingRow>,
    input: &StandingsInput,
    settings: &StandingsSettings,
    participant: Participant,
    earn: impl FnOnce(&mut StandingRow),
) {
    let affiliation = match participant {
        Participant::Athlete(id) => input
            .entries
            .iter()
            .find(|e| e.id == id)
            .map(|e| &e.affiliation),
        Participant::Team(id) => input
            .teams
            .iter()
            .find(|t| t.id == id)
            .map(|t| &t.affiliation),
    };
    let key = affiliation.and_then(|a| separation_key(a, settings.level));
    let label = match (&key, affiliation) {
        (Some(_), Some(a)) => label_of(a, settings.level),
        _ => String::new(),
    };
    let mut fresh = StandingRow {
        label,
        medals: Medals::default(),
        points: 0,
    };
    earn(&mut fresh);
    if fresh.medals == Medals::default() && fresh.points == 0 {
        return;
    }
    let row = rows.entry(key).or_insert(StandingRow {
        label: fresh.label.clone(),
        medals: Medals::default(),
        points: 0,
    });
    row.medals.gold += fresh.medals.gold;
    row.medals.silver += fresh.medals.silver;
    row.medals.bronze += fresh.medals.bronze;
    row.medals.festival += fresh.medals.festival;
    row.points += fresh.points;
}

fn label_of(a: &Affiliation, level: SeparationLevel) -> String {
    match level {
        SeparationLevel::None => String::new(),
        SeparationLevel::Club => a.club.clone(),
        SeparationLevel::Region => a.region.clone(),
        SeparationLevel::ClubAndRegion => format!("{} / {}", a.region, a.club),
        SeparationLevel::Department => a.department.clone(),
        SeparationLevel::District => a.district.clone(),
        SeparationLevel::Coach => a.coach.clone(),
        SeparationLevel::Hierarchy => a
            .coach
            .split(',')
            .map(str::trim)
            .find(|name| !name.is_empty())
            .unwrap_or_default()
            .to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::{
        Affiliation, AgeRange, AthleteEntry, Bracket, Date, DelegationId, Discipline, Division,
        DivisionEntry, DivisionEntryId, DivisionFormat, DivisionId, DrawEntrant, EntryId, Mode,
        Participant, PlacePoints, Reporting, ScoredFormat, ScoredList, SeparationLevel, Sex, Side,
        SlotRef, SparringVariant, StandingsOrder, StandingsSettings, StrikeResult, Team, TeamId,
        TiedThird, TulFormat, TulsPerMeeting, WinMethod,
    };

    fn settings() -> StandingsSettings {
        StandingsSettings {
            order: StandingsOrder::Medals,
            points: Vec::new(),
            medal_min_entrants: 4,
            level: SeparationLevel::Club,
            count_festival_medals: false,
        }
    }

    fn athlete(id: i64, club: &str) -> AthleteEntry {
        AthleteEntry {
            id: EntryId(id),
            delegation_id: DelegationId(1),
            full_name: "Тестов Тест".into(),
            sex: Sex::Male,
            birth_date: Date::new(2014, 5, 5),
            sport_rank: None,
            tech_qual: None,
            tul_qual: None,
            weight: None,
            weight_text: String::new(),
            affiliation: Affiliation {
                federation: String::new(),
                club: club.into(),
                ..Affiliation::default()
            },
            is_judge: false,
            document: None,
            source_file: None,
            disciplines: BTreeSet::new(),
        }
    }

    fn division(id: i64, participants: Vec<Participant>, format: DivisionFormat) -> Division {
        Division {
            id: DivisionId(id),
            code: None,
            name: None,
            source_category: None,
            mode: Mode::Individual,
            discipline: Discipline::Sparring(SparringVariant::Standard),
            sex: Some(Sex::Male),
            age: Some(AgeRange {
                from: 10,
                to: Some(11),
            }),
            qual: None,
            weight: None,
            round_rules: None,
            format,
            reporting: Reporting::NonReporting,
            stage_format: None,
            tuls_per_meeting: TulsPerMeeting::One,
            tul_format: TulFormat::Standard,
            scored_format: None,
            third_place_match: false,
            entrants: participants
                .into_iter()
                .zip(1i64..)
                .map(|(participant, n)| DivisionEntry {
                    id: DivisionEntryId(id * 100 + n),
                    participant,
                    draw_number: None,
                })
                .collect(),
            seq: 0,
        }
    }

    /// Athletes of division `id` in entry order, with their clubs.
    fn athletes(id: i64, clubs: &[&str]) -> Vec<AthleteEntry> {
        (1i64..)
            .zip(clubs)
            .map(|(n, club)| athlete(id * 100 + n, club))
            .collect()
    }

    fn athlete_division(id: i64, entries: &[AthleteEntry]) -> Division {
        division(
            id,
            entries.iter().map(|e| Participant::Athlete(e.id)).collect(),
            DivisionFormat::Bracket,
        )
    }

    /// Red wins every bout, so the first of a pair always goes on: with four entrants 1 is gold, 3
    /// silver, 2 and 4 bronze; with eight, 1 gold, 5 silver, 3 and 7 bronze, the rest 5..8.
    fn play_out(b: &mut Bracket) {
        while let Some(&key) = b.pending_bouts().first() {
            b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
        }
    }

    struct Fixture {
        divisions: Vec<(Division, Bracket)>,
        scored: Vec<(Division, ScoredList)>,
        entries: Vec<AthleteEntry>,
        teams: Vec<Team>,
    }

    impl Fixture {
        fn new() -> Fixture {
            Fixture {
                divisions: Vec::new(),
                scored: Vec::new(),
                entries: Vec::new(),
                teams: Vec::new(),
            }
        }

        fn bracket(&mut self, id: i64, depth: u8, clubs: &[&str]) {
            let entries = athletes(id, clubs);
            let d = athlete_division(id, &entries);
            let mut b = Bracket::empty(depth);
            for (n, e) in d.entrants.iter().enumerate() {
                let slot = SlotRef {
                    round: depth,
                    position: n as u32,
                };
                b.place_entrant(slot, e.id).unwrap();
            }
            play_out(&mut b);
            self.divisions.push((d, b));
            self.entries.extend(entries);
        }

        fn run(&self, s: &StandingsSettings) -> Vec<StandingRow> {
            standings(
                &StandingsInput {
                    divisions: &self.divisions,
                    scored: &self.scored,
                    entries: &self.entries,
                    teams: &self.teams,
                },
                s,
            )
        }
    }

    fn medals(gold: u32, silver: u32, bronze: u32) -> Medals {
        Medals {
            gold,
            silver,
            bronze,
            festival: 0,
        }
    }

    fn row(label: &str, m: Medals, points: u32) -> StandingRow {
        StandingRow {
            label: label.into(),
            medals: m,
            points,
        }
    }

    #[test]
    fn medals_count_by_gold_silver_bronze() {
        // Entry order in a four-entrant division: gold, bronze, silver, bronze.
        let mut f = Fixture::new();
        f.bracket(1, 2, &["a", "", "c", ""]);
        f.bracket(2, 2, &["", "b", "c", ""]);
        f.bracket(3, 2, &["", "", "c", ""]);
        f.bracket(4, 2, &["", "", "b", ""]);
        assert_eq!(
            f.run(&settings()),
            vec![
                row("a", medals(1, 0, 0), 0),
                row("c", medals(0, 3, 0), 0),
                row("b", medals(0, 1, 1), 0),
                row("", medals(3, 0, 7), 0),
            ]
        );
    }

    #[test]
    fn small_divisions_do_not_count_and_the_threshold_is_a_setting() {
        let mut f = Fixture::new();
        f.bracket(1, 2, &["a", "b", "c"]);
        assert!(f.run(&settings()).is_empty());
        let s = StandingsSettings {
            medal_min_entrants: 3,
            points: vec![PlacePoints {
                place: 1,
                points: 4,
            }],
            ..settings()
        };
        assert_eq!(
            f.run(&s),
            vec![
                row("a", medals(1, 0, 0), 4),
                row("c", medals(0, 1, 0), 0),
                row("b", medals(0, 0, 1), 0),
            ]
        );
    }

    #[test]
    fn team_medal_counts_once() {
        let mut f = Fixture::new();
        f.teams = (1..=4)
            .map(|i| Team {
                id: TeamId(i),
                delegation_id: DelegationId(1),
                mode: Mode::Team,
                name: "Команда".into(),
                sex: Some(Sex::Male),
                age: None,
                qual: None,
                disciplines: BTreeSet::from([Discipline::Tul]),
                members: Vec::new(),
                affiliation: Affiliation {
                    federation: String::new(),
                    club: if i == 1 { "t" } else { "u" }.into(),
                    ..Affiliation::default()
                },
            })
            .collect();
        let mut d = division(
            9,
            (1..=4).map(|i| Participant::Team(TeamId(i))).collect(),
            DivisionFormat::Bracket,
        );
        d.mode = Mode::Team;
        let mut b = Bracket::empty(2);
        for (n, e) in d.entrants.iter().enumerate() {
            let slot = SlotRef {
                round: 2,
                position: n as u32,
            };
            b.place_entrant(slot, e.id).unwrap();
        }
        play_out(&mut b);
        f.divisions.push((d, b));
        assert_eq!(
            f.run(&settings()),
            vec![row("t", medals(1, 0, 0), 0), row("u", medals(0, 1, 2), 0)]
        );
    }

    #[test]
    fn points_table_is_configurable() {
        let s = StandingsSettings {
            order: StandingsOrder::Points,
            points: vec![
                PlacePoints {
                    place: 1,
                    points: 10,
                },
                PlacePoints {
                    place: 2,
                    points: 7,
                },
                PlacePoints {
                    place: 3,
                    points: 5,
                },
                PlacePoints {
                    place: 5,
                    points: 2,
                },
            ],
            ..settings()
        };
        let mut f = Fixture::new();
        f.bracket(1, 3, &["c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8"]);
        assert_eq!(
            f.run(&s),
            vec![
                row("c1", medals(1, 0, 0), 10),
                row("c5", medals(0, 1, 0), 7),
                row("c3", medals(0, 0, 1), 5),
                row("c7", medals(0, 0, 1), 5),
                row("c2", medals(0, 0, 0), 2),
                row("c4", medals(0, 0, 0), 2),
                row("c6", medals(0, 0, 0), 2),
                row("c8", medals(0, 0, 0), 2),
            ]
        );
    }

    #[test]
    fn scored_events_use_their_own_placings() {
        // Totals 10, 9, 8, 7, 5 place 1 to 5; f scores 0 and is Eliminated; g withdrew unstarted.
        let mut f = Fixture::new();
        let entries = athletes(7, &["a", "b", "c", "d", "e", "f", "g"]);
        let mut d = athlete_division(7, &entries);
        d.discipline = Discipline::PowerMeter;
        d.format = DivisionFormat::ScoredList;
        let ids: Vec<DivisionEntryId> = d.entrants.iter().map(|e| e.id).collect();
        let mut list = ScoredList::from_order(
            ScoredFormat::five_strikes(),
            TiedThird::ShareTwoBronzes,
            &ids,
        );
        for (id, total) in ids.iter().zip([10, 9, 8, 7, 5, 0]) {
            for strike_no in 1..=5u8 {
                let points = if strike_no == 1 { total } else { 0 };
                list.set_strike(*id, 1, strike_no, StrikeResult::Points(points))
                    .unwrap();
            }
        }
        list.withdraw(ids[6]).unwrap();
        let placings = list.placings();
        assert_eq!(placings[5].place, Some(crate::Place::Eliminated));
        assert_eq!(placings[6].place, Some(crate::Place::Withdrawn));
        f.scored.push((d, list));
        f.entries = entries;
        let s = StandingsSettings {
            points: vec![
                PlacePoints {
                    place: 4,
                    points: 3,
                },
                PlacePoints {
                    place: 5,
                    points: 2,
                },
            ],
            ..settings()
        };
        assert_eq!(
            f.run(&s),
            vec![
                row("a", medals(1, 0, 0), 0),
                row("b", medals(0, 1, 0), 0),
                row("c", medals(0, 0, 1), 0),
                row("d", medals(0, 0, 0), 3),
                row("e", medals(0, 0, 0), 2),
            ]
        );
    }

    #[test]
    fn labels_keep_the_original_spelling() {
        let mut f = Fixture::new();
        f.bracket(1, 2, &["", "", "", ""]);
        f.entries[0].affiliation.coach = "Семёнов И.И.".into();
        f.entries[1].affiliation.coach = "Орлов А.А.".into();
        f.entries[2].affiliation.coach = "Семенов  И.И.".into();
        f.entries[3].affiliation.coach = "Орлов А.А.".into();
        let s = StandingsSettings {
            level: SeparationLevel::Coach,
            ..settings()
        };
        assert_eq!(
            f.run(&s),
            vec![
                row("Семёнов И.И.", medals(1, 1, 0), 0),
                row("Орлов А.А.", medals(0, 0, 2), 0),
            ]
        );
    }

    #[test]
    fn club_and_region_label_joins_both() {
        let mut f = Fixture::new();
        f.bracket(1, 2, &["Барс", "", "", ""]);
        f.entries[0].affiliation.region = "Мордовия".into();
        let s = StandingsSettings {
            level: SeparationLevel::ClubAndRegion,
            ..settings()
        };
        assert_eq!(
            f.run(&s),
            vec![
                row("Мордовия / Барс", medals(1, 0, 0), 0),
                row("", medals(0, 1, 2), 0)
            ]
        );
    }

    #[test]
    fn unknown_affiliation_sorts_last() {
        let mut f = Fixture::new();
        f.bracket(1, 2, &["", "b", "", "c"]);
        assert_eq!(
            f.run(&settings()),
            vec![
                row("b", medals(0, 0, 1), 0),
                row("c", medals(0, 0, 1), 0),
                row("", medals(1, 1, 0), 0),
            ]
        );
    }

    /// Eight entrants in two festival parts, red winning every bout.
    fn festival(id: i64, clubs: &[&str]) -> (Division, Bracket, Vec<AthleteEntry>) {
        let entries = athletes(id, clubs);
        let d = athlete_division(id, &entries);
        let drawn: Vec<DrawEntrant> = d
            .entrants
            .iter()
            .map(|e| DrawEntrant {
                id: e.id,
                key: None,
                seed: None,
            })
            .collect();
        let (mut b, _, _) = crate::draw_festival(&drawn, 1).unwrap();
        play_out(&mut b);
        (d, b, entries)
    }

    /// Both clubs end on one gold and one silver; Бета also holds more festival medals.
    fn festival_fixture() -> Fixture {
        let mut f = Fixture::new();
        for (id, gold_club, silver_club) in [(1, "Альфа", "Бета"), (2, "Бета", "Альфа")]
        {
            let (d, b, mut entries) = festival(id, &["Бета"; 8]);
            let table = crate::places(&b);
            for (e, de) in entries.iter_mut().zip(&d.entrants) {
                e.affiliation.club = match table.get(&de.id) {
                    Some(crate::Place::Exact(1)) => gold_club,
                    Some(crate::Place::Exact(2)) => silver_club,
                    _ => "Бета",
                }
                .into();
            }
            f.divisions.push((d, b));
            f.entries.extend(entries);
        }
        f
    }

    #[test]
    fn festival_medals_are_ignored_by_default() {
        let rows = festival_fixture().run(&settings());
        assert!(rows.iter().all(|r| r.medals.festival == 0));
        assert_eq!(rows[0].label, "Альфа");
        assert_eq!(rows[1].label, "Бета");
    }

    #[test]
    fn festival_medals_count_and_sort_after_bronze() {
        let s = StandingsSettings {
            count_festival_medals: true,
            ..settings()
        };
        let rows = festival_fixture().run(&s);
        let total: u32 = rows.iter().map(|r| r.medals.festival).sum();
        assert_eq!(total, 16);
        assert_eq!(rows[0].label, "Бета");
        assert!(rows[0].medals.festival > rows[1].medals.festival);
        let top3 = |r: &StandingRow| (r.medals.gold, r.medals.silver, r.medals.bronze);
        assert_eq!(top3(&rows[0]), top3(&rows[1]));
        assert_eq!(rows[0].points, 0);
    }

    #[test]
    fn a_gold_outranks_any_number_of_festival_medals() {
        let mut f = Fixture::new();
        let (d, b, mut entries) = festival(1, &["Бета"; 8]);
        let table = crate::places(&b);
        for (e, de) in entries.iter_mut().zip(&d.entrants) {
            if table.get(&de.id) == Some(&crate::Place::Exact(1)) {
                e.affiliation.club = "Альфа".into();
            }
        }
        f.divisions.push((d, b));
        f.entries = entries;
        let s = StandingsSettings {
            count_festival_medals: true,
            ..settings()
        };
        let rows = f.run(&s);
        assert_eq!(rows[0].label, "Альфа");
        assert!(rows[1].medals.festival > rows[0].medals.festival);
    }

    #[test]
    fn festival_medals_respect_the_entrant_threshold() {
        let mut f = Fixture::new();
        let (d, b, entries) = festival(1, &["Альфа"; 3]);
        f.divisions.push((d, b));
        f.entries = entries;
        let s = StandingsSettings {
            count_festival_medals: true,
            ..settings()
        };
        assert!(f.run(&s).is_empty());
    }
}
