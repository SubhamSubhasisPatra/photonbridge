//! Verifying and extracting a PBAR container.

use crate::manifest::{symlink_is_contained, Entry, EntryKind, Manifest};
use crate::{
    io_err, ArchiveError, CHUNK_ENTRY_LEN, DIGEST_LEN, FORMAT_VERSION, HEADER_LEN, MAGIC, MAX_MANIFEST_LEN,
    METHOD_RAW, METHOD_ZSTD,
};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct UnpackReport {
    pub manifest: Manifest,
    /// Directory everything was extracted into.
    pub root: PathBuf,
    /// Absolute paths of all extracted regular files, in manifest order.
    pub files: Vec<PathBuf>,
    pub bytes_written: u64,
    /// Notes about entries that could not be recreated on this platform.
    pub skipped: Vec<String>,
}

struct ChunkRef {
    raw_len: usize,
    stored_len: usize,
    method: u8,
    offset: usize,
}

struct Parsed<'a> {
    bytes: &'a [u8],
    manifest: Manifest,
    chunks: Vec<ChunkRef>,
}

fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn parse(bytes: &[u8]) -> Result<Parsed<'_>, ArchiveError> {
    if bytes.len() < HEADER_LEN + DIGEST_LEN {
        return Err(ArchiveError::Malformed("too short"));
    }
    if bytes[0..4] != MAGIC {
        return Err(ArchiveError::BadMagic);
    }
    let version = u16::from_be_bytes([bytes[4], bytes[5]]);
    if version != FORMAT_VERSION {
        return Err(ArchiveError::Version(version));
    }
    // Integrity of the whole object first: nothing below is trusted before this.
    let body = &bytes[..bytes.len() - DIGEST_LEN];
    let digest: [u8; 32] = Sha256::digest(body).into();
    if digest[..] != bytes[bytes.len() - DIGEST_LEN..] {
        return Err(ArchiveError::ContainerDigest);
    }
    let flags = u16::from_be_bytes([bytes[6], bytes[7]]);
    let session_id = be32(bytes, 8);
    let manifest_stored = be32(bytes, 12) as usize;
    let manifest_raw = be32(bytes, 16) as usize;
    let n_chunks = be32(bytes, 20) as usize;
    let content_len = u64::from_be_bytes(bytes[24..32].try_into().unwrap());
    if manifest_raw > MAX_MANIFEST_LEN {
        return Err(ArchiveError::Malformed("manifest too large"));
    }
    let table_end = n_chunks
        .checked_mul(CHUNK_ENTRY_LEN)
        .and_then(|t| t.checked_add(HEADER_LEN))
        .filter(|&e| e <= body.len())
        .ok_or(ArchiveError::Malformed("chunk table"))?;
    let manifest_end = table_end
        .checked_add(manifest_stored)
        .filter(|&e| e <= body.len())
        .ok_or(ArchiveError::Malformed("manifest bounds"))?;
    let manifest_bytes: Cow<[u8]> = if flags & 1 != 0 {
        let raw = zstd::bulk::decompress(&bytes[table_end..manifest_end], manifest_raw)
            .map_err(|e| ArchiveError::Compression(e.to_string()))?;
        if raw.len() != manifest_raw {
            return Err(ArchiveError::Malformed("manifest length"));
        }
        Cow::Owned(raw)
    } else {
        Cow::Borrowed(&bytes[table_end..manifest_end])
    };
    let manifest = Manifest::decode(&manifest_bytes)?;
    if manifest.session_id != session_id {
        return Err(ArchiveError::Malformed("session id mismatch"));
    }
    let mut chunks = Vec::with_capacity(n_chunks);
    let mut offset = manifest_end;
    let mut raw_total = 0u64;
    for i in 0..n_chunks {
        let at = HEADER_LEN + i * CHUNK_ENTRY_LEN;
        let raw_len = be32(bytes, at) as usize;
        let stored_len = be32(bytes, at + 4) as usize;
        let method = bytes[at + 8];
        if method != METHOD_RAW && method != METHOD_ZSTD {
            return Err(ArchiveError::Malformed("chunk method"));
        }
        if method == METHOD_RAW && raw_len != stored_len {
            return Err(ArchiveError::Malformed("raw chunk length"));
        }
        let end = offset.checked_add(stored_len).filter(|&e| e <= body.len());
        if end.is_none() {
            return Err(ArchiveError::Malformed("chunk bounds"));
        }
        chunks.push(ChunkRef { raw_len, stored_len, method, offset });
        offset += stored_len;
        raw_total += raw_len as u64;
    }
    if offset != body.len() {
        return Err(ArchiveError::Malformed("trailing bytes"));
    }
    if raw_total != content_len || manifest.total_file_bytes() != content_len {
        return Err(ArchiveError::Malformed("content length"));
    }
    Ok(Parsed { bytes, manifest, chunks })
}

/// Verify the container digest and return its manifest without extracting.
pub fn read_manifest(bytes: &[u8]) -> Result<Manifest, ArchiveError> {
    Ok(parse(bytes)?.manifest)
}

/// Sequential reader over the decompressed content stream.
struct ContentStream<'a> {
    parsed: &'a Parsed<'a>,
    next_chunk: usize,
    buf: Cow<'a, [u8]>,
    pos: usize,
}

impl<'a> ContentStream<'a> {
    fn new(parsed: &'a Parsed<'a>) -> Self {
        ContentStream { parsed, next_chunk: 0, buf: Cow::Borrowed(&[]), pos: 0 }
    }

