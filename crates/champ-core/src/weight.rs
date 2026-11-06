//! Weights in grams; no floats in the domain.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Weight(u32);

impl Weight {
    pub fn grams(g: u32) -> Weight {
        Weight(g)
    }

    pub fn kg(kg: u32) -> Weight {
        Weight(kg.saturating_mul(1000))
    }

    pub fn as_grams(self) -> u32 {
        self.0
    }
}

/// `over < w <= upto`; `upto: None` is the open top class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct WeightClass {
    pub over: Option<Weight>,
    pub upto: Option<Weight>,
}

impl WeightClass {
    pub fn contains(&self, w: Weight) -> bool {
        self.over.is_none_or(|o| o < w) && self.upto.is_none_or(|u| w <= u)
    }

    pub fn is_valid(&self) -> bool {
        match (self.over, self.upto) {
            (Some(o), Some(u)) => o < u,
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lower_exclusive_upper_inclusive() {
        let c = WeightClass {
            over: Some(Weight::kg(50)),
            upto: Some(Weight::kg(56)),
        };
        assert!(!c.contains(Weight::kg(50)));
        assert!(c.contains(Weight::grams(50_001)));
        assert!(c.contains(Weight::kg(56)));
        assert!(!c.contains(Weight::grams(56_001)));
        let top = WeightClass {
            over: Some(Weight::kg(85)),
            upto: None,
        };
        assert!(!top.contains(Weight::kg(85)));
        assert!(top.contains(Weight::kg(120)));
        assert!(WeightClass {
            over: None,
            upto: Some(Weight::kg(30))
        }
        .contains(Weight::kg(30)));
        assert!(!WeightClass {
            over: Some(Weight::kg(60)),
            upto: Some(Weight::kg(54))
        }
        .is_valid());
    }

    #[test]
    fn grams_round_trip() {
        assert_eq!(Weight::kg(56).as_grams(), 56_000);
        assert_eq!(Weight::grams(50_001).as_grams(), 50_001);
    }
}
