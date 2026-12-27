//! End to end: run the real `pbcli send`, capture every byte it writes to the
//! "terminal", decode the half-block pictures back into module frames and
//! compare them with what `Session::render` produces for the same input.
//!
//! The hidden option `--assume-size` lets the binary draw into a pipe, so the
//! test needs no pseudo-terminal and runs the same way on Windows.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use pb_frame::{Options, Session};
use pb_term::{decode_for_test, decode_palette_for_test, place, TermSize, SYNC_BEGIN, SYNC_END};

const ENTER_ALT: &[u8] = b"\x1b[?1049h";
const LEAVE_ALT: &[u8] = b"\x1b[?1049l";

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn count(haystack: &[u8], needle: &[u8]) -> usize {
    haystack.windows(needle.len()).filter(|w| *w == needle).count()
}

/// Bodies of all synchronised updates, in order.
fn presents(stream: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut rest = stream;
    while let Some(start) = find(rest, SYNC_BEGIN) {
        let body = &rest[start + SYNC_BEGIN.len()..];
        let end = find(body, SYNC_END).expect("every update is closed");
        out.push(&body[..end]);
        rest = &body[end + SYNC_END.len()..];
    }
    out
}

fn test_file(name: &str, len: usize) -> PathBuf {
    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("pbcli-test-{}-{}", std::process::id(), id));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    let mut state = 0x1234_5678_9ABC_DEF0u64;
    let bytes: Vec<u8> = (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect();
    std::fs::write(&path, bytes).unwrap();
    path
}

fn run_send(path: &PathBuf, color: bool, size: &str) -> (Vec<u8>, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pbcli"));
    cmd.arg("send").arg(path).args(["--session", "0badc0de", "--created", "1700000000", "--fps", "30", "--seconds", "0.5", "--yes", "--assume-size", size]);
    if color {
        cmd.arg("--color");
    }
    let output = cmd.output().expect("pbcli runs");
    assert!(output.status.success(), "pbcli failed: {}", String::from_utf8_lossy(&output.stderr));
    (output.stdout, String::from_utf8_lossy(&output.stderr).into_owned())
}

fn check(color: bool, cols: u16, rows: u16) {
    let path = test_file(if color { "colour.bin" } else { "binary.bin" }, 60_000);
    let (stream, _) = run_send(&path, color, &format!("{cols}x{rows}"));

    // The terminal is taken over exactly once and given back at the end.
    assert_eq!(count(&stream, ENTER_ALT), 1);
    assert_eq!(count(&stream, LEAVE_ALT), 1);
    let enter = find(&stream, ENTER_ALT).unwrap();
    let leave = find(&stream, LEAVE_ALT).unwrap();
    assert!(enter < leave);
    let inside = &stream[enter..leave];
    assert_eq!(count(inside, b"\x1b[?25l"), 1, "cursor hidden");
    assert_eq!(count(inside, b"\x1b[?25h"), 1, "cursor shown again");
    assert_eq!(count(inside, b"\x1b[?7l"), 1, "line wrap off");
    assert_eq!(count(inside, b"\x1b[?7h"), 1, "line wrap on again");
    assert!(!inside.contains(&b'\n'), "the picture never relies on newlines");
    let summary = String::from_utf8_lossy(&stream[..enter]).into_owned();
    assert!(summary.contains("0badc0de"), "summary names the session:\n{summary}");
    let totals = String::from_utf8_lossy(&stream[leave..]).into_owned();
    assert!(totals.contains("frames shown"), "totals are printed after the restore:\n{totals}");

    // Every picture shown is frame 0, 1, 2, ... of the same session.
    let options = Options { rs_parity: 32, session_id: Some(0x0BAD_C0DE), created_unix: Some(1_700_000_000), carousel: false, color };
    let session = Session::from_paths(&[path.clone()], &options).expect("session");
    let mut expected = session.new_frame();
    let (w, h) = (expected.width, expected.height);
    let at = place(w, h, TermSize { cols, rows }).expect("fits");
    let pictures = presents(&stream);
    assert!(pictures.len() >= 5, "only {} frames in half a second at 30 fps", pictures.len());
    assert!(totals.contains(&format!("frames shown      {}", pictures.len())), "{totals}");
    for (seq, bytes) in pictures.iter().enumerate() {
        session.render(seq as u32, &mut expected);
        let decoded = if color { decode_palette_for_test(bytes, w, h, &expected.palette, at) } else { decode_for_test(bytes, w, h, at) };
        assert!(decoded == expected.cells, "picture {seq} is not frame {seq} of the session (colour: {color}, scale {})", at.scale);
    }
    let _ = std::fs::remove_file(&path);
}

