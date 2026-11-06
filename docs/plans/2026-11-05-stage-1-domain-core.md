# Stage 1 — Domain Core Implementation Plan

**Goal:** A fully tested `champ-core` library that turns entries plus a category scheme into divisions, draws brackets in both modes, decides bouts by judges' votes, runs tul meetings, team matches and scored events, advances winners, computes places and standings, keeps the mandate and protest journals, and a `champ-store` library that persists all of it in one SQLite file with versioned migrations — verified against the real 2025 tournament when its dump is present locally.

**Architecture:** `champ-core` is pure: no IO, no clock, no global randomness. Dates, timestamps and the RNG seed are inputs. Every domain operation is a function from an explicit state to a new state or an error enum, so the UI (stage 4), the mat (stage 3) and sync (stage 5) all call the same code. `champ-store` maps core aggregates to SQLite tables and back; it never contains rules. Standings, medals and leaderboards are computed from bracket and scored state, never stored.

**Tech Stack:** Rust stable (pinned by `rust-toolchain.toml` from stage 0); crates: `serde` (derive), `thiserror`, `rand` + `rand_chacha` (seeded draws), `proptest` (dev), `rusqlite` with `bundled` feature, `serde_json` (store only), `encoding_rs` (dev, cp1251 dumps), `tempfile` (dev). All are Apache-2.0/MIT and must pass `cargo deny check licenses`.

**Spec:** `docs/specs/2026-11-05-champtkd-design.md` sections 5, 11, 12 (stage 1). **Rule priority (spec §5): an owner decision [З] wins, then the newer federation document, then everything else.** Judging rules and exact values: `docs/legacy/09-judging-rules.md` (cited below as «09 §n»). Legacy data rules: `docs/legacy/08-domain-rules.md` (sections 1–3, 6.4, 7). Legacy behaviours the secretary relies on: `docs/legacy/06-feature-inventory.md` sections 4, 5. Code, comments, identifiers and commit messages are in English; no user-facing strings in these crates (labels such as «до 54 кг» are rendered by the UI from structured data). Tul names are federation data, not interface text, and stay in their Russian form.

## Global Constraints

- License: Apache-2.0. Every dependency must have an Apache-2.0-compatible license; no GPL, AGPL or LGPL. Root has `LICENSE` and `NOTICE`.
- Platform: Windows 10 and 11, both `x86_64-pc-windows-msvc` and `i686-pc-windows-msvc`.
- `legacy/original/` is never committed and never read by the build. Do not copy any legacy asset (sounds, images, templates) into the product. Federation documents under `judge/` are not read by the build or by this plan's tests either.
- No personal data in the repository: fixtures use invented names and invented document numbers only (`RU-00-000000`). A real sports passport, dan card, medical document, judge record or protest never appears in a fixture.
- Library crates carry `#![forbid(unsafe_code)]`.
- Stage-specific:
  - `champ-core` depends on no crate that does IO, reads the clock or touches the environment. `std::time`, `std::fs`, `std::env` are not used (enforced by `tests/purity.rs` in Task 1). Tests alone may use `Instant` (Task 26).
  - Every draw is reproducible: same inputs + same `seed: u64` → identical result (`rand_chacha::ChaCha8Rng::seed_from_u64`). This covers the bracket draw, the tie-tul draw, the re-round strike draw and the scored performance order.
  - **Names are never rewritten.** `full_name` and every other stored string keep `ё` and the original case. `tidy_name` only fixes whitespace. The `ё`→`е` folding exists only inside `MatchKey`, which has no serde derive and no conversion to `String`, so it cannot be stored by accident. `tests/purity.rs` fails if `'ё'` appears in `champ-core/src` outside `text.rs`; `round_trip.rs` fails if `champ-store/src` mentions `MatchKey`.
  - **Winners come from votes, never from a grand total.** Every vote decision goes through `VoteTally::decision` (Task 6).
  - `champ-store`: SQLite via `rusqlite` `bundled`; `PRAGMA journal_mode=WAL`, `PRAGMA foreign_keys=ON`, `PRAGMA synchronous=FULL`; schema version in `PRAGMA user_version`; every public write runs inside one transaction.
  - The golden test reads `legacy/original/C-ПрограммаTWD/dump/*.txt` only when that directory exists and never writes anything derived from it under the repository. Test code that parses the dump lives under `tests/`, not in product code.
  - Scale: 2000 entries / 500 divisions — grouping and a draw of all divisions each finish under 1 s in release mode (the CI bound is 5 s to tolerate slow runners).
  - No `unwrap`/`expect` in non-test code of either crate (`clippy::unwrap_used`, `clippy::expect_used` denied at crate level).

## Review Focus

1. **Tiny divisions — 1 or 2 entrants** (2025 had 17 groups of two and several of one): one entrant → a one-slot bracket, zero bouts, place 1 at once, and `DivisionWarning::SingleEntrant`; two entrants → exactly one bout, places 1 and 2, no thirds, and enabling the third-place bout is rejected with `BracketError::NoSemifinals`. Tests in Task 4, Task 9, Task 12.
2. **Awkward sizes and clubs — 33 entrants, or everyone from one club**: 33 → bracket of 64, 31 walkovers, no bye meets a bye, entry-round losers get range 33–64; one club → the draw still succeeds with `DrawReport { unavoidable_conflicts: 4, .. }` for eight entrants instead of an error. Tests in Task 9, Task 12.
3. **Entry that cannot be placed cleanly — matches two categories, or lacks birth date / qualification / weight** (12 legacy entries with weight «нет»): never placed into a guessed category; reported with the exact `UnassignedReason` (`Ambiguous { candidates }`, `MissingBirthDate`, `MissingQualification`, `MissingWeight`) and still placed for disciplines that do not need the missing value (tul needs no weight). Test in Task 4.
4. **Duplicate or oddly written names** (one real duplicate pair in 2025; `Ё`, hyphens, double and trailing spaces, mixed case): both duplicates are kept and flagged `DivisionWarning::PossibleDuplicate { a, b }`; «Иванов-Петров  Ё.» and «иванов-петров ё.» give one `MatchKey`; names survive the store byte-for-byte and `ё` is never replaced in anything stored or returned as a label. Tests in Task 1, Task 4, Task 16, Task 22, Task 23.
5. **Results arriving twice, out of order, or after a late add** (sync replays, mat reconnects): an identical result again is a no-op `Ok`; a different one is `BracketError::AlreadyDecided`; a result for a half-known pair is `BoutNotReady`; adding an entrant whose sibling already advanced by walkover retracts the walkover unless the next bout is played (`LaterBoutPlayed`). Tests in Task 8, Task 11.
6. **Votes against totals**: 1–3–0 is a tie; a declared winner the votes do not support is refused; two tuls vote by each judge's sum, so the grand total can favour the loser; a team can win on votes while losing more bouts. Tests in Task 6, Task 11, Task 13, Task 14.
7. **Undoing played history**: a protest decision on an early bout cascades through every later bout that winner played, keeps the old results in `Bout::reverted`, and recomputes places; disqualifying both leaves a `Vacant` slot that gives the next opponent a walkover; a disqualification withdraws from remaining brackets but never touches a finished division's medal. Tests in Task 17, Task 18.
8. **Scored events**: a tie for a prize place stays unresolved through any number of re-rounds, a tie below the prizes shares the place and skips the next, 0 in the main round eliminates without a medal, and the live leaderboard is right after every single strike. Tests in Task 15.

## File Structure

```
crates/champ-core/
  Cargo.toml
  src/lib.rs                  module list, re-exports, crate-level lint denies
  src/ids.rs                  newtype ids
  src/qual.rs                 Qualification, QualRange
  src/weight.rs               Weight, WeightClass
  src/age.rs                  Date, TimeOfDay, Timestamp, AgeRule, AgeRange, age_on
  src/text.rs                 tidy_name, MatchKey (the only place that folds ё for comparison)
  src/entry.rs                Delegation, Affiliation, AthleteEntry, AthleteDocument, Team, TeamMember, Discipline, SparringVariant, Mode
  src/tournament.rs           TournamentSettings, TournamentStatus, StandingsSettings, ScoredFormat, SeparationLevel, DrawMode, rule settings and defaults
  src/scheme.rs               CategoryScheme, AgeGroup, Category, Reporting, TulsPerMeeting, RoundRules, SchemeError
  src/weight_tables.rs        WeightTable, weight_table_templates (per variant, scheme data)
  src/division.rs             Division, DivisionEntry, Participant, DivisionFormat, DivisionError, manual ops
  src/grouping.rs             assign(), Grouping, UnassignedReason, DivisionWarning
  src/votes.rs                Side, Vote, VoteTally, VoteDecision, JudgeTotal, SideStats, deductions, disqualification by penalties
  src/tul.rs                  TulName, tul_catalogue, tul_ceiling, tie_pool, draw_tie_tul, Tenths, TulScore
  src/bracket/mod.rs          Bracket, Slot, SlotRef, BoutKey, Outcome, BracketError, structure ops
  src/bracket/draw.rs         draw(), ManualSeed, seeding position order, legacy placement, DrawReport
  src/bracket/separation.rs   separation_key(), conflict counting
  src/bracket/result.rs       WinMethod, Attempt, AttemptScores, Bout, record/undo, advancement
  src/bracket/places.rs       Place, Medal, places()
  src/bracket/tul_meeting.rs  TulPass, TulMeetingStatus, record_tul_pass, votes by sum
  src/bracket/team_match.rs   TeamMatch, TeamBout, TeamScore, TeamMatchStatus, vote-sum score, extra bout
  src/scored.rs               ScoredList, StrikeResult, rounds, re-rounds, placings, leaderboard
  src/standings.rs            standings(), StandingRow, Medals
  src/discipline_action.rs    Disqualification, DqScope, DqReason, apply_disqualification
  src/protest.rs              Protest, ProtestDecision, apply_protest_decision
  src/mandate.rs              WeighIn, MedicalAdmission, transfer_allowed, check_medical
  src/correction.rs           Correction, diff_entry, correction_impact
  src/judges.rs               Judge, JudgeRole, JudgeCategory, Mat, Brigade, required_brigade, brigade_warnings
  src/ldj.rs                  LdjFile, LdjRow, field parsers, validate_ldj, ldj_to_entries
  tests/support/mod.rs        synthetic generators, legacy TSV node parser (tests only)
  tests/support/legacy_tsv.rs
  tests/purity.rs             no IO in core; ё folding only in text.rs
  tests/properties.rs         proptest suite
  tests/scheme_reference.rs   loads legacy/reference-data/twdages.tsv
  tests/golden_2025.rs        skipped unless the dump directory exists
  tests/scale.rs              2000 entries / 500 divisions timing
crates/champ-store/
  Cargo.toml
  src/lib.rs
  src/migrations.rs           embedded SQL, apply()
  src/store.rs                Store: open, transactions, aggregates, journals
  src/mapping.rs              core <-> rows
  migrations/0001_initial.sql
  migrations/0002_mandate_and_judging.sql
  tests/round_trip.rs
  tests/journals.rs
```

---

### Task 1: Core value types

**Files:**
- Create: `crates/champ-core/src/{ids.rs,qual.rs,weight.rs,age.rs,text.rs}`, `crates/champ-core/tests/purity.rs`
- Modify: `crates/champ-core/Cargo.toml` (add `serde`, `thiserror`), `crates/champ-core/src/lib.rs`

**Interfaces:**
- Produces:

Derives are not repeated in this plan: every public type in `champ-core` derives `Debug, Clone, PartialEq, Eq, Serialize, Deserialize`. Ids, fieldless enums, the value types of this task, `Discipline`, `SlotRef`, `BoutKey`, `Place`, `Tenths`, `TulScore`, `VoteTally`, `JudgeTotal`, `SideStats` add `Copy, Hash, PartialOrd, Ord`. `Affiliation`, `Medals`, `VoteTally`, `JudgeTotal`, `SideStats`, `TeamScore` add `Default`. Error enums derive `thiserror::Error` (and `StoreError` only `Debug`). `MatchKey` and `DrawEntrant` (which holds one) have **no** serde derive. Input structs that hold references (`GroupingInput`, `StandingsInput`, `ImpactInput`, `DqWorld`) derive nothing.

```rust
// ids.rs — newtypes over i64 (SQLite rowid): SchemeId, AgeGroupId, CategoryId, DelegationId, EntryId, TeamId, DivisionId, DivisionEntryId, BoutId,
//          MatId, JudgeId, BrigadeId, ProtestId, DisqualificationId, CorrectionId, WeighInId, MedicalId, LdjFileId
pub struct EntryId(pub i64); /* … same shape for each */

// qual.rs
pub struct Qualification(u8);                                  // index 0..=18 (08 §1.5)
impl Qualification {
    pub const MIN: Qualification = Qualification(0);           // 10 gup
    pub const MAX: Qualification = Qualification(18);          // 9 dan
    pub fn from_index(i: u8) -> Option<Qualification>;         // None if i > 18
    pub fn gup(n: u8) -> Option<Qualification>;                // 10..=1 → index 10-n
    pub fn dan(n: u8) -> Option<Qualification>;                // 1..=9  → index 9+n
    pub fn index(self) -> u8;
    pub fn kind(self) -> QualKind;                             // QualKind::Gup(n) | QualKind::Dan(n)
}
pub struct QualRange { pub from: Option<Qualification>, pub to: Option<Qualification> } // inclusive; None = open
impl QualRange { pub fn contains(&self, q: Qualification) -> bool; pub fn is_valid(&self) -> bool; /* from <= to */ }

// weight.rs
pub struct Weight(u32);                                        // grams; no floats in the domain
impl Weight { pub fn grams(g: u32) -> Weight; pub fn kg(kg: u32) -> Weight; pub fn as_grams(self) -> u32; }
pub struct WeightClass { pub over: Option<Weight>, pub upto: Option<Weight> } // over < w <= upto; upto None = «свыше»
impl WeightClass { pub fn contains(&self, w: Weight) -> bool; pub fn is_valid(&self) -> bool; }

// age.rs
pub struct Date { pub year: i32, pub month: u8, pub day: u8 }
impl Date {
    pub fn new(year: i32, month: u8, day: u8) -> Option<Date>;  // Gregorian validity incl. leap years
    pub fn add_months(self, months: u16) -> Date;               // clamps to the last day of the target month
}
pub struct TimeOfDay { pub hour: u8, pub minute: u8 }
impl TimeOfDay { pub fn new(hour: u8, minute: u8) -> Option<TimeOfDay>; }
pub struct Timestamp { pub date: Date, pub time: TimeOfDay }     // always an input; core never reads the clock
pub enum AgeRule { ByYear, FullYearsOnDate, ItfMinusOne }       // Default = ByYear [З]
pub fn age_on(rule: AgeRule, birth: Date, on: Date) -> Option<u16>; // None if birth > on or the result would be negative
pub struct AgeRange { pub from: u16, pub to: Option<u16> }      // inclusive; None = «от N лет»
impl AgeRange { pub fn contains(&self, age: u16) -> bool; }

// text.rs
pub fn tidy_name(s: &str) -> String;     // trim and collapse internal whitespace to one space; case and ё untouched. The only rewrite ever applied to a name, at import.
pub struct MatchKey(String);             // comparison only: no serde, no Into<String>, never stored
impl MatchKey {
    pub fn of(s: &str) -> MatchKey;      // tidy_name + Unicode lowercase + 'ё'→'е'
    pub fn pair(a: &str, b: &str) -> MatchKey; // of(a) + '\u{1f}' + of(b)
    pub fn as_str(&self) -> &str;
    pub fn is_empty(&self) -> bool;
}
```

- [ ] **Step 1: Write the failing tests** (unit tests inside each module, plus `tests/purity.rs`):

```rust
// qual.rs
#[test] fn scale_endpoints() {
    assert_eq!(Qualification::gup(10).unwrap().index(), 0); assert_eq!(Qualification::gup(1).unwrap().index(), 9);
    assert_eq!(Qualification::dan(1).unwrap().index(), 10);  assert_eq!(Qualification::dan(9).unwrap().index(), 18);
    assert_eq!(Qualification::from_index(19), None); assert_eq!(Qualification::gup(0), None);
    assert_eq!(Qualification::gup(11), None); assert_eq!(Qualification::dan(10), None);
}
#[test] fn range_is_inclusive_and_open_ended() {
    let r = QualRange { from: Qualification::gup(6), to: Qualification::gup(5) };
    for (g, inside) in [(6, true), (5, true), (7, false), (4, false)] { assert_eq!(r.contains(Qualification::gup(g).unwrap()), inside); }
    let open = QualRange { from: Qualification::dan(1), to: None };
    assert!(open.contains(Qualification::dan(9).unwrap())); assert!(!open.contains(Qualification::gup(1).unwrap()));
    assert!(!QualRange { from: Qualification::gup(1), to: Qualification::gup(2) }.is_valid());
}
// weight.rs
#[test] fn lower_exclusive_upper_inclusive() {
    let c = WeightClass { over: Some(Weight::kg(50)), upto: Some(Weight::kg(56)) };
    assert!(!c.contains(Weight::kg(50))); assert!(c.contains(Weight::grams(50_001)));
    assert!(c.contains(Weight::kg(56))); assert!(!c.contains(Weight::grams(56_001)));
    let top = WeightClass { over: Some(Weight::kg(85)), upto: None };
    assert!(!top.contains(Weight::kg(85))); assert!(top.contains(Weight::kg(120)));
    assert!(WeightClass { over: None, upto: Some(Weight::kg(30)) }.contains(Weight::kg(30)));
    assert!(!WeightClass { over: Some(Weight::kg(60)), upto: Some(Weight::kg(54)) }.is_valid());
}
// age.rs — tournament starts 16.11.2025
#[test] fn age_rules() {
    let t = Date::new(2025, 11, 16).unwrap();
    assert_eq!(AgeRule::default(), AgeRule::ByYear);
    assert_eq!(age_on(AgeRule::ByYear, Date::new(2013, 12, 31).unwrap(), t), Some(12));
    assert_eq!(age_on(AgeRule::FullYearsOnDate, Date::new(2013, 12, 31).unwrap(), t), Some(11));
    assert_eq!(age_on(AgeRule::FullYearsOnDate, Date::new(2013, 11, 16).unwrap(), t), Some(12)); // birthday today counts
    assert_eq!(age_on(AgeRule::FullYearsOnDate, Date::new(2013, 11, 17).unwrap(), t), Some(11));
    assert_eq!(age_on(AgeRule::ByYear, Date::new(2026, 1, 1).unwrap(), t), None);
    let leap = Date::new(2012, 2, 29).unwrap();                                                  // leap-day birthday
    assert_eq!(age_on(AgeRule::FullYearsOnDate, leap, Date::new(2025, 2, 28).unwrap()), Some(12));
    assert_eq!(age_on(AgeRule::FullYearsOnDate, leap, Date::new(2025, 3, 1).unwrap()), Some(13));
    assert_eq!(Date::new(2025, 2, 29), None);
    assert!(AgeRange { from: 18, to: None }.contains(90)); assert!(!AgeRange { from: 14, to: Some(17) }.contains(18));
}
#[test] fn itf_rule_is_year_difference_minus_one() {                                             // 09 §1.1: born 2001, tournament 2019
    let t = Date::new(2019, 6, 1).unwrap(); let b = Date::new(2001, 3, 1).unwrap();
    assert_eq!(age_on(AgeRule::ByYear, b, t), Some(18)); assert_eq!(age_on(AgeRule::ItfMinusOne, b, t), Some(17));
    assert_eq!(age_on(AgeRule::ItfMinusOne, Date::new(2019, 1, 1).unwrap(), t), None);           // would be −1
}
#[test] fn add_months_clamps() {
    assert_eq!(Date::new(2025, 8, 31).unwrap().add_months(6), Date::new(2026, 2, 28).unwrap());
    assert_eq!(Date::new(2023, 8, 31).unwrap().add_months(6), Date::new(2024, 2, 29).unwrap());
    assert_eq!(Date::new(2025, 11, 16).unwrap().add_months(12), Date::new(2026, 11, 16).unwrap());
}
// text.rs
#[test] fn match_key_normalisation() {
    assert_eq!(MatchKey::of("  Иванов-Петров  Ё. "), MatchKey::of("иванов-петров ё."));
    assert_eq!(MatchKey::of("СК \"Тигр\"").as_str(), "ск \"тигр\""); assert_eq!(MatchKey::of("Mordovia\tRM").as_str(), "mordovia rm");
    assert_eq!(MatchKey::of("Семёнов"), MatchKey::of("Семенов"));    // comparison folds ё
}
#[test] fn tidy_name_never_touches_yo_or_case() {
    assert_eq!(tidy_name("  Семёнова   Алёна "), "Семёнова Алёна");
    assert_eq!(tidy_name("ЁЛКИНА"), "ЁЛКИНА");
}
// tests/purity.rs — walks crates/champ-core/src
#[test] fn core_has_no_io() { /* no file contains "std::time", "std::fs", "std::env" */ }
#[test] fn yo_folding_lives_only_in_text_rs() { /* the character 'ё' as a char literal occurs in text.rs and nowhere else under src/ */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core`. Expected: compile errors, modules missing.
- [ ] **Step 3: Implement** — the signatures above in the listed files. `lib.rs` declares the modules, re-exports every public type at crate root, and adds `#![deny(clippy::unwrap_used, clippy::expect_used)]` (tests may `#[allow]`). `age_on` for `FullYearsOnDate`: `t.year - b.year`, minus one when `(t.month, t.day) < (b.month, b.day)`. For `ByYear`: `t.year - b.year`. For `ItfMinusOne`: `t.year - b.year - 1`. `Date` validity: months 1–12, day within month length, Gregorian leap rule.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → all passed; `cargo clippy -p champ-core --all-targets -- -D warnings` clean.
- [ ] **Step 5: Commit** — `feat(core): value types for qualification, weight, age, time and comparison keys`

---

### Task 2: Entries, teams and tournament settings

**Files:**
- Create: `crates/champ-core/src/{entry.rs,tournament.rs}`

**Interfaces:**
- Consumes: Task 1 types.
- Produces:

