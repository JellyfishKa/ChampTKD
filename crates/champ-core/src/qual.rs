//! Qualification scale: 10 gup (index 0) up to 9 dan (index 18).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct Qualification(u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum QualKind {
    Gup(u8),
    Dan(u8),
}

impl Qualification {
    pub const MIN: Qualification = Qualification(0);
    pub const MAX: Qualification = Qualification(18);

    pub fn from_index(i: u8) -> Option<Qualification> {
        (i <= Self::MAX.0).then_some(Qualification(i))
    }

    pub fn gup(n: u8) -> Option<Qualification> {
        (1..=10).contains(&n).then(|| Qualification(10 - n))
    }

    pub fn dan(n: u8) -> Option<Qualification> {
        (1..=9).contains(&n).then(|| Qualification(9 + n))
    }

    pub fn index(self) -> u8 {
        self.0
    }

    pub fn kind(self) -> QualKind {
        if self.0 < 10 {
            QualKind::Gup(10 - self.0)
        } else {
            QualKind::Dan(self.0 - 9)
        }
    }
}

impl From<Qualification> for u8 {
    fn from(q: Qualification) -> u8 {
        q.0
    }
}

impl TryFrom<u8> for Qualification {
    type Error = String;

    fn try_from(i: u8) -> Result<Self, Self::Error> {
        Qualification::from_index(i).ok_or_else(|| format!("qualification index {i} out of range"))
    }
}

/// Inclusive range; `None` on a side means open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct QualRange {
    pub from: Option<Qualification>,
    pub to: Option<Qualification>,
}

impl QualRange {
    pub fn contains(&self, q: Qualification) -> bool {
        self.from.is_none_or(|f| f <= q) && self.to.is_none_or(|t| q <= t)
    }

    pub fn is_valid(&self) -> bool {
        match (self.from, self.to) {
            (Some(f), Some(t)) => f <= t,
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_endpoints() {
        assert_eq!(Qualification::gup(10).unwrap().index(), 0);
        assert_eq!(Qualification::gup(1).unwrap().index(), 9);
        assert_eq!(Qualification::dan(1).unwrap().index(), 10);
        assert_eq!(Qualification::dan(9).unwrap().index(), 18);
        assert_eq!(Qualification::from_index(19), None);
        assert_eq!(Qualification::gup(0), None);
        assert_eq!(Qualification::gup(11), None);
        assert_eq!(Qualification::dan(10), None);
    }

    #[test]
    fn range_is_inclusive_and_open_ended() {
        let r = QualRange {
            from: Qualification::gup(6),
            to: Qualification::gup(5),
        };
        for (g, inside) in [(6, true), (5, true), (7, false), (4, false)] {
            assert_eq!(r.contains(Qualification::gup(g).unwrap()), inside);
        }
        let open = QualRange {
            from: Qualification::dan(1),
            to: None,
        };
        assert!(open.contains(Qualification::dan(9).unwrap()));
        assert!(!open.contains(Qualification::gup(1).unwrap()));
        assert!(!QualRange {
            from: Qualification::gup(1),
            to: Qualification::gup(2)
        }
        .is_valid());
    }

    #[test]
    fn kind_and_serde_guard() {
        assert_eq!(Qualification::gup(7).unwrap().kind(), QualKind::Gup(7));
        assert_eq!(Qualification::dan(3).unwrap().kind(), QualKind::Dan(3));
        assert_eq!(Qualification::MIN.kind(), QualKind::Gup(10));
        assert_eq!(Qualification::MAX.kind(), QualKind::Dan(9));
        assert!(Qualification::try_from(19).is_err());
    }
}
