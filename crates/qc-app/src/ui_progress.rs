use crate::theme::{self, StatusDotKind};
use crate::ui_settings::load_window_icon;
use eframe::egui;
use qc_core::config::AppConfig;
use qc_core::converter::EngineId;
use qc_core::i18n::LocaleCatalog;
use qc_core::output::ConversionOutput;
use qc_engines::CREATE_NO_WINDOW;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

const REPAINT_POLL_INTERVAL: Duration = Duration::from_millis(50);
const PROGRESS_WINDOW_WIDTH: f32 = 420.0;
const PROGRESS_WINDOW_HEIGHT: f32 = 164.0;
const PROGRESS_WINDOW_ERROR_HEIGHT: f32 = 236.0;

/// Progress updates streamed from the background conversion coordinator into the taskbar window.
#[derive(Debug, Clone)]
pub enum ProgressMessage {
    Total(usize),
    EngineDownloading {
        engine: EngineId,
        fraction: f32,
    },
    ItemStarted {
        index: usize,
        name: String,
    },
    ItemProgress {
        index: usize,
        fraction: f32,
    },
    ItemFinished {
        index: usize,
        output: Result<ConversionOutput, String>,
    },
    AllDone {
        succeeded: usize,
        failed: usize,
        last_output: Option<PathBuf>,
    },
}