```rust
// entry.rs
pub enum Sex { Male, Female }
pub enum Mode { Individual, Team, Pair }
pub enum SparringVariant { Standard, FullLight, LightLow }
pub enum Discipline {
    Sparring(SparringVariant), Tul,
    Traditional,                                             // постановочный спарринг; always Mode::Pair
    Breaking, PowerMeter, ChildPower, SpecialTechnique,      // scored events, four separate disciplines (09 §4.1)
}
impl Discipline {
    pub fn is_scored(self) -> bool;                          // Breaking | PowerMeter | ChildPower | SpecialTechnique
    pub fn needs_weight(self) -> bool;                       // Sparring(_)
    pub fn is_power(self) -> bool;                           // Breaking | PowerMeter | ChildPower: the set the organiser picks from
}
pub enum AthleteDocument { Numbered(String), Pending }       // LDJ field «паспорт спортсмена или дан-карта»: one column, number `RU-..-…`, or «на оформлении»
pub struct Affiliation { pub district: String, pub region: String, pub department: String, pub club: String, pub city: String, pub coach: String } // as entered; empty = unknown; two coaches comma-separated (09 §7.1)
pub const FEDERAL_DISTRICTS: [&str; 8] = ["ДФО", "ПФО", "СЗФО", "СКФО", "СФО", "УФО", "ЦФО", "ЮФО"];
pub struct Delegation { pub id: DelegationId, pub name: String, pub affiliation: Affiliation }
pub struct AthleteEntry {
    pub id: EntryId, pub delegation_id: DelegationId,
    pub full_name: String,                                   // exactly as entered; only tidy_name may touch it, at import
    pub sex: Sex, pub birth_date: Option<Date>,
    pub sport_rank: Option<String>, pub tech_qual: Option<Qualification>, pub tul_qual: Option<Qualification>,
    pub weight: Option<Weight>, pub weight_text: String,     // original text ("70+", "47,5", "нет") kept for the secretary
    pub affiliation: Affiliation, pub is_judge: bool,
    pub document: Option<AthleteDocument>, pub source_file: Option<LdjFileId>,
    pub disciplines: BTreeSet<Discipline>,                   // programmes entered; Traditional here is informational, the pair is a Team
}
impl AthleteEntry { pub fn qual_for(&self, d: Discipline) -> Option<Qualification>; } // Tul: tul_qual.or(tech_qual); others: tech_qual
pub struct Team {
    pub id: TeamId, pub delegation_id: DelegationId, pub mode: Mode,   // Team or Pair (Individual is an error at validation)
    pub name: String, pub sex: Option<Sex>, pub age: Option<AgeRange>, pub qual: Option<QualRange>,
    pub disciplines: BTreeSet<Discipline>,                             // Mode::Pair: exactly {Traditional}
    pub members: Vec<TeamMember>, pub affiliation: Affiliation,
}
pub struct TeamMember { pub entry_id: EntryId, pub is_captain: bool, pub is_reserve: bool } // 5 + 1 (09 §5.1)
pub fn apply_delegation_defaults(d: &Delegation, e: &mut AthleteEntry, overwrite: bool) -> bool; // «Проставить всем»: fills empty fields (or all when overwrite); returns true if changed

// tournament.rs
pub enum TournamentStatus { AllRussian, Championship, YouthChampionship, Interregional, Other } // 09 §10: всероссийский, чемпионат, первенство, межрегиональный
pub enum SeparationLevel { None, Club, Region, ClubAndRegion, Department, District, Coach }
pub enum DrawMode { Spread, Legacy }
pub enum StandingsOrder { Medals, Points }                  // Medals = gold, silver, bronze descending, then label
pub struct PlacePoints { pub place: u16, pub points: u32 }
pub struct StandingsSettings {
    pub order: StandingsOrder, pub points: Vec<PlacePoints>, // empty by default
    pub medal_min_entrants: u16, pub level: SeparationLevel,
}
pub enum WeightTransferRule { ByCorrection, Forbidden }     // default ByCorrection [З]: a weight change is a correction, accepted any time and journaled (Task 20)
pub enum FlRemarkDeduction { EachTime, Once }               // default EachTime [З]: every completed set of three remarks costs a point; see Task 6
pub enum TiedThird { ShareTwoBronzes, Reround }             // open question 11
pub struct ScoredFormat { pub strikes: u8, pub strike_names: Vec<String> }       // strike_names empty or strikes long; the organiser names the strikes
impl ScoredFormat {
    pub fn default_for(d: Discipline) -> Option<ScoredFormat>; // power events: DEFAULT_POWER_STRIKES; SpecialTechnique: 5 (09 §4.2); others None
    pub fn five_strikes() -> ScoredFormat;                     // the large-tournament variant [З]
}
pub const DEFAULT_TEAM_ABSENT_PENALTY: u16 = 5;             // [З], per absent member
pub const DEFAULT_MEDAL_MIN_ENTRANTS: u16 = 4;
pub const DEFAULT_WEIGH_IN_TOLERANCE_G: u32 = 500;
pub const DEFAULT_FL_REMARK_DEDUCTION: FlRemarkDeduction = FlRemarkDeduction::EachTime; // [З]
pub const DEFAULT_POWER_STRIKES: u8 = 2;                    // open question 10
pub struct TournamentSettings {
    pub name: String, pub place: String, pub start_date: Date, pub end_date: Date, pub status: TournamentStatus,
    pub age_rule: AgeRule, pub scheme_id: SchemeId, pub separation: SeparationLevel, pub draw_mode: DrawMode,
    pub standings: StandingsSettings, pub team_absent_penalty: u16, pub weigh_in_tolerance: Weight,
    pub weight_transfer: WeightTransferRule, pub fl_remark_deduction: FlRemarkDeduction, pub tied_third: TiedThird,
    pub power_events: Vec<Discipline>,                       // [З] one or two, chosen by the organiser; a category may override (Task 3)
    pub power_format: ScoredFormat,                          // [З] strikes for power events unless the category sets its own; ScoredFormat::five_strikes() at large tournaments
}
pub enum TournamentError {
    #[error("end date is before start date")] EndBeforeStart,
    #[error("{count} power events selected: the organiser picks one or two")] BadPowerEventCount { count: usize },
    #[error("{0:?} is not a power event")] NotAPowerEvent(Discipline),
    #[error("power format needs at least one strike")] BadPowerFormat,
}
impl TournamentSettings {
    pub fn validate(&self) -> Result<(), TournamentError>;
    pub fn age_reference(&self) -> Date;                     // start_date
    pub fn last_day(&self) -> Date;                          // end_date; medical admission is checked against it
}
impl Default for TournamentSettings { /* constants above; age_rule ByYear, separation ClubAndRegion, draw_mode Spread, status Other, start = end = 2000-01-01, standings { Medals, [], 4, ClubAndRegion }, weight_transfer ByCorrection, tied_third ShareTwoBronzes, power_events [PowerMeter], power_format { strikes: DEFAULT_POWER_STRIKES, strike_names: [] }, other fields empty / SchemeId(0) */ }
```

- [ ] **Step 1: Write the failing tests** in `entry.rs` and `tournament.rs`:

```rust
#[test] fn tul_uses_floating_tul_qualification_when_present() {
    let mut e = fixture_entry(); e.tech_qual = Qualification::gup(4); e.tul_qual = Qualification::gup(6);
    assert_eq!(e.qual_for(Discipline::Tul), Qualification::gup(6));
    assert_eq!(e.qual_for(Discipline::Sparring(SparringVariant::Standard)), Qualification::gup(4));
    e.tul_qual = None; assert_eq!(e.qual_for(Discipline::Tul), Qualification::gup(4));
}
#[test] fn delegation_defaults_fill_only_empty_fields() {
    let d = Delegation { id: DelegationId(1), name: "СК Тигр".into(), affiliation: Affiliation { region: "Мордовия".into(), club: "Тигр".into(), ..Default::default() } };
    let mut e = fixture_entry(); e.affiliation.club = "Барс".into();
    assert!(apply_delegation_defaults(&d, &mut e, false));
    assert_eq!(e.affiliation.region, "Мордовия"); assert_eq!(e.affiliation.club, "Барс");
    assert!(apply_delegation_defaults(&d, &mut e, true)); assert_eq!(e.affiliation.club, "Тигр");
    assert!(!apply_delegation_defaults(&d, &mut e, true)); // nothing changed the second time
}
#[test] fn discipline_classes() {
    use Discipline::*;
    for d in [Breaking, PowerMeter, ChildPower, SpecialTechnique] { assert!(d.is_scored()); assert!(!d.needs_weight()); }
    for v in [SparringVariant::Standard, SparringVariant::FullLight, SparringVariant::LightLow] { assert!(Sparring(v).needs_weight()); assert!(!Sparring(v).is_scored()); }
    assert_ne!(Sparring(SparringVariant::FullLight), Sparring(SparringVariant::LightLow));
}
// tournament.rs
#[test] fn defaults_follow_the_owner() {
    let s = TournamentSettings::default();
    assert_eq!(s.age_rule, AgeRule::ByYear); assert_eq!(s.team_absent_penalty, 5);
    assert_eq!(s.standings.medal_min_entrants, 4); assert_eq!(s.standings.order, StandingsOrder::Medals); assert!(s.standings.points.is_empty());
    assert_eq!(s.weigh_in_tolerance, Weight::grams(500)); assert_eq!(s.fl_remark_deduction, FlRemarkDeduction::EachTime);
    assert_eq!(s.validate(), Ok(()));
}
#[test] fn the_organiser_picks_one_or_two_power_events() {
    use Discipline::*; let mut s = TournamentSettings::default();
    s.power_events = vec![Breaking, ChildPower]; assert_eq!(s.validate(), Ok(()));
    s.power_events = vec![]; assert_eq!(s.validate(), Err(TournamentError::BadPowerEventCount { count: 0 }));
    s.power_events = vec![Breaking, PowerMeter, ChildPower]; assert_eq!(s.validate(), Err(TournamentError::BadPowerEventCount { count: 3 }));
    s.power_events = vec![SpecialTechnique]; assert_eq!(s.validate(), Err(TournamentError::NotAPowerEvent(SpecialTechnique)));
}
#[test] fn the_strike_count_is_a_setting_with_a_five_strike_variant() {
    assert_eq!(ScoredFormat::default_for(Discipline::Breaking).unwrap().strikes, DEFAULT_POWER_STRIKES);
    assert_eq!(ScoredFormat::five_strikes().strikes, 5);
    assert_eq!(ScoredFormat::default_for(Discipline::SpecialTechnique).unwrap().strikes, 5);
    assert_eq!(ScoredFormat::default_for(Discipline::Tul), None);
    let mut s = TournamentSettings::default(); s.power_format = ScoredFormat::five_strikes(); assert_eq!(s.validate(), Ok(()));
    s.power_format.strikes = 0; assert_eq!(s.validate(), Err(TournamentError::BadPowerFormat));
}
#[test] fn dates_are_validated_and_named() {
    let mut s = TournamentSettings::default();
    s.start_date = Date::new(2026, 3, 1).unwrap(); s.end_date = Date::new(2026, 3, 3).unwrap();
    assert_eq!(s.validate(), Ok(())); assert_eq!(s.age_reference(), s.start_date); assert_eq!(s.last_day(), s.end_date);
    s.end_date = Date::new(2026, 2, 28).unwrap(); assert_eq!(s.validate(), Err(TournamentError::EndBeforeStart));
}
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core entry` → compile error.
- [ ] **Step 3: Implement** — as specified. `fixture_entry()` is a `#[cfg(test)]` helper with the invented name «Тестов Тест Тестович», born 2012-05-01, male, 5 gup, 40 kg, `document: Some(AthleteDocument::Pending)`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed; clippy clean.
- [ ] **Step 5: Commit** — `feat(core): entries, teams, disciplines and tournament settings`

---

### Task 3: Category scheme model, weight tables and reference-data loader

**Files:**
- Create: `crates/champ-core/src/{scheme.rs,weight_tables.rs}`, `crates/champ-core/tests/support/mod.rs`, `crates/champ-core/tests/support/legacy_tsv.rs`, `crates/champ-core/tests/scheme_reference.rs`

**Interfaces:**
- Consumes: Task 1–2 types.
- Produces:

```rust
// scheme.rs
pub struct CategoryScheme { pub id: SchemeId, pub name: String, pub age_groups: Vec<AgeGroup> }
pub struct AgeGroup { pub id: AgeGroupId, pub mode: Mode, pub name: String, pub sex: Sex, pub age: AgeRange,
                      pub round_rules: Option<RoundRules>, pub seq: u32, pub categories: Vec<Category> }
pub enum SparringTieBreak { ExtraRoundThenFirstTechnique, FirstTechniqueOnly }   // default the former: spec §5 [З]; 09 §2.1 variant kept for the КМ column
pub struct RoundRules { pub round_seconds: u16, pub break_seconds: u16, pub rounds: u8, pub tie_break: SparringTieBreak }
pub enum Reporting { Reporting, NonReporting }                                   // отчётная / неотчётная
pub enum TulsPerMeeting { One, Two }
pub struct Category {
    pub id: CategoryId, pub discipline: Discipline, pub qual: QualRange, pub weight: Option<WeightClass>, pub seq: u32,
    pub reporting: Reporting, pub tuls_per_meeting: TulsPerMeeting,
    pub scored_format: Option<ScoredFormat>,                 // None = tournament power_format for power events, ScoredFormat::default_for otherwise
    pub power_event: Option<bool>,                           // None = follow settings.power_events; Some = this category decides [З]
}
impl Category {
    pub fn new(id: CategoryId, discipline: Discipline, qual: QualRange, weight: Option<WeightClass>, seq: u32) -> Category; // Reporting, TulsPerMeeting::One, scored_format None, power_event None
    pub fn runs_in(&self, settings: &TournamentSettings) -> bool;                     // non-power disciplines always; power: power_event, else settings.power_events.contains
    pub fn effective_format(&self, settings: &TournamentSettings) -> Option<ScoredFormat>; // None for non-scored disciplines
}
pub enum SchemeError {
    #[error("age group {0:?}: invalid age range")] InvalidAgeRange(AgeGroupId),
    #[error("category {0:?}: invalid qualification range")] InvalidQualRange(CategoryId),
    #[error("category {0:?}: invalid weight class")] InvalidWeightClass(CategoryId),
    #[error("category {0:?}: Traditional belongs to Mode::Pair and only there")] DisciplineModeMismatch(CategoryId),
    #[error("category {0:?}: full-light and light-low are individual only")] VariantNotIndividual(CategoryId),
    #[error("category {0:?}: weight classes only apply to sparring")] WeightOnNonSparring(CategoryId),
    #[error("category {0:?}: scored format does not fit the discipline")] BadScoredFormat(CategoryId),
    #[error("age group {0:?}: more than two power events run")] TooManyPowerEvents(AgeGroupId),
    #[error("duplicate id {0}")] DuplicateId(i64),
}
impl CategoryScheme {
    pub fn validate(&self) -> Result<(), Vec<SchemeError>>;
    pub fn validate_power_events(&self, settings: &TournamentSettings) -> Result<(), Vec<SchemeError>>; // per age group, distinct power disciplines with runs_in ≤ 2
    pub fn category(&self, id: CategoryId) -> Option<(&AgeGroup, &Category)>;
}

// weight_tables.rs — templates only (09 §1.4): a scheme copies them into categories and may edit them freely
pub enum WeightAgeGroup { Cadets, Juniors, Adults, Seniors, Veterans }
pub struct WeightTable { pub variant: SparringVariant, pub sex: Sex, pub group: WeightAgeGroup, pub upper_limits_kg: Vec<u32> } // last limit also opens the «свыше» class
impl WeightTable { pub fn classes(&self) -> Vec<WeightClass>; }  // over/upto chain plus the open top class
pub fn weight_table_templates() -> Vec<WeightTable>;

// tests/support/legacy_tsv.rs (test-only; also used by Tasks 25–26)
pub struct Node { pub id: i64, pub up_id: i64, pub node_type: u32, pub seq: i64, pub attrs: BTreeMap<String, String> }
pub fn parse_nodes(text: &str) -> Vec<Node>;                   // header "Id\tUpId\tType\tSeq\tAttr"; Attr split on literal "\n", "\r\n" or real CR/LF; last duplicate key wins
pub fn read_cp1251_or_utf8(path: &Path) -> std::io::Result<String>; // tries UTF-8, falls back to encoding_rs::WINDOWS_1251
pub fn scheme_from_nodes(nodes: &[Node], scheme_id: i64) -> CategoryScheme; // 170→scheme, 178.mode, 171→AgeGroup, 173/176/172 path → Category; weight siblings sorted by weight → over/upto chain (08 §1.4); legacy sparring → Sparring(Standard), legacy power → Breaking (09 §4.2), legacy special → SpecialTechnique, pair → Traditional
```

Templates (09 §1.4, without the printing errors it lists): Standard — cadets M 40,45,50,55,60,65; cadets F 40,44,48,52,56,60; juniors M 50,55,60,65,70,75; juniors F 45,49,53,57,61,65; adults M 57,63,69,75,81,87; adults F 50,55,60,65,70,75; seniors M 63,70,77,84; seniors F 57,63,69,75; veterans M 68,76,84; veterans F 60,67,74. FullLight and LightLow, each with its own four rows — juniors M 50,56,62,68,75; juniors F 45,50,55,60,65; adults M 57,63,70,78,85; adults F 50,56,62,68,75.

- [ ] **Step 1: Write the failing tests**:

```rust
// scheme.rs
#[test] fn validate_reports_every_error() {
    let bad_qual = QualRange { from: Qualification::gup(1), to: Qualification::gup(3) };
    let s = CategoryScheme { id: SchemeId(1), name: "t".into(), age_groups: vec![AgeGroup { id: AgeGroupId(1), mode: Mode::Individual, name: "x".into(), sex: Sex::Male,
        age: AgeRange { from: 12, to: Some(10) }, round_rules: None, seq: 1, categories: vec![
            Category::new(CategoryId(1), Discipline::Tul, bad_qual, Some(WeightClass { over: None, upto: Some(Weight::kg(40)) }), 1),
            Category::new(CategoryId(1), Discipline::Traditional, QualRange { from: None, to: None }, None, 2) ] } ] };
    let errs = s.validate().unwrap_err();
    assert!(errs.contains(&SchemeError::InvalidAgeRange(AgeGroupId(1))));
    assert!(errs.contains(&SchemeError::InvalidQualRange(CategoryId(1))));
    assert!(errs.contains(&SchemeError::WeightOnNonSparring(CategoryId(1))));
    assert!(errs.contains(&SchemeError::DisciplineModeMismatch(CategoryId(1))));
    assert!(errs.contains(&SchemeError::DuplicateId(1)));
}
#[test] fn full_light_is_individual_only() { /* Mode::Team + Sparring(FullLight) → VariantNotIndividual; Mode::Team + Sparring(Standard) → Ok; Mode::Team + Tul → Ok */ }
#[test] fn format_comes_from_the_category_then_the_tournament() {
    let mut s = TournamentSettings::default(); s.power_events = vec![Discipline::Breaking]; s.power_format = ScoredFormat { strikes: 1, strike_names: vec![] };
    let mut c = Category::new(CategoryId(1), Discipline::Breaking, QualRange { from: None, to: None }, None, 1);
    assert_eq!(c.effective_format(&s).unwrap().strikes, 1);
    c.scored_format = Some(ScoredFormat::five_strikes()); assert_eq!(c.effective_format(&s).unwrap().strikes, 5);
    let tul = Category::new(CategoryId(2), Discipline::Tul, QualRange { from: None, to: None }, None, 2); assert_eq!(tul.effective_format(&s), None);
    /* Tul with Some(format) → BadScoredFormat; Breaking with strikes 0 → BadScoredFormat */
}
#[test] fn category_can_override_the_tournament_power_choice() {
    let mut s = TournamentSettings::default(); s.power_events = vec![Discipline::Breaking];
    let mut meter = Category::new(CategoryId(1), Discipline::PowerMeter, QualRange { from: None, to: None }, None, 1);
    assert!(!meter.runs_in(&s)); meter.power_event = Some(true); assert!(meter.runs_in(&s));
    let mut board = Category::new(CategoryId(2), Discipline::Breaking, QualRange { from: None, to: None }, None, 2);
    assert!(board.runs_in(&s)); board.power_event = Some(false); assert!(!board.runs_in(&s));
}
#[test] fn an_age_group_runs_at_most_two_power_events() { /* Breaking, PowerMeter, ChildPower categories all with power_event Some(true) → TooManyPowerEvents(group); one set to Some(false) → Ok */ }
// weight_tables.rs
#[test] fn each_variant_has_its_own_table() {
    let t = weight_table_templates(); assert_eq!(t.len(), 18);
    let get = |v, s, g| t.iter().find(|x| x.variant == v && x.sex == s && x.group == g).unwrap().upper_limits_kg.clone();
    assert_eq!(get(SparringVariant::Standard, Sex::Male, WeightAgeGroup::Adults), vec![57, 63, 69, 75, 81, 87]);
    assert_eq!(get(SparringVariant::FullLight, Sex::Male, WeightAgeGroup::Adults), vec![57, 63, 70, 78, 85]);
    assert_eq!(get(SparringVariant::LightLow, Sex::Female, WeightAgeGroup::Juniors), vec![45, 50, 55, 60, 65]);
}
#[test] fn table_gives_chain_with_open_top() {
    let c = WeightTable { variant: SparringVariant::Standard, sex: Sex::Male, group: WeightAgeGroup::Veterans, upper_limits_kg: vec![68, 76, 84] }.classes();
    assert_eq!(c, vec![WeightClass { over: None, upto: Some(Weight::kg(68)) }, WeightClass { over: Some(Weight::kg(68)), upto: Some(Weight::kg(76)) },
                       WeightClass { over: Some(Weight::kg(76)), upto: Some(Weight::kg(84)) }, WeightClass { over: Some(Weight::kg(84)), upto: None }]);
}
// tests/scheme_reference.rs — reads legacy/reference-data/twdages.tsv (committed, no personal data)
#[test] fn real_2025_scheme_loads_and_validates() {
    let nodes = parse_nodes(&read_cp1251_or_utf8(&repo_root().join("legacy/reference-data/twdages.tsv")).unwrap());
    let s = scheme_from_nodes(&nodes, 3256);
    assert_eq!(s.name, "Модель ЧиП РМ 2025");
    assert_eq!(s.age_groups.len(), 30);
    assert_eq!(s.age_groups.iter().map(|g| g.categories.len()).sum::<usize>(), 340); // leaves of the 173/176/172 tree: counted from the file
    assert_eq!(s.validate(), Ok(()));
    for g in &s.age_groups { assert_eq!(g.mode, Mode::Individual); }
}
#[test] fn weight_chain_from_siblings() { // 171 → 173 → 176(prg=0) → 172: «до 30», «до 36», «свыше 54», «до 54» (shuffled order)
    let nodes = parse_nodes("Id\tUpId\tType\tSeq\tAttr\n1\t0\t170\t1\tname=s\\n\n2\t1\t178\t1\tmode=0\\n\n3\t2\t171\t1\tname=a\\nsex=0\\nagefrom=10\\nageto=11\\n\n4\t3\t173\t1\tdanfrom=0\\ndanto=5\\n\n5\t4\t176\t1\tprg=0\\n\n6\t5\t172\t1\tabove=0\\nweight=30\\n\n7\t5\t172\t2\tabove=0\\nweight=36\\n\n8\t5\t172\t3\tabove=1\\nweight=54\\n\n9\t5\t172\t4\tabove=0\\nweight=54\\n");
    let s = scheme_from_nodes(&nodes, 1);
    let w: Vec<_> = s.age_groups[0].categories.iter().map(|c| c.weight.unwrap()).collect();
    assert_eq!(w, vec![
        WeightClass { over: None, upto: Some(Weight::kg(30)) }, WeightClass { over: Some(Weight::kg(30)), upto: Some(Weight::kg(36)) },
        WeightClass { over: Some(Weight::kg(36)), upto: Some(Weight::kg(54)) }, WeightClass { over: Some(Weight::kg(54)), upto: None } ]);
    assert_eq!(s.age_groups[0].categories[0].discipline, Discipline::Sparring(SparringVariant::Standard));
}
#[test] fn attr_parser_accepts_crlf_and_literal_backslash_n() { /* same key set from "a=1\r\nb=2" and "a=1\\nb=2\\n" */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core` → compile errors.
- [ ] **Step 3: Implement** — `scheme.rs` as above; `validate` collects all errors (does not stop at the first). `legacy_tsv.rs`: `encoding_rs` as dev-dependency; node tree walk from the scheme root; a 171 directly under 178 inherits `mode`; a 173 without `danto` → `to: None`; an age group without `ageto` → `to: None`; `rtime/rout/rnou` all present → `Some(RoundRules)` with `tie_break: ExtraRoundThenFirstTechnique`, otherwise `None`; `prgpt` ignored. Weight chain: sort the 172 siblings by `(weight, above)` ascending; the first «до W» gets `over: None`; each next «до W» gets `over = previous upto`; «свыше W» gets `over: Some(W), upto: None`. `repo_root()` in `support/mod.rs` = `CARGO_MANIFEST_DIR/../..`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): category scheme with sparring variants, weight tables and legacy TSV test loader`

---

### Task 4: Eligibility and automatic grouping

**Files:**
- Create: `crates/champ-core/src/division.rs` (types only; manual ops in Task 5), `crates/champ-core/src/grouping.rs`

**Interfaces:**
- Consumes: Tasks 1–3.
- Produces:

```rust
// division.rs
pub enum Participant { Athlete(EntryId), Team(TeamId) }
pub enum DivisionFormat { Bracket, ScoredList }
pub enum DivisionState { Draft, Drawn, Running, Finished } // derived, see Task 8
pub struct DivisionEntry { pub id: DivisionEntryId, pub participant: Participant, pub draw_number: Option<u16> }
pub struct Division {
    pub id: DivisionId, pub name: Option<String>,          // None = UI derives the label from the attributes below
    pub source_category: Option<CategoryId>,
    pub mode: Mode, pub discipline: Discipline, pub sex: Option<Sex>,
    pub age: Option<AgeRange>, pub qual: Option<QualRange>, pub weight: Option<WeightClass>,
    pub round_rules: Option<RoundRules>, pub format: DivisionFormat, pub reporting: Reporting,
    pub tuls_per_meeting: TulsPerMeeting, pub scored_format: Option<ScoredFormat>, pub third_place_match: bool,
    pub entrants: Vec<DivisionEntry>, pub seq: u32,
}
impl Division { pub fn format_for(discipline: Discipline) -> DivisionFormat; } // is_scored → ScoredList, else Bracket

// grouping.rs
pub enum UnassignedReason {
    MissingBirthDate, MissingQualification, MissingWeight,
    NoAgeGroupForSex, NoAgeGroupForAge { age: u16 }, NoCategoryForQualification { qual: Qualification },
    NoCategoryForDiscipline, NoWeightClass { weight: Weight },
    Ambiguous { candidates: Vec<CategoryId> },
    TeamMissingAttributes,                                   // team/pair without sex, age or qual
    TeamAttributesNotContained,                              // team range not inside any age group / category range
}
pub struct Unassigned { pub participant: Participant, pub mode: Mode, pub discipline: Discipline, pub reason: UnassignedReason }
pub enum DivisionWarning { SingleEntrant { division: DivisionId }, PossibleDuplicate { a: EntryId, b: EntryId } }
pub struct Grouping { pub divisions: Vec<Division>, pub unassigned: Vec<Unassigned>, pub warnings: Vec<DivisionWarning> }
pub struct GroupingInput<'a> { pub settings: &'a TournamentSettings, pub scheme: &'a CategoryScheme,
                               pub entries: &'a [AthleteEntry], pub teams: &'a [Team] }