#[test]
fn black_and_white_frames_survive_the_terminal_encoding() {
    check(false, 330, 95);
}

#[test]
fn scale_two_frames_survive_the_terminal_encoding() {
    check(false, 645, 185);
}

#[test]
fn colour_frames_survive_the_terminal_encoding() {
    check(true, 320, 90);
}

#[test]
fn refuses_to_draw_when_stdout_is_not_a_terminal() {
    let path = test_file("refuse.bin", 1000);
    let output = Command::new(env!("CARGO_BIN_EXE_pbcli")).arg("send").arg(&path).arg("--yes").output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty(), "nothing may be drawn into a pipe");
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains("not a terminal") && message.contains("pbcli dump"), "{message}");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn info_and_dump_work_without_a_terminal() {
    let path = test_file("info.bin", 20_000);
    let exe = env!("CARGO_BIN_EXE_pbcli");
    let info = Command::new(exe).arg("info").arg(&path).args(["--session", "1234abcd"]).output().unwrap();
    assert!(info.status.success());
    let text = String::from_utf8_lossy(&info.stdout);
    for needle in ["1234abcd", "20.00 kB (20000 bytes)", "SHA-256", "320 x 180 modules", "at least 320 columns x 90 rows"] {
        assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
    }

    let image = path.with_extension("pgm");
    let dump = Command::new(exe).arg("dump").arg(&path).args(["--session", "1234abcd", "--created", "1700000000", "--frame", "3", "--scale", "2", "--out"]).arg(&image).output().unwrap();
    assert!(dump.status.success(), "{}", String::from_utf8_lossy(&dump.stderr));
    let bytes = std::fs::read(&image).unwrap();
    let header = b"P5\n640 360\n255\n";
    assert!(bytes.starts_with(header));
    assert_eq!(bytes.len(), header.len() + 640 * 360);
    // The image is frame 3, each module 2 x 2 pixels.
    let options = Options { rs_parity: 32, session_id: Some(0x1234_ABCD), created_unix: Some(1_700_000_000), carousel: false, color: false };
    let session = Session::from_paths(&[path.clone()], &options).unwrap();
    let mut frame = session.new_frame();
    session.render(3, &mut frame);
    let pixels = &bytes[header.len()..];
    for y in 0..360 {
        for x in 0..640 {
            let cell = frame.cells[(y / 2) * 320 + x / 2];
            assert_eq!(pixels[y * 640 + x], if cell == 0 { 0 } else { 255 }, "pixel ({x}, {y})");
        }
    }
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&image);
}

#[test]
fn bad_arguments_exit_with_status_two_and_a_message() {
    let exe = env!("CARGO_BIN_EXE_pbcli");
    for args in [&["send"][..], &["send", "x", "--fps", "99"], &["nonsense"], &[]] {
        let output = Command::new(exe).args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(String::from_utf8_lossy(&output.stderr).starts_with("pbcli: "), "{args:?}");
    }
    let missing = Command::new(exe).args(["info", "/definitely/not/here.bin"]).output().unwrap();
    assert_eq!(missing.status.code(), Some(1));
    assert!(!missing.stderr.is_empty());
}