/// Opens the compact progress window until the user closes it.
pub fn run_progress_window(
    title: String,
    initial_messages: Vec<ProgressMessage>,
    rx: Receiver<ProgressMessage>,
    cancel: Arc<AtomicBool>,
) -> Result<(), String> {
    let config = AppConfig::load_from(&AppConfig::default_config_path());
    let os_locale = LocaleCatalog::detect_windows_locale();
    let catalog = LocaleCatalog::resolve(config.language, os_locale.as_deref());

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(title.clone())
        .with_inner_size([PROGRESS_WINDOW_WIDTH, PROGRESS_WINDOW_HEIGHT])
        .with_min_inner_size([360.0, 160.0]);
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        persist_window: false,
        ..Default::default()
    };

    eframe::run_native(
        &title,
        options,
        Box::new(move |cc| {
            theme::install(&cc.egui_ctx, config.theme);
            let mut app = ProgressApp::new(catalog, rx, cancel);
            for msg in initial_messages {
                app.apply_message(msg);
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| format!("failed to open progress window: {e}"))
}

struct ProgressApp {
    catalog: LocaleCatalog,
    rx: Receiver<ProgressMessage>,
    cancel: Arc<AtomicBool>,
    total: usize,
    completed_indices: BTreeSet<usize>,
    item_progress: BTreeMap<usize, f32>,
    succeeded: usize,
    failed: usize,
    current_index: usize,
    current_item: Option<String>,
    downloading: Option<(EngineId, f32)>,
    last_output: Option<PathBuf>,
    errors: Vec<String>,
    done: bool,
    cancel_requested: bool,
    expanded_for_errors: bool,
}

impl ProgressApp {
    fn new(
        catalog: LocaleCatalog,
        rx: Receiver<ProgressMessage>,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        Self {
            catalog,
            rx,
            cancel,
            total: 0,
            completed_indices: BTreeSet::new(),
            item_progress: BTreeMap::new(),
            succeeded: 0,
            failed: 0,
            current_index: 0,
            current_item: None,
            downloading: None,
            last_output: None,
            errors: Vec::new(),
            done: false,
            cancel_requested: false,
            expanded_for_errors: false,
        }
    }

    fn drain_messages(&mut self) {
        loop {
            match self.rx.try_recv() {
                Ok(msg) => self.apply_message(msg),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if !self.done {
                        self.done = true;
                        let completed = self.completed_indices.len();
                        if completed < self.total && self.failed == 0 {
                            self.failed = self.total.saturating_sub(completed);
                            self.errors.push("conversion worker stopped unexpectedly".to_string());
                        }
                    }
                    break;
                }
            }
        }
    }

    fn apply_message(&mut self, msg: ProgressMessage) {
        match msg {
            ProgressMessage::Total(n) => {
                self.total = n;
            }
            ProgressMessage::EngineDownloading { engine, fraction } => {
                let clamped = if fraction.is_finite() {
                    fraction.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                self.downloading = Some((engine, clamped));
            }
            ProgressMessage::ItemStarted { index, name } => {
                self.downloading = None;
                self.current_index = index;
                self.current_item = Some(name);
            }
            ProgressMessage::ItemProgress { index, fraction } => {
                if self.completed_indices.contains(&index) {
                    return;
                }
                if fraction.is_finite() {
                    let clamped = fraction.clamp(0.0, 1.0);
                    let entry = self.item_progress.entry(index).or_insert(0.0);
                    *entry = if entry.is_finite() {
                        entry.max(clamped)
                    } else {
                        clamped
                    };
                } else {
                    self.item_progress.entry(index).or_insert(f32::NAN);
                }
            }
            ProgressMessage::ItemFinished { index, output } => {
                if self.completed_indices.insert(index) {
                    self.item_progress.insert(index, 1.0);
                    match output {
                        Ok(out) => {
                            self.succeeded += 1;
                            self.last_output = Some(output_target_path(&out));
                        }
                        Err(err) => {
                            self.failed += 1;
                            self.errors.push(err);
                        }
                    }
                }
            }
            ProgressMessage::AllDone {
                succeeded,
                failed,
                last_output,
            } => {
                self.succeeded = succeeded;
                self.failed = failed;
                if let Some(path) = last_output {
                    self.last_output = Some(path);
                }
                self.downloading = None;
                self.current_item = None;
                self.done = true;
            }
        }
    }

    fn render_ui(&mut self, ui: &mut egui::Ui) {
        self.drain_messages();

        if ui.ctx().input(|i| i.viewport().close_requested()) && !self.done {
            self.cancel.store(true, Ordering::Relaxed);
            self.cancel_requested = true;
        }

        if !self.done {
            ui.ctx().request_repaint_after(REPAINT_POLL_INTERVAL);
        }

        if !self.errors.is_empty() && !self.expanded_for_errors {
            self.expanded_for_errors = true;
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::InnerSize(
                egui::vec2(PROGRESS_WINDOW_WIDTH, PROGRESS_WINDOW_ERROR_HEIGHT),
            ));
        }

        let pal = theme::palette(ui);

        egui::CentralPanel::default()
            .frame(theme::canvas_frame(&pal))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    theme::sheet_card(ui, |ui| {
                        if let Some((engine, frac)) = self.downloading {
                            ui.horizontal(|ui| {
                                theme::status_dot(ui, StatusDotKind::Busy);
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{}: {}",
                                        self.catalog.t("progress.downloading"),
                                        engine_display_name(engine)
                                    ))
                                    .strong()
                                    .color(pal.text_primary),
                                );
                            });
                            ui.add_space(8.0);
                            theme::progress_bar(ui, frac, None, false, true);
                        } else {
                            let (dot_kind, status_text) = if self.done {
                                if self.failed == 0 {
                                    (StatusDotKind::Ready, self.catalog.t("progress.done"))
                                } else {
                                    (StatusDotKind::Error, self.catalog.t("progress.done_errors"))
                                }
                            } else if let Some(name) = &self.current_item {
                                let shown_index = (self.current_index + 1).min(self.total.max(1));
                                (
                                    StatusDotKind::Busy,
                                    format!(
                                        "{} ({}/{}): {}",
                                        self.catalog.t("progress.converting"),
                                        shown_index,
                                        self.total.max(1),
                                        name
                                    ),
                                )
                            } else {
                                (StatusDotKind::Busy, self.catalog.t("progress.preparing"))
                            };

                            ui.horizontal(|ui| {
                                theme::status_dot(ui, dot_kind);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(status_text)
                                            .strong()
                                            .color(pal.text_primary),
                                    )
                                    .truncate(),
                                );
                            });
                            ui.add_space(8.0);

                            let single_indeterminate = !self.done
                                && self.total == 1
                                && self
                                    .item_progress
                                    .get(&0)
                                    .is_some_and(|v| !v.is_finite());

                            if single_indeterminate {
                                theme::progress_bar(ui, 0.0, None, true, false);
                            } else {
                                let progress = if self.done {
                                    1.0
                                } else if self.total == 0 {
                                    0.0
                                } else {
                                    let sum: f32 = self
                                        .item_progress
                                        .values()
                                        .filter(|v| v.is_finite())
                                        .map(|v| v.clamp(0.0, 1.0))
                                        .sum();
                                    (sum / self.total as f32).clamp(0.0, 1.0)
                                };
                                theme::progress_bar(ui, progress, None, false, true);
                            }
                        }

                        if !self.errors.is_empty() {
                            ui.add_space(8.0);
                            egui::Frame::new()
                                .fill(pal.error_bg)
                                .stroke(egui::Stroke::new(1.0, pal.error_border))
                                .corner_radius(egui::CornerRadius::same(6))
                                .inner_margin(egui::Margin::symmetric(8, 6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    egui::ScrollArea::vertical()
                                        .max_height(56.0)
                                        .show(ui, |ui| {
                                            for err in &self.errors {
                                                ui.colored_label(pal.error, err);
                                            }
                                        });
                                });
                        }
                    });

                    ui.add_space(10.0);

                    let row_h = ui.spacing().interact_size.y.max(28.0);
                    let row_w = ui.available_width().max(0.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(row_w, row_h),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if self.done {
                                if ui
                                    .add(
                                        egui::Button::new(self.catalog.t("progress.close"))
                                            .min_size(egui::vec2(0.0, 28.0)),
                                    )
                                    .clicked()
                                {
                                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                            } else {
                                let label = if self.cancel_requested {
                                    self.catalog.t("progress.cancelling")
                                } else {
                                    self.catalog.t("progress.cancel")
                                };
                                if ui
                                    .add_enabled(
                                        !self.cancel_requested,
                                        egui::Button::new(label).min_size(egui::vec2(0.0, 28.0)),
                                    )
                                    .clicked()
                                {
                                    self.cancel.store(true, Ordering::Relaxed);
                                    self.cancel_requested = true;
                                }
                            }

                            if let Some(output_path) = &self.last_output {
                                let open_resp = if self.done {
                                    theme::primary_button(
                                        ui,
                                        &self.catalog.t("progress.open_folder"),
                                    )
                                } else {
                                    ui.add(
                                        egui::Button::new(self.catalog.t("progress.open_folder"))
                                            .min_size(egui::vec2(0.0, 28.0)),
                                    )
                                };
                                if open_resp.clicked() {
                                    let _ = open_in_explorer(output_path);
                                }
                            }
                        },
                    );
                });
            });
    }
}

