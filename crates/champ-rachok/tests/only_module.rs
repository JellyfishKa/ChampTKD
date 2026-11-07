//! Spec 6.1: no other crate knows the bytes.
use std::path::Path;

fn visit(dir: &Path, f: &mut dyn FnMut(&Path, &str)) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            visit(&path, f);
        } else if path.extension().is_some_and(|e| e == "rs") {
            if let Ok(text) = std::fs::read_to_string(&path) {
                f(&path, &text);
            }
        }
    }
}

#[test]
fn no_other_crate_names_a_start_byte() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut hits = vec![];
    for dir in [
        "crates/champ-bout/src",
        "crates/champ-core/src",
        "crates/champ-store/src",
        "crates/champ-mat/src",
        "apps/desktop/src-tauri/src",
    ] {
        visit(&root.join(dir), &mut |path, text| {
            for needle in ["0xB0", "0xB1", "0xB2", "0xB3", "0xB6", "0xBC"] {
                if text.contains(needle) {
                    hits.push(format!("{}: {needle}", path.display()));
                }
            }
        });
    }
    assert!(hits.is_empty(), "{hits:#?}");
}
