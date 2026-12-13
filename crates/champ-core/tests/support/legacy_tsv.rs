//! Test-only loader for the legacy node-tree TSV dumps (also used by the dump tests).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use champ_core::{
    Affiliation, AgeGroup, AgeGroupId, AgeRange, AthleteEntry, Category, CategoryId,
    CategoryScheme, Date, Delegation, DelegationId, Discipline, Division, DivisionId, EntryId,
    Mode, QualRange, Qualification, Reporting, RoundRules, SchemeId, Sex, SparringTieBreak,
    SparringVariant, TulFormat, TulsPerMeeting, Weight, WeightClass,
};

/// The local dump holds personal data, so its path comes from this variable alone.
pub fn dump_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("CHAMPTKD_LEGACY_DUMP")?);
    dir.is_dir().then_some(dir)
}

pub struct Node {
    pub id: i64,
    pub up_id: i64,
    pub node_type: u32,
    pub seq: i64,
    pub attrs: BTreeMap<String, String>,
}

/// Header `Id\tUpId\tType\tSeq\tAttr`. Records end at a real LF; inside `Attr` the entries are
/// separated by the literal two characters `\n`, by CR/LF, or by both. The last duplicate key wins.
pub fn parse_nodes(text: &str) -> Vec<Node> {
    text.split('\n')
        .skip(1)
        .filter_map(|line| {
            let line = line.trim_end_matches('\r');
            let mut f = line.splitn(5, '\t');
            let id = f.next()?.parse().ok()?;
            let up_id = f.next()?.parse().ok()?;
            let node_type = f.next()?.parse().ok()?;
            let seq = f.next()?.parse().ok()?;
            let attrs = parse_attrs(f.next().unwrap_or(""));
            Some(Node {
                id,
                up_id,
                node_type,
                seq,
                attrs,
            })
        })
        .collect()
}

/// Entries split on the literal `\n`, on CR, on LF or on any mix; the last duplicate key wins.
pub fn parse_attrs(raw: &str) -> BTreeMap<String, String> {
    raw.replace("\\n", "\n")
        .split(['\r', '\n'])
        .filter_map(|entry| entry.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// UTF-8 when the bytes are valid UTF-8, else Windows-1251.
pub fn read_cp1251_or_utf8(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => encoding_rs::WINDOWS_1251
            .decode(e.as_bytes())
            .0
            .into_owned(),
    })
}

fn num<T: std::str::FromStr>(n: &Node, key: &str) -> Option<T> {
    n.attrs.get(key)?.trim().parse().ok()
}

fn qual(n: &Node, key: &str) -> Option<Qualification> {
    Qualification::from_index(num(n, key)?)
}

struct Tree<'a> {
    children: BTreeMap<i64, Vec<&'a Node>>,
}