impl eframe::App for ProgressApp {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.render_ui(ui);
    }
}

fn output_target_path(output: &ConversionOutput) -> PathBuf {
    match output {
        ConversionOutput::SingleFile(path) => path.clone(),
        ConversionOutput::Directory { dir, files } => {
            files.first().cloned().unwrap_or_else(|| dir.clone())
        }
    }
}

fn engine_display_name(engine: EngineId) -> &'static str {
    match engine {
        EngineId::Builtin => "Built-in",
        EngineId::MsOffice => "Microsoft Office",
        EngineId::Ffmpeg => "FFmpeg",
        EngineId::LibreOffice => "LibreOffice",
        EngineId::PdfRenderer => "Poppler PDF",
        EngineId::ImageMagick => "ImageMagick",
    }
}

fn resolve_explorer_exe() -> PathBuf {
    resolve_explorer_exe_from(std::env::var_os("SystemRoot").as_deref())
}

fn resolve_explorer_exe_from(system_root: Option<&OsStr>) -> PathBuf {
    let root = system_root
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("explorer.exe")
}

fn explorer_select_arg(path: &Path) -> std::io::Result<String> {
    let raw_input = path.to_string_lossy();
    if raw_input.contains('"') || raw_input.contains('\0') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "path contains invalid characters",
        ));
    }
    let abs = std::path::absolute(path)?;
    let raw_abs = abs.to_string_lossy();
    if raw_abs.contains('"') || raw_abs.contains('\0') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "path contains invalid characters",
        ));
    }
    Ok(format!("/select,\"{raw_abs}\""))
}

