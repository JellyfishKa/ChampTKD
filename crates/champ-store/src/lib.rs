//! SQLite persistence for the champ-core aggregates. The store maps, it holds no rules.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod mapping;
mod migrations;
mod store;

pub use migrations::SCHEMA_VERSION;
pub use store::{
    AssignmentDivision, AssignmentMetadata, MatState, OutboxItem, ReportOfficials, ResultsDivision,
    ResultsSnapshot, SecretaryProtestImpact, SecretaryProtestRecord, Store, StoreError,
};

pub mod attendance;
pub mod backup;
pub mod bout_journal;

pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name_matches_package() {
        assert_eq!(super::CRATE_NAME, env!("CARGO_PKG_NAME"));
    }
}
