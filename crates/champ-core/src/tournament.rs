//! Tournament-wide settings and their validation.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{AgeRule, Date, Discipline, SchemeId, Weight};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TournamentStatus {
    AllRussian,
    Championship,
    YouthChampionship,
    Interregional,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SeparationLevel {
    None,
    Hierarchy,
    Club,
    Region,
    ClubAndRegion,
    Department,
    District,
    Coach,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DrawMode {
    Spread,
    Legacy,
}

/// `Medals` = gold, silver, bronze descending, then label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum StandingsOrder {
    Medals,
    Points,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacePoints {
    pub place: u16,
    pub points: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandingsSettings {
    pub order: StandingsOrder,
    /// Empty by default.
    pub points: Vec<PlacePoints>,
    pub medal_min_entrants: u16,
    pub level: SeparationLevel,
    /// Festival medals of finished parts count in the standings; default false.
    pub count_festival_medals: bool,
}

/// Default `ByCorrection`: a weight change is a correction, accepted any time and journaled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum WeightTransferRule {
    ByCorrection,
    Forbidden,
}

/// Default `EachTime`: every completed set of three remarks costs a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum FlRemarkDeduction {
    EachTime,
    Once,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TiedThird {
    ShareTwoBronzes,
    Reround,
}

/// `strike_names` is empty or `strikes` long; the organiser names the strikes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScoredFormat {
    pub strikes: u8,
    pub strike_names: Vec<String>,
}

pub const DEFAULT_TEAM_ABSENT_PENALTY: u16 = 5;
pub const DEFAULT_MEDAL_MIN_ENTRANTS: u16 = 4;
pub const DEFAULT_WEIGH_IN_TOLERANCE_G: u32 = 500;
pub const DEFAULT_FL_REMARK_DEDUCTION: FlRemarkDeduction = FlRemarkDeduction::EachTime;
pub const DEFAULT_POWER_STRIKES: u8 = 2;

const SPECIAL_TECHNIQUE_STRIKES: u8 = 5;

impl ScoredFormat {
    /// Power events: `DEFAULT_POWER_STRIKES`; special technique: 5; others `None`.
    pub fn default_for(d: Discipline) -> Option<ScoredFormat> {
        let strikes = if d.is_power() {
            DEFAULT_POWER_STRIKES
        } else if d == Discipline::SpecialTechnique {
            SPECIAL_TECHNIQUE_STRIKES
        } else {
            return None;
        };
        Some(ScoredFormat {
            strikes,
            strike_names: Vec::new(),
        })
    }