impl<'a> Tree<'a> {
    fn new(nodes: &'a [Node]) -> Tree<'a> {
        let mut children: BTreeMap<i64, Vec<&Node>> = BTreeMap::new();
        for n in nodes {
            children.entry(n.up_id).or_default().push(n);
        }
        for list in children.values_mut() {
            list.sort_by_key(|n| (n.seq, n.id));
        }
        Tree { children }
    }

    fn of(&self, up_id: i64, node_type: u32) -> impl Iterator<Item = &'a Node> + '_ {
        self.children
            .get(&up_id)
            .into_iter()
            .flatten()
            .copied()
            .filter(move |n| n.node_type == node_type)
    }
}

/// 170 -> scheme, 178.mode, 171 -> age group, 173/176/172 path -> categories.
pub fn scheme_from_nodes(nodes: &[Node], scheme_id: i64) -> CategoryScheme {
    let tree = Tree::new(nodes);
    let name = nodes
        .iter()
        .find(|n| n.id == scheme_id && n.node_type == 170)
        .and_then(|n| n.attrs.get("name").cloned())
        .unwrap_or_default();
    let mut age_groups = Vec::new();
    collect_groups(&tree, scheme_id, Mode::Individual, &mut age_groups);
    CategoryScheme {
        id: SchemeId(scheme_id),
        name,
        age_groups,
    }
}

/// A 171 takes the mode of its nearest 178 ancestor.
fn collect_groups(tree: &Tree, up_id: i64, mode: Mode, out: &mut Vec<AgeGroup>) {
    for n in tree.children.get(&up_id).into_iter().flatten().copied() {
        match n.node_type {
            178 => {
                let mode = match num::<u8>(n, "mode") {
                    Some(1) => Mode::Team,
                    Some(2) => Mode::Pair,
                    _ => Mode::Individual,
                };
                collect_groups(tree, n.id, mode, out);
            }
            171 => out.push(age_group(tree, n, mode)),
            _ => collect_groups(tree, n.id, mode, out),
        }
    }
}

fn age_group(tree: &Tree, n: &Node, mode: Mode) -> AgeGroup {
    let round_rules = match (num(n, "rtime"), num(n, "rout"), num(n, "rnou")) {
        (Some(round_seconds), Some(break_seconds), Some(rounds)) => Some(RoundRules {
            round_seconds,
            break_seconds,
            rounds,
            tie_break: SparringTieBreak::ExtraRoundThenFirstTechnique,
        }),
        _ => None,
    };
    let mut categories = Vec::new();
    // a 176 may also hang directly under the age group: then no qualification limits apply
    let open = QualRange {
        from: None,
        to: None,
    };
    programs(tree, n.id, open, mode, &mut categories);
    for q in tree.of(n.id, 173) {
        let range = QualRange {
            from: qual(q, "danfrom"),
            to: qual(q, "danto"),
        };
        programs(tree, q.id, range, mode, &mut categories);
    }
    AgeGroup {
        id: AgeGroupId(n.id),
        mode,
        name: n.attrs.get("name").cloned().unwrap_or_default(),
        sex: if num::<u8>(n, "sex") == Some(1) {
            Sex::Female
        } else {
            Sex::Male
        },
        age: AgeRange {
            from: num(n, "agefrom").unwrap_or(0),
            to: num(n, "ageto"),
        },
        round_rules,
        seq: u32::try_from(n.seq).unwrap_or(0),
        categories,
    }
}

/// One category per 176 under `parent_id`, or one per weight class when it has 172 children.
fn programs(
    tree: &Tree,
    parent_id: i64,
    range: QualRange,
    mode: Mode,
    categories: &mut Vec<Category>,
) {
    for p in tree.of(parent_id, 176) {
        let discipline = match (mode, num::<u8>(p, "prg")) {
            (Mode::Pair, _) => Discipline::Traditional,
            (_, Some(1)) => Discipline::Tul,
            (_, Some(2)) => Discipline::Breaking,
            (_, Some(3)) => Discipline::SpecialTechnique,
            _ => Discipline::Sparring(SparringVariant::Standard),
        };
        let weights: Vec<&Node> = tree.of(p.id, 172).collect();
        if discipline.needs_weight() && !weights.is_empty() {
            for (id, class) in weight_chain(&weights) {
                push(categories, id, discipline, range, Some(class));
            }
        } else {
            push(categories, p.id, discipline, range, None);
        }
    }
}

fn push(
    categories: &mut Vec<Category>,
    id: i64,
    discipline: Discipline,
    qual: QualRange,
    weight: Option<WeightClass>,
) {
    let seq = u32::try_from(categories.len() + 1).unwrap_or(u32::MAX);
    categories.push(Category::new(CategoryId(id), discipline, qual, weight, seq));
}

/// Sort by `(weight, above)`: «до W» comes before «свыше W». The first «до» opens the chain, each
/// next «до» starts where the previous one ended, «свыше W» is the open top class.
fn weight_chain(siblings: &[&Node]) -> Vec<(i64, WeightClass)> {
    let mut sorted: Vec<(u32, bool, i64)> = siblings
        .iter()
        .filter_map(|n| Some((num(n, "weight")?, num::<u8>(n, "above") == Some(1), n.id)))
        .collect();
    sorted.sort();
    let mut previous = None;
    sorted
        .into_iter()
        .map(|(kg, above, id)| {
            let class = if above {
                WeightClass {
                    over: Some(Weight::kg(kg)),
                    upto: None,
                }
            } else {
                WeightClass {
                    over: previous,
                    upto: Some(Weight::kg(kg)),
                }
            };
            previous = class.upto;
            (id, class)
        })
        .collect()
}

fn text(n: &Node, key: &str) -> String {
    n.attrs.get(key).cloned().unwrap_or_default()
}

fn flag(n: &Node, key: &str) -> bool {
    num::<u8>(n, key) == Some(1)
}

fn sex_of(n: &Node) -> Sex {
    if flag(n, "sex") {
        Sex::Female
    } else {
        Sex::Male
    }
}

fn affiliation(n: &Node) -> Affiliation {
    Affiliation {
        federation: String::new(),
        district: text(n, "areal"),
        region: text(n, "region"),
        department: text(n, "department"),
        club: text(n, "club"),
        city: String::new(),
        coach: text(n, "master"),
    }
}

/// Days since 1899-12-30, the Delphi `TDateTime` epoch.
fn date_from_serial(serial: i64) -> Option<Date> {
    // Days from 0000-03-01, the start of the proleptic era below, to the epoch.
    const EPOCH_FROM_ERA_START: i64 = 693_899;
    let z = serial + EPOCH_FROM_ERA_START;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    Date::new(
        i32::try_from(year).ok()?,
        u8::try_from(month).ok()?,
        u8::try_from(day).ok()?,
    )
}

/// "56" is 56 kg, "47,5" is 47 500 g, "70+" is 70 kg; anything else, "нет" or empty, is no weight.
fn parse_weight(raw: &str) -> Option<Weight> {
    let t = raw.trim().trim_end_matches('+');
    let (kg, fraction) = t.split_once(',').unwrap_or((t, ""));
    if fraction.len() > 3 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let kg: u32 = kg.parse().ok()?;
    let fraction_grams: u32 = format!("{fraction:0<3}").parse().ok()?;
    Some(Weight::grams(
        kg.checked_mul(1000)?.checked_add(fraction_grams)?,
    ))
}

fn disciplines(n: &Node) -> BTreeSet<Discipline> {
    [
        ("spar", Discipline::Sparring(SparringVariant::Standard)),
        ("tul", Discipline::Tul),
        ("virek", Discipline::Breaking),
        ("tech", Discipline::SpecialTechnique),
    ]
    .into_iter()
    .filter(|(key, _)| flag(n, key))
    .map(|(_, d)| d)
    .collect()
}

fn athlete_entry(n: &Node) -> AthleteEntry {
    let weight_text = text(n, "cat");
    AthleteEntry {
        id: EntryId(n.id),
        delegation_id: DelegationId(n.up_id),
        full_name: text(n, "name"),
        sex: sex_of(n),
        birth_date: num(n, "age").and_then(date_from_serial),
        sport_rank: None,
        tech_qual: qual(n, "tqual"),
        tul_qual: qual(n, "tpqual"),
        weight: parse_weight(&weight_text),
        weight_text,
        affiliation: affiliation(n),
        is_judge: flag(n, "judge"),
        document: None,
        source_file: None,
        disciplines: disciplines(n),
    }
}

/// Every node under `id`, parents first; nodes cut off from the contest are never reached.
fn descendants<'a>(tree: &Tree<'a>, id: i64, out: &mut Vec<&'a Node>) {
    for n in tree.children.get(&id).into_iter().flatten().copied() {
        out.push(n);
        descendants(tree, n.id, out);
    }
}

