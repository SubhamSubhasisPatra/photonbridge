//! Benchmark payloads.

use photon_protocol::splitmix64;
use std::path::{Path, PathBuf};

/// `n` incompressible bytes.
pub fn random_bytes(n: usize, seed: u64) -> Vec<u8> {
    let mut state = seed;
    let mut out = Vec::with_capacity(n + 8);
    while out.len() < n {
        out.extend_from_slice(&splitmix64(&mut state).to_le_bytes());
    }
    out.truncate(n);
    out
}

/// Larger files are skipped: in the cargo registry they are almost always
/// generated bindings or bundled assets, which are not what a source tree is
/// mostly made of.
const MAX_FILE: u64 = 256 << 10;

fn walk(dir: &Path, out: &mut Vec<PathBuf>, budget: &mut usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if *budget == 0 {
            return;
        }
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with('.') || name == "target" || name == "node_modules" {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&p) else { continue };
        if meta.is_dir() {
            walk(&p, out, budget);
        } else if meta.is_file() && meta.len() > 0 && meta.len() <= MAX_FILE {
            out.push(p);
            *budget -= 1;
        }
    }
}

/// A source-tree-like payload of about `target` bytes: real files taken from
/// `roots` (source code, manifests, documentation), returned as
/// `(relative path, content)`. Files are repeated under numbered directories
/// if the roots hold less than `target` bytes.
pub fn source_tree(roots: &[PathBuf], target: usize) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    let mut budget = 200_000usize;
    for r in roots {
        walk(r, &mut files, &mut budget);
    }
    one_version_per_crate(&mut files);
    // Deterministic shuffle, so that a sample spans many projects instead of
    // the alphabetically first few.
    let mut state = 0x5EED_C0DEu64;
    for i in (1..files.len()).rev() {
        let j = (splitmix64(&mut state) % (i as u64 + 1)) as usize;
        files.swap(i, j);
    }
    let mut out = Vec::new();
    let mut total = 0usize;
    let mut round = 0usize;
    while total < target && !files.is_empty() {
        for (i, p) in files.iter().enumerate() {
            if total >= target {
                break;
            }
            let Ok(mut data) = std::fs::read(p) else { continue };
            if total + data.len() > target {
                data.truncate(target - total);
            }
            total += data.len();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file");
            // the index keeps names unique when two source directories hold a file of the same name
            out.push((format!("repo/copy{round:03}/d{:04}/{i:05}-{name}", i / 64), data));
        }
        round += 1;
        if round > 4096 {
            break;
        }
    }
    if out.is_empty() {
        // no readable corpus: fall back to generated source-like text
        let line = "pub fn transfer(frame: &Frame, tiles: &[Tile]) -> Result<Packet, Error> { decode(frame, tiles) }\n";
        out.push(("repo/src/lib.rs".to_string(), line.repeat(target / line.len() + 1)[..target].as_bytes().to_vec()));
    }
    out
}

/// The cargo registry keeps several versions of many crates side by side.
/// They are near-duplicates and would make the payload compress far better
/// than a real source tree does, so only the latest version of each is kept.
fn one_version_per_crate(files: &mut Vec<PathBuf>) {
    use std::collections::HashMap;
    let crate_dir = |p: &Path| -> Option<(String, String)> {
        let mut comps = p.components().map(|c| c.as_os_str().to_string_lossy().into_owned());
        while let Some(c) = comps.next() {
            if c.starts_with("index.crates.io-") {
                let dir = comps.next()?;
                let cut = dir.rmatch_indices('-').map(|(i, _)| i).find(|&i| dir[i + 1..].starts_with(|ch: char| ch.is_ascii_digit()))?;
                return Some((dir[..cut].to_string(), dir));
            }
        }
        None
    };
    let mut latest: HashMap<String, String> = HashMap::new();
    for f in files.iter() {
        if let Some((name, dir)) = crate_dir(f) {
            let e = latest.entry(name).or_insert_with(|| dir.clone());
            if dir > *e {
                *e = dir;
            }
        }
    }
    files.retain(|f| match crate_dir(f) {
        Some((name, dir)) => latest.get(&name) == Some(&dir),
        None => true,
    });
}

/// Default corpus roots: this workspace's `crates/` plus the local cargo registry sources.
pub fn default_roots() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")];
    if let Some(home) = std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cargo"))) {
        roots.push(home.join("registry/src"));
    }
    roots
}
