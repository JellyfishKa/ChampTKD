//! Who stands behind a division entry id: the name and club the board shows.

use std::collections::{HashMap, HashSet};

use champ_core::{AthleteEntry, Delegation, Division, DivisionEntryId, Team};

/// Shown for an id the roster does not know.
const UNKNOWN_NAME: &str = "—";

pub struct Roster {
    by_id: HashMap<DivisionEntryId, champ_bout::Participant>,
    /// The entrants' draw numbers, once the division is drawn.
    draw_numbers: HashMap<DivisionEntryId, u16>,
    /// The entrants that are teams: their name is a team's, not a person's.
    teams: HashSet<DivisionEntryId>,
    coaches: HashMap<DivisionEntryId, String>,
    regions: HashMap<DivisionEntryId, String>,
}

impl Roster {
    /// Names are as stored; the club is the delegation's club, else its region.
    pub fn build(
        d: &Division,
        entries: &[AthleteEntry],
        teams: &[Team],
        delegations: &[Delegation],
    ) -> Roster {
        let club_of = |id: champ_core::DelegationId| -> String {
            delegations
                .iter()
                .find(|x| x.id == id)
                .map(|x| {
                    if x.affiliation.club.is_empty() {
                        x.affiliation.region.clone()
                    } else {
                        x.affiliation.club.clone()
                    }
                })
                .unwrap_or_default()
        };
        let mut by_id = HashMap::new();
        let mut coaches = HashMap::new();
        let mut regions = HashMap::new();
        let draw_numbers = d
            .entrants
            .iter()
            .filter_map(|e| e.draw_number.map(|n| (e.id, n)))
            .collect();
        let team_ids = d
            .entrants
            .iter()
            .filter(|e| matches!(e.participant, champ_core::Participant::Team(_)))
            .map(|e| e.id)
            .collect();
        for e in &d.entrants {
            let region = match e.participant {
                champ_core::Participant::Athlete(id) => entries
                    .iter()
                    .find(|a| a.id == id)
                    .map(|a| (&a.affiliation.region, a.delegation_id)),
                champ_core::Participant::Team(id) => teams
                    .iter()
                    .find(|a| a.id == id)
                    .map(|a| (&a.affiliation.region, a.delegation_id)),
            }
            .map(|(region, delegation)| {
                if region.is_empty() {
                    delegations
                        .iter()
                        .find(|d| d.id == delegation)
                        .map(|d| d.affiliation.region.clone())
                        .unwrap_or_default()
                } else {
                    region.clone()
                }
            })
            .unwrap_or_default();
            regions.insert(e.id, region);
            let found = match e.participant {
                champ_core::Participant::Athlete(id) => {
                    entries.iter().find(|a| a.id == id).map(|a| {
                        (
                            a.full_name.clone(),
                            club_of(a.delegation_id),
                            a.delegation_id,
                            a.affiliation.coach.clone(),
                        )
                    })
                }
                champ_core::Participant::Team(id) => teams.iter().find(|t| t.id == id).map(|t| {
                    (
                        t.name.clone(),
                        club_of(t.delegation_id),
                        t.delegation_id,
                        t.affiliation.coach.clone(),
                    )
                }),
            };
            if let Some((name, club, delegation, coach)) = found {
                let coach = if coach.trim().is_empty() {
                    delegations
                        .iter()
                        .find(|d| d.id == delegation)
                        .map(|d| d.affiliation.coach.clone())
                        .unwrap_or_default()
                } else {
                    coach
                };
                coaches.insert(e.id, coach);
                by_id.insert(e.id, champ_bout::Participant { name, club });
            }
        }
        Roster {
            by_id,
            draw_numbers,
            teams: team_ids,
            coaches,
            regions,
        }
    }

    /// The entrant's number from the draw; `None` before the draw or for an unknown id.
    pub fn draw_number(&self, id: DivisionEntryId) -> Option<u16> {
        self.draw_numbers.get(&id).copied()
    }

    /// Whether the entrant is a team.
    pub fn is_team(&self, id: DivisionEntryId) -> bool {
        self.teams.contains(&id)
    }

    pub fn coach(&self, id: DivisionEntryId) -> String {
        self.coaches.get(&id).cloned().unwrap_or_default()
    }

    pub fn region(&self, id: DivisionEntryId) -> String {
        self.regions.get(&id).cloned().unwrap_or_default()
    }

    /// Unknown id: name "—", club empty, never a panic.
    pub fn participant(&self, id: DivisionEntryId) -> champ_bout::Participant {
        self.by_id
            .get(&id)
            .cloned()
            .unwrap_or_else(|| champ_bout::Participant {
                name: UNKNOWN_NAME.to_string(),
                club: String::new(),
            })
    }
}
