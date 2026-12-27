//! Building a PBAR container from files on disk (or from memory).

use crate::manifest::{symlink_is_contained, validate_rel_path, Entry, EntryKind, Manifest};
use crate::{io_err, ArchiveError, CHUNK_ENTRY_LEN, FORMAT_VERSION, HEADER_LEN, MAGIC, METHOD_RAW, METHOD_ZSTD};
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct PackOptions {
    /// Zstandard level for compressible chunks (1..=22).
    pub level: i32,
    /// Size of the independently compressed chunks of the content stream.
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
            e.sha256 = Sha256::digest(&content[start..]).into();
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
            sha256: Sha256::digest(data).into(),
            link_target: String::new(),
        });
        content.extend_from_slice(data);
    }
    build(entries, content, opts, Vec::new())
}

enum Chunk<'a> {
    Raw(&'a [u8]),
    Zstd(Vec<u8>, usize),
}

fn compress_chunk(chunk: &[u8], level: i32) -> Result<Chunk<'_>, ArchiveError> {
    let err = |e: std::io::Error| ArchiveError::Compression(e.to_string());
    // Cheap probe first: if even a fast pass cannot shave 3% off, the data is
    // already compressed (media, archives, ciphertext) and is stored as-is.
    let probe = zstd::bulk::compress(chunk, 1).map_err(err)?;
    if probe.len() as u64 * 100 > chunk.len() as u64 * 97 {
        return Ok(Chunk::Raw(chunk));
    }
    if level <= 1 {
        return Ok(Chunk::Zstd(probe, chunk.len()));
    }
    let best = zstd::bulk::compress(chunk, level).map_err(err)?;
    Ok(if best.len() < probe.len() { Chunk::Zstd(best, chunk.len()) } else { Chunk::Zstd(probe, chunk.len()) })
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
    let manifest_stored =
        zstd::bulk::compress(&manifest_raw, 19).map_err(|e| ArchiveError::Compression(e.to_string()))?;

    let chunk_size = opts.chunk_size.clamp(64 << 10, 1 << 30);
    let level = opts.level.clamp(1, 22);
    let chunks: Vec<Chunk> = content
        .par_chunks(chunk_size)
        .map(|c| compress_chunk(c, level))
        .collect::<Result<_, _>>()?;

    let stored_total: usize = chunks
        .iter()
        .map(|c| match c {
            Chunk::Raw(r) => r.len(),
            Chunk::Zstd(z, _) => z.len(),
        })
        .sum();
    let mut out = Vec::with_capacity(
        HEADER_LEN + chunks.len() * CHUNK_ENTRY_LEN + manifest_stored.len() + stored_total + 32,
    );
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes()); // flags: bit0 = manifest is zstd
    out.extend_from_slice(&opts.session_id.to_be_bytes());
    out.extend_from_slice(&(manifest_stored.len() as u32).to_be_bytes());
    out.extend_from_slice(&(manifest_raw.len() as u32).to_be_bytes());
    out.extend_from_slice(&(chunks.len() as u32).to_be_bytes());
    out.extend_from_slice(&(content.len() as u64).to_be_bytes());
    debug_assert_eq!(out.len(), HEADER_LEN);

    let mut stats = PackStats { skipped, raw_bytes: content.len() as u64, ..Default::default() };
    for c in &chunks {
        let (raw_len, stored_len, method) = match c {
            Chunk::Raw(r) => {
                stats.chunks_stored_raw += 1;
                (r.len(), r.len(), METHOD_RAW)
            }
            Chunk::Zstd(z, raw) => {
                stats.chunks_compressed += 1;
                (*raw, z.len(), METHOD_ZSTD)
            }
        };
        out.extend_from_slice(&(raw_len as u32).to_be_bytes());
        out.extend_from_slice(&(stored_len as u32).to_be_bytes());
        out.push(method);
    }
    out.extend_from_slice(&manifest_stored);
    for c in &chunks {
        match c {
            Chunk::Raw(r) => out.extend_from_slice(r),
            Chunk::Zstd(z, _) => out.extend_from_slice(z),
        }
    }
    let digest: [u8; 32] = Sha256::digest(&out).into();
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
