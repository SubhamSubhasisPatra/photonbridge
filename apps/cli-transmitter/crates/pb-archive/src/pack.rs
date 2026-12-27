//! Building a PBAR container from files on disk (or from memory).

use crate::manifest::{symlink_is_contained, validate_rel_path, Entry, EntryKind, Manifest};
use crate::{io_err, ArchiveError, CHUNK_ENTRY_LEN, FORMAT_VERSION, HEADER_LEN, MAGIC, METHOD_RAW};
use pb_base::sha256::sha256;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct PackOptions {
    /// Ignored: this packer never compresses. The field exists only so that
    /// code written against `photon_archive::PackOptions` compiles unchanged.
    pub level: i32,
    /// Size of the chunks the content stream is cut into (clamped to
    /// 64 KiB ..= 1 GiB, like the reference).
    pub chunk_size: usize,
    /// Session identifier recorded in the header and the manifest.
    pub session_id: u32,
    /// Creation time override (seconds since epoch); `None` = now.
    pub created_unix: Option<u64>,
}

impl Default for PackOptions {
    fn default() -> Self {
        PackOptions { level: 12, chunk_size: 8 << 20, session_id: 0, created_unix: None }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PackStats {
    pub files: usize,
    pub dirs: usize,
    pub symlinks: usize,
    /// Sum of all file sizes (application bytes).
    pub raw_bytes: u64,
    /// Final container size (what actually travels over the optical link).
    pub archive_bytes: u64,
    pub chunks_stored_raw: usize,
    /// Always 0 (kept for parity with the reference).
    pub chunks_compressed: usize,
    /// Human-readable notes about entries that were not included.
    pub skipped: Vec<String>,
}

pub struct Packed {
    pub bytes: Vec<u8>,
    pub manifest: Manifest,
    pub stats: PackStats,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanSummary {
    pub files: usize,
    pub dirs: usize,
    pub bytes: u64,
}

/// Cheap pre-flight summary of what [`pack`] would include (no file reads).
pub fn scan(paths: &[PathBuf]) -> Result<ScanSummary, ArchiveError> {
    let mut items = Vec::new();
    let mut skipped = Vec::new();
    collect_all(paths, &mut items, &mut skipped)?;
    let mut s = ScanSummary::default();
    for (e, _) in &items {
        match e.kind {
            EntryKind::File => {
                s.files += 1;
                s.bytes += e.size;
            }
            EntryKind::Dir => s.dirs += 1,
            EntryKind::Symlink => {}
        }
    }
    Ok(s)
}

fn mtime_of(meta: &std::fs::Metadata) -> i64 {
    match meta.modified() {
        Ok(t) => match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => -(e.duration().as_secs() as i64),
        },
        Err(_) => 0,
    }
}

#[cfg(unix)]
fn mode_of(meta: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o7777
}

#[cfg(not(unix))]
fn mode_of(meta: &std::fs::Metadata) -> u32 {
    if meta.is_dir() {
        0o755
    } else if meta.permissions().readonly() {
        0o444
    } else {
        0o644
    }
}

fn collect_all(
    paths: &[PathBuf],
    items: &mut Vec<(Entry, Option<PathBuf>)>,
    skipped: &mut Vec<String>,
) -> Result<(), ArchiveError> {
    if paths.is_empty() {
        return Err(ArchiveError::Empty("no paths given".into()));
    }
    let mut roots = std::collections::HashSet::new();
    for p in paths {
        let canonical;
        let name_src: &Path = if p.file_name().is_some() {
            p
        } else {
            canonical = std::fs::canonicalize(p).map_err(|e| io_err(p, e))?;
            &canonical.clone()
        };
        let name = name_src
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| "root".to_string());
        if validate_rel_path(&name).is_err() {
            skipped.push(format!("{}: name not representable", p.display()));
            continue;
        }
        if !roots.insert(name.clone()) {
            return Err(ArchiveError::Duplicate(name));
        }
        collect(p, name, items, skipped)?;
    }
    Ok(())
}

fn collect(
    path: &Path,
    name: String,
    items: &mut Vec<(Entry, Option<PathBuf>)>,
    skipped: &mut Vec<String>,
) -> Result<(), ArchiveError> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| io_err(path, e))?;
    let ft = meta.file_type();
    let base = |kind| Entry {
        kind,
        path: name.clone(),
        size: 0,
        mode: mode_of(&meta),
        mtime: mtime_of(&meta),
        sha256: [0; 32],
        link_target: String::new(),
    };
    if ft.is_symlink() {
        let target = std::fs::read_link(path).map_err(|e| io_err(path, e))?;
        match target.to_str() {
            Some(t) if symlink_is_contained(&name, t) => {
                let mut e = base(EntryKind::Symlink);
                e.link_target = t.to_string();
                items.push((e, None));
            }
            _ => skipped.push(format!("{name}: symlink target leaves the transfer root, not included")),
        }
    } else if ft.is_dir() {
        items.push((base(EntryKind::Dir), None));
        let mut children: Vec<_> = std::fs::read_dir(path)
            .map_err(|e| io_err(path, e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| io_err(path, e))?;
        children.sort_by_key(|c| c.file_name());
        for c in children {
            let fname = c.file_name();
            let Some(s) = fname.to_str() else {
                skipped.push(format!("{name}/{}: non UTF-8 name", fname.to_string_lossy()));
                continue;
            };
            let child = format!("{name}/{s}");
            if validate_rel_path(&child).is_err() {
                skipped.push(format!("{child}: name not representable"));
                continue;
            }
            collect(&c.path(), child, items, skipped)?;
        }
    } else if ft.is_file() {
        let mut e = base(EntryKind::File);
        e.size = meta.len();
        items.push((e, Some(path.to_path_buf())));
    } else {
        skipped.push(format!("{name}: special file, not included"));
    }
    Ok(())
}

