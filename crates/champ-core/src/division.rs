//! Division: one competition group with its entrants, plus manual merge, split and move operations.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    draw, draw_festival, Affiliation, AgeRange, BoutKey, Bracket, BracketError, CategoryId,
    Discipline, DivisionEntryId, DivisionId, DrawEntrant, DrawMode, DrawReport, EntryId, Mode,
    QualRange, Reporting, RoundRules, ScoredFormat, Sex, SlotRef, TeamId, TulCountChange,
    TulCountScope, TulFormat, TulsPerMeeting, WeightClass,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StageFrom {
    LastRounds,
    AfterRounds,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum StageFormat {
    Tul {
        from: StageFrom,
        count: u8,
        tuls: TulsPerMeeting,
    },
    Sparring {
        from: StageFrom,
        count: u8,
        rounds: u8,
        round_seconds: u16,
    },
}

impl StageFormat {
    fn boundary(self) -> (StageFrom, u8) {
        match self {
            Self::Tul { from, count, .. } | Self::Sparring { from, count, .. } => (from, count),
        }
    }
}

/// One rule keeps the original wire format. Multiple rules are a flat list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageSchedule(Vec<StageFormat>);

impl StageSchedule {
    pub fn new(stages: Vec<StageFormat>) -> Result<Self, &'static str> {
        let first = stages.first().ok_or("empty stage schedule")?;
        let mut seen = [0u32; 2];
        for stage in &stages {
            if std::mem::discriminant(stage) != std::mem::discriminant(first) {
                return Err("mixed disciplines in stage schedule");
            }
            if let StageFormat::Sparring {
                rounds,
                round_seconds,
                ..
            } = *stage
            {
                if rounds == 0 || round_seconds == 0 {
                    return Err("invalid sparring stage rules");
                }
            }
            let (from, count) = stage.boundary();
            if !(1..=31).contains(&count) {
                return Err("invalid stage boundary");
            }
            let mask = &mut seen[from as usize];
            if *mask & (1 << count) != 0 {
                return Err("duplicate stage boundary");
            }
            *mask |= 1 << count;
        }
        Ok(Self(stages))
    }

    pub fn stages(&self) -> &[StageFormat] {
        &self.0
    }

    pub fn is_multiple(&self) -> bool {
        self.0.len() > 1
    }

    fn at(&self, bracket: &Bracket, key: BoutKey) -> Option<StageFormat> {
        let round = match key {
            BoutKey::Main { round, .. } => round,
            BoutKey::ThirdPlace => 1,
        };
        // Only the most recent boundary of each kind can win. Compare the number of
        // real levels preceding that named stage with the number skipped from the start.
        let named = self
            .0
            .iter()
            .copied()
            .filter_map(|s| match s.boundary() {
                (StageFrom::LastRounds, count) if round <= count => Some((count, s)),
                _ => None,
            })
            .min_by_key(|&(count, _)| count);
        if !self
            .0
            .iter()
            .any(|s| s.boundary().0 == StageFrom::AfterRounds)
        {
            return named.map(|(_, stage)| stage);
        }
        let limit = named.map_or(u8::MAX, |(count, _)| count);
        let mut preceding = 0;
        let mut earlier = 0;
        for level in bracket.earlier_rounds(round) {
            earlier += 1;
            if level > limit {
                preceding += 1;
            }
        }
        self.0
            .iter()
            .copied()
            .filter_map(|s| match s.boundary() {
                (StageFrom::AfterRounds, count) if count <= earlier && count > preceding => {
                    Some((count, s))
                }
                _ => None,
            })
            .max_by_key(|&(count, _)| count)
            .or(named)
            .map(|(_, stage)| stage)
    }
}

