//! Weight-class templates. A scheme copies them into categories and may edit them freely.

use serde::{Deserialize, Serialize};

use crate::{Sex, SparringVariant, Weight, WeightClass};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum WeightAgeGroup {
    Cadets,
    Juniors,
    Adults,
    Seniors,
    Veterans,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeightTable {
    pub variant: SparringVariant,
    pub sex: Sex,
    pub group: WeightAgeGroup,
    /// The last limit also opens the «свыше» class.
    pub upper_limits_kg: Vec<u32>,
}

impl WeightTable {
    /// The over/upto chain plus the open top class.
    pub fn classes(&self) -> Vec<WeightClass> {
        let mut classes = Vec::with_capacity(self.upper_limits_kg.len() + 1);
        let mut over = None;
        for &limit in &self.upper_limits_kg {
            let upto = Weight::kg(limit);
            classes.push(WeightClass {
                over,
                upto: Some(upto),
            });
            over = Some(upto);
        }
        classes.push(WeightClass { over, upto: None });
        classes
    }
}

const STANDARD: &[(Sex, WeightAgeGroup, &[u32])] = &[
    (Sex::Male, WeightAgeGroup::Cadets, &[40, 45, 50, 55, 60, 65]),
    (
        Sex::Female,
        WeightAgeGroup::Cadets,
        &[40, 44, 48, 52, 56, 60],
    ),
    (
        Sex::Male,
        WeightAgeGroup::Juniors,
        &[50, 55, 60, 65, 70, 75],
    ),
    (
        Sex::Female,
        WeightAgeGroup::Juniors,
        &[45, 49, 53, 57, 61, 65],
    ),
    (Sex::Male, WeightAgeGroup::Adults, &[57, 63, 69, 75, 81, 87]),
    (
        Sex::Female,
        WeightAgeGroup::Adults,
        &[50, 55, 60, 65, 70, 75],
    ),
    (Sex::Male, WeightAgeGroup::Seniors, &[63, 70, 77, 84]),
    (Sex::Female, WeightAgeGroup::Seniors, &[57, 63, 69, 75]),
    (Sex::Male, WeightAgeGroup::Veterans, &[68, 76, 84]),
    (Sex::Female, WeightAgeGroup::Veterans, &[60, 67, 74]),
];

/// Full-light and light-low share the same four rows, each variant with its own table.
const LIGHT: &[(Sex, WeightAgeGroup, &[u32])] = &[
    (Sex::Male, WeightAgeGroup::Juniors, &[50, 56, 62, 68, 75]),
    (Sex::Female, WeightAgeGroup::Juniors, &[45, 50, 55, 60, 65]),
    (Sex::Male, WeightAgeGroup::Adults, &[57, 63, 70, 78, 85]),
    (Sex::Female, WeightAgeGroup::Adults, &[50, 56, 62, 68, 75]),
];

pub fn weight_table_templates() -> Vec<WeightTable> {
    let sets = [
        (SparringVariant::Standard, STANDARD),
        (SparringVariant::FullLight, LIGHT),
        (SparringVariant::LightLow, LIGHT),
    ];
    sets.into_iter()
        .flat_map(|(variant, rows)| {
            rows.iter().map(move |&(sex, group, limits)| WeightTable {
                variant,
                sex,
                group,
                upper_limits_kg: limits.to_vec(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_variant_has_its_own_table() {
        let t = weight_table_templates();
        assert_eq!(t.len(), 18);
        let get = |v, s, g| {
            t.iter()
                .find(|x| x.variant == v && x.sex == s && x.group == g)
                .unwrap()
                .upper_limits_kg
                .clone()
        };
        assert_eq!(
            get(SparringVariant::Standard, Sex::Male, WeightAgeGroup::Adults),
            vec![57, 63, 69, 75, 81, 87]
        );
        assert_eq!(
            get(
                SparringVariant::FullLight,
                Sex::Male,
                WeightAgeGroup::Adults
            ),
            vec![57, 63, 70, 78, 85]
        );
        assert_eq!(
            get(
                SparringVariant::LightLow,
                Sex::Female,
                WeightAgeGroup::Juniors
            ),
            vec![45, 50, 55, 60, 65]
        );
    }

    #[test]
    fn table_gives_chain_with_open_top() {
        let c = WeightTable {
            variant: SparringVariant::Standard,
            sex: Sex::Male,
            group: WeightAgeGroup::Veterans,
            upper_limits_kg: vec![68, 76, 84],
        }
        .classes();
        assert_eq!(
            c,
            vec![
                WeightClass {
                    over: None,
                    upto: Some(Weight::kg(68))
                },
                WeightClass {
                    over: Some(Weight::kg(68)),
                    upto: Some(Weight::kg(76))
                },
                WeightClass {
                    over: Some(Weight::kg(76)),
                    upto: Some(Weight::kg(84))
                },
                WeightClass {
                    over: Some(Weight::kg(84)),
                    upto: None
                }
            ]
        );
    }
}