/// Pack files and directory trees from disk.
pub fn pack(paths: &[PathBuf], opts: &PackOptions) -> Result<Packed, ArchiveError> {
    let mut items = Vec::new();
    let mut skipped = Vec::new();
    collect_all(paths, &mut items, &mut skipped)?;
    if items.is_empty() {
        return Err(ArchiveError::Empty("no readable files".into()));
    }
    let expected: u64 = items.iter().map(|(e, _)| e.size).sum();
    let mut content: Vec<u8> = Vec::with_capacity(expected as usize);
    let mut entries = Vec::with_capacity(items.len());
    for (mut e, src) in items {
        if let Some(src) = src {
            let start = content.len();
            let mut f = std::fs::File::open(&src).map_err(|err| io_err(&src, err))?;
            f.read_to_end(&mut content).map_err(|err| io_err(&src, err))?;
            e.size = (content.len() - start) as u64;
            e.sha256 = sha256(&content[start..]);
        }
        entries.push(e);
    }
    build(entries, content, opts, skipped)
}

/// Pack in-memory files (`(relative path, contents)`); used by tests and benchmarks.
pub fn pack_memory(files: &[(&str, &[u8])], opts: &PackOptions) -> Result<Packed, ArchiveError> {
    if files.is_empty() {
        return Err(ArchiveError::Empty("no files".into()));
    }
    let mut content = Vec::with_capacity(files.iter().map(|f| f.1.len()).sum());
    let mut entries = Vec::new();
    let mut dirs = std::collections::BTreeSet::new();
    let mut names = std::collections::BTreeSet::new();
    for (path, data) in files {
        validate_rel_path(path)?;
        if !names.insert(*path) {
            return Err(ArchiveError::Duplicate(path.to_string()));
        }
        let mut prefix = String::new();
        let comps: Vec<&str> = path.split('/').collect();
        for c in &comps[..comps.len() - 1] {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(c);
            if dirs.insert(prefix.clone()) {
                entries.push(Entry {
                    kind: EntryKind::Dir,
                    path: prefix.clone(),
                    size: 0,
                    mode: 0o755,
                    mtime: 0,
                    sha256: [0; 32],
                    link_target: String::new(),
                });
            }
        }
        entries.push(Entry {
            kind: EntryKind::File,
            path: path.to_string(),
            size: data.len() as u64,
            mode: 0o644,
            mtime: 0,
            sha256: sha256(data),
            link_target: String::new(),
        });
        content.extend_from_slice(data);
    }
    build(entries, content, opts, Vec::new())
}

