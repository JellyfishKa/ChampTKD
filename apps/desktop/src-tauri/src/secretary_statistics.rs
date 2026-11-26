//! Statistical facts from the same committed snapshot as the results report.
use std::{collections::BTreeMap, path::Path};

use champ_core::{Discipline, DivisionState, Medal, Participant};
use champ_mat::Lang;
use champ_store::{ResultsSnapshot, Store};
use serde::Serialize;

#[derive(Serialize)]
pub struct Statistics {
    pub tournament: String,
    pub categories: Vec<Category>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub id: String,
    pub code: Option<String>,
    pub label: String,
    pub state: DivisionState,
    pub mat: Option<u16>,
    pub discipline: &'static str,
    pub is_festival: bool,
    pub rows: Vec<Row>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: String,
    pub name: String,
    pub team: bool,
    pub athlete_ids: Vec<String>,
    pub club: String,
    pub region: String,
    pub federation: String,
    pub qualifications: Vec<u8>,
    pub sport_ranks: Vec<String>,
    pub medal: Option<Medal>,
    pub festival_medals: u32,
}

pub fn load(path: &Path, lang: Lang) -> Result<Statistics, String> {
    let snapshot = Store::open(path)
        .and_then(|store| store.load_results_snapshot())
        .map_err(|error| error.to_string())?;
    Ok(build(snapshot, lang))
}

fn discipline(value: Discipline) -> &'static str {
    match value {
        Discipline::Sparring(_) => "sparring",
        Discipline::Tul => "tul",
        Discipline::Traditional => "traditional",
        Discipline::Breaking => "breaking",
        Discipline::PowerMeter => "powerMeter",
        Discipline::ChildPower => "childPower",
        Discipline::SpecialTechnique => "specialTechnique",
    }
}

