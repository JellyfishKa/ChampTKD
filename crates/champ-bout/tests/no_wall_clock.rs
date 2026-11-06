use std::fs;
use std::path::Path;

const FORBIDDEN: [&str; 6] = [
    "std::time",
    "Instant::now",
    "SystemTime",
    "std::thread",
    "std::fs",
    "std::net",
];

fn scan(dir: &Path, hits: &mut Vec<String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            scan(&path, hits);
        } else {
            let text = fs::read_to_string(&path).unwrap();
            for word in FORBIDDEN {
                if text.contains(word) {
                    hits.push(format!("{} contains {word}", path.display()));
                }
            }
        }
    }
}

#[test]
fn no_wall_clock_in_crate() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut hits = Vec::new();
    scan(&src, &mut hits);
    assert!(hits.is_empty(), "forbidden APIs in src: {hits:?}");
}