fn contest_nodes(nodes: &[Node], contest_id: i64) -> Vec<&Node> {
    let mut out = Vec::new();
    descendants(&Tree::new(nodes), contest_id, &mut out);
    out
}

/// 112 -> `Delegation`, 113 -> `AthleteEntry`.
pub fn entries_from_contest(
    nodes: &[Node],
    contest_id: i64,
) -> (Vec<Delegation>, Vec<AthleteEntry>) {
    let mut delegations = Vec::new();
    let mut entries = Vec::new();
    for n in contest_nodes(nodes, contest_id) {
        match n.node_type {
            112 => delegations.push(Delegation {
                id: DelegationId(n.id),
                name: text(n, "name"),
                affiliation: affiliation(n),
            }),
            113 => entries.push(athlete_entry(n)),
            _ => {}
        }
    }
    (delegations, entries)
}

/// Ids of the 117 nodes of a contest that hold no other 117.
pub fn legacy_groups(nodes: &[Node], contest_id: i64) -> Vec<i64> {
    let under_contest = contest_nodes(nodes, contest_id);
    let parents: BTreeSet<i64> = under_contest
        .iter()
        .filter(|n| n.node_type == 117)
        .map(|n| n.up_id)
        .collect();
    under_contest
        .iter()
        .filter(|n| n.node_type == 117 && !parents.contains(&n.id))
        .map(|n| n.id)
        .collect()
}

