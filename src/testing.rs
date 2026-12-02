//! Headless testing fake (`TauriFake`) for testing Laravel Rust desktop handlers without launching
//! a GUI window or display server.
//!
//! ```no_run
//! use laravel::Application;
//! use laravel_rust_tauri::testing::{ApplicationBuilderExt, TauriFake};
//!
//! let fake = TauriFake::new();
//! fake.script_confirm(true);
//!
//! let app = Application::configure()
//!     .for_testing(env!("CARGO_MANIFEST_DIR"))
//!     .with_tauri_fake(&fake)
//!     .create();
//! ```

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use laravel::foundation::ApplicationBuilder;

use crate::handle::Tauri;

/// A recorded window creation request on [`TauriFake`].
#[derive(Debug, Clone, PartialEq)]
pub struct OpenedWindow {
    /// Window label.
    pub label: String,
    /// Window title.
    pub title: String,
    /// Target path or URL requested.
    pub target: String,
    /// Logical width.
    pub width: f64,
    /// Logical height.
    pub height: f64,
}

/// A recorded notification sent via [`Tauri::notify`] or [`Tauri::notification`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentNotification {
    /// Notification title.
    pub title: String,
    /// Optional notification body.
    pub body: Option<String>,
}

/// A recorded message or file dialog request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordedDialog {
    /// Informational/warning/error message alert.
    Message {
        /// Optional dialog title.
        title: Option<String>,
        /// Dialog body text.
        message: String,
    },
    /// Confirmation prompt.
    Confirm {
        /// Optional dialog title.
        title: Option<String>,
        /// Confirmation prompt text.
        message: String,
        /// Scripted result returned to the caller.
        accepted: bool,
    },
    /// Single-file open picker.
    OpenFile {
        /// Optional dialog title.
        title: Option<String>,
        /// Scripted path returned.
        selected: Option<PathBuf>,
    },
    /// Multi-file open picker.
    OpenFiles {
        /// Optional dialog title.
        title: Option<String>,
        /// Scripted paths returned.
        selected: Option<Vec<PathBuf>>,
    },
    /// Folder picker.
    OpenFolder {
        /// Optional dialog title.
        title: Option<String>,
        /// Scripted folder path returned.
        selected: Option<PathBuf>,
    },
    /// Save-file picker.
    SaveFile {
        /// Optional dialog title.
        title: Option<String>,
        /// Default file name suggested.
        file_name: Option<String>,
        /// Scripted path returned.
        selected: Option<PathBuf>,
    },
}

/// A recorded frontend event emitted to the WebView.
#[derive(Debug, Clone, PartialEq)]
pub struct EmittedFrontendEvent {
    /// Optional target window label (`None` means broadcast to all windows).
    pub target: Option<String>,
    /// Event name.
    pub event: String,
    /// Serialized JSON payload.
    pub payload: serde_json::Value,
}

#[derive(Debug)]
pub(crate) struct FakeState {
    pub(crate) base_url: String,
    pub(crate) data_dir: PathBuf,
    pub(crate) opened_windows: Vec<OpenedWindow>,
    pub(crate) closed_windows: Vec<String>,
    pub(crate) focused_windows: Vec<String>,
    pub(crate) shown_windows: Vec<String>,
    pub(crate) hidden_windows: Vec<String>,
    pub(crate) window_titles: Vec<(String, String)>,
    pub(crate) navigations: Vec<(String, String)>,
    pub(crate) evals: Vec<(String, String)>,
    pub(crate) notifications: Vec<SentNotification>,
    pub(crate) dialogs: Vec<RecordedDialog>,
    pub(crate) clipboard: Option<String>,
    pub(crate) opened_urls: Vec<String>,
    pub(crate) opened_paths: Vec<PathBuf>,
    pub(crate) revealed_paths: Vec<PathBuf>,
    pub(crate) emitted_events: Vec<EmittedFrontendEvent>,
    pub(crate) tray_tooltips: Vec<String>,
    pub(crate) quit_requested: bool,
    pub(crate) exit_code: Option<i32>,
    pub(crate) confirm_queue: VecDeque<bool>,
    pub(crate) open_file_queue: VecDeque<Option<PathBuf>>,
    pub(crate) open_files_queue: VecDeque<Option<Vec<PathBuf>>>,
    pub(crate) open_folder_queue: VecDeque<Option<PathBuf>>,
    pub(crate) save_file_queue: VecDeque<Option<PathBuf>>,
}

