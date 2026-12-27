//! The control window.
//!
//! Pure egui: it knows nothing about winit or wgpu. It edits the selection
//! and the link settings, prepares sessions on worker threads and talks to
//! the window host through [`Link`].

use crate::link::{self, Command, DisplayInfo, EndReport, Link, LiveStats, RunState, StartRequest, StopReason};
use crate::session::{self, PrepRequest, SourceKind};
use crate::util;
use eframe::egui::{self, Align, Color32, CornerRadius, Layout, Margin, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use photon_archive::ScanSummary;
use photon_codec::Profile;
use photon_renderer::TxSession;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Instant;

/// Logical size of the (fixed-size) control window. Fits a 1920x1080 panel
/// at 150 % scaling (1280x720 logical) with room for the title bar and the
/// taskbar; on anything smaller the UI is zoomed out (see `fit_to_monitor`).
pub const WINDOW_SIZE: [f32; 2] = [1180.0, 636.0];

// Layout, in logical points.
const PAD: f32 = 16.0;
const GAP: f32 = 12.0;
const SOURCE_WIDTH: f32 = 316.0;
const SETTINGS_WIDTH: f32 = 404.0;
const TRANSMIT_HEIGHT: f32 = 150.0;
/// Width of the label column in the settings card.
const LABEL_WIDTH: f32 = 116.0;
const SESSION_LABEL_WIDTH: f32 = 136.0;

const BG: Color32 = Color32::from_rgb(0x12, 0x14, 0x18);
const CARD: Color32 = Color32::from_rgb(0x1a, 0x1d, 0x23);
const CARD_HI: Color32 = Color32::from_rgb(0x22, 0x26, 0x2e);
const BORDER: Color32 = Color32::from_rgb(0x2c, 0x31, 0x3b);
const TEXT: Color32 = Color32::from_rgb(0xe7, 0xe9, 0xee);
const DIM: Color32 = Color32::from_rgb(0x98, 0xa0, 0xad);
const ACCENT: Color32 = Color32::from_rgb(0x3d, 0x7d, 0xf6);
const GOOD: Color32 = Color32::from_rgb(0x3f, 0xc9, 0x8a);
const WARN: Color32 = Color32::from_rgb(0xf2, 0xa9, 0x3b);
const BAD: Color32 = Color32::from_rgb(0xee, 0x5d, 0x73);

const LATE_HELP: &str = "Refreshes that came more than 1.5 refresh periods after the previous one, timed where the swapchain hands out the next buffer. \
A late frame keeps the previous image on screen a little longer; no data is lost, the stream just takes longer.";

const ICON_PLAY: &str = "\u{25b6}";
const ICON_STOP: &str = "\u{25a0}";
const ICON_WARN: &str = "\u{26a0}";
const ICON_REMOVE: &str = "\u{2716}";
const ICON_RESCAN: &str = "\u{27f3}";

/// A value being computed on a worker thread.
struct Job<T> {
    rx: Receiver<T>,
    started: Instant,
}

impl<T: Send + 'static> Job<T> {
    fn spawn(ctx: &egui::Context, name: &str, work: impl FnOnce() -> T + Send + 'static) -> Job<T> {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name(name.into()).spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
        // If the thread could not be created the sender is gone and `poll`
        // reports the job as lost.
        drop(spawned);
        Job { rx, started: Instant::now() }
    }

    /// `Some(Ok(value))` when finished, `Some(Err(()))` if the worker died.
    fn poll(&self) -> Option<Result<T, ()>> {
        match self.rx.try_recv() {
            Ok(v) => Some(Ok(v)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(())),
        }
    }
}

enum Scan {
    None,
    Running(Job<Result<ScanSummary, String>>),
    Done(Result<ScanSummary, String>),
}

enum Prep {
    None,
    Preparing { request: PrepRequest, job: Job<Result<TxSession, String>> },
    Ready { request: PrepRequest, session: Arc<TxSession> },
    Failed { request: PrepRequest, message: String },
}

pub struct ControlApp {
    link: Link,
    source: SourceKind,
    items: Vec<PathBuf>,
    scan: Scan,
    profile: usize,
    parity: usize,
    hold: usize,
    stop_after: usize,
    displays: Vec<DisplayInfo>,
    displays_rev: u64,
    display: usize,
    prep: Prep,
    /// Whether a transmission was running during the previous frame.
    was_running: bool,
}

impl ControlApp {
    pub fn new(ctx: &egui::Context, link: Link) -> ControlApp {
        apply_style(ctx);
        ControlApp {
            link,
            source: SourceKind::Files,
            items: Vec::new(),
            scan: Scan::None,
            profile: Profile::ALL.iter().position(|p| p.name == session::DEFAULT_PROFILE).unwrap_or(0),
            parity: 0,
            hold: session::HOLD_CHOICES.iter().position(|&h| h == session::DEFAULT_HOLD).unwrap_or(0),
            stop_after: 0,
            displays: Vec::new(),
            displays_rev: 0,
            display: 0,
            prep: Prep::None,
            was_running: false,
        }
    }

    /// Add files or folders to the selection (duplicates are ignored).
    pub fn add_paths(&mut self, ctx: &egui::Context, paths: impl IntoIterator<Item = PathBuf>) {
        let mut changed = false;
        for path in paths {
            if !self.items.contains(&path) {
                self.items.push(path);
                changed = true;
            }
        }
        if changed {
            self.source = SourceKind::Files;
            self.rescan(ctx);
        }
    }

    fn rescan(&mut self, ctx: &egui::Context) {
        if self.items.is_empty() {
            self.scan = Scan::None;
            return;
        }
        let paths = self.items.clone();
        self.scan = Scan::Running(Job::spawn(ctx, "photon-scan", move || photon_archive::scan(&paths).map_err(|e| e.to_string())));
    }