/// `(entry, group)`: each 180 under a leaf 117, through its `orderlink`.
pub fn legacy_placements(nodes: &[Node], contest_id: i64) -> Vec<(i64, i64)> {
    let groups: BTreeSet<i64> = legacy_groups(nodes, contest_id).into_iter().collect();
    contest_nodes(nodes, contest_id)
        .iter()
        .filter(|n| n.node_type == 180 && groups.contains(&n.up_id))
        .filter_map(|n| Some((num(n, "orderlink")?, n.up_id)))
        .collect()
}

/// The attributes of a group as a `Division` with no entrants. A missing limit is an open one.
pub fn legacy_group_attrs(nodes: &[Node], group_id: i64) -> Division {
    let Some(n) = nodes.iter().find(|n| n.id == group_id) else {
        panic!("no group {group_id}");
    };
    let discipline = match num::<u8>(n, "prg") {
        Some(1) => Discipline::Tul,
        Some(2) => Discipline::Breaking,
        Some(3) => Discipline::SpecialTechnique,
        _ => Discipline::Sparring(SparringVariant::Standard),
    };
    let over = n.attrs.get("weightfrom").and_then(|w| parse_weight(w));
    let upto = n.attrs.get("weightto").and_then(|w| parse_weight(w));
    Division {
        id: DivisionId(n.id),
        code: None,
        name: None,
        source_category: None,
        mode: match num::<u8>(n, "mode") {
            Some(1) => Mode::Team,
            Some(2) => Mode::Pair,
            _ => Mode::Individual,
        },
        discipline,
        sex: Some(sex_of(n)),
        age: Some(AgeRange {
            from: num(n, "agefrom").unwrap_or(0),
            to: num(n, "ageto"),
        }),
        qual: Some(QualRange {
            from: qual(n, "danfrom"),
            to: qual(n, "danto"),
        }),
        weight: (over.is_some() || upto.is_some()).then_some(WeightClass { over, upto }),
        round_rules: None,
        format: Division::format_for(discipline),
        reporting: Reporting::Reporting,
        stage_format: None,
        tuls_per_meeting: TulsPerMeeting::One,
        tul_format: TulFormat::Standard,
        scored_format: None,
        third_place_match: false,
        entrants: Vec::new(),
        seq: u32::try_from(n.seq).unwrap_or(0),
    }
}

/// One row of `twdmatch`; `orderlink` 0 is an empty cell.
pub struct MatchCell {
    pub grp: i64,
    pub level: u8,
    pub number: u32,
    pub num: u32,
    pub orderlink: i64,
    pub victory: u8,
    pub place: u32,
}

/// Header `Id, Grp, Level, Number, Num, Orderlink, Victory, Place, ...`, tab-separated. A record
/// that does not parse in full is dropped.
pub fn parse_matches(text: &str) -> Vec<MatchCell> {
    text.split('\n')
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.trim_end_matches('\r').split('\t').collect();
            Some(MatchCell {
                grp: f.get(1)?.parse().ok()?,
                level: f.get(2)?.parse().ok()?,
                number: f.get(3)?.parse().ok()?,
                num: f.get(4)?.parse().ok()?,
                orderlink: f.get(5)?.parse().ok()?,
                victory: f.get(6)?.parse().ok()?,
                place: f.get(7)?.parse().ok()?,
            })
        })
        .collect()
}
