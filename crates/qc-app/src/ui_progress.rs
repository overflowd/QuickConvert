//! Compact Forged Instrument progress window built on `iced 0.14` (`tiny-skia`).

use crate::dwm;
use crate::icons::{self, Icon};
use crate::smooth_scroll::smooth_scroll;
use crate::theme::{self, StatusDotKind};
use crate::ui_settings::load_window_icon;
use iced::futures::channel::mpsc as futures_mpsc;
use iced::keyboard::{self, key::Named, Key};
use iced::widget::{button, column, container, progress_bar, row, scrollable, space, text};
use iced::{window, Alignment, Element, Length, Size, Subscription, Task};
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
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PROGRESS_WINDOW_WIDTH: f32 = 420.0;
const PROGRESS_WINDOW_HEIGHT: f32 = 168.0;
const PROGRESS_WINDOW_ERROR_HEIGHT: f32 = 248.0;
const INDETERMINATE_TICK_MS: u64 = 33;

/// Progress updates streamed from the background conversion coordinator into the progress window.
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

#[derive(Debug, Clone)]
enum UiMessage {
    WindowOpened(window::Id),
    CloseRequested(window::Id),
    Incoming(ProgressMessage),
    IndeterminateTick,
    CancelClicked,
    OpenFolderClicked,
    CloseClicked,
    EscapePressed,
}

struct BootPayload {
    title: String,
    catalog: LocaleCatalog,
    initial_messages: Vec<ProgressMessage>,
    rx: Receiver<ProgressMessage>,
    cancel: Arc<AtomicBool>,
}

/// Opens the compact Forged Instrument progress window until the user closes it.
pub fn run_progress_window(
    title: String,
    initial_messages: Vec<ProgressMessage>,
    rx: Receiver<ProgressMessage>,
    cancel: Arc<AtomicBool>,
) -> Result<(), String> {
    let config = AppConfig::load_from(&AppConfig::default_config_path());
    let os_locale = LocaleCatalog::detect_windows_locale();
    let catalog = LocaleCatalog::resolve(config.language, os_locale.as_deref());

    let boot_cell = Arc::new(Mutex::new(Some(BootPayload {
        title: title.clone(),
        catalog,
        initial_messages,
        rx,
        cancel,
    })));

    let window_settings = window::Settings {
        size: Size::new(PROGRESS_WINDOW_WIDTH, PROGRESS_WINDOW_HEIGHT),
        min_size: Some(Size::new(360.0, 164.0)),
        position: window::Position::Centered,
        resizable: true,
        decorations: true,
        exit_on_close_request: false,
        icon: load_window_icon(),
        ..Default::default()
    };

    let boot_cell_clone = Arc::clone(&boot_cell);
    iced::application(
        move || {
            let payload = boot_cell_clone
                .lock()
                .ok()
                .and_then(|mut guard| guard.take())
                .expect("progress boot payload consumed once");
            ProgressApp::boot(payload)
        },
        ProgressApp::update,
        ProgressApp::view,
    )
    .title(ProgressApp::title)
    .theme(|_: &ProgressApp| theme::app_theme())
    .subscription(ProgressApp::subscription)
    .window(window_settings)
    .default_font(theme::FONT_UI)
    .run()
    .map_err(|e| format!("failed to open progress window: {e}"))
}

struct ProgressApp {
    title: String,
    catalog: LocaleCatalog,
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
    indeterminate_phase: f32,
}

impl ProgressApp {
    fn new(title: String, catalog: LocaleCatalog, cancel: Arc<AtomicBool>) -> Self {
        Self {
            title,
            catalog,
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
            indeterminate_phase: 0.0,
        }
    }

