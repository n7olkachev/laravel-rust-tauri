//! Typed configuration section for `laravel-rust-tauri`.
//!
//! Register [`TauriServiceProvider`](crate::TauriServiceProvider) in `src/app.rs` to load
//! `TAURI_*` variables into Laravel's configuration, or read `config.section::<TauriConfig>()`.

use laravel::config::Section;

/// Environment-driven defaults for the desktop shell.
///
/// Explicit builder calls on [`Desktop`](crate::Desktop) take precedence over these defaults.
#[derive(Debug, Clone, Section)]
pub struct TauriConfig {
    /// Initial window title (`TAURI_WINDOW_TITLE`).
    #[env("TAURI_WINDOW_TITLE")]
    pub window_title: Option<String>,

    /// Initial window width in logical pixels (`TAURI_WINDOW_WIDTH`, default `1200.0`).
    #[env("TAURI_WINDOW_WIDTH", default = 1200.0)]
    pub window_width: f64,

    /// Initial window height in logical pixels (`TAURI_WINDOW_HEIGHT`, default `800.0`).
    #[env("TAURI_WINDOW_HEIGHT", default = 800.0)]
    pub window_height: f64,

    /// Initial Laravel route loaded in the main window (`TAURI_START_PATH`, default `"/"`).
    #[env("TAURI_START_PATH", default = "/")]
    pub start_path: String,

    /// Optional external dev URL (for example a Vite proxy) loaded instead of the embedded server
    /// (`TAURI_DEV_URL`).
    #[env("TAURI_DEV_URL")]
    pub dev_url: Option<String>,

    /// Whether to run `migrate --force` automatically before opening the window
    /// (`TAURI_AUTO_MIGRATE`, default `false`).
    #[env("TAURI_AUTO_MIGRATE", default = false)]
    pub auto_migrate: bool,

    /// Whether to open WebView developer tools when the main window starts
    /// (`TAURI_OPEN_DEVTOOLS`, default `false`).
    #[env("TAURI_OPEN_DEVTOOLS", default = false)]
    pub open_devtools: bool,

    /// Hide the main window instead of closing it when the user clicks the window close button
    /// (`TAURI_HIDE_ON_CLOSE`, default `false`). Useful for system-tray applications.
    #[env("TAURI_HIDE_ON_CLOSE", default = false)]
    pub hide_on_close: bool,
}
