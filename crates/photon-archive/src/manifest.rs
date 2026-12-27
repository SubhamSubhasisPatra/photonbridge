//! Binary manifest.

use crate::ArchiveError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum EntryKind {
    File = 0,
    Dir = 1,
    Symlink = 2,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub kind: EntryKind,
    /// Relative path with `/` separators; never absolute, never contains `..`.
    pub path: String,
    /// File size in bytes (0 for directories and symlinks).
    pub size: u64,
    /// Unix permission bits (`0o644`-style); informational on other systems.
    pub mode: u32,
    /// Modification time, seconds since the Unix epoch.
    pub mtime: i64,
    /// SHA-256 of the file contents (zero for non-files).
    pub sha256: [u8; 32],
    /// Symlink target (empty for non-symlinks).
    pub link_target: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Manifest {
    pub session_id: u32,
    pub created_unix: u64,
    pub entries: Vec<Entry>,
}

impl Manifest {
    /// Total size of all regular files.
    pub fn total_file_bytes(&self) -> u64 {
        self.entries.iter().filter(|e| e.kind == EntryKind::File).map(|e| e.size).sum()
    }

    pub fn file_count(&self) -> usize {
        self.entries.iter().filter(|e| e.kind == EntryKind::File).count()
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(32 + self.entries.len() * 96);
        out.extend_from_slice(&self.session_id.to_be_bytes());
        out.extend_from_slice(&self.created_unix.to_be_bytes());
        out.extend_from_slice(&(self.entries.len() as u32).to_be_bytes());
        out.extend_from_slice(&self.total_file_bytes().to_be_bytes());
        for e in &self.entries {
            out.push(e.kind as u8);
            out.extend_from_slice(&e.mode.to_be_bytes());
            out.extend_from_slice(&e.mtime.to_be_bytes());
            out.extend_from_slice(&e.size.to_be_bytes());
            out.extend_from_slice(&(e.path.len() as u16).to_be_bytes());
            out.extend_from_slice(e.path.as_bytes());
            match e.kind {
                EntryKind::File => out.extend_from_slice(&e.sha256),
                EntryKind::Symlink => {
                    out.extend_from_slice(&(e.link_target.len() as u16).to_be_bytes());
                    out.extend_from_slice(e.link_target.as_bytes());
                }
                EntryKind::Dir => {}
            }
        }
        out
    }

    pub fn decode(buf: &[u8]) -> Result<Manifest, ArchiveError> {
        let mut r = Reader { buf, pos: 0 };
        let session_id = r.u32()?;
        let created_unix = r.u64()?;
        let n = r.u32()? as usize;
        let declared_total = r.u64()?;
        // every entry needs at least 23 bytes; reject absurd counts early
        if n > buf.len() / 23 + 1 {
            return Err(ArchiveError::Malformed("entry count"));
        }
        let mut entries = Vec::with_capacity(n);
        let mut seen = std::collections::HashSet::with_capacity(n);
        for _ in 0..n {
            let kind = match r.u8()? {
                0 => EntryKind::File,
                1 => EntryKind::Dir,
                2 => EntryKind::Symlink,
                _ => return Err(ArchiveError::Malformed("entry kind")),
            };
            let mode = r.u32()?;
            let mtime = r.u64()? as i64;
            let size = r.u64()?;
            let path = r.string()?;
            validate_rel_path(&path)?;
            if !seen.insert(path.clone()) {
                return Err(ArchiveError::Duplicate(path));
            }
            let mut sha256 = [0u8; 32];
            let mut link_target = String::new();
            match kind {
                EntryKind::File => sha256.copy_from_slice(r.take(32)?),
                EntryKind::Symlink => link_target = r.string()?,
                EntryKind::Dir => {}
            }
            if kind != EntryKind::File && size != 0 {
                return Err(ArchiveError::Malformed("non-file with size"));
            }
            entries.push(Entry { kind, path, size, mode, mtime, sha256, link_target });
        }
        if r.pos != buf.len() {
            return Err(ArchiveError::Malformed("trailing manifest bytes"));
        }
        let m = Manifest { session_id, created_unix, entries };
        if m.total_file_bytes() != declared_total {
            return Err(ArchiveError::Malformed("total size"));
        }
        Ok(m)
    }
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ArchiveError> {
        if self.buf.len() - self.pos < n {
            return Err(ArchiveError::Malformed("manifest truncated"));
        }
        let s = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, ArchiveError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, ArchiveError> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, ArchiveError> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, ArchiveError> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn string(&mut self) -> Result<String, ArchiveError> {
        let n = self.u16()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| ArchiveError::Malformed("non UTF-8 path"))
    }
}

/// Characters that are legal on Unix but would be reinterpreted on Windows
/// or by Apple file providers; refusing them keeps extraction predictable.
fn bad_component_char(c: char) -> bool {
    c == '\\' || c == ':' || c == '\0'
}

/// Check that `path` is a safe relative path: non-empty components separated
/// by `/`, none of them `.` or `..`, no backslashes, drive letters or NULs.
pub(crate) fn validate_rel_path(path: &str) -> Result<(), ArchiveError> {
    let bad = || ArchiveError::UnsafePath(path.to_string());
    if path.is_empty() || path.len() > 4096 || path.starts_with('/') || path.ends_with('/') {
        return Err(bad());
    }
    for comp in path.split('/') {
        if comp.is_empty() || comp == "." || comp == ".." || comp.chars().any(bad_component_char) {
            return Err(bad());
        }
    }
    Ok(())
}

/// True if a symlink at `link_path` (relative, validated) pointing to
/// `target` stays inside the extraction root.
pub(crate) fn symlink_is_contained(link_path: &str, target: &str) -> bool {
    if target.is_empty() || target.starts_with('/') || target.chars().any(bad_component_char) {
        return false;
    }
    // depth of the directory that holds the link
    let mut depth = link_path.split('/').count() as i64 - 1;
    for comp in target.split('/') {
        match comp {
            "" | "." => {}
            ".." => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => depth += 1,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_validation() {
        for ok in ["a", "a/b/c.txt", "src/.hidden", "a b/ü.md"] {
            assert!(validate_rel_path(ok).is_ok(), "{ok}");
        }
        for bad in ["", "/etc/passwd", "../x", "a/../b", "a//b", "a/", "a\\b", "C:/x", "a/./b"] {
            assert!(validate_rel_path(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn symlink_containment() {
        assert!(symlink_is_contained("a/b/link", "../c"));
        assert!(symlink_is_contained("link", "dir/file"));
        assert!(!symlink_is_contained("link", "../outside"));
        assert!(!symlink_is_contained("a/link", "../../outside"));
        assert!(!symlink_is_contained("a/link", "/etc/passwd"));
        assert!(!symlink_is_contained("a/b/link", "../../../x"));
    }

    #[test]
    fn manifest_roundtrip() {
        let m = Manifest {
            session_id: 7,
            created_unix: 1_800_000_000,
            entries: vec![
                Entry { kind: EntryKind::Dir, path: "proj".into(), size: 0, mode: 0o755, mtime: 5, sha256: [0; 32], link_target: String::new() },
                Entry { kind: EntryKind::File, path: "proj/a.rs".into(), size: 12, mode: 0o644, mtime: -3, sha256: [9; 32], link_target: String::new() },
                Entry { kind: EntryKind::Symlink, path: "proj/l".into(), size: 0, mode: 0o777, mtime: 0, sha256: [0; 32], link_target: "a.rs".into() },
            ],
        };
        let enc = m.encode();
        assert_eq!(Manifest::decode(&enc).unwrap(), m);
        assert!(Manifest::decode(&enc[..enc.len() - 1]).is_err());
    }
}
