//! Tul catalogue, qualification ceilings, tie draw and score types.

use rand::seq::IndexedRandom;
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

use crate::qual::{QualKind, Qualification};

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TulName(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TulKind {
    BaseForm,
    Pattern { no: u8 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TulInfo {
    pub name: TulName,
    pub kind: TulKind,
    /// Position in catalogue order, 0..=22.
    pub ladder: u8,
}

/// Federation data: names stay in Russian. Two base forms, then patterns 1-21.
const NAMES: [&str; 23] = [
    "Са Джу Джириги",
    "Са Джу Макги",
    "Чон-Джи",
    "Дан-Гун",
    "До-Сан",
    "Вон-Хё",
    "Юл-Гок",
    "Джун-Гун",
    "Тэ-Гэ",
    "Хва-Ранг",
    "Чунг-Му",
    "Кван-Ге",
    "По-Ун",
    "Ге-Бек",
    "Йи-Ам",
    "Чунг-Джанг",
    "Джуче",
    "Сам-Ил",
    "Ю-Син",
    "Че-Юнг",
    "Ён-Ге",
    "Ул-Дзи",
    "Мун-Му",
];

const CHON_JI_LADDER: u8 = 2;

pub fn tul_catalogue() -> Vec<TulInfo> {
    (0u8..)
        .zip(NAMES)
        .map(|(ladder, name)| TulInfo {
            name: TulName(name.to_string()),
            kind: if ladder < CHON_JI_LADDER {
                TulKind::BaseForm
            } else {
                TulKind::Pattern {
                    no: ladder - CHON_JI_LADDER + 1,
                }
            },
            ladder,
        })
        .collect()
}

fn ceiling_ladder(q: Qualification) -> u8 {
    match q.kind() {
        QualKind::Gup(10) => 0,
        QualKind::Gup(9) => 1,
        // 8 gup is pattern 1 (ladder 2), 1 gup is pattern 8 (ladder 9).
        QualKind::Gup(g) => 10 - g,
        QualKind::Dan(1) => 13,
        QualKind::Dan(2) => 16,
        QualKind::Dan(3) => 19,
        QualKind::Dan(_) => 22,
    }
}

/// Highest tul a competitor of the given qualification may be asked to perform (09 section 3.3).
pub fn tul_ceiling(q: Qualification) -> TulInfo {
    let ladder = ceiling_ladder(q);
    TulInfo {
        name: TulName(NAMES[usize::from(ladder)].to_string()),
        kind: if ladder < CHON_JI_LADDER {
            TulKind::BaseForm
        } else {
            TulKind::Pattern {
                no: ladder - CHON_JI_LADDER + 1,
            }
        },
        ladder,
    }
}

/// Tie-break pool, by the junior of the two (09 section 3.2).
pub fn tie_pool(a: Qualification, b: Qualification) -> Vec<TulName> {
    let ceiling = ceiling_ladder(a.min(b));
    // Base forms: all forms up to the ceiling. 8 gup: both forms plus Chon-Ji (DR24 exception).
    let (from, to) = if ceiling <= CHON_JI_LADDER {
        (0, ceiling)
    } else {
        (CHON_JI_LADDER, ceiling)
    };
    NAMES[usize::from(from)..=usize::from(to)]
        .iter()
        .map(|n| TulName((*n).to_string()))
        .collect()
}

/// What may be drawn before a bout: like `tie_pool`, except that the 8 gup tie exception does not
/// apply, so 8 gup performs only Чон-Джи.
pub fn meeting_pool(a: Qualification, b: Qualification) -> Vec<TulName> {
    if ceiling_ladder(a.min(b)) == CHON_JI_LADDER {
        vec![TulName(NAMES[usize::from(CHON_JI_LADDER)].to_string())]
    } else {
        tie_pool(a, b)
    }
}

/// Designated first-pass tul pool for black belts (ITF rule): 1st Dan+ perform one of their three
/// dan-level patterns on pass 1. Returns `None` for gup qualifications.
pub fn designated_dan_pool(q: Qualification) -> Option<Vec<TulName>> {
    let range = match q.kind() {
        QualKind::Gup(_) => return None,
        QualKind::Dan(1) => 11..=13,
        QualKind::Dan(2) => 14..=16,
        QualKind::Dan(3) => 17..=19,
        QualKind::Dan(_) => 20..=22,
    };
    Some(
        NAMES[range]
            .iter()
            .map(|n| TulName((*n).to_string()))
            .collect(),
    )
}

/// Tul pool for a specific pass of a meeting: for pass 1 of a non-tie-break bout between black
/// belts, restricts to the junior's designated dan pool; otherwise delegates to `tie_pool` or
/// `meeting_pool`.
pub fn meeting_pool_for_pass(
    a: Qualification,
    b: Qualification,
    pass_no: u8,
    tie_break: bool,
) -> Vec<TulName> {
    if !tie_break && pass_no == 1 {
        if let Some(dan_pool) = designated_dan_pool(a.min(b)) {
            return dan_pool;
        }
    }
    if tie_break {
        tie_pool(a, b)
    } else {
        meeting_pool(a, b)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TieTulDraw {
    pub tul: TulName,
    /// The unperformed part of the pool was exhausted.
    pub repeated: bool,
}

/// Uniform choice from `pool - performed`; when that is empty, uniform from the pool.
/// `None` only for an empty pool.
pub fn draw_tie_tul(pool: &[TulName], performed: &[TulName], seed: u64) -> Option<TieTulDraw> {
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    let fresh: Vec<&TulName> = pool.iter().filter(|t| !performed.contains(t)).collect();
    if let Some(t) = fresh.choose(&mut rng) {
        return Some(TieTulDraw {
            tul: (*t).clone(),
            repeated: false,
        });
    }
    pool.choose(&mut rng).map(|t| TieTulDraw {
        tul: t.clone(),
        repeated: true,
    })
}

/// The rule of `draw_tie_tul`; `performed` = earlier tuls of this meeting.
pub fn draw_meeting_tul(pool: &[TulName], performed: &[TulName], seed: u64) -> Option<TieTulDraw> {
    draw_tie_tul(pool, performed, seed)
}

/// How the tul of a pass was chosen; `Manual` = the paper cards (09 section 3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TulSelection {
    Assigned,
    Drawn { seed: u64 },
    Manual,
}

/// Tenths of a point: 10 points = `Tenths(100)`, no floats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Tenths(u16);

impl Tenths {
    pub fn new(v: u16) -> Tenths {
        Tenths(v)
    }

    pub fn get(self) -> u16 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TulScore {
    Single(Tenths),
    TwoPart {
        technique: Tenths,
        presentation: Tenths,
    },
}

impl TulScore {
    /// 0..=100 in steps of 2 (09 section 3.1).
    pub fn single(t: u16) -> Option<TulScore> {
        (t <= 100 && t.is_multiple_of(2)).then_some(TulScore::Single(Tenths(t)))
    }

    /// Technique 0..=60 step 2; presentation 0..=40 step 5 (09 sections 5.3, 5.5).
    pub fn two_part(technique: u16, presentation: u16) -> Option<TulScore> {
        let ok = technique <= 60
            && technique.is_multiple_of(2)
            && presentation <= 40
            && presentation.is_multiple_of(5);
        ok.then_some(TulScore::TwoPart {
            technique: Tenths(technique),
            presentation: Tenths(presentation),
        })
    }

    pub fn total(self) -> Tenths {
        match self {
            TulScore::Single(t) => t,
            TulScore::TwoPart {
                technique,
                presentation,
            } => Tenths(technique.0 + presentation.0),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::qual::Qualification;

    fn names(v: &[TulName]) -> Vec<&str> {
        v.iter().map(|n| n.0.as_str()).collect()
    }
    fn q_gup(n: u8) -> Qualification {
        Qualification::gup(n).unwrap()
    }
    fn q_dan(n: u8) -> Qualification {
        Qualification::dan(n).unwrap()
    }

    #[test]
    fn catalogue_has_two_forms_and_twenty_one_patterns() {
        let c = tul_catalogue();
        assert_eq!(c.len(), 23);
        assert_eq!(c.iter().filter(|t| t.kind == TulKind::BaseForm).count(), 2);
        let by_no = |n| {
            c.iter()
                .find(|t| t.kind == TulKind::Pattern { no: n })
                .unwrap()
                .name
                .0
                .as_str()
        };
        assert_eq!(by_no(1), "Чон-Джи");
        assert_eq!(by_no(12), "Ге-Бек");
        assert_eq!(by_no(15), "Джуче");
        assert_eq!(by_no(18), "Че-Юнг");
        assert_eq!(by_no(21), "Мун-Му");
        for (i, t) in c.iter().enumerate() {
            assert_eq!(usize::from(t.ladder), i);
        }
    }

    #[test]
    fn federation_card_spellings_are_pinned() {
        let c = tul_catalogue();
        let by_no = |n| {
            c.iter()
                .find(|t| t.kind == TulKind::Pattern { no: n })
                .unwrap()
                .name
                .0
                .as_str()
        };
        assert_eq!(by_no(13), "Йи-Ам");
        assert_eq!(by_no(16), "Сам-Ил");
        assert_eq!(by_no(20), "Ул-Дзи");
    }

    #[test]
    fn ceilings_follow_the_table() {
        for (q, name) in [
            (q_gup(10), "Са Джу Джириги"),
            (q_gup(9), "Са Джу Макги"),
            (q_gup(8), "Чон-Джи"),
            (q_gup(4), "Юл-Гок"),
            (q_gup(1), "Хва-Ранг"),
            (q_dan(1), "Ге-Бек"),
            (q_dan(2), "Джуче"),
            (q_dan(3), "Че-Юнг"),
            (q_dan(4), "Мун-Му"),
            (q_dan(6), "Мун-Му"),
            (q_dan(9), "Мун-Му"),
        ] {
            assert_eq!(tul_ceiling(q).name.0, name);
        }
    }

    #[test]
    fn tie_pool_uses_the_junior_and_the_eighth_gup_exception() {
        assert_eq!(names(&tie_pool(q_gup(10), q_gup(10))), ["Са Джу Джириги"]);
        assert_eq!(
            names(&tie_pool(q_gup(8), q_gup(8))),
            ["Са Джу Джириги", "Са Джу Макги", "Чон-Джи"]
        );
        assert_eq!(names(&tie_pool(q_gup(7), q_gup(7))), ["Чон-Джи", "Дан-Гун"]);
        assert_eq!(tie_pool(q_gup(5), q_gup(7)), tie_pool(q_gup(7), q_gup(7)));
        assert_eq!(tie_pool(q_dan(3), q_dan(2)).last().unwrap().0, "Джуче");
        assert_eq!(tie_pool(q_dan(1), q_dan(1)).len(), 12);
    }

    #[test]
    fn tie_draw_excludes_performed_until_exhausted() {
        let pool = tie_pool(q_gup(6), q_gup(6));
        let performed = vec![pool[0].clone()];
        for seed in 0..200 {
            let d = draw_tie_tul(&pool, &performed, seed).unwrap();
            assert_ne!(d.tul, pool[0]);
            assert!(!d.repeated);
        }
        let d = draw_tie_tul(&pool, &pool, 1).unwrap();
        assert!(d.repeated);
        assert!(pool.contains(&d.tul));
        assert_eq!(draw_tie_tul(&[], &[], 1), None);
        assert_eq!(
            draw_tie_tul(&pool, &performed, 7),
            draw_tie_tul(&pool, &performed, 7)
        );
    }

    #[test]
    fn meeting_pool_is_by_the_junior_without_the_eighth_gup_exception() {
        assert_eq!(
            names(&meeting_pool(q_gup(10), q_gup(10))),
            ["Са Джу Джириги"]
        );
        assert_eq!(
            names(&meeting_pool(q_gup(9), q_gup(9))),
            ["Са Джу Джириги", "Са Джу Макги"]
        );
        assert_eq!(names(&meeting_pool(q_gup(8), q_gup(8))), ["Чон-Джи"]);
        assert_eq!(names(&meeting_pool(q_gup(5), q_gup(8))), ["Чон-Джи"]);
        assert_eq!(
            names(&meeting_pool(q_gup(7), q_gup(7))),
            ["Чон-Джи", "Дан-Гун"]
        );
        let dan_pair = meeting_pool(q_dan(2), q_dan(1));
        assert_eq!(dan_pair, tie_pool(q_dan(1), q_dan(1)));
        assert_eq!(dan_pair.len(), 12);
        assert_eq!(dan_pair.last().unwrap().0, "Ге-Бек");
    }

    #[test]
    fn meeting_draw_is_seeded() {
        let pool = meeting_pool(q_gup(4), q_gup(4));
        for seed in 0..50 {
            assert_eq!(
                draw_meeting_tul(&pool, &[], seed),
                draw_meeting_tul(&pool, &[], seed)
            );
        }
        assert_eq!(
            draw_meeting_tul(&pool, &[], 42),
            Some(TieTulDraw {
                tul: TulName("Дан-Гун".to_string()),
                repeated: false
            })
        );
    }

    #[test]
    fn second_meeting_tul_excludes_the_first() {
        let pool = meeting_pool(q_gup(6), q_gup(6));
        let first = draw_meeting_tul(&pool, &[], 3).unwrap().tul;
        for seed in 0..200 {
            let second = draw_meeting_tul(&pool, std::slice::from_ref(&first), seed).unwrap();
            assert_ne!(second.tul, first);
            assert!(!second.repeated);
        }
        let only = meeting_pool(q_gup(8), q_gup(8));
        let repeat = draw_meeting_tul(&only, &only, 1).unwrap();
        assert_eq!(repeat.tul, only[0]);
        assert!(repeat.repeated);
        assert_eq!(draw_meeting_tul(&[], &[], 1), None);
    }

    #[test]
    fn scores_keep_their_steps() {
        assert_eq!(TulScore::single(100).unwrap().total().get(), 100);
        assert_eq!(TulScore::single(101), None);
        assert_eq!(TulScore::single(102), None);
        let two = TulScore::two_part(58, 35).unwrap();
        assert_eq!(two.total().get(), 93);
        assert_eq!(TulScore::two_part(61, 0), None);
        assert_eq!(TulScore::two_part(59, 0), None);
        assert_eq!(TulScore::two_part(60, 37), None);
        assert_eq!(TulScore::two_part(60, 45), None);
    }

    #[test]
    fn designated_dan_pool_and_meeting_pool_for_pass_follow_itf_dan_rules() {
        assert_eq!(designated_dan_pool(q_gup(1)), None);
        assert_eq!(designated_dan_pool(q_gup(10)), None);
        assert_eq!(
            names(&designated_dan_pool(q_dan(1)).unwrap()),
            ["Кван-Ге", "По-Ун", "Ге-Бек"]
        );
        assert_eq!(
            names(&designated_dan_pool(q_dan(2)).unwrap()),
            ["Йи-Ам", "Чунг-Джанг", "Джуче"]
        );
        assert_eq!(
            names(&designated_dan_pool(q_dan(3)).unwrap()),
            ["Сам-Ил", "Ю-Син", "Че-Юнг"]
        );
        assert_eq!(
            names(&designated_dan_pool(q_dan(4)).unwrap()),
            ["Ён-Ге", "Ул-Дзи", "Мун-Му"]
        );
        assert_eq!(
            names(&designated_dan_pool(q_dan(6)).unwrap()),
            ["Ён-Ге", "Ул-Дзи", "Мун-Му"]
        );

        // 1st Dan pass 1: only the 3 Dan-1 tuls.
        assert_eq!(
            names(&meeting_pool_for_pass(q_dan(1), q_dan(1), 1, false)),
            ["Кван-Ге", "По-Ун", "Ге-Бек"]
        );
        // Mixed 2nd Dan vs 1st Dan pass 1: uses junior (1st Dan).
        assert_eq!(
            names(&meeting_pool_for_pass(q_dan(2), q_dan(1), 1, false)),
            ["Кван-Ге", "По-Ун", "Ге-Бек"]
        );
        // 2nd Dan pass 1: only the 3 Dan-2 tuls.
        assert_eq!(
            names(&meeting_pool_for_pass(q_dan(2), q_dan(2), 1, false)),
            ["Йи-Ам", "Чунг-Джанг", "Джуче"]
        );
        // Pass 2: full pool up to ceiling.
        assert_eq!(
            meeting_pool_for_pass(q_dan(1), q_dan(1), 2, false),
            meeting_pool(q_dan(1), q_dan(1))
        );
        assert_eq!(
            meeting_pool_for_pass(q_dan(2), q_dan(2), 2, false),
            meeting_pool(q_dan(2), q_dan(2))
        );
        // Tie-break: full tie_pool even on pass 1.
        assert_eq!(
            meeting_pool_for_pass(q_dan(1), q_dan(1), 1, true),
            tie_pool(q_dan(1), q_dan(1))
        );
        // Gup: normal meeting_pool on pass 1.
        assert_eq!(
            meeting_pool_for_pass(q_gup(4), q_gup(4), 1, false),
            meeting_pool(q_gup(4), q_gup(4))
        );
        assert_eq!(
            meeting_pool_for_pass(q_gup(1), q_dan(1), 1, false),
            meeting_pool(q_gup(1), q_dan(1))
        );
    }
}