    fn selected_display(&self) -> Option<&DisplayInfo> {
        self.displays.get(self.display)
    }

    fn selected_profile(&self) -> Profile {
        Profile::ALL[self.profile.min(Profile::ALL.len() - 1)]
    }

    fn hold(&self) -> u32 {
        session::HOLD_CHOICES[self.hold.min(session::HOLD_CHOICES.len() - 1)]
    }

    /// Data frames per second on the selected display for a given hold.
    fn data_fps(&self, hold: u32) -> f64 {
        self.selected_display().map_or(60.0, DisplayInfo::refresh_hz) / hold as f64
    }

    /// The session the current selection and settings call for.
    fn wanted(&self) -> Option<PrepRequest> {
        let display = self.selected_display()?;
        Some(PrepRequest {
            source: self.source,
            paths: if self.source == SourceKind::Files { self.items.clone() } else { Vec::new() },
            profile: self.selected_profile(),
            parity: session::PARITY_CHOICES[self.parity.min(session::PARITY_CHOICES.len() - 1)],
            display: (display.width, display.height),
            session_id: None,
        })
    }

    pub fn is_preparing(&self) -> bool {
        matches!(self.prep, Prep::Preparing { .. })
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.prep, Prep::Ready { .. })
    }

    pub fn prepare(&mut self, ctx: &egui::Context) {
        let Some(request) = self.wanted() else { return };
        let work = request.clone();
        let job = Job::spawn(ctx, "photon-prepare", move || work.build());
        self.prep = Prep::Preparing { request, job };
    }

    fn start(&mut self) {
        let Prep::Ready { session, .. } = &self.prep else { return };
        self.link.post(Command::Start(StartRequest {
            session: session.clone(),
            display: self.display,
            displays_rev: self.displays_rev,
            hold: self.hold(),
            // a test pattern has no "source data" to count against
            stop_after: if session.info().source_symbols == 0 { None } else { session::STOP_CHOICES[self.stop_after.min(session::STOP_CHOICES.len() - 1)] },
        }));
    }

    /// Pull in results from worker threads and the host.
    fn sync(&mut self, ctx: &egui::Context) {
        {
            let state = self.link.lock();
            if state.displays_rev != self.displays_rev {
                let previous = self.selected_display().cloned();
                self.displays = state.displays.clone();
                self.displays_rev = state.displays_rev;
                // keep the same physical display selected if it still exists,
                // otherwise fall back to the primary one
                self.display = previous
                    .and_then(|p| self.displays.iter().position(|d| d.name == p.name && (d.x, d.y) == (p.x, p.y)))
                    .or_else(|| self.displays.iter().position(|d| d.primary))
                    .unwrap_or(0);
            }
        }
        if let Scan::Running(job) = &self.scan {
            if let Some(result) = job.poll() {
                self.scan = Scan::Done(result.unwrap_or_else(|()| Err("the scan was interrupted".into())));
            }
        }
        if let Prep::Preparing { request, job } = &self.prep {
            if let Some(result) = job.poll() {
                let request = request.clone();
                self.prep = match result.unwrap_or_else(|()| Err("preparing was interrupted".into())) {
                    Ok(session) => Prep::Ready { request, session: Arc::new(session) },
                    Err(message) => Prep::Failed { request, message },
                };
            }
        }
        // A prepared (or failed) session only stands for the settings it was
        // built from.
        let wanted = self.wanted();
        let stale = match &self.prep {
            Prep::Ready { request, .. } | Prep::Failed { request, .. } => wanted.as_ref() != Some(request),
            Prep::None | Prep::Preparing { .. } => false,
        };
        if stale && !self.link.is_running() {
            self.prep = Prep::None;
        }

        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() && !self.is_preparing() && !self.link.is_running() {
            self.add_paths(ctx, dropped.into_iter().filter(|p| !p.as_os_str().is_empty()));
        }
    }

    /// Draw the whole window. `frame` is absent in headless tests.
    pub fn draw(&mut self, ui: &mut Ui, frame: Option<&eframe::Frame>) {
        let ctx = ui.ctx().clone();
        fit_to_monitor(&ctx);
        self.sync(&ctx);

        let (running, last) = {
            let state = self.link.lock();
            let running = match &state.run {
                RunState::Running { stats, hold, session } => Some((stats.clone(), *hold, session.clone())),
                RunState::Idle => None,
            };
            (running, state.last.clone())
        };
        if self.was_running && running.is_none() {
            // back from the fullscreen window: bring the control window forward
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        self.was_running = running.is_some();
        if running.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        } else if self.is_preparing() || matches!(self.scan, Scan::Running(_)) {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        let busy = running.is_some() || self.is_preparing();

        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(Margin::same(PAD as i8))).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(GAP, GAP);
            self.header(ui, running.is_some());
            let body_height = (ui.available_height() - TRANSMIT_HEIGHT - GAP).max(200.0);
            ui.horizontal_top(|ui| {
                column(ui, SOURCE_WIDTH, body_height, |ui| self.source_card(ui, frame, busy, body_height));
                column(ui, SETTINGS_WIDTH, body_height, |ui| self.settings_card(ui, busy, body_height));
                let rest = ui.available_width();
                column(ui, rest, body_height, |ui| self.session_card(ui, body_height));
            });
            self.transmit_card(ui, running.as_ref(), last.as_ref());
        });
    }

    fn header(&self, ui: &mut Ui, running: bool) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(RichText::new("PhotonBridge").size(22.0).strong().color(TEXT));
            ui.label(RichText::new("optical transmitter").size(14.0).color(DIM));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (text, colour) = if running {
                    ("Transmitting", GOOD)
                } else if self.is_preparing() {
                    ("Preparing\u{2026}", WARN)
                } else if self.is_ready() {
                    ("Ready", ACCENT)
                } else {
                    ("Idle", DIM)
                };
                pill(ui, text, colour);
            });
        });
    }

    fn source_card(&mut self, ui: &mut Ui, frame: Option<&eframe::Frame>, busy: bool, height: f32) {
        let ctx = ui.ctx().clone();
        card(ui, "Source", Some(height), |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    segment(ui, &mut self.source, SourceKind::Files, "Files and folders");
                    segment(ui, &mut self.source, SourceKind::TestPattern, "Test pattern");
                });
                ui.add_space(4.0);
                match self.source {
                    SourceKind::Files => self.files_ui(ui, &ctx, frame),
                    SourceKind::TestPattern => {
                        ui.label(RichText::new("Channel measurement, no files").color(TEXT).strong());
                        ui.label(
                            RichText::new(
                                "Every tile carries a deterministic pseudo-random pattern that the receiver can verify on its own. \
                                 Use it to measure how well a profile survives the screen-to-camera path (tile success rate, bit errors) \
                                 before sending real data.",
                            )
                            .color(DIM),
                        );
                        ui.label(RichText::new("The stream is endless; stop it when the receiver has measured enough.").color(DIM));
                    }
                }
            });
        });
    }

    fn files_ui(&mut self, ui: &mut Ui, ctx: &egui::Context, frame: Option<&eframe::Frame>) {
        // drop zone
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 78.0), Sense::hover());
        let (fill, stroke) = if hovering { (ACCENT.gamma_multiply(0.18), Stroke::new(1.5, ACCENT)) } else { (BG, Stroke::new(1.0, BORDER)) };
        ui.painter().rect(rect, CornerRadius::same(8), fill, stroke, StrokeKind::Inside);
        let mut zone = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(10.0)).layout(Layout::top_down(Align::Center)));
        zone.spacing_mut().item_spacing.y = 8.0;
        zone.label(RichText::new(if hovering { "Release to add" } else { "Drop files or folders here" }).color(if hovering { TEXT } else { DIM }));
        let mut picked: Vec<PathBuf> = Vec::new();
        zone.allocate_ui_with_layout(Vec2::new(206.0, 26.0), Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if ui.button("Add files\u{2026}").clicked() {
                let mut dialog = rfd::FileDialog::new().set_title("Add files to send");
                if let Some(frame) = frame {
                    dialog = dialog.set_parent(frame);
                }
                picked.extend(dialog.pick_files().unwrap_or_default());
            }
            if ui.button("Add folder\u{2026}").clicked() {
                let mut dialog = rfd::FileDialog::new().set_title("Add folders to send");
                if let Some(frame) = frame {
                    dialog = dialog.set_parent(frame);
                }
                picked.extend(dialog.pick_folders().unwrap_or_default());
            }
        });
        if !picked.is_empty() {
            self.add_paths(ctx, picked);
        }

        // summary line
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            match &self.scan {
                Scan::None => {
                    ui.label(RichText::new("Nothing selected").color(DIM));
                }
                Scan::Running(_) => {
                    ui.add(egui::Spinner::new().size(14.0));
                    ui.label(RichText::new("Measuring\u{2026}").color(DIM));
                }
                Scan::Done(Ok(s)) => {
                    ui.label(RichText::new(scan_summary(s)).color(TEXT));
                }
                Scan::Done(Err(e)) => {
                    ui.add(egui::Label::new(RichText::new(format!("{ICON_WARN} {e}")).color(BAD)).truncate()).on_hover_text(e);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !self.items.is_empty() && ui.add(egui::Button::new(RichText::new("Clear").color(DIM)).frame(false)).clicked() {
                    self.items.clear();
                    self.rescan(ctx);
                }
            });
        });

        // selection list
        let mut remove = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(ui.available_height()).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for (index, path) in self.items.iter().enumerate() {
                let (name, parent) = split_path(path);
                egui::Frame::new().fill(CARD_HI).corner_radius(CornerRadius::same(6)).inner_margin(Margin::symmetric(8, 5)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(egui::Button::new(RichText::new(ICON_REMOVE).size(11.0).color(DIM)).frame(false)).on_hover_text("Remove").clicked() {
                                remove = Some(index);
                            }
                            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.add(egui::Label::new(RichText::new(name).color(TEXT)).truncate());
                                ui.add(egui::Label::new(RichText::new(parent).size(11.0).color(DIM)).truncate());
                            });
                        });
                    });
                });
            }
        });
        if let Some(index) = remove {
            self.items.remove(index);
            self.rescan(ctx);
        }
    }

    fn settings_card(&mut self, ui: &mut Ui, busy: bool, height: f32) {
        card(ui, "Link settings", Some(height), |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                ui.spacing_mut().item_spacing.y = 7.0;
                let combo = ui.available_width() - LABEL_WIDTH;

                setting(ui, "Display", |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let selected = self.selected_display().map_or("No display found".to_string(), |d| d.short_label(self.display));
                    egui::ComboBox::from_id_salt("display").width(combo - 36.0).truncate().selected_text(selected).show_ui(ui, |ui| {
                        for (index, display) in self.displays.iter().enumerate() {
                            ui.selectable_value(&mut self.display, index, display.label(index));
                        }
                    });
                    if ui.add(egui::Button::new(ICON_RESCAN).min_size(Vec2::new(30.0, 26.0))).on_hover_text("Look for displays again").clicked() {
                        self.link.post(Command::RescanDisplays);
                    }
                });
                if let Some(d) = self.selected_display() {
                    note(ui, &d.details());
                }

                setting(ui, "Optical profile", |ui| {
                    egui::ComboBox::from_id_salt("profile").width(combo).truncate().selected_text(session::profile_label(&self.selected_profile())).show_ui(ui, |ui| {
                        for (index, profile) in Profile::ALL.iter().enumerate() {
                            ui.selectable_value(&mut self.profile, index, session::profile_label(profile)).on_hover_text(session::profile_blurb(profile.name));
                        }
                    });
                });
                note(ui, session::profile_blurb(self.selected_profile().name));

                let profile = self.selected_profile();
                setting(ui, "Error correction", |ui| {
                    egui::ComboBox::from_id_salt("parity").width(combo).truncate().selected_text(session::parity_label(session::PARITY_CHOICES[self.parity], &profile)).show_ui(ui, |ui| {
                        for (index, choice) in session::PARITY_CHOICES.iter().enumerate() {
                            ui.selectable_value(&mut self.parity, index, session::parity_label(*choice, &profile));
                        }
                    });
                });

                setting(ui, "Data frame rate", |ui| {
                    egui::ComboBox::from_id_salt("hold").width(combo).truncate().selected_text(self.hold_label(self.hold())).show_ui(ui, |ui| {
                        for (index, hold) in session::HOLD_CHOICES.iter().enumerate() {
                            let label = self.hold_label(*hold);
                            ui.selectable_value(&mut self.hold, index, label);
                        }
                    });
                });

                setting(ui, "Stop after", |ui| {
                    ui.add_enabled_ui(self.source == SourceKind::Files, |ui| {
                        let shown = if self.source == SourceKind::Files { self.stop_after } else { 0 };
                        egui::ComboBox::from_id_salt("stop").width(combo).truncate().selected_text(session::stop_label(session::STOP_CHOICES[shown])).show_ui(ui, |ui| {
                            for (index, choice) in session::STOP_CHOICES.iter().enumerate() {
                                ui.selectable_value(&mut self.stop_after, index, session::stop_label(*choice));
                            }
                        });
                    });
                });
            });
            for warning in self.display_warnings() {
                ui.label(RichText::new(format!("{ICON_WARN} {warning}")).size(12.0).color(WARN));
            }
        });
    }

    fn hold_label(&self, hold: u32) -> String {
        let fps = self.data_fps(hold);
        let fps = if (fps - fps.round()).abs() < 0.05 { format!("{fps:.0}") } else { format!("{fps:.1}") };
        match hold {
            1 => format!("{fps} fps \u{2013} new frame every refresh"),
            n => format!("{fps} fps \u{2013} frame held for {n} refreshes"),
        }
    }

    /// Problems with the selected display that the operator should know
    /// about before transmitting.
    pub fn display_warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        let Some(d) = self.selected_display() else {
            out.push("No display detected.".to_string());
            return out;
        };
        if d.width < session::MIN_DISPLAY.0 || d.height < session::MIN_DISPLAY.1 {
            out.push(format!(
                "This display is {}\u{00d7}{} px; a frame needs at least {}\u{00d7}{} px.",
                d.width,
                d.height,
                session::MIN_DISPLAY.0,
                session::MIN_DISPLAY.1
            ));
        }
        match d.refresh_mhz {
            None => out.push("The refresh rate of this display is unknown; the rates shown assume 60 Hz.".to_string()),
            Some(m) if !d.is_60hz() => out.push(format!(
                "This display runs at {}, not 60 Hz. Frame rates scale with it; set it to 60 Hz for the timing the receiver expects.",
                util::hz(m)
            )),
            Some(_) => {}
        }
        out
    }

    fn session_card(&mut self, ui: &mut Ui, height: f32) {
        let fps = self.data_fps(self.hold());
        card(ui, "Session", Some(height), |ui| match &self.prep {
            Prep::None => {
                let hint = match self.source {
                    SourceKind::Files if self.items.is_empty() => "Add files or folders, then prepare the session.",
                    SourceKind::Files => "Press Prepare to pack and compress the selection for this display and profile.",
                    SourceKind::TestPattern => "Press Prepare to set up the test pattern for this display and profile.",
                };
                ui.label(RichText::new(hint).color(DIM));
            }
            Prep::Preparing { job, request } => {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add(egui::Spinner::new().size(16.0));
                    let what = if request.source == SourceKind::Files { "Packing and compressing" } else { "Setting up the test pattern" };
                    ui.label(RichText::new(format!("{what}\u{2026} {:.0} s", job.started.elapsed().as_secs_f64())).color(TEXT));
                });
                ui.label(RichText::new("Large selections take a while: everything is read, compressed and indexed for the fountain code before the first frame.").size(12.0).color(DIM));
            }
            Prep::Failed { message, .. } => {
                ui.label(RichText::new(format!("{ICON_WARN} Could not prepare the session")).color(BAD).strong());
                ui.label(RichText::new(message).color(DIM));
            }
            Prep::Ready { session, .. } => {
                let info = session.info();
                ui.spacing_mut().item_spacing.y = 6.0;
                egui::Grid::new("session").num_columns(2).spacing([10.0, 7.0]).min_col_width(SESSION_LABEL_WIDTH).show(ui, |ui| {
                    row(ui, "Session id", RichText::new(format!("{:08x}", info.session_id)).monospace().color(TEXT));
                    if info.source_symbols == 0 {
                        row(ui, "Content", RichText::new("test pattern, no file data").color(TEXT));
                    } else {
                        let ratio = if info.file_bytes > 0 { format!(" \u{00b7} {:.0} % of original", info.object_len as f64 / info.file_bytes as f64 * 100.0) } else { String::new() };
                        row(ui, "Archive size", RichText::new(format!("{}{ratio}", util::bytes(info.object_len))).color(TEXT));
                        row(
                            ui,
                            "Original size",
                            RichText::new(format!("{} \u{00b7} {} {}", util::bytes(info.file_bytes), util::count(info.files as u64), if info.files == 1 { "file" } else { "files" })).color(TEXT),
                        );
                        row(
                            ui,
                            "One pass",
                            RichText::new(format!("about {} \u{00b7} {} frames", util::duration(info.pass_seconds(fps)), util::count(info.frames_per_pass))).color(TEXT),
                        );
                    }
                    row(ui, "Frame", RichText::new(format!("{}\u{00d7}{} px \u{00b7} {} tiles", info.width, info.height, info.tiles)).color(TEXT));
                    row(ui, "Raw optical bitrate", RichText::new(util::bitrate(info.raw_bps(fps))).color(TEXT));
                    row(ui, "Max transport bitrate", RichText::new(util::bitrate(info.payload_bps(fps))).color(TEXT));
                });
                let fps_text = if (fps - fps.round()).abs() < 0.05 { format!("{fps:.0}") } else { format!("{fps:.1}") };
                ui.label(
                    RichText::new(format!("Both bitrates are upper bounds of the link at {fps_text} data frames per second, not achieved throughput."))
                        .size(11.5)
                        .color(DIM),
                );
                if !info.skipped.is_empty() {
                    ui.label(RichText::new(format!("{ICON_WARN} {} item(s) could not be read and were skipped.", info.skipped.len())).size(12.0).color(WARN))
                        .on_hover_text(info.skipped.iter().take(20).cloned().collect::<Vec<_>>().join("\n"));
                }
            }
        });
    }

    fn transmit_card(&mut self, ui: &mut Ui, running: Option<&(Arc<LiveStats>, u32, Arc<TxSession>)>, last: Option<&EndReport>) {
        let ctx = ui.ctx().clone();
        card(ui, "Transmission", Some(ui.available_height()), |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 20.0;
                let size = Vec2::new(216.0, 44.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    if running.is_some() {
                        if big_button(ui, &format!("{ICON_STOP}  Stop"), BAD, true, size).clicked() {
                            self.link.post(Command::Stop);
                        }
                    } else if self.is_ready() {
                        let can_start = self.display_fits();
                        if big_button(ui, &format!("{ICON_PLAY}  Start transmission"), GOOD, can_start, size).clicked() {
                            self.start();
                        }
                    } else {
                        let can_prepare = !self.is_preparing() && self.selected_display().is_some() && (self.source == SourceKind::TestPattern || !self.items.is_empty());
                        if big_button(ui, if self.is_preparing() { "Preparing\u{2026}" } else { "Prepare" }, ACCENT, can_prepare, size).clicked() {
                            self.prepare(&ctx);
                        }
                    }
                    ui.label(RichText::new("Esc or a mouse click on the\ntransmission screen stops it.").size(11.5).color(DIM));
                });
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    match (running, last) {
                        (Some((stats, hold, session)), _) => live_stats(ui, stats, *hold, session),
                        (None, Some(report)) => end_report(ui, report),
                        (None, None) => {
                            ui.label(RichText::new("Start turns the selected display into the transmitter: fullscreen, black background, one coded frame per data slot, shown pixel for pixel.").color(DIM));
                            ui.label(
                                RichText::new("The link is one-way. This side cannot know how much the receiver has decoded: watch the receiver for completion, then stop.")
                                    .color(DIM),
                            );
                        }
                    }
                });
            });
        });
    }

    /// The prepared frame must fit the display it will be shown on.
    fn display_fits(&self) -> bool {
        match (&self.prep, self.selected_display()) {
            (Prep::Ready { session, .. }, Some(d)) => session.info().width <= d.width && session.info().height <= d.height,
            _ => false,
        }
    }
}

