//! Shared helpers for the end-to-end tests.

use photon_benchmark::corpus::random_bytes;
use std::path::{Path, PathBuf};

/// A fresh, empty scratch directory unique to `name`.
pub fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("photonbridge-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

/// A small project-like tree: text, binary, an empty file, nested folders and
/// a non-ASCII name. Returns `(relative path, content)` for every file.
pub fn write_tree(root: &Path) -> Vec<(String, Vec<u8>)> {
    let files: Vec<(String, Vec<u8>)> = vec![
        ("README.md".into(), b"# Sample project\n\nSent over light.\n".repeat(40)),
        ("src/main.rs".into(), b"fn main() {\n    println!(\"hello\");\n}\n".repeat(300)),
        ("src/util/mod.rs".into(), b"pub fn add(a: u32, b: u32) -> u32 { a + b }\n".repeat(150)),
        ("assets/blob.bin".into(), random_bytes(150_000, 99)),
        ("assets/empty.dat".into(), Vec::new()),
        ("docs/r\u{e9}sum\u{e9} \u{2014} notes.txt".into(), "caf\u{e9} \u{2615}\n".repeat(200).into_bytes()),
    ];
    for (rel, data) in &files {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        std::fs::write(&p, data).expect("write");
    }
    std::fs::create_dir_all(root.join("empty-dir")).expect("mkdir");
    files
}

/// Assert that `received_root/<rel>` equals the original content for every file.
pub fn assert_tree(received_root: &Path, files: &[(String, Vec<u8>)]) {
    for (rel, data) in files {
        let got = std::fs::read(received_root.join(rel)).unwrap_or_else(|e| panic!("missing {rel}: {e}"));
        assert!(got == *data, "content of {rel} differs");
    }
}