impl Serialize for StageSchedule {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0.as_slice() {
            [one] => one.serialize(serializer),
            many => many.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for StageSchedule {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            One(StageFormat),
            Many(Vec<StageFormat>),
        }
        Self::new(match Wire::deserialize(deserializer)? {
            Wire::One(stage) => vec![stage],
            Wire::Many(stages) => stages,
        })
        .map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Division {
    pub id: DivisionId,
    /// Public DPPNN category code; independent of the database identifier and name.
    #[serde(default)]
    pub code: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_format: Option<StageSchedule>,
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
    /// Stage default. A journalled count from `Bracket::tuls_for` takes precedence.
    pub fn tuls_at(&self, bracket: &Bracket, key: BoutKey) -> TulsPerMeeting {
        match self.stage_format.as_ref().and_then(|s| s.at(bracket, key)) {
            Some(StageFormat::Tul { tuls, .. }) if self.discipline == Discipline::Tul => tuls,
            _ => self.tuls_per_meeting,
        }
    }

    pub fn round_rules_at(&self, bracket: &Bracket, key: BoutKey) -> Option<RoundRules> {
        if let Some(StageFormat::Sparring {
            rounds,
            round_seconds,
            ..
        }) = self.stage_format.as_ref().and_then(|s| s.at(bracket, key))
        {
            if matches!(self.discipline, Discipline::Sparring(_)) {
                return Some(RoundRules {
                    rounds,
                    round_seconds,
                    break_seconds: self.round_rules.as_ref().map_or(60, |r| r.break_seconds),
                    tie_break: self
                        .round_rules
                        .as_ref()
                        .map(|r| r.tie_break)
                        .unwrap_or_default(),
                });
            }
        }
        self.round_rules.clone()
    }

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
            code: None,
            name: None,
            source_category: None,
            mode: a.mode,
            discipline: a.discipline,
            sex: if a.sex == b.sex { a.sex } else { None },
            age,
            qual,
            weight,
            round_rules: a.round_rules.clone(),
            stage_format: a.stage_format.clone(),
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
        new.code = None;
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

/// Moves one entrant between draft divisions of the same mode and discipline; on error neither
/// division changes.
pub fn move_entrant(
    from: &mut Division,
    to: &mut Division,
    id: DivisionEntryId,
    new_id: DivisionEntryId,
) -> Result<(), DivisionError> {
    if !from.is_draft() || !to.is_draft() {
        return Err(DivisionError::NotDraft);
    }
    if from.mode != to.mode || from.discipline != to.discipline {
        return Err(DivisionError::Incompatible);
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

/// What `draw_division` gives. `dropped_tul_changes`: rows of the earlier journal that do not carry
/// over: those for a bout, whose pair is gone, and those for a round the new depth does not have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DivisionDraw {
    pub bracket: Bracket,
    pub numbers: Vec<(DivisionEntryId, u16)>,
    pub report: DrawReport,
    pub dropped_tul_changes: Vec<TulCountChange>,
}

/// Draws a division by its own settings: `draw_festival` for a festival tul, otherwise `draw`. The
/// third-place setting is applied where the bracket has semifinals; a small bracket simply has no
/// such bout. `previous`: the bracket this redraw replaces, whose division and round rows of the tul
/// journal carry over with their `seq`.
pub fn draw_division(
    d: &Division,
    entrants: &[DrawEntrant],
    mode: DrawMode,
    seed: u64,
    previous: Option<&Bracket>,
) -> Result<DivisionDraw, BracketError> {
    draw_division_inner(d, entrants, mode, seed, previous, None)
}

/// Draws a spread bracket using coach, club and federation/region in that order.
/// Legacy mode keeps its historical layout and ignores the additional affiliation criteria.
pub fn draw_division_with_affiliations(
    d: &Division,
    entrants: &[DrawEntrant],
    mode: DrawMode,
    seed: u64,
    previous: Option<&Bracket>,
    affiliations: &BTreeMap<DivisionEntryId, &Affiliation>,
) -> Result<DivisionDraw, BracketError> {
    draw_division_inner(d, entrants, mode, seed, previous, Some(affiliations))
}

fn draw_division_inner(
    d: &Division,
    entrants: &[DrawEntrant],
    mode: DrawMode,
    seed: u64,
    previous: Option<&Bracket>,
    affiliations: Option<&BTreeMap<DivisionEntryId, &Affiliation>>,
) -> Result<DivisionDraw, BracketError> {
    let festival = d.discipline == Discipline::Tul && d.tul_format == TulFormat::Festival;
    let drawn = if festival {
        draw_festival(entrants, seed)?
    } else {
        draw(entrants, mode, seed)?
    };
    let (mut bracket, numbers, report) =
        if let Some(affiliations) = affiliations.filter(|_| mode == DrawMode::Spread) {
            crate::bracket::hierarchy::improve_draw(drawn, entrants, affiliations, seed)?
        } else {
            drawn
        };
    if d.third_place_match {
        match bracket.set_third_place_match(true) {
            Ok(()) | Err(BracketError::NoSemifinals) => {}
            Err(refused) => return Err(refused),
        }
    }
    let depth = bracket.depth;
    let (carried, dropped_tul_changes) = previous
        .iter()
        .flat_map(|earlier| earlier.tul_changes.iter().cloned())
        .partition(|change| match change.scope {
            TulCountScope::Division => true,
            TulCountScope::Round(round) => (1..=depth).contains(&round),
            TulCountScope::Bout(_) => false,
        });
    bracket.tul_changes = carried;
    Ok(DivisionDraw {
        bracket,
        numbers,
        report,
        dropped_tul_changes,
    })
}

/// An edit of a drawn division that has to reach both the division and its bracket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum DrawnEditError {
    #[error(transparent)]
    Division(#[from] DivisionError),
    #[error(transparent)]
    Bracket(#[from] BracketError),
}

/// A late entrant in both the bracket and the division, with the draw number above the highest. On
/// error neither changes. A division whose third-place bout had no semifinals to stand on gets it as
/// soon as the bracket can hold it.
pub fn add_late_entrant(
    d: &mut Division,
    b: &mut Bracket,
    p: Participant,
    id: DivisionEntryId,
) -> Result<SlotRef, DrawnEditError> {
    if d.has(p) {
        return Err(DivisionError::AlreadyPresent(p).into());
    }
    let slot = b.add_entrant(id)?;
    if d.third_place_match && b.third_place.is_none() {
        // Only `NoSemifinals` can come back, and then the next late entrant asks again.
        let _ = b.set_third_place_match(true);
    }
    let highest = d.entrants.iter().filter_map(|e| e.draw_number).max();
    d.entrants.push(DivisionEntry {
        id,
        participant: p,
        draw_number: Some(highest.unwrap_or(0).saturating_add(1)),
    });
    Ok(slot)
}

/// Takes an entrant out of both the bracket, under the rules of `Bracket::remove_entrant`, and the
/// division. On error neither changes.
pub fn remove_drawn_entrant(
    d: &mut Division,
    b: &mut Bracket,
    id: DivisionEntryId,
    force: bool,
) -> Result<DivisionEntry, DrawnEditError> {
    let at = d
        .entrants
        .iter()
        .position(|e| e.id == id)
        .ok_or(DivisionError::UnknownEntrant(id))?;
    b.remove_entrant(id, force)?;
    Ok(d.entrants.remove(at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        places, BoutKey, Date, Place, Qualification, RoundStage, Side, SparringVariant, TimeOfDay,
        Timestamp, Weight, WinMethod,
    };

    fn base(id: i64) -> Division {
        Division {
            id: DivisionId(id),
            code: None,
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
            stage_format: None,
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

    // --- Drawing a division (ruling P47) ---

    fn draw_entrants(n: i64) -> Vec<DrawEntrant> {
        (1..=n)
            .map(|i| DrawEntrant {
                id: DivisionEntryId(i),
                key: None,
                seed: None,
            })
            .collect()
    }

    fn at() -> Timestamp {
        Timestamp {
            date: Date::new(2026, 11, 6).unwrap(),
            time: TimeOfDay::new(10, 0).unwrap(),
        }
    }

    fn change(b: &mut Bracket, scope: TulCountScope) {
        b.change_tul_count(
            scope,
            TulsPerMeeting::Two,
            at(),
            "Секретарь".into(),
            String::new(),
        )
        .unwrap();
    }

    fn tul(id: i64, format: TulFormat) -> Division {
        let mut d = base(id);
        d.discipline = Discipline::Tul;
        d.tul_format = format;
        d
    }

    fn tul_stage(from: StageFrom, count: u8, tuls: TulsPerMeeting) -> StageFormat {
        StageFormat::Tul { from, count, tuls }
    }

    #[test]
    fn stage_schedule_keeps_legacy_json_and_validates_every_boundary() {
        use StageFrom::{AfterRounds, LastRounds};
        use TulsPerMeeting::{One, Two};
        let legacy = serde_json::json!({"tul": {"from": "lastRounds", "count": 1, "tuls": "Two"}});
        let single = serde_json::from_value::<StageSchedule>(legacy.clone()).unwrap();
        assert!(!single.is_multiple());
        assert_eq!(single.stages(), &[tul_stage(LastRounds, 1, Two)]);
        assert_eq!(serde_json::to_value(single).unwrap(), legacy);
        let all: Vec<_> = (1..=31)
            .flat_map(|count| {
                [
                    tul_stage(LastRounds, count, One),
                    tul_stage(AfterRounds, count, Two),
                ]
            })
            .collect();
        let schedule = StageSchedule::new(all.clone()).unwrap();
        assert!(schedule.is_multiple());
        let json = serde_json::to_value(&schedule).unwrap();
        assert_eq!(json, serde_json::to_value(all).unwrap());
        assert_eq!(
            serde_json::from_value::<StageSchedule>(json).unwrap(),
            schedule
        );
        let sparring = StageFormat::Sparring {
            from: AfterRounds,
            count: 2,
            rounds: 1,
            round_seconds: 90,
        };
        for invalid in [
            vec![],
            vec![tul_stage(LastRounds, 0, One)],
            vec![tul_stage(AfterRounds, 32, One)],
            vec![tul_stage(LastRounds, 1, One), tul_stage(LastRounds, 1, Two)],
            vec![tul_stage(LastRounds, 1, One), sparring],
            vec![StageFormat::Sparring {
                from: AfterRounds,
                count: 2,
                rounds: 0,
                round_seconds: 90,
            }],
            vec![StageFormat::Sparring {
                from: AfterRounds,
                count: 2,
                rounds: 1,
                round_seconds: 0,
            }],
        ] {
            let json = serde_json::to_value(&invalid).unwrap();
            assert!(StageSchedule::new(invalid).is_err());
            assert!(serde_json::from_value::<StageSchedule>(json).is_err());
        }
        assert!(serde_json::from_value::<StageSchedule>(serde_json::json!([[legacy]])).is_err());
    }

    #[test]
    fn stage_schedule_sparring_quarterfinals_and_medal_bouts() {
        let mut d = base(1);
        d.round_rules = Some(RoundRules {
            rounds: 1,
            round_seconds: 60,
            break_seconds: 30,
            tie_break: Default::default(),
        });
        let stage = |count, round_seconds| StageFormat::Sparring {
            from: StageFrom::LastRounds,
            count,
            rounds: 2,
            round_seconds,
        };
        d.stage_format = Some(StageSchedule::new(vec![stage(1, 120), stage(3, 60)]).unwrap());
        let mut b = draw(&draw_entrants(16), DrawMode::Spread, 1).unwrap().0;
        b.set_third_place_match(true).unwrap();
        for key in b.scheduled_bouts() {
            let rules = d.round_rules_at(&b, key).unwrap();
            let expected = match key {
                BoutKey::Main { round: 4, .. } => (1, 60),
                BoutKey::Main { round: 2 | 3, .. } => (2, 60),
                BoutKey::Main { round: 1, .. } | BoutKey::ThirdPlace => (2, 120),
                _ => panic!("unexpected stage"),
            };
            assert_eq!((rules.rounds, rules.round_seconds), expected);
            assert_eq!(rules.break_seconds, 30);
        }
    }

    #[test]
    fn stage_schedule_named_boundary_wins_ties_but_a_later_real_round_can_supersede_it() {
        use StageFrom::{AfterRounds, LastRounds};
        use TulsPerMeeting::{One, Two};
        let mut d = tul(1, TulFormat::Standard);
        for n in [40, 50] {
            let mut b = draw(&draw_entrants(n), DrawMode::Legacy, 1).unwrap().0;
            b.set_third_place_match(true).unwrap();
            let mut rules = vec![
                tul_stage(AfterRounds, 2, One),
                tul_stage(LastRounds, 4, Two),
                tul_stage(AfterRounds, 4, One),
            ];
            for _ in 0..2 {
                d.stage_format = Some(StageSchedule::new(rules.clone()).unwrap());
                for key in b.scheduled_bouts() {
                    let expected = match key {
                        BoutKey::Main { round: 3 | 4, .. } => Two,
                        _ => One,
                    };
                    assert_eq!(d.tuls_at(&b, key), expected, "{n} entrants, {key:?}");
                }
                rules.reverse();
            }
            change(&mut b, TulCountScope::Bout(BoutKey::ThirdPlace));
            assert_eq!(
                b.tuls_for(BoutKey::ThirdPlace, d.tuls_at(&b, BoutKey::ThirdPlace)),
                Ok(Two)
            );
        }
    }

    #[test]
    fn stage_schedule_on_a_small_draw_uses_the_closest_reached_named_round() {
        use StageFrom::{AfterRounds, LastRounds};
        use TulsPerMeeting::{One, Two};
        let mut d = tul(1, TulFormat::Standard);
        d.stage_format = Some(
            StageSchedule::new(vec![
                tul_stage(LastRounds, 1, One),
                tul_stage(LastRounds, 3, Two),
                tul_stage(LastRounds, 4, One),
                tul_stage(AfterRounds, 1, Two),
            ])
            .unwrap(),
        );
        for n in [2, 3, 4] {
            let b = draw(&draw_entrants(n), DrawMode::Spread, 1).unwrap().0;
            for key in b.scheduled_bouts() {
                assert_eq!(
                    d.tuls_at(&b, key),
                    if matches!(key, BoutKey::Main { round: 1, .. }) {
                        One
                    } else {
                        Two
                    }
                );
            }
        }
    }

    #[test]
    fn stage_format_after_two_real_rounds_in_large_draws_with_byes() {
        for n in [40, 50] {
            for mode in [DrawMode::Legacy, DrawMode::Spread] {
                let mut d = tul(1, TulFormat::Standard);
                d.stage_format = Some(
                    StageSchedule::new(vec![StageFormat::Tul {
                        from: StageFrom::AfterRounds,
                        count: 2,
                        tuls: TulsPerMeeting::Two,
                    }])
                    .unwrap(),
                );
                let b = draw_division(&d, &draw_entrants(n), mode, 3, None)
                    .unwrap()
                    .bracket;
                let scheduled = b.scheduled_bouts();
                assert_eq!(scheduled.len(), n as usize - 1);
                let two = scheduled
                    .iter()
                    .filter(|&&key| d.tuls_at(&b, key) == TulsPerMeeting::Two)
                    .count();
                assert_eq!(two, 15, "last sixteen entrants in a draw of {n}");
                d.stage_format = Some(
                    StageSchedule::new(vec![StageFormat::Tul {
                        from: StageFrom::LastRounds,
                        count: 3,
                        tuls: TulsPerMeeting::Two,
                    }])
                    .unwrap(),
                );
                assert_eq!(
                    scheduled
                        .iter()
                        .filter(|&&key| d.tuls_at(&b, key) == TulsPerMeeting::Two)
                        .count(),
                    7
                );
            }
        }
    }

    #[test]
    fn stage_format_skips_empty_levels_and_respects_bout_overrides() {
        let mut b = Bracket::empty(5);
        for position in 0..4 {
            b.place_entrant_at(
                SlotRef { round: 2, position },
                DivisionEntryId(i64::from(position) + 1),
            )
            .unwrap();
        }
        b.set_third_place_match(true).unwrap();
        let mut d = tul(1, TulFormat::Standard);
        let gold = BoutKey::Main { round: 1, pair: 0 };
        let semi = BoutKey::Main { round: 2, pair: 0 };
        for from in [StageFrom::AfterRounds, StageFrom::LastRounds] {
            d.stage_format = Some(
                StageSchedule::new(vec![StageFormat::Tul {
                    from,
                    count: 1,
                    tuls: TulsPerMeeting::Two,
                }])
                .unwrap(),
            );
            assert_eq!(d.tuls_at(&b, semi), TulsPerMeeting::One);
            assert_eq!(d.tuls_at(&b, gold), TulsPerMeeting::Two);
            assert_eq!(d.tuls_at(&b, BoutKey::ThirdPlace), TulsPerMeeting::Two);
        }
        b.change_tul_count(
            TulCountScope::Bout(gold),
            TulsPerMeeting::One,
            at(),
            "A".into(),
            String::new(),
        )
        .unwrap();
        assert_eq!(
            b.tuls_for(gold, d.tuls_at(&b, gold)),
            Ok(TulsPerMeeting::One)
        );
    }

    #[test]
    fn stage_format_festival_uses_one_overall_final() {
        let mut d = tul(1, TulFormat::Festival);
        let b = draw_division(&d, &draw_entrants(5), DrawMode::Spread, 3, None)
            .unwrap()
            .bracket;
        for (from, count) in [(StageFrom::LastRounds, 1), (StageFrom::AfterRounds, 2)] {
            d.stage_format = Some(
                StageSchedule::new(vec![StageFormat::Tul {
                    from,
                    count,
                    tuls: TulsPerMeeting::Two,
                }])
                .unwrap(),
            );
            for key in b.scheduled_bouts() {
                assert_eq!(
                    d.tuls_at(&b, key) == TulsPerMeeting::Two,
                    b.bout_part(key).is_none()
                );
            }
        }
    }

    #[test]
    fn stage_format_sparring_preserves_the_base_break_and_tie_break() {
        let mut d = base(1);
        let old = serde_json::to_value(&d).unwrap();
        assert!(old.get("stage_format").is_none());
        assert_eq!(serde_json::from_value::<Division>(old).unwrap(), d);
        d.round_rules = Some(RoundRules {
            round_seconds: 60,
            rounds: 1,
            break_seconds: 30,
            tie_break: crate::SparringTieBreak::FirstTechniqueOnly,
        });
        d.stage_format = Some(
            StageSchedule::new(vec![StageFormat::Sparring {
                from: StageFrom::LastRounds,
                count: 1,
                rounds: 2,
                round_seconds: 90,
            }])
            .unwrap(),
        );
        let b = draw(&draw_entrants(4), DrawMode::Spread, 1).unwrap().0;
        assert_eq!(
            d.round_rules_at(&b, BoutKey::Main { round: 2, pair: 0 }),
            d.round_rules
        );
        let rules = d
            .round_rules_at(&b, BoutKey::Main { round: 1, pair: 0 })
            .unwrap();
        assert_eq!(
            (rules.rounds, rules.round_seconds, rules.break_seconds),
            (2, 90, 30)
        );
        assert_eq!(rules.tie_break, crate::SparringTieBreak::FirstTechniqueOnly);
        assert_eq!(
            serde_json::from_value::<Division>(serde_json::to_value(&d).unwrap()).unwrap(),
            d
        );
    }

    #[test]
    fn a_plain_division_draws_as_draw_does() {
        let entrants = draw_entrants(5);
        let (bracket, numbers, report) = draw(&entrants, DrawMode::Spread, 3).unwrap();
        let drawn = draw_division(&base(1), &entrants, DrawMode::Spread, 3, None).unwrap();
        assert_eq!(
            drawn,
            DivisionDraw {
                bracket,
                numbers,
                report,
                dropped_tul_changes: Vec::new(),
            }
        );
    }

    #[test]
    fn the_third_place_setting_reaches_the_bracket_and_the_places() {
        let mut d = base(1);
        d.third_place_match = true;
        let mut b = draw_division(&d, &draw_entrants(4), DrawMode::Spread, 3, None)
            .unwrap()
            .bracket;
        assert!(b.third_place.is_some());
        while let Some(&key) = b.pending_bouts().first() {
            b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
        }
        let given: Vec<Place> = places(&b).into_values().collect();
        assert!(given.contains(&Place::Exact(3)));
        assert!(given.contains(&Place::Exact(4)));
        assert!(!given.contains(&Place::SharedThird));
    }

    #[test]
    fn a_small_bracket_simply_has_no_third_place_bout() {
        let mut d = base(1);
        d.third_place_match = true;
        let b = draw_division(&d, &draw_entrants(2), DrawMode::Spread, 3, None)
            .unwrap()
            .bracket;
        assert_eq!(b.third_place, None);
        let mut festival = tul(2, TulFormat::Festival);
        festival.third_place_match = true;
        let b = draw_division(&festival, &draw_entrants(2), DrawMode::Spread, 3, None)
            .unwrap()
            .bracket;
        assert!(b.festival.is_some());
        assert_eq!(b.third_place, None);
    }

    #[test]
    fn only_a_festival_tul_draws_as_a_festival() {
        let entrants = draw_entrants(9);
        let festival = draw_division(
            &tul(1, TulFormat::Festival),
            &entrants,
            DrawMode::Legacy,
            3,
            None,
        )
        .unwrap();
        assert_eq!(festival.bracket, draw_festival(&entrants, 3).unwrap().0);

        let standard = draw_division(
            &tul(2, TulFormat::Standard),
            &entrants,
            DrawMode::Spread,
            3,
            None,
        )
        .unwrap();
        assert_eq!(standard.bracket.festival, None);

        let mut sparring = base(3);
        sparring.tul_format = TulFormat::Festival;
        let sparring = draw_division(&sparring, &entrants, DrawMode::Spread, 3, None).unwrap();
        assert_eq!(sparring.bracket.festival, None);
    }

    #[test]
    fn legacy_division_draw_is_unchanged_with_affiliations() {
        let division = base(1);
        let entrants = draw_entrants(7);
        let affinity = Affiliation {
            coach: "Тренер".into(),
            ..Affiliation::default()
        };
        let affiliations = entrants.iter().map(|entry| (entry.id, &affinity)).collect();
        let original = draw_division(&division, &entrants, DrawMode::Legacy, 100, None).unwrap();
        let enhanced = draw_division_with_affiliations(
            &division,
            &entrants,
            DrawMode::Legacy,
            100,
            None,
            &affiliations,
        )
        .unwrap();
        assert_eq!(enhanced, original);
    }

    #[test]
    fn a_redraw_keeps_the_division_and_round_journal_and_returns_the_rest() {
        let d = tul(1, TulFormat::Standard);
        let mut previous = draw(&draw_entrants(8), DrawMode::Spread, 1).unwrap().0;
        change(&mut previous, TulCountScope::Division);
        change(&mut previous, TulCountScope::Round(3));
        change(
            &mut previous,
            TulCountScope::Bout(BoutKey::Main { round: 3, pair: 0 }),
        );
        change(&mut previous, TulCountScope::Round(1));
        let rows = previous.tul_changes.clone();

        let redrawn =
            draw_division(&d, &draw_entrants(4), DrawMode::Spread, 2, Some(&previous)).unwrap();
        assert_eq!(redrawn.bracket.depth, 2);
        assert_eq!(
            redrawn.bracket.tul_changes,
            vec![rows[0].clone(), rows[3].clone()]
        );
        assert_eq!(
            redrawn.dropped_tul_changes,
            vec![rows[1].clone(), rows[2].clone()]
        );
        assert_eq!(
            redrawn
                .bracket
                .tuls_for(BoutKey::Main { round: 2, pair: 0 }, TulsPerMeeting::One),
            Ok(TulsPerMeeting::Two),
            "the division-wide change still holds"
        );
    }

    // --- Edits after the draw (ruling P48) ---

    /// Entries 1..=n, drawn, each with its number.
    fn drawn_division(n: i64) -> (Division, Bracket) {
        let ids: Vec<i64> = (1..=n).collect();
        let mut d = with_entrants(base(1), &ids);
        let (b, numbers, _) = draw(&draw_entrants(n), DrawMode::Spread, 3).unwrap();
        for (id, number) in numbers {
            let entry = d.entrants.iter_mut().find(|e| e.id == id).unwrap();
            entry.draw_number = Some(number);
        }
        (d, b)
    }

    #[test]
    fn a_late_entrant_reaches_both_the_bracket_and_the_division() {
        let (mut d, mut b) = drawn_division(3);
        let late = Participant::Athlete(EntryId(40));
        let slot = add_late_entrant(&mut d, &mut b, late, DivisionEntryId(40)).unwrap();
        assert_eq!(b.slot(slot).unwrap().entrant, Some(DivisionEntryId(40)));
        assert_eq!(
            d.entrants.last(),
            Some(&DivisionEntry {
                id: DivisionEntryId(40),
                participant: late,
                draw_number: Some(4),
            })
        );
    }

    #[test]
    fn a_late_entrant_refused_changes_neither() {
        let (mut d, mut b) = drawn_division(3);
        let before = (d.clone(), b.clone());
        let present = Participant::Athlete(EntryId(2));
        assert_eq!(
            add_late_entrant(&mut d, &mut b, present, DivisionEntryId(40)),
            Err(DrawnEditError::Division(DivisionError::AlreadyPresent(
                present
            )))
        );
        assert_eq!((&d, &b), (&before.0, &before.1));

        let (mut d, mut b) = drawn_division(4);
        while let Some(&key) = b.pending_bouts().first() {
            b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
        }
        let before = (d.clone(), b.clone());
        assert_eq!(
            add_late_entrant(
                &mut d,
                &mut b,
                Participant::Athlete(EntryId(40)),
                DivisionEntryId(40)
            ),
            Err(DrawnEditError::Bracket(BracketError::NoLateEntryPoint))
        );
        assert_eq!((d, b), before);
    }

    #[test]
    fn a_third_place_setting_parked_at_two_entrants_comes_back_as_the_bracket_grows() {
        let (mut d, mut b) = drawn_division(2);
        d.third_place_match = true;
        assert_eq!(b.third_place, None);

        let late = |id: i64| (Participant::Athlete(EntryId(id)), DivisionEntryId(id));
        let (p, id) = late(3);
        add_late_entrant(&mut d, &mut b, p, id).unwrap();
        assert!(b.third_place.is_some());
        assert_eq!(
            b.bout_position(BoutKey::ThirdPlace),
            Err(BracketError::NoSuchBout(BoutKey::ThirdPlace)),
            "one semifinal gives no third-place bout (ruling P15)"
        );

        let (p, id) = late(4);
        add_late_entrant(&mut d, &mut b, p, id).unwrap();
        assert_eq!(
            b.bout_position(BoutKey::ThirdPlace).unwrap().stage,
            RoundStage::ThirdPlace
        );
        while let Some(&key) = b.pending_bouts().first() {
            b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
        }
        let given: Vec<Place> = places(&b).into_values().collect();
        assert_eq!(given.len(), 4);
        assert!(given.contains(&Place::Exact(3)) && given.contains(&Place::Exact(4)));
    }

    #[test]
    fn a_festival_keeps_the_third_place_setting_until_it_has_semifinals() {
        let mut d = tul(1, TulFormat::Festival);
        d.third_place_match = true;
        let ids: Vec<i64> = (1..=2).collect();
        d = with_entrants(d, &ids);
        let mut b = draw_division(&d, &draw_entrants(2), DrawMode::Spread, 3, None)
            .unwrap()
            .bracket;
        assert_eq!(b.third_place, None);
        for id in 3..=4 {
            let p = Participant::Athlete(EntryId(id));
            add_late_entrant(&mut d, &mut b, p, DivisionEntryId(id)).unwrap();
        }
        assert!(b.third_place.is_some());
        assert_eq!(
            b.bout_position(BoutKey::ThirdPlace).unwrap().stage,
            RoundStage::ThirdPlace
        );
    }

    #[test]
    fn a_drawn_entrant_removed_leaves_both() {
        let (mut d, mut b) = drawn_division(4);
        let gone = remove_drawn_entrant(&mut d, &mut b, DivisionEntryId(2), false).unwrap();
        assert_eq!(gone.id, DivisionEntryId(2));
        assert_eq!(d.entrants.len(), 3);
        assert!(!b.entrants().contains(&DivisionEntryId(2)));

        // The freed number stays free: the next one is above the highest.
        let slot = add_late_entrant(
            &mut d,
            &mut b,
            Participant::Athlete(EntryId(40)),
            DivisionEntryId(40),
        );
        assert!(slot.is_ok());
        let highest = d.entrants.iter().filter_map(|e| e.draw_number).max();
        assert_eq!(d.entrants.last().unwrap().draw_number, highest);
    }

    #[test]
    fn a_drawn_entrant_refused_changes_neither() {
        let (mut d, mut b) = drawn_division(4);
        let before = (d.clone(), b.clone());
        assert_eq!(
            remove_drawn_entrant(&mut d, &mut b, DivisionEntryId(99), true),
            Err(DrawnEditError::Division(DivisionError::UnknownEntrant(
                DivisionEntryId(99)
            )))
        );
        assert_eq!((&d, &b), (&before.0, &before.1));

        let key = b.pending_bouts()[0];
        b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
        let before = (d.clone(), b.clone());
        let (red, _) = b.bout_entrants(key).unwrap();
        assert_eq!(
            remove_drawn_entrant(&mut d, &mut b, red.unwrap(), true),
            Err(DrawnEditError::Bracket(BracketError::BoutsPlayed))
        );
        assert_eq!((d, b), before);
    }

    #[test]
    fn draft_division_operations_stay_refused_after_the_draw() {
        let (mut d, _) = drawn_division(3);
        assert_eq!(
            d.add_participant(Participant::Athlete(EntryId(40)), DivisionEntryId(40)),
            Err(DivisionError::NotDraft)
        );
    }

    #[test]
    fn move_entrant_refuses_another_mode_or_discipline() {
        let mut from = with_entrants(base(1), &[1, 2]);
        let mut other_discipline = with_entrants(tul(2, TulFormat::Standard), &[3]);
        let before = (from.clone(), other_discipline.clone());
        assert_eq!(
            move_entrant(
                &mut from,
                &mut other_discipline,
                DivisionEntryId(2),
                DivisionEntryId(20)
            ),
            Err(DivisionError::Incompatible)
        );
        assert_eq!((from.clone(), other_discipline), before);

        let mut other_mode = with_entrants(base(3), &[4]);
        other_mode.mode = Mode::Team;
        assert_eq!(
            move_entrant(
                &mut from,
                &mut other_mode,
                DivisionEntryId(2),
                DivisionEntryId(20)
            ),
            Err(DivisionError::Incompatible)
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
