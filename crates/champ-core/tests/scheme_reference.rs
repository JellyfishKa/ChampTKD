//! Reads `legacy/reference-data/twdages.tsv` (committed, no personal data).

mod support;

use champ_core::{
    Date, Discipline, Mode, Qualification, Sex, SparringVariant, Weight, WeightClass,
};
use support::legacy_tsv::{
    entries_from_contest, legacy_group_attrs, legacy_placements, parse_attrs, parse_matches,
    parse_nodes, read_cp1251_or_utf8, scheme_from_nodes,
};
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

/// Invented rows: on a machine without the dump nothing else runs the contest loader.
#[test]
fn contest_loader_reads_invented_rows() {
    // 41146 is 2012-08-25 (docs/legacy/01-database.md); a group under a mat counts; node 99 hangs
    // off a deleted parent.
    let nodes = parse_nodes(
        "Id\tUpId\tType\tSeq\tAttr\n\
         1\t0\t111\t1\tname=c\\n\n\
         2\t1\t115\t1\tname=z\\n\n\
         3\t2\t112\t1\tname=d\\nregion=R\\n\n\
         4\t3\t113\t1\tname=Тестов Тёст\\nsex=1\\nage=41146\\ntqual=4\\ntpqual=6\\ncat=47,5\\nspar=1\\nvirek=1\\ntul=0\\n\n\
         5\t3\t113\t2\tname=b\\nsex=0\\ncat=70+\\ntul=1\\ntech=1\\n\n\
         6\t3\t113\t3\tname=e\\ncat=нет\\n\n\
         7\t3\t113\t4\tname=f\\ncat=56\\n\n\
         8\t3\t113\t5\tname=g\\n\n\
         10\t1\t116\t1\tname=y\\n\n\
         11\t10\t200\t1\tname=m\\n\n\
         12\t11\t117\t1\tsex=1\\nagefrom=10\\ndanfrom=2\\nweightfrom=30\\nweightto=36\\n\n\
         13\t12\t180\t1\torderlink=4\\n\n\
         99\t98\t180\t1\torderlink=5\\n\n",
    );
    let (delegations, entries) = entries_from_contest(&nodes, 1);
    assert_eq!(delegations.len(), 1);
    assert_eq!(delegations[0].affiliation.region, "R");
    assert_eq!(entries.len(), 5);
    let e = &entries[0];
    assert_eq!(e.full_name, "Тестов Тёст");
    assert_eq!(e.sex, Sex::Female);
    assert_eq!(e.birth_date, Date::new(2012, 8, 25));
    assert_eq!(e.tech_qual, Qualification::from_index(4));
    assert_eq!(e.tul_qual, Qualification::from_index(6));
    assert_eq!(e.weight, Some(Weight::grams(47_500)));
    assert_eq!(e.weight_text, "47,5");
    assert_eq!(
        e.disciplines,
        [
            Discipline::Sparring(SparringVariant::Standard),
            Discipline::Breaking
        ]
        .into()
    );
    assert_eq!(entries[1].weight, Some(Weight::kg(70)));
    assert_eq!(entries[1].weight_text, "70+");
    assert_eq!(
        entries[1].disciplines,
        [Discipline::Tul, Discipline::SpecialTechnique].into()
    );
    assert_eq!(entries[2].weight, None);
    assert_eq!(entries[2].weight_text, "нет");
    assert_eq!(entries[3].weight, Some(Weight::kg(56)));
    assert_eq!(entries[4].weight, None);

    assert_eq!(legacy_placements(&nodes, 1), vec![(4, 12)]);
    let group = legacy_group_attrs(&nodes, 12);
    assert_eq!(group.sex, Some(Sex::Female));
    assert_eq!(
        group.discipline,
        Discipline::Sparring(SparringVariant::Standard)
    );
    assert_eq!(group.age.unwrap().to, None);
    assert_eq!(group.qual.unwrap().to, None);
    assert_eq!(
        group.weight,
        Some(WeightClass {
            over: Some(Weight::kg(30)),
            upto: Some(Weight::kg(36))
        })
    );

    let cells = parse_matches(
        "Id\tGrp\tLevel\tNumber\tNum\tOrderlink\tVictory\tPlace\tScore\tstrLevel\tstrNumber\r\n\
         9\t12\t2\t3\t4\t5\t1\t3\t0\t\t\r\n",
    );
    assert_eq!(cells.len(), 1);
    let c = &cells[0];
    assert_eq!(
        (
            c.grp,
            c.level,
            c.number,
            c.num,
            c.orderlink,
            c.victory,
            c.place
        ),
        (12, 2, 3, 4, 5, 1, 3)
    );
}
