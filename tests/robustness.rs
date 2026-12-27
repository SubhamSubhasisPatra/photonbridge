//! Failure handling: lost frames, corrupted frames, wrong sessions. A transfer
//! must either produce verified files or nothing at all.

use photon_benchmark::corpus::random_bytes;
use photon_benchmark::sim::{Camera, LinearFrame, Optics};
use photon_codec::{OwnedImage, PixelOrder};
use photon_decoder::{RxConfig, RxSession, RxState};
use photon_integration_tests::scratch;
use photon_renderer::{TxOptions, TxSession};

struct Rig {
    tx: TxSession,
    cam: Camera,
    px: Vec<u8>,
    w: usize,
    h: usize,
}

impl Rig {
    fn new(data: &[u8], session: u32) -> Rig {
        let tx = TxSession::from_memory(&[("f.bin", data)], &TxOptions { session_id: Some(session), ..Default::default() }).expect("session");
        let (w, h) = (tx.info().width as usize, tx.info().height as usize);
        Rig { cam: Camera::new(Optics::nominal_4k(), w, h), px: vec![0; w * h * 4], tx, w, h }
    }

    fn shot(&mut self, frame: u32) -> OwnedImage {
        let mut scratch = self.tx.scratch();
        self.tx.render(frame, &mut scratch, &mut self.px, self.w * 4);
        self.cam.capture(&LinearFrame::from_pixels(&self.px, self.w, self.h, self.w * 4, PixelOrder::Bgra), (0.0, 0.0))
    }
}

#[test]
fn half_the_frames_can_be_lost() {
    let data = random_bytes(400_000, 21);
    let dir = scratch("loss");
    let mut rig = Rig::new(&data, 0x10);
    let mut rx = RxSession::new(RxConfig { output_dir: dir.clone(), demod: Default::default() });
    let k = rig.tx.info().source_symbols as u32;
    let tiles = rig.tx.info().tiles as u32;
    let mut shown = 0u32;
    for frame in 0..10_000u32 {
        if frame % 2 == 1 {
            continue; // the camera never sees odd frames
        }
        shown += 1;
        let img = rig.shot(frame);
        if rx.push_frame(&img.view(), frame as f64 / 30.0).state != RxState::Receiving {
            break;
        }
    }
    assert_eq!(rx.status().state, RxState::Complete, "{}", rx.status().message);
    // a fountain code needs about K symbols, whichever ones arrive
    assert!(shown * tiles <= k + 2 * tiles, "needed {shown} frames of {tiles} tiles for K={k}");
    let got = std::fs::read(rx.status().output_dir.as_ref().expect("dir").join("f.bin")).expect("file");
    assert!(got == data);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn damaged_frames_never_corrupt_the_result() {
    let data = random_bytes(300_000, 22);
    let dir = scratch("damage");
    let mut rig = Rig::new(&data, 0x11);
    let mut rx = RxSession::new(RxConfig { output_dir: dir.clone(), demod: Default::default() });
    let mut state = 12345u64;
    for frame in 0..10_000u32 {
        let mut img = rig.shot(frame);
        // a hand, a reflection, a notification: overwrite a band of every
        // frame with noise and a flat patch
        let stride = img.stride;
        let rows = img.height as usize;
        let band = (frame as usize * 131) % (rows - 500);
        for y in band..band + 400 {
            for x in 800..2600 {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                img.data[y * stride + x] = if x < 1700 { (state >> 56) as u8 } else { 200 };
            }
        }
        if rx.push_frame(&img.view(), frame as f64 / 30.0).state != RxState::Receiving {
            break;
        }
    }
    assert_eq!(rx.status().state, RxState::Complete, "{}", rx.status().message);
    assert!(rx.status().tiles_failed > 0, "the damage should have cost some tiles");
    let got = std::fs::read(rx.status().output_dir.as_ref().expect("dir").join("f.bin")).expect("file");
    assert!(got == data);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_incomplete_transfer_writes_nothing() {
    let data = random_bytes(500_000, 23);
    let dir = scratch("incomplete");
    let mut rig = Rig::new(&data, 0x12);
    let mut rx = RxSession::new(RxConfig { output_dir: dir.clone(), demod: Default::default() });
    for frame in 0..3u32 {
        let img = rig.shot(frame);
        assert_eq!(rx.push_frame(&img.view(), frame as f64 / 30.0).state, RxState::Receiving);
    }
    let st = rx.status();
    assert!(st.progress() > 0.0 && st.progress() < 1.0);
    assert!(st.output_dir.is_none());
    assert_eq!(st.goodput_bps(), 0.0, "no goodput may be reported before verification");
    assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), 0, "nothing may be written before verification");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_new_session_replaces_a_stalled_one_and_finished_sessions_are_ignored() {
    let a = random_bytes(500_000, 24);
    let b = random_bytes(90_000, 25);
    let dir = scratch("switch");
    let mut rig_a = Rig::new(&a, 0xAAAA);
    let mut rig_b = Rig::new(&b, 0xBBBB);
    let mut rx = RxSession::new(RxConfig { output_dir: dir.clone(), demod: Default::default() });
    let mut t = 0.0;
    for frame in 0..2u32 {
        rx.push_frame(&rig_a.shot(frame).view(), t);
        t += 1.0 / 30.0;
    }
    assert_eq!(rx.status().session_id, 0xAAAA);
    // the operator abandons A and starts B
    for frame in 0..200u32 {
        let r = rx.push_frame(&rig_b.shot(frame).view(), t);
        t += 1.0 / 30.0;
        if r.state == RxState::Complete {
            break;
        }
    }
    assert_eq!(rx.status().state, RxState::Complete, "{}", rx.status().message);
    assert_eq!(rx.status().session_id, 0xBBBB);
    let out = rx.status().output_dir.clone().expect("dir");
    assert!(std::fs::read(out.join("f.bin")).expect("file") == b);
    // B keeps looping on screen: the receiver must not start it again
    for frame in 200..206u32 {
        let r = rx.push_frame(&rig_b.shot(frame).view(), t);
        t += 1.0 / 30.0;
        assert_eq!(r.state, RxState::Complete);
        assert_eq!(r.new_symbols, 0);
    }
    // "Receive another" while B is still on screen: B must not be received twice
    rx.reset();
    for frame in 206..212u32 {
        let r = rx.push_frame(&rig_b.shot(frame).view(), t);
        t += 1.0 / 30.0;
        assert_eq!(r.state, RxState::Searching);
    }
    // ...but the abandoned session A can still be received
    assert_eq!(rx.push_frame(&rig_a.shot(0).view(), t).state, RxState::Receiving);
    assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), 1, "exactly one output folder");
    let _ = std::fs::remove_dir_all(&dir);
}
