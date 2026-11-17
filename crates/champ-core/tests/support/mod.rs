#![allow(dead_code)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use champ_core::{
    separation_key, Affiliation, AgeRule, AthleteEntry, CategoryScheme, Date, Delegation,
    DelegationId, Discipline, Division, DrawEntrant, EntryId, Participant, Qualification,
    ScoredFormat, SeparationLevel, Sex, SparringVariant, TournamentSettings, Weight,
};

pub mod legacy_tsv;

pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const CLUBS: u64 = 40;
const REGIONS: u64 = 8;

/// Small deterministic generator (SplitMix64); the support code needs no `rand` API.
struct Mix(u64);

impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `lo..=hi`.
    fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }

    fn chance(&mut self, per_mille: u64) -> bool {
        self.next() % 1000 < per_mille
    }
}

fn affiliation(club: u64) -> Affiliation {
    Affiliation {
        federation: String::new(),
        district: format!("Округ-{}", club % REGIONS % 4),
        region: format!("Регион-{}", club % REGIONS),
        department: String::new(),
        club: format!("Клуб-{club}"),
        city: String::new(),
        coach: String::new(),
    }
}

/// `n` entries named `Спортсмен-{i}` from 40 clubs in 8 regions, ages 6-40, qualifications
/// uniform in 0..=18, weights 20-110 kg. Flags: standard sparring and tul 0.6 each, breaking 0.3,
/// special technique 0.1; an entry that drew none gets tul so that it takes part somewhere.
pub fn synthetic_entries(n: usize, seed: u64) -> (Vec<Delegation>, Vec<AthleteEntry>) {
    let mut rng = Mix(seed);
    let delegations: Vec<Delegation> = (0..CLUBS)
        .map(|c| Delegation {
            id: DelegationId(c as i64 + 1),
            name: format!("Клуб-{c}"),
            affiliation: affiliation(c),
        })
        .collect();
    let entries = (0..n)
        .map(|i| {
            let club = rng.range(0, CLUBS - 1);
            let age = rng.range(6, 40) as i32;
            let qual = rng.range(0, 18) as u8;
            let grams = rng.range(20_000, 110_000) as u32;
            let mut disciplines = BTreeSet::new();
            // The 2025 scheme has no sparring below ten years: younger entries get tul only.
            if rng.chance(600) && age >= 10 {
                disciplines.insert(Discipline::Sparring(SparringVariant::Standard));
            }
            if rng.chance(600) {
                disciplines.insert(Discipline::Tul);
            }
            if rng.chance(300) {
                disciplines.insert(Discipline::Breaking);
            }
            if rng.chance(100) {
                disciplines.insert(Discipline::SpecialTechnique);
            }
            if disciplines.is_empty() {
                disciplines.insert(Discipline::Tul);
            }
            let sex = if rng.chance(500) {
                Sex::Male
            } else {
                Sex::Female
            };
            AthleteEntry {
                id: EntryId(i as i64 + 1),
                delegation_id: DelegationId(club as i64 + 1),
                full_name: format!("Спортсмен-{i}"),
                sex,
                birth_date: Date::new(2025 - age, 6, 1),
                sport_rank: None,
                tech_qual: Qualification::from_index(qual),
                tul_qual: None,
                weight: Some(Weight::grams(grams)),
                weight_text: format!("{}", grams / 1000),
                affiliation: affiliation(club),
                is_judge: false,
                document: None,
                source_file: None,
                disciplines,
            }
        })
        .collect();
    (delegations, entries)
}

/// The entrants of `d` for the draw, keyed at `level`.
pub fn draw_entrants(
    d: &Division,
    entries: &[AthleteEntry],
    level: SeparationLevel,
) -> Vec<DrawEntrant> {
    d.entrants
        .iter()
        .map(|e| {
            let key = match e.participant {
                Participant::Athlete(id) => entries
                    .iter()
                    .find(|a| a.id == id)
                    .and_then(|a| separation_key(&a.affiliation, level)),
                Participant::Team(_) => None,
            };
            DrawEntrant {
                id: e.id,
                key,
                seed: None,
            }
        })
        .collect()
}

pub fn settings_2025() -> TournamentSettings {
    let day = Date::new(2025, 11, 16).expect("valid date");
    TournamentSettings {
        start_date: day,
        end_date: day,
        age_rule: AgeRule::ByYear,
        power_events: vec![Discipline::Breaking],
        power_format: ScoredFormat::five_strikes(),
        ..TournamentSettings::default()
    }
}

/// The committed 2025 scheme from the reference data (no personal data).
pub fn real_scheme_3256() -> CategoryScheme {
    let text =
        legacy_tsv::read_cp1251_or_utf8(&repo_root().join("legacy/reference-data/twdages.tsv"))
            .expect("scheme file is readable");
    legacy_tsv::scheme_from_nodes(&legacy_tsv::parse_nodes(&text), 3256)
}
