#![allow(dead_code)]

use std::path::PathBuf;

pub mod legacy_tsv;

pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
