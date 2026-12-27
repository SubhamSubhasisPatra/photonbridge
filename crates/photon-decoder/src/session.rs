//! Receiver session: camera frames in, verified files out.
//!
//! [`RxSession`] owns a [`Demodulator`] and the RaptorQ decoder of the
//! transfer currently on screen. It needs no return channel: every tile
//! packet names its session and carries the full fountain parameters, so the
//! receiver can join at any time, and it knows on its own when it is done.

use crate::demod::{DemodConfig, Demodulator, FrameResult};
use photon_archive::{unpack, ArchiveError};
use photon_codec::ImageFrame;
use photon_fec::FountainDecoder;
use photon_protocol::{test_pattern, FrameDescriptor, PacketKind};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct RxConfig {
    /// Directory under which each completed transfer gets its own folder.
    pub output_dir: PathBuf,
    pub demod: DemodConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum RxState {
    /// No PhotonBridge frame in view yet.
    #[default]
    Searching = 0,
    /// Locked and collecting symbols.
    Receiving = 1,
    /// All files reconstructed and every SHA-256 verified.
    Complete = 2,
    /// The object was reassembled but failed verification or extraction.
    Failed = 3,
}

/// Cumulative statistics of the current (or just finished) transfer.
#[derive(Debug, Clone, Default)]
pub struct RxStatus {
    pub state: RxState,
    pub session_id: u32,
    pub descriptor: Option<FrameDescriptor>,
    /// Camera frames handed to the receiver / with a geometric lock / with
    /// at least one decoded tile.
    pub frames_seen: u64,
    pub frames_locked: u64,
    pub frames_with_data: u64,
    pub tiles_ok: u64,
    pub tiles_failed: u64,
    /// Packets that repeated a symbol already held.
    pub packets_duplicate: u64,
    /// Distinct fountain symbols received and the number needed (`K`).
    pub symbols_received: u64,
    pub symbols_needed: u64,
    /// Size of the object in transit (the archive), in bytes.
    pub object_len: u64,
    /// Reed-Solomon corrections and channel bytes of the decoded tiles.
    pub corrected_bytes: u64,
    pub coded_bytes: u64,
    /// Distinct display frames from which at least one tile was decoded, and
    /// the first / last display frame number seen.
    pub display_frames_seen: u64,
    pub display_frame_first: u32,
    pub display_frame_last: u32,
    /// Capture timestamps (seconds, caller's clock): the frame *before* the
    /// one that delivered the first data tile (so the time the first frame
    /// spent on screen is counted; equal to that frame's own time if it was
    /// the very first capture), the most recent frame, and the frame that
    /// completed the object.
    pub first_data_time: f64,
    pub last_time: f64,
    pub complete_time: f64,
    /// Wall-clock seconds spent verifying and writing the files.
    pub verify_seconds: f64,
    pub files: usize,
    /// Total size of the reconstructed files (application bytes).
    pub file_bytes: u64,
    pub output_dir: Option<PathBuf>,
    pub message: String,
    /// Channel-measurement mode: verified / mismatching test tiles and the
    /// payload bytes they carried.
    pub test_tiles_ok: u64,
    pub test_tiles_bad: u64,
    pub test_bytes: u64,
    /// Camera pixels per display pixel in the latest locked frame.
    pub scale: f32,
}

impl RxStatus {
    /// Fraction of the needed symbols already held (0..=1). This is real
    /// decoding progress, not elapsed time.
    pub fn progress(&self) -> f32 {
        match self.state {
            RxState::Complete => 1.0,
            _ if self.symbols_needed == 0 => 0.0,
            _ => (self.symbols_received as f32 / self.symbols_needed as f32).min(0.999),
        }
    }

    /// Seconds from the capture preceding the first decoded data tile to
    /// object completion (or to the latest frame while still receiving).
    pub fn transfer_seconds(&self) -> f64 {
        let end = if self.state == RxState::Complete { self.complete_time } else { self.last_time };
        (end - self.first_data_time).max(0.0)
    }

    /// Archive bits delivered per second of capture time.
    pub fn transport_bps(&self) -> f64 {
        let t = self.transfer_seconds();
        if t > 0.0 && self.state == RxState::Complete { self.object_len as f64 * 8.0 / t } else { 0.0 }
    }

    /// Verified application bits per second, including verification time.
    /// Zero unless every file passed its SHA-256 check.
    pub fn goodput_bps(&self) -> f64 {
        let t = self.transfer_seconds() + self.verify_seconds;
        if t > 0.0 && self.state == RxState::Complete { self.file_bytes as f64 * 8.0 / t } else { 0.0 }
    }

    /// Share of displayed frames (between the first and last one seen) from
    /// which nothing at all was decoded.
    pub fn display_frame_loss(&self) -> f64 {
        if self.display_frames_seen == 0 {
            return 0.0;
        }
        let span = (self.display_frame_last - self.display_frame_first) as f64 + 1.0;
        (1.0 - self.display_frames_seen as f64 / span).max(0.0)
    }

    /// Byte error rate of the optical channel, estimated from the corrections
    /// Reed-Solomon made in tiles that decoded.
    pub fn channel_byte_error_rate(&self) -> f64 {
        if self.coded_bytes == 0 { 0.0 } else { self.corrected_bytes as f64 / self.coded_bytes as f64 }
    }
}

/// Short per-frame summary returned by [`RxSession::push_frame`].
#[derive(Debug, Clone, Copy, Default)]
pub struct FrameReport {
    pub locked: bool,
    pub tiles_ok: u32,
    pub tiles_total: u32,
    pub new_symbols: u32,
    pub state: RxState,
    pub progress: f32,
    pub corners: [[f32; 2]; 4],
}

pub struct RxSession {
    cfg: RxConfig,
    demod: Demodulator,
    decoder: Option<FountainDecoder>,
    status: RxStatus,
    frames_seq: HashSet<u32>,
    /// Sessions already finished; their packets are ignored afterwards so
    /// that a looping transmitter does not restart the transfer.
    finished: HashSet<u32>,
    /// Sessions whose files were verified and written. Unlike `finished`
    /// this survives [`RxSession::reset`], so a transmitter that is still
    /// looping a transfer the user already has is not received a second time.
    verified: HashSet<u32>,
    foreign: Option<(u32, u32)>,
    scratch: Vec<u8>,
    /// Timestamps of the previous and the current capture.
    times: [f64; 2],
}

impl RxSession {
    pub fn new(cfg: RxConfig) -> RxSession {
        RxSession {
            demod: Demodulator::new(cfg.demod),
            cfg,
            decoder: None,
            status: RxStatus::default(),
            frames_seq: HashSet::new(),
            finished: HashSet::new(),
            verified: HashSet::new(),
            foreign: None,
            scratch: Vec::new(),
            times: [f64::NAN; 2],
        }
    }

    pub fn status(&self) -> &RxStatus {
        &self.status
    }

    /// Drop the current transfer and start searching again. Sessions that
    /// were already received and verified stay ignored; a session that failed
    /// or was incomplete can be received again.
    pub fn reset(&mut self) {
        self.demod.reset();
        self.decoder = None;
        self.status = RxStatus::default();
        self.frames_seq.clear();
        self.finished = self.verified.clone();
        self.foreign = None;
        self.times = [f64::NAN; 2];
    }

    fn begin(&mut self, session_id: u32, time: f64) {
        let keep = (self.status.frames_seen, self.status.frames_locked);
        let start = if self.times[0].is_finite() && self.times[0] < time { self.times[0] } else { time };
        self.status = RxStatus { state: RxState::Receiving, session_id, first_data_time: start, ..Default::default() };
        (self.status.frames_seen, self.status.frames_locked) = keep;
        self.decoder = None;
        self.frames_seq.clear();
        self.foreign = None;
    }

    /// Process one camera frame captured at `time` seconds.
    pub fn push_frame(&mut self, img: &ImageFrame, time: f64) -> FrameReport {
        let res = self.demod.process(img);
        self.ingest(&res, time)
    }

    /// Account for an already demodulated frame (used by the benchmarks,
    /// which also need the raw [`FrameResult`]).
    pub fn ingest(&mut self, res: &FrameResult, time: f64) -> FrameReport {
        self.times = [self.times[1], time];
        let st = &mut self.status;
        st.frames_seen += 1;
        st.last_time = time;
        let mut report =
            FrameReport { locked: res.locked, tiles_ok: res.tiles_ok as u32, tiles_total: res.tiles_total as u32, corners: res.corners, ..Default::default() };
        if res.locked {
            st.frames_locked += 1;
            st.scale = res.scale;
            st.descriptor = res.descriptor;
        }
        // whether this capture belongs to the transfer being received (it may
        // also be the capture that completes it, after which the state changes)
        let mut active = self.status.state == RxState::Receiving;
        for pkt in &res.packets {
            let hdr = pkt.header;
            let sid = hdr.session_id;
            if self.finished.contains(&sid) {
                continue;
            }
            let current = self.status.state == RxState::Receiving && self.status.session_id == sid;
            if !current {
                if self.status.state == RxState::Receiving {
                    // a different session while one is in progress: switch only
                    // once it has clearly replaced the old one on screen
                    let n = match self.foreign {
                        Some((id, n)) if id == sid => n + 1,
                        _ => 1,
                    };
                    self.foreign = Some((sid, n));
                    if n < 8 {
                        continue;
                    }
                }
                self.begin(sid, time);
                active = true;
            } else {
                self.foreign = None;
            }
            let st = &mut self.status;
            if self.frames_seq.insert(hdr.frame_seq) {
                if st.display_frames_seen == 0 {
                    st.display_frame_first = hdr.frame_seq;
                    st.display_frame_last = hdr.frame_seq;
                }
                st.display_frames_seen += 1;
                st.display_frame_first = st.display_frame_first.min(hdr.frame_seq);
                st.display_frame_last = st.display_frame_last.max(hdr.frame_seq);
            }
            match hdr.kind {
                PacketKind::TestPattern => {
                    let payload = pkt.payload();
                    self.scratch.resize(payload.len(), 0);
                    test_pattern(&mut self.scratch, sid, hdr.frame_seq, hdr.tile_index);
                    if self.scratch == payload {
                        st.test_tiles_ok += 1;
                        st.test_bytes += payload.len() as u64;
                    } else {
                        st.test_tiles_bad += 1;
                    }
                }
                PacketKind::Data => {
                    if self.decoder.is_none() {
                        match FountainDecoder::new(&hdr.oti, pkt.payload().len()) {
                            Ok(d) => {
                                st.symbols_needed = d.total_source_symbols();
                                st.object_len = d.object_len();
                                self.decoder = Some(d);
                            }
                            Err(_) => continue,
                        }
                    }
                    let dec = self.decoder.as_mut().expect("just created");
                    let before = dec.useful_symbols();
                    match dec.push(hdr.payload_id, pkt.payload()) {
                        Ok(done) => {
                            let after = dec.useful_symbols();
                            if after == before && !done {
                                st.packets_duplicate += 1;
                            }
                            report.new_symbols += (after - before) as u32;
                            st.symbols_received = after;
                            if done {
                                let object = dec.take().unwrap_or_default();
                                st.complete_time = time;
                                self.finish(object);
                                break;
                            }
                        }
                        Err(_) => continue,
                    }
                }
            }
        }
        let st = &mut self.status;
        // A locked frame from which nothing could be read has no session id at
        // all. While searching it still counts (as failed tiles), so that a
        // lock that never decodes shows up as a tile success rate of zero
        // instead of as no data. `begin` clears these counters, so the figures
        // of a transfer are unaffected; frames whose packets all belong to an
        // already finished session are not this receiver's and stay uncounted.
        let unread = st.state == RxState::Searching && res.packets.is_empty();
        if res.locked && (active || unread) {
            st.tiles_ok += res.tiles_ok as u64;
            st.tiles_failed += (res.tiles_total - res.tiles_ok) as u64;
            st.corrected_bytes += res.corrected_bytes as u64;
            st.coded_bytes += res.coded_bytes as u64;
            if res.tiles_ok > 0 {
                st.frames_with_data += 1;
            }
        }
        report.state = st.state;
        report.progress = st.progress();
        report
    }

    /// Verify and extract a completed object.
    fn finish(&mut self, object: Vec<u8>) {
        let sid = self.status.session_id;
        let t0 = Instant::now();
        let dest = unique_dir(&self.cfg.output_dir, sid);
        let outcome = unpack(&object, &dest).and_then(|rep| {
            if rep.manifest.session_id != sid {
                let _ = std::fs::remove_dir_all(&dest);
                return Err(ArchiveError::Malformed("archive belongs to a different session"));
            }
            Ok(rep)
        });
        let st = &mut self.status;
        st.verify_seconds = t0.elapsed().as_secs_f64();
        match outcome {
            Ok(rep) => {
                st.state = RxState::Complete;
                st.files = rep.manifest.file_count();
                st.file_bytes = rep.manifest.total_file_bytes();
                st.output_dir = Some(rep.root);
                st.message = if rep.skipped.is_empty() {
                    format!("{} files verified (SHA-256)", st.files)
                } else {
                    format!("{} files verified (SHA-256); {} entries skipped", st.files, rep.skipped.len())
                };
            }
            Err(e) => {
                st.state = RxState::Failed;
                st.message = e.to_string();
            }
        }
        self.finished.insert(sid);
        if self.status.state == RxState::Complete {
            self.verified.insert(sid);
        }
        self.decoder = None;
    }
}

fn unique_dir(base: &Path, session_id: u32) -> PathBuf {
    let name = format!("PhotonBridge-{session_id:08x}");
    let mut p = base.join(&name);
    let mut n = 2;
    while p.exists() && std::fs::read_dir(&p).map(|mut d| d.next().is_some()).unwrap_or(true) {
        p = base.join(format!("{name}-{n}"));
        n += 1;
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lock from which nothing can be read must show up as failed tiles,
    /// not as an empty statistic, even though no transfer has begun.
    #[test]
    fn locked_frames_without_data_count_as_failed_tiles_while_searching() {
        let dir = std::env::temp_dir().join(format!("pb-session-unread-{}", std::process::id()));
        let mut rx = RxSession::new(RxConfig { output_dir: dir, demod: DemodConfig::default() });
        let unread = FrameResult { locked: true, tiles_total: 36, scale: 1.5, ..Default::default() };
        for i in 0..3 {
            let report = rx.ingest(&unread, i as f64 / 30.0);
            assert_eq!(report.state, RxState::Searching);
        }
        let st = rx.status();
        assert_eq!((st.frames_locked, st.tiles_ok, st.tiles_failed, st.frames_with_data), (3, 0, 108, 0));
        // frames without a lock add nothing
        rx.ingest(&FrameResult::default(), 1.0);
        assert_eq!(rx.status().tiles_failed, 108);
        rx.reset();
        assert_eq!(rx.status().tiles_failed, 0);
    }
}
