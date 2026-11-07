//! Who stands behind a division entry id: the name and club the board shows.

use std::collections::HashMap;

use champ_core::{AthleteEntry, Delegation, Division, DivisionEntryId, Team};

/// Shown for an id the roster does not know.
const UNKNOWN_NAME: &str = "—";

pub struct Roster {
    by_id: HashMap<DivisionEntryId, champ_bout::Participant>,
    /// The entrants' draw numbers, once the division is drawn.
    draw_numbers: HashMap<DivisionEntryId, u16>,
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
        let draw_numbers = d
            .entrants
            .iter()
            .filter_map(|e| e.draw_number.map(|n| (e.id, n)))
            .collect();
        for e in &d.entrants {
            let found = match e.participant {
                champ_core::Participant::Athlete(id) => entries
                    .iter()
                    .find(|a| a.id == id)
                    .map(|a| (a.full_name.clone(), club_of(a.delegation_id))),
                champ_core::Participant::Team(id) => teams
                    .iter()
                    .find(|t| t.id == id)
                    .map(|t| (t.name.clone(), club_of(t.delegation_id))),
            };
            if let Some((name, club)) = found {
                by_id.insert(e.id, champ_bout::Participant { name, club });
            }
        }
        Roster {
            by_id,
            draw_numbers,
        }
    }

    /// The entrant's number from the draw; `None` before the draw or for an unknown id.
    pub fn draw_number(&self, id: DivisionEntryId) -> Option<u16> {
        self.draw_numbers.get(&id).copied()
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
