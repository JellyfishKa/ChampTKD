//! LDJ (delegation list) import: cell text in, validated entries out.
//! Reading the Excel file and mapping columns is not done here.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    tidy_name, Affiliation, AthleteDocument, AthleteEntry, Date, DelegationId, Discipline, EntryId,
    LdjFileId, MatchKey, QualKind, Qualification, Sex, Weight,
};

pub const LDJ_MAX_ROWS_PER_FILE: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LdjRow {
    pub row_no: u32,
    pub document: String,
    pub full_name: String,
    pub sex: String,
    pub birth_date: String,
    pub sport_qual: String,
    pub tech_qual: String,
    pub weight: String,
    /// The `+`/`-` column already mapped to a flag.
    pub disciplines: Vec<(Discipline, bool)>,
    pub department: String,
    pub club: String,
    pub coach: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LdjFile {
    pub id: LdjFileId,
    pub source_name: String,
    pub region: String,
    pub rows: Vec<LdjRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LdjIssueKind {
    TooManyRows {
        count: usize,
    },
    MissingDocument,
    BadDocument,
    EmptyName,
    BadSex,
    BadBirthDate,
    BadQualification,
    BadWeight,
    WeightRequiredForSparring,
    WeightWithoutSparring,
    DuplicateAcrossFiles {
        other_file: LdjFileId,
        other_row: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LdjIssue {
    pub file: LdjFileId,
    pub row: Option<u32>,
    pub kind: LdjIssueKind,
}

/// «на оформлении» in any case is `Pending`; `RU-` followed by something or a legacy
/// numeric passport number (3-12 ASCII digits) is `Numbered`.
pub fn parse_document(s: &str) -> Option<AthleteDocument> {
    let t = s.trim();
    if t.to_lowercase() == "на оформлении" {
        return Some(AthleteDocument::Pending);
    }
    if let Some(rest) = t.strip_prefix("RU-") {
        if !rest.is_empty() {
            return Some(AthleteDocument::Numbered(t.to_string()));
        }
        return None;
    }
    if (3..=12).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit()) {
        return Some(AthleteDocument::Numbered(t.to_string()));
    }
    None
}

/// Strict ДД.ММ.ГГГГ; other forms (including the American Excel one) are refused.
pub fn parse_ldj_date(s: &str) -> Option<Date> {
    let parts: Vec<&str> = s.trim().split('.').collect();
    let [d, m, y] = parts.as_slice() else {
        return None;
    };
    let digits = |p: &str, n: usize| p.len() == n && p.bytes().all(|b| b.is_ascii_digit());
    if !(digits(d, 2) && digits(m, 2) && digits(y, 4)) {
        return None;
    }
    Date::new(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?)
}

/// Whole positive kilograms only.
pub fn parse_ldj_weight(s: &str) -> Option<Weight> {
    let t = s.trim();
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let kg: u32 = t.parse().ok()?;
    (kg > 0).then(|| Weight::kg(kg))
}

/// «5 гуп», «1 дан».
pub fn parse_tech_qual(s: &str) -> Option<Qualification> {
    let lower = s.trim().to_lowercase();
    let mut it = lower.split_whitespace();
    let (n, unit) = (it.next()?, it.next()?);
    if it.next().is_some() {
        return None;
    }
    let n: u8 = n.parse().ok()?;
    match unit {
        "гуп" => Qualification::gup(n),
        "дан" => Qualification::dan(n),
        _ => None,
    }
}

/// `М`/`Ж` in Cyrillic, any case, or a full word starting `муж`/`жен`.
fn parse_sex(s: &str) -> Option<Sex> {
    let t = s.trim().to_lowercase();
    if t == "м" || t.starts_with("муж") {
        Some(Sex::Male)
    } else if t == "ж" || t.starts_with("жен") {
        Some(Sex::Female)
    } else {
        None
    }
}

fn row_issues(row: &LdjRow) -> Vec<LdjIssueKind> {
    let mut out = Vec::new();
    if row.document.trim().is_empty() {
        out.push(LdjIssueKind::MissingDocument);
    } else if parse_document(&row.document).is_none() {
        out.push(LdjIssueKind::BadDocument);
    }
    if tidy_name(&row.full_name).is_empty() {
        out.push(LdjIssueKind::EmptyName);
    }
    if parse_sex(&row.sex).is_none() {
        out.push(LdjIssueKind::BadSex);
    }
    if parse_ldj_date(&row.birth_date).is_none() {
        out.push(LdjIssueKind::BadBirthDate);
    }
    if parse_tech_qual(&row.tech_qual).is_none() {
        out.push(LdjIssueKind::BadQualification);
    }
    let weight = row.weight.trim();
    let sparring = row
        .disciplines
        .iter()
        .any(|(d, on)| *on && d.needs_weight());
    if weight.is_empty() {
        if sparring {
            out.push(LdjIssueKind::WeightRequiredForSparring);
        }
    } else if parse_ldj_weight(weight).is_none() {
        out.push(LdjIssueKind::BadWeight);
    } else if !sparring {
        out.push(LdjIssueKind::WeightWithoutSparring);
    }
    out
}

/// Files are checked together; a region may send several. Order: per file, the
/// file-level issue, then each row in order.
pub fn validate_ldj(files: &[LdjFile]) -> Vec<LdjIssue> {
    let mut issues = Vec::new();
    let mut seen: BTreeMap<(MatchKey, Date), (LdjFileId, u32)> = BTreeMap::new();
    for file in files {
        if file.rows.len() > LDJ_MAX_ROWS_PER_FILE {
            issues.push(LdjIssue {
                file: file.id,
                row: None,
                kind: LdjIssueKind::TooManyRows {
                    count: file.rows.len(),
                },
            });
        }
        let mut own: Vec<((MatchKey, Date), u32)> = Vec::new();
        for row in &file.rows {
            for kind in row_issues(row) {
                issues.push(LdjIssue {
                    file: file.id,
                    row: Some(row.row_no),
                    kind,
                });
            }
            let name = tidy_name(&row.full_name);
            if let (false, Some(date)) = (name.is_empty(), parse_ldj_date(&row.birth_date)) {
                let key = (MatchKey::of(&name), date);
                if let Some(&(other_file, other_row)) = seen.get(&key) {
                    issues.push(LdjIssue {
                        file: file.id,
                        row: Some(row.row_no),
                        kind: LdjIssueKind::DuplicateAcrossFiles {
                            other_file,
                            other_row,
                        },
                    });
                }
                own.push((key, row.row_no));
            }
        }
        // Registered after the file, so only earlier files count as "other".
        for (key, row_no) in own {
            seen.entry(key).or_insert((file.id, row_no));
        }
    }
    issues
}

/// Rows with issues stay out of the entries and are reported; so do all rows of a
/// file over the limit. A row whose region has no delegation is skipped without an
/// issue: that is the caller's check.
pub fn ldj_to_entries(
    files: &[LdjFile],
    first_entry_id: i64,
    delegations: &BTreeMap<String, DelegationId>,
) -> (Vec<AthleteEntry>, Vec<LdjIssue>) {
    let issues = validate_ldj(files);
    let bad_rows: BTreeSet<(LdjFileId, u32)> = issues
        .iter()
        .filter_map(|i| i.row.map(|r| (i.file, r)))
        .collect();
    let oversize: BTreeSet<LdjFileId> = issues
        .iter()
        .filter(|i| i.row.is_none())
        .map(|i| i.file)
        .collect();
    let mut entries = Vec::new();
    let mut next_id = first_entry_id;
    for file in files {
        if oversize.contains(&file.id) {
            continue;
        }
        let Some(&delegation_id) = delegations.get(&file.region) else {
            continue;
        };
        for row in &file.rows {
            if bad_rows.contains(&(file.id, row.row_no)) {
                continue;
            }
            let (Some(sex), Some(birth_date)) =
                (parse_sex(&row.sex), parse_ldj_date(&row.birth_date))
            else {
                continue;
            };
            let sport = row.sport_qual.trim();
            let weight_text = row.weight.trim().to_string();
            let tech_qual = parse_tech_qual(&row.tech_qual);
            let is_dan = tech_qual.is_some_and(|q| matches!(q.kind(), QualKind::Dan(_)));
            let has_breaking_column = row
                .disciplines
                .iter()
                .any(|(d, _)| *d == Discipline::Breaking);
            let disciplines = row
                .disciplines
                .iter()
                .filter(|(_, on)| *on)
                .map(|(d, _)| {
                    if is_dan && !has_breaking_column && *d == Discipline::PowerMeter {
                        Discipline::Breaking
                    } else {
                        *d
                    }
                })
                .collect();
            entries.push(AthleteEntry {
                id: EntryId(next_id),
                delegation_id,
                full_name: tidy_name(&row.full_name),
                sex,
                birth_date: Some(birth_date),
                sport_rank: (!sport.is_empty() && sport.to_lowercase() != "нет")
                    .then(|| sport.to_string()),
                tech_qual,
                tul_qual: None,
                weight: parse_ldj_weight(&weight_text),
                weight_text,
                affiliation: Affiliation {
                    federation: String::new(),
                    district: String::new(),
                    region: file.region.clone(),
                    department: tidy_name(&row.department),
                    club: tidy_name(&row.club),
                    city: String::new(),
                    coach: tidy_name(&row.coach),
                },
                is_judge: false,
                document: parse_document(&row.document),
                source_file: Some(file.id),
                disciplines,
            });
            next_id += 1;
        }
    }
    (entries, issues)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;
    use crate::{
        AthleteDocument, Date, DelegationId, Discipline, EntryId, LdjFileId, Qualification, Sex,
        SparringVariant, Weight,
    };

    const SPAR: Discipline = Discipline::Sparring(SparringVariant::Standard);

    fn row(file: i64, i: u32) -> LdjRow {
        LdjRow {
            row_no: i,
            document: format!("RU-00-{file:02}{i:04}"),
            full_name: format!("Тестов{file}x{i} Иван Иванович"),
            sex: "М".into(),
            birth_date: "05.03.2012".into(),
            sport_qual: "НЕТ".into(),
            tech_qual: "5 гуп".into(),
            weight: "45".into(),
            disciplines: vec![(SPAR, true), (Discipline::Tul, false)],
            department: "Отделение".into(),
            club: "Клуб".into(),
            coach: "Петров П.П.".into(),
        }
    }

    fn file(id: i64, region: &str, n: u32) -> LdjFile {
        LdjFile {
            id: LdjFileId(id),
            source_name: format!("list{id}.xlsx"),
            region: region.into(),
            rows: (1..=n).map(|i| row(id, i)).collect(),
        }
    }

    fn regions() -> BTreeMap<String, DelegationId> {
        BTreeMap::from([("Мордовия".to_string(), DelegationId(7))])
    }

    fn kinds(f: &LdjFile) -> Vec<LdjIssueKind> {
        validate_ldj(std::slice::from_ref(f))
            .into_iter()
            .map(|i| i.kind)
            .collect()
    }

    #[test]
    fn document_forms() {
        assert_eq!(
            parse_document("RU-00-000000"),
            Some(AthleteDocument::Numbered("RU-00-000000".into()))
        );
        assert_eq!(
            parse_document("53895"),
            Some(AthleteDocument::Numbered("53895".into()))
        );
        assert_eq!(
            parse_document("На оформлении"),
            Some(AthleteDocument::Pending)
        );
        assert_eq!(parse_document(""), None);
        assert_eq!(parse_document("12"), None);
        assert_eq!(parse_document("abc"), None);
        assert_eq!(parse_document("RU-"), None);
    }

    #[test]
    fn date_is_strict() {
        assert_eq!(parse_ldj_date("05.03.2012"), Date::new(2012, 3, 5));
        for bad in ["3/5/2012", "2012-03-05", "31.02.2012", "5.3.12"] {
            assert_eq!(parse_ldj_date(bad), None);
        }
    }

    #[test]
    fn weight_is_a_whole_number() {
        assert_eq!(parse_ldj_weight("45"), Some(Weight::kg(45)));
        for bad in ["45,5", "45 кг", "65+", "0", "-", ""] {
            assert_eq!(parse_ldj_weight(bad), None);
        }
    }

    #[test]
    fn tech_qual_forms() {
        assert_eq!(parse_tech_qual("5 гуп"), Qualification::gup(5));
        assert_eq!(parse_tech_qual("1 дан"), Qualification::dan(1));
        for bad in ["", "5", "11 гуп", "0 дан", "гуп", "1 дан 2"] {
            assert_eq!(parse_tech_qual(bad), None);
        }
    }

    #[test]
    fn fifty_rows_per_file_and_several_files_per_region() {
        let files = [
            file(1, "Мордовия", 50),
            file(2, "Мордовия", 50),
            file(3, "Мордовия", 20),
        ];
        assert!(validate_ldj(&files).is_empty());
        let (entries, issues) = ldj_to_entries(&files, 1, &regions());
        assert_eq!(entries.len(), 120);
        assert!(issues.is_empty());
        assert_eq!(
            validate_ldj(&[file(4, "Мордовия", 51)]),
            vec![LdjIssue {
                file: LdjFileId(4),
                row: None,
                kind: LdjIssueKind::TooManyRows { count: 51 }
            }]
        );
    }

    #[test]
    fn pending_is_accepted_and_empty_is_not() {
        let mut f = file(1, "Мордовия", 2);
        f.rows[0].document = "на оформлении".into();
        f.rows[1].document = "".into();
        let (entries, issues) = ldj_to_entries(&[f], 1, &regions());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].document, Some(AthleteDocument::Pending));
        assert_eq!(
            issues,
            vec![LdjIssue {
                file: LdjFileId(1),
                row: Some(2),
                kind: LdjIssueKind::MissingDocument
            }]
        );
    }

    #[test]
    fn name_keeps_yo_and_only_spacing_changes() {
        let mut f = file(1, "Мордовия", 1);
        f.rows[0].full_name = "  Ёлкина   Алёна Сергеевна ".into();
        assert_eq!(
            ldj_to_entries(&[f], 1, &regions()).0[0].full_name,
            "Ёлкина Алёна Сергеевна"
        );
    }

    #[test]
    fn weight_needs_sparring_and_sparring_needs_weight() {
        let mut f = file(1, "Мордовия", 2);
        f.rows[0].weight = "".into();
        f.rows[1].disciplines = vec![(SPAR, false), (Discipline::Tul, true)];
        assert_eq!(
            kinds(&f),
            vec![
                LdjIssueKind::WeightRequiredForSparring,
                LdjIssueKind::WeightWithoutSparring
            ]
        );
        let (entries, _) = ldj_to_entries(&[f], 1, &regions());
        assert!(entries.is_empty());
        let mut g = file(2, "Мордовия", 1);
        g.rows[0].weight = "65+".into();
        assert_eq!(kinds(&g), vec![LdjIssueKind::BadWeight]);
    }

    #[test]
    fn duplicate_across_files_is_found() {
        let mut a = file(1, "Мордовия", 1);
        let mut b = file(2, "Мордовия", 2);
        a.rows[0].full_name = "Семёнов Пётр Игоревич".into();
        b.rows[1].full_name = "Семенов  Петр Игоревич".into();
        let issues = validate_ldj(&[a.clone(), b.clone()]);
        assert_eq!(
            issues,
            vec![LdjIssue {
                file: LdjFileId(2),
                row: Some(2),
                kind: LdjIssueKind::DuplicateAcrossFiles {
                    other_file: LdjFileId(1),
                    other_row: 1
                }
            }]
        );
        let (entries, _) = ldj_to_entries(&[a, b], 1, &regions());
        assert_eq!(entries.len(), 2);
    }

    #[test]
    fn bad_cells_are_reported() {
        let mut f = file(1, "Мордовия", 1);
        f.rows[0].document = "abc".into();
        f.rows[0].full_name = "  ".into();
        f.rows[0].sex = "M".into();
        f.rows[0].birth_date = "3/5/2012".into();
        f.rows[0].tech_qual = "белый".into();
        assert_eq!(
            kinds(&f),
            vec![
                LdjIssueKind::BadDocument,
                LdjIssueKind::EmptyName,
                LdjIssueKind::BadSex,
                LdjIssueKind::BadBirthDate,
                LdjIssueKind::BadQualification
            ]
        );
    }

    #[test]
    fn sex_forms() {
        for (cell, want) in [
            ("М", Some(Sex::Male)),
            ("ж", Some(Sex::Female)),
            ("Мужской", Some(Sex::Male)),
            ("ЖЕНСКИЙ", Some(Sex::Female)),
            ("M", None),
            ("", None),
        ] {
            assert_eq!(parse_sex(cell), want);
        }
    }

    #[test]
    fn fields_reach_the_entry() {
        let mut f = file(5, "Мордовия", 1);
        f.rows[0].sport_qual = "КМС".into();
        f.rows[0].disciplines = vec![
            (SPAR, true),
            (Discipline::Tul, true),
            (Discipline::Breaking, false),
        ];
        f.rows[0].sex = "Ж".into();
        let (entries, issues) = ldj_to_entries(&[f], 100, &regions());
        assert!(issues.is_empty());
        let e = &entries[0];
        assert_eq!(e.id, EntryId(100));
        assert_eq!(e.delegation_id, DelegationId(7));
        assert_eq!(e.affiliation.region, "Мордовия");
        assert_eq!(e.affiliation.department, "Отделение");
        assert_eq!(e.affiliation.club, "Клуб");
        assert_eq!(e.affiliation.coach, "Петров П.П.");
        assert_eq!(e.sport_rank.as_deref(), Some("КМС"));
        assert_eq!(e.tech_qual, Qualification::gup(5));
        assert_eq!(e.sex, Sex::Female);
        assert_eq!(e.birth_date, Date::new(2012, 3, 5));
        assert_eq!(e.weight, Some(Weight::kg(45)));
        assert_eq!(e.weight_text, "45");
        assert_eq!(e.disciplines, BTreeSet::from([SPAR, Discipline::Tul]));
        assert_eq!(e.source_file, Some(LdjFileId(5)));
        let (none, _) = ldj_to_entries(&[file(6, "Мордовия", 1)], 1, &regions());
        assert_eq!(none[0].sport_rank, None);
    }
}
