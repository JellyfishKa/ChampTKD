use champ_core::{Date, QualKind};

pub const PROFILE: &str = "Саранск · 22.11.2026";
pub const MISMATCH: &str = "Категория масоги не подходит по полу, году рождения или гупу/дану";
const CUTOFF: Date = Date {
    year: 2016,
    month: 11,
    day: 21,
};

struct Rule {
    years: (i32, i32),
    ranks: (u8, u8),
    men: &'static [i16],
    women: &'static [i16],
}

// Regulation for 22 November 2026, pp. 3–5. Negative limits denote “over”.
// Rank zero represents any dan; gup retains its number.
const RULES: &[Rule] = &[
    Rule {
        years: (2015, 2016),
        ranks: (3, 6),
        men: &[30, 36, 42, 48, 54, -54],
        women: &[30, 36, 42, 48, -48],
    },
    Rule {
        years: (2015, 2016),
        ranks: (0, 2),
        men: &[30, 36, 42, 48, 54, 60, -60],
        women: &[30, 36, 42, 48, 54, -54],
    },
    Rule {
        years: (2013, 2014),
        ranks: (0, 6),
        men: &[36, 42, 48, 54, 60, -60],
        women: &[30, 36, 42, 48, 54, -54],
    },
    Rule {
        years: (2009, 2012),
        ranks: (1, 8),
        men: &[45, 50, 56, 62, 68, 75, -75],
        women: &[45, 50, 55, 60, 65, -65],
    },
    Rule {
        years: (2009, 2012),
        ranks: (0, 0),
        men: &[50, 56, 62, 68, 75, -75],
        women: &[45, 50, 55, 60, 65, -65],
    },
    Rule {
        years: (1900, 2008),
        ranks: (0, 8),
        men: &[57, 63, 70, 78, 85, -85],
        women: &[50, 56, 62, 68, 75, -75],
    },
];

fn label(limit: i16) -> String {
    let prefix = if limit < 0 { "свыше" } else { "до" };
    format!("{prefix} {} кг", limit.abs())
}

pub fn allowed(birth: Date, sex: &str, rank: QualKind, category: &str) -> bool {
    let rank = match rank {
        QualKind::Dan(_) => 0,
        QualKind::Gup(n) => n,
    };
    let category = category.to_lowercase();
    birth <= CUTOFF
        && RULES.iter().any(|rule| {
            (rule.years.0..=rule.years.1).contains(&birth.year)
                && (rule.ranks.0..=rule.ranks.1).contains(&rank)
                && match sex {
                    "м" => rule.men,
                    "ж" => rule.women,
                    _ => &[],
                }
                .iter()
                .any(|&limit| label(limit) == category)
        })
}

pub fn excel_allowed(row: u32) -> String {
    let year = format!("YEAR(C{row})");
    let rank = format!("IF(RIGHT(D{row},3)=\"дан\",0,VALUE(LEFT(D{row},FIND(\" \",D{row})-1)))");
    let rules = RULES.iter().flat_map(|rule| {
        [("М", rule.men), ("Ж", rule.women)].map(|(sex, limits)| {
            let alternatives = limits.iter().map(|&limit| format!("\"{}\"", label(limit))).collect::<Vec<_>>().join(",");
            let (from, to) = rule.years;
            let (min, max) = rule.ranks;
            format!("AND(B{row}=\"{sex}\",{year}>={from},{year}<={to},{rank}>={min},{rank}<={max},ISNUMBER(MATCH(I{row},{{{alternatives}}},0)))")
        })
    }).collect::<Vec<_>>().join(",");
    let Date { year, month, day } = CUTOFF;
    format!("IFERROR(AND(C{row}<=DATE({year},{month},{day}),OR({rules})),FALSE)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weight_classes_depend_on_sex_birth_year_and_rank() {
        let junior = Date::new(2012, 12, 31).unwrap();
        assert!(allowed(junior, "м", QualKind::Gup(4), "до 45 кг"));
        assert!(!allowed(junior, "м", QualKind::Dan(1), "до 45 кг"));
        assert!(allowed(junior, "ж", QualKind::Dan(1), "до 45 кг"));
        assert!(allowed(CUTOFF, "ж", QualKind::Gup(4), "свыше 48 кг"));
        assert!(!allowed(CUTOFF, "ж", QualKind::Gup(2), "свыше 48 кг"));
        assert!(!allowed(
            Date::new(2016, 11, 22).unwrap(),
            "ж",
            QualKind::Gup(4),
            "свыше 48 кг",
        ));
    }
}