pub fn assign(input: &GroupingInput, first_division_id: i64) -> Grouping; // ids allocated sequentially from first_division_id; DivisionEntryId from 1 within the call
pub fn eligible_categories(scheme: &CategoryScheme, settings: &TournamentSettings, e: &AthleteEntry, d: Discipline)
    -> Result<Vec<CategoryId>, UnassignedReason>;            // Ok is never empty; Ok with 2+ ids is what assign() turns into Ambiguous
```

Matching rules (08 §2.2), evaluated in this order for one `(entry, discipline)`; the reason is the first criterion at which no candidate remains:
1. age groups with `mode == Individual` and `sex == entry.sex` → else `NoAgeGroupForSex`;
2. `birth_date` present → else `MissingBirthDate`; `age_on(settings.age_rule, birth, settings.age_reference())` inside `age` → else `NoAgeGroupForAge`;
3. categories of those groups with `discipline == d` and `runs_in(settings)` → else `NoCategoryForDiscipline`;
4. `entry.qual_for(d)` present → else `MissingQualification`; `qual.contains` → else `NoCategoryForQualification`;
5. if any remaining category has `weight: Some(_)`: `entry.weight` present → else `MissingWeight`; keep categories whose class contains it (categories with `weight: None` also stay) → else `NoWeightClass`;
6. exactly one remains → assigned; more → `Ambiguous`.

`Discipline::Traditional` on an `AthleteEntry` produces neither a division nor an `Unassigned`: the pair enters as a `Team`. Teams: `mode == team.mode`; `team.sex`, `team.age`, `team.qual` all `Some` → else `TeamMissingAttributes`; age group with `sex == team.sex` whose `age` contains both `team.age.from` and `team.age.to` (an open team range matches only an open group range); for `Mode::Team` one category per discipline in `team.disciplines` whose `qual` contains the whole team range; for `Mode::Pair` the single `Traditional` category of the group → else `TeamAttributesNotContained`; several → `Ambiguous`. Divisions are created only for categories that received at least one participant, in scheme order (`age_group.seq`, `category.seq`), with `source_category`, attributes copied from the group/category (including `reporting`, `tuls_per_meeting`, and `scored_format: category.effective_format(settings)`), `name: None`, `format: Division::format_for(discipline)`. Duplicate detection: two entries with equal `MatchKey::of(full_name)` and equal `birth_date` (both `Some`).

- [ ] **Step 1: Write the failing tests** in `grouping.rs` using a `#[cfg(test)]` scheme: boys 10–11 with tul categories 10–9 gup, 8–7 gup; `Sparring(Standard)` 10–7 gup × weights «до 30», «до 36», «свыше 36»; girls 10–11 tul 10–1 gup; tournament start 2025-11-16, `ByYear`.

```rust
#[test] fn boy_with_two_flags_lands_in_two_divisions() { /* born 2014, 8 gup, 33 kg, {Sparring(Standard), Tul} → 2 divisions, 0 unassigned, source categories = tul 8–7 and sparring 30–36 */ }
#[test] fn missing_weight_blocks_only_sparring() {
    let spar = Discipline::Sparring(SparringVariant::Standard);
    let g = assign(&input_with(entry(|e| { e.weight = None; e.weight_text = "нет".into(); e.disciplines = [spar, Discipline::Tul].into(); })), 1);
    assert_eq!(g.divisions.len(), 1);
    assert_eq!(g.unassigned, vec![Unassigned { participant: Participant::Athlete(EntryId(1)), mode: Mode::Individual, discipline: spar, reason: UnassignedReason::MissingWeight }]);
}
#[test] fn missing_birth_date_and_qualification_reasons() { /* birth None → MissingBirthDate for every flag; birth ok, tech_qual None → MissingQualification */ }
#[test] fn wrong_sex_age_qual_weight_reasons() { /* girl with sparring flag → NoCategoryForDiscipline; boy age 13 → NoAgeGroupForAge{13}; boy 6 gup tul → NoCategoryForQualification; boy 36.0 kg goes to «до 36», boy 36.001 kg goes to «свыше 36»; scheme without «свыше» and 40 kg → NoWeightClass */ }
#[test] fn overlapping_categories_give_ambiguous() { /* add tul 9–8 gup overlapping 10–9: a 9 gup boy → Ambiguous{candidates:[c1,c2]} and no division contains him */ }
#[test] fn duplicate_entries_are_kept_and_flagged() { /* "Тестов Тест" ×2 same birth date → both in division, warnings contains PossibleDuplicate{a,b} */ }
#[test] fn yo_spelling_flags_a_duplicate_but_keeps_both_names() {
    /* "Семёнов Пётр" and "Семенов Петр", same birth date → PossibleDuplicate; the input entries are unchanged, full_name still contains ё */
}
#[test] fn single_entrant_division_is_flagged() { /* one girl tul → SingleEntrant{division} */ }
#[test] fn age_rule_changes_age_group() {
    /* born 2014-12-01: ByYear → 11 → boys 10–11; FullYearsOnDate → 10 → still 10–11; born 2013-12-01: ByYear 12 → NoAgeGroupForAge{12}, FullYearsOnDate 11 → assigned, ItfMinusOne 11 → assigned */
}
#[test] fn full_light_uses_its_own_categories() { /* scheme adds Sparring(FullLight) «до 36»; flag {Sparring(FullLight)} → that category; flag {Sparring(LightLow)} → NoCategoryForDiscipline */ }
#[test] fn team_needs_explicit_attributes_and_containment() { /* team without sex → TeamMissingAttributes; team boys 10–11, 10–7 gup, {Tul} with a Team-mode scheme → one division with Participant::Team; team 10–12 → TeamAttributesNotContained */ }
#[test] fn pair_lands_in_traditional_and_entry_flag_is_silent() { /* Mode::Pair team → Traditional division; an AthleteEntry flagged Traditional adds nothing to unassigned */ }
#[test] fn scored_disciplines_are_scored_lists_and_stay_separate() { /* power_events [Breaking, ChildPower], categories for all four scored disciplines, entrant flagged in all four → divisions Breaking, ChildPower, SpecialTechnique, each DivisionFormat::ScoredList with scored_format Some; PowerMeter → NoCategoryForDiscipline */ }
#[test] fn power_settings_reach_the_division() { /* power_format five_strikes → Breaking division has strikes 5; the PowerMeter category with power_event Some(true) and scored_format Some(2 strikes) → division exists with strikes 2 */ }
#[test] fn division_copies_reporting_and_tul_count() { /* tul category NonReporting, Two → Division::reporting NonReporting, tuls_per_meeting Two */ }
#[test] fn ids_are_deterministic() { /* assign twice → identical Grouping */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core grouping` → compile errors.
- [ ] **Step 3: Implement** — `eligible_categories` exactly in the order above; `assign` iterates entries in input order and `entry.disciplines` in enum order, then teams; builds divisions keyed by `CategoryId` in a `BTreeMap`, then emits them in scheme order.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): eligibility rules and automatic grouping with unassigned reasons`

---

### Task 5: Manual division operations

**Files:**
- Modify: `crates/champ-core/src/division.rs`

**Interfaces:**
- Consumes: Task 4.
- Produces:

```rust
pub enum DivisionError {
    #[error("division is not in draft state")] NotDraft,
    #[error("entrant not in division")] UnknownEntrant(DivisionEntryId),
    #[error("participant already in division")] AlreadyPresent(Participant),
    #[error("divisions differ in mode or discipline")] Incompatible,
    #[error("split would leave a side empty")] EmptySide,
}
impl Division {
    pub fn merge(a: &Division, b: &Division, new_id: DivisionId) -> Result<Division, DivisionError>;
    pub fn split(&self, to_move: &[DivisionEntryId], new_id: DivisionId) -> Result<(Division, Division), DivisionError>;
    pub fn add_participant(&mut self, p: Participant, id: DivisionEntryId) -> Result<(), DivisionError>;
    pub fn remove_entrant(&mut self, id: DivisionEntryId) -> Result<DivisionEntry, DivisionError>;
}
pub fn move_entrant(from: &mut Division, to: &mut Division, id: DivisionEntryId, new_id: DivisionEntryId) -> Result<(), DivisionError>;
```

Rules: all operations require `Draft` (no `draw_number` set on any entrant; after Task 8 the caller checks the bracket too — the store API in Task 23 enforces it). `merge`: same `mode` and `discipline` (so a full-light and a standard division never merge); `sex` kept if equal else `None`; `age`/`qual`/`weight` become the envelope (`min from`, `max to`, `None` wins as open); `round_rules`, `tuls_per_meeting`, `scored_format` from `a`; `reporting` is `Reporting` if either side is; `third_place_match = a || b`; `name: None`; `source_category: None`; entrants of `a` then `b`, keeping their `DivisionEntryId`s; a participant present in both → `AlreadyPresent`. `split`: both sides non-empty; the new division copies every attribute, `name: None`.

- [ ] **Step 1: Write the failing tests**:

```rust
#[test] fn merge_widens_ranges() { /* «до 30» 10–11 + «до 36» 10–11 → weight over None upto 36; age 10–11 + 12–13 → 10–13; qual 6–5 gup + 4–3 gup → 6–3 gup; open top wins */ }
#[test] fn merge_rejects_different_discipline() { /* tul + sparring → Incompatible; Sparring(Standard) + Sparring(FullLight) → Incompatible */ }
#[test] fn merge_keeps_the_stricter_reporting() { /* Reporting + NonReporting → Reporting */ }
#[test] fn split_keeps_all_entrants_once() { /* 5 entrants, move 2 → (3, 2); ids preserved; empty side → EmptySide */ }
#[test] fn move_entrant_between_divisions() { /* entrant leaves `from`, appears in `to` with new_id; unknown id → UnknownEntrant */ }
#[test] fn operations_refused_after_draw() { /* draw_number Some → NotDraft for merge, split, move, remove */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core division` → compile errors.
- [ ] **Step 3: Implement** — as specified.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): merge, split and move operations on divisions`

---

### Task 6: Judges' votes and sparring penalties

**Files:**
- Create: `crates/champ-core/src/votes.rs`

**Interfaces:**
- Consumes: `SparringVariant`, `FlRemarkDeduction`.
- Produces:

```rust
pub enum Side { Red, Blue }                                  // red is the upper slot of a pair (09 §6)
impl Side { pub fn other(self) -> Side; }
pub enum Vote { Red, Blue, Tie }
pub struct VoteTally { pub red: u8, pub blue: u8, pub tie: u8 }
pub enum VoteDecision { Winner(Side), Tie }
impl VoteTally {
    pub fn from_votes(votes: &[Vote]) -> VoteTally;
    pub fn decision(self) -> VoteDecision;                   // winner = strictly more votes than the opponent AND at least 2; everything else is Tie
}
pub fn vote_from_points(red: i32, blue: i32) -> Vote;
pub struct JudgeTotal { pub red: u16, pub blue: u16 }        // raw points from one side judge, before deductions; the switch's non-negative display is not used
pub struct SideStats { pub warnings: u8, pub remarks: u8 }   // предупреждения, замечания
pub fn deduction(stats: SideStats, variant: SparringVariant, rule: FlRemarkDeduction) -> u16;
pub fn penalties_disqualify(stats: SideStats, variant: SparringVariant) -> bool;
pub fn sparring_tally(judges: &[JudgeTotal], red: SideStats, blue: SideStats, variant: SparringVariant, rule: FlRemarkDeduction) -> VoteTally; // net = raw − deduction, may be negative (spec §5)
```

Rules (09 §2.3, §2.4). `Standard`: `deduction = remarks / 3 + warnings`; disqualified at 3 warnings; remarks never disqualify. `FullLight`/`LightLow`: every three remarks also count as one warning toward disqualification, so disqualified when `warnings + remarks / 3 >= 3`. Deduction with `FlRemarkDeduction::EachTime` (the default, owner decision [З]): every completed set of three remarks costs a point (3 → 1, 6 → 2, 9 → 3), so `remarks / 3 + warnings`; the warning a set produces counts only toward disqualification and costs no further point. With `Once` (kept as a setting, not the default): only the first set costs a point, so `min(remarks / 3, 1) + warnings`. `Standard` ignores the setting.

- [ ] **Step 1: Write the failing tests**:

```rust
fn t(red: u8, tie: u8, blue: u8) -> VoteTally { VoteTally { red, blue, tie } }     // argument order red, tie, blue
#[test] fn four_judges_need_more_votes_and_at_least_two() {
    use VoteDecision::*;
    assert_eq!(t(3, 0, 1).decision(), Winner(Side::Red));  assert_eq!(t(1, 0, 3).decision(), Winner(Side::Blue));
    assert_eq!(t(2, 2, 0).decision(), Winner(Side::Red));  assert_eq!(t(2, 1, 1).decision(), Winner(Side::Red));
    assert_eq!(t(1, 3, 0).decision(), Tie);                // one vote ahead is not enough: 09 §2.3
    assert_eq!(t(0, 3, 1).decision(), Tie);
    for tied in [t(0, 4, 0), t(1, 2, 1), t(2, 0, 2)] { assert_eq!(tied.decision(), Tie); }
}
#[test] fn five_judges_use_the_same_rule() {
    assert_eq!(t(2, 2, 1).decision(), VoteDecision::Winner(Side::Red)); assert_eq!(t(3, 0, 2).decision(), VoteDecision::Winner(Side::Red));
    assert_eq!(t(1, 4, 0).decision(), VoteDecision::Tie);               assert_eq!(t(2, 1, 2).decision(), VoteDecision::Tie);
}
#[test] fn standard_penalties() {
    use SparringVariant::Standard as S; let o = DEFAULT_FL_REMARK_DEDUCTION;
    assert_eq!(deduction(SideStats { warnings: 1, remarks: 2 }, S, o), 1); assert_eq!(deduction(SideStats { warnings: 1, remarks: 3 }, S, o), 2);
    assert!(!penalties_disqualify(SideStats { warnings: 2, remarks: 9 }, S)); assert!(penalties_disqualify(SideStats { warnings: 3, remarks: 0 }, S));
}
#[test] fn full_light_remarks_add_up_to_disqualification() {
    for v in [SparringVariant::FullLight, SparringVariant::LightLow] {
        assert!(penalties_disqualify(SideStats { warnings: 2, remarks: 3 }, v));   // 09 §2.4: 3 remarks + 2 warnings
        assert!(penalties_disqualify(SideStats { warnings: 0, remarks: 9 }, v));
        assert!(!penalties_disqualify(SideStats { warnings: 1, remarks: 5 }, v));
    }
}
#[test] fn full_light_remark_point_is_deducted_every_time_by_default() {
    assert_eq!(DEFAULT_FL_REMARK_DEDUCTION, FlRemarkDeduction::EachTime);
    for v in [SparringVariant::FullLight, SparringVariant::LightLow] {
        for (remarks, points) in [(2, 0), (3, 1), (5, 1), (6, 2), (8, 2)] { assert_eq!(deduction(SideStats { warnings: 0, remarks }, v, FlRemarkDeduction::EachTime), points); }
        assert_eq!(deduction(SideStats { warnings: 1, remarks: 6 }, v, FlRemarkDeduction::EachTime), 3);
        assert_eq!(deduction(SideStats { warnings: 1, remarks: 6 }, v, FlRemarkDeduction::Once), 2);    // the setting still works
    }
}
#[test] fn tally_uses_net_points_which_may_go_negative() {
    let j = [JudgeTotal { red: 0, blue: 0 }; 4];
    let tally = sparring_tally(&j, SideStats { warnings: 1, remarks: 0 }, SideStats::default(), SparringVariant::Standard, DEFAULT_FL_REMARK_DEDUCTION);
    assert_eq!(tally, t(0, 0, 4));                         // −1 : 0 on every card
}
#[test] fn tally_counts_each_judge_separately() {
    let j = [JudgeTotal { red: 3, blue: 5 }, JudgeTotal { red: 3, blue: 4 }, JudgeTotal { red: 3, blue: 5 }, JudgeTotal { red: 4, blue: 3 }];
    assert_eq!(sparring_tally(&j, SideStats::default(), SideStats::default(), SparringVariant::Standard, DEFAULT_FL_REMARK_DEDUCTION), t(1, 0, 3));
}
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core votes` → compile errors.
- [ ] **Step 3: Implement** — as specified.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): judges' vote decision and sparring penalties`

---

### Task 7: Tul catalogue, ceilings, tie draw and scores

**Files:**
- Create: `crates/champ-core/src/tul.rs`
- Modify: `crates/champ-core/Cargo.toml` (`rand`, `rand_chacha`)

**Interfaces:**
- Consumes: `Qualification`.
- Produces:

```rust
pub struct TulName(pub String);
pub enum TulKind { BaseForm, Pattern { no: u8 } }
pub struct TulInfo { pub name: TulName, pub kind: TulKind, pub ladder: u8 }  // ladder 0..=22 in catalogue order
pub fn tul_catalogue() -> Vec<TulInfo>;                                      // 2 base forms + 21 patterns
pub fn tul_ceiling(q: Qualification) -> TulInfo;                             // 09 §3.3
pub fn tie_pool(a: Qualification, b: Qualification) -> Vec<TulName>;         // by the junior of the two (09 §3.2)
pub struct TieTulDraw { pub tul: TulName, pub repeated: bool }               // repeated = the unperformed part of the pool was exhausted
pub fn draw_tie_tul(pool: &[TulName], performed: &[TulName], seed: u64) -> Option<TieTulDraw>; // None only for an empty pool
pub enum TulSelection { Assigned, Drawn { seed: u64 }, Manual }              // how the tul of a pass was chosen; Manual = the paper cards (09 §3.3)

pub struct Tenths(u16);                                                      // 10 points = Tenths(100): no floats
impl Tenths { pub fn new(v: u16) -> Tenths; pub fn get(self) -> u16; }
pub enum TulScore { Single(Tenths), TwoPart { technique: Tenths, presentation: Tenths } }
impl TulScore {
    pub fn single(t: u16) -> Option<TulScore>;                               // 0..=100, step 2 (09 §3.1)
    pub fn two_part(technique: u16, presentation: u16) -> Option<TulScore>;  // technique 0..=60 step 2; presentation 0..=40 step 5 (09 §5.3, §5.5)
    pub fn total(self) -> Tenths;
}
```

Catalogue, in ladder order: Са Джу Джириги, Са Джу Макги (base forms); then patterns 1–21: Чон-Джи, Дан-Гун, До-Сан, Вон-Хё, Юл-Гок, Джун-Гун, Тэ-Гэ, Хва-Ранг, Чунг-Му, Кван-Ге, По-Ун, Ге-Бек, Ый-Ам, Чунг-Джанг, Джуче, Сам-Иль, Ю-Син, Че-Юнг, Ён-Ге, Ыль-Джи, Мун-Му. The spellings of numbers 9, 13, 14, 16, 17, 19 and 20 are not in 09; see open question 19.

Ceilings: 10 gup Са Джу Джириги; 9 gup Са Джу Макги; 8 gup Чон-Джи; 7 gup Дан-Гун; 6 gup До-Сан; 5 gup Вон-Хё; 4 gup Юл-Гок; 3 gup Джун-Гун; 2 gup Тэ-Гэ; 1 gup Хва-Ранг; 1 dan Ге-Бек; 2 dan Джуче; 3 dan Че-Юнг; 4 dan and above Мун-Му.

`tie_pool`: take the lower ceiling of the two. If it is a base form: all forms up to it. If it is Чон-Джи (8 gup): both forms plus Чон-Джи (ДР24 exception). Otherwise: Чон-Джи up to the ceiling, no forms. `draw_tie_tul`: uniform choice from `pool − performed`; when that is empty, uniform from the pool with `repeated: true`.

- [ ] **Step 1: Write the failing tests**:

```rust
fn names(v: &[TulName]) -> Vec<&str> { v.iter().map(|n| n.0.as_str()).collect() }
fn q_gup(n: u8) -> Qualification { Qualification::gup(n).unwrap() } fn q_dan(n: u8) -> Qualification { Qualification::dan(n).unwrap() }
#[test] fn catalogue_has_two_forms_and_twenty_one_patterns() {
    let c = tul_catalogue(); assert_eq!(c.len(), 23);
    assert_eq!(c.iter().filter(|t| t.kind == TulKind::BaseForm).count(), 2);
    let by_no = |n| c.iter().find(|t| t.kind == TulKind::Pattern { no: n }).unwrap().name.0.as_str();
    assert_eq!(by_no(1), "Чон-Джи"); assert_eq!(by_no(12), "Ге-Бек"); assert_eq!(by_no(15), "Джуче"); assert_eq!(by_no(18), "Че-Юнг"); assert_eq!(by_no(21), "Мун-Му");
}
#[test] fn ceilings_follow_the_table() {
    for (q, name) in [(q_gup(10), "Са Джу Джириги"), (q_gup(9), "Са Джу Макги"), (q_gup(8), "Чон-Джи"), (q_gup(4), "Юл-Гок"), (q_gup(1), "Хва-Ранг"),
                      (q_dan(1), "Ге-Бек"), (q_dan(2), "Джуче"), (q_dan(3), "Че-Юнг"), (q_dan(4), "Мун-Му"), (q_dan(6), "Мун-Му"), (q_dan(9), "Мун-Му")] {
        assert_eq!(tul_ceiling(q).name.0, name);
    }
}
#[test] fn tie_pool_uses_the_junior_and_the_eighth_gup_exception() {
    assert_eq!(names(&tie_pool(q_gup(10), q_gup(10))), ["Са Джу Джириги"]);
    assert_eq!(names(&tie_pool(q_gup(8), q_gup(8))), ["Са Джу Джириги", "Са Джу Макги", "Чон-Джи"]);
    assert_eq!(names(&tie_pool(q_gup(7), q_gup(7))), ["Чон-Джи", "Дан-Гун"]);
    assert_eq!(tie_pool(q_gup(5), q_gup(7)), tie_pool(q_gup(7), q_gup(7)));          // different gups: the junior's range
    assert_eq!(tie_pool(q_dan(3), q_dan(2)).last().unwrap().0, "Джуче");             // cadet 3 dan against 2 dan
    assert_eq!(tie_pool(q_dan(1), q_dan(1)).len(), 12);
}
#[test] fn tie_draw_excludes_performed_until_exhausted() {
    let pool = tie_pool(q_gup(6), q_gup(6)); let performed = vec![pool[0].clone()];
    for seed in 0..200 { let d = draw_tie_tul(&pool, &performed, seed).unwrap(); assert_ne!(d.tul, pool[0]); assert!(!d.repeated); }
    let d = draw_tie_tul(&pool, &pool, 1).unwrap(); assert!(d.repeated); assert!(pool.contains(&d.tul));
    assert_eq!(draw_tie_tul(&[], &[], 1), None);
    assert_eq!(draw_tie_tul(&pool, &performed, 7), draw_tie_tul(&pool, &performed, 7));  // reproducible
}
#[test] fn scores_keep_their_steps() {
    assert_eq!(TulScore::single(100).unwrap().total().get(), 100); assert_eq!(TulScore::single(101), None); assert_eq!(TulScore::single(102), None);
    let two = TulScore::two_part(58, 35).unwrap(); assert_eq!(two.total().get(), 93);
    assert_eq!(TulScore::two_part(61, 0), None); assert_eq!(TulScore::two_part(59, 0), None); assert_eq!(TulScore::two_part(60, 37), None); assert_eq!(TulScore::two_part(60, 45), None);
}
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core tul` → compile errors.
- [ ] **Step 3: Implement** — as specified; `ChaCha8Rng::seed_from_u64(seed)`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): tul catalogue with qualification ceilings, tie draw and score types`

---

### Task 8: Bracket tree model and structural edits

**Files:**
- Create: `crates/champ-core/src/bracket/mod.rs`, `crates/champ-core/src/bracket/result.rs`, `crates/champ-core/src/bracket/tul_meeting.rs`, `crates/champ-core/src/bracket/team_match.rs` (the last three hold only the data types listed in Tasks 11, 13, 14; their operations come in those tasks)

**Interfaces:**
- Consumes: `DivisionEntryId`, Task 6 `Side`, `VoteTally`.
- Produces:

```rust
pub struct SlotRef { pub round: u8, pub position: u32 }   // round 0 = champion slot; round r has 2^r slots; parent of (r, p) is (r-1, p/2)
pub enum BoutKey { Main { round: u8, pair: u32 }, ThirdPlace } // Main: red = (round, 2·pair), blue = (round, 2·pair+1), winner → (round-1, pair)
pub enum Outcome {
    None, Win, Loss,
    Walkover,                                             // advanced without a bout
    Withdrawn,                                            // removed from this bracket (Task 17): the opponent wins when known
    Vacant,                                               // nobody will occupy this slot: both feeders disqualified (Task 18)
}
pub struct Slot { pub entrant: Option<DivisionEntryId>, pub outcome: Outcome }
pub enum ManualSeed { Top, Bottom }                       // medallist of the last such event, set by the secretary (T24); used by draw() in Task 9
pub struct Bracket {
    pub depth: u8,                                       // entry round index; size = 2^depth; depth 0 = one slot
    pub slots: Vec<Vec<Slot>>,                           // slots[round][position]
    pub third_place: Option<[Slot; 2]>,                  // Some when the third-place bout is enabled
    pub bouts: BTreeMap<BoutKey, Bout>,                  // Bout from result.rs; this task only creates/removes entries with empty attempts
}
pub enum BracketError {
    #[error("slot out of range")] NoSuchSlot(SlotRef),
    #[error("slot already occupied")] Occupied(SlotRef),
    #[error("no free slot in the entry round")] Full,
    #[error("entrant not in bracket")] UnknownEntrant(DivisionEntryId),
    #[error("bouts have been played; pass force to override")] BoutsPlayed,
    #[error("the next bout of this slot is already played")] LaterBoutPlayed,
    #[error("bout is already decided with a different result")] AlreadyDecided(BoutKey),
    #[error("both entrants are not yet known")] BoutNotReady(BoutKey),
    #[error("no such bout")] NoSuchBout(BoutKey),
    #[error("bout is not decided")] BoutNotDecided(BoutKey),
    #[error("bracket has no semifinals")] NoSemifinals,
    #[error("bracket is empty")] Empty,
    #[error("two entrants carry the same manual seed")] DuplicateManualSeed(ManualSeed),
    #[error("the declared result contradicts the judges' votes")] OutcomeContradictsVotes(BoutKey),
    #[error("expected {expected} judges, got {got}")] WrongJudgeCount { expected: u8, got: u8 },
    #[error("all regular tuls are performed; a tie-break tul is required")] TieBreakRequired(BoutKey),
    #[error("a tie-break tul is only for a tied meeting")] TieBreakNotDue(BoutKey),
    #[error("team match has not been started")] TeamMatchNotStarted(BoutKey),
    #[error("{absent} absent members: a team fields at least three")] TooManyAbsent { absent: u8 },
    #[error("extra bout only after a tied match score")] ExtraBoutNotDue(BoutKey),
    #[error("a repeated extra bout keeps the same fighters")] ExtraFightersChanged(BoutKey),
    #[error("this disqualification scope needs the bout it came from")] MissingOrigin,
}
impl Bracket {
    pub fn empty(depth: u8) -> Bracket;
    pub fn size_for(n: usize) -> u8;                     // smallest depth with 2^depth >= n; n=0 → 0
    pub fn slot(&self, r: SlotRef) -> Result<&Slot, BracketError>;
    pub fn entrants(&self) -> BTreeSet<DivisionEntryId>;
    pub fn place_entrant(&mut self, r: SlotRef, e: DivisionEntryId) -> Result<(), BracketError>; // entry round only; applies walkover if sibling empty and parent empty
    pub fn add_entrant(&mut self, e: DivisionEntryId) -> Result<SlotRef, BracketError>;          // first free entry-round slot (lowest position); retracts a sibling's Walkover unless LaterBoutPlayed
    pub fn remove_entrant(&mut self, e: DivisionEntryId, force: bool) -> Result<(), BracketError>; // BoutsPlayed unless force; with force only if the entrant has no Win/Loss outcome; sibling (if unplayed) gets Walkover
    pub fn swap(&mut self, a: SlotRef, b: SlotRef, force: bool) -> Result<(), BracketError>;    // BoutsPlayed unless force; with force both slots must have Outcome::None and not be in a decided bout
    pub fn has_played_bouts(&self) -> bool;
    pub fn state(&self) -> DivisionState;                // Draft: no entrants; Drawn: entrants, no results; Running; Finished: champion slot has an entrant or is Vacant, and no pending bouts
    pub fn pending_bouts(&self) -> Vec<BoutKey>;        // both slots filled, no result; deepest round first, pair ascending; ThirdPlace last
    pub fn set_third_place_match(&mut self, on: bool) -> Result<(), BracketError>; // manual toggle per division, off by default [З]; NoSemifinals when depth < 2; turning off with a decided third-place bout → AlreadyDecided
}
```

Walkover rule: a slot whose sibling in the same round is empty or `Vacant`, where neither slot has `Win`/`Loss`, advances its entrant to the parent with `Outcome::Walkover` immediately, and again upward while the parent's sibling is empty or `Vacant` too (no draw produces a double walkover; manual removals can). Legacy mode places entrants straight into round `depth-1`, so walkovers appear only in spread mode and after manual removals.

- [ ] **Step 1: Write the failing tests**:

```rust
#[test] fn sizes() { assert_eq!(Bracket::size_for(1), 0); assert_eq!(Bracket::size_for(2), 1); assert_eq!(Bracket::size_for(3), 2); assert_eq!(Bracket::size_for(5), 3); assert_eq!(Bracket::size_for(17), 5); assert_eq!(Bracket::size_for(33), 6); }
#[test] fn place_with_empty_sibling_is_a_walkover() { /* depth 2, place e1 at (2,0): slot (1,0) holds e1 with Walkover; (2,0) Outcome::None; pending_bouts empty */ }
#[test] fn add_entrant_retracts_walkover() { /* after the above, add e2 → lands at (2,1); (1,0) is empty again; pending_bouts = [Main{round:2,pair:0}] */ }
#[test] fn add_entrant_refused_when_next_bout_played() { /* e1 walkover to (1,0), e3,e4 at (2,2),(2,3), decide their bout, decide final (1,0)-(1,1); add e2 → LaterBoutPlayed */ }
#[test] fn add_entrant_full() { /* depth 1 with two entrants → Full */ }
#[test] fn remove_gives_sibling_walkover() { /* e1,e2 at (2,0),(2,1); remove e2 → (1,0) holds e1 Walkover */ }
#[test] fn swap_rules() { /* two swaps before results Ok; after one decided bout swap → BoutsPlayed; force on two untouched slots Ok; force on a decided slot → BoutsPlayed */ }
#[test] fn third_place_requires_semifinals() { /* depth 1 → NoSemifinals; depth 2 → Ok and third_place is Some; default Bracket::empty(2).third_place is None */ }
#[test] fn state_progression() { /* empty → Draft; placed → Drawn; one result → Running; all → Finished */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core bracket` → compile errors.
- [ ] **Step 3: Implement** — as specified. Results (`decide`) needed by two tests here come from Task 11; write those two tests now but mark them `#[ignore = "Task 11"]` and un-ignore them in Task 11.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed (2 ignored).
- [ ] **Step 5: Commit** — `feat(core): bracket tree with walkovers, add/remove/swap`

---

### Task 9: Spread draw with separation and manual seeding

**Files:**
- Create: `crates/champ-core/src/bracket/draw.rs`, `crates/champ-core/src/bracket/separation.rs`, `crates/champ-core/tests/properties.rs`
- Modify: `crates/champ-core/Cargo.toml` (dev `proptest`)

**Interfaces:**
- Consumes: Task 8 `Bracket`, Task 2 `SeparationLevel`, `Affiliation`, Task 1 `MatchKey`.
- Produces:

```rust
// separation.rs
pub fn separation_key(a: &Affiliation, level: SeparationLevel) -> Option<MatchKey>; // None for SeparationLevel::None or when the needed field(s) are empty; ClubAndRegion = MatchKey::pair(region, club)
pub fn round_one_conflicts(b: &Bracket, keys: &BTreeMap<DivisionEntryId, Option<MatchKey>>) -> u32; // pairs in the entry round with equal Some keys
pub fn min_possible_conflicts(keys: &[Option<MatchKey>], size: usize) -> u32; // max(0, largest_group − size/2): only the largest Some-key group can force same-key pairs

// draw.rs
pub struct DrawEntrant { pub id: DivisionEntryId, pub key: Option<MatchKey>, pub seed: Option<ManualSeed> }
pub enum DrawRuleNote { ByesNotDrawnT24 }                 // structured note: the UI renders the text
pub struct DrawReport { pub mode: DrawMode, pub seed: u64, pub entrants: u32, pub size: u32, pub walkovers: u32,
                        pub unavoidable_conflicts: u32, pub actual_conflicts: u32, pub rule_notes: Vec<DrawRuleNote> }
pub fn draw(entrants: &[DrawEntrant], mode: DrawMode, seed: u64) -> Result<(Bracket, Vec<(DivisionEntryId, u16)>, DrawReport), BracketError>; // Err(Empty) for zero entrants; DuplicateManualSeed; second value = draw numbers 1..=n in bracket order (top to bottom of the entry round, then upper rounds in legacy mode)
pub fn seed_order(size: u32) -> Vec<u32>;    // standard seeding positions, see body below
pub fn pair_order(pairs: u32) -> Vec<u32>;   // bit-reversal permutation of 0..pairs
```

Spread algorithm (the tests fix the properties, not the arrangement; this is the decision):
1. `size = 2^depth`, `pairs = size / 2`, byes `B = size − n`.
2. Group entrants by `key` (`None` keys are each their own group, so `SeparationLevel::None` gives a plain random draw). Sort groups by size descending, ties by the rng; shuffle inside each group with the rng. Then move the group holding the `Top` seed to the front and the group holding `Bottom` right after it, with each seeded entrant first in its group (`Top` before `Bottom` if they share a group). Concatenate into `S` (length `n`), then append `B` byes.
3. If `pairs ≥ 2` and `Top` is `S[0]` and `Bottom` is `S[pairs]`, exchange `S[pairs]` and `S[pairs + 1]`. This occurs only when `Top`'s group has exactly `pairs` members, so it creates no same-key pair.
4. Round-one pair `j` (`0 ≤ j < pairs`) = `(S[j], S[j + pairs])`. A group occupying a consecutive run of at most `pairs` positions has no same-key pair, so conflicts equal `min_possible_conflicts`, and byes (at the tail) always face an entrant because `B < pairs`.
5. Pair `j` goes to bracket pair position `pair_order(pairs)[j]`; its first element is red `(depth, 2·pos)`, second blue `(depth, 2·pos+1)`. Bit-reversal order sends consecutive members of the largest group to opposite halves, then opposite quarters, so same-key entrants meet as late as possible.
6. Seeds move whole pairs, which keeps every round-one pairing: the pair holding `Top` exchanges positions with the pair at position 0 and is oriented with `Top` red; the pair holding `Bottom` exchanges with the pair at position `pairs − 1` and is oriented with `Bottom` blue. So `Top` ends at `(depth, 0)` and `Bottom` at `(depth, size − 1)`.
7. Byes are empty slots; `place_entrant` turns them into walkovers.
8. `unavoidable_conflicts = min_possible_conflicts(keys, size)`; `actual_conflicts = round_one_conflicts`; they must be equal (asserted in debug builds).

For `n = 1` a seed changes nothing (one slot). For `n = 2`, `Top` is red and `Bottom` is blue.

```rust
pub fn seed_order(size: u32) -> Vec<u32> {           // size is a power of two; seeds are 1-based
    let mut v = vec![1u32];
    while (v.len() as u32) < size {
        let n = v.len() as u32 * 2;
        v = v.iter().flat_map(|&s| [s, n + 1 - s]).collect();
    }
    v                                                 // 8 → [1, 8, 4, 5, 2, 7, 3, 6]
}
pub fn pair_order(pairs: u32) -> Vec<u32> {          // bit-reversal: 8 → [0, 4, 2, 6, 1, 5, 3, 7]
    let bits = pairs.trailing_zeros();
    (0..pairs).map(|i| if bits == 0 { 0 } else { i.reverse_bits() >> (32 - bits) }).collect()
}
```

`seed_order` is exported for the UI's printed layout and for the property test «seed 1 and seed 2 are in opposite halves»; the draw itself uses `pair_order`.

- [ ] **Step 1: Write the failing tests** (`draw.rs` units + `tests/properties.rs`), with helpers `ent(i, key)` = unseeded `DrawEntrant` and `seeded(i, key, seed)`:

```rust
#[test] fn seed_and_pair_orders() { assert_eq!(seed_order(8), vec![1,8,4,5,2,7,3,6]); assert_eq!(pair_order(8), vec![0,4,2,6,1,5,3,7]); assert_eq!(pair_order(1), vec![0]); }
#[test] fn single_entrant() { let (b, nums, r) = draw(&[ent(1, None)], DrawMode::Spread, 7).unwrap(); assert_eq!(b.depth, 0); assert_eq!(b.slots[0][0].entrant, Some(DivisionEntryId(1))); assert!(b.pending_bouts().is_empty()); assert_eq!(nums, vec![(DivisionEntryId(1), 1)]); assert_eq!(r.walkovers, 0); }
#[test] fn empty_is_error() { assert_eq!(draw(&[], DrawMode::Spread, 1).err(), Some(BracketError::Empty)); }
#[test] fn thirty_three_entrants() { // 33 in 64 slots: 31 byes → 31 walkovers and exactly one real round-6 bout
    let e: Vec<_> = (1..=33).map(|i| ent(i, None)).collect(); let (b, _, r) = draw(&e, DrawMode::Spread, 3).unwrap();
    assert_eq!(b.depth, 6); assert_eq!(r.walkovers, 31); assert_eq!(b.pending_bouts().len(), 1); }
#[test] fn same_seed_same_bracket() { /* draw twice with seed 42 → equal; seed 43 → different for n ≥ 4 */ }
#[test] fn all_one_club_reports_conflicts() { /* 8 entrants key "a" → Ok, unavoidable_conflicts 4, actual_conflicts 4 */ }
#[test] fn two_clubs_five_three_are_separated() { /* keys a×5, b×3 → conflicts 1 (= min possible: 5 > 4 pairs); a×4, b×4 → 0 */ }
#[test] fn separation_level_none_gives_no_keys() {
    let a = Affiliation { club: "Тигр".into(), region: "Мордовия".into(), ..Default::default() };
    assert_eq!(separation_key(&a, SeparationLevel::None), None);
    assert_eq!(separation_key(&a, SeparationLevel::Club), Some(MatchKey::of("тигр")));
    assert_eq!(separation_key(&Affiliation::default(), SeparationLevel::Club), None);
    assert_eq!(separation_key(&a, SeparationLevel::Coach), None);                     // field empty
}
#[test] fn manual_seeds_go_to_top_and_bottom() {
    let mut e: Vec<_> = (1..=7).map(|i| ent(i, None)).collect();
    e[3].seed = Some(ManualSeed::Top); e[5].seed = Some(ManualSeed::Bottom);
    for seed in 0..50 { let (b, _, _) = draw(&e, DrawMode::Spread, seed).unwrap();
        assert_eq!(b.slots[3][0].entrant, Some(DivisionEntryId(4))); assert_eq!(b.slots[3][7].entrant, Some(DivisionEntryId(6))); }
}
#[test] fn manual_seeds_in_small_sizes() { /* n=2: Top (1,0), Bottom (1,1); n=1: slot (0,0); n=3: Top (2,0), Bottom (2,3), no bye-vs-bye */ }
#[test] fn duplicate_seed_is_refused() { /* two Top → Err(DuplicateManualSeed(Top)) */ }
#[test] fn spread_report_has_no_rule_notes() { /* rule_notes empty */ }
#[test] fn draw_numbers_follow_bracket_order() { /* numbers 1..n read top to bottom of the entry round skipping byes */ }
// tests/properties.rs (proptest, 256 cases; n in 1..=70, keys from 1..=6 clubs, optional Top and Bottom on random entrants, seed any u64)
proptest! {
  #[test] fn every_entrant_exactly_once(n in 1usize..=70, clubs in 1u8..=6, seed in any::<u64>()) { /* the multiset of entrants in slots with Outcome::None (their starting slots) equals the input set exactly; every other occupied slot is a Walkover/Win copy whose child slot on the parent chain holds the same entrant */ }
  #[test] fn decisive_bouts_are_n_minus_one(...) { /* play every pending bout with a deterministic winner until none remain → decided bouts == n−1 (needs Task 11: write now, un-ignore then) */ }
  #[test] fn byes_never_meet_byes(...) { /* no entry-round pair with both slots empty */ }
  #[test] fn separation_is_optimal(...) { /* actual_conflicts == round_one_conflicts == min_possible_conflicts, with and without manual seeds */ }
  #[test] fn seeds_land_on_the_edges(...) { /* Top at (depth,0), Bottom at (depth,size−1) whenever n ≥ 2 */ }
  #[test] fn seeds_one_two_opposite_halves(...) { /* unseeded: two largest-group members with S index 0 and 1 are in different halves of the entry round whenever n ≥ 2 and the largest group ≥ 2 */ }
}
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core draw` → compile errors.
- [ ] **Step 3: Implement** — as specified; `ChaCha8Rng::seed_from_u64(seed)`; group ordering uses a stable sort followed by rng tie-breaking so output is platform-independent.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed (`decisive_bouts_are_n_minus_one` ignored until Task 11).
- [ ] **Step 5: Commit** — `feat(core): spread draw with separation levels and manual seeding`

---

### Task 10: Legacy draw mode

**Files:**
- Modify: `crates/champ-core/src/bracket/draw.rs`

**Interfaces:**
- Produces: `DrawMode::Legacy` branch of `draw`; `pub fn legacy_layout(n: u32) -> Vec<SlotRef>` (slot for draw number `i+1`); `pub fn place_entrant_at(&mut self, r: SlotRef, e: DivisionEntryId) -> Result<(), BracketError>` on `Bracket` (any round, never creates walkovers).

Legacy placement (08 §3.2) — the algorithm the tests cannot determine:

```rust
pub fn legacy_layout(n: u32) -> Vec<SlotRef> {
    let depth = Bracket::size_for(n as usize);                // D
    let size = 1u32 << depth;                                 // P
    let first_round_bouts = n.saturating_sub(size / 2);       // F = N − P/2
    let mut out = Vec::with_capacity(n as usize);
    for i in 0..2 * first_round_bouts { out.push(SlotRef { round: depth, position: i }); }                       // numbers 1..2F
    for i in first_round_bouts..size / 2 { if out.len() < n as usize { out.push(SlotRef { round: depth - 1, position: i }); } } // numbers 2F+1..N
    out
}
```

Draw numbers are a uniform random permutation of `1..=n` by the rng, except that a `Top` seed takes number 1 and a `Bottom` seed takes number `n`; no separation (the legacy program applied separation only in spread-like layouts, 08 §3.3 — see open question 3). Entrants placed in round `depth−1` carry `Outcome::None` (they did not win anything) and no walkover slot exists below them. Byes packed at the bottom are not drawn, which does not match rule T24 (09 §6): the report of every legacy draw carries `DrawRuleNote::ByesNotDrawnT24`.

- [ ] **Step 1: Write the failing tests**:

```rust
#[test] fn legacy_layout_matches_old_program() {
    assert_eq!(legacy_layout(3), vec![s(2,0), s(2,1), s(1,1)]);
    assert_eq!(legacy_layout(5), vec![s(3,0), s(3,1), s(2,1), s(2,2), s(2,3)]);
    assert_eq!(legacy_layout(6), vec![s(3,0), s(3,1), s(3,2), s(3,3), s(2,2), s(2,3)]);
    assert_eq!(legacy_layout(12).iter().filter(|r| r.round == 4).count(), 8);
    assert_eq!(legacy_layout(25).iter().filter(|r| r.round == 5).count(), 18);
    assert_eq!(legacy_layout(1), vec![s(0,0)]); assert_eq!(legacy_layout(2), vec![s(1,0), s(1,1)]); assert_eq!(legacy_layout(4).len(), 4);
}
#[test] fn legacy_draw_has_no_walkovers_and_is_reproducible() { /* n=5: report.walkovers == 0, pending_bouts().len() == 1 in round 3; same seed → same */ }
#[test] fn legacy_numbers_are_a_permutation() { /* numbers sorted == 1..=n */ }
#[test] fn legacy_report_flags_t24() {
    let e: Vec<_> = (1..=5).map(|i| ent(i, None)).collect();
    assert_eq!(draw(&e, DrawMode::Legacy, 1).unwrap().2.rule_notes, vec![DrawRuleNote::ByesNotDrawnT24]);
    assert!(draw(&e, DrawMode::Spread, 1).unwrap().2.rule_notes.is_empty());
}
#[test] fn legacy_keeps_manual_seeds_at_the_ends() { /* n=5, Top → number 1 at (3,0), Bottom → number 5 at (2,3) */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core legacy` → compile errors.
- [ ] **Step 3: Implement** — `draw` uses `place_entrant_at` for legacy mode. Add the legacy branch to the `every_entrant_exactly_once` and `decisive_bouts_are_n_minus_one` properties (mode drawn by proptest).
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): legacy draw mode flagged as not matching rule T24`

---

### Task 11: Bout results, win methods and winner advancement

**Files:**
- Modify: `crates/champ-core/src/bracket/result.rs` (operations), `crates/champ-core/src/bracket/mod.rs` (un-ignore tests), `tests/properties.rs`

**Interfaces:**
- Produces (types already present since Task 8; methods are new):

```rust
pub enum WinMethod {                                         // 09 §2.5; the winner's view of how the bout ended
    JudgesVotes, ExtraRound, FirstTechnique,                 // T32, SP5; JudgesVotes also ends tul meetings
    OpponentAccumulatedPenalties,                            // T38 c; full-light/light-low: the sum (Task 6)
    OpponentDisqualified,                                    // other T38 grounds
    OpponentNoShow,                                          // T22, 1 minute
    OpponentEquipmentNotReplaced,                            // T23, 3 minutes
    OpponentCoachNotReplaced,                                // T14 i, 2 minutes
    OpponentMedicalTimeExceeded,                             // T39 a, over 3 minutes in the bout
    OpponentUnableToContinue,                                // T39 b, the opponent is not to blame
    InjuredByOpponentFault,                                  // T39 b, the injured side wins
    BothInjuredPointsAtStop, BothInjuredBrigadeDecision,     // T39 e
    OpponentRefusedMedicalOrders,                            // T39 d
    OpponentWithdrew, OpponentRemovedAtWeighIn,
    TeamVotes, TeamExtraBout,                                // Task 14
    ProtestDecision,                                         // T52 i, Task 18
    ManualEntry,                                             // result typed in, or an old result with no method
}
impl WinMethod {
    pub fn needs_votes(self) -> bool;                        // JudgesVotes | ExtraRound
    pub fn disqualifies_loser(self) -> bool;                 // OpponentAccumulatedPenalties | OpponentDisqualified | OpponentNoShow | OpponentEquipmentNotReplaced | OpponentCoachNotReplaced | OpponentRefusedMedicalOrders
}
pub enum AttemptOutcome { Winner { side: Side, method: WinMethod }, Tie, Continues } // Continues: first tul of two, no decision yet
pub struct SparringScores { pub judges: Vec<JudgeTotal>, pub red: SideStats, pub blue: SideStats, pub tally: VoteTally } // tally from sparring_tally; judges empty or 4
pub enum AttemptScores { None, Sparring(SparringScores), Tul(TulPass) }
pub struct Attempt { pub seq: u8, pub scores: AttemptScores, pub outcome: AttemptOutcome, pub duration_seconds: Option<u16> }
pub enum RevertCause { Protest(ProtestId), Cascade { from: BoutKey } }
pub struct RevertedResult { pub attempts: Vec<Attempt>, pub team: Option<TeamMatch>, pub winner: Option<Side>, pub cause: RevertCause }
pub struct Bout { pub key: BoutKey, pub number: u32, pub attempts: Vec<Attempt>, pub team: Option<TeamMatch>,
                  pub winner: Option<Side>, pub reverted: Vec<RevertedResult> }