impl eframe::App for ControlApp {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.draw(ui, Some(frame));
    }

    fn on_exit(&mut self) {
        self.link.post(Command::Stop);
    }
}

fn live_stats(ui: &mut Ui, stats: &LiveStats, hold: u32, session: &TxSession) {
    let (data_frames, _refreshes, late, present_hz) = link::snapshot(stats);
    let facts = stats.surface_facts();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 36.0;
        egui::Grid::new("live-a").num_columns(2).spacing([10.0, 6.0]).min_col_width(92.0).show(ui, |ui| {
            row(ui, "Data frames", RichText::new(util::count(data_frames)).monospace().color(TEXT));
            ui.label(RichText::new("Late frames").color(DIM)).on_hover_text(LATE_HELP);
            ui.label(RichText::new(util::count(late)).monospace().color(if late == 0 { TEXT } else { WARN })).on_hover_text(LATE_HELP);
            ui.end_row();
        });
        egui::Grid::new("live-b").num_columns(2).spacing([10.0, 6.0]).min_col_width(92.0).show(ui, |ui| {
            let rate = if present_hz > 0.0 {
                format!("{present_hz:.1} Hz measured \u{00b7} {:.1} data frames/s", present_hz / hold as f64)
            } else {
                "measuring\u{2026}".to_string()
            };
            row(ui, "Presentation", RichText::new(rate).color(TEXT));
            row(ui, "Stream sent", RichText::new(link::stream_position(session, data_frames)).color(TEXT));
        });
    });
    if let Some(f) = facts {
        if !f.fits {
            ui.label(
                RichText::new(format!(
                    "{ICON_WARN} The frame ({}\u{00d7}{}) is larger than the surface ({}\u{00d7}{}) and is cropped.",
                    f.frame_size.0, f.frame_size.1, f.surface_size.0, f.surface_size.1
                ))
                .size(12.0)
                .color(BAD),
            );
        } else if !f.exact_format {
            ui.label(RichText::new(format!("{ICON_WARN} Only an sRGB surface ({}) is available; colour values may not be byte-exact.", f.format)).size(12.0).color(WARN));
        }
    }
    ui.label(RichText::new("Receiver progress is not known here \u{2013} watch the receiver for completion.").size(12.0).color(DIM));
}

