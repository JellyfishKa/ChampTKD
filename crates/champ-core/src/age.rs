//! Dates, times and age rules. The core never reads the clock: every date is an input.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Date {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if is_leap(year) => 29,
        _ => 28,
    }
}

impl Date {
    pub fn new(year: i32, month: u8, day: u8) -> Option<Date> {
        ((1..=12).contains(&month) && day >= 1 && day <= days_in_month(year, month))
            .then_some(Date { year, month, day })
    }

    /// Clamps to the last day of the target month.
    pub fn add_months(self, months: u16) -> Date {
        let total = self.year * 12 + i32::from(self.month) - 1 + i32::from(months);
        let year = total.div_euclid(12);
        // rem_euclid(12) is 0..=11, so the narrowing is lossless.
        let month = total.rem_euclid(12) as u8 + 1;
        Date {
            year,
            month,
            day: self.day.min(days_in_month(year, month)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TimeOfDay {
    pub hour: u8,
    pub minute: u8,
}

impl TimeOfDay {
    pub fn new(hour: u8, minute: u8) -> Option<TimeOfDay> {
        (hour < 24 && minute < 60).then_some(TimeOfDay { hour, minute })
    }
}

/// Always an input; the core never reads the clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Timestamp {
    pub date: Date,
    pub time: TimeOfDay,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub enum AgeRule {
    #[default]
    ByYear,
    FullYearsOnDate,
    ItfMinusOne,
}

/// `None` if `birth > on` or the result would be negative.
pub fn age_on(rule: AgeRule, birth: Date, on: Date) -> Option<u16> {
    if birth > on {
        return None;
    }
    let diff = on.year - birth.year;
    let years = match rule {
        AgeRule::ByYear => diff,
        AgeRule::FullYearsOnDate => diff - i32::from((on.month, on.day) < (birth.month, birth.day)),
        AgeRule::ItfMinusOne => diff - 1,
    };
    u16::try_from(years).ok()
}

/// Inclusive; `to: None` means «от N лет».
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AgeRange {
    pub from: u16,
    pub to: Option<u16>,
}

impl AgeRange {
    pub fn contains(&self, age: u16) -> bool {
        self.from <= age && self.to.is_none_or(|t| age <= t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn age_rules() {
        let t = Date::new(2025, 11, 16).unwrap();
        assert_eq!(AgeRule::default(), AgeRule::ByYear);
        assert_eq!(
            age_on(AgeRule::ByYear, Date::new(2013, 12, 31).unwrap(), t),
            Some(12)
        );
        assert_eq!(
            age_on(
                AgeRule::FullYearsOnDate,
                Date::new(2013, 12, 31).unwrap(),
                t
            ),
            Some(11)
        );
        assert_eq!(
            age_on(
                AgeRule::FullYearsOnDate,
                Date::new(2013, 11, 16).unwrap(),
                t
            ),
            Some(12)
        );
        assert_eq!(
            age_on(
                AgeRule::FullYearsOnDate,
                Date::new(2013, 11, 17).unwrap(),
                t
            ),
            Some(11)
        );
        assert_eq!(
            age_on(AgeRule::ByYear, Date::new(2026, 1, 1).unwrap(), t),
            None
        );
        let leap = Date::new(2012, 2, 29).unwrap();
        assert_eq!(
            age_on(
                AgeRule::FullYearsOnDate,
                leap,
                Date::new(2025, 2, 28).unwrap()
            ),
            Some(12)
        );
        assert_eq!(
            age_on(
                AgeRule::FullYearsOnDate,
                leap,
                Date::new(2025, 3, 1).unwrap()
            ),
            Some(13)
        );
        assert_eq!(Date::new(2025, 2, 29), None);
        assert!(AgeRange { from: 18, to: None }.contains(90));
        assert!(!AgeRange {
            from: 14,
            to: Some(17)
        }
        .contains(18));
    }

    #[test]
    fn itf_rule_is_year_difference_minus_one() {
        let t = Date::new(2019, 6, 1).unwrap();
        let b = Date::new(2001, 3, 1).unwrap();
        assert_eq!(age_on(AgeRule::ByYear, b, t), Some(18));
        assert_eq!(age_on(AgeRule::ItfMinusOne, b, t), Some(17));
        assert_eq!(
            age_on(AgeRule::ItfMinusOne, Date::new(2019, 1, 1).unwrap(), t),
            None
        );
    }

    #[test]
    fn add_months_clamps() {
        assert_eq!(
            Date::new(2025, 8, 31).unwrap().add_months(6),
            Date::new(2026, 2, 28).unwrap()
        );
        assert_eq!(
            Date::new(2023, 8, 31).unwrap().add_months(6),
            Date::new(2024, 2, 29).unwrap()
        );
        assert_eq!(
            Date::new(2025, 11, 16).unwrap().add_months(12),
            Date::new(2026, 11, 16).unwrap()
        );
    }

    #[test]
    fn date_validity_and_time_of_day() {
        assert!(Date::new(2024, 2, 29).is_some());
        assert_eq!(Date::new(1900, 2, 29), None);
        assert!(Date::new(2000, 2, 29).is_some());
        assert_eq!(Date::new(2025, 13, 1), None);
        assert_eq!(Date::new(2025, 4, 31), None);
        assert_eq!(Date::new(2025, 0, 1), None);
        assert!(TimeOfDay::new(23, 59).is_some());
        assert_eq!(TimeOfDay::new(24, 0), None);
        assert_eq!(TimeOfDay::new(0, 60), None);
    }
}
