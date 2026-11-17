#[allow(dead_code)]
#[path = "../tests/support/legacy_tsv.rs"]
mod legacy_tsv;

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text =
        legacy_tsv::read_cp1251_or_utf8(&root.join("legacy/reference-data/twdages.tsv")).unwrap();
    let nodes = legacy_tsv::parse_nodes(&text);
    let schemes: Vec<_> = nodes
        .iter()
        .filter(|node| node.node_type == 170)
        .map(|node| legacy_tsv::scheme_from_nodes(&nodes, node.id))
        .filter(|scheme| {
            !scheme.age_groups.is_empty()
                && scheme.id.0 != 2146
                && !scheme.name.to_lowercase().contains("тест")
        })
        .collect();
    let output = root.join("apps/desktop/src-tauri/src/secretary_templates.json");
    std::fs::write(output, serde_json::to_string_pretty(&schemes).unwrap()).unwrap();
    for scheme in schemes {
        println!(
            "{}: {} ({} groups)",
            scheme.id.0,
            scheme.name,
            scheme.age_groups.len()
        );
    }
}
