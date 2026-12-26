//! A bout of the bracket as the device's setup.

use champ_bout::{BoutSetup, Mode, RoundPreset, RuleSet, ROUND_PRESETS, TEAM_ROUND_PRESETS};
use champ_core::{
    AgeRange, BoutKey, Bracket, Discipline, Division, QualKind, QualRange, Qualification, Sex,
    SparringVariant, TulsPerMeeting, WeightClass,
};

use crate::roster::Roster;

/// The desktop's `Language` converts into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Ru,
    En,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SetupMapError {
    #[error("the bout has no two entrants yet")]
    BoutNotReady,
    #[error("bout number {0} does not fit the device's field")]
    BoutNumberTooLarge(u32),
    #[error("a scored event has no bouts")]
    ScoredDivision,
    #[error(transparent)]
    Setup(#[from] champ_bout::SetupError),
    #[error(transparent)]
    Bracket(#[from] champ_core::BracketError),
}

pub fn device_mode(d: &Division) -> Result<Mode, SetupMapError> {
    let team = d.mode != champ_core::Mode::Individual;
    match d.discipline {
        Discipline::Sparring(_) if team => Ok(Mode::TeamSparring),
        Discipline::Sparring(_) => Ok(Mode::Sparring),
        Discipline::Tul if team => Ok(Mode::TeamTul),
        Discipline::Tul => Ok(Mode::Tul),
        Discipline::Traditional => Ok(Mode::TraditionalSparring),
        Discipline::Breaking
        | Discipline::PowerMeter
        | Discipline::ChildPower
        | Discipline::SpecialTechnique => Err(SetupMapError::ScoredDivision),
    }
}

fn rule_set(d: &Division) -> RuleSet {
    match d.discipline {
        Discipline::Sparring(SparringVariant::FullLight) => RuleSet::FullLight,
        Discipline::Sparring(SparringVariant::LightLow) => RuleSet::LightLow,
        _ => RuleSet::Standard,
    }
}

/// The queue travels to offline mats as seq, without the secretary document.
/// Reserve a bit above all legal category counts for an explicitly ordered day.
/// Keep the low bits consecutive and sortable, including in SQLite.
pub const EXPLICIT_ORDER: u32 = 1 << 30;

/// Honour the secretary's full running order, otherwise use programme blocks.
pub fn queue_order(d: &Division) -> (u8, u8, u32, champ_core::DivisionId) {
    let day = d
        .code
        .as_deref()
        .filter(|s| s.len() == 5 && s.bytes().all(|b| b.is_ascii_digit()))
        .map_or(1, |s| (s.as_bytes()[0] - b'0').max(1));
    let block = match d.discipline {
        Discipline::Tul => 0,
        Discipline::Sparring(_) | Discipline::Traditional => 1,
        _ => 2,
    };
    if d.seq & EXPLICIT_ORDER != 0 {
        (day, 0, d.seq & !EXPLICIT_ORDER, d.id)
    } else {
        (day, block, d.seq, d.id)
    }
}

/// Category title with the discipline, including when a custom title is set.
pub fn category_label(d: &Division, lang: Lang) -> String {
    with_code(d, category_title(d, lang))
}

/// The same title without the public code, for screens with a separate code field.
pub fn category_title(d: &Division, lang: Lang) -> String {
    label(d, lang, true)
}

fn programme(d: &Division, lang: Lang) -> &'static str {
    match (d.mode, d.discipline, lang) {
        (champ_core::Mode::Team, Discipline::Tul, Lang::Ru) => "Командный туль",
        (champ_core::Mode::Team, Discipline::Sparring(_), Lang::Ru) => "Командный спарринг",
        (champ_core::Mode::Team, Discipline::Tul, Lang::En) => "Team tul",
        (champ_core::Mode::Team, Discipline::Sparring(_), Lang::En) => "Team sparring",
        (_, Discipline::Sparring(SparringVariant::FullLight), Lang::Ru) => "Спарринг (фул-лайт)",
        (_, Discipline::Sparring(SparringVariant::LightLow), Lang::Ru) => "Спарринг (лайт-лоу)",
        (_, Discipline::Sparring(SparringVariant::FullLight), Lang::En) => "Sparring (full light)",
        (_, Discipline::Sparring(SparringVariant::LightLow), Lang::En) => "Sparring (light low)",
        _ => discipline_text(d.discipline, lang),
    }
}

/// The category on the hall's board: `d.name` when set, else as `category_label` without the
/// discipline, which the spectators see for themselves (spec 7).
pub fn board_category(d: &Division, lang: Lang) -> String {
    with_code(d, label(d, lang, false))
}

fn with_code(d: &Division, label: String) -> String {
    d.code
        .as_ref()
        .map_or_else(|| label.clone(), |code| format!("{code} · {label}"))
}

fn label(d: &Division, lang: Lang, with_discipline: bool) -> String {
    if let Some(name) = d.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        // Keep custom subgroup/festival names. Move the standalone discipline in
        // older titles to the front without changing what is stored in the draw.
        let name = name
            .replace("гып", "гуп")
            .replace("Гып", "Гуп")
            .replace("ГЫП", "ГУП");
        if !with_discipline {
            return name;
        }
        let title = programme(d, lang);
        let short = discipline_text(d.discipline, lang);
        let legacy = match d.discipline {
            Discipline::PowerMeter => "Силомер",
            Discipline::ChildPower => "Детская сила",
            _ => "",
        };
        let separators = [' ', ',', '·', '—', '–', ':'];
        for tag in [title, short, legacy].into_iter().filter(|s| !s.is_empty()) {
            let lower = tag.to_lowercase();
            for (index, _) in name.char_indices() {
                let Some(word) = name.get(index..index + tag.len()) else {
                    continue;
                };
                if word.to_lowercase() != lower {
                    continue;
                }
                let head = &name[..index];
                let tail = &name[index + tag.len()..];
                if head.ends_with(char::is_alphanumeric) || tail.starts_with(char::is_alphanumeric)
                {
                    continue;
                }
                if index == 0 && title == tag {
                    return name;
                }
                // Ignore a parenthesis pair around the discipline, and only
                // remove a stand-alone hyphen. In "-52 kg" the sign is meaningful.
                let (head, tail) = match (
                    head.trim_end().strip_suffix('('),
                    tail.trim_start().strip_prefix(')'),
                ) {
                    (Some(before), Some(after)) => (before, after),
                    _ => (head, tail),
                };
                let before = head.trim_end_matches(separators);
                let after = tail.trim_start_matches(separators);
                let before = before.strip_suffix('-').unwrap_or(before).trim_end();
                let after = after.strip_prefix("- ").unwrap_or(after).trim_start();
                return [title, before, after]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
            }
        }
        return format!("{title} · {name}");
    }
    let mut parts: Vec<String> = Vec::new();
    if with_discipline {
        parts.push(programme(d, lang).to_string());
    }
    if let Some(sex) = d.sex {
        parts.push(sex_text(sex, d.age.as_ref(), lang).to_string());
    }
    if let Some(age) = &d.age {
        parts.push(age_text(age, lang));
    }
    if let Some(qual) = &d.qual {
        parts.push(qual_range_text(qual, lang));
    }
    if let Some(weight) = d.weight.as_ref().filter(|_| d.discipline.needs_weight()) {
        parts.push(weight_text(weight, lang));
    }
    parts.retain(|p| !p.is_empty());
    parts.join(", ")
}