fn build(
    entries: Vec<Entry>,
    content: Vec<u8>,
    opts: &PackOptions,
    skipped: Vec<String>,
) -> Result<Packed, ArchiveError> {
    let created_unix = opts.created_unix.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    });
    let manifest = Manifest { session_id: opts.session_id, created_unix, entries };
    let manifest_raw = manifest.encode();
    if manifest_raw.len() > u32::MAX as usize {
        return Err(ArchiveError::Malformed("manifest too large"));
    }

    // Same chunk boundaries as the reference; every chunk is stored.
    let chunk_size = opts.chunk_size.clamp(64 << 10, 1 << 30);
    let n_chunks = content.len().div_ceil(chunk_size);

    let mut out =
        Vec::with_capacity(HEADER_LEN + n_chunks * CHUNK_ENTRY_LEN + manifest_raw.len() + content.len() + 32);
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes()); // flags: bit0 clear = manifest stored as is
    out.extend_from_slice(&opts.session_id.to_be_bytes());
    out.extend_from_slice(&(manifest_raw.len() as u32).to_be_bytes()); // stored length
    out.extend_from_slice(&(manifest_raw.len() as u32).to_be_bytes()); // raw length
    out.extend_from_slice(&(n_chunks as u32).to_be_bytes());
    out.extend_from_slice(&(content.len() as u64).to_be_bytes());
    debug_assert_eq!(out.len(), HEADER_LEN);

    let mut stats = PackStats { skipped, raw_bytes: content.len() as u64, ..Default::default() };
    for c in content.chunks(chunk_size) {
        stats.chunks_stored_raw += 1;
        out.extend_from_slice(&(c.len() as u32).to_be_bytes());
        out.extend_from_slice(&(c.len() as u32).to_be_bytes());
        out.push(METHOD_RAW);
    }
    out.extend_from_slice(&manifest_raw);
    out.extend_from_slice(&content);
    let digest = sha256(&out);
    out.extend_from_slice(&digest);

    for e in &manifest.entries {
        match e.kind {
            EntryKind::File => stats.files += 1,
            EntryKind::Dir => stats.dirs += 1,
            EntryKind::Symlink => stats.symlinks += 1,
        }
    }
    stats.archive_bytes = out.len() as u64;
    Ok(Packed { bytes: out, manifest, stats })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn be32(b: &[u8], at: usize) -> usize {
        u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as usize
    }

    /// Independent reading of the container: returns (manifest, content).
    fn parse(bytes: &[u8]) -> (Manifest, Vec<u8>) {
        let body = &bytes[..bytes.len() - 32];
        assert_eq!(sha256(body)[..], bytes[bytes.len() - 32..], "container digest");
        assert_eq!(&bytes[0..4], b"PBAR");
        assert_eq!(&bytes[4..6], &[0, 1], "format version");
        assert_eq!(&bytes[6..8], &[0, 0], "flags: manifest stored");
        let stored = be32(bytes, 12);
        let raw = be32(bytes, 16);
        assert_eq!(stored, raw);
        let n = be32(bytes, 20);
        let content_len = u64::from_be_bytes(bytes[24..32].try_into().unwrap()) as usize;
        let table_end = HEADER_LEN + n * CHUNK_ENTRY_LEN;
        let manifest = Manifest::decode(&bytes[table_end..table_end + stored]).unwrap();
        assert_eq!(manifest.session_id as usize, be32(bytes, 8));
        let mut total = 0;
        for i in 0..n {
            let at = HEADER_LEN + i * CHUNK_ENTRY_LEN;
            assert_eq!(be32(bytes, at), be32(bytes, at + 4));
            assert_eq!(bytes[at + 8], METHOD_RAW);
            total += be32(bytes, at);
        }
        assert_eq!(total, content_len);
        let content = &body[table_end + stored..];
        assert_eq!(content.len(), content_len);
        assert_eq!(manifest.total_file_bytes() as usize, content_len);
        (manifest, content.to_vec())
    }

    fn opts() -> PackOptions {
        PackOptions { session_id: 0xC0FFEE, created_unix: Some(1_800_000_000), ..Default::default() }
    }

    #[test]
    fn memory_pack_layout_and_digests() {
        let big: Vec<u8> = (0..200_000u32).map(|i| (i.wrapping_mul(2654435761) >> 11) as u8).collect();
        let files: Vec<(&str, &[u8])> =
            vec![("a.txt", b"hello"), ("dir/sub/b.bin", &big), ("dir/empty", b""), ("dir/c", b"xyz")];
        let o = PackOptions { chunk_size: 64 << 10, ..opts() };
        let p = pack_memory(&files, &o).unwrap();
        let (m, content) = parse(&p.bytes);
        assert_eq!(m, p.manifest);
        assert_eq!(m.session_id, 0xC0FFEE);
        assert_eq!(m.created_unix, 1_800_000_000);
        let paths: Vec<&str> = m.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["a.txt", "dir", "dir/sub", "dir/sub/b.bin", "dir/empty", "dir/c"]);
        let mut off = 0;
        for e in m.entries.iter().filter(|e| e.kind == EntryKind::File) {
            let want = files.iter().find(|f| f.0 == e.path).unwrap().1;
            let got = &content[off..off + e.size as usize];
            assert_eq!(got, want);
            assert_eq!(e.sha256, sha256(want));
            off += e.size as usize;
        }
        assert_eq!(off, content.len());
        assert_eq!(p.stats.files, 4);
        assert_eq!(p.stats.dirs, 2);
        assert_eq!(p.stats.raw_bytes, 200_008);
        assert_eq!(p.stats.chunks_stored_raw, 4); // ceil(200008 / 65536)
        assert_eq!(p.stats.chunks_compressed, 0);
        assert_eq!(p.stats.archive_bytes as usize, p.bytes.len());
    }

    #[test]
    fn fixed_vector() {
        // 32 header + 9 chunk entry + manifest (24 + 23 + 5 + 32) + 3 content + 32 digest
        let p = pack_memory(&[("a.txt", b"abc")], &PackOptions { session_id: 1, created_unix: Some(2), ..Default::default() })
            .unwrap();
        let mut want = Vec::new();
        want.extend_from_slice(b"PBAR\x00\x01\x00\x00\x00\x00\x00\x01");
        want.extend_from_slice(&84u32.to_be_bytes());
        want.extend_from_slice(&84u32.to_be_bytes());
        want.extend_from_slice(&1u32.to_be_bytes());
        want.extend_from_slice(&3u64.to_be_bytes());
        want.extend_from_slice(&[0, 0, 0, 3, 0, 0, 0, 3, 0]);
        want.extend_from_slice(&1u32.to_be_bytes()); // manifest: session id
        want.extend_from_slice(&2u64.to_be_bytes()); // created
        want.extend_from_slice(&1u32.to_be_bytes()); // entries
        want.extend_from_slice(&3u64.to_be_bytes()); // total file bytes
        want.push(0); // file
        want.extend_from_slice(&0o644u32.to_be_bytes());
        want.extend_from_slice(&0i64.to_be_bytes());
        want.extend_from_slice(&3u64.to_be_bytes());
        want.extend_from_slice(&5u16.to_be_bytes());
        want.extend_from_slice(b"a.txt");
        want.extend_from_slice(&sha256(b"abc"));
        want.extend_from_slice(b"abc");
        let digest = sha256(&want);
        want.extend_from_slice(&digest);
        assert_eq!(p.bytes, want);
    }

    #[test]
    fn chunk_boundaries() {
        let o = PackOptions { chunk_size: 1, ..opts() }; // clamped up to 64 KiB
        for (len, chunks) in [(0usize, 0usize), (1, 1), (65535, 1), (65536, 1), (65537, 2), (131072, 2), (131073, 3)] {
            let data = vec![0x5Au8; len];
            let p = pack_memory(&[("f", &data)], &o).unwrap();
            assert_eq!(p.stats.chunks_stored_raw, chunks, "len={len}");
            let (_, content) = parse(&p.bytes);
            assert_eq!(content, data);
        }
    }

    #[test]
    fn rejects_duplicates_unsafe_paths_and_nothing() {
        assert!(matches!(pack_memory(&[], &opts()), Err(ArchiveError::Empty(_))));
        assert!(matches!(
            pack_memory(&[("a", b"1"), ("b", b"2"), ("a", b"3")], &opts()),
            Err(ArchiveError::Duplicate(n)) if n == "a"
        ));
        for bad in ["", "/abs", "../x", "a//b", "a/", "a\\b", "C:/x"] {
            assert!(matches!(pack_memory(&[(bad, b"1")], &opts()), Err(ArchiveError::UnsafePath(_))), "{bad}");
        }
        assert!(matches!(pack(&[], &opts()), Err(ArchiveError::Empty(_))));
    }

    #[test]
    fn disk_pack_walks_trees_in_sorted_order() {
        let root = std::env::temp_dir().join(format!("pb-archive-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("tree/z/deep")).unwrap();
        std::fs::create_dir_all(root.join("other/tree")).unwrap();
        std::fs::write(root.join("tree/b.txt"), b"bee").unwrap();
        std::fs::write(root.join("tree/a.txt"), b"ay").unwrap();
        std::fs::write(root.join("tree/z/deep/x.bin"), [7u8; 1000]).unwrap();
        std::fs::write(root.join("single.dat"), b"single").unwrap();

        let paths = vec![root.join("tree"), root.join("single.dat")];
        assert_eq!(scan(&paths).unwrap(), ScanSummary { files: 4, dirs: 3, bytes: 1011 });
        let p = pack(&paths, &opts()).unwrap();
        let (m, content) = parse(&p.bytes);
        let names: Vec<&str> = m.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(
            names,
            ["tree", "tree/a.txt", "tree/b.txt", "tree/z", "tree/z/deep", "tree/z/deep/x.bin", "single.dat"]
        );
        let mut want = b"aybee".to_vec();
        want.extend_from_slice(&[7u8; 1000]);
        want.extend_from_slice(b"single");
        assert_eq!(content, want);
        assert_eq!((p.stats.files, p.stats.dirs, p.stats.symlinks), (4, 3, 0));
        assert!(m.entries.iter().all(|e| e.kind != EntryKind::File || e.mtime > 0));

        // two roots with the same final name collide
        let dup = vec![root.join("tree"), root.join("other/tree")];
        assert!(matches!(pack(&dup, &opts()), Err(ArchiveError::Duplicate(n)) if n == "tree"));
        // a missing path is an i/o error that names the path
        match pack(&[root.join("missing")], &opts()) {
            Err(e @ ArchiveError::Io { .. }) => assert!(e.to_string().contains("missing")),
            other => panic!("expected an i/o error, got {:?}", other.map(|p| p.stats)),
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
