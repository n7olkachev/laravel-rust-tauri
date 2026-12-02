//! Laravel events dispatched from native Tauri window, menu, tray, deep-link, shortcut, and
//! application lifecycle callbacks.
//!
//! Listen for any of these events with a standard Laravel `#[listener]` or `events.listen(...)`:
//!
//! ```no_run
//! use laravel::event::{Event, listener};
//! use laravel_rust_tauri::events::MenuItemClicked;
//!
//! #[listener]
//! pub async fn handle_menu_click(event: Event<MenuItemClicked>) {
//!     tracing::info!(id = %event.id, "Native menu item clicked");
//! }
//! ```

use std::path::PathBuf;

use laravel::Application;
use laravel::event::Event;

/// Dispatched once the embedded localhost server and main window are ready.
#[derive(Debug, Clone, Event)]
pub struct DesktopReady {
    /// Base URL of the embedded loopback server (for example `http://127.0.0.1:54321`).
    pub url: String,
    /// Ephemeral loopback TCP port bound by the embedded server.
    pub port: u16,
    /// Writable OS app-data directory prepared for this desktop application.
    pub data_dir: PathBuf,
}

/// Dispatched when a native desktop window gains focus.
#[derive(Debug, Clone, Event)]
pub struct WindowFocused {
    /// Window label (for example `"main"` or `"settings"`).
    pub label: String,
}

/// Dispatched when a native desktop window loses focus.
#[derive(Debug, Clone, Event)]
pub struct WindowBlurred {
    /// Window label.
    pub label: String,
}

/// Dispatched when the user requests to close a native window.
#[derive(Debug, Clone, Event)]
pub struct WindowCloseRequested {
    /// Window label.
    pub label: String,
    /// Whether the close request was intercepted to hide the window instead.
    pub hidden_instead: bool,
}

/// Dispatched after a native desktop window is destroyed.
#[derive(Debug, Clone, Event)]
pub struct WindowClosed {
    /// Window label.
    pub label: String,
}

/// Dispatched when a native application menu or system tray menu item is activated.
#[derive(Debug, Clone, Event)]
pub struct MenuItemClicked {
    /// Identifier configured on the menu item.
    pub id: String,
}

/// Mouse button associated with a [`TrayIconClicked`] event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayClickButton {
    /// Primary (left) mouse button.
    Left,
    /// Secondary (right) mouse button.
    Right,
    /// Middle mouse button.
    Middle,
}

/// Dispatched when the user clicks the system tray icon.
#[derive(Debug, Clone, Event)]
pub struct TrayIconClicked {
    /// Tray icon identifier.
    pub id: String,
    /// Which mouse button clicked the tray icon.
    pub button: TrayClickButton,
}

/// Dispatched when the OS opens the desktop app via a registered deep-link URL scheme
/// (requires the `deep-link` feature).
#[derive(Debug, Clone, Event)]
pub struct DeepLinkOpened {
    /// URLs passed by the operating system.
    pub urls: Vec<String>,
}

/// Dispatched when a registered global keyboard shortcut fires
/// (requires the `global-shortcut` feature).
#[derive(Debug, Clone, Event)]
pub struct ShortcutTriggered {
    /// Accelerator string (for example `"CmdOrCtrl+Shift+N"`).
    pub shortcut: String,
}

/// Dispatched as the desktop application begins shutting down.
#[derive(Debug, Clone, Event)]
pub struct AppExiting;

/// Dispatch a Laravel event inside `app.scope(...)` on a spawned task, reporting listener failures
/// through Laravel's error reporter without interrupting Tauri's main event loop.
pub(crate) fn dispatch_in_background<E>(app: &Application, event: E)
where
    E: Send + Sync + 'static,
{
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        app.scope(async move || {
            if let Err(error) = laravel::event::dispatch(event).await {
                laravel::report(error);
            }
        })
        .await;
    });
}