/// Opens Windows Explorer selecting `path` without spawning a console window.
pub(crate) fn open_in_explorer(path: &Path) -> std::io::Result<()> {
    let select_arg = explorer_select_arg(path)?;
    Command::new(resolve_explorer_exe())
        .raw_arg(select_arg)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use qc_core::config::LanguageMode;

    #[test]
    fn progress_app_tracks_batch_and_errors_cleanly() {
        let catalog = LocaleCatalog::resolve(LanguageMode::English, None);
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut app = ProgressApp::new(catalog, rx, cancel);

        tx.send(ProgressMessage::Total(2)).unwrap();
        tx.send(ProgressMessage::EngineDownloading {
            engine: EngineId::Ffmpeg,
            fraction: 1.5,
        })
        .unwrap();
        app.drain_messages();
        assert_eq!(app.total, 2);
        assert_eq!(app.downloading, Some((EngineId::Ffmpeg, 1.0)));

        tx.send(ProgressMessage::ItemStarted {
            index: 0,
            name: "photo.jpg".to_string(),
        })
        .unwrap();
        tx.send(ProgressMessage::ItemFinished {
            index: 0,
            output: Ok(ConversionOutput::SingleFile(PathBuf::from(
                r"C:\out\photo.png",
            ))),
        })
        .unwrap();
        // Duplicate index must not double count.
        tx.send(ProgressMessage::ItemFinished {
            index: 0,
            output: Ok(ConversionOutput::SingleFile(PathBuf::from(
                r"C:\out\photo.png",
            ))),
        })
        .unwrap();
        tx.send(ProgressMessage::ItemFinished {
            index: 1,
            output: Err("decode failed".to_string()),
        })
        .unwrap();
        tx.send(ProgressMessage::AllDone {
            succeeded: 1,
            failed: 1,
            last_output: None,
        })
        .unwrap();

        app.drain_messages();
        assert!(app.done);
        assert_eq!(app.completed_indices.len(), 2);
        assert_eq!(app.succeeded, 1);
        assert_eq!(app.failed, 1);
        assert_eq!(app.errors, vec!["decode failed".to_string()]);
        assert_eq!(app.last_output, Some(PathBuf::from(r"C:\out\photo.png")));
    }

    #[test]
    fn open_in_explorer_rejects_quote_and_nul_injection() {
        assert!(open_in_explorer(Path::new(r#"C:\bad"path\file.png"#)).is_err());
        assert!(open_in_explorer(Path::new("C:\\bad\0path\\file.png")).is_err());
    }

    #[test]
    fn explorer_resolution_avoids_cwd_planting_and_absolutizes_target() {
        assert_eq!(
            resolve_explorer_exe_from(Some(OsStr::new(r"D:\WinOS"))),
            PathBuf::from(r"D:\WinOS\explorer.exe")
        );
        assert_eq!(
            resolve_explorer_exe_from(Some(OsStr::new(""))),
            PathBuf::from(r"C:\Windows\explorer.exe")
        );
        assert_eq!(
            resolve_explorer_exe_from(None),
            PathBuf::from(r"C:\Windows\explorer.exe")
        );

        let exe = resolve_explorer_exe();
        assert!(exe.is_absolute());
        assert!(exe.ends_with("explorer.exe"));

        let arg = explorer_select_arg(Path::new(r"out\photo.png")).unwrap();
        let expected_abs = std::path::absolute(Path::new(r"out\photo.png")).unwrap();
        assert_eq!(arg, format!("/select,\"{}\"", expected_abs.to_string_lossy()));
    }

    #[test]
    fn progress_window_stays_open_after_successful_completion() {
        let catalog = LocaleCatalog::resolve(LanguageMode::English, None);
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut app = ProgressApp::new(catalog, rx, cancel);

        tx.send(ProgressMessage::Total(1)).unwrap();
        tx.send(ProgressMessage::ItemFinished {
            index: 0,
            output: Ok(ConversionOutput::SingleFile(PathBuf::from(
                r"C:\out\photo.png",
            ))),
        })
        .unwrap();
        tx.send(ProgressMessage::AllDone {
            succeeded: 1,
            failed: 0,
            last_output: Some(PathBuf::from(r"C:\out\photo.png")),
        })
        .unwrap();

        let ctx = egui::Context::default();
        theme::install(&ctx, qc_core::config::ThemeMode::Dark);
        let mut content_bottom = 0.0f32;
        for _ in 0..5 {
            let raw_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(PROGRESS_WINDOW_WIDTH, PROGRESS_WINDOW_HEIGHT),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw_input, |ui| {
                app.render_ui(ui);
                content_bottom = ui.min_rect().bottom();
            });
            out.textures_delta.clear();
            let close_cmds = out
                .viewport_output
                .values()
                .flat_map(|v| v.commands.iter())
                .filter(|cmd| matches!(cmd, egui::ViewportCommand::Close))
                .count();
            assert_eq!(
                close_cmds, 0,
                "progress window must not auto-close on successful completion"
            );
        }
        assert!(app.done);
        assert_eq!(app.failed, 0);
        assert!(
            content_bottom <= PROGRESS_WINDOW_HEIGHT,
            "content overflowed progress window height: {content_bottom} > {PROGRESS_WINDOW_HEIGHT}"
        );
    }
}