    /// The large-tournament variant.
    pub fn five_strikes() -> ScoredFormat {
        ScoredFormat {
            strikes: 5,
            strike_names: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TournamentSettings {
    pub name: String,
    pub place: String,
    pub start_date: Date,
    pub end_date: Date,
    pub status: TournamentStatus,
    pub age_rule: AgeRule,
    pub scheme_id: SchemeId,
    pub separation: SeparationLevel,
    pub draw_mode: DrawMode,
    pub standings: StandingsSettings,
    pub team_absent_penalty: u16,
    pub weigh_in_tolerance: Weight,
    pub weight_transfer: WeightTransferRule,
    pub fl_remark_deduction: FlRemarkDeduction,
    pub tied_third: TiedThird,
    /// One or two, chosen by the organiser; a category may override.
    pub power_events: Vec<Discipline>,
    /// Strikes for power events unless the category sets its own.
    pub power_format: ScoredFormat,
}

#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
pub enum TournamentError {
    #[error("end date is before start date")]
    EndBeforeStart,
    #[error("{count} power events selected: the organiser picks one or two")]
    BadPowerEventCount { count: usize },
    #[error("{0:?} is not a power event")]
    NotAPowerEvent(Discipline),
    #[error("power format needs at least one strike")]
    BadPowerFormat,
    #[error("{0:?} is selected twice as a power event")]
    DuplicatePowerEvent(Discipline),
    #[error("place {0} has points set twice")]
    DuplicatePointsPlace(u16),
}

impl TournamentSettings {
    pub fn validate(&self) -> Result<(), TournamentError> {
        if self.end_date < self.start_date {
            return Err(TournamentError::EndBeforeStart);
        }
        let count = self.power_events.len();
        if !(1..=2).contains(&count) {
            return Err(TournamentError::BadPowerEventCount { count });
        }
        if let Some(d) = self.power_events.iter().find(|d| !d.is_power()) {
            return Err(TournamentError::NotAPowerEvent(*d));
        }
        if self.power_format.strikes == 0 {
            return Err(TournamentError::BadPowerFormat);
        }
        if let [first, second] = self.power_events.as_slice() {
            if first == second {
                return Err(TournamentError::DuplicatePowerEvent(*first));
            }
        }
        let mut places = BTreeSet::new();
        if let Some(entry) = self
            .standings
            .points
            .iter()
            .find(|entry| !places.insert(entry.place))
        {
            return Err(TournamentError::DuplicatePointsPlace(entry.place));
        }
        Ok(())
    }

    /// Age is computed on the first day.
    pub fn age_reference(&self) -> Date {
        self.start_date
    }

    /// Medical admission is checked against the last day.
    pub fn last_day(&self) -> Date {
        self.end_date
    }
}

impl Default for TournamentSettings {
    fn default() -> Self {
        let day = Date {
            year: 2000,
            month: 1,
            day: 1,
        };
        TournamentSettings {
            name: String::new(),
            place: String::new(),
            start_date: day,
            end_date: day,
            status: TournamentStatus::Other,
            age_rule: AgeRule::ByYear,
            scheme_id: SchemeId(0),
            separation: SeparationLevel::ClubAndRegion,
            draw_mode: DrawMode::Spread,
            standings: StandingsSettings {
                order: StandingsOrder::Medals,
                points: Vec::new(),
                medal_min_entrants: DEFAULT_MEDAL_MIN_ENTRANTS,
                level: SeparationLevel::ClubAndRegion,
                count_festival_medals: false,
            },
            team_absent_penalty: DEFAULT_TEAM_ABSENT_PENALTY,
            weigh_in_tolerance: Weight::grams(DEFAULT_WEIGH_IN_TOLERANCE_G),
            weight_transfer: WeightTransferRule::ByCorrection,
            fl_remark_deduction: DEFAULT_FL_REMARK_DEDUCTION,
            tied_third: TiedThird::ShareTwoBronzes,
            power_events: vec![Discipline::PowerMeter],
            power_format: ScoredFormat {
                strikes: DEFAULT_POWER_STRIKES,
                strike_names: Vec::new(),
            },
        }
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_the_owner() {
        let s = TournamentSettings::default();
        assert_eq!(s.age_rule, AgeRule::ByYear);
        assert_eq!(s.team_absent_penalty, 5);
        assert_eq!(s.standings.medal_min_entrants, 4);
        assert_eq!(s.standings.order, StandingsOrder::Medals);
        assert!(s.standings.points.is_empty());
        assert!(!s.standings.count_festival_medals);
        assert_eq!(s.weigh_in_tolerance, Weight::grams(500));
        assert_eq!(s.fl_remark_deduction, FlRemarkDeduction::EachTime);
        assert_eq!(s.validate(), Ok(()));
    }

    #[test]
    fn a_repeated_power_event_or_points_place_is_refused() {
        let mut s = TournamentSettings {
            power_events: vec![Discipline::Breaking, Discipline::Breaking],
            ..TournamentSettings::default()
        };
        assert_eq!(
            s.validate(),
            Err(TournamentError::DuplicatePowerEvent(Discipline::Breaking))
        );
        s.power_events = vec![Discipline::Breaking];
        let row = |place, points| PlacePoints { place, points };
        s.standings.points = vec![row(1, 5), row(2, 3), row(1, 4)];
        assert_eq!(s.validate(), Err(TournamentError::DuplicatePointsPlace(1)));
        s.standings.points = vec![row(1, 5), row(2, 3)];
        assert_eq!(s.validate(), Ok(()));
    }

    #[test]
    fn the_organiser_picks_one_or_two_power_events() {
        use Discipline::*;
        let mut s = TournamentSettings::default();
        s.power_events = vec![Breaking, ChildPower];
        assert_eq!(s.validate(), Ok(()));
        s.power_events = vec![];
        assert_eq!(
            s.validate(),
            Err(TournamentError::BadPowerEventCount { count: 0 })
        );
        s.power_events = vec![Breaking, PowerMeter, ChildPower];
        assert_eq!(
            s.validate(),
            Err(TournamentError::BadPowerEventCount { count: 3 })
        );
        s.power_events = vec![SpecialTechnique];
        assert_eq!(
            s.validate(),
            Err(TournamentError::NotAPowerEvent(SpecialTechnique))
        );
    }

    #[test]
    fn the_strike_count_is_a_setting_with_a_five_strike_variant() {
        assert_eq!(
            ScoredFormat::default_for(Discipline::Breaking)
                .unwrap()
                .strikes,
            DEFAULT_POWER_STRIKES
        );
        assert_eq!(ScoredFormat::five_strikes().strikes, 5);
        assert_eq!(
            ScoredFormat::default_for(Discipline::SpecialTechnique)
                .unwrap()
                .strikes,
            5
        );
        assert_eq!(ScoredFormat::default_for(Discipline::Tul), None);
        let mut s = TournamentSettings::default();
        s.power_format = ScoredFormat::five_strikes();
        assert_eq!(s.validate(), Ok(()));
        s.power_format.strikes = 0;
        assert_eq!(s.validate(), Err(TournamentError::BadPowerFormat));
    }

    #[test]
    fn dates_are_validated_and_named() {
        let mut s = TournamentSettings::default();
        s.start_date = Date::new(2026, 3, 1).unwrap();
        s.end_date = Date::new(2026, 3, 3).unwrap();
        assert_eq!(s.validate(), Ok(()));
        assert_eq!(s.age_reference(), s.start_date);
        assert_eq!(s.last_day(), s.end_date);
        s.end_date = Date::new(2026, 2, 28).unwrap();
        assert_eq!(s.validate(), Err(TournamentError::EndBeforeStart));
    }
}
