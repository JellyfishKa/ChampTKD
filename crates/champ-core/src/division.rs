//! Division: one competition group with its entrants, plus manual merge, split and move operations.

use serde::{Deserialize, Serialize};

use crate::{
    AgeRange, CategoryId, Discipline, DivisionEntryId, DivisionId, EntryId, Mode, QualRange,
    Reporting, RoundRules, ScoredFormat, Sex, TeamId, TulFormat, TulsPerMeeting, WeightClass,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Participant {
    Athlete(EntryId),
    Team(TeamId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DivisionFormat {
    Bracket,
    ScoredList,
}

/// Derived from the bracket and bouts, never stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DivisionState {
    Draft,
    Drawn,
    Running,
    Finished,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum DivisionError {
    #[error("division is not in draft state")]
    NotDraft,
    #[error("entrant not in division")]
    UnknownEntrant(DivisionEntryId),
    #[error("participant already in division")]
    AlreadyPresent(Participant),
    #[error("divisions differ in mode or discipline")]
    Incompatible,
    #[error("split would leave a side empty")]
    EmptySide,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DivisionEntry {
    pub id: DivisionEntryId,
    pub participant: Participant,
    pub draw_number: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Division {
    pub id: DivisionId,
    /// `None`: the UI derives the label from the attributes below.
    pub name: Option<String>,
    pub source_category: Option<CategoryId>,
    pub mode: Mode,
    pub discipline: Discipline,
    pub sex: Option<Sex>,
    pub age: Option<AgeRange>,
    pub qual: Option<QualRange>,
    pub weight: Option<WeightClass>,
    pub round_rules: Option<RoundRules>,
    pub format: DivisionFormat,
    pub reporting: Reporting,
    pub tuls_per_meeting: TulsPerMeeting,
    pub tul_format: TulFormat,
    pub scored_format: Option<ScoredFormat>,
    pub third_place_match: bool,
    pub entrants: Vec<DivisionEntry>,
    pub seq: u32,
}

impl Division {
    pub fn format_for(discipline: Discipline) -> DivisionFormat {
        if discipline.is_scored() {
            DivisionFormat::ScoredList
        } else {
            DivisionFormat::Bracket
        }
    }

    fn is_draft(&self) -> bool {
        self.entrants.iter().all(|e| e.draw_number.is_none())
    }

    fn has(&self, p: Participant) -> bool {
        self.entrants.iter().any(|e| e.participant == p)
    }

    /// Envelope of two divisions of the same mode and discipline; entrants of `a`, then `b`.
    pub fn merge(
        a: &Division,
        b: &Division,
        new_id: DivisionId,
    ) -> Result<Division, DivisionError> {
        if !a.is_draft() || !b.is_draft() {
            return Err(DivisionError::NotDraft);
        }
        if a.mode != b.mode || a.discipline != b.discipline {
            return Err(DivisionError::Incompatible);
        }
        if let Some(e) = b.entrants.iter().find(|e| a.has(e.participant)) {
            return Err(DivisionError::AlreadyPresent(e.participant));
        }
        let age = match (a.age, b.age) {
            (Some(x), Some(y)) => Some(AgeRange {
                from: x.from.min(y.from),
                to: x.to.zip(y.to).map(|(p, q)| p.max(q)),
            }),
            _ => None,
        };
        let qual = match (a.qual, b.qual) {
            (Some(x), Some(y)) => Some(QualRange {
                from: x.from.zip(y.from).map(|(p, q)| p.min(q)),
                to: x.to.zip(y.to).map(|(p, q)| p.max(q)),
            }),
            _ => None,
        };
        let weight = match (a.weight, b.weight) {
            (Some(x), Some(y)) => Some(WeightClass {
                over: x.over.zip(y.over).map(|(p, q)| p.min(q)),
                upto: x.upto.zip(y.upto).map(|(p, q)| p.max(q)),
            }),
            _ => None,
        };
        let reporting =
            if a.reporting == Reporting::Reporting || b.reporting == Reporting::Reporting {
                Reporting::Reporting
            } else {
                Reporting::NonReporting
            };
        Ok(Division {
            id: new_id,
            name: None,
            source_category: None,
            mode: a.mode,
            discipline: a.discipline,
            sex: if a.sex == b.sex { a.sex } else { None },
            age,
            qual,
            weight,
            round_rules: a.round_rules.clone(),
            format: a.format,
            reporting,
            tuls_per_meeting: a.tuls_per_meeting,
            tul_format: a.tul_format,
            scored_format: a.scored_format.clone(),
            third_place_match: a.third_place_match || b.third_place_match,
            entrants: a.entrants.iter().chain(&b.entrants).cloned().collect(),
            seq: a.seq,
        })
    }

    /// Returns `(self without the moved entrants, new division with them)`.
    pub fn split(
        &self,
        to_move: &[DivisionEntryId],
        new_id: DivisionId,
    ) -> Result<(Division, Division), DivisionError> {
        if !self.is_draft() {
            return Err(DivisionError::NotDraft);
        }
        if let Some(id) = to_move
            .iter()
            .find(|id| !self.entrants.iter().any(|e| e.id == **id))
        {
            return Err(DivisionError::UnknownEntrant(*id));
        }
        let (moved, kept): (Vec<_>, Vec<_>) = self
            .entrants
            .iter()
            .cloned()
            .partition(|e| to_move.contains(&e.id));
        if moved.is_empty() || kept.is_empty() {
            return Err(DivisionError::EmptySide);
        }
        let mut rest = self.clone();
        rest.entrants = kept;
        let mut new = self.clone();
        new.id = new_id;
        new.name = None;
        new.entrants = moved;
        Ok((rest, new))
    }

    pub fn add_participant(
        &mut self,
        p: Participant,
        id: DivisionEntryId,
    ) -> Result<(), DivisionError> {
        if !self.is_draft() {
            return Err(DivisionError::NotDraft);
        }
        if self.has(p) {
            return Err(DivisionError::AlreadyPresent(p));
        }
        self.entrants.push(DivisionEntry {
            id,
            participant: p,
            draw_number: None,
        });
        Ok(())
    }

    pub fn remove_entrant(&mut self, id: DivisionEntryId) -> Result<DivisionEntry, DivisionError> {
        if !self.is_draft() {
            return Err(DivisionError::NotDraft);
        }
        let i = self
            .entrants
            .iter()
            .position(|e| e.id == id)
            .ok_or(DivisionError::UnknownEntrant(id))?;
        Ok(self.entrants.remove(i))
    }
}

/// Moves one entrant between draft divisions; on error neither division changes.
pub fn move_entrant(
    from: &mut Division,
    to: &mut Division,
    id: DivisionEntryId,
    new_id: DivisionEntryId,
) -> Result<(), DivisionError> {
    if !from.is_draft() || !to.is_draft() {
        return Err(DivisionError::NotDraft);
    }
    let p = from
        .entrants
        .iter()
        .find(|e| e.id == id)
        .ok_or(DivisionError::UnknownEntrant(id))?
        .participant;
    to.add_participant(p, new_id)?;
    from.remove_entrant(id)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Qualification, SparringVariant, Weight};

    fn base(id: i64) -> Division {
        Division {
            id: DivisionId(id),
            name: Some("x".into()),
            source_category: Some(CategoryId(1)),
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
            format: DivisionFormat::Bracket,
            reporting: Reporting::NonReporting,
            tuls_per_meeting: TulsPerMeeting::One,
            tul_format: TulFormat::Standard,
            scored_format: None,
            third_place_match: false,
            entrants: vec![],
            seq: 0,
        }
    }

    fn entry(id: i64) -> DivisionEntry {
        DivisionEntry {
            id: DivisionEntryId(id),
            participant: Participant::Athlete(EntryId(id)),
            draw_number: None,
        }
    }

    fn with_entrants(mut d: Division, ids: &[i64]) -> Division {
        d.entrants = ids.iter().map(|&i| entry(i)).collect();
        d
    }

    fn q(n: u8) -> Qualification {
        Qualification::gup(n).unwrap()
    }

    fn wc(upto: u32) -> WeightClass {
        WeightClass {
            over: None,
            upto: Some(Weight::kg(upto)),
        }
    }

    #[test]
    fn merge_widens_ranges() {
        let mut a = base(1);
        a.weight = Some(wc(30));
        let mut b = base(2);
        b.weight = Some(wc(36));
        let m = Division::merge(&a, &b, DivisionId(9)).unwrap();
        assert_eq!(m.weight, Some(wc(36)));
        assert_eq!(m.id, DivisionId(9));
        assert_eq!(m.sex, Some(Sex::Male));

        let mut b = base(2);
        b.age = Some(AgeRange {
            from: 12,
            to: Some(13),
        });
        let m = Division::merge(&base(1), &b, DivisionId(9)).unwrap();
        assert_eq!(
            m.age,
            Some(AgeRange {
                from: 10,
                to: Some(13)
            })
        );

        let mut a = base(1);
        a.qual = Some(QualRange {
            from: Some(q(6)),
            to: Some(q(5)),
        });
        let mut b = base(2);
        b.qual = Some(QualRange {
            from: Some(q(4)),
            to: Some(q(3)),
        });
        let m = Division::merge(&a, &b, DivisionId(9)).unwrap();
        assert_eq!(
            m.qual,
            Some(QualRange {
                from: Some(q(6)),
                to: Some(q(3))
            })
        );

        // open top wins
        let mut a = base(1);
        a.weight = Some(wc(30));
        let mut b = base(2);
        b.weight = Some(WeightClass {
            over: Some(Weight::kg(30)),
            upto: None,
        });
        b.age = Some(AgeRange { from: 12, to: None });
        let m = Division::merge(&a, &b, DivisionId(9)).unwrap();
        assert_eq!(
            m.weight,
            Some(WeightClass {
                over: None,
                upto: None
            })
        );
        assert_eq!(m.age, Some(AgeRange { from: 10, to: None }));

        // an unrestricted side makes the result unrestricted
        let mut a = base(1);
        a.age = None;
        let m = Division::merge(&a, &base(2), DivisionId(9)).unwrap();
        assert_eq!(m.age, None);
    }

    #[test]
    fn merge_rejects_different_discipline() {
        let a = base(1);
        let mut b = base(2);
        b.discipline = Discipline::Tul;
        assert_eq!(
            Division::merge(&a, &b, DivisionId(9)),
            Err(DivisionError::Incompatible)
        );
        let mut c = base(3);
        c.discipline = Discipline::Sparring(SparringVariant::FullLight);
        assert_eq!(
            Division::merge(&a, &c, DivisionId(9)),
            Err(DivisionError::Incompatible)
        );
        let mut d = base(4);
        d.mode = Mode::Team;
        assert_eq!(
            Division::merge(&a, &d, DivisionId(9)),
            Err(DivisionError::Incompatible)
        );
    }

    #[test]
    fn merge_keeps_the_stricter_reporting() {
        let mut a = base(1);
        a.reporting = Reporting::Reporting;
        let b = base(2);
        let m = Division::merge(&a, &b, DivisionId(9)).unwrap();
        assert_eq!(m.reporting, Reporting::Reporting);
        let m = Division::merge(&b, &a, DivisionId(9)).unwrap();
        assert_eq!(m.reporting, Reporting::Reporting);
    }

    #[test]
    fn merge_takes_the_first_tul_format_and_split_copies_it() {
        let mut a = with_entrants(base(1), &[1, 2]);
        a.tul_format = TulFormat::Festival;
        let b = with_entrants(base(2), &[3]);
        let m = Division::merge(&a, &b, DivisionId(9)).unwrap();
        assert_eq!(m.tul_format, TulFormat::Festival);
        let m = Division::merge(&b, &a, DivisionId(9)).unwrap();
        assert_eq!(m.tul_format, TulFormat::Standard);

        let (rest, moved) = a.split(&[DivisionEntryId(2)], DivisionId(9)).unwrap();
        assert_eq!(rest.tul_format, TulFormat::Festival);
        assert_eq!(moved.tul_format, TulFormat::Festival);
    }

    #[test]
    fn merge_combines_entrants_and_resets_labels() {
        let mut a = with_entrants(base(1), &[1, 2]);
        a.third_place_match = true;
        let mut b = with_entrants(base(2), &[3]);
        b.sex = Some(Sex::Female);
        let m = Division::merge(&a, &b, DivisionId(9)).unwrap();
        let ids: Vec<_> = m.entrants.iter().map(|e| e.id.0).collect();
        assert_eq!(ids, vec![1, 2, 3]);
        assert_eq!(m.sex, None);
        assert!(m.third_place_match);
        assert_eq!(m.name, None);
        assert_eq!(m.source_category, None);

        let mut dup = with_entrants(base(2), &[2]);
        dup.entrants[0].id = DivisionEntryId(7);
        assert_eq!(
            Division::merge(&a, &dup, DivisionId(9)),
            Err(DivisionError::AlreadyPresent(Participant::Athlete(
                EntryId(2)
            )))
        );
    }

    #[test]
    fn split_keeps_all_entrants_once() {
        let d = with_entrants(base(1), &[1, 2, 3, 4, 5]);
        let (rest, moved) = d
            .split(&[DivisionEntryId(2), DivisionEntryId(4)], DivisionId(9))
            .unwrap();
        assert_eq!(rest.id, DivisionId(1));
        assert_eq!(moved.id, DivisionId(9));
        let r: Vec<_> = rest.entrants.iter().map(|e| e.id.0).collect();
        let m: Vec<_> = moved.entrants.iter().map(|e| e.id.0).collect();
        assert_eq!(r, vec![1, 3, 5]);
        assert_eq!(m, vec![2, 4]);
        assert_eq!(moved.name, None);
        assert_eq!(moved.age, d.age);

        let all: Vec<_> = d.entrants.iter().map(|e| e.id).collect();
        assert_eq!(d.split(&all, DivisionId(9)), Err(DivisionError::EmptySide));
        assert_eq!(d.split(&[], DivisionId(9)), Err(DivisionError::EmptySide));
        assert_eq!(
            d.split(&[DivisionEntryId(99)], DivisionId(9)),
            Err(DivisionError::UnknownEntrant(DivisionEntryId(99)))
        );
    }

    #[test]
    fn move_entrant_between_divisions() {
        let mut from = with_entrants(base(1), &[1, 2]);
        let mut to = with_entrants(base(2), &[3]);
        move_entrant(&mut from, &mut to, DivisionEntryId(2), DivisionEntryId(20)).unwrap();
        assert_eq!(from.entrants.len(), 1);
        assert_eq!(to.entrants.len(), 2);
        assert_eq!(to.entrants[1].id, DivisionEntryId(20));
        assert_eq!(to.entrants[1].participant, Participant::Athlete(EntryId(2)));
        assert_eq!(
            move_entrant(&mut from, &mut to, DivisionEntryId(99), DivisionEntryId(21)),
            Err(DivisionError::UnknownEntrant(DivisionEntryId(99)))
        );
        // already present in the target: nothing changes
        let mut to2 = with_entrants(base(3), &[1]);
        to2.entrants[0].id = DivisionEntryId(40);
        let before = (from.clone(), to2.clone());
        assert_eq!(
            move_entrant(&mut from, &mut to2, DivisionEntryId(1), DivisionEntryId(22)),
            Err(DivisionError::AlreadyPresent(Participant::Athlete(
                EntryId(1)
            )))
        );
        assert_eq!((from, to2), before);
    }

    #[test]
    fn add_and_remove_entrants() {
        let mut d = with_entrants(base(1), &[1]);
        d.add_participant(Participant::Athlete(EntryId(5)), DivisionEntryId(50))
            .unwrap();
        assert_eq!(
            d.add_participant(Participant::Athlete(EntryId(5)), DivisionEntryId(51)),
            Err(DivisionError::AlreadyPresent(Participant::Athlete(
                EntryId(5)
            )))
        );
        let e = d.remove_entrant(DivisionEntryId(50)).unwrap();
        assert_eq!(e.participant, Participant::Athlete(EntryId(5)));
        assert_eq!(
            d.remove_entrant(DivisionEntryId(50)),
            Err(DivisionError::UnknownEntrant(DivisionEntryId(50)))
        );
    }

    #[test]
    fn operations_refused_after_draw() {
        let mut drawn = with_entrants(base(1), &[1, 2, 3]);
        drawn.entrants[0].draw_number = Some(1);
        let draft = with_entrants(base(2), &[4, 5]);
        assert_eq!(
            Division::merge(&drawn, &draft, DivisionId(9)),
            Err(DivisionError::NotDraft)
        );
        assert_eq!(
            Division::merge(&draft, &drawn, DivisionId(9)),
            Err(DivisionError::NotDraft)
        );
        assert_eq!(
            drawn.split(&[DivisionEntryId(2)], DivisionId(9)),
            Err(DivisionError::NotDraft)
        );
        let mut to = draft.clone();
        assert_eq!(
            move_entrant(&mut drawn, &mut to, DivisionEntryId(2), DivisionEntryId(30)),
            Err(DivisionError::NotDraft)
        );
        let mut from = draft.clone();
        assert_eq!(
            move_entrant(
                &mut from,
                &mut drawn,
                DivisionEntryId(4),
                DivisionEntryId(30)
            ),
            Err(DivisionError::NotDraft)
        );
        assert_eq!(
            drawn.remove_entrant(DivisionEntryId(2)),
            Err(DivisionError::NotDraft)
        );
        assert_eq!(
            drawn.add_participant(Participant::Athlete(EntryId(77)), DivisionEntryId(77)),
            Err(DivisionError::NotDraft)
        );
    }
}