impl Bracket {
    pub fn bout(&self, key: BoutKey) -> Result<&Bout, BracketError>;
    pub fn bout_entrants(&self, key: BoutKey) -> Result<(Option<DivisionEntryId>, Option<DivisionEntryId>), BracketError>;
    pub fn record_attempt(&mut self, key: BoutKey, attempt: Attempt) -> Result<Option<Side>, BracketError>; // Ok(Some(side)) when the bout is now decided; idempotent: an attempt equal to the stored one with the same seq is a no-op; a different attempt with an existing seq → AlreadyDecided
    pub fn decide(&mut self, key: BoutKey, side: Side, method: WinMethod) -> Result<(), BracketError>; // convenience: one attempt with AttemptScores::None
    pub fn undo_last_attempt(&mut self, key: BoutKey) -> Result<(), BracketError>; // LaterBoutPlayed if the winner's next bout has attempts
    pub fn renumber_bouts(&mut self);  // numbers 1.. in pending order at draw time (deepest round first, pair ascending, third-place last); called by draw()
}
```

Vote check in `record_attempt`, only when scores are `Sparring` with judges or `Tul`: `Winner { method }` with `method.needs_votes()` needs `tally.decision() == Winner(side)`; a `Tie` outcome needs `tally.decision() == Tie`; otherwise `OutcomeContradictsVotes`. Other methods (first technique, disqualification…) are not vote-checked. `AttemptScores::None` is manual entry and carries no votes to check. Sparring `judges.len()` must be 0 or 4 → else `WrongJudgeCount`. Each attempt holds its own `SideStats`, because remarks and warnings do not carry into extra time (T40 a.v).

Advancement: when an attempt's outcome is `Winner`, the bout's `winner` is set, the red/blue slots get `Win`/`Loss`, the winner's entrant is copied into the parent slot (for `ThirdPlace` there is no parent). If the parent's sibling is empty and has no entrant and no pending bout feeding it, the parent gets a walkover upward (spread mode late rounds never need this; manual removals can). A `Tie` or `Continues` attempt is stored and the bout stays pending.

- [ ] **Step 1: Write the failing tests**:

```rust
#[test] fn winner_moves_up_and_outcomes_are_set() { /* depth 1, e1 vs e2, decide Red → (0,0) == e1, (1,0) Win, (1,1) Loss, bout.winner Some(Red) */ }
#[test] fn replay_is_idempotent() { /* same decide twice → Ok, state equal; decide Blue afterwards → AlreadyDecided */ }
#[test] fn not_ready_and_unknown() { /* bout with one empty slot → BoutNotReady; key out of range → NoSuchBout */ }
#[test] fn undo_respects_later_bouts() { /* play SF1, SF2, final; undo SF1 → LaterBoutPlayed; undo final then SF1 → Ok, parent cleared, outcomes None */ }
#[test] fn tie_keeps_bout_pending() { /* attempt 1 Tie → Ok(None), pending still contains key; attempt 2 Winner → Ok(Some), attempts.len()==2 */ }
#[test] fn declared_winner_must_match_the_votes() {
    let mut b = two_entrants(); let k = BoutKey::Main { round: 1, pair: 0 };
    let bad = sparring(1, votes(1, 3, 0), AttemptOutcome::Winner { side: Side::Red, method: WinMethod::JudgesVotes }); // 1–3–0 is a tie
    assert_eq!(b.record_attempt(k, bad), Err(BracketError::OutcomeContradictsVotes(k)));
    let bad_tie = sparring(1, votes(3, 0, 1), AttemptOutcome::Tie);
    assert_eq!(b.record_attempt(k, bad_tie), Err(BracketError::OutcomeContradictsVotes(k)));
    assert_eq!(b.record_attempt(k, sparring(1, votes(1, 3, 0), AttemptOutcome::Tie)), Ok(None));
    assert_eq!(b.record_attempt(k, sparring(2, votes(3, 1, 0), AttemptOutcome::Winner { side: Side::Red, method: WinMethod::ExtraRound })), Ok(Some(Side::Red)));
}
#[test] fn non_vote_methods_are_not_checked_against_votes() { /* tally 0–0–4 with Winner{Red, OpponentAccumulatedPenalties} → Ok */ }
#[test] fn every_method_round_trips_and_classifies() { /* OpponentNoShow disqualifies_loser; OpponentUnableToContinue does not; serde round-trip of every variant */ }
#[test] fn bout_numbers_follow_pending_order() { /* 8 entrants: round-3 bouts 1..4, semis 5..6, final 7; with third place: 8 */ }
#[test] fn scores_are_stored_verbatim() { /* 4 judges' totals + warnings/remarks round-trip through record_attempt and bout(); 3 judges → WrongJudgeCount */ }
```

Un-ignore the two Task 8 tests and `decisive_bouts_are_n_minus_one`; add property `advancement_replay_is_idempotent` (apply the recorded attempt list twice from a fresh draw → identical bracket).

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core result` → compile errors.
- [ ] **Step 3: Implement** — as specified. `Bout` entries are created by `draw()` and by `add_entrant`/`remove_entrant` whenever a pair becomes complete or incomplete (`bouts` always holds exactly the keys of pairs that are or were complete; a bout removed by `remove_entrant(force)` must have no attempts).
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → all passed, 0 ignored.
- [ ] **Step 5: Commit** — `feat(core): bout attempts checked against votes, full win methods, idempotent advancement`

---

### Task 12: Bracket places

**Files:**
- Create: `crates/champ-core/src/bracket/places.rs`

**Interfaces:**
- Produces:

```rust
pub enum Medal { Gold, Silver, Bronze }
pub enum Place { Exact(u16), SharedThird, Range { from: u16, to: u16 }, Eliminated, Withdrawn }
impl Place {
    pub fn sort_key(self) -> u16;                                // Exact(n)→n, SharedThird→3, Range{from,..}→from, Eliminated→u16::MAX-1, Withdrawn→u16::MAX
    pub fn medal(self) -> Option<Medal>;                         // Exact(1) Gold, Exact(2) Silver, SharedThird or Exact(3) Bronze, others None
}
pub fn places(b: &Bracket) -> BTreeMap<DivisionEntryId, Place>;  // only entrants whose final place is known
```

Place rules: round-0 entrant with every feeding bout decided → `Exact(1)`; `Loss` in round 1 → `Exact(2)`; `Loss` in round 2 → `SharedThird`, unless `third_place` is enabled and decided → `Exact(3)`/`Exact(4)`; `Loss` in round `r ≥ 3` → `Range { from: 2^(r-1)+1, to: 2^r }` (round 3 → 5–8, 4 → 9–16, 5 → 17–32, 6 → 33–64). A single entrant (depth 0) → `Exact(1)` immediately. An entrant with `Outcome::Withdrawn` → `Withdrawn`, whatever the round. An entrant with no `Loss` and no decided champion → absent. Legacy «6 for 1/8» is not reproduced (open question 2). Scored events have their own places (Task 15).

- [ ] **Step 1: Write the failing tests**:

```rust
#[test] fn one_entrant_is_first() { /* depth 0 → {e1: Exact(1)} */ }
#[test] fn two_entrants_first_and_second() { /* decide → Exact(1), Exact(2); set_third_place_match → NoSemifinals */ }
#[test] fn eight_entrants_full_table() { /* play all: 1, 2, SharedThird×2, Range{5,8}×4 */ }
#[test] fn third_place_bout_is_off_unless_toggled() { /* default: SharedThird×2 and no third-place bout pending */ }
#[test] fn third_place_bout_gives_three_and_four() { /* enable, play SFs: both losers SharedThird while the third-place bout is pending; play it → Exact(3), Exact(4) */ }
#[test] fn thirty_three_entrants_entry_round_loser() { /* loser of the only round-6 bout → Range{33,64} */ }
#[test] fn incomplete_bracket_has_partial_places() { /* 4 entrants, one SF played: loser SharedThird, others absent */ }
#[test] fn medals_by_place() {
    assert_eq!(Place::Exact(1).medal(), Some(Medal::Gold)); assert_eq!(Place::SharedThird.medal(), Some(Medal::Bronze)); assert_eq!(Place::Exact(3).medal(), Some(Medal::Bronze));
    for p in [Place::Exact(4), Place::Range { from: 5, to: 8 }, Place::Eliminated, Place::Withdrawn] { assert_eq!(p.medal(), None); }
}
// tests/properties.rs
proptest! { #[test] fn places_partition(...) { /* play out fully (both modes, with/without third place): Exact(1), Exact(2) once each; SharedThird twice or Exact(3)+Exact(4) when n ≥ 3 (n==3: SharedThird once or Exact(3) once); for each Range the number of holders ≤ to−from+1; every value 1..=n is covered by exactly one holder's set where SharedThird covers {3,4}; every entrant has a place */ } }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core places` → compile errors.
- [ ] **Step 3: Implement** — as specified.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): bracket places with ranges, shared bronze or a toggled third-place bout`

---

### Task 13: Tul meetings

**Files:**
- Modify: `crates/champ-core/src/bracket/tul_meeting.rs`

**Interfaces:**
- Consumes: Task 6 votes, Task 7 `TulName`, `TulSelection`, `TulScore`, Task 3 `TulsPerMeeting`.
- Produces:

```rust
pub enum TulPassKind { Regular, TieBreak }
pub struct JudgeTulScore { pub seat: u8, pub red: TulScore, pub blue: TulScore }  // seat 0..=4; a judge's score per tul
pub struct TulPass {
    pub kind: TulPassKind,
    pub red_tul: Option<TulName>, pub blue_tul: Option<TulName>,  // equal in personal tul; may differ in team tul; None in traditional sparring
    pub selection: TulSelection, pub scores: Vec<JudgeTulScore>,  // exactly 5
    pub red_seconds: Option<u16>, pub blue_seconds: Option<u16>,  // traditional sparring: actual performance time
}
pub enum TulMeetingStatus {
    InProgress { performed: u8, required: u8 },
    Tied { tally: VoteTally, performed: Vec<TulName> },           // performed feeds draw_tie_tul
    Decided { side: Side, tally: VoteTally },
}
pub fn tul_votes(passes: &[&TulPass]) -> VoteTally;               // each seat sums its totals over the passes and votes on the sums
pub const TRADITIONAL_MIN_SECONDS: u16 = 60; pub const TRADITIONAL_MAX_SECONDS: u16 = 75;
pub fn traditional_time_ok(seconds: u16) -> bool;                 // outside the range the score is 0 (T50); the caller enters it
impl Bracket {
    pub fn record_tul_pass(&mut self, key: BoutKey, seq: u8, pass: TulPass, per_meeting: TulsPerMeeting) -> Result<TulMeetingStatus, BracketError>; // stores an Attempt with AttemptScores::Tul; computes its outcome; idempotent like record_attempt
    pub fn tul_status(&self, key: BoutKey, per_meeting: TulsPerMeeting) -> Result<TulMeetingStatus, BracketError>;
}
```

Rules (09 §3, §5.3, §5.5): the winner comes from votes, never from a grand total. The regular passes of a meeting (`One` = 1, `Two` = 2) are voted together on each judge's sum. Until they are all in, the attempt outcome is `Continues`. If the vote is `Tie`, the next pass must be `TieBreak` and is voted on its own (open question 13); this repeats until someone wins. An extra `Regular` pass → `TieBreakRequired`; a `TieBreak` before a tie → `TieBreakNotDue`; `scores.len() != 5` → `WrongJudgeCount { expected: 5, .. }`. A won meeting ends with `WinMethod::JudgesVotes`. Team tul uses `TwoPart` scores with `Two` passes; traditional sparring uses `TwoPart` scores, `One` pass and `red_tul: None`, and repeats with `TieBreak` passes. Simultaneous performance of personal tul since 01.03.2026 needs nothing here: both sides simply share one pass. The tie-break tul comes from `draw_tie_tul` (`TulSelection::Drawn { seed }`) or is chosen by hand (`Manual`); the store keeps the name either way.

- [ ] **Step 1: Write the failing tests**, with `pass(kind, name, cards)` building five cards from `[(red, blue); 5]` in tenths:

```rust
#[test] fn one_tul_votes_on_that_tul() { /* cards give red 3, tie 0, blue 2 → Decided{Red, ..}; attempts[0].outcome Winner{Red, JudgesVotes}; red_tul stored */ }
#[test] fn two_tuls_vote_by_each_judges_sum_not_by_the_grand_total() {
    let mut b = two_entrants(); let k = BoutKey::Main { round: 1, pair: 0 };
    let first = pass(Regular, "Чон-Джи", [(80, 78), (80, 78), (80, 78), (60, 80), (60, 80)]);
    assert_eq!(b.record_tul_pass(k, 1, first, TulsPerMeeting::Two), Ok(TulMeetingStatus::InProgress { performed: 1, required: 2 }));
    let second = pass(Regular, "Дан-Гун", [(80, 80), (80, 80), (80, 80), (60, 80), (60, 80)]);
    // red wins 3 cards by 2 tenths, blue wins 2 cards by 40: blue's grand total is far higher, red still wins
    assert_eq!(b.record_tul_pass(k, 2, second, TulsPerMeeting::Two), Ok(TulMeetingStatus::Decided { side: Side::Red, tally: VoteTally { red: 3, blue: 2, tie: 0 } }));
    assert_eq!(b.bout(k).unwrap().winner, Some(Side::Red));
}
#[test] fn running_example_from_the_rules() { /* cards reproducing 09 §3.1: after the first tul the tally alone is red 2, tie 2, blue 1; by sums after the second red 3, tie 0, blue 2 → Decided Red */ }
#[test] fn tie_needs_another_tul_and_lists_what_was_performed() {
    let mut b = two_entrants(); let k = BoutKey::Main { round: 1, pair: 0 };
    let st = b.record_tul_pass(k, 1, pass(Regular, "Чон-Джи", [(80, 80); 5]), TulsPerMeeting::One).unwrap();
    assert_eq!(st, TulMeetingStatus::Tied { tally: VoteTally { red: 0, blue: 0, tie: 5 }, performed: vec![TulName("Чон-Джи".into())] });
    assert_eq!(b.record_tul_pass(k, 2, pass(Regular, "Дан-Гун", [(80, 70); 5]), TulsPerMeeting::One), Err(BracketError::TieBreakRequired(k)));
    let st = b.record_tul_pass(k, 2, pass(TieBreak, "Дан-Гун", [(80, 70); 5]), TulsPerMeeting::One).unwrap();
    assert!(matches!(st, TulMeetingStatus::Decided { side: Side::Red, .. }));
    let names: Vec<_> = b.bout(k).unwrap().attempts.iter().map(tul_of).collect(); assert_eq!(names, ["Чон-Джи", "Дан-Гун"]);
}
#[test] fn tie_break_is_voted_on_its_own() { /* a big first-tul lead for blue does not count in the tie-break pass */ }
#[test] fn repeated_ties_keep_order() { /* Tied, Tied, then Decided Blue → attempts seq 1,2,3; winner Blue; places follow */ }
#[test] fn tie_break_before_a_tie_is_refused() { /* first pass kind TieBreak → TieBreakNotDue */ }
#[test] fn five_cards_are_required() { /* four cards → WrongJudgeCount{expected:5,got:4} */ }
#[test] fn team_tul_keeps_both_parts_and_both_names() { /* TwoPart cards, red_tul "Чон-Джи", blue_tul "Дан-Гун"; votes on sums of totals; stored scores still expose technique and presentation */ }
#[test] fn traditional_has_no_tul_name_and_repeats_on_a_tie() { /* TwoPart, red_tul None, tie → TieBreak pass with red_tul None → Decided */ }
#[test] fn traditional_time_range() { assert!(traditional_time_ok(60)); assert!(traditional_time_ok(75)); assert!(!traditional_time_ok(59)); assert!(!traditional_time_ok(76)); }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core tul_meeting` → compile errors.
- [ ] **Step 3: Implement** — as specified; advancement goes through the same path as `record_attempt`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): tul meetings voted per judge's sum, with tie-break tuls`

---

### Task 14: Team sparring match

**Files:**
- Modify: `crates/champ-core/src/bracket/team_match.rs`

**Interfaces:**
- Consumes: Task 6 votes, Task 8 `Bracket`, `BoutKey`.
- Produces:

```rust
pub const TEAM_REGULAR_BOUTS: u8 = 5;
pub const TEAM_FORFEIT_VOTES: u16 = 4;                       // withdrawn, injured, disqualified, three warnings: SP6 d, К26 п. 3; the +15 penalty is gone
pub enum ForfeitReason { Withdrawn, Injured, Disqualified, ThreeWarnings }
pub enum TeamBoutResult {
    Voted { judges: Vec<JudgeTotal>, red: SideStats, blue: SideStats, tally: VoteTally },
    Forfeit { loser: Side, reason: ForfeitReason },
}
pub struct TeamBout { pub seq: u8, pub red_fighter: Option<EntryId>, pub blue_fighter: Option<EntryId>, pub result: TeamBoutResult } // seq is the order fought
pub enum TeamExtraResult {
    Votes { judges: Vec<JudgeTotal>, red: SideStats, blue: SideStats, tally: VoteTally },
    FirstTechnique { winner: Side },
    Forfeit { loser: Side, reason: ForfeitReason },
}
pub struct TeamExtraBout { pub seq: u8, pub red_fighter: EntryId, pub blue_fighter: EntryId, pub result: TeamExtraResult } // fighters chosen by the coaches
pub struct TeamMatch {
    pub coin_winner: Option<Side>, pub first_out: Option<Side>,  // T40 b
    pub red_absent: u8, pub blue_absent: u8, pub absent_penalty: u16,
    pub bouts: Vec<TeamBout>, pub extra: Vec<TeamExtraBout>,
}
pub struct TeamScore { pub red: u16, pub blue: u16, pub tie: u16 } // tie is the accumulated column; it never decides
pub enum TeamMatchStatus {
    InProgress { score: TeamScore, played: u8, regular: u8 },
    NeedsExtraBout { score: TeamScore },
    ExtraBoutTied { score: TeamScore },                        // the same fighters go to first technique
    Decided { side: Side, score: TeamScore, method: WinMethod },
}
impl TeamMatch {
    pub fn regular_bouts(&self) -> u8;                         // 5 − max(red_absent, blue_absent), open question 8
    pub fn score(&self) -> TeamScore;
}
impl Bracket {
    pub fn start_team_match(&mut self, key: BoutKey, coin_winner: Option<Side>, first_out: Option<Side>, red_absent: u8, blue_absent: u8, absent_penalty: u16) -> Result<(), BracketError>; // absent > 2 → TooManyAbsent; idempotent for equal arguments
    pub fn record_team_bout(&mut self, key: BoutKey, bout: TeamBout) -> Result<TeamMatchStatus, BracketError>; // idempotent by seq like record_attempt; seq beyond regular_bouts → ExtraBoutNotDue
    pub fn record_team_extra(&mut self, key: BoutKey, extra: TeamExtraBout) -> Result<TeamMatchStatus, BracketError>;
    pub fn team_match_status(&self, key: BoutKey) -> Result<TeamMatchStatus, BracketError>;
}
```

Rules (09 §5.2): **the match score is the sum of the judges' votes across the bouts, not bouts won.** A voted bout has no winner of its own and needs none; its tally just adds to the columns. This replaces the earlier `Tie`-sub-bout workaround, which is gone: equal scores arise naturally. A forfeit adds `TEAM_FORFEIT_VOTES` to the opponent. Each absent member adds `absent_penalty` to the opposing team (`TournamentSettings::team_absent_penalty`, default 5 [З]; the rules say 4 or 8, the owner's decision wins). After the last regular bout: unequal → `Decided` with `TeamVotes`; equal → `NeedsExtraBout`. The extra bout is decided by its own votes under the normal rule (more votes and at least 2). If that is a tie, the same fighters continue to `FirstTechnique`; different fighters → `ExtraFightersChanged`. An extra bout won by forfeit decides the match. An extra bout when not due → `ExtraBoutNotDue`; any team record before `start_team_match` → `TeamMatchNotStarted`. A decided match advances the bracket with `TeamVotes` or `TeamExtraBout`.

- [ ] **Step 1: Write the failing tests**, with `voted(seq, red, tie, blue)` and `forfeit(seq, loser)`:

