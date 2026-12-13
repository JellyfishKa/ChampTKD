#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod age;
pub mod bracket;
pub mod correction;
pub mod discipline_action;
pub mod division;
pub mod entry;
pub mod grouping;
pub mod ids;
pub mod judges;
pub mod ldj;
pub mod mandate;
pub mod protest;
pub mod qual;
pub mod scheme;
pub mod scored;
pub mod standings;
pub mod text;
pub mod tournament;
pub mod tul;
pub mod votes;
pub mod weight;
pub mod weight_tables;

pub use age::{age_on, AgeRange, AgeRule, Date, TimeOfDay, Timestamp};
pub use bracket::{
    draw, draw_festival, festival_part_sizes, legacy_layout, min_possible_conflicts, pair_order,
    places, round_one_conflicts, seed_order, separation_key, traditional_time_ok, tul_votes,
    Attempt, AttemptOutcome, AttemptScores, Bout, BoutKey, BoutPosition, Bracket, BracketError,
    DrawEntrant, DrawReport, DrawRuleNote, FestivalLayout, FestivalMedal, FestivalPart,
    ForfeitReason, JudgeTulScore, ManualSeed, Medal, Outcome, Place, PlannedTul, RevertCause,
    RevertedResult, RoundStage, Slot, SlotRef, SparringScores, TeamBout, TeamBoutResult,
    TeamExtraBout, TeamExtraResult, TeamMatch, TeamMatchStatus, TeamScore, TulCountChange,
    TulCountScope, TulMeetingStatus, TulPass, TulPassKind, WinMethod, MAX_BRACKET_DEPTH,
    TEAM_FORFEIT_VOTES, TEAM_REGULAR_BOUTS, TRADITIONAL_MAX_SECONDS, TRADITIONAL_MIN_SECONDS,
};
pub use correction::{
    build_correction, correction_impact, diff_entry, Correction, CorrectionError, CorrectionMeta,
    CorrectionSource, EntryField, FieldChange, ImpactInput, ImpactItem, ImpactStage, ImpactTarget,
};
pub use discipline_action::{
    apply_disqualification, Disqualification, DqEffect, DqReason, DqScope, DqWorld,
    WithdrawalEffect,
};
pub use division::{
    add_late_entrant, draw_division, draw_division_with_affiliations, move_entrant,
    remove_drawn_entrant, Division, DivisionDraw, DivisionEntry, DivisionError, DivisionFormat,
    DivisionState, DrawnEditError, Participant, StageFormat, StageFrom, StageSchedule,
};
pub use entry::{
    apply_delegation_defaults, Affiliation, AthleteDocument, AthleteEntry, Delegation, Discipline,
    Mode, Sex, SparringVariant, Team, TeamMember, FEDERAL_DISTRICTS,
};
pub use grouping::{
    assign, eligible_categories, narrowest_category, AutoPlacement, DivisionWarning, Grouping,
    GroupingInput, Unassigned, UnassignedReason,
};
pub use ids::{
    AgeGroupId, BoutId, BrigadeId, CategoryId, CorrectionId, DelegationId, DisqualificationId,
    DivisionEntryId, DivisionId, EntryId, JudgeId, LdjFileId, MatId, MedicalId, ProtestId,
    SchemeId, TeamId, WeighInId,
};
pub use judges::{
    brigade_warnings, required_brigade, Brigade, BrigadeMember, BrigadeWarning, DisciplineRole,
    Judge, JudgeCategory, JudgeRole, Mat,
};
pub use ldj::{
    ldj_to_entries, parse_document, parse_ldj_date, parse_ldj_weight, parse_tech_qual,
    validate_ldj, LdjFile, LdjIssue, LdjIssueKind, LdjRow, LDJ_MAX_ROWS_PER_FILE,
};
pub use mandate::{
    check_medical, default_term_months, remove_from_category, transfer_allowed, MandateError,
    MedicalAdmission, MedicalCheck, MedicalDocType, WeighIn, WeighInAttempt, WeighInResult,
};
pub use protest::{
    apply_protest_decision, record_protest_on_scored, Protest, ProtestAthlete, ProtestDecision,
    ProtestEffect, ProtestError, ProtestRuling,
};
pub use qual::{QualKind, QualRange, Qualification};
pub use scheme::{
    AgeGroup, Category, CategoryScheme, Reporting, RoundRules, SchemeError, SparringTieBreak,
    TulFormat, TulsPerMeeting,
};
pub use scored::{
    LeaderboardRow, Limb, RequiredReround, ReroundBasis, ScoredEntrant, ScoredError, ScoredList,
    ScoredPlacing, ScoredRound, ScoredRow, StrikeResult,
};
pub use standings::{standings, Medals, StandingRow, StandingsInput};
pub use text::{tidy_name, MatchKey};
pub use tournament::{
    DrawMode, FlRemarkDeduction, PlacePoints, ScoredFormat, SeparationLevel, StandingsOrder,
    StandingsSettings, TiedThird, TournamentError, TournamentSettings, TournamentStatus,
    WeightTransferRule, DEFAULT_FL_REMARK_DEDUCTION, DEFAULT_MEDAL_MIN_ENTRANTS,
    DEFAULT_POWER_STRIKES, DEFAULT_TEAM_ABSENT_PENALTY, DEFAULT_WEIGH_IN_TOLERANCE_G,
};
pub use tul::{
    designated_dan_pool, draw_meeting_tul, draw_tie_tul, meeting_pool, meeting_pool_for_pass,
    tie_pool, tul_catalogue, tul_ceiling, Tenths, TieTulDraw, TulInfo, TulKind, TulName, TulScore,
    TulSelection,
};
pub use votes::{
    deduction, penalties_disqualify, sparring_tally, vote_from_points, JudgeTotal, Side, SideStats,
    Vote, VoteDecision, VoteTally,
};
pub use weight::{Weight, WeightClass};
pub use weight_tables::{weight_table_templates, WeightAgeGroup, WeightTable};

pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name_matches_package() {
        assert_eq!(super::CRATE_NAME, env!("CARGO_PKG_NAME"));
    }
}
