//! Read-only results, computed by the core from a single committed database snapshot.

use std::collections::BTreeMap;
use std::path::Path;

use champ_core::{
    places, standings, Discipline, DivisionEntryId, DivisionState, Participant, Place, PlacePoints,
    SeparationLevel, StandingRow, StandingsInput, StandingsOrder, TulFormat,
};
use champ_mat::{category_label, Lang};
use champ_store::{ReportOfficials, ResultsDivision, ResultsSnapshot, Store};
use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultsReport {
    pub tournament: String,
    pub officials: ReportOfficials,
    pub provisional: bool,
    pub divisions: Vec<ResultsCategory>,
    pub standings: Vec<StandingRow>,
    pub standings_settings: ResultsStandingsSettings,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultsStandingsSettings {
    pub order: StandingsOrder,
    pub level: SeparationLevel,
    pub medal_min_entrants: u16,
    pub count_festival_medals: bool,
    pub points: Vec<PlacePoints>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultsCategory {
    pub id: String,
    pub code: Option<String>,
    pub label: String,
    pub state: DivisionState,
    pub is_festival: bool,
    pub can_export_brackets: bool,
    pub rows: Vec<ResultsRow>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultsRow {
    pub id: String,
    pub name: String,
    pub club: String,
    pub region: String,
    pub team: bool,
    pub place: Option<Place>,
    pub festival_medals: u32,
}

pub fn load(path: &Path, lang: Lang) -> Result<ResultsReport, String> {
    let snapshot = Store::open(path)
        .and_then(|store| store.load_results_snapshot())
        .map_err(|error| error.to_string())?;
    Ok(build(snapshot, lang))
}

pub(crate) fn is_festival(data: &ResultsDivision) -> bool {
    (data.division.discipline == Discipline::Tul && data.division.tul_format == TulFormat::Festival)
        || data
            .bracket
            .as_ref()
            .is_some_and(|bracket| bracket.festival.is_some())
}

pub(crate) fn division_state(data: &ResultsDivision) -> DivisionState {
    if let Some(bracket) = &data.bracket {
        return bracket.state();
    }
    let Some(list) = &data.scored else {
        return DivisionState::Draft;
    };
    let board = list.leaderboard();
    let needs_explicit_close = matches!(
        data.division.discipline,
        champ_core::Discipline::PowerMeter | champ_core::Discipline::ChildPower
    );
    if list.closed
        || (!needs_explicit_close
            && !board.is_empty()
            && board.iter().all(|row| row.finished || row.withdrawn)
            && list.placings().iter().all(|row| row.place.is_some())
            && list.required_rerounds().is_empty())
    {
        DivisionState::Finished
    } else if board
        .iter()
        .any(|row| row.strikes_done > 0 || row.withdrawn)
    {
        DivisionState::Running
    } else {
        DivisionState::Drawn
    }
}

pub(crate) fn build(snapshot: ResultsSnapshot, lang: Lang) -> ResultsReport {
    let mut brackets = Vec::new();
    let mut scored_lists = Vec::new();
    let mut divisions = Vec::new();
    for data in snapshot.divisions {
        let state = division_state(&data);
        let is_festival = is_festival(&data);
        let can_export_brackets = state == DivisionState::Finished
            && crate::secretary_bracket_png::has_public_image(&data);
        let division = data.division;
        let mut festival_medals = BTreeMap::<DivisionEntryId, u32>::new();
        let table = if let Some(bracket) = &data.bracket {
            for medal in bracket.festival_medals() {
                *festival_medals.entry(medal.entrant).or_default() += 1;
            }
            places(bracket)
        } else if let Some(list) = &data.scored {
            list.placings()
                .into_iter()
                .filter_map(|p| p.place.map(|v| (p.id, v)))
                .collect()
        } else {
            BTreeMap::new()
        };
        let mut rows: Vec<_> = division
            .entrants
            .iter()
            .map(|entrant| {
                let details = match entrant.participant {
                    Participant::Athlete(id) => snapshot
                        .entries
                        .iter()
                        .find(|p| p.id == id)
                        .map(|p| (&p.full_name, &p.affiliation)),
                    Participant::Team(id) => snapshot
                        .teams
                        .iter()
                        .find(|p| p.id == id)
                        .map(|p| (&p.name, &p.affiliation)),
                };
                ResultsRow {
                    id: entrant.id.0.to_string(),
                    name: details
                        .map(|(name, _)| name.clone())
                        .unwrap_or_else(|| "—".into()),
                    club: details.map(|(_, a)| a.club.clone()).unwrap_or_default(),
                    region: details.map(|(_, a)| a.region.clone()).unwrap_or_default(),
                    team: matches!(entrant.participant, Participant::Team(_)),
                    place: table.get(&entrant.id).copied(),
                    festival_medals: festival_medals.get(&entrant.id).copied().unwrap_or(0),
                }
            })
            .collect();
        rows.sort_by(|a, b| {
            a.place
                .map(Place::sort_key)
                .unwrap_or(u16::MAX)
                .cmp(&b.place.map(Place::sort_key).unwrap_or(u16::MAX))
                .then(a.name.cmp(&b.name))
                .then(a.id.cmp(&b.id))
        });
        divisions.push(ResultsCategory {
            id: division.id.0.to_string(),
            code: division.code.clone(),
            label: {
                let mut plain = division.clone();
                plain.code = None;
                category_label(&plain, lang)
            },
            state,
            is_festival,
            can_export_brackets,
            rows,
        });
        if let Some(bracket) = data.bracket {
            brackets.push((division.clone(), bracket));
        }
        if let Some(list) = data.scored {
            scored_lists.push((division, list));
        }
    }
    let settings = snapshot.settings.standings;
    let standings = standings(
        &StandingsInput {
            divisions: &brackets,
            scored: &scored_lists,
            entries: &snapshot.entries,
            teams: &snapshot.teams,
        },
        &settings,
    );
    ResultsReport {
        tournament: snapshot.settings.name,
        officials: snapshot.officials,
        provisional: divisions.is_empty()
            || divisions.iter().any(|d| d.state != DivisionState::Finished),
        divisions,
        standings,
        standings_settings: ResultsStandingsSettings {
            order: settings.order,
            level: settings.level,
            medal_min_entrants: settings.medal_min_entrants,
            count_festival_medals: settings.count_festival_medals,
            points: settings.points,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_core::{
        Mode, ScoredFormat, ScoredList, Side, StrikeResult, Team, TeamId, TiedThird, WinMethod,
    };

    fn snapshot() -> ResultsSnapshot {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("results.champ");
        let input = serde_json::from_value(serde_json::json!({
            "name": "Results test", "date": {"year":2026,"month":11,"day":14},
            "signups": "Athlete A\tNorth\t2010\tM\t57\nAthlete B\tSouth\t2010\tM\t57\nAthlete C\tNorth\t2010\tM\t57\nAthlete D\tSouth\t2010\tM\t57"
        })).unwrap();
        crate::secretary::prepare(&path, input).unwrap();
        Store::open(&path).unwrap().load_results_snapshot().unwrap()
    }

    fn finish(snapshot: &mut ResultsSnapshot) {
        for data in &mut snapshot.divisions {
            if let Some(bracket) = &mut data.bracket {
                while let Some(key) = bracket.pending_bouts().first().copied() {
                    bracket
                        .decide(key, Side::Red, WinMethod::ManualEntry)
                        .unwrap();
                }
            }
        }
    }

    #[test]
    fn unfinished_report_keeps_every_entrant_and_does_not_invent_places() {
        let report = build(snapshot(), Lang::En);
        assert!(report.provisional);
        assert_eq!(
            report.divisions.iter().map(|d| d.rows.len()).sum::<usize>(),
            4
        );
        assert!(report
            .divisions
            .iter()
            .flat_map(|d| &d.rows)
            .all(|r| r.place.is_none()));
        assert!(report.standings.is_empty());
        let json = serde_json::to_value(report).unwrap();
        assert_eq!(json["standingsSettings"]["medalMinEntrants"], 4);
        assert!(json["divisions"][0]["id"].is_string());
        assert!(json["divisions"][0]["rows"][0]["id"].is_string());
        assert!(json["divisions"][0]["rows"][0].get("document").is_none());
    }

    #[test]
    fn completed_report_uses_core_places_and_settings_for_medals() {
        let mut data = snapshot();
        finish(&mut data);
        let report = build(data, Lang::En);
        assert!(!report.provisional);
        assert_eq!(report.divisions[0].rows[0].place, Some(Place::Exact(1)));
        assert_eq!(
            report.standings.iter().map(|r| r.medals.gold).sum::<u32>(),
            1
        );
        assert_eq!(
            report
                .standings
                .iter()
                .map(|r| r.medals.bronze)
                .sum::<u32>(),
            2
        );
        let mut data = snapshot();
        finish(&mut data);
        data.settings.standings.medal_min_entrants = 5;
        assert!(build(data, Lang::En).standings.is_empty());
    }

    #[test]
    fn team_is_one_result_and_one_medal_not_one_per_member() {
        let mut data = snapshot();
        finish(&mut data);
        let first = &data.entries[0];
        data.teams.push(Team {
            id: TeamId(1),
            delegation_id: first.delegation_id,
            mode: Mode::Team,
            name: "North team".into(),
            sex: None,
            age: None,
            qual: None,
            disciplines: first.disciplines.clone(),
            members: Vec::new(),
            affiliation: first.affiliation.clone(),
        });
        let champion = data.divisions[0]
            .bracket
            .as_ref()
            .map(places)
            .unwrap()
            .into_iter()
            .find(|(_, place)| *place == Place::Exact(1))
            .unwrap()
            .0;
        data.divisions[0]
            .division
            .entrants
            .iter_mut()
            .find(|e| e.id == champion)
            .unwrap()
            .participant = Participant::Team(TeamId(1));
        let report = build(data, Lang::En);
        assert!(report.divisions[0].rows[0].team);
        assert_eq!(report.divisions[0].rows[0].name, "North team");
        assert_eq!(
            report.standings.iter().map(|r| r.medals.gold).sum::<u32>(),
            1
        );
    }

    #[test]
    fn scored_tie_waiting_for_reround_is_provisional_then_finishes() {
        let mut data = snapshot();
        let ids: Vec<_> = data.divisions[0]
            .division
            .entrants
            .iter()
            .map(|e| e.id)
            .collect();
        let mut list = ScoredList::from_order(
            ScoredFormat {
                strikes: 1,
                strike_names: vec![],
            },
            TiedThird::ShareTwoBronzes,
            &ids,
        );
        for id in &ids {
            list.set_strike(*id, 1, 1, StrikeResult::Points(10))
                .unwrap();
        }
        data.divisions[0].bracket = None;
        data.divisions[0].scored = Some(list.clone());
        let report = build(data, Lang::En);
        assert!(report.provisional);
        assert_eq!(report.divisions[0].state, DivisionState::Running);
        assert!(report.divisions[0].rows.iter().all(|r| r.place.is_none()));
        let mut data = snapshot();
        for (i, id) in ids.iter().enumerate() {
            list.set_strike(*id, 1, 1, StrikeResult::Points(10 + i as u32))
                .unwrap();
        }
        data.divisions[0].bracket = None;
        data.divisions[0].scored = Some(list);
        let report = build(data, Lang::En);
        assert!(!report.provisional);
        assert_eq!(report.divisions[0].rows[0].place, Some(Place::Exact(1)));
    }

    #[test]
    fn a_sparring_category_with_a_saved_festival_tul_format_is_not_festival() {
        let mut data = snapshot();
        data.divisions[0].division.discipline =
            Discipline::Sparring(champ_core::SparringVariant::Standard);
        data.divisions[0].division.tul_format = TulFormat::Festival;
        assert!(!is_festival(&data.divisions[0]));
    }

    #[test]
    fn festival_medals_are_shown_but_only_counted_when_enabled() {
        for enabled in [false, true] {
            let mut data = snapshot();
            let drawn: Vec<_> = data.divisions[0]
                .division
                .entrants
                .iter()
                .map(|e| champ_core::DrawEntrant {
                    id: e.id,
                    key: None,
                    seed: None,
                })
                .collect();
            data.divisions[0].bracket = Some(champ_core::draw_festival(&drawn, 1).unwrap().0);
            data.settings.standings.count_festival_medals = enabled;
            finish(&mut data);
            let report = build(data, Lang::En);
            assert!(report.divisions[0].is_festival);
            assert_eq!(
                report.divisions[0]
                    .rows
                    .iter()
                    .map(|r| r.festival_medals)
                    .sum::<u32>(),
                4
            );
            assert_eq!(
                report
                    .standings
                    .iter()
                    .map(|r| r.medals.festival)
                    .sum::<u32>(),
                if enabled { 4 } else { 0 }
            );
        }
    }
}