    fn boot(payload: BootPayload) -> (Self, Task<UiMessage>) {
        let mut app = Self::new(payload.title, payload.catalog, payload.cancel);
        for msg in payload.initial_messages {
            app.apply_message(msg);
        }

        // Bridge the blocking std::sync::mpsc receiver onto an event-driven iced stream.
        let (tx, stream_rx) = futures_mpsc::unbounded();
        let rx = payload.rx;
        let _ = std::thread::Builder::new()
            .name("qc-progress-bridge".to_string())
            .spawn(move || {
                while let Ok(msg) = rx.recv() {
                    if tx.unbounded_send(msg).is_err() {
                        break;
                    }
                }
            });

        let mut tasks = vec![Task::run(stream_rx, UiMessage::Incoming)];
        if !app.errors.is_empty() && !app.expanded_for_errors {
            app.expanded_for_errors = true;
            tasks.push(window::latest().and_then(|id| {
                window::resize(id, Size::new(PROGRESS_WINDOW_WIDTH, PROGRESS_WINDOW_ERROR_HEIGHT))
            }));
        }

        (app, Task::batch(tasks))
    }

    fn title(&self) -> String {
        self.title.clone()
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

    fn is_single_indeterminate(&self) -> bool {
        self.downloading.is_none()
            && !self.done
            && self.total == 1
            && self
                .item_progress
                .get(&0)
                .is_some_and(|v| !v.is_finite())
    }

    fn aggregate_fraction(&self) -> f32 {
        if let Some((_, frac)) = self.downloading {
            return frac.clamp(0.0, 1.0);
        }
        if self.done {
            return 1.0;
        }
        if self.total == 0 {
            return 0.0;
        }
        let sum: f32 = self
            .item_progress
            .values()
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .sum();
        (sum / self.total as f32).clamp(0.0, 1.0)
    }

    fn update(&mut self, message: UiMessage) -> Task<UiMessage> {
        match message {
            UiMessage::WindowOpened(id) => dwm::apply_dark_titlebar(id),
            UiMessage::CloseRequested(id) => {
                if !self.done {
                    self.cancel.store(true, Ordering::Relaxed);
                    self.cancel_requested = true;
                }
                window::close(id)
            }
            UiMessage::Incoming(msg) => {
                self.apply_message(msg);
                if !self.errors.is_empty() && !self.expanded_for_errors {
                    self.expanded_for_errors = true;
                    return window::latest().and_then(|id| {
                        window::resize(
                            id,
                            Size::new(PROGRESS_WINDOW_WIDTH, PROGRESS_WINDOW_ERROR_HEIGHT),
                        )
                    });
                }
                Task::none()
            }
            UiMessage::IndeterminateTick => {
                self.indeterminate_phase = (self.indeterminate_phase + 0.018).rem_euclid(1.0);
                Task::none()
            }
            UiMessage::CancelClicked => {
                self.cancel.store(true, Ordering::Relaxed);
                self.cancel_requested = true;
                Task::none()
            }
            UiMessage::OpenFolderClicked => {
                if let Some(output_path) = &self.last_output {
                    let _ = open_in_explorer(output_path);
                }
                Task::none()
            }
            UiMessage::CloseClicked => window::latest().and_then(window::close),
            UiMessage::EscapePressed => {
                if self.done {
                    window::latest().and_then(window::close)
                } else {
                    Task::none()
                }
            }
        }
    }

    fn subscription(&self) -> Subscription<UiMessage> {
        let mut subs = vec![
            window::open_events().map(UiMessage::WindowOpened),
            window::close_requests().map(UiMessage::CloseRequested),
            keyboard::listen().filter_map(|event| match event {
                keyboard::Event::KeyPressed {
                    key: Key::Named(Named::Escape),
                    ..
                } => Some(UiMessage::EscapePressed),
                _ => None,
            }),
        ];

        if self.is_single_indeterminate() {
            subs.push(
                iced::time::every(Duration::from_millis(INDETERMINATE_TICK_MS))
                    .map(|_| UiMessage::IndeterminateTick),
            );
        }

        Subscription::batch(subs)
    }

    fn view(&self) -> Element<'_, UiMessage> {
        let (dot_kind, status_label, right_meta) = if let Some((engine, frac)) = self.downloading {
            (
                StatusDotKind::Busy,
                format!(
                    "{}: {}",
                    self.catalog.t("progress.downloading"),
                    engine_display_name(engine)
                ),
                format!("{:.0}%", frac.clamp(0.0, 1.0) * 100.0),
            )
        } else if self.done {
            let dot = if self.failed == 0 {
                StatusDotKind::Ready
            } else {
                StatusDotKind::Error
            };
            let title = if self.failed == 0 {
                self.catalog.t("progress.done")
            } else {
                self.catalog.t("progress.done_errors")
            };
            let meta = if self.total > 1 {
                format!("{}/{}", self.succeeded, self.total)
            } else {
                "100%".to_string()
            };
            (dot, title, meta)
        } else if let Some(name) = &self.current_item {
            let shown_index = (self.current_index + 1).min(self.total.max(1));
            let title = format!("{}: {name}", self.catalog.t("progress.converting"));
            let meta = if self.is_single_indeterminate() {
                String::new()
            } else if self.total > 1 {
                format!(
                    "{shown_index}/{} · {:.0}%",
                    self.total,
                    self.aggregate_fraction() * 100.0
                )
            } else {
                format!("{:.0}%", self.aggregate_fraction() * 100.0)
            };
            (StatusDotKind::Busy, title, meta)
        } else {
            (
                StatusDotKind::Busy,
                self.catalog.t("progress.preparing"),
                String::new(),
            )
        };

        let header = row![
            theme::status_dot(dot_kind),
            text(status_label)
                .font(theme::FONT_UI_SEMIBOLD)
                .size(13.5)
                .color(theme::TEXT_PRIMARY)
                .width(Length::Fill)
                .wrapping(text::Wrapping::None),
            text(right_meta)
                .font(theme::FONT_MONO)
                .size(12.0)
                .color(if self.done && self.failed > 0 {
                    theme::ERROR
                } else {
                    theme::ACCENT_TEXT
                }),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let bar: Element<'_, UiMessage> = if self.is_single_indeterminate() {
            theme::indeterminate_progress_bar(self.indeterminate_phase)
        } else {
            progress_bar(0.0..=1.0, self.aggregate_fraction())
                .girth(Length::Fixed(8.0))
                .style(theme::progress_bar_style)
                .into()
        };

        let mut card_content = column![header, bar].spacing(12).width(Length::Fill);

        if !self.errors.is_empty() {
            let err_rows = column(
                self.errors
                    .iter()
                    .map(|err| {
                        text(err)
                            .font(theme::FONT_MONO)
                            .size(11.5)
                            .color(theme::ERROR)
                            .into()
                    })
                    .collect::<Vec<Element<'_, UiMessage>>>(),
            )
            .spacing(4);

            let err_box = container(smooth_scroll(
                scrollable(err_rows)
                    .height(Length::Fixed(64.0))
                    .style(theme::scrollable_style),
            ))
            .padding([8, 10])
            .width(Length::Fill)
            .style(theme::error_box_style);

            card_content = card_content.push(err_box);
        }

        let card = container(card_content)
            .padding([14, 16])
            .width(Length::Fill)
            .style(theme::card_style);

        let mut actions = row![space().width(Length::Fill)]
            .spacing(8)
            .align_y(Alignment::Center);

        if self.last_output.is_some() {
            let icon_color = if self.done {
                theme::ON_ACCENT
            } else {
                theme::TEXT_SECONDARY
            };
            let open_label = row![
                icons::icon(Icon::FolderOpen, 14.0, icon_color),
                text(self.catalog.t("progress.open_folder"))
                    .font(if self.done {
                        theme::FONT_UI_SEMIBOLD
                    } else {
                        theme::FONT_UI
                    })
                    .size(13.0),
            ]
            .spacing(6)
            .align_y(Alignment::Center);

            let open_btn = button(open_label)
                .padding([6, 14])
                .style(if self.done {
                    theme::primary_button_style
                } else {
                    theme::secondary_button_style
                })
                .on_press(UiMessage::OpenFolderClicked);

            actions = actions.push(open_btn);
        }

        if self.done {
            let close_btn = button(text(self.catalog.t("progress.close")).size(13.0))
                .padding([6, 14])
                .style(theme::secondary_button_style)
                .on_press(UiMessage::CloseClicked);
            actions = actions.push(close_btn);
        } else {
            let label = if self.cancel_requested {
                self.catalog.t("progress.cancelling")
            } else {
                self.catalog.t("progress.cancel")
            };
            let mut cancel_btn = button(text(label).size(13.0))
                .padding([6, 14])
                .style(theme::secondary_button_style);
            if !self.cancel_requested {
                cancel_btn = cancel_btn.on_press(UiMessage::CancelClicked);
            }
            actions = actions.push(cancel_btn);
        }

        let shell = column![card, space().height(Length::Fill), actions]
            .spacing(12)
            .width(Length::Fill)
            .height(Length::Fill);

        container(shell)
            .padding(16)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::content_style)
            .into()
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
        let cancel = Arc::new(AtomicBool::new(false));
        let mut app = ProgressApp::new("QuickConvert".into(), catalog, cancel);

