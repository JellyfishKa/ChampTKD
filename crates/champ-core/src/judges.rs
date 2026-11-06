//! Judges, mats and brigades. Everything here is advisory: warnings never block a tournament.

use serde::{Deserialize, Serialize};

use crate::{BrigadeId, Date, Discipline, JudgeId, MatId, Qualification};

/// The main judge of a tul is one of the side judges: seat 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum JudgeRole {
    Chair,
    ChairAssistant,
    CentralReferee,
    SideJudge,
    FormChecker,
    ItSpecialist,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum JudgeCategory {
    ItfA,
    ItfB,
    ItfIt,
    AllRussian,
    First,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisciplineRole {
    pub discipline: Discipline,
    pub role: JudgeRole,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Judge {
    pub id: JudgeId,
    pub full_name: String,
    pub category: Option<JudgeCategory>,
    pub category_expires: Option<Date>,
    pub region: String,
    pub club: String,
    pub qual: Option<Qualification>,
    /// The role depends on the discipline.
    pub roles: Vec<DisciplineRole>,
    /// Event assessment for the judge's book; free text, the scale is not in the documents.
    pub assessment: Option<String>,
}

impl Judge {
    /// No category, or an expiry before `on`, is invalid; a category without expiry is valid.
    pub fn category_valid_on(&self, on: Date) -> bool {
        match (&self.category, self.category_expires) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(_), Some(expires)) => expires >= on,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mat {
    pub id: MatId,
    pub name: String,
    pub seq: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrigadeMember {
    pub judge_id: JudgeId,
    pub role: JudgeRole,
    pub seat: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Brigade {
    pub id: BrigadeId,
    pub name: String,
    pub mat_id: Option<MatId>,
    pub discipline: Discipline,
    pub members: Vec<BrigadeMember>,
}

/// Required headcount per role for a discipline.
pub fn required_brigade(d: Discipline) -> Vec<(JudgeRole, u8)> {
    use JudgeRole::*;
    match d {
        Discipline::Tul | Discipline::Traditional => vec![
            (Chair, 1),
            (ChairAssistant, 1),
            (SideJudge, 5),
            (FormChecker, 2),
            (ItSpecialist, 1),
        ],
        Discipline::Sparring(_) => vec![
            (Chair, 1),
            (ChairAssistant, 1),
            (CentralReferee, 3),
            (SideJudge, 4),
            (FormChecker, 2),
            (ItSpecialist, 1),
        ],
        Discipline::Breaking | Discipline::PowerMeter | Discipline::SpecialTechnique => vec![
            (Chair, 1),
            (ChairAssistant, 1),
            (CentralReferee, 1),
            (SideJudge, 2),
            (FormChecker, 1),
            (ItSpecialist, 1),
        ],
        // Usually two people: one lifts and flags, one records.
        Discipline::ChildPower => vec![(SideJudge, 1), (ItSpecialist, 1)],
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BrigadeWarning {
    CategoryExpired(JudgeId),
    SameRegion { a: JudgeId, b: JudgeId },
    RoleCount { role: JudgeRole, have: u8, want: u8 },
}

/// Warnings only: nothing here blocks the tournament.
pub fn brigade_warnings(b: &Brigade, judges: &[Judge], last_day: Date) -> Vec<BrigadeWarning> {
    let found: Vec<&Judge> = b
        .members
        .iter()
        .filter_map(|m| judges.iter().find(|j| j.id == m.judge_id))
        .collect();
    let mut out = Vec::new();
    for j in &found {
        if !j.category_valid_on(last_day) {
            out.push(BrigadeWarning::CategoryExpired(j.id));
        }
    }
    for (i, a) in found.iter().enumerate() {
        for c in &found[i + 1..] {
            if !a.region.is_empty() && a.region == c.region {
                out.push(BrigadeWarning::SameRegion { a: a.id, b: c.id });
            }
        }
    }
    for (role, want) in required_brigade(b.discipline) {
        let have = b.members.iter().filter(|m| m.role == role).count();
        let have = u8::try_from(have).unwrap_or(u8::MAX);
        if have != want {
            out.push(BrigadeWarning::RoleCount { role, have, want });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Date, Discipline, JudgeId, MatId, SparringVariant};

    fn d(year: i32, month: u8, day: u8) -> Date {
        Date { year, month, day }
    }

    fn judge(id: i64, region: &str) -> Judge {
        Judge {
            id: JudgeId(id),
            full_name: format!("Судья {id}"),
            category: Some(JudgeCategory::ItfA),
            category_expires: None,
            region: region.to_string(),
            club: String::new(),
            qual: None,
            roles: Vec::new(),
            assessment: None,
        }
    }

    fn member(id: i64, role: JudgeRole, seat: u8) -> BrigadeMember {
        BrigadeMember {
            judge_id: JudgeId(id),
            role,
            seat,
        }
    }

    #[test]
    fn role_depends_on_the_discipline() {
        let mut j = judge(1, "Москва");
        j.roles = vec![
            DisciplineRole {
                discipline: Discipline::Sparring(SparringVariant::Standard),
                role: JudgeRole::CentralReferee,
            },
            DisciplineRole {
                discipline: Discipline::Tul,
                role: JudgeRole::SideJudge,
            },
        ];
        let json = serde_json::to_string(&j).unwrap();
        let back: Judge = serde_json::from_str(&json).unwrap();
        assert_eq!(back.roles.len(), 2);
        assert_eq!(
            back.roles[0],
            DisciplineRole {
                discipline: Discipline::Sparring(SparringVariant::Standard),
                role: JudgeRole::CentralReferee
            }
        );
        assert_eq!(back.roles[1].role, JudgeRole::SideJudge);
        assert_eq!(back, j);
    }

    #[test]
    fn category_expiry() {
        let mut j = judge(1, "Москва");
        j.category_expires = Some(d(2026, 11, 16));
        assert!(j.category_valid_on(d(2026, 11, 16)));
        assert!(!j.category_valid_on(d(2026, 11, 17)));
        j.category_expires = None;
        assert!(j.category_valid_on(d(2030, 1, 1)));
        j.category = None;
        assert!(!j.category_valid_on(d(2026, 11, 16)));
    }

    #[test]
    fn required_compositions() {
        let want = |d| required_brigade(d).iter().map(|x| x.1).sum::<u8>();
        assert_eq!(want(Discipline::Tul), 10);
        assert_eq!(want(Discipline::Sparring(SparringVariant::FullLight)), 12);
        assert_eq!(want(Discipline::Breaking), 7);
        assert_eq!(want(Discipline::ChildPower), 2);
    }

    #[test]
    fn warnings_do_not_block() {
        let mut expired = judge(1, "Москва");
        expired.category_expires = Some(d(2026, 1, 1));
        let same_a = judge(2, "Тула");
        let same_b = judge(3, "Тула");
        let others = [judge(4, "Омск"), judge(5, "Пермь"), judge(6, "Урал")];
        let mut judges = vec![expired, same_a, same_b];
        judges.extend(others);
        let brigade = Brigade {
            id: BrigadeId(1),
            name: "A".to_string(),
            mat_id: None,
            discipline: Discipline::Sparring(SparringVariant::Standard),
            members: vec![
                member(1, JudgeRole::Chair, 0),
                member(2, JudgeRole::SideJudge, 0),
                member(3, JudgeRole::SideJudge, 1),
                member(4, JudgeRole::SideJudge, 2),
            ],
        };
        let w = brigade_warnings(&brigade, &judges, d(2026, 11, 16));
        assert!(w.contains(&BrigadeWarning::CategoryExpired(JudgeId(1))));
        assert!(w.contains(&BrigadeWarning::SameRegion {
            a: JudgeId(2),
            b: JudgeId(3)
        }));
        assert!(w.contains(&BrigadeWarning::RoleCount {
            role: JudgeRole::SideJudge,
            have: 3,
            want: 4
        }));
        assert_eq!(
            w.iter()
                .filter(|x| matches!(x, BrigadeWarning::SameRegion { .. }))
                .count(),
            1
        );
    }

    #[test]
    fn brigade_is_assigned_to_a_mat() {
        let mat = Mat {
            id: MatId(2),
            name: "Татами 2".to_string(),
            seq: 2,
        };
        let b = Brigade {
            id: BrigadeId(1),
            name: "A".to_string(),
            mat_id: Some(mat.id),
            discipline: Discipline::Tul,
            members: vec![member(1, JudgeRole::Chair, 0)],
        };
        let back: Brigade = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(back.mat_id, Some(MatId(2)));
        assert_eq!(back, b);
        let m: Mat = serde_json::from_str(&serde_json::to_string(&mat).unwrap()).unwrap();
        assert_eq!(m, mat);
    }

    #[test]
    fn assessment_is_free_text() {
        let mut j = judge(1, "Москва");
        j.assessment = Some("хорошо".to_string());
        let back: Judge = serde_json::from_str(&serde_json::to_string(&j).unwrap()).unwrap();
        assert_eq!(back.assessment.as_deref(), Some("хорошо"));
    }
}