impl Default for FakeState {
    fn default() -> Self {
        Self {
            base_url: "http://127.0.0.1:0".to_owned(),
            data_dir: std::env::temp_dir().join("laravel-rust-tauri-test"),
            opened_windows: Vec::new(),
            closed_windows: Vec::new(),
            focused_windows: Vec::new(),
            shown_windows: Vec::new(),
            hidden_windows: Vec::new(),
            window_titles: Vec::new(),
            navigations: Vec::new(),
            evals: Vec::new(),
            notifications: Vec::new(),
            dialogs: Vec::new(),
            clipboard: None,
            opened_urls: Vec::new(),
            opened_paths: Vec::new(),
            revealed_paths: Vec::new(),
            emitted_events: Vec::new(),
            tray_tooltips: Vec::new(),
            quit_requested: false,
            exit_code: None,
            confirm_queue: VecDeque::new(),
            open_file_queue: VecDeque::new(),
            open_files_queue: VecDeque::new(),
            open_folder_queue: VecDeque::new(),
            save_file_queue: VecDeque::new(),
        }
    }
}

/// Recording and scripting test double for [`Tauri`].
///
/// Clone freely: all clones observe and script the same underlying fake state.
#[derive(Debug, Clone, Default)]
pub struct TauriFake {
    pub(crate) state: Arc<Mutex<FakeState>>,
}

impl TauriFake {
    /// Create a fresh fake desktop handle.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Override the simulated base URL reported by [`Tauri::base_url`].
    #[must_use]
    pub fn with_base_url(self, url: impl Into<String>) -> Self {
        self.lock().base_url = url.into();
        self
    }

    /// Override the simulated OS app-data directory reported by [`Tauri::data_dir`].
    #[must_use]
    pub fn with_data_dir(self, dir: impl Into<PathBuf>) -> Self {
        self.lock().data_dir = dir.into();
        self
    }

    /// Build a [`Tauri`] service backed by this fake, suitable for DI registration.
    #[must_use]
    pub fn handle(&self) -> Tauri {
        Tauri::from_fake(Arc::clone(&self.state))
    }

    /// Script the next result of `tauri.dialog().confirm(...)`.
    pub fn script_confirm(&self, accepted: bool) -> &Self {
        self.lock().confirm_queue.push_back(accepted);
        self
    }

    /// Script the next result of `tauri.dialog().open_file(...)`.
    pub fn script_open_file(&self, path: Option<PathBuf>) -> &Self {
        self.lock().open_file_queue.push_back(path);
        self
    }

    /// Script the next result of `tauri.dialog().open_files(...)`.
    pub fn script_open_files(&self, paths: Option<Vec<PathBuf>>) -> &Self {
        self.lock().open_files_queue.push_back(paths);
        self
    }

    /// Script the next result of `tauri.dialog().open_folder(...)`.
    pub fn script_open_folder(&self, path: Option<PathBuf>) -> &Self {
        self.lock().open_folder_queue.push_back(path);
        self
    }

    /// Script the next result of `tauri.dialog().save_file(...)`.
    pub fn script_save_file(&self, path: Option<PathBuf>) -> &Self {
        self.lock().save_file_queue.push_back(path);
        self
    }

    /// Seed the simulated system clipboard with `text`.
    pub fn script_clipboard(&self, text: impl Into<String>) -> &Self {
        self.lock().clipboard = Some(text.into());
        self
    }

    /// Snapshot all recorded opened windows.
    #[must_use]
    pub fn opened_windows(&self) -> Vec<OpenedWindow> {
        self.lock().opened_windows.clone()
    }

    /// Snapshot all recorded notifications.
    #[must_use]
    pub fn notifications(&self) -> Vec<SentNotification> {
        self.lock().notifications.clone()
    }

    /// Snapshot all recorded dialogs.
    #[must_use]
    pub fn dialogs(&self) -> Vec<RecordedDialog> {
        self.lock().dialogs.clone()
    }

    /// Snapshot the current simulated clipboard text.
    #[must_use]
    pub fn clipboard(&self) -> Option<String> {
        self.lock().clipboard.clone()
    }

    /// Snapshot all URLs passed to [`Tauri::open_url`].
    #[must_use]
    pub fn opened_urls(&self) -> Vec<String> {
        self.lock().opened_urls.clone()
    }

    /// Snapshot all paths passed to [`Tauri::open_path`].
    #[must_use]
    pub fn opened_paths(&self) -> Vec<PathBuf> {
        self.lock().opened_paths.clone()
    }

    /// Snapshot all paths passed to [`Tauri::reveal_in_dir`].
    #[must_use]
    pub fn revealed_paths(&self) -> Vec<PathBuf> {
        self.lock().revealed_paths.clone()
    }