```rust
#[test] fn score_is_the_sum_of_votes_as_in_the_rules_example() {     // 09 §5.2
    let mut b = team_bracket(); let k = FINAL; b.start_team_match(k, Some(Side::Red), Some(Side::Blue), 0, 0, 5).unwrap();
    for bout in [voted(1, 1, 1, 2), voted(2, 3, 1, 0), voted(3, 1, 2, 1), voted(4, 1, 0, 3)] { b.record_team_bout(k, bout).unwrap(); }
    let st = b.record_team_bout(k, voted(5, 1, 3, 0)).unwrap();
    assert_eq!(st, TeamMatchStatus::Decided { side: Side::Red, score: TeamScore { red: 7, blue: 6, tie: 7 }, method: WinMethod::TeamVotes });
}
#[test] fn votes_decide_even_against_bouts_won() {
    let tallies = [(1, 1, 2), (3, 1, 0), (1, 2, 1), (1, 0, 3), (1, 3, 0)];             // the same example, read by bouts: blue takes two, red one, two are ties
    let won = |s| tallies.iter().filter(|(r, t, b)| VoteTally { red: *r, tie: *t, blue: *b }.decision() == VoteDecision::Winner(s)).count();
    assert_eq!((won(Side::Red), won(Side::Blue)), (1, 2));
    /* recording these five bouts gives Decided { side: Red, .. }, as in the test above */
}
#[test] fn equal_votes_need_one_extra_bout_with_chosen_fighters() {
    let mut b = team_bracket(); let k = FINAL; b.start_team_match(k, None, None, 0, 0, 5).unwrap();
    for bout in [voted(1, 2, 0, 2), voted(2, 2, 0, 2), voted(3, 2, 0, 2), voted(4, 2, 0, 2)] { b.record_team_bout(k, bout).unwrap(); }
    assert!(matches!(b.record_team_bout(k, voted(5, 2, 0, 2)).unwrap(), TeamMatchStatus::NeedsExtraBout { .. }));
    let st = b.record_team_extra(k, extra_votes(6, EntryId(11), EntryId(21), 3, 0, 1)).unwrap();
    assert!(matches!(st, TeamMatchStatus::Decided { side: Side::Red, method: WinMethod::TeamExtraBout, .. }));
    let m = b.bout(k).unwrap().team.as_ref().unwrap(); assert_eq!((m.extra[0].red_fighter, m.extra[0].blue_fighter), (EntryId(11), EntryId(21)));
}
#[test] fn tied_extra_goes_to_first_technique_with_the_same_fighters() { /* extra 1–3–0 → ExtraBoutTied; next extra with another fighter → ExtraFightersChanged; same fighters FirstTechnique{Blue} → Decided Blue */ }
#[test] fn withdrawn_fighter_gives_four_never_fifteen() {
    let m = TeamMatch { coin_winner: None, first_out: None, red_absent: 0, blue_absent: 0, absent_penalty: 5, extra: vec![], bouts: vec![forfeit(1, Side::Red), voted(2, 1, 1, 2)] };
    assert_eq!(m.score(), TeamScore { red: 1, blue: 6, tie: 1 });
}
#[test] fn absent_member_penalty_is_a_setting() {
    let mut m = TeamMatch { coin_winner: None, first_out: None, red_absent: 1, blue_absent: 0, absent_penalty: 5, bouts: vec![], extra: vec![] };
    assert_eq!(m.score(), TeamScore { red: 0, blue: 5, tie: 0 }); assert_eq!(m.regular_bouts(), 4);
    m.absent_penalty = 4; assert_eq!(m.score().blue, 4);
    m.red_absent = 2; m.blue_absent = 1; assert_eq!(m.score(), TeamScore { red: 4, blue: 8, tie: 0 }); assert_eq!(m.regular_bouts(), 3);
}
#[test] fn too_many_absent_is_refused() { /* red_absent 3 → TooManyAbsent{absent:3} */ }
#[test] fn order_and_fighters_are_recorded() { /* coin_winner, first_out, seq and fighters come back from bout().team unchanged */ }
#[test] fn no_extra_when_decided_or_before_the_end() { /* after bout 3 → ExtraBoutNotDue; after Decided → ExtraBoutNotDue; before start → TeamMatchNotStarted */ }
#[test] fn replayed_team_bout_is_a_no_op() { /* equal seq and content → same status; different content → AlreadyDecided */ }
#[test] fn decided_match_advances_the_bracket() { /* semifinal decided → winner in the final slot; places as usual */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core team_match` → compile errors.
- [ ] **Step 3: Implement** — as specified.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): team match scored by the sum of votes, with forfeits and an extra bout`

---

### Task 15: Scored events (breaking, power meter, child power, special technique)

**Files:**
- Create: `crates/champ-core/src/scored.rs`

**Interfaces:**
- Consumes: `ScoredFormat`, `TiedThird`, `Place`, `Medal`, `DivisionEntryId`.
- Produces:

```rust
pub enum StrikeResult { Points(u32), Refused, Void }          // Refused and Void score 0 but stay visible in the protocol
pub enum Limb { Hand, Foot }
pub enum ReroundBasis { DrawnStrike(u8), ChairChoice(Limb) }  // strike drawn by the chair, or «hand or foot» with the athlete choosing the strike (SP7 g)
pub struct ScoredRound { pub round_no: u16, pub contested_place: Option<u16>, pub basis: Option<ReroundBasis>, pub target_boards: Option<u8>, pub participants: Vec<DivisionEntryId> } // round 1 = main, contested_place None
pub struct ScoredRow { pub entrant: DivisionEntryId, pub round_no: u16, pub place_before: Option<u16>, pub strikes: BTreeMap<u8, StrikeResult> } // one protocol line; strike_no 1..=format.strikes in the main round, 1 in a re-round
pub struct ScoredEntrant { pub id: DivisionEntryId, pub order: u16, pub withdrawn: bool }
pub struct ScoredList { pub format: ScoredFormat, pub tied_third: TiedThird, pub entrants: Vec<ScoredEntrant>, pub rounds: Vec<ScoredRound>, pub rows: Vec<ScoredRow> }
pub struct RequiredReround { pub contested_place: u16, pub entrants: Vec<DivisionEntryId> }
pub struct ScoredPlacing { pub id: DivisionEntryId, pub total: u32, pub place: Option<Place>, pub medal: Option<Medal> } // total of the main round; place None while a re-round is outstanding
pub struct LeaderboardRow { pub id: DivisionEntryId, pub rank: Option<u16>, pub total: u32, pub strikes_done: u8, pub strikes_total: u8, pub finished: bool, pub eliminated: bool, pub withdrawn: bool, pub in_reround: bool }
pub enum ScoredError {
    #[error("unknown entrant")] UnknownEntrant(DivisionEntryId),
    #[error("no such round")] NoSuchRound(u16),
    #[error("strike number out of range")] BadStrike(u8),
    #[error("entrant is not in this round")] NotInRound { id: DivisionEntryId, round_no: u16 },
    #[error("entrant is withdrawn")] Withdrawn(DivisionEntryId),
    #[error("no tie to resolve for this place")] ReroundNotDue(u16),
}
impl ScoredList {
    pub fn new(format: ScoredFormat, tied_third: TiedThird, ids: &[DivisionEntryId], seed: u64) -> ScoredList;      // random performance order 1..=n, round 1 opened
    pub fn from_order(format: ScoredFormat, tied_third: TiedThird, ordered: &[DivisionEntryId]) -> ScoredList;     // order set by the caller: by birth year or alphabet (МР25)
    pub fn set_strike(&mut self, id: DivisionEntryId, round_no: u16, strike_no: u8, result: StrikeResult) -> Result<(), ScoredError>; // replaces the same strike: corrections are normal
    pub fn main_total(&self, id: DivisionEntryId) -> Option<u32>;                                                  // None if no strikes yet
    pub fn required_rerounds(&self) -> Vec<RequiredReround>;                                                       // empty until the main round is complete; lowest place first
    pub fn open_reround(&mut self, contested_place: u16, basis: ReroundBasis, target_boards: Option<u8>) -> Result<u16, ScoredError>; // returns round_no; fills place_before on each participant's new row
    pub fn draw_reround_strike(&self, seed: u64) -> u8;                                                            // uniform over 1..=format.strikes
    pub fn withdraw(&mut self, id: DivisionEntryId) -> Result<(), ScoredError>;                                    // used by Task 17 and at weigh-in
    pub fn placings(&self) -> Vec<ScoredPlacing>;
    pub fn leaderboard(&self) -> Vec<LeaderboardRow>;                                                              // always available, best first; drives the scoreboard
}
```

Ranking (09 §4.4), the part the tests cannot fully determine. Once every non-withdrawn entrant has all main strikes:
1. An entrant whose main total is 0 is eliminated: `Place::Eliminated`, no medal, no re-round (open question 12). A withdrawn entrant with an incomplete main round gets `Place::Withdrawn`, no medal. A withdrawn entrant who had finished keeps the result already earned.
2. The rest are grouped by main total, best first, and resolved with `resolve(group, start_place)`:
   - One member → `Exact(start_place)` (3 is a bronze).
   - Group contested when `start_place ≤ 2`, or `start_place == 3` and either `tied_third == Reround` or the group has more than two members.
   - `start_place == 3`, exactly two members, `ShareTwoBronzes` → both `SharedThird`, next place 5.
   - Not contested (below the prizes) → all share `Exact(start_place)`, no re-round, next place `start_place + size`.
   - Contested: if a re-round with this `contested_place` holding exactly these participants is complete, split the group by that round's total, best first, and resolve each subgroup with its start place. Otherwise the group is a `RequiredReround`. A tie in a re-round simply produces another required re-round; there is no limit. Zero in a re-round does not eliminate.
3. `medal = place.medal()`, and `None` for `Eliminated` or `Withdrawn`.

`leaderboard`: entrants with at least one strike rank by current total, equal totals share a rank; once the main round is complete, the resolved places decide the order. Entrants with no strikes come last in performance order with `rank: None`; eliminated and withdrawn entrants come after everyone with a rank.

- [ ] **Step 1: Write the failing tests**, with `list(n)`, `five(&mut l, id, [a,b,c,d,e])` and `one(&mut l, id, round, pts)`:

```rust
fn e(i: i64) -> DivisionEntryId { DivisionEntryId(i) }
#[test] fn total_matches_legacy_example() { let mut l = list(1); five(&mut l, e(1), [6, 9, 12, 9, 3]); assert_eq!(l.main_total(e(1)), Some(39)); }
#[test] fn strike_count_comes_from_the_format() {
    let mut l = ScoredList::new(ScoredFormat { strikes: 2, strike_names: vec![] }, TiedThird::ShareTwoBronzes, &[e(1)], 1);
    assert_eq!(l.set_strike(e(1), 1, 3, StrikeResult::Points(3)), Err(ScoredError::BadStrike(3))); assert_eq!(l.set_strike(e(1), 1, 2, StrikeResult::Points(3)), Ok(()));
    assert_eq!(l.leaderboard()[0].strikes_total, 2);
}
#[test] fn refusal_and_void_score_zero_and_are_kept() { /* [3, Refused, Void, 3, 3] → total 9; rows keep Refused and Void */ }
#[test] fn zero_in_the_main_round_eliminates() { /* totals 9, 0 → first Exact(1) Gold; second Eliminated, no medal, not in required_rerounds */ }
#[test] fn ties_below_prizes_share_and_skip() { /* totals 40,30,20,10,10,5 → 1,2,3,Exact(4)×2,Exact(6); required_rerounds empty */ }
#[test] fn tie_for_first_stays_open_until_a_reround_resolves_it() {
    let mut l = totals_list(&[40, 40, 20]);
    assert_eq!(l.required_rerounds(), vec![RequiredReround { contested_place: 1, entrants: vec![e(1), e(2)] }]);
    assert_eq!(l.placings()[0].place, None); assert_eq!(l.placings()[2].place, Some(Place::Exact(3)));
    let r = l.open_reround(1, ReroundBasis::DrawnStrike(2), None).unwrap();
    assert_eq!(l.rows.iter().filter(|x| x.round_no == r).map(|x| x.place_before).collect::<Vec<_>>(), vec![Some(1), Some(1)]);
    one(&mut l, e(1), r, 3); one(&mut l, e(2), r, 1);
    assert!(l.required_rerounds().is_empty());
    assert_eq!(place_of(&l, e(1)), Place::Exact(1)); assert_eq!(place_of(&l, e(2)), Place::Exact(2));
}
#[test] fn rerounds_repeat_without_limit() { /* tied again in rounds 2, 3, 4, 5 → required each time; round 6 resolves */ }
#[test] fn three_way_tie_resolves_in_stages() { /* 40,40,40: re-round A 6, B 3, C 3 → A Exact(1); required {place 2, [B,C]}; next re-round B 3, C 1 → Exact(2), Exact(3) */ }
#[test] fn two_tied_for_third_share_bronze_by_default() { /* 40,30,20,20,10 → 1,2,SharedThird×2,Exact(5); both Bronze; no re-round */ }
#[test] fn tied_third_setting_can_force_a_reround() { /* TiedThird::Reround: same totals → required {place 3}; result Exact(3) Bronze, Exact(4) no medal */ }
#[test] fn three_tied_for_third_must_reround() { /* re-round A 5, B 5, C 3 → A,B SharedThird; C Exact(5) */ }
#[test] fn reround_only_when_due() { /* open_reround(4, ..) with a tie below prizes → ReroundNotDue(4) */ }
#[test] fn chair_choice_of_limb_is_recorded() { /* ChairChoice(Hand) stored on the round; target_boards stored */ }
#[test] fn non_participant_cannot_score_in_a_reround() { /* NotInRound */ }
#[test] fn leaderboard_is_live_after_every_strike() {
    let mut l = list(3);
    l.set_strike(e(1), 1, 1, StrikeResult::Points(3)).unwrap();
    let b = l.leaderboard(); assert_eq!((b[0].id, b[0].rank, b[0].total, b[0].strikes_done), (e(1), Some(1), 3, 1)); assert_eq!(b[1].rank, None);
    l.set_strike(e(2), 1, 1, StrikeResult::Points(6)).unwrap();
    assert_eq!(l.leaderboard()[0].id, e(2));
    l.set_strike(e(3), 1, 1, StrikeResult::Points(6)).unwrap();
    let b = l.leaderboard(); assert_eq!((b[0].rank, b[1].rank, b[2].rank), (Some(1), Some(1), Some(3)));
}
#[test] fn leaderboard_marks_rerounds_and_finals() { /* after the main round the tied pair has in_reround true; after it resolves the order follows the places; eliminated last */ }
#[test] fn correction_replaces_a_strike() { /* set_strike twice on one strike → one value; ranking follows */ }
#[test] fn withdrawn_mid_round_gets_no_medal_and_blocks_nothing() { /* withdraw e1 with 2 of 5 strikes: main round counts as complete when the others finish; Place::Withdrawn, medal None; set_strike → Withdrawn error */ }
#[test] fn order_is_a_seeded_permutation() { /* same seed same order; orders are 1..=n; from_order keeps the given order */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core scored` → compile errors.
- [ ] **Step 3: Implement** — as specified. The flat «2 attempts × 5 items» model of the earlier plan does not exist anywhere.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): scored events with strikes, re-rounds, elimination and a live leaderboard`

---

### Task 16: Team standings

**Files:**
- Create: `crates/champ-core/src/standings.rs`

**Interfaces:**
- Consumes: `places`, `ScoredList::placings`, `separation_key`, `StandingsSettings`.
- Produces:

```rust
pub struct Medals { pub gold: u32, pub silver: u32, pub bronze: u32 }
pub struct StandingRow { pub label: String, pub medals: Medals, pub points: u32 } // label = first-seen original spelling, never a MatchKey; ClubAndRegion = region + " / " + club; "" = unknown
pub struct StandingsInput<'a> { pub divisions: &'a [(Division, Bracket)], pub scored: &'a [(Division, ScoredList)], pub entries: &'a [AthleteEntry], pub teams: &'a [Team] }
pub fn standings(input: &StandingsInput, settings: &StandingsSettings) -> Vec<StandingRow>;
```

Rules (09 §6, spec §5): participants are grouped by `separation_key(affiliation, settings.level)` (teams use `team.affiliation`). A division whose `entrants.len() < medal_min_entrants` adds neither medals nor points (open question 16). A team or pair is one participant, so it counts as **one** medal. Points: the `points` row whose `place` equals `Place::sort_key` (so a whole range uses its lower bound and `SharedThird` uses 3); no row → 0. Order: `Medals` = gold, silver, bronze descending, then points, then label; `Points` = points descending, then the medal order, then label. The unknown row `""` is always last. Medals already earned stay in standings after a later disqualification, because a finished division's places do not change (Task 17).

- [ ] **Step 1: Write the failing tests**:

```rust
#[test] fn medals_count_by_gold_silver_bronze() { /* clubs a,b,c across two 4-entrant divisions; a 1 gold, b 1 silver 1 bronze, c 3 silver → order a, c, b */ }
#[test] fn small_divisions_do_not_count_and_the_threshold_is_a_setting() {
    /* 3 entrants → no medals and no points at min 4; same input with medal_min_entrants 3 → counted */
}
#[test] fn team_medal_counts_once() { /* team of 6 wins a 4-team division → gold 1 */ }
#[test] fn points_table_is_configurable() {
    let s = StandingsSettings { order: StandingsOrder::Points, points: vec![PlacePoints { place: 1, points: 10 }, PlacePoints { place: 2, points: 7 }, PlacePoints { place: 3, points: 5 }, PlacePoints { place: 5, points: 2 }], medal_min_entrants: 4, level: SeparationLevel::Club };
    /* 8-entrant bracket: 10, 7, 5 each bronze, 2 each for places 5–8; order follows points */
}
#[test] fn scored_events_use_their_own_placings() { /* scored 4 entrants 1,2,SharedThird×2 → medals counted; Eliminated → none */ }
#[test] fn labels_keep_the_original_spelling() {
    /* coaches "Семёнов И.И." then "Семенов  И.И." with SeparationLevel::Coach → one row, label "Семёнов И.И." */
}
#[test] fn unknown_affiliation_sorts_last() { /* empty club → row "" last even with the most medals */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core standings` → compile errors.
- [ ] **Step 3: Implement** — as specified. `MatchKey` is used only as a map key inside `standings`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): team standings with a points table and medal threshold`

---

### Task 17: Withdrawal and disqualification scope

**Files:**
- Create: `crates/champ-core/src/discipline_action.rs`
- Modify: `crates/champ-core/src/bracket/result.rs` (`withdraw_entrant`, auto-decision in advancement)

**Interfaces:**
- Produces:

```rust
pub enum DqScope { Bout, Discipline, Tournament }
pub enum DqReason { AccumulatedPenalties, OtherT38, NoShow, EquipmentNotReplaced, CoachNotReplaced, RefusedMedicalOrders, InsultedOfficials, ConcussionOrUnconscious, WithdrewInProtest, ProtestDecision }
impl DqReason { pub fn default_scope(self) -> DqScope; }     // InsultedOfficials, ConcussionOrUnconscious, WithdrewInProtest, RefusedMedicalOrders → Tournament; others → Bout (09 §2.5); the secretary may widen it
pub struct Disqualification { pub id: DisqualificationId, pub participant: EntryId, pub reason: DqReason, pub scope: DqScope, pub origin: Option<(DivisionId, BoutKey)>, pub at: Option<Timestamp>, pub note: String }
pub struct WithdrawalEffect { pub division: DivisionId, pub entrant: DivisionEntryId, pub decided: Vec<BoutKey> }
pub struct DqEffect { pub withdrawn: Vec<WithdrawalEffect>, pub kept: Vec<(DivisionId, Place)>, pub team_memberships: Vec<TeamId> } // team_memberships: reported for a person to decide; the team goes on (+4 per bout, Task 14)
pub struct DqWorld<'a> { pub brackets: &'a mut [(Division, Bracket)], pub scored: &'a mut [(Division, ScoredList)], pub teams: &'a [Team] }
pub fn apply_disqualification(world: &mut DqWorld, dq: &Disqualification) -> Result<DqEffect, BracketError>;
impl Bracket { pub fn withdraw_entrant(&mut self, e: DivisionEntryId, method: WinMethod) -> Result<Vec<BoutKey>, BracketError>; } // returns bouts decided now
```

Rules: `Bout` decides only the origin bout, opponent winning with `OpponentDisqualified`; the loser keeps the normal place of that round. `Discipline` withdraws from every division with the origin division's exact `discipline` (`Sparring(FullLight)` is not `Sparring(Standard)`). `Tournament` withdraws from all divisions. `Bout` and `Discipline` without `origin` → `MissingOrigin`. Withdrawing touches only entrants still alive: no `Loss`, no final place. A pending bout goes to the opponent at once; if the opponent is not known yet, the slot gets `Outcome::Withdrawn` and advancement decides the bout automatically when one arrives, or passes a `Vacant` upward when no one can. A scored list uses `ScoredList::withdraw`. **Finished divisions and places already earned are never changed** and are listed in `kept`. Only `Participant::Athlete` is withdrawn; teams and pairs holding the person are reported. Applying the same disqualification again changes nothing.

- [ ] **Step 1: Write the failing tests**:

```rust
#[test] fn default_scopes_follow_the_rules() { assert_eq!(DqReason::InsultedOfficials.default_scope(), DqScope::Tournament); assert_eq!(DqReason::WithdrewInProtest.default_scope(), DqScope::Tournament); assert_eq!(DqReason::ConcussionOrUnconscious.default_scope(), DqScope::Tournament); assert_eq!(DqReason::AccumulatedPenalties.default_scope(), DqScope::Bout); }
#[test] fn bout_scope_touches_one_bout() { /* athlete in two divisions, Bout scope in sparring: opponent wins that bout with OpponentDisqualified; the tul bracket is unchanged; loser's place by round */ }
#[test] fn discipline_scope_withdraws_same_discipline_only() { /* Sparring(Standard) ×2 and Tul: both sparring brackets withdrawn, tul unchanged; Sparring(FullLight) unchanged */ }
#[test] fn tournament_scope_withdraws_everywhere_and_keeps_medals() {
    /* tul finished with gold; sparring semifinal pending; breaking list in progress → opponent advances in sparring, Place::Withdrawn there, ScoredList withdrawn; tul still Exact(1); effect.kept contains it; standings still count the gold */
}
#[test] fn waiting_slot_is_decided_when_the_opponent_arrives() { /* entrant already in round 2 with the other semifinal unplayed; withdraw → no bout decided yet, slot Withdrawn; decide the other feeder → the bout decides itself, winner advances with OpponentDisqualified */ }
#[test] fn withdrawal_at_the_final_gives_the_opponent_gold_and_the_silver_is_empty() { /* Place::Withdrawn, Exact(1) */ }
#[test] fn missing_origin_is_refused() { /* Discipline scope with origin None → MissingOrigin; Tournament with origin None → Ok */ }
#[test] fn team_membership_is_reported_not_withdrawn() { /* athlete in a team: effect.team_memberships holds the team; the team stays in its bracket */ }
#[test] fn applying_twice_changes_nothing() { /* state equal after the second call */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core discipline_action` → compile errors.
- [ ] **Step 3: Implement** — as specified.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): disqualification scopes with automatic withdrawal, keeping earned medals`

---

### Task 18: Protests journal and decisions

**Files:**
- Create: `crates/champ-core/src/protest.rs`
- Modify: `crates/champ-core/src/bracket/result.rs` (`reopen_bout`, `disqualify_both`)

**Interfaces:**
- Produces:

```rust
pub struct ProtestAthlete { pub full_name: String, pub region_or_club: String }
pub enum ProtestDecision {                                    // T52 i
    Rejected,                                                 // оставить
    RepeatBout, AwardWinToLoser,
    AmendResult { attempt: Attempt },                         // changed points, remarks, warnings or time
    DisqualifyBoth,
}
pub struct ProtestRuling { pub decision: ProtestDecision, pub decided_by: String, pub decider_signed: bool, pub decided_at: Timestamp, pub reverted: Vec<BoutKey> }
pub struct Protest {                                          // every field of the ПРТ23 form
    pub id: ProtestId, pub division_id: DivisionId, pub bout: Option<BoutKey>,  // None for a scored event
    pub match_ended_at: Option<Timestamp>, pub filed_at: Timestamp,
    pub region_or_club: String, pub coach_name: String, pub athletes: Vec<ProtestAthlete>,
    pub category_number: String, pub discipline_text: String, pub dojang: String, pub chair_name: String,
    pub content: String, pub coach_signed: bool, pub fee_paid: bool, pub ruling: Option<ProtestRuling>,
}
impl Protest { pub fn fee_refundable(&self) -> bool; }        // decided and not Rejected (T52)
pub struct ProtestEffect { pub reverted: Vec<BoutKey>, pub fee_refund: bool }
pub enum ProtestError {
    #[error("protest already decided")] AlreadyDecided(ProtestId),
    #[error("this decision needs a bout")] NotABout(ProtestId),
    #[error(transparent)] Bracket(#[from] BracketError),
}
pub fn apply_protest_decision(p: &mut Protest, b: &mut Bracket, decision: ProtestDecision, decided_by: String, decider_signed: bool, at: Timestamp) -> Result<ProtestEffect, ProtestError>;
pub fn record_protest_on_scored(p: &mut Protest, decision: ProtestDecision, decided_by: String, decider_signed: bool, at: Timestamp) -> Result<ProtestEffect, ProtestError>; // Rejected or AmendResult only; the correction itself is ScoredList::set_strike; other decisions → NotABout
impl Bracket {
    pub fn reopen_bout(&mut self, key: BoutKey, cause: RevertCause) -> Result<Vec<BoutKey>, BracketError>; // BoutNotDecided if undecided; returns every reverted key, this one first
    pub fn disqualify_both(&mut self, key: BoutKey, cause: RevertCause) -> Result<Vec<BoutKey>, BracketError>;
}
```

Revert rules: `reopen_bout` moves the bout's attempts, team match and winner into `Bout::reverted`, clears the two slots' outcomes and removes the winner from the parent slot. **Cascade:** if the parent's bout has attempts, a team match or a winner, it is reopened first with `RevertCause::Cascade { from: key }`, and so on upward; a semifinal also resets the third-place slot and its bout. Walkovers given by the removed winner are retracted. Results are never deleted: everything lands in `reverted`. Decisions: `Rejected` changes nothing; `RepeatBout` = reopen, the pair is pending again; `AwardWinToLoser` = reopen, then `decide` for the former loser with `WinMethod::ProtestDecision`; `AmendResult` = reopen, then `record_attempt` with the new attempt, which may produce a different winner; `DisqualifyBoth` = reopen, both slots `Withdrawn`, parent slot `Vacant`, so the next opponent gets a walkover when known. A second decision on one protest → `AlreadyDecided`. Places are computed, so they are right immediately after any of these.

- [ ] **Step 1: Write the failing tests**, with `played_eight()` = 8 entrants fully played, red always winning:

```rust
#[test] fn rejected_changes_nothing_and_keeps_the_fee() { /* bracket equal; ruling stored; fee_refundable false */ }
#[test] fn repeat_bout_cascades_and_keeps_history() {
    let mut b = played_eight(); let qf = BoutKey::Main { round: 3, pair: 0 }; let sf = BoutKey::Main { round: 2, pair: 0 }; let f = BoutKey::Main { round: 1, pair: 0 };
    let mut p = protest_on(qf);
    let effect = apply_protest_decision(&mut p, &mut b, ProtestDecision::RepeatBout, "Судья Тестов".into(), true, ts()).unwrap();
    assert_eq!(effect.reverted, vec![qf, sf, f]); assert!(effect.fee_refund);
    assert!(b.pending_bouts().contains(&qf)); assert_eq!(b.bout(sf).unwrap().winner, None);
    assert_eq!(b.bout(qf).unwrap().reverted.len(), 1);
    assert_eq!(b.bout(sf).unwrap().reverted[0].cause, RevertCause::Cascade { from: qf });
    assert!(places(&b).values().all(|pl| *pl != Place::Exact(1)));      // champion unknown again
}
#[test] fn award_win_to_the_loser_recomputes_places() { /* protest on the final → former loser Exact(1) with ProtestDecision, former winner Exact(2); no cascade; on a QF → former loser in the SF slot, later bouts pending */ }
#[test] fn amend_can_keep_or_change_the_winner() { /* new attempt with the same winner → same champion, old attempt in reverted; changed winner → as in award */ }
#[test] fn disqualify_both_opens_a_walkover() { /* QF pair 0: both Place::Withdrawn; (2,0) Vacant; QF pair 1 winner gets Walkover to (1,0) */ }
#[test] fn disqualify_both_in_the_final_leaves_no_champion() { /* both Withdrawn, champion slot Vacant, state Finished, bronze places stand */ }
#[test] fn semifinal_revert_clears_the_third_place_bout() { /* third place enabled and played; reopen SF → third-place result in reverted, slots empty */ }
#[test] fn team_match_is_reverted_whole() { /* decided team match, RepeatBout → Bout::team None, snapshot holds it */ }
#[test] fn second_decision_is_refused() { /* AlreadyDecided */ }
#[test] fn scored_event_protest_is_journal_only() { /* bout None: record_protest_on_scored Rejected Ok; RepeatBout → NotABout */ }
#[test] fn every_form_field_is_kept() { /* serde round-trip of a Protest with all fields set, invented names with ё */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core protest` → compile errors.
- [ ] **Step 3: Implement** — as specified. Add property `reopen_then_replay_restores` to `tests/properties.rs`: play out, reopen any bout, replay the reverted winners → equal `places()`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): protests journal with decisions that revert and recompute results`

---

### Task 19: Weigh-in and medical admission

**Files:**
- Create: `crates/champ-core/src/mandate.rs`

**Interfaces:**
- Produces:

```rust
pub struct WeighInAttempt { pub no: u8, pub at: Timestamp, pub weight: Weight }
pub enum WeighInResult { NotWeighed, Passed, PassedUnderClass, NeedsSecondAttempt, Removed }
pub struct WeighIn { pub id: WeighInId, pub entry_id: EntryId, pub division_id: DivisionId, pub attempts: Vec<WeighInAttempt>, pub removed: bool }
pub enum MandateError { #[error("weigh-in attempt must be 1 or 2")] BadAttemptNo(u8), #[error("both attempts are used")] AttemptsExhausted,
                        #[error(transparent)] Division(#[from] DivisionError), #[error(transparent)] Bracket(#[from] BracketError) }
impl WeighIn {
    pub fn record(&mut self, a: WeighInAttempt) -> Result<(), MandateError>;              // same no replaces; a third → AttemptsExhausted
    pub fn result(&self, class: &WeightClass, tolerance: Weight) -> WeighInResult;
}
pub fn transfer_allowed(rule: WeightTransferRule, variant: SparringVariant) -> bool;
pub fn remove_from_category(w: &mut WeighIn, d: &mut Division, b: Option<&mut Bracket>, entrant: DivisionEntryId) -> Result<(), MandateError>; // no bracket: Division::remove_entrant; with one: withdraw_entrant(.., OpponentRemovedAtWeighIn)

pub enum MedicalDocType { EntryVisa, Conclusion1144n, Form73Certificate }                  // 09 §7.3
pub struct MedicalAdmission { pub id: MedicalId, pub entry_id: EntryId, pub doc_type: MedicalDocType, pub issue_date: Date, pub term_months: Option<u16>, pub note: String } // None = default_term_months
pub fn default_term_months(d: MedicalDocType) -> Option<u16>;                              // Conclusion 12, Form 73 6, visa None (valid for this entry)
pub enum MedicalCheck { Valid, DocumentNotAccepted, Expired { valid_until: Date }, IssuedAfterLastDay }
pub fn check_medical(a: &MedicalAdmission, reporting: Reporting, last_day: Date) -> MedicalCheck;
```

Weigh-in (T21, annex 10; 09 §1.5): the upper limit plus tolerance is what is checked; `tolerance` comes from `TournamentSettings::weigh_in_tolerance`. Over on attempt 1 → `NeedsSecondAttempt`; over on attempt 2 → `Removed`. Lighter than the lower bound → `PassedUnderClass`, for the secretary to look at (open question 15). `transfer_allowed`: `Standard` follows the rule, so by default a transfer is allowed and goes through the corrections journal (owner's answer 7 in 09); `FullLight`/`LightLow` always false (ФЛ24, open question 15). Medical (МЕД23): `Reporting` accepts `EntryVisa` and `Conclusion1144n`; `NonReporting` accepts `Conclusion1144n` and `Form73Certificate`; otherwise `DocumentNotAccepted`. With a term, the document is valid when `issue_date.add_months(term) >= last_day` — **the tournament's last day, not its first**.

- [ ] **Step 1: Write the failing tests**:

```rust
fn upto54() -> WeightClass { WeightClass { over: Some(Weight::kg(50)), upto: Some(Weight::kg(54)) } }
#[test] fn tolerance_is_a_setting() {
    let mut w = weigh_in(); w.record(att(1, Weight::grams(54_500))).unwrap();
    assert_eq!(w.result(&upto54(), Weight::grams(500)), WeighInResult::Passed);
    assert_eq!(w.result(&upto54(), Weight::grams(0)), WeighInResult::NeedsSecondAttempt);
}
#[test] fn two_attempts_then_removal() {
    let mut w = weigh_in(); assert_eq!(w.result(&upto54(), Weight::grams(500)), WeighInResult::NotWeighed);
    w.record(att(1, Weight::grams(54_501))).unwrap(); assert_eq!(w.result(&upto54(), Weight::grams(500)), WeighInResult::NeedsSecondAttempt);
    w.record(att(2, Weight::grams(54_400))).unwrap(); assert_eq!(w.result(&upto54(), Weight::grams(500)), WeighInResult::Passed);
    w.record(att(2, Weight::kg(55))).unwrap(); assert_eq!(w.result(&upto54(), Weight::grams(500)), WeighInResult::Removed);
    assert_eq!(w.record(att(3, Weight::kg(54))), Err(MandateError::BadAttemptNo(3)));
}
#[test] fn open_top_class_never_fails() { /* «свыше» class: any weight Passed */ }
#[test] fn under_class_is_flagged() { /* 49 kg in over-50 class → PassedUnderClass */ }
#[test] fn removal_before_and_after_the_draw() { /* draft division: entrant gone, w.removed; drawn bracket: opponent advances with OpponentRemovedAtWeighIn, Place::Withdrawn */ }
#[test] fn transfer_rule() {
    use {SparringVariant::*, WeightTransferRule::*};
    assert!(transfer_allowed(ByCorrection, Standard)); assert!(!transfer_allowed(Forbidden, Standard));
    assert!(!transfer_allowed(ByCorrection, FullLight)); assert!(!transfer_allowed(ByCorrection, LightLow));
}
#[test] fn medical_is_checked_against_the_last_day() {
    let last = Date::new(2026, 11, 17).unwrap();
    let c = |d| med(MedicalDocType::Conclusion1144n, d);
    assert_eq!(check_medical(&c(Date::new(2025, 11, 17).unwrap()), Reporting::Reporting, last), MedicalCheck::Valid);
    assert_eq!(check_medical(&c(Date::new(2025, 11, 16).unwrap()), Reporting::Reporting, last), MedicalCheck::Expired { valid_until: Date::new(2026, 11, 16).unwrap() });
}
#[test] fn form_73_is_six_months_and_non_reporting_only() {
    let last = Date::new(2025, 11, 16).unwrap(); let f = |d| med(MedicalDocType::Form73Certificate, d);
    assert_eq!(check_medical(&f(Date::new(2025, 5, 16).unwrap()), Reporting::NonReporting, last), MedicalCheck::Valid);
    assert!(matches!(check_medical(&f(Date::new(2025, 5, 15).unwrap()), Reporting::NonReporting, last), MedicalCheck::Expired { .. }));
    assert_eq!(check_medical(&f(Date::new(2025, 10, 1).unwrap()), Reporting::Reporting, last), MedicalCheck::DocumentNotAccepted);
}
#[test] fn entry_visa_only_for_reporting() { /* Reporting Valid; NonReporting DocumentNotAccepted; issued after last_day → IssuedAfterLastDay */ }
#[test] fn explicit_term_overrides_the_default() { /* term_months Some(3) */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core mandate` → compile errors.
- [ ] **Step 3: Implement** — as specified.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): weigh-in with tolerance and medical admission against the last day`

---

### Task 20: Entry corrections journal

**Files:**
- Create: `crates/champ-core/src/correction.rs`

**Interfaces:**
- Consumes: `eligible_categories`, `Division`, `Bracket`.
- Produces:

```rust
pub enum CorrectionSource { MandateCommission, Email }
impl CorrectionSource { pub fn default_paid(self) -> bool; }    // MandateCommission true, Email false (owner's answer 7 in 09); the secretary can change `paid` on the record
pub enum EntryField { FullName, Sex, BirthDate, SportRank, TechQual, TulQual, Weight, WeightText, District, Region, Department, Club, City, Coach, Disciplines, Document }
pub struct FieldChange { pub field: EntryField, pub before: String, pub after: String }  // structural text; names verbatim
pub fn diff_entry(before: &AthleteEntry, after: &AthleteEntry) -> Vec<FieldChange>;
pub enum ImpactStage { NotDrawn, Drawn, BoutsPlayed }
pub enum ImpactTarget { Division(DivisionId), NewCategory(CategoryId), Unassigned(UnassignedReason), Removed } // Removed: the discipline flag was dropped
pub struct ImpactItem { pub discipline: Discipline, pub from: Option<DivisionId>, pub target: ImpactTarget, pub stage: ImpactStage, pub needs_confirmation: bool }
pub struct ImpactInput<'a> { pub settings: &'a TournamentSettings, pub scheme: &'a CategoryScheme, pub divisions: &'a [(Division, Option<Bracket>)] }
pub fn correction_impact(before: &AthleteEntry, after: &AthleteEntry, input: &ImpactInput) -> Vec<ImpactItem>;  // only disciplines whose placement changes
pub struct Correction { pub id: CorrectionId, pub entry_id: EntryId, pub at: Timestamp, pub source: CorrectionSource, pub paid: bool, pub requested_by: String, pub note: String, pub changes: Vec<FieldChange>, pub impact: Vec<ImpactItem> }
pub enum CorrectionError { #[error("nothing changed")] NoChanges }
pub struct CorrectionMeta { pub id: CorrectionId, pub at: Timestamp, pub source: CorrectionSource, pub paid: bool, pub requested_by: String, pub note: String }
pub fn build_correction(meta: CorrectionMeta, before: &AthleteEntry, after: &AthleteEntry, input: &ImpactInput) -> Result<Correction, CorrectionError>;
```

Rules (spec §5 [З]): corrections are accepted at any time and each is recorded. The core reports and never moves anyone; the transfer is a separate action through Task 5 or Task 8. `from` = the division holding `Participant::Athlete(entry)` for that discipline. `target`: the new `eligible_categories` result; a division whose `source_category` matches → `Division`; otherwise `NewCategory`. `stage` is from `from`'s bracket; `needs_confirmation = stage == BoutsPlayed` (spec: after bouts begin, only with confirmation).

- [ ] **Step 1: Write the failing tests**:

```rust
#[test] fn diff_lists_only_what_changed() { /* weight 33→37 kg: Weight, WeightText; nothing else */ }
#[test] fn name_correction_keeps_yo_verbatim() {
    /* "Семенов Петр" → "Семёнов Пётр": one FieldChange with those exact strings; no impact */
}
#[test] fn weight_change_points_at_the_new_division() { /* 33→37: from «до 36» to the existing «свыше 36» division, NotDrawn, no confirmation */ }
#[test] fn impact_can_be_a_category_with_no_division_yet() { /* NewCategory */ }
#[test] fn impact_can_be_unassigned() { /* weight cleared → Unassigned(MissingWeight) */ }
#[test] fn stage_follows_the_bracket() { /* drawn → Drawn; a played bout → BoutsPlayed, needs_confirmation true */ }
#[test] fn dropped_flag_is_removed() { /* Tul flag dropped → target Removed */ }
#[test] fn journal_row_holds_source_and_paid() { /* build_correction with Email, paid true → fields kept; identical before/after → NoChanges */ }
#[test] fn source_suggests_whether_it_is_paid() { assert!(CorrectionSource::MandateCommission.default_paid()); assert!(!CorrectionSource::Email.default_paid()); }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core correction` → compile errors.
- [ ] **Step 3: Implement** — as specified.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): entry corrections journal with impact analysis`

---

### Task 21: Judges and brigades

**Files:**
- Create: `crates/champ-core/src/judges.rs`

**Interfaces:**
- Produces:

```rust
pub enum JudgeRole { Chair, ChairAssistant, CentralReferee, SideJudge, FormChecker, ItSpecialist } // the main judge of a tul is one of the side judges: seat 0
pub enum JudgeCategory { ItfA, ItfB, ItfIt, AllRussian, First, Other(String) }
pub struct DisciplineRole { pub discipline: Discipline, pub role: JudgeRole }
pub struct Judge {
    pub id: JudgeId, pub full_name: String, pub category: Option<JudgeCategory>, pub category_expires: Option<Date>,
    pub region: String, pub club: String, pub qual: Option<Qualification>,
    pub roles: Vec<DisciplineRole>,                           // role depends on the discipline (09 §7.5)
    pub assessment: Option<String>,                           // event assessment for the judge's book; the scale is not in the documents (open question 17)
}
impl Judge { pub fn category_valid_on(&self, on: Date) -> bool; }  // no category or an expiry before `on` → false; no expiry → true
pub struct Mat { pub id: MatId, pub name: String, pub seq: u32 }
pub struct BrigadeMember { pub judge_id: JudgeId, pub role: JudgeRole, pub seat: u8 }
pub struct Brigade { pub id: BrigadeId, pub name: String, pub mat_id: Option<MatId>, pub discipline: Discipline, pub members: Vec<BrigadeMember> }
pub fn required_brigade(d: Discipline) -> Vec<(JudgeRole, u8)>;
pub enum BrigadeWarning { CategoryExpired(JudgeId), SameRegion { a: JudgeId, b: JudgeId }, RoleCount { role: JudgeRole, have: u8, want: u8 } }
pub fn brigade_warnings(b: &Brigade, judges: &[Judge], last_day: Date) -> Vec<BrigadeWarning>;  // warnings only: nothing here blocks the tournament
```

`required_brigade` (09 §7.5): `Tul`/`Traditional` — chair 1, assistant 1, side 5, form checker 2, IT 1. `Sparring(_)` — chair 1, assistant 1, central referee 3, side 4, form checker 2, IT 1. `Breaking`/`PowerMeter`/`SpecialTechnique` — chair 1, assistant 1, central referee 1, side 2, form checker 1, IT 1. `ChildPower` — side 1, IT 1 (МР25: usually two people, one lifts and flags, one records).

- [ ] **Step 1: Write the failing tests**:

```rust
#[test] fn role_depends_on_the_discipline() { /* one judge: CentralReferee in Sparring(Standard), SideJudge in Tul; both stored */ }
#[test] fn category_expiry() { /* expires 2026-11-16: valid on that day, invalid on the next; no expiry valid; no category invalid */ }
#[test] fn required_compositions() {
    let want = |d| required_brigade(d).iter().map(|x| x.1).sum::<u8>();
    assert_eq!(want(Discipline::Tul), 10); assert_eq!(want(Discipline::Sparring(SparringVariant::FullLight)), 12); assert_eq!(want(Discipline::Breaking), 7); assert_eq!(want(Discipline::ChildPower), 2);
}
#[test] fn warnings_do_not_block() { /* expired category, two from one region, 3 side judges where 4 wanted → three warning kinds */ }
#[test] fn brigade_is_assigned_to_a_mat() { /* mat_id round-trips via serde */ }
#[test] fn assessment_is_free_text() { /* Some("хорошо") kept */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core judges` → compile errors.
- [ ] **Step 3: Implement** — as specified.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): judges with per-discipline roles, category expiry and mat brigades`

---

### Task 22: LDJ import fields

**Files:**
- Create: `crates/champ-core/src/ldj.rs`

**Interfaces:**
- Consumes: `tidy_name`, `MatchKey`, `AthleteEntry`, `AthleteDocument`.
- Produces (cells arrive as text; reading the Excel file and mapping columns is stage 4):

```rust
pub const LDJ_MAX_ROWS_PER_FILE: usize = 50;
pub struct LdjRow {
    pub row_no: u32, pub document: String, pub full_name: String, pub sex: String, pub birth_date: String,
    pub sport_qual: String, pub tech_qual: String, pub weight: String, pub disciplines: Vec<(Discipline, bool)>, // column `+`/`-` already mapped
    pub department: String, pub club: String, pub coach: String,
}
pub struct LdjFile { pub id: LdjFileId, pub source_name: String, pub region: String, pub rows: Vec<LdjRow> }
pub enum LdjIssueKind {
    TooManyRows { count: usize }, MissingDocument, BadDocument, EmptyName, BadSex, BadBirthDate, BadQualification, BadWeight,
    WeightRequiredForSparring, WeightWithoutSparring, DuplicateAcrossFiles { other_file: LdjFileId, other_row: u32 },
}
pub struct LdjIssue { pub file: LdjFileId, pub row: Option<u32>, pub kind: LdjIssueKind }
pub fn parse_document(s: &str) -> Option<AthleteDocument>;     // «на оформлении» any case → Pending; `RU-` + non-empty → Numbered; else None
pub fn parse_ldj_date(s: &str) -> Option<Date>;                // strict ДД.ММ.ГГГГ; the American Excel form is refused
pub fn parse_ldj_weight(s: &str) -> Option<Weight>;            // whole positive kg only
pub fn parse_tech_qual(s: &str) -> Option<Qualification>;      // «5 гуп», «1 дан»
pub fn validate_ldj(files: &[LdjFile]) -> Vec<LdjIssue>;
pub fn ldj_to_entries(files: &[LdjFile], first_entry_id: i64, delegations: &BTreeMap<String, DelegationId>) -> (Vec<AthleteEntry>, Vec<LdjIssue>); // rows with issues stay out of the entries and are reported; a region with no delegation is the caller's check
```

Rules (09 §7.2): the limit is 50 per file; a region may send several files, and `validate_ldj` treats them together. `WeightRequiredForSparring` when a sparring discipline is `+` and the weight is empty; `WeightWithoutSparring` when weight is given without one. `full_name` goes through `tidy_name` only, **so ё stays**. `sport_qual` «НЕТ» → `sport_rank: None`. `weight_text` keeps the cell, which may hold the category's upper limit rather than a measured weight. `source_file` = the file's id. `DuplicateAcrossFiles` compares `MatchKey::of(full_name)` + birth date. All fixtures are invented; document numbers are `RU-00-000000` style.

- [ ] **Step 1: Write the failing tests**:

```rust
#[test] fn document_forms() {
    assert_eq!(parse_document("RU-00-000000"), Some(AthleteDocument::Numbered("RU-00-000000".into())));
    assert_eq!(parse_document("На оформлении"), Some(AthleteDocument::Pending));
    assert_eq!(parse_document(""), None); assert_eq!(parse_document("12345"), None);
}
#[test] fn date_is_strict() { assert_eq!(parse_ldj_date("05.03.2012"), Date::new(2012, 3, 5)); for bad in ["3/5/2012", "2012-03-05", "31.02.2012", "5.3.12"] { assert_eq!(parse_ldj_date(bad), None); } }
#[test] fn weight_is_a_whole_number() { assert_eq!(parse_ldj_weight("45"), Some(Weight::kg(45))); for bad in ["45,5", "45 кг", "65+", "0", "-", ""] { assert_eq!(parse_ldj_weight(bad), None); } }
#[test] fn fifty_rows_per_file_and_several_files_per_region() {
    let files = [file(1, "Мордовия", 50), file(2, "Мордовия", 50), file(3, "Мордовия", 20)];
    assert!(validate_ldj(&files).is_empty());
    let (entries, issues) = ldj_to_entries(&files, 1, &regions()); assert_eq!(entries.len(), 120); assert!(issues.is_empty());
    assert_eq!(validate_ldj(&[file(4, "Мордовия", 51)]), vec![LdjIssue { file: LdjFileId(4), row: None, kind: LdjIssueKind::TooManyRows { count: 51 } }]);
}
#[test] fn pending_is_accepted_and_empty_is_not() { /* «на оформлении» → entry with Pending; empty → MissingDocument, row kept out */ }
#[test] fn name_keeps_yo_and_only_spacing_changes() {
    let mut f = file(1, "Мордовия", 1); f.rows[0].full_name = "  Ёлкина   Алёна Сергеевна ".into();
    assert_eq!(ldj_to_entries(&[f], 1, &regions()).0[0].full_name, "Ёлкина Алёна Сергеевна");
}
#[test] fn weight_needs_sparring_and_sparring_needs_weight() { /* both issues */ }
#[test] fn duplicate_across_files_is_found() { /* same person in files 1 and 2, spelled Семёнов / Семенов → DuplicateAcrossFiles */ }
#[test] fn fields_reach_the_entry() { /* region, department, club, coach, sport rank, tech qual, sex, disciplines, source_file */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-core ldj` → compile errors.
- [ ] **Step 3: Implement** — as specified.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-core` → passed.
- [ ] **Step 5: Commit** — `feat(core): LDJ import fields, validation and conversion to entries`

---

### Task 23: Store schema, migrations and round-trip

**Files:**
- Create: `crates/champ-store/migrations/0001_initial.sql`, `crates/champ-store/src/{migrations.rs,store.rs,mapping.rs}`, `crates/champ-store/tests/round_trip.rs`
- Modify: `crates/champ-store/Cargo.toml` (`rusqlite = { features = ["bundled"] }`, `champ-core`, `serde_json`, `thiserror`; dev `tempfile`), `src/lib.rs`

**Interfaces:**
- Consumes: the core aggregates of Tasks 1–16; journals come in Task 24.
- Produces:

```rust
pub const SCHEMA_VERSION: u32 = 1;                               // 2 after Task 24
pub enum StoreError { #[error(transparent)] Sqlite(#[from] rusqlite::Error), #[error("schema version {found} is newer than supported {supported}")] NewerSchema { found: u32, supported: u32 },
                      #[error("not found: {0}")] NotFound(String), #[error(transparent)] Domain(#[from] champ_core::BracketError), #[error(transparent)] Division(#[from] champ_core::DivisionError),
                      #[error(transparent)] Scored(#[from] champ_core::ScoredError), #[error(transparent)] Protest(#[from] champ_core::ProtestError), #[error(transparent)] Mandate(#[from] champ_core::MandateError) }
pub struct Store { conn: rusqlite::Connection }
impl Store {
    pub fn open(path: &Path) -> Result<Store, StoreError>;         // creates, sets WAL/foreign_keys/synchronous, migrates
    pub fn open_in_memory() -> Result<Store, StoreError>;
    pub fn schema_version(&self) -> Result<u32, StoreError>;
    pub fn save_settings(&mut self, s: &TournamentSettings) -> Result<(), StoreError>;  pub fn load_settings(&self) -> Result<TournamentSettings, StoreError>;
    pub fn save_scheme(&mut self, s: &CategoryScheme) -> Result<(), StoreError>;        pub fn load_scheme(&self, id: SchemeId) -> Result<CategoryScheme, StoreError>;
    pub fn save_delegations(&mut self, d: &[Delegation]) -> Result<(), StoreError>;     pub fn load_delegations(&self) -> Result<Vec<Delegation>, StoreError>;
    pub fn save_entries(&mut self, e: &[AthleteEntry]) -> Result<(), StoreError>;       pub fn load_entries(&self) -> Result<Vec<AthleteEntry>, StoreError>;
    pub fn save_teams(&mut self, t: &[Team]) -> Result<(), StoreError>;                 pub fn load_teams(&self) -> Result<Vec<Team>, StoreError>;
    pub fn save_division(&mut self, d: &Division, b: Option<&Bracket>, s: Option<&ScoredList>) -> Result<(), StoreError>; // one transaction; replaces bracket/scored rows of this division
    pub fn load_division(&self, id: DivisionId) -> Result<(Division, Option<Bracket>, Option<ScoredList>), StoreError>;
    pub fn list_divisions(&self) -> Result<Vec<DivisionId>, StoreError>;
    pub fn delete_division(&mut self, id: DivisionId) -> Result<(), StoreError>;
    pub fn record_attempt(&mut self, id: DivisionId, key: BoutKey, a: Attempt) -> Result<Option<Side>, StoreError>; // load bracket, apply core op, save, in one transaction
    pub fn set_strike(&mut self, id: DivisionId, entrant: DivisionEntryId, round_no: u16, strike_no: u8, r: StrikeResult) -> Result<(), StoreError>;  // same shape
    pub fn next_id(&mut self, table: &str) -> Result<i64, StoreError>;                   // max(id)+1 inside the current transaction
}
```

Tables (`0001_initial.sql`, all with `INTEGER PRIMARY KEY` ids unless noted; `ON DELETE CASCADE` on child rows):
`tournament(id=1, name, place, start_date TEXT 'YYYY-MM-DD', end_date TEXT, status, age_rule, scheme_id, separation, draw_mode, standings_order, standings_level, medal_min_entrants, team_absent_penalty, weigh_in_tolerance_g, weight_transfer, fl_remark_deduction, tied_third, power_format_json)`; `tournament_power_event(discipline PRIMARY KEY)`; `standings_points(place PRIMARY KEY, points)`; `category_scheme(id, name)`; `age_group(id, scheme_id, mode, name, sex, age_from, age_to, round_seconds, break_seconds, rounds, tie_break, seq)`; `category(id, age_group_id, discipline, qual_from, qual_to, weight_over_g, weight_upto_g, reporting, tuls_per_meeting, scored_format_json, power_event, seq)`; `mat(id, name, seq)`; `delegation(id, name, district, region, department, club, city, coach)`; `athlete_entry(id, delegation_id, full_name, sex, birth_date, sport_rank, tech_qual, tul_qual, weight_g, weight_text, district, region, department, club, city, coach, is_judge, document_kind, document_number, source_file_id)`; `entry_discipline(entry_id, discipline, PRIMARY KEY both)`; `team(id, delegation_id, mode, name, sex, age_from, age_to, qual_from, qual_to, district, region, department, club, city, coach)`; `team_discipline(team_id, discipline)`; `team_member(team_id, entry_id, is_captain, is_reserve, seq)`; `division(id, mat_id NULL REFERENCES mat ON DELETE SET NULL, name, source_category_id, mode, discipline, sex, age_from, age_to, qual_from, qual_to, weight_over_g, weight_upto_g, round_seconds, break_seconds, rounds, tie_break, format, reporting, tuls_per_meeting, scored_format_json, third_place_match, seq)`; `division_entry(id, division_id, participant_kind, participant_id, draw_number)`; `bracket(division_id PRIMARY KEY, depth, third_place INTEGER)`; `bracket_slot(division_id, round, position, division_entry_id, outcome, PRIMARY KEY(division_id, round, position))` with round `-1` positions 0/1 for the third-place slots; `bout(division_id, key TEXT, number, winner, PRIMARY KEY(division_id, key))` where key is `"r:p"` or `"third"`; `bout_attempt(division_id, bout_key, seq, scores_json, outcome_kind, outcome_side, outcome_method, duration_seconds, PRIMARY KEY(division_id, bout_key, seq))`; `team_match(division_id, bout_key, coin_winner, first_out, red_absent, blue_absent, absent_penalty, PRIMARY KEY(division_id, bout_key))`; `team_bout(division_id, bout_key, seq, red_fighter, blue_fighter, result_json, PRIMARY KEY(division_id, bout_key, seq))`; `team_extra_bout` with the same columns; `bout_reverted(division_id, bout_key, seq, cause_json, snapshot_json, PRIMARY KEY(division_id, bout_key, seq))`; `scored_list(division_id PRIMARY KEY, strikes, strike_names_json, tied_third)`; `scored_entrant(division_entry_id PRIMARY KEY, division_id, perf_order, withdrawn)`; `scored_round(division_id, round_no, contested_place, basis_json, target_boards, PRIMARY KEY(division_id, round_no))`; `scored_row(division_id, round_no, division_entry_id, place_before, PRIMARY KEY(division_id, round_no, division_entry_id))`; `scored_strike(division_id, round_no, division_entry_id, strike_no, kind, points, PRIMARY KEY(division_id, round_no, division_entry_id, strike_no))`; `unassigned(participant_kind, participant_id, mode, discipline, reason_json)` (written by stage 4 after `assign`). Enums are stored as lowercase snake-case text, with `Discipline` as `sparring_standard`, `sparring_full_light`, `sparring_light_low`, `tul`, `traditional`, `breaking`, `power_meter`, `child_power`, `special_technique`. Dates and timestamps are ISO text. There is no column for a `MatchKey`.

- [ ] **Step 1: Write the failing tests** (`tests/round_trip.rs`):

```rust
#[test] fn fresh_db_is_wal_and_versioned() { /* open(temp file); PRAGMA journal_mode == "wal"; foreign_keys == 1; schema_version() == SCHEMA_VERSION; reopening does not re-run migrations (user_version unchanged, no error) */ }
#[test] fn newer_schema_is_refused() { /* set user_version 999 by hand → open → NewerSchema{found:999,..} */ }
#[test] fn settings_round_trip_with_every_rule_setting() { /* non-default status, place, two dates, age rule, points table, threshold, penalty, tolerance, transfer, fl_remark_deduction Once, tied_third, power_events [Breaking, ChildPower], power_format five_strikes → load == save */ }
#[test] fn settings_scheme_entries_teams_round_trip() { /* real scheme 3256 from reference-data; 3 delegations; 20 invented entries incl. "Ёлкина-Петрова  Анна " (exact bytes preserved), weight 47 500 g, tul_qual Some, birth None, document Pending and RU-00-000000; 2 teams with captains → load == save input */ }
#[test] fn every_discipline_round_trips() { /* each Discipline variant in a category and an entry */ }
#[test] fn store_never_mentions_match_key() { /* crates/champ-store/src has no "MatchKey" */ }
#[test] fn division_bracket_round_trip_after_results() { /* 9 entrants spread draw, play 3 bouts incl. a Tie attempt with votes, enable third place → save → load → Bracket equal, places equal */ }
#[test] fn tul_passes_round_trip_with_names_and_parts() { /* Two regular passes and a TieBreak with tul names (Cyrillic) and TwoPart scores → equal */ }
#[test] fn team_match_round_trip() { /* coin, first_out, absents, penalty, fighters, a forfeit and an extra bout → equal; score equal */ }
#[test] fn reverted_history_round_trip() { /* after reopen_bout the snapshot and cause load back */ }
#[test] fn scored_list_round_trip() { /* 4 entrants, Refused and Void strikes, two re-rounds with place_before, basis, target_boards → equal placings and leaderboard */ }
#[test] fn record_attempt_is_transactional() { /* record_attempt on a bout that returns AlreadyDecided leaves the DB unchanged (compare load before/after) */ }
#[test] fn delete_division_cascades() { /* no bracket_slot/bout/team_bout/scored_strike rows remain */ }
#[test] fn works_in_cyrillic_path() { /* temp dir "Турнир Ноябрь" */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-store` → compile errors.
- [ ] **Step 3: Implement** — `migrations.rs` holds `const MIGRATIONS: &[(u32, &str)] = &[(1, include_str!("../migrations/0001_initial.sql"))]`; `apply` runs each with version > `user_version` inside one transaction and sets `user_version`; `found > SCHEMA_VERSION` → `NewerSchema`. `mapping.rs` holds `to_row`/`from_row` per aggregate and the enum-to-text tables (one `match` per enum, both directions, with a test that round-trips every variant). `save_*` for lists deletes rows absent from the input (the store mirrors the aggregate exactly).
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-store` → passed; clippy clean; `cargo deny check licenses` → ok.
- [ ] **Step 5: Commit** — `feat(store): SQLite schema v1 with migrations and aggregate round-trip`

---

### Task 24: Store journals and multi-record operations

**Files:**
- Create: `crates/champ-store/migrations/0002_mandate_and_judging.sql`, `crates/champ-store/tests/journals.rs`
- Modify: `crates/champ-store/src/{migrations.rs,store.rs,mapping.rs}`

**Interfaces:**
- Consumes: Tasks 17–22.
- Produces (`SCHEMA_VERSION` becomes 2):

```rust
impl Store {
    pub fn save_weigh_in(&mut self, w: &WeighIn) -> Result<(), StoreError>;                  pub fn load_weigh_ins(&self) -> Result<Vec<WeighIn>, StoreError>;
    pub fn save_medical(&mut self, m: &MedicalAdmission) -> Result<(), StoreError>;          pub fn load_medical(&self) -> Result<Vec<MedicalAdmission>, StoreError>;
    pub fn append_correction(&mut self, c: &Correction) -> Result<(), StoreError>;           pub fn load_corrections(&self) -> Result<Vec<Correction>, StoreError>; // journal: no update, no delete
    pub fn save_protest(&mut self, p: &Protest) -> Result<(), StoreError>;                   pub fn load_protests(&self) -> Result<Vec<Protest>, StoreError>;
    pub fn decide_protest(&mut self, id: ProtestId, decision: ProtestDecision, decided_by: String, decider_signed: bool, at: Timestamp) -> Result<ProtestEffect, StoreError>; // loads, applies, saves protest and bracket in one transaction
    pub fn apply_disqualification(&mut self, dq: &Disqualification) -> Result<DqEffect, StoreError>; // loads all divisions, applies, saves changed ones and the journal row in one transaction
    pub fn load_disqualifications(&self) -> Result<Vec<Disqualification>, StoreError>;
    pub fn save_mats(&mut self, m: &[Mat]) -> Result<(), StoreError>;                        pub fn load_mats(&self) -> Result<Vec<Mat>, StoreError>;
    pub fn save_judges(&mut self, j: &[Judge]) -> Result<(), StoreError>;                    pub fn load_judges(&self) -> Result<Vec<Judge>, StoreError>;
    pub fn save_brigades(&mut self, b: &[Brigade]) -> Result<(), StoreError>;                pub fn load_brigades(&self) -> Result<Vec<Brigade>, StoreError>;
    pub fn save_ldj_files(&mut self, f: &[LdjFile]) -> Result<(), StoreError>;               pub fn load_ldj_files(&self) -> Result<Vec<LdjFile>, StoreError>;
}
```

Tables (`0002_mandate_and_judging.sql`): `weigh_in(id, entry_id REFERENCES athlete_entry, division_id REFERENCES division, removed)`; `weigh_in_attempt(weigh_in_id, no, at, weight_g, PRIMARY KEY(weigh_in_id, no))`; `medical_admission(id, entry_id, doc_type, issue_date, term_months, note)`; `entry_correction(id, entry_id, at, source, paid, requested_by, note, impact_json)`; `entry_correction_change(correction_id, seq, field, before_value, after_value, PRIMARY KEY(correction_id, seq))`; `protest(id, division_id, bout_key, match_ended_at, filed_at, region_or_club, coach_name, category_number, discipline_text, dojang, chair_name, content, coach_signed, fee_paid, ruling_json)`; `protest_athlete(protest_id, seq, full_name, region_or_club, PRIMARY KEY(protest_id, seq))`; `disqualification(id, entry_id, reason, scope, origin_division_id, origin_bout_key, at, note)`; `judge(id, full_name, category, category_expires, region, club, qual, assessment)`; `judge_discipline_role(judge_id, discipline, role, PRIMARY KEY(judge_id, discipline))`; `brigade(id, name, mat_id NULL REFERENCES mat ON DELETE SET NULL, discipline)`; `brigade_member(brigade_id, judge_id, role, seat, PRIMARY KEY(brigade_id, judge_id))`; `ldj_file(id, source_name, region)`; `ldj_row(file_id, row_no, document, full_name, sex, birth_date, sport_qual, tech_qual, weight, disciplines_json, department, club, coach, PRIMARY KEY(file_id, row_no))`. Journals keep their rows when a division is deleted, except weigh-ins: `protest.division_id` and `disqualification.origin_division_id` are plain integers without a cascade.

- [ ] **Step 1: Write the failing tests** (`tests/journals.rs`, invented data only):

```rust
#[test] fn version_one_file_upgrades_in_place() { /* build a v1 file with only 0001 applied and one entry; open → user_version 2, entry intact, new tables empty */ }
#[test] fn weigh_in_and_medical_round_trip() { /* 2 attempts with timestamps, removed flag; each MedicalDocType */ }
#[test] fn corrections_are_an_append_only_journal() { /* append 2 → both in order with changes and impact; a name with ё is byte-exact; a duplicate id → Err, first row intact */ }
#[test] fn protest_round_trip_with_every_field() { /* unruled and ruled; bout_key None for a scored event */ }
#[test] fn decide_protest_reverts_and_persists_atomically() {
    /* played bracket saved; decide_protest RepeatBout → reload: bout pending, reverted snapshot there, ruling stored; second call → Err(Protest(AlreadyDecided)) and nothing changed */
}
#[test] fn disqualification_spans_divisions_in_one_transaction() { /* athlete in 3 divisions, one finished: reload shows withdrawn in two, medal in the finished one, journal row present */ }
#[test] fn judges_brigades_and_mats_round_trip() { /* role per discipline, category Other("x"), expiry, assessment, brigade on a mat; deleting a mat leaves brigade with mat_id None */ }
#[test] fn ldj_files_round_trip() { /* two files of one region; rows byte-exact incl. ё and raw cell text */ }
#[test] fn journals_survive_division_delete() { /* protest and disqualification rows remain */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-store --test journals` → compile errors.
- [ ] **Step 3: Implement** — as specified; add `(2, include_str!("../migrations/0002_mandate_and_judging.sql"))` to `MIGRATIONS`. Core rules stay in core: `decide_protest` and `apply_disqualification` only load, call core and save.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-store` → passed; clippy clean.
- [ ] **Step 5: Commit** — `feat(store): mandate, protest and judging journals with atomic decisions`

---

### Task 25: Golden test against the 2025 tournament

**Files:**
- Create: `crates/champ-core/tests/golden_2025.rs`
- Modify: `crates/champ-core/tests/support/legacy_tsv.rs` (contest/entry/placement/match parsing)

**Interfaces:**
- Consumes: `parse_nodes`, `scheme_from_nodes`, `assign`, `Bracket`, `places`.
- Produces (tests only):

```rust
pub fn dump_dir() -> Option<PathBuf>;   // env CHAMPTKD_LEGACY_DUMP, else repo_root()/legacy/original/C-ПрограммаTWD/dump; None if the directory does not exist → test prints "skipped: no legacy dump" and returns
pub fn entries_from_contest(nodes: &[Node], contest_id: i64) -> (Vec<Delegation>, Vec<AthleteEntry>); // 112 → Delegation, 113 → AthleteEntry; sex 0/1; age = days since 1899-12-30; tqual/tpqual index; cat text → Weight: "56"→56 kg, "47,5"→47 500 g, "70+"→70 kg with weight_text kept, ""/"нет"→None; flags spar/tul/virek/tech "1"→Sparring(Standard), Tul, Breaking, SpecialTechnique
pub fn legacy_placements(nodes: &[Node], contest_id: i64) -> Vec<(i64 /*entry*/, i64 /*group*/)>; // 180 under leaf 117, via orderlink
pub fn legacy_group_attrs(nodes: &[Node], group_id: i64) -> Division;                               // for matching our divisions to legacy groups by (sex, age, qual, discipline, weight)
pub struct MatchCell { pub grp: i64, pub level: u8, pub number: u32, pub num: u32, pub orderlink: i64, pub victory: u8, pub place: u32 }
pub fn parse_matches(text: &str) -> Vec<MatchCell>;
```

- [ ] **Step 1: Write the tests** (they are skipped on CI; run them locally where the dump exists):

```rust
#[test] fn grouping_matches_2025_within_known_manual_edits() {
    let Some(dir) = dump_dir() else { eprintln!("skipped: no legacy dump"); return; };
    // scheme 3256, contest 136433, start and end 2025-11-16, AgeRule::ByYear, power_events [Breaking], power_format five_strikes
    // For each legacy placement (entry, group) find our division by legacy_group_attrs equality on (sex, age, qual, discipline, weight) ignoring groups whose attrs are merged ranges (not present in the scheme).
    // Assert: matched >= 291 of 301 (08 §1.3); print the unmatched list (ids only, no names) for the implementer.
    // Assert: unassigned entries all have a reason in {NoWeightClass, MissingWeight, NoCategoryForQualification, Ambiguous} and their count <= 15.
}
#[test] fn places_match_2025_for_untouched_brackets() {
    // For each legacy group with cells: build Bracket::empty(max level), place entrants with place_entrant_at from cells at their deepest level, replay Victory=1 cells bottom-up with decide(Red/Blue, WinMethod::ManualEntry).
    // Compare places(): Exact(1), Exact(2), SharedThird must equal legacy Place 1/2/3; our Range{5,8} where legacy has 5; our Range{9,16} where legacy has 6.
    // Skip (and count) groups where replay fails with AlreadyDecided/BoutNotReady (hand-edited brackets); assert skipped <= 4 and compared >= 40 of 46.
}
#[test] fn legacy_layout_reproduces_untouched_test_groups() { /* contest 130444: for groups whose cells are canonical, legacy_layout(n) equals the set of occupied SlotRefs */ }
```

- [ ] **Step 2: Run** — `cargo test -p champ-core --test golden_2025` on a machine without the dump → 3 passed (skipped messages). On the owner's machine with the dump → passed; if a threshold fails, record the actual numbers in the commit body and lower the threshold only with the reason stated in a code comment.
- [ ] **Step 3: Verify no leakage** — `git status --porcelain` shows nothing under `legacy/original/`; the test writes no files.
- [ ] **Step 4: Commit** — `test(core): golden comparison with the 2025 tournament when the local dump exists`

---

### Task 26: Scale test

**Files:**
- Create: `crates/champ-core/tests/scale.rs`
- Modify: `crates/champ-core/tests/support/mod.rs` (`synthetic_entries(n, seed) -> (Vec<Delegation>, Vec<AthleteEntry>)`: invented names `Спортсмен-{i}` from 40 clubs / 8 regions, ages 6–40, quals uniform 0..=18, weights 20–110 kg, flags `Sparring(Standard)`, `Tul`, `Breaking`, `SpecialTechnique` with probability 0.6/0.6/0.3/0.1; `draw_entrants(d: &Division, entries: &[AthleteEntry], level: SeparationLevel) -> Vec<DrawEntrant>`; `settings_2025()` with `power_events [Breaking]`, `power_format five_strikes`; `real_scheme_3256()`)

- [ ] **Step 1: Write the test**:

```rust
#[test] fn two_thousand_entries_group_and_draw_fast() {
    let scheme = real_scheme_3256();                                  // from reference-data
    let (_, entries) = synthetic_entries(2000, 1);
    let t = Instant::now(); let g = assign(&GroupingInput { settings: &settings_2025(), scheme: &scheme, entries: &entries, teams: &[] }, 1); let grouping = t.elapsed();
    assert!(g.divisions.len() >= 300, "got {}", g.divisions.len());
    let t = Instant::now();
    let brackets: Vec<_> = g.divisions.iter().map(|d| draw(&draw_entrants(d, &entries, SeparationLevel::ClubAndRegion), DrawMode::Spread, 1).unwrap()).collect();
    let drawing = t.elapsed();
    assert_eq!(brackets.len(), g.divisions.len());
    let bound = Duration::from_secs(5);                                // release target: < 1 s each; CI bound generous
    assert!(grouping < bound, "grouping took {grouping:?}"); assert!(drawing < bound, "draw took {drawing:?}");
}
#[test] fn five_hundred_divisions_of_four() { /* 500 divisions × 4 entrants drawn and fully played by decide(); places() and standings() over all < 5 s */ }
```

- [ ] **Step 2: Run** — `cargo test -p champ-core --test scale --release` → passed; note the measured times in the commit body (target < 1 s each).
- [ ] **Step 3: Commit** — `test(core): scale test for 2000 entries and 500 divisions`

---

## Relation to stage 2a

`champ-core` and `champ-bout` do not depend on each other, and each has its own `Side` and its own win reason (`WinMethod` here, `WinBy` there). This is deliberate: the bout engine knows nothing about brackets. Stage 3 owns the one mapping function from a finished `champ-bout` bout to a `champ-core` attempt, and it fills `SparringScores::tally` with `sparring_tally`, so full-light and light-low are counted by this program from the journal, not by the firmware; neither crate imports the other.

## Open questions for the owner

Resolved questions stay listed so the reasoning is not lost. For an open one, the plan works with the named default until the owner answers.

| # | Question (source) | Status and default used by this plan |
|---|---|---|
| 1 | Floating tul qualification `tpqual` (08 §1.5 hypothesis, Q10): is it used, and does it replace `tqual` for tul? | Open. `AthleteEntry::qual_for(Tul)` uses `tul_qual` when present, else `tech_qual`. |
| 2 | Legacy places «6 for 1/8 final» (08 §3.6, Q4) vs spec «9–16». | RESOLVED by spec §5 [З]: ranges 5–8, 9–16, 17–32, 33–64 for brackets. The golden test maps legacy 6 → our 9–16. |
| 3 | Does the legacy draw mode apply club/region separation (08 §3.3 shows it only in 2025, which used a non-canonical layout)? | Open. Legacy mode: random permutation, no separation; its report is flagged as not matching T24. |
| 4 | Team sparring: are all five bouts fought, and can the score tie? | RESOLVED by 09 §5.2: the score is the sum of votes, so ties arise naturally and the `Tie`-sub-bout workaround is gone. All regular bouts are recorded. |
| 5 | Scored lists (08 §3.7, Q6): meaning of the 5 positions and the attempts. | RESOLVED by 09 §4.2, §4.4: positions are strikes, «attempts» are re-rounds. |
| 6 | Team/pair entry: which disciplines a team enters and whether membership consistency (sex, age, qual of members) should be checked; the form itself is spec §14 no. 7. | Open. `Team` carries `disciplines`; no member checks in this stage. Limits such as one team per region (09 §5.1) are a stage 4 warning. |
| 7 | How is a tul winner decided? | RESOLVED [З]: by judges' votes, not by a total. Core now computes it (Task 13). |
| 8 | Team of 3–4 (09 §5.2 [вывод], §10 Q4): how are the bouts run, does anyone fight twice? | Open. Bouts = 5 − max(absences), nobody fights twice, minimum three members. Penalty per absent member: setting, default 5 [З]; the rules' 4 or 8 is only a different setting, and the owner still wants the value confirmed (09, owner's answer 4). 09 §5.2 notes the bout procedure may be in `Командный спарринг.docx`, which it did not cover. |
| 9 | Full-light/light-low: is the point for three remarks deducted once or each time (09 §2.4, §10 Q5)? | RESOLVED [З]: each time. `FlRemarkDeduction` is a setting, default `EachTime`: every set of three costs a point (3 → 1, 6 → 2, 9 → 3), and the warning a set produces counts only toward disqualification. |
| 10 | Which power varieties run (09 §9, §10 Q6)? | RESOLVED [З]: the organiser chooses one or two per tournament (`power_events`), a category may override (`Category::power_event`), and a 5-strike variant exists for large tournaments (`ScoredFormat::five_strikes`). Settings, not hardcoded. Normal strike count is also a setting, `DEFAULT_POWER_STRIKES = 2`, chosen by this plan: the owner gave no number. |
| 11 | Scored events, tie for third (09 §4.4: «two bronzes only on equal points for 3rd in one round», but also re-rounds for all medal places; «four best» are awarded). | Open. `TiedThird` setting, default `ShareTwoBronzes`: exactly two tied → two bronzes; three or more → re-round. Place 4 gets no medal otherwise. |
| 12 | Scored events, «0 in the first round (first strike)» (09 §4.4). | Open. A main-round **total** of 0 eliminates; a 0 on the first strike alone does not. |
| 13 | Tul: is a tie-break tul voted on its own or added to the earlier sums (09 §3.2)? Are «performed» tuls counted per meeting or per tournament? | Open. Voted on its own; performed = this meeting. |
| 14 | Column order of vote examples: 09 §5.2 reads red–tie–blue, while the 09 §2.3 example 1–0–3 «win for red» reads the other way. | Open, and harmless: the rule is symmetric and `VoteTally` has named fields. Check the image on ПР p. 72 before printing protocols. |
| 15 | Weigh-in: is being lighter than the class a problem? Transfer to another weight (09 §1.5, §9, §10 Q7)? | Transfer RESOLVED [З] for ordinary sparring: it is a correction, accepted any time and journaled; paid ones come through the mandate commission, the rest by email. `WeightTransferRule` default `ByCorrection`. Open: full-light/light-low stay non-transferable under ФЛ24, because the owner's answer addressed ordinary sparring. Open: lighter passes with `PassedUnderClass`. |
| 16 | Standings (09 §6, spec §5): does the 4-entrant threshold also gate points? Are place points given for ranges? | Points table and threshold are settings [З]. Open: the threshold gates points too; a range uses its lower bound. Default comparison: gold, silver, bronze. |
| 17 | Judge assessment scale (ВК24: not given); do neutrality rules apply to regions (09 §7.5)? | Open. Free text; same-region is a warning only. |
| 18 | Disqualified entrant's place in that division; team of a disqualified member; a pair (09 §2.5). | Open. Bout scope: normal loser's place. Wider scope, both disqualified: `Place::Withdrawn`, no medal. Teams and pairs are reported, not withdrawn. |
| 19 | Tul catalogue: 7–9 dan ceiling; spellings of nos. 9, 13, 14, 16, 17, 19, 20, which 09 does not name. | Open. 7–9 dan: Мун-Му. Spellings follow the usual ITF order; check against card КТ before release. |
| 20 | Medallist seeds (T24) when more than two medallists enter one category. | Open. `Top` and `Bottom` only; further medallists are placed by `swap`. |
| 21 | Weight on the boundary and category vs actual weight (08 Q2, 09 §1.4). | RESOLVED: upper inclusive, lower exclusive; actual grams plus original text; tolerance is applied only at weigh-in. Weight rows are templates, since Russia's grid may differ. |
| 22 | Sparring tie break, ЧМ vs КМ columns (09 §2.1, §9). | RESOLVED for the default by spec §5 [З]: extra round, then first technique. `SparringTieBreak::FirstTechniqueOnly` is available per age group. The engine's reset of remarks in extra time is stage 2. |
| 23 | Tul count per meeting (09 §3.1, §10 Q2). | RESOLVED [З]: setting per category, default one. |
| 24 | Age formula (09 §1.1, §10 Q1). | RESOLVED [З]: `ByYear` default, `FullYearsOnDate` and `ItfMinusOne` available; `FullYearsOnDate` uses the start date. |
| 25 | Team scored events: how a team's points add up (09 §5.4). | Open. One row per team, entered as a team. |
| 26 | Conflicts inside ПР with no effect on core: protest deadline, who rules, coloured-belt КМ tul free or assigned, special technique on time-out (09 §9). | Open. Core stores `filed_at`, free-text `decided_by`, `TulSelection`, and whatever score the judge enters; it enforces none of them. |

## Done when

- `cargo test --workspace` passes; `cargo clippy --workspace --all-targets -- -D warnings` and `cargo deny check licenses` are clean; `tests/purity.rs` passes: `champ-core` has no IO/clock/env usage, and `ё` is folded only in `text.rs`.
- Property suite (`tests/properties.rs`) covers both draw modes and manual seeds: every entrant exactly once, n−1 decisive bouts, no bye-vs-bye, optimal round-one separation, complete non-overlapping place partition, idempotent replay, and reopen-then-replay.
- `tests/scheme_reference.rs` loads and validates the real 2025 scheme from `legacy/reference-data/twdages.tsv`.
- `tests/golden_2025.rs` passes with the dump present (thresholds in Task 25) and reports «skipped» without it; `git status` shows nothing from `legacy/original/`.
- `tests/scale.rs` in release mode: grouping of 2000 entries and drawing of all divisions each under 1 s on the development machine (bound 5 s in CI).
- `champ-store`: a tournament with scheme, entries, teams, drawn and partially played divisions, tul passes, team matches, scored lists and every journal round-trips byte-for-byte through a WAL SQLite file in a Cyrillic path; `user_version` is 2; a version 1 file upgrades in place; a newer file is refused with `NewerSchema`.