fn end_report(ui: &mut Ui, report: &EndReport) {
    match &report.outcome {
        Err(message) => {
            ui.label(RichText::new(format!("{ICON_WARN} Transmission failed")).color(BAD).strong());
            ui.label(RichText::new(message).color(DIM));
        }
        Ok(reason) => {
            let headline = match reason {
                StopReason::Operator => "Stopped.",
                StopReason::LimitReached => "Stopped: the configured amount of data was sent.",
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(RichText::new(headline).color(TEXT).strong());
                ui.label(RichText::new("Whether the transfer completed is shown on the receiver only.").color(DIM));
            });
            let sent = if report.stream_fraction > 0.0 { format!(" \u{00b7} {:.2}\u{00d7} the source data", report.stream_fraction) } else { String::new() };
            ui.label(RichText::new(format!("{} data frames in {}{sent}", util::count(report.data_frames), util::duration(report.elapsed.as_secs_f64()))).color(TEXT));
            ui.label(
                RichText::new(format!("{:.1} Hz average presentation \u{00b7} {} late {}", report.average_present_hz(), util::count(report.late), if report.late == 1 { "frame" } else { "frames" }))
                    .color(if report.late == 0 { DIM } else { WARN }),
            );
            if let Some(f) = &report.surface {
                ui.label(
                    RichText::new(format!(
                        "{} \u{00b7} {} \u{00b7} frame {}\u{00d7}{} at ({}, {}) of {}\u{00d7}{}",
                        f.adapter, f.format, f.frame_size.0, f.frame_size.1, f.origin.0, f.origin.1, f.surface_size.0, f.surface_size.1
                    ))
                    .size(11.5)
                    .color(DIM),
                );
            }
        }
    }
}