    /// Snapshot all frontend events emitted via [`Tauri::emit`] / [`Tauri::emit_to`].
    #[must_use]
    pub fn emitted_events(&self) -> Vec<EmittedFrontendEvent> {
        self.lock().emitted_events.clone()
    }

    /// Snapshot all recorded window navigations `(label, target)`.
    #[must_use]
    pub fn navigations(&self) -> Vec<(String, String)> {
        self.lock().navigations.clone()
    }

    /// Assert that a notification with `title` was sent.
    #[track_caller]
    pub fn assert_notified(&self, title: &str) -> &Self {
        let notifications = self.notifications();
        assert!(
            notifications.iter().any(|n| n.title == title),
            "expected a notification titled `{title}`, got: {notifications:?}"
        );
        self
    }

    /// Assert the exact number of notifications sent.
    #[track_caller]
    pub fn assert_notified_count(&self, expected: usize) -> &Self {
        let notifications = self.notifications();
        assert_eq!(
            notifications.len(),
            expected,
            "expected {expected} notification(s), got {}: {notifications:?}",
            notifications.len()
        );
        self
    }

    /// Assert that a window with `label` was opened.
    #[track_caller]
    pub fn assert_window_opened(&self, label: &str) -> &Self {
        let windows = self.opened_windows();
        assert!(
            windows.iter().any(|w| w.label == label),
            "expected window `{label}` to be opened, got: {windows:?}"
        );
        self
    }

    /// Assert that a window with `label` was closed.
    #[track_caller]
    pub fn assert_window_closed(&self, label: &str) -> &Self {
        let closed = self.lock().closed_windows.clone();
        assert!(
            closed.iter().any(|w| w == label),
            "expected window `{label}` to be closed, got: {closed:?}"
        );
        self
    }

    /// Assert that window `label` navigated to a URL ending with `target`.
    #[track_caller]
    pub fn assert_navigated(&self, label: &str, target: &str) -> &Self {
        let navigations = self.navigations();
        assert!(
            navigations
                .iter()
                .any(|(w, u)| w == label && (u == target || u.ends_with(target))),
            "expected window `{label}` to navigate to `{target}`, got: {navigations:?}"
        );
        self
    }

    /// Assert that an external URL was opened.
    #[track_caller]
    pub fn assert_opened_url(&self, url: &str) -> &Self {
        let urls = self.opened_urls();
        assert!(
            urls.iter().any(|u| u == url),
            "expected external URL `{url}` to be opened, got: {urls:?}"
        );
        self
    }

    /// Assert that a filesystem path was opened.
    #[track_caller]
    pub fn assert_opened_path(&self, path: impl AsRef<Path>) -> &Self {
        let path = path.as_ref();
        let paths = self.opened_paths();
        assert!(
            paths.iter().any(|p| p == path),
            "expected path `{}` to be opened, got: {paths:?}",
            path.display()
        );
        self
    }

    /// Assert that a filesystem path was revealed in the system file manager.
    #[track_caller]
    pub fn assert_revealed_in_dir(&self, path: impl AsRef<Path>) -> &Self {
        let path = path.as_ref();
        let paths = self.revealed_paths();
        assert!(
            paths.iter().any(|p| p == path),
            "expected path `{}` to be revealed, got: {paths:?}",
            path.display()
        );
        self
    }

    /// Assert the simulated clipboard contains `expected`.
    #[track_caller]
    pub fn assert_clipboard_equals(&self, expected: &str) -> &Self {
        assert_eq!(self.clipboard().as_deref(), Some(expected));
        self
    }

    /// Assert a frontend event named `event` was emitted.
    #[track_caller]
    pub fn assert_frontend_emitted(&self, event: &str) -> &Self {
        let events = self.emitted_events();
        assert!(
            events.iter().any(|e| e.event == event),
            "expected frontend event `{event}` to be emitted, got: {events:?}"
        );
        self
    }

    /// Assert that the application requested to quit.
    #[track_caller]
    pub fn assert_quit_requested(&self) -> &Self {
        assert!(self.lock().quit_requested, "expected quit to be requested");
        self
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Convenience extension on [`ApplicationBuilder`] for wiring a [`TauriFake`] in tests.
pub trait ApplicationBuilderExt {
    /// Register `fake` as the application's [`Tauri`] service, replacing any detached default.
    fn with_tauri_fake(self, fake: &TauriFake) -> Self;
}

impl ApplicationBuilderExt for ApplicationBuilder {
    fn with_tauri_fake(self, fake: &TauriFake) -> Self {
        let handle = fake.handle();
        self.with_services(move |app| {
            app.instance(handle);
        })
    }
}
