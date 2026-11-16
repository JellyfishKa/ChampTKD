//! Athlete entries, teams, delegations and disciplines.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{
    AgeRange, Date, DelegationId, EntryId, LdjFileId, QualRange, Qualification, TeamId, Weight,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Sex {
    Male,
    Female,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Mode {
    Individual,
    Team,
    Pair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SparringVariant {
    Standard,
    FullLight,
    LightLow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Discipline {
    Sparring(SparringVariant),
    Tul,
    /// Staged sparring; always `Mode::Pair`.
    Traditional,
    /// The four scored events are separate disciplines.
    Breaking,
    PowerMeter,
    ChildPower,
    SpecialTechnique,
}

impl Discipline {
    pub fn is_scored(self) -> bool {
        matches!(
            self,
            Discipline::Breaking
                | Discipline::PowerMeter
                | Discipline::ChildPower
                | Discipline::SpecialTechnique
        )
    }

    pub fn needs_weight(self) -> bool {
        matches!(self, Discipline::Sparring(_))
    }

    /// The set the organiser picks power events from.
    pub fn is_power(self) -> bool {
        matches!(
            self,
            Discipline::Breaking | Discipline::PowerMeter | Discipline::ChildPower
        )
    }
}

/// One column: a document number such as `RU-00-000000`, or "pending".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AthleteDocument {
    Numbered(String),
    Pending,
}

/// As entered; an empty string means unknown. Two coaches are comma-separated.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Affiliation {
    #[serde(default)]
    pub federation: String,
    pub district: String,
    pub region: String,
    pub department: String,
    pub club: String,
    pub city: String,
    pub coach: String,
}

pub const FEDERAL_DISTRICTS: [&str; 8] = ["ДФО", "ПФО", "СЗФО", "СКФО", "СФО", "УФО", "ЦФО", "ЮФО"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delegation {
    pub id: DelegationId,
    pub name: String,
    pub affiliation: Affiliation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AthleteEntry {
    pub id: EntryId,
    pub delegation_id: DelegationId,
    /// Exactly as entered; only `tidy_name` may touch it, at import.
    pub full_name: String,
    pub sex: Sex,
    pub birth_date: Option<Date>,
    pub sport_rank: Option<String>,
    pub tech_qual: Option<Qualification>,
    pub tul_qual: Option<Qualification>,
    pub weight: Option<Weight>,
    /// Original text ("70+", "47,5") kept for the secretary.
    pub weight_text: String,
    pub affiliation: Affiliation,
    pub is_judge: bool,
    pub document: Option<AthleteDocument>,
    pub source_file: Option<LdjFileId>,
    /// Programmes entered; `Traditional` is informational, the pair is a `Team`.
    pub disciplines: BTreeSet<Discipline>,
}

impl AthleteEntry {
    /// Tul: `tul_qual` if present, else `tech_qual`; every other discipline: `tech_qual`.
    pub fn qual_for(&self, d: Discipline) -> Option<Qualification> {
        match d {
            Discipline::Tul => self.tul_qual.or(self.tech_qual),
            _ => self.tech_qual,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Team {
    pub id: TeamId,
    pub delegation_id: DelegationId,
    /// `Team` or `Pair`; `Individual` is an error at validation.
    pub mode: Mode,
    pub name: String,
    pub sex: Option<Sex>,
    pub age: Option<AgeRange>,
    pub qual: Option<QualRange>,
    /// `Mode::Pair`: exactly `{Traditional}`.
    pub disciplines: BTreeSet<Discipline>,
    pub members: Vec<TeamMember>,
    pub affiliation: Affiliation,
}

/// A team is 5 members plus 1 reserve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMember {
    pub entry_id: EntryId,
    pub is_captain: bool,
    pub is_reserve: bool,
}

fn fill(target: &mut String, source: &str, overwrite: bool) -> bool {
    if source.is_empty() || *target == source || (!overwrite && !target.is_empty()) {
        return false;
    }
    *target = source.to_owned();
    true
}

/// "Apply to all": fills empty fields of the entry from the delegation (all non-empty
/// fields when `overwrite`). Returns true if anything changed.
pub fn apply_delegation_defaults(d: &Delegation, e: &mut AthleteEntry, overwrite: bool) -> bool {
    let (src, dst) = (&d.affiliation, &mut e.affiliation);
    let mut changed = false;
    changed |= fill(&mut dst.federation, &src.federation, overwrite);
    changed |= fill(&mut dst.district, &src.district, overwrite);
    changed |= fill(&mut dst.region, &src.region, overwrite);
    changed |= fill(&mut dst.department, &src.department, overwrite);
    changed |= fill(&mut dst.club, &src.club, overwrite);
    changed |= fill(&mut dst.city, &src.city, overwrite);
    changed |= fill(&mut dst.coach, &src.coach, overwrite);
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_entry() -> AthleteEntry {
        AthleteEntry {
            id: EntryId(1),
            delegation_id: DelegationId(1),
            full_name: "Тестов Тест Тестович".into(),
            sex: Sex::Male,
            birth_date: Date::new(2012, 5, 1),
            sport_rank: None,
            tech_qual: Qualification::gup(5),
            tul_qual: None,
            weight: Some(Weight::kg(40)),
            weight_text: "40".into(),
            affiliation: Affiliation::default(),
            is_judge: false,
            document: Some(AthleteDocument::Pending),
            source_file: None,
            disciplines: BTreeSet::new(),
        }
    }

    #[test]
    fn tul_uses_floating_tul_qualification_when_present() {
        let mut e = fixture_entry();
        e.tech_qual = Qualification::gup(4);
        e.tul_qual = Qualification::gup(6);
        assert_eq!(e.qual_for(Discipline::Tul), Qualification::gup(6));
        assert_eq!(
            e.qual_for(Discipline::Sparring(SparringVariant::Standard)),
            Qualification::gup(4)
        );
        e.tul_qual = None;
        assert_eq!(e.qual_for(Discipline::Tul), Qualification::gup(4));
    }

    #[test]
    fn delegation_defaults_fill_only_empty_fields() {
        let d = Delegation {
            id: DelegationId(1),
            name: "СК Тигр".into(),
            affiliation: Affiliation {
                federation: String::new(),
                region: "Мордовия".into(),
                club: "Тигр".into(),
                ..Default::default()
            },
        };
        let mut e = fixture_entry();
        e.affiliation.club = "Барс".into();
        assert!(apply_delegation_defaults(&d, &mut e, false));
        assert_eq!(e.affiliation.region, "Мордовия");
        assert_eq!(e.affiliation.club, "Барс");
        assert!(apply_delegation_defaults(&d, &mut e, true));
        assert_eq!(e.affiliation.club, "Тигр");
        assert!(!apply_delegation_defaults(&d, &mut e, true));
    }

    #[test]
    fn discipline_classes() {
        use Discipline::*;
        for d in [Breaking, PowerMeter, ChildPower, SpecialTechnique] {
            assert!(d.is_scored());
            assert!(!d.needs_weight());
        }
        for v in [
            SparringVariant::Standard,
            SparringVariant::FullLight,
            SparringVariant::LightLow,
        ] {
            assert!(Sparring(v).needs_weight());
            assert!(!Sparring(v).is_scored());
        }
        assert_ne!(
            Sparring(SparringVariant::FullLight),
            Sparring(SparringVariant::LightLow)
        );
        assert!(Breaking.is_power() && PowerMeter.is_power() && ChildPower.is_power());
        assert!(!SpecialTechnique.is_power() && !Tul.is_power() && !Traditional.is_power());
    }
}