fn sex_text(sex: Sex, age: Option<&AgeRange>, lang: Lang) -> &'static str {
    let is_youth =
        age.is_some_and(|a| a.to.is_some_and(|to| to <= 13 || (a.from < 14 && to <= 14)));
    let is_junior = age.is_some_and(|a| !is_youth && a.to.is_some_and(|to| to <= 17));
    match (sex, lang, is_youth, is_junior) {
        (Sex::Male, Lang::Ru, true, _) => "Юноши",
        (Sex::Female, Lang::Ru, true, _) => "Девушки",
        (Sex::Male, Lang::Ru, false, true) => "Юниоры",
        (Sex::Female, Lang::Ru, false, true) => "Юниорки",
        (Sex::Male, Lang::Ru, _, _) => "Мужчины",
        (Sex::Female, Lang::Ru, _, _) => "Женщины",
        (Sex::Male, Lang::En, true, _) => "Boys",
        (Sex::Female, Lang::En, true, _) => "Girls",
        (Sex::Male, Lang::En, false, true) => "Junior men",
        (Sex::Female, Lang::En, false, true) => "Junior women",
        (Sex::Male, Lang::En, _, _) => "Men",
        (Sex::Female, Lang::En, _, _) => "Women",
    }
}

fn age_text(age: &AgeRange, lang: Lang) -> String {
    let unit = match lang {
        Lang::Ru => "лет",
        Lang::En => "y",
    };
    match age.to {
        Some(to) if to == age.from => format!("{} {unit}", age.from),
        Some(to) => format!("{}-{} {unit}", age.from, to),
        None => format!("{}+ {unit}", age.from),
    }
}