fn build(snapshot: ResultsSnapshot, lang: Lang) -> Statistics {
    let mut categories = BTreeMap::new();
    for data in &snapshot.divisions {
        let mut rows = BTreeMap::new();
        for entrant in &data.division.entrants {
            let (id, team, athletes, affiliation) = match entrant.participant {
                Participant::Athlete(id) => {
                    let athlete = snapshot.entries.iter().find(|entry| entry.id == id);
                    (
                        format!("athlete:{}", id.0),
                        false,
                        athlete.into_iter().collect::<Vec<_>>(),
                        athlete.map(|a| &a.affiliation),
                    )
                }
                Participant::Team(id) => {
                    let team = snapshot.teams.iter().find(|team| team.id == id);
                    let athletes = team
                        .into_iter()
                        .flat_map(|team| &team.members)
                        .filter_map(|member| {
                            snapshot
                                .entries
                                .iter()
                                .find(|entry| entry.id == member.entry_id)
                        })
                        .collect();
                    (
                        format!("team:{}", id.0),
                        true,
                        athletes,
                        team.map(|t| &t.affiliation),
                    )
                }
            };
            let mut qualifications: Vec<_> = athletes
                .iter()
                .filter_map(|a| a.qual_for(data.division.discipline).map(|q| q.index()))
                .collect();
            qualifications.sort_unstable();
            qualifications.dedup();
            let mut sport_ranks: Vec<_> = athletes
                .iter()
                .filter_map(|a| a.sport_rank.clone())
                .filter(|s| !s.trim().is_empty())
                .collect();
            sport_ranks.sort();
            sport_ranks.dedup();
            rows.insert(
                entrant.id.0.to_string(),
                Row {
                    id,
                    name: String::new(),
                    team,
                    athlete_ids: athletes.iter().map(|a| a.id.0.to_string()).collect(),
                    club: affiliation.map(|a| a.club.clone()).unwrap_or_default(),
                    region: affiliation.map(|a| a.region.clone()).unwrap_or_default(),
                    federation: affiliation
                        .map(|a| a.federation.clone())
                        .unwrap_or_default(),
                    qualifications,
                    sport_ranks,
                    medal: None,
                    festival_medals: 0,
                },
            );
        }
        categories.insert(
            data.division.id.0.to_string(),
            (data.mat, discipline(data.division.discipline), rows),
        );
    }
    let report = crate::secretary_reports::build(snapshot, lang);
    Statistics {
        tournament: report.tournament,
        categories: report
            .divisions
            .into_iter()
            .map(|category| {
                let (mat, discipline, mut details) = categories
                    .remove(&category.id)
                    .expect("same snapshot category");
                Category {
                    id: category.id,
                    code: category.code,
                    label: category.label,
                    state: category.state,
                    mat,
                    discipline,
                    is_festival: category.is_festival,
                    rows: category
                        .rows
                        .into_iter()
                        .map(|row| {
                            let mut detail =
                                details.remove(&row.id).expect("same snapshot entrant");
                            detail.name = row.name;
                            detail.medal = row.place.and_then(|place| place.medal());
                            detail.festival_medals = row.festival_medals;
                            detail
                        })
                        .collect(),
                }
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_core::{Mode, Qualification, Side, Team, TeamId, TeamMember, WinMethod};

    fn snapshot() -> ResultsSnapshot {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("statistics.champ");
        let input = serde_json::from_value(serde_json::json!({
            "name":"Stats", "date":{"year":2026,"month":11,"day":14},
            "signups":"A\tNorth\t2010\tM\t57\nB\tSouth\t2010\tM\t57\nC\tNorth\t2010\tM\t57\nD\tSouth\t2010\tM\t57"
        })).unwrap();
        crate::secretary::prepare(&path, input).unwrap();
        Store::open(&path).unwrap().load_results_snapshot().unwrap()
    }

    #[test]
    fn statistics_exposes_filters_and_stable_identities_without_private_documents() {
        let mut data = snapshot();
        let athlete_id = data.entries[0].id;
        data.entries[0].tech_qual = Qualification::dan(1);
        data.entries[0].sport_rank = Some("Rank A".into());
        data.entries[0].affiliation.federation = "Federation A".into();
        data.divisions[0].division.code = Some("10101".into());
        let stats = build(data, Lang::En);
        let category = &stats.categories[0];
        assert_eq!(category.code.as_deref(), Some("10101"));
        assert_eq!(category.mat, Some(1));
        assert_eq!(category.discipline, "sparring");
        let row = category
            .rows
            .iter()
            .find(|r| r.id == format!("athlete:{}", athlete_id.0))
            .unwrap();
        assert_eq!(row.qualifications, [10]);
        assert_eq!(row.federation, "Federation A");
        assert_eq!(row.sport_ranks, ["Rank A"]);
        assert_eq!(row.athlete_ids, [athlete_id.0.to_string()]);
        assert!(category.rows.iter().all(|row| row.medal.is_none()));
        let json = serde_json::to_value(&stats).unwrap();
        assert!(json["categories"][0]["rows"][0].get("document").is_none());
    }

    #[test]
    fn team_has_one_medal_and_lists_members_without_granting_each_a_medal() {
        let mut data = snapshot();
        let bracket = data.divisions[0].bracket.as_mut().unwrap();
        while let Some(key) = bracket.pending_bouts().first().copied() {
            bracket
                .decide(key, Side::Red, WinMethod::ManualEntry)
                .unwrap();
        }
        let champion = champ_core::places(bracket)
            .into_iter()
            .find(|(_, p)| p.medal() == Some(Medal::Gold))
            .unwrap()
            .0;
        let first = &data.entries[0];
        let members: Vec<_> = data
            .entries
            .iter()
            .take(2)
            .map(|e| TeamMember {
                entry_id: e.id,
                is_captain: e.id == first.id,
                is_reserve: false,
            })
            .collect();
        data.teams.push(Team {
            id: TeamId(1),
            delegation_id: first.delegation_id,
            mode: Mode::Pair,
            name: "Pair".into(),
            sex: None,
            age: None,
            qual: None,
            disciplines: first.disciplines.clone(),
            members,
            affiliation: first.affiliation.clone(),
        });
        data.divisions[0]
            .division
            .entrants
            .iter_mut()
            .find(|e| e.id == champion)
            .unwrap()
            .participant = Participant::Team(TeamId(1));
        let stats = build(data, Lang::En);
        let rows = &stats.categories[0].rows;
        let team = rows.iter().find(|row| row.team).unwrap();
        assert_eq!(team.athlete_ids.len(), 2);
        assert_eq!(team.id, "team:1");
        assert_eq!(team.medal, Some(Medal::Gold));
        assert_eq!(
            rows.iter()
                .filter(|row| row.medal == Some(Medal::Gold))
                .count(),
            1
        );
        assert_eq!(
            rows.iter()
                .filter(|row| row.medal == Some(Medal::Bronze))
                .count(),
            2
        );
    }
}
