use photon_archive::*;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("pbar-test-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&p);
    p
}

fn noise(n: usize, seed: u64) -> Vec<u8> {
    let mut s = seed | 1;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s as u8
        })
        .collect()
}

#[test]
fn memory_roundtrip_mixed_compressibility() {
    let text = "fn main() { println!(\"hello photonbridge\"); }\n".repeat(20_000);
    let rnd = noise(300_000, 7);
    let packed = pack_memory(
        &[("repo/src/main.rs", text.as_bytes()), ("repo/assets/blob.bin", &rnd), ("repo/empty.txt", b"")],
        &PackOptions { chunk_size: 128 << 10, ..Default::default() },
    )
    .unwrap();
    assert!(packed.stats.chunks_stored_raw >= 1, "random data must be stored raw");
    assert!(packed.stats.chunks_compressed >= 1, "text must be compressed");
    assert!((packed.bytes.len() as u64) < packed.stats.raw_bytes);

    let out = tmp("mem");
    let rep = unpack(&packed.bytes, &out).unwrap();
    assert_eq!(rep.files.len(), 3);
    assert_eq!(std::fs::read(out.join("repo/src/main.rs")).unwrap(), text.as_bytes());
    assert_eq!(std::fs::read(out.join("repo/assets/blob.bin")).unwrap(), rnd);
    assert_eq!(std::fs::read(out.join("repo/empty.txt")).unwrap(), b"");
    std::fs::remove_dir_all(&out).unwrap();
}

#[test]
fn any_single_bit_flip_is_rejected() {
    let packed = pack_memory(&[("a.txt", b"hello world, this is a test file".as_slice())], &PackOptions::default()).unwrap();
    let out = tmp("flip");
    for i in 0..packed.bytes.len() {
        let mut bad = packed.bytes.clone();
        bad[i] ^= 0x04;
        assert!(unpack(&bad, &out).is_err(), "flip at byte {i} was accepted");
        assert!(!out.join("a.txt").exists());
    }
    assert!(unpack(&packed.bytes[..packed.bytes.len() - 1], &out).is_err());
}

#[test]
fn disk_tree_roundtrip_preserves_structure_and_metadata() {
    let src = tmp("src");
    std::fs::create_dir_all(src.join("proj/sub/deeper")).unwrap();
    std::fs::create_dir_all(src.join("proj/emptydir")).unwrap();
    std::fs::write(src.join("proj/README.md"), "# readme\n").unwrap();
    std::fs::write(src.join("proj/sub/data.bin"), noise(70_000, 3)).unwrap();
    std::fs::write(src.join("proj/sub/deeper/x.json"), "{\"k\": [1,2,3]}").unwrap();
    std::fs::write(src.join("single.txt"), "standalone").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(src.join("proj/run.sh"), "#!/bin/sh\necho hi\n").unwrap();
        std::fs::set_permissions(src.join("proj/run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink("sub/data.bin", src.join("proj/link-ok")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", src.join("proj/link-abs")).unwrap();
        std::os::unix::fs::symlink("../../../escape", src.join("proj/link-escape")).unwrap();
    }

    let summary = scan(&[src.join("proj"), src.join("single.txt")]).unwrap();
    let packed = pack(&[src.join("proj"), src.join("single.txt")], &PackOptions { session_id: 42, ..Default::default() }).unwrap();
    assert_eq!(summary.files, packed.stats.files);
    assert_eq!(summary.bytes, packed.stats.raw_bytes);
    assert_eq!(read_manifest(&packed.bytes).unwrap().session_id, 42);

    let out = tmp("out");
    let rep = unpack(&packed.bytes, &out).unwrap();
    assert_eq!(rep.bytes_written, packed.stats.raw_bytes);
    assert_eq!(std::fs::read(out.join("proj/sub/data.bin")).unwrap(), noise(70_000, 3));
    assert_eq!(std::fs::read_to_string(out.join("single.txt")).unwrap(), "standalone");
    assert!(out.join("proj/emptydir").is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(out.join("proj/run.sh")).unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111, "execute bit must survive");
        assert_eq!(std::fs::read_link(out.join("proj/link-ok")).unwrap(), PathBuf::from("sub/data.bin"));
        assert!(std::fs::symlink_metadata(out.join("proj/link-abs")).is_err(), "absolute symlink must not be recreated");
        assert!(std::fs::symlink_metadata(out.join("proj/link-escape")).is_err());
        assert_eq!(packed.stats.skipped.len(), 2);
    }
    // refuses to extract over existing content
    assert!(matches!(unpack(&packed.bytes, &out), Err(ArchiveError::DestinationNotEmpty(_))));
    std::fs::remove_dir_all(&src).unwrap();
    std::fs::remove_dir_all(&out).unwrap();
}