fn qual_text(q: Qualification, lang: Lang) -> String {
    match (q.kind(), lang) {
        (QualKind::Gup(n), Lang::Ru) => format!("{n} гуп"),
        (QualKind::Dan(n), Lang::Ru) => format!("{n} дан"),
        (QualKind::Gup(n), Lang::En) => format!("{n} gup"),
        (QualKind::Dan(n), Lang::En) => format!("{n} dan"),
    }
}

fn qual_range_text(r: &QualRange, lang: Lang) -> String {
    let (from_word, to_word) = match lang {
        Lang::Ru => ("от", "до"),
        Lang::En => ("from", "to"),
    };
    match (r.from, r.to) {
        (Some(a), Some(b)) if a == b => qual_text(a, lang),
        (Some(a), Some(b)) => format!("{} - {}", qual_text(a, lang), qual_text(b, lang)),
        (Some(a), None) => format!("{from_word} {}", qual_text(a, lang)),
        (None, Some(b)) => format!("{to_word} {}", qual_text(b, lang)),
        (None, None) => String::new(),
    }
}

/// Kilograms with up to three decimals, a comma in Russian.
fn kg_text(grams: u32, lang: Lang) -> String {
    let whole = grams / 1000;
    let frac = grams % 1000;
    if frac == 0 {
        return whole.to_string();
    }
    let sep = if lang == Lang::Ru { ',' } else { '.' };
    let digits = format!("{frac:03}");
    format!("{whole}{sep}{}", digits.trim_end_matches('0'))
}

fn weight_text(w: &WeightClass, lang: Lang) -> String {
    let kg = match lang {
        Lang::Ru => "кг",
        Lang::En => "kg",
    };
    match (w.over, w.upto) {
        (Some(o), Some(u)) => format!(
            "{}-{} {kg}",
            kg_text(o.as_grams(), lang),
            kg_text(u.as_grams(), lang)
        ),
        (None, Some(u)) => {
            let word = if lang == Lang::Ru { "до" } else { "up to" };
            format!("{word} {} {kg}", kg_text(u.as_grams(), lang))
        }
        (Some(o), None) => {
            let word = if lang == Lang::Ru {
                "свыше"
            } else {
                "over"
            };
            format!("{word} {} {kg}", kg_text(o.as_grams(), lang))
        }
        (None, None) => String::new(),
    }
}

fn discipline_text(disc: Discipline, lang: Lang) -> &'static str {
    match (disc, lang) {
        (Discipline::Sparring(_), Lang::Ru) => "Спарринг",
        (Discipline::Tul, Lang::Ru) => "Туль",
        (Discipline::Traditional, Lang::Ru) => "Традиционный спарринг",
        (Discipline::Breaking, Lang::Ru) => "Разбивание",
        (Discipline::PowerMeter, Lang::Ru) => "Сила удара",
        (Discipline::ChildPower, Lang::Ru) => "Детская сила удара",
        (Discipline::SpecialTechnique, Lang::Ru) => "Спецтехника",
        (Discipline::Sparring(_), Lang::En) => "Sparring",
        (Discipline::Tul, Lang::En) => "Tul",
        (Discipline::Traditional, Lang::En) => "Traditional sparring",
        (Discipline::Breaking, Lang::En) => "Breaking",
        (Discipline::PowerMeter, Lang::En) => "Power meter",
        (Discipline::ChildPower, Lang::En) => "Child power",
        (Discipline::SpecialTechnique, Lang::En) => "Special technique",
    }
}