/// Shrink the whole UI if the fixed-size window would not fit the monitor it
/// is on (small or heavily scaled displays).
fn fit_to_monitor(ctx: &egui::Context) {
    let zoom = ctx.zoom_factor();
    // monitor size in egui points; multiply by the zoom to get OS points
    let Some(monitor) = ctx.input(|i| i.viewport().monitor_size) else { return };
    let wanted = zoom_for(monitor * zoom);
    if (wanted - zoom).abs() > 0.01 {
        ctx.set_zoom_factor(wanted);
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(WINDOW_SIZE.into()));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(WINDOW_SIZE.into()));
    }
}

/// Zoom factor that makes the window fit a monitor of `monitor` OS points,
/// leaving room for the title bar and the taskbar (about 32 + 48 points on
/// Windows 11).
fn zoom_for(monitor: Vec2) -> f32 {
    if monitor.x < 100.0 || monitor.y < 100.0 {
        return 1.0;
    }
    let fit = ((monitor.x - 24.0) / WINDOW_SIZE[0]).min((monitor.y - 80.0) / WINDOW_SIZE[1]);
    // steps of 5 % keep text crisp and avoid oscillation
    ((fit.min(1.0) * 20.0).floor() / 20.0).clamp(0.6, 1.0)
}

fn column(ui: &mut Ui, width: f32, height: f32, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(Vec2::new(width, height), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        add(ui);
    });
}