        app.apply_message(ProgressMessage::Total(2));
        app.apply_message(ProgressMessage::EngineDownloading {
            engine: EngineId::Ffmpeg,
            fraction: 1.5,
        });
        assert_eq!(app.total, 2);
        assert_eq!(app.downloading, Some((EngineId::Ffmpeg, 1.0)));

        app.apply_message(ProgressMessage::ItemStarted {
            index: 0,
            name: "photo.jpg".to_string(),
        });
        app.apply_message(ProgressMessage::ItemFinished {
            index: 0,
            output: Ok(ConversionOutput::SingleFile(PathBuf::from(
                r"C:\out\photo.png",
            ))),
        });
        // Duplicate index must not double count.
        app.apply_message(ProgressMessage::ItemFinished {
            index: 0,
            output: Ok(ConversionOutput::SingleFile(PathBuf::from(
                r"C:\out\photo.png",
            ))),
        });
        app.apply_message(ProgressMessage::ItemFinished {
            index: 1,
            output: Err("decode failed".to_string()),
        });
        app.apply_message(ProgressMessage::AllDone {
            succeeded: 1,
            failed: 1,
            last_output: None,
        });

        assert!(app.done);
        assert_eq!(app.completed_indices.len(), 2);
        assert_eq!(app.succeeded, 1);
        assert_eq!(app.failed, 1);
        assert_eq!(app.errors, vec!["decode failed".to_string()]);
        assert_eq!(app.last_output, Some(PathBuf::from(r"C:\out\photo.png")));
        assert_eq!(app.aggregate_fraction(), 1.0);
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
        let cancel = Arc::new(AtomicBool::new(false));
        let mut app = ProgressApp::new("QuickConvert".into(), catalog, cancel);

        let _ = app.update(UiMessage::Incoming(ProgressMessage::Total(1)));
        let _ = app.update(UiMessage::Incoming(ProgressMessage::ItemFinished {
            index: 0,
            output: Ok(ConversionOutput::SingleFile(PathBuf::from(
                r"C:\out\photo.png",
            ))),
        }));
        let _ = app.update(UiMessage::Incoming(ProgressMessage::AllDone {
            succeeded: 1,
            failed: 0,
            last_output: Some(PathBuf::from(r"C:\out\photo.png")),
        }));

        assert!(app.done);
        assert_eq!(app.failed, 0);
        assert!(!app.is_single_indeterminate());
        assert!(!app.expanded_for_errors);
        // Building the view in completed state must succeed cleanly.
        let _ = app.view();
    }
}