/// Red is the upper slot of the bracket's pair.
pub fn bout_setup(
    d: &Division,
    b: &Bracket,
    key: BoutKey,
    roster: &Roster,
    lang: Lang,
) -> Result<BoutSetup, SetupMapError> {
    let mode = device_mode(d)?;
    let (Some(red), Some(blue)) = b.bout_entrants(key)? else {
        return Err(SetupMapError::BoutNotReady);
    };
    let number = b.bout(key)?.number;
    let bout_number =
        u16::try_from(number).map_err(|_| SetupMapError::BoutNumberTooLarge(number))?;

    // The device wants five rounds for a team sparring, so its fallback is the team preset.
    let fallback: RoundPreset = if mode == Mode::TeamSparring {
        TEAM_ROUND_PRESETS[0]
    } else {
        ROUND_PRESETS[0]
    };
    let mut setup = BoutSetup::sparring(fallback)
        .with_mode(mode)
        .with_rules(rule_set(d))
        .with_tuls(match b.tuls_for(key, d.tuls_at(b, key))? {
            TulsPerMeeting::One => 1,
            TulsPerMeeting::Two => 2,
        });
    if let Some(rr) = d.round_rules_at(b, key) {
        setup.round_seconds = rr.round_seconds;
        setup.rounds = rr.rounds;
        setup.break_seconds = rr.break_seconds;
    }
    setup.red = roster.participant(red);
    setup.blue = roster.participant(blue);
    setup.category = category_label(d, lang);
    setup.bout_number = bout_number;
    setup.validate()?;
    Ok(setup)
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_bout::Engine;
    use champ_core::{
        draw, Affiliation, AthleteEntry, CategoryId, Delegation, DelegationId, DivisionEntry,
        DivisionEntryId, DivisionFormat, DivisionId, DrawEntrant, DrawMode, EntryId,
        Participant as CoreParticipant, Reporting, RoundRules, SparringTieBreak, TulFormat, Weight,
    };

    fn division(mode: champ_core::Mode, discipline: Discipline, ids: &[i64]) -> Division {
        Division {
            id: DivisionId(1),
            code: None,
            name: Some("Cadets".into()),
            source_category: Some(CategoryId(1)),
            mode,
            discipline,
            sex: Some(Sex::Male),
            age: Some(AgeRange {
                from: 12,
                to: Some(13),
            }),
            qual: None,
            weight: Some(WeightClass {
                over: Some(Weight::kg(30)),
                upto: Some(Weight::grams(35_500)),
            }),
            round_rules: None,
            format: DivisionFormat::Bracket,
            reporting: Reporting::NonReporting,
            stage_format: None,
            tuls_per_meeting: TulsPerMeeting::One,
            tul_format: TulFormat::Standard,
            scored_format: None,
            third_place_match: false,
            entrants: ids
                .iter()
                .map(|&i| DivisionEntry {
                    id: DivisionEntryId(i),
                    participant: CoreParticipant::Athlete(EntryId(i)),
                    draw_number: None,
                })
                .collect(),
            seq: 0,
        }
    }

    fn sparring(ids: &[i64]) -> Division {
        division(
            champ_core::Mode::Individual,
            Discipline::Sparring(SparringVariant::Standard),
            ids,
        )
    }

    #[test]
    fn public_code_is_displayed_without_replacing_name_or_internal_id() {
        let mut d = sparring(&[1, 2]);
        let id = d.id;
        let name = d.name.clone();
        d.code = Some("20307".into());
        assert_eq!(category_label(&d, Lang::En), "20307 · Sparring · Cadets");
        assert_eq!(board_category(&d, Lang::Ru), "20307 · Cadets");
        assert_eq!(d.id, id);
        assert_eq!(d.name, name);
        let mut old = serde_json::to_value(&d).unwrap();
        old.as_object_mut().unwrap().remove("code");
        let old: Division = serde_json::from_value(old).unwrap();
        assert!(old.code.is_none());
        assert_eq!(category_label(&old, Lang::En), "Sparring · Cadets");
    }

    fn bracket(ids: &[i64]) -> Bracket {
        let entrants: Vec<DrawEntrant> = ids
            .iter()
            .map(|&i| DrawEntrant {
                id: DivisionEntryId(i),
                key: None,
                seed: None,
            })
            .collect();
        draw(&entrants, DrawMode::Spread, 1).unwrap().0
    }

    fn empty_roster(d: &Division) -> Roster {
        Roster::build(d, &[], &[], &[])
    }

    const FINAL: BoutKey = BoutKey::Main { round: 1, pair: 0 };

    fn final_setup(d: &Division) -> Result<BoutSetup, SetupMapError> {
        let b = bracket(&[1, 2]);
        bout_setup(d, &b, FINAL, &empty_roster(d), Lang::En)
    }

    #[test]
    fn every_discipline_maps_to_its_mode() {
        use champ_core::Mode as M;
        let standard = Discipline::Sparring(SparringVariant::Standard);
        let cases = [
            (M::Individual, standard, Mode::Sparring),
            (M::Team, standard, Mode::TeamSparring),
            (M::Individual, Discipline::Tul, Mode::Tul),
            (M::Team, Discipline::Tul, Mode::TeamTul),
            (M::Pair, Discipline::Traditional, Mode::TraditionalSparring),
        ];
        for (mode, discipline, expected) in cases {
            let d = division(mode, discipline, &[1, 2]);
            assert_eq!(device_mode(&d), Ok(expected));
            let setup = final_setup(&d).unwrap();
            assert_eq!(setup.mode, expected);
            assert!(Engine::new(setup).is_ok(), "{expected:?}");
        }
    }

    #[test]
    fn explicit_queue_can_put_junior_sparring_before_later_tul() {
        let mut tul = division(champ_core::Mode::Individual, Discipline::Tul, &[1, 2]);
        let mut sparring = tul.clone();
        sparring.discipline = Discipline::Sparring(SparringVariant::Standard);
        tul.seq = 3;
        sparring.seq = 2;
        assert!(queue_order(&tul) < queue_order(&sparring));
        tul.seq |= EXPLICIT_ORDER;
        sparring.seq |= EXPLICIT_ORDER;
        assert!(queue_order(&sparring) < queue_order(&tul));
        sparring.code = Some("20101".into());
        assert!(queue_order(&tul) < queue_order(&sparring));
    }

    #[test]
    fn rule_set_follows_the_variant() {
        let d = division(
            champ_core::Mode::Individual,
            Discipline::Sparring(SparringVariant::LightLow),
            &[1, 2],
        );
        let setup = final_setup(&d).unwrap();
        assert_eq!(setup.rules, RuleSet::LightLow);
        assert!(Engine::new(setup).is_ok());
    }

    #[test]
    fn scored_division_has_no_setup() {
        for discipline in [
            Discipline::Breaking,
            Discipline::PowerMeter,
            Discipline::ChildPower,
            Discipline::SpecialTechnique,
        ] {
            let d = division(champ_core::Mode::Individual, discipline, &[1, 2]);
            assert_eq!(device_mode(&d), Err(SetupMapError::ScoredDivision));
            assert_eq!(final_setup(&d), Err(SetupMapError::ScoredDivision));
        }
    }

    #[test]
    fn bye_is_not_ready() {
        let d = sparring(&[1, 2, 3]);
        let b = bracket(&[1, 2, 3]);
        let mut seen_not_ready = false;
        for pair in 0..2 {
            let key = BoutKey::Main { round: 2, pair };
            if let (Some(_), None) | (None, Some(_)) = b.bout_entrants(key).unwrap() {
                assert_eq!(
                    bout_setup(&d, &b, key, &empty_roster(&d), Lang::En),
                    Err(SetupMapError::BoutNotReady)
                );
                seen_not_ready = true;
            }
        }
        assert!(seen_not_ready);
    }

    #[test]
    fn red_is_the_upper_slot() {
        let d = sparring(&[1, 2]);
        let b = bracket(&[1, 2]);
        let (upper, lower) = b.bout_entrants(FINAL).unwrap();
        let entry = |id: i64, name: &str| AthleteEntry {
            id: EntryId(id),
            delegation_id: DelegationId(1),
            full_name: name.into(),
            sex: Sex::Male,
            birth_date: None,
            sport_rank: None,
            tech_qual: None,
            tul_qual: None,
            weight: None,
            weight_text: String::new(),
            affiliation: Affiliation::default(),
            is_judge: false,
            document: None,
            source_file: None,
            disciplines: Default::default(),
        };
        let delegation = Delegation {
            id: DelegationId(1),
            name: "Delegation".into(),
            affiliation: Affiliation {
                federation: String::new(),
                region: "Region".into(),
                ..Affiliation::default()
            },
        };
        let roster = Roster::build(&d, &[entry(1, "One"), entry(2, "Two")], &[], &[delegation]);
        let setup = bout_setup(&d, &b, FINAL, &roster, Lang::En).unwrap();
        let name = |id: Option<DivisionEntryId>| {
            if id == Some(DivisionEntryId(1)) {
                "One"
            } else {
                "Two"
            }
        };
        assert_eq!(setup.red.name, name(upper));
        assert_eq!(setup.blue.name, name(lower));
        assert_ne!(setup.red.name, setup.blue.name);
        assert_eq!(setup.red.club, "Region");
        assert_eq!(roster.participant(DivisionEntryId(99)).name, "—");
        assert_eq!(roster.participant(DivisionEntryId(99)).club, "");
    }

    #[test]
    fn round_rules_reach_the_setup() {
        let mut d = sparring(&[1, 2]);
        d.round_rules = Some(RoundRules {
            round_seconds: 90,
            break_seconds: 30,
            rounds: 2,
            tie_break: SparringTieBreak::default(),
        });
        let setup = final_setup(&d).unwrap();
        assert_eq!(
            (setup.round_seconds, setup.rounds, setup.break_seconds),
            (90, 2, 30)
        );
        let plain = final_setup(&sparring(&[1, 2])).unwrap();
        assert_eq!((plain.round_seconds, plain.rounds), (120, 2));
    }

    #[test]
    fn stage_format_sparring_can_override_the_default_preset_for_the_final() {
        let mut d = sparring(&[1, 2]);
        d.stage_format = Some(
            champ_core::StageSchedule::new(vec![champ_core::StageFormat::Sparring {
                from: champ_core::StageFrom::LastRounds,
                count: 1,
                rounds: 1,
                round_seconds: 90,
            }])
            .unwrap(),
        );
        let setup = final_setup(&d).unwrap();
        assert_eq!(
            (setup.round_seconds, setup.rounds, setup.break_seconds),
            (90, 1, 60)
        );
    }

    #[test]
    fn tuls_per_meeting_comes_from_the_division() {
        let mut d = division(champ_core::Mode::Individual, Discipline::Tul, &[1, 2]);
        d.tuls_per_meeting = TulsPerMeeting::Two;
        assert_eq!(final_setup(&d).unwrap().tuls_per_meeting, 2);
    }

    #[test]
    fn bout_number_70000_is_refused() {
        let d = sparring(&[1, 2]);
        let mut b = bracket(&[1, 2]);
        b.bouts.get_mut(&FINAL).unwrap().number = 70_000;
        assert_eq!(
            bout_setup(&d, &b, FINAL, &empty_roster(&d), Lang::En),
            Err(SetupMapError::BoutNumberTooLarge(70_000))
        );
    }

    #[test]
    fn label_adds_discipline_to_the_custom_name() {
        let d = sparring(&[1, 2]);
        assert_eq!(category_label(&d, Lang::Ru), "Спарринг · Cadets");
        assert_eq!(final_setup(&d).unwrap().category, "Sparring · Cadets");
    }

    #[test]
    fn a_custom_tul_title_uses_the_discipline_once() {
        let mut d = division(champ_core::Mode::Individual, Discipline::Tul, &[1, 2]);
        d.code = Some("10110".into());
        d.name = Some("Первенство. Юниоры 14–17 лет · от 1 дана".into());
        assert_eq!(
            category_label(&d, Lang::Ru),
            "10110 · Туль · Первенство. Юниоры 14–17 лет · от 1 дана"
        );
        d.name = Some("ТУЛЬ — юниоры".into());
        assert_eq!(category_label(&d, Lang::Ru), "10110 · ТУЛЬ — юниоры");
        d.name = Some("Юниоры 14–17 лет · 6 гып · туль".into());
        assert_eq!(
            category_label(&d, Lang::Ru),
            "10110 · Туль · Юниоры 14–17 лет · 6 гуп"
        );
        assert!(d.name.as_ref().unwrap().ends_with("гып · туль"));
    }

    #[test]
    fn custom_titles_preserve_weight_signs_and_normalize_legacy_labels() {
        let mut d = sparring(&[1, 2]);
        d.name = Some("Юниоры · Спарринг -52 кг".into());
        assert_eq!(category_title(&d, Lang::Ru), "Спарринг · Юниоры · -52 кг");
        d.discipline = Discipline::Tul;
        d.name = Some("Юниоры (туль)".into());
        assert_eq!(category_title(&d, Lang::Ru), "Туль · Юниоры");
        d.discipline = Discipline::PowerMeter;
        d.name = Some("Силомер · Юноши".into());
        assert_eq!(category_title(&d, Lang::Ru), "Сила удара · Юноши");
    }

    #[test]
    fn board_category_has_no_discipline() {
        let mut d = sparring(&[1, 2]);
        assert_eq!(board_category(&d, Lang::Ru), "Cadets");
        d.name = None;
        assert_eq!(board_category(&d, Lang::Ru), "Юноши, 12-13 лет, 30-35,5 кг");
    }

    #[test]
    fn label_is_built_when_unnamed() {
        let mut d = sparring(&[1, 2]);
        d.name = None;
        assert_eq!(
            category_label(&d, Lang::En),
            "Sparring, Boys, 12-13 y, 30-35.5 kg"
        );
        assert_eq!(
            category_label(&d, Lang::Ru),
            "Спарринг, Юноши, 12-13 лет, 30-35,5 кг"
        );
    }
}
