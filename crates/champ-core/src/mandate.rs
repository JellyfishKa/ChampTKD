//! Weigh-in (T21, annex 10) and medical admission (МЕД23).

use serde::{Deserialize, Serialize};

use crate::{
    Bracket, BracketError, Date, Division, DivisionEntryId, DivisionError, DivisionId, EntryId,
    MedicalId, Reporting, SparringVariant, Timestamp, WeighInId, Weight, WeightClass,
    WeightTransferRule, WinMethod,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeighInAttempt {
    pub no: u8,
    pub at: Timestamp,
    pub weight: Weight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum WeighInResult {
    NotWeighed,
    Passed,
    /// Lighter than the lower bound; left for the secretary to look at.
    PassedUnderClass,
    NeedsSecondAttempt,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeighIn {
    pub id: WeighInId,
    pub entry_id: EntryId,
    pub division_id: DivisionId,
    pub attempts: Vec<WeighInAttempt>,
    pub removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum MandateError {
    #[error("weigh-in attempt must be 1 or 2")]
    BadAttemptNo(u8),
    /// Not produced: a third attempt is reported as `BadAttemptNo`.
    #[error("both attempts are used")]
    AttemptsExhausted,
    #[error(transparent)]
    Division(#[from] DivisionError),
    #[error(transparent)]
    Bracket(#[from] BracketError),
}

impl WeighIn {
    /// A second attempt with the same number replaces the first.
    pub fn record(&mut self, a: WeighInAttempt) -> Result<(), MandateError> {
        if !(1..=2).contains(&a.no) {
            return Err(MandateError::BadAttemptNo(a.no));
        }
        match self.attempts.iter_mut().find(|x| x.no == a.no) {
            Some(slot) => *slot = a,
            None => {
                self.attempts.push(a);
                self.attempts.sort_by_key(|x| x.no);
            }
        }
        Ok(())
    }

    /// The upper limit plus `tolerance` is what is checked; the latest attempt decides.
    pub fn result(&self, class: &WeightClass, tolerance: Weight) -> WeighInResult {
        if self.removed {
            return WeighInResult::Removed;
        }
        let Some(last) = self.attempts.last() else {
            return WeighInResult::NotWeighed;
        };
        let over = class.upto.is_some_and(|u| {
            last.weight.as_grams() > u.as_grams().saturating_add(tolerance.as_grams())
        });
        if over {
            return if last.no >= 2 {
                WeighInResult::Removed
            } else {
                WeighInResult::NeedsSecondAttempt
            };
        }
        if class.over.is_some_and(|o| last.weight <= o) {
            WeighInResult::PassedUnderClass
        } else {
            WeighInResult::Passed
        }
    }
}

/// `Standard` follows the rule; full-light and light-low never allow a transfer (ФЛ24).
pub fn transfer_allowed(rule: WeightTransferRule, variant: SparringVariant) -> bool {
    match variant {
        SparringVariant::Standard => rule == WeightTransferRule::ByCorrection,
        SparringVariant::FullLight | SparringVariant::LightLow => false,
    }
}

/// Without a bracket the entrant leaves the draft division; with one it is withdrawn from the
/// bracket and the opponent advances. Nothing changes when the operation fails.
pub fn remove_from_category(
    w: &mut WeighIn,
    d: &mut Division,
    b: Option<&mut Bracket>,
    entrant: DivisionEntryId,
) -> Result<(), MandateError> {
    match b {
        None => {
            d.remove_entrant(entrant)?;
        }
        Some(bracket) => {
            bracket.withdraw_entrant(entrant, WinMethod::OpponentRemovedAtWeighIn)?;
        }
    }
    w.removed = true;
    Ok(())
}

/// 09 §7.3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum MedicalDocType {
    EntryVisa,
    Conclusion1144n,
    Form73Certificate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MedicalAdmission {
    pub id: MedicalId,
    pub entry_id: EntryId,
    pub doc_type: MedicalDocType,
    pub issue_date: Date,
    /// `None` means `default_term_months`.
    pub term_months: Option<u16>,
    pub note: String,
}

/// `None`: the visa is valid for this entry.
pub fn default_term_months(d: MedicalDocType) -> Option<u16> {
    match d {
        MedicalDocType::Conclusion1144n => Some(12),
        MedicalDocType::Form73Certificate => Some(6),
        MedicalDocType::EntryVisa => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum MedicalCheck {
    Valid,
    DocumentNotAccepted,
    Expired { valid_until: Date },
    IssuedAfterLastDay,
}

/// МЕД23: reporting categories accept the entry visa and the conclusion, the others the
/// conclusion and the form 73 certificate. The term is checked against the tournament's last day.
pub fn check_medical(a: &MedicalAdmission, reporting: Reporting, last_day: Date) -> MedicalCheck {
    let accepted = matches!(
        (reporting, a.doc_type),
        (_, MedicalDocType::Conclusion1144n)
            | (Reporting::Reporting, MedicalDocType::EntryVisa)
            | (Reporting::NonReporting, MedicalDocType::Form73Certificate)
    );
    if !accepted {
        return MedicalCheck::DocumentNotAccepted;
    }
    if a.issue_date > last_day {
        return MedicalCheck::IssuedAfterLastDay;
    }
    match a.term_months.or_else(|| default_term_months(a.doc_type)) {
        None => MedicalCheck::Valid,
        Some(term) => {
            let valid_until = a.issue_date.add_months(term);
            if valid_until >= last_day {
                MedicalCheck::Valid
            } else {
                MedicalCheck::Expired { valid_until }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        places, AttemptOutcome, BoutKey, Bracket, Date, Discipline, Division, DivisionEntry,
        DivisionEntryId, DivisionFormat, DivisionId, EntryId, MedicalId, Mode, Participant, Place,
        Reporting, Sex, Side, SlotRef, SparringVariant, TimeOfDay, Timestamp, TulFormat,
        TulsPerMeeting, WeighInId, Weight, WeightClass, WeightTransferRule, WinMethod,
    };

    fn upto54() -> WeightClass {
        WeightClass {
            over: Some(Weight::kg(50)),
            upto: Some(Weight::kg(54)),
        }
    }

    fn weigh_in() -> WeighIn {
        WeighIn {
            id: WeighInId(1),
            entry_id: EntryId(1),
            division_id: DivisionId(1),
            attempts: Vec::new(),
            removed: false,
        }
    }

    fn att(no: u8, weight: Weight) -> WeighInAttempt {
        WeighInAttempt {
            no,
            at: Timestamp {
                date: Date::new(2026, 11, 14).unwrap(),
                time: TimeOfDay::new(9, 0).unwrap(),
            },
            weight,
        }
    }

    fn med(doc_type: MedicalDocType, issue_date: Date) -> MedicalAdmission {
        MedicalAdmission {
            id: MedicalId(1),
            entry_id: EntryId(1),
            doc_type,
            issue_date,
            term_months: None,
            note: String::new(),
        }
    }

    fn d(y: i32, m: u8, day: u8) -> Date {
        Date::new(y, m, day).unwrap()
    }

    fn division(n: i64) -> Division {
        Division {
            id: DivisionId(1),
            code: None,
            name: None,
            source_category: None,
            mode: Mode::Individual,
            discipline: Discipline::Sparring(SparringVariant::Standard),
            sex: Some(Sex::Male),
            age: None,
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
            entrants: (1..=n)
                .map(|i| DivisionEntry {
                    id: DivisionEntryId(i),
                    participant: Participant::Athlete(EntryId(i)),
                    draw_number: None,
                })
                .collect(),
            seq: 0,
        }
    }

    #[test]
    fn tolerance_is_a_setting() {
        let mut w = weigh_in();
        w.record(att(1, Weight::grams(54_500))).unwrap();
        assert_eq!(
            w.result(&upto54(), Weight::grams(500)),
            WeighInResult::Passed
        );
        assert_eq!(
            w.result(&upto54(), Weight::grams(0)),
            WeighInResult::NeedsSecondAttempt
        );
    }

    #[test]
    fn two_attempts_then_removal() {
        let mut w = weigh_in();
        assert_eq!(
            w.result(&upto54(), Weight::grams(500)),
            WeighInResult::NotWeighed
        );
        w.record(att(1, Weight::grams(54_501))).unwrap();
        assert_eq!(
            w.result(&upto54(), Weight::grams(500)),
            WeighInResult::NeedsSecondAttempt
        );
        w.record(att(2, Weight::grams(54_400))).unwrap();
        assert_eq!(
            w.result(&upto54(), Weight::grams(500)),
            WeighInResult::Passed
        );
        w.record(att(2, Weight::kg(55))).unwrap();
        assert_eq!(
            w.result(&upto54(), Weight::grams(500)),
            WeighInResult::Removed
        );
        assert_eq!(
            w.record(att(3, Weight::kg(54))),
            Err(MandateError::BadAttemptNo(3))
        );
        assert_eq!(
            w.record(att(0, Weight::kg(54))),
            Err(MandateError::BadAttemptNo(0))
        );
        assert_eq!(w.attempts.len(), 2);
    }

    #[test]
    fn open_top_class_never_fails() {
        let top = WeightClass {
            over: Some(Weight::kg(85)),
            upto: None,
        };
        let mut w = weigh_in();
        w.record(att(1, Weight::kg(150))).unwrap();
        assert_eq!(w.result(&top, Weight::grams(500)), WeighInResult::Passed);
        w.record(att(2, Weight::kg(200))).unwrap();
        assert_eq!(w.result(&top, Weight::grams(0)), WeighInResult::Passed);
    }

    #[test]
    fn under_class_is_flagged() {
        let class = WeightClass {
            over: Some(Weight::kg(50)),
            upto: None,
        };
        let mut w = weigh_in();
        w.record(att(1, Weight::kg(49))).unwrap();
        assert_eq!(
            w.result(&class, Weight::grams(500)),
            WeighInResult::PassedUnderClass
        );
        w.record(att(1, Weight::grams(50_001))).unwrap();
        assert_eq!(w.result(&class, Weight::grams(500)), WeighInResult::Passed);
    }

    #[test]
    fn removal_before_and_after_the_draw() {
        let mut w = weigh_in();
        let mut draft = division(3);
        remove_from_category(&mut w, &mut draft, None, DivisionEntryId(1)).unwrap();
        assert!(w.removed);
        assert_eq!(draft.entrants.len(), 2);
        assert_eq!(
            w.result(&upto54(), Weight::grams(500)),
            WeighInResult::Removed
        );

        let mut w = weigh_in();
        let mut drawn = division(4);
        let mut b = Bracket::empty(2);
        for i in 0..4u32 {
            b.place_entrant(
                SlotRef {
                    round: 2,
                    position: i,
                },
                DivisionEntryId(i64::from(i) + 1),
            )
            .unwrap();
        }
        remove_from_category(&mut w, &mut drawn, Some(&mut b), DivisionEntryId(1)).unwrap();
        assert!(w.removed);
        assert_eq!(drawn.entrants.len(), 4);
        let key = BoutKey::Main { round: 2, pair: 0 };
        let bout = b.bout(key).unwrap();
        assert_eq!(bout.winner, Some(Side::Blue));
        assert_eq!(
            bout.attempts.last().unwrap().outcome,
            AttemptOutcome::Winner {
                side: Side::Blue,
                method: WinMethod::OpponentRemovedAtWeighIn
            }
        );
        assert_eq!(places(&b)[&DivisionEntryId(1)], Place::Withdrawn);
    }

    #[test]
    fn removal_of_an_unknown_entrant_changes_nothing() {
        let mut w = weigh_in();
        let mut draft = division(2);
        let err = remove_from_category(&mut w, &mut draft, None, DivisionEntryId(9));
        assert_eq!(
            err,
            Err(MandateError::Division(DivisionError::UnknownEntrant(
                DivisionEntryId(9)
            )))
        );
        assert!(!w.removed);
    }

    #[test]
    fn transfer_rule() {
        use {SparringVariant::*, WeightTransferRule::*};
        assert!(transfer_allowed(ByCorrection, Standard));
        assert!(!transfer_allowed(Forbidden, Standard));
        assert!(!transfer_allowed(ByCorrection, FullLight));
        assert!(!transfer_allowed(ByCorrection, LightLow));
        assert!(!transfer_allowed(Forbidden, FullLight));
    }

    #[test]
    fn medical_is_checked_against_the_last_day() {
        let last = d(2026, 11, 17);
        let c = |x| med(MedicalDocType::Conclusion1144n, x);
        assert_eq!(
            check_medical(&c(d(2025, 11, 17)), Reporting::Reporting, last),
            MedicalCheck::Valid
        );
        assert_eq!(
            check_medical(&c(d(2025, 11, 16)), Reporting::Reporting, last),
            MedicalCheck::Expired {
                valid_until: d(2026, 11, 16)
            }
        );
        assert_eq!(
            check_medical(&c(d(2025, 11, 16)), Reporting::NonReporting, last),
            MedicalCheck::Expired {
                valid_until: d(2026, 11, 16)
            }
        );
    }

    #[test]
    fn form_73_is_six_months_and_non_reporting_only() {
        let last = d(2025, 11, 16);
        let f = |x| med(MedicalDocType::Form73Certificate, x);
        assert_eq!(
            check_medical(&f(d(2025, 5, 16)), Reporting::NonReporting, last),
            MedicalCheck::Valid
        );
        assert!(matches!(
            check_medical(&f(d(2025, 5, 15)), Reporting::NonReporting, last),
            MedicalCheck::Expired { .. }
        ));
        assert_eq!(
            check_medical(&f(d(2025, 10, 1)), Reporting::Reporting, last),
            MedicalCheck::DocumentNotAccepted
        );
    }

    #[test]
    fn entry_visa_only_for_reporting() {
        let last = d(2025, 11, 16);
        let v = |x| med(MedicalDocType::EntryVisa, x);
        assert_eq!(
            check_medical(&v(d(2020, 1, 1)), Reporting::Reporting, last),
            MedicalCheck::Valid
        );
        assert_eq!(
            check_medical(&v(d(2025, 11, 1)), Reporting::NonReporting, last),
            MedicalCheck::DocumentNotAccepted
        );
        assert_eq!(
            check_medical(&v(d(2025, 11, 17)), Reporting::Reporting, last),
            MedicalCheck::IssuedAfterLastDay
        );
        let c = med(MedicalDocType::Conclusion1144n, d(2025, 11, 17));
        assert_eq!(
            check_medical(&c, Reporting::NonReporting, last),
            MedicalCheck::IssuedAfterLastDay
        );
    }

    #[test]
    fn explicit_term_overrides_the_default() {
        let last = d(2025, 11, 16);
        let mut c = med(MedicalDocType::Conclusion1144n, d(2025, 8, 16));
        c.term_months = Some(3);
        assert_eq!(
            check_medical(&c, Reporting::Reporting, last),
            MedicalCheck::Valid
        );
        c.issue_date = d(2025, 8, 15);
        assert_eq!(
            check_medical(&c, Reporting::Reporting, last),
            MedicalCheck::Expired {
                valid_until: d(2025, 11, 15)
            }
        );
        let mut v = med(MedicalDocType::EntryVisa, d(2025, 1, 1));
        v.term_months = Some(1);
        assert!(matches!(
            check_medical(&v, Reporting::Reporting, last),
            MedicalCheck::Expired { .. }
        ));
    }

    #[test]
    fn default_terms() {
        assert_eq!(
            default_term_months(MedicalDocType::Conclusion1144n),
            Some(12)
        );
        assert_eq!(
            default_term_months(MedicalDocType::Form73Certificate),
            Some(6)
        );
        assert_eq!(default_term_months(MedicalDocType::EntryVisa), None);
    }
}
