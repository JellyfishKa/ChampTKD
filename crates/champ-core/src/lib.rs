#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod age;
pub mod ids;
pub mod qual;
pub mod text;
pub mod weight;

pub use age::{age_on, AgeRange, AgeRule, Date, TimeOfDay, Timestamp};
pub use ids::{
    AgeGroupId, BoutId, BrigadeId, CategoryId, CorrectionId, DelegationId, DisqualificationId,
    DivisionEntryId, DivisionId, EntryId, JudgeId, LdjFileId, MatId, MedicalId, ProtestId,
    SchemeId, TeamId, WeighInId,
};
pub use qual::{QualKind, QualRange, Qualification};
pub use text::{tidy_name, MatchKey};
pub use weight::{Weight, WeightClass};

pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name_matches_package() {
        assert_eq!(super::CRATE_NAME, env!("CARGO_PKG_NAME"));
    }
}
