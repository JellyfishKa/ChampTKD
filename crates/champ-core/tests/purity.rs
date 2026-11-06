use std::fs;
use std::path::{Path, PathBuf};

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn src_files() -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut out);
    assert!(!out.is_empty());
    out
}

#[test]
fn core_has_no_io() {
    for file in src_files() {
        let text = fs::read_to_string(&file).unwrap();
        for banned in ["std::time", "std::fs", "std::env"] {
            assert!(
                !text.contains(banned),
                "{} contains {banned}",
                file.display()
            );
        }
    }
}

#[test]
fn yo_folding_lives_only_in_text_rs() {
    // Char literals and one-letter string literals; the letter inside longer strings is fine.
    let needles = ["'\u{451}'", "'\u{401}'", "\"\u{451}\"", "\"\u{401}\""];
    for file in src_files() {
        if file.file_name().is_some_and(|n| n == "text.rs") {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap();
        for needle in needles {
            assert!(
                !text.contains(needle),
                "{} contains {needle}",
                file.display()
            );
        }
    }
}