/// One row of the settings card: a fixed-width label and a control.
fn setting(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(LABEL_WIDTH, 26.0), Sense::hover());
        ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(13.5), DIM);
        add(ui);
    });
}

/// Explanatory line under a setting, aligned with the controls.
fn note(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(LABEL_WIDTH);
        ui.vertical(|ui| {
            ui.add(egui::Label::new(RichText::new(text).size(12.0).color(DIM)).wrap());
        });
    });
}

fn scan_summary(s: &ScanSummary) -> String {
    let plural = |n: usize, one: &str, many: &str| format!("{} {}", util::count(n as u64), if n == 1 { one } else { many });
    let mut parts = vec![plural(s.files, "file", "files")];
    if s.dirs > 0 {
        parts.push(plural(s.dirs, "folder", "folders"));
    }
    parts.push(util::bytes(s.bytes));
    parts.join(" \u{00b7} ")
}

fn split_path(path: &Path) -> (String, String) {
    let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let parent = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
    let name = if path.is_dir() { format!("{name}{}", std::path::MAIN_SEPARATOR) } else { name };
    (name, parent)
}

fn row(ui: &mut Ui, label: &str, value: RichText) {
    ui.label(RichText::new(label).color(DIM));
    ui.label(value);
    ui.end_row();
}

fn card<R>(ui: &mut Ui, title: &str, height: Option<f32>, add: impl FnOnce(&mut Ui) -> R) -> R {
    let margin = 14;
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(margin))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(height) = height {
                ui.set_min_height((height - 2.0 * margin as f32 - 2.0).max(0.0));
            }
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            ui.label(RichText::new(title.to_uppercase()).size(11.0).strong().color(DIM));
            ui.add_space(2.0);
            add(ui)
        })
        .inner
}

fn pill(ui: &mut Ui, text: &str, colour: Color32) {
    egui::Frame::new()
        .fill(colour.gamma_multiply(0.16))
        .stroke(Stroke::new(1.0, colour.gamma_multiply(0.6)))
        .corner_radius(CornerRadius::same(11))
        .inner_margin(Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).strong().color(colour));
        });
}

