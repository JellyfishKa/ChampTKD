//! Identifier newtypes over SQLite rowids.

use serde::{Deserialize, Serialize};

macro_rules! ids {
    ($($name:ident),+ $(,)?) => {
        $(
            #[derive(
                Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
            )]
            pub struct $name(pub i64);
        )+
    };
}

ids!(
    SchemeId,
    AgeGroupId,
    CategoryId,
    DelegationId,
    EntryId,
    TeamId,
    DivisionId,
    DivisionEntryId,
    BoutId,
    MatId,
    JudgeId,
    BrigadeId,
    ProtestId,
    DisqualificationId,
    CorrectionId,
    WeighInId,
    MedicalId,
    LdjFileId,
);