    /// Next run of at most `max` content bytes.
    fn next(&mut self, max: usize) -> Result<&[u8], ArchiveError> {
        while self.pos == self.buf.len() {
            let c = self
                .parsed
                .chunks
                .get(self.next_chunk)
                .ok_or(ArchiveError::Malformed("content stream ended early"))?;
            self.next_chunk += 1;
            let stored = &self.parsed.bytes[c.offset..c.offset + c.stored_len];
            self.buf = if c.method == METHOD_RAW {
                Cow::Borrowed(stored)
            } else {
                let raw = zstd::bulk::decompress(stored, c.raw_len)
                    .map_err(|e| ArchiveError::Compression(e.to_string()))?;
                if raw.len() != c.raw_len {
                    return Err(ArchiveError::Malformed("chunk length"));
                }
                Cow::Owned(raw)
            };
            self.pos = 0;
        }
        let n = max.min(self.buf.len() - self.pos);
        let s = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    fn at_end(&self) -> bool {
        self.pos == self.buf.len() && self.parsed.chunks[self.next_chunk..].iter().all(|c| c.raw_len == 0)
    }
}

fn dest_path(root: &Path, rel: &str) -> PathBuf {
    let mut p = root.to_path_buf();
    for comp in rel.split('/') {
        p.push(comp);
    }
    p
}

#[cfg(unix)]
fn apply_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    // never restore setuid/setgid/sticky bits; always keep owner access
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode((mode & 0o777) | 0o600));
}

#[cfg(not(unix))]
fn apply_mode(_path: &Path, _mode: u32) {}

fn apply_mtime(path: &Path, mtime: i64) {
    if mtime <= 0 {
        return;
    }
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime as u64);
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = f.set_modified(t);
    }
}

#[cfg(unix)]
fn make_symlink(target: &str, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(not(unix))]
fn make_symlink(_target: &str, _link: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "symlinks are not recreated on this platform"))
}

/// Verify `bytes` and extract everything into `dest`.
///
/// `dest` must not exist or must be an empty directory. On any error —
/// including a single file whose SHA-256 does not match its manifest entry —
/// everything extracted so far is removed again and an error is returned, so
/// a partially or incorrectly reconstructed tree is never left behind.
pub fn unpack(bytes: &[u8], dest: &Path) -> Result<UnpackReport, ArchiveError> {
    let parsed = parse(bytes)?;
    if dest.exists() {
        let mut it = std::fs::read_dir(dest).map_err(|e| io_err(dest, e))?;
        if it.next().is_some() {
            return Err(ArchiveError::DestinationNotEmpty(dest.display().to_string()));
        }
    }
    std::fs::create_dir_all(dest).map_err(|e| io_err(dest, e))?;
    match extract(&parsed, dest) {
        Ok(r) => Ok(r),
        Err(e) => {
            let _ = std::fs::remove_dir_all(dest);
            Err(e)
        }
    }
}

fn extract(parsed: &Parsed<'_>, dest: &Path) -> Result<UnpackReport, ArchiveError> {
    let mut stream = ContentStream::new(parsed);
    let mut files = Vec::new();
    let mut skipped = Vec::new();
    let mut bytes_written = 0u64;
    let mut late_dirs: Vec<&Entry> = Vec::new();
    let mut links: Vec<&Entry> = Vec::new();

    for e in &parsed.manifest.entries {
        let path = dest_path(dest, &e.path);
        match e.kind {
            EntryKind::Dir => {
                std::fs::create_dir_all(&path).map_err(|err| io_err(&path, err))?;
                late_dirs.push(e);
            }
            EntryKind::Symlink => links.push(e),
            EntryKind::File => {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(|err| io_err(parent, err))?;
                }
                let mut f = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .map_err(|err| io_err(&path, err))?;
                let mut hasher = Sha256::new();
                let mut remaining = e.size;
                while remaining > 0 {
                    let run = stream.next(remaining.min(1 << 20) as usize)?;
                    hasher.update(run);
                    f.write_all(run).map_err(|err| io_err(&path, err))?;
                    remaining -= run.len() as u64;
                }
                f.flush().map_err(|err| io_err(&path, err))?;
                drop(f);
                let digest: [u8; 32] = hasher.finalize().into();
                if digest != e.sha256 {
                    return Err(ArchiveError::FileDigest(e.path.clone()));
                }
                bytes_written += e.size;
                apply_mtime(&path, e.mtime);
                apply_mode(&path, e.mode);
                files.push(path);
            }
        }
    }
    if !stream.at_end() {
        return Err(ArchiveError::Malformed("unclaimed content bytes"));
    }
    // Symlinks are created only after every regular file has been written,
    // so no file can ever be written *through* a link from the archive.
    for e in links {
        if !symlink_is_contained(&e.path, &e.link_target) {
            skipped.push(format!("{}: symlink target leaves the transfer root", e.path));
            continue;
        }
        let path = dest_path(dest, &e.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| io_err(parent, err))?;
        }
        if let Err(err) = make_symlink(&e.link_target, &path) {
            skipped.push(format!("{}: symlink not created ({err})", e.path));
        }
    }
    for e in late_dirs.into_iter().rev() {
        let path = dest_path(dest, &e.path);
        apply_mode(&path, e.mode | 0o700);
    }
    Ok(UnpackReport {
        manifest: parsed.manifest.clone(),
        root: dest.to_path_buf(),
        files,
        bytes_written,
        skipped,
    })
}
