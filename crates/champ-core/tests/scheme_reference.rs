//! Reads `legacy/reference-data/twdages.tsv` (committed, no personal data).

mod support;

use champ_core::{Discipline, Mode, SparringVariant, Weight, WeightClass};
use support::legacy_tsv::{parse_attrs, parse_nodes, read_cp1251_or_utf8, scheme_from_nodes};
use support::repo_root;

#[test]
fn real_2025_scheme_loads_and_validates() {
    let text = read_cp1251_or_utf8(&repo_root().join("legacy/reference-data/twdages.tsv")).unwrap();
    let nodes = parse_nodes(&text);
    let s = scheme_from_nodes(&nodes, 3256);
    assert_eq!(s.name, "Модель ЧиП РМ 2025");
    assert_eq!(s.age_groups.len(), 30);
    // leaves of the 173/176/172 tree, counted from the file
    assert_eq!(
        s.age_groups
            .iter()
            .map(|g| g.categories.len())
            .sum::<usize>(),
        340
    );
    assert_eq!(s.validate(), Ok(()));
    for g in &s.age_groups {
        assert_eq!(g.mode, Mode::Individual);
    }
}

#[test]
fn weight_chain_from_siblings() {
    // 171 -> 173 -> 176(prg=0) -> 172: «до 30», «до 36», «свыше 54», «до 54» (shuffled order)
    let nodes = parse_nodes(
        "Id\tUpId\tType\tSeq\tAttr\n\
         1\t0\t170\t1\tname=s\\n\n\
         2\t1\t178\t1\tmode=0\\n\n\
         3\t2\t171\t1\tname=a\\nsex=0\\nagefrom=10\\nageto=11\\n\n\
         4\t3\t173\t1\tdanfrom=0\\ndanto=5\\n\n\
         5\t4\t176\t1\tprg=0\\n\n\
         6\t5\t172\t1\tabove=0\\nweight=30\\n\n\
         7\t5\t172\t2\tabove=0\\nweight=36\\n\n\
         8\t5\t172\t3\tabove=1\\nweight=54\\n\n\
         9\t5\t172\t4\tabove=0\\nweight=54\\n",
    );
    let s = scheme_from_nodes(&nodes, 1);
    let w: Vec<_> = s.age_groups[0]
        .categories
        .iter()
        .map(|c| c.weight.unwrap())
        .collect();
    assert_eq!(
        w,
        vec![
            WeightClass {
                over: None,
                upto: Some(Weight::kg(30))
            },
            WeightClass {
                over: Some(Weight::kg(30)),
                upto: Some(Weight::kg(36))
            },
            WeightClass {
                over: Some(Weight::kg(36)),
                upto: Some(Weight::kg(54))
            },
            WeightClass {
                over: Some(Weight::kg(54)),
                upto: None
            }
        ]
    );
    assert_eq!(
        s.age_groups[0].categories[0].discipline,
        Discipline::Sparring(SparringVariant::Standard)
    );
}

#[test]
fn attr_parser_accepts_crlf_and_literal_backslash_n() {
    let crlf = parse_attrs("a=1\r\nb=2");
    let literal = parse_attrs("a=1\\nb=2\\n");
    let mixed = parse_attrs("a=1\r\\nb=2\r\\n");
    assert_eq!(crlf.len(), 2);
    assert_eq!(crlf, literal);
    assert_eq!(literal, mixed);
    assert_eq!(mixed["b"], "2");
    // the real file mixes CR with the literal \n, and ends each record with CRLF
    let nodes = parse_nodes("Id\tUpId\tType\tSeq\tAttr\r\n1\t0\t170\t1\ta=1\r\\nb=2\r\\n\r\n");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].attrs, mixed);
}

#[test]
fn last_duplicate_key_wins() {
    let n = parse_nodes("Id\tUpId\tType\tSeq\tAttr\n1\t0\t170\t1\ta=1\\na=2\\n");
    assert_eq!(n[0].attrs["a"], "2");
}
