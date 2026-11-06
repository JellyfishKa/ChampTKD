//! Test-only loader for the legacy node-tree TSV dumps (also used by the dump tests).

use std::collections::BTreeMap;
use std::path::Path;

use champ_core::{
    AgeGroup, AgeGroupId, AgeRange, Category, CategoryId, CategoryScheme, Discipline, Mode,
    QualRange, Qualification, RoundRules, SchemeId, Sex, SparringTieBreak, SparringVariant, Weight,
    WeightClass,
};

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