fn segment(ui: &mut Ui, current: &mut SourceKind, value: SourceKind, text: &str) {
    let selected = *current == value;
    let button = egui::Button::new(RichText::new(text).color(if selected { Color32::WHITE } else { DIM }))
        .fill(if selected { ACCENT } else { CARD_HI })
        .corner_radius(CornerRadius::same(7))
        .min_size(Vec2::new(0.0, 28.0));
    if ui.add(button).clicked() {
        *current = value;
    }
}

fn big_button(ui: &mut Ui, text: &str, colour: Color32, enabled: bool, size: Vec2) -> egui::Response {
    let fill = if enabled { colour } else { CARD_HI };
    let text = RichText::new(text).size(15.0).strong().color(if enabled { Color32::WHITE } else { DIM });
    // growing atoms on both sides centre the caption in the wide button
    let caption = (egui::Atom::grow(), text, egui::Atom::grow());
    ui.add_enabled(enabled, egui::Button::new(caption).fill(fill).corner_radius(CornerRadius::same(9)).min_size(size))
}

fn apply_style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = BG;
        v.window_fill = CARD;
        v.extreme_bg_color = BG;
        v.faint_bg_color = CARD_HI;
        v.override_text_color = None;
        v.selection.bg_fill = ACCENT.gamma_multiply(0.55);
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        v.hyperlink_color = ACCENT;
        v.warn_fg_color = WARN;
        v.error_fg_color = BAD;
        let radius = CornerRadius::same(7);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.noninteractive.corner_radius = radius;
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = radius;
            w.fg_stroke = Stroke::new(1.0, TEXT);
        }
        v.widgets.inactive.weak_bg_fill = CARD_HI;
        v.widgets.inactive.bg_fill = CARD_HI;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x2b, 0x30, 0x3a);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x4a, 0x52, 0x60));
        v.widgets.active.weak_bg_fill = Color32::from_rgb(0x32, 0x38, 0x44);
        v.widgets.open.weak_bg_fill = Color32::from_rgb(0x2b, 0x30, 0x3a);
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(8);
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
        style.spacing.button_padding = Vec2::new(10.0, 5.0);
        style.spacing.interact_size.y = 26.0;
        for (text_style, font) in style.text_styles.iter_mut() {
            font.size = match text_style {
                egui::TextStyle::Heading => 20.0,
                egui::TextStyle::Small => 11.0,
                _ => 13.5,
            };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::SurfaceFacts;
    use std::sync::atomic::Ordering;

    fn display(w: u32, h: u32, mhz: Option<u32>) -> DisplayInfo {
        DisplayInfo { name: "TEST".into(), width: w, height: h, x: 0, y: 0, refresh_mhz: mhz, scale_factor: 1.0, primary: true }
    }

    fn harness(displays: Vec<DisplayInfo>) -> (egui::Context, ControlApp, Link) {
        let ctx = egui::Context::default();
        let link = Link::default();
        {
            let mut s = link.lock();
            s.displays = displays;
            s.displays_rev = 1;
        }
        let app = ControlApp::new(&ctx, link.clone());
        (ctx, app, link)
    }

    fn frame(ctx: &egui::Context, app: &mut ControlApp) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(WINDOW_SIZE[0], WINDOW_SIZE[1]))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.draw(ui, None));
        // no renderer in tests: the font atlas upload is deliberately discarded
        output.textures_delta.clear();
    }

    fn wait_for(ctx: &egui::Context, app: &mut ControlApp, mut done: impl FnMut(&ControlApp) -> bool) {
        let deadline = Instant::now() + std::time::Duration::from_secs(60);
        loop {
            frame(ctx, app);
            if done(app) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Every non-ASCII character that appears in the sources that produce UI
    /// text (as a literal or as a `\u{..}` escape) must be in the bundled
    /// fonts, or it would show up as a box on a clean Windows installation.
    #[test]
    fn bundled_fonts_have_every_glyph_the_ui_uses() {
        let mut wanted = std::collections::BTreeSet::new();
        for source in [include_str!("ui.rs"), include_str!("link.rs"), include_str!("session.rs"), include_str!("util.rs")] {
            wanted.extend(source.chars().filter(|c| !c.is_ascii()));
            for escape in source.split("\\u{").skip(1) {
                let hex: String = escape.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
                if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    wanted.insert(c);
                }
            }
        }
        assert!(wanted.len() >= 8, "the scan found too few characters: {wanted:?}");
        let (ctx, mut app, _link) = harness(vec![display(1920, 1080, Some(60_000))]);
        frame(&ctx, &mut app);
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            let font = egui::FontId::new(13.5, family);
            let missing: Vec<String> = wanted.iter().filter(|&&c| !ctx.fonts_mut(|f| f.has_glyph(&font, c))).map(|c| format!("U+{:04X}", *c as u32)).collect();
            assert!(missing.is_empty(), "glyphs missing from the bundled fonts: {missing:?}");
        }
    }

    #[test]
    fn warns_about_refresh_rate_and_small_displays() {
        let (ctx, mut app, link) = harness(vec![display(1920, 1080, Some(60_000))]);
        frame(&ctx, &mut app);
        assert!(app.display_warnings().is_empty());
        for (d, needle) in [
            (display(1920, 1080, Some(144_000)), "not 60 Hz"),
            (display(1920, 1080, None), "unknown"),
            (display(600, 340, Some(60_000)), "at least 640"),
        ] {
            {
                let mut s = link.lock();
                s.displays = vec![d];
                s.displays_rev += 1;
            }
            frame(&ctx, &mut app);
            let warnings = app.display_warnings();
            assert!(warnings.iter().any(|w| w.contains(needle)), "{warnings:?} should mention {needle:?}");
        }
    }

    #[test]
    fn defaults_match_the_specification() {
        let (ctx, mut app, _link) = harness(vec![display(2560, 1440, Some(60_000)), display(1920, 1080, Some(60_000))]);
        // the primary flag decides, not the order
        app.link.lock().displays[0].primary = false;
        app.link.lock().displays_rev += 1;
        frame(&ctx, &mut app);
        assert_eq!(app.display, 1);
        // a first link: the sturdy black-and-white profile at 10 data frames per second
        assert_eq!(app.selected_profile().name, "sturdy");
        assert_eq!(session::DEFAULT_PROFILE, "sturdy");
        assert_eq!(app.hold(), 6);
        assert_eq!(app.hold_label(6), "10 fps \u{2013} frame held for 6 refreshes");
        assert_eq!(app.hold_label(12), "5 fps \u{2013} frame held for 12 refreshes");
        assert_eq!(app.hold_label(2), "30 fps \u{2013} frame held for 2 refreshes");
        assert_eq!(app.hold_label(1), "60 fps \u{2013} new frame every refresh");
        assert_eq!(session::HOLD_CHOICES, [1, 2, 3, 4, 6, 12]);
        assert_eq!(session::PARITY_CHOICES[app.parity], None);
        assert_eq!(session::STOP_CHOICES[app.stop_after], None);
    }

    #[test]
    fn prepare_then_start_posts_a_start_command_and_settings_invalidate() {
        let dir = std::env::temp_dir().join(format!("photon-ui-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("payload.bin");
        std::fs::write(&file, (0..200_000u32).map(|i| (i.wrapping_mul(2654435761) >> 11) as u8).collect::<Vec<u8>>()).unwrap();

        let (ctx, mut app, link) = harness(vec![display(1920, 1080, Some(60_000))]);
        frame(&ctx, &mut app);
        app.add_paths(&ctx, [file.clone(), file.clone()]);
        assert_eq!(app.items.len(), 1, "duplicates are ignored");
        wait_for(&ctx, &mut app, |a| matches!(a.scan, Scan::Done(_)));
        match &app.scan {
            Scan::Done(Ok(s)) => assert_eq!((s.files, s.bytes), (1, 200_000)),
            _ => panic!("scan failed"),
        }

        app.prepare(&ctx);
        assert!(app.is_preparing());
        wait_for(&ctx, &mut app, |a| !a.is_preparing());
        assert!(app.is_ready() && app.display_fits());

        app.start();
        let mut commands = std::mem::take(&mut link.lock().commands);
        match commands.pop() {
            Some(Command::Start(req)) => {
                assert_eq!((req.display, req.displays_rev, req.hold, req.stop_after), (0, 1, session::DEFAULT_HOLD, None));
                assert_eq!(req.session.info().file_bytes, 200_000);
                // a running transmission and its end report both render
                let stats = Arc::new(LiveStats::default());
                stats.data_frames.store(1234, Ordering::Relaxed);
                stats.present_mhz.store(59_980, Ordering::Relaxed);
                *stats.surface.lock().unwrap() = Some(SurfaceFacts {
                    adapter: "Test".into(),
                    format: "Bgra8Unorm".into(),
                    exact_format: true,
                    surface_size: (1920, 1080),
                    frame_size: (1920, 1080),
                    origin: (0, 0),
                    fits: true,
                });
                link.lock().run = RunState::Running { stats, hold: req.hold, session: req.session.clone() };
                frame(&ctx, &mut app);
                let mut state = link.lock();
                state.run = RunState::Idle;
                state.last = Some(EndReport {
                    outcome: Ok(StopReason::Operator),
                    data_frames: 1234,
                    refreshes: 2468,
                    late: 1,
                    elapsed: std::time::Duration::from_secs(41),
                    stream_fraction: 1.4,
                    surface: None,
                });
            }
            _ => panic!("expected a start command"),
        }
        frame(&ctx, &mut app);
        link.lock().last = Some(EndReport::failed("no adapter".into()));
        frame(&ctx, &mut app);

        // changing a setting that shapes the frames drops the prepared session
        app.profile = Profile::ALL.iter().position(|p| p.name == "robust").unwrap();
        frame(&ctx, &mut app);
        assert!(!app.is_ready());
        // ...while frame rate and stop-after do not
        app.prepare(&ctx);
        wait_for(&ctx, &mut app, |a| !a.is_preparing());
        app.hold = 0;
        app.stop_after = 2;
        frame(&ctx, &mut app);
        assert!(app.is_ready());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn window_is_zoomed_out_only_on_small_monitors() {
        // 1080p at 100 %, 125 % and 150 % scaling: no zoom needed
        for monitor in [Vec2::new(1920.0, 1080.0), Vec2::new(1536.0, 864.0), Vec2::new(1280.0, 720.0)] {
            assert_eq!(zoom_for(monitor), 1.0, "{monitor:?}");
        }
        // 1080p at 175 % and a 1366x768 panel at 125 %: shrink, but stay legible
        for monitor in [Vec2::new(1097.0, 617.0), Vec2::new(1093.0, 614.0)] {
            let zoom = zoom_for(monitor);
            assert!((0.6..1.0).contains(&zoom), "{monitor:?} -> {zoom}");
            assert!(WINDOW_SIZE[0] * zoom <= monitor.x && WINDOW_SIZE[1] * zoom <= monitor.y - 80.0, "{monitor:?} -> {zoom}");
        }
        assert_eq!(zoom_for(Vec2::ZERO), 1.0);
    }

    #[test]
    fn test_pattern_needs_no_files() {
        let (ctx, mut app, _link) = harness(vec![display(1920, 1080, Some(60_000))]);
        app.source = SourceKind::TestPattern;
        frame(&ctx, &mut app);
        app.prepare(&ctx);
        wait_for(&ctx, &mut app, |a| !a.is_preparing());
        assert!(app.is_ready());
        frame(&ctx, &mut app);
    }
}
