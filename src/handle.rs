//! Injectable [`Tauri`] service for interacting with the native desktop shell from Laravel
//! handlers, jobs, workflows, and event listeners.
//!
//! ```no_run
//! use laravel::container::Inject;
//! use laravel::http::StatusCode;
//! use laravel_rust_tauri::Tauri;
//!
//! pub async fn open_settings(tauri: Inject<Tauri>) -> laravel::Result<StatusCode> {
//!     tauri
//!         .window("settings")
//!         .title("Settings")
//!         .path("/settings")
//!         .size(640.0, 480.0)
//!         .open()?;
//!
//!     Ok(StatusCode::NO_CONTENT)
//! }
//! ```

use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use laravel::Application;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::error::{Result, TauriError};
use crate::security::{LaunchToken, bootstrap_url, sanitize_next_path};
use crate::testing::{EmittedFrontendEvent, FakeState, OpenedWindow, RecordedDialog, SentNotification};

/// Managed Tauri state holding a clone of the running Laravel [`Application`].
///
/// Use [`laravel_app`] or [`scope`] inside custom `#[tauri::command]` handlers to run code inside
/// Laravel's application context (with full access to models, DB, cache, and DI services).
#[derive(Clone, Debug)]
pub struct LaravelApp(pub Application);

/// Retrieve the running Laravel [`Application`] from Tauri's managed state.
pub fn laravel_app(handle: &AppHandle) -> Result<Application> {
    handle
        .try_state::<LaravelApp>()
        .map(|state| state.0.clone())
        .ok_or(TauriError::NotRunning {
            operation: "laravel_app",
        })
}

/// Run an async closure inside Laravel's application context from a `#[tauri::command]` or
/// Tauri callback.
///
/// Inside `callback`, Laravel helpers such as `laravel::resolve`, `laravel::config`,
/// `laravel::db::*`, models, cache, and event dispatching all work identically to HTTP handlers.
pub async fn scope<T, F, Fut>(handle: &AppHandle, callback: F) -> Result<T>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = T>,
{
    let app = laravel_app(handle)?;
    Ok(app.scope(async move || callback().await).await)
}

#[derive(Clone)]
struct LiveBackend {
    app_handle: AppHandle,
    base_url: Arc<str>,
    token: LaunchToken,
    data_dir: Arc<PathBuf>,
}

impl fmt::Debug for LiveBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LiveBackend")
            .field("base_url", &self.base_url)
            .field("data_dir", &self.data_dir)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
enum Backend {
    Live(LiveBackend),
    Fake(Arc<Mutex<FakeState>>),
    Detached,
}

/// Injectable Laravel service providing ergonomic access to Tauri v2 desktop capabilities.
///
/// - When running via [`Desktop::run`](crate::Desktop::run), `Tauri` drives real native windows,
///   tray icons, dialogs, notifications, clipboard, and OS openers.
/// - When running as a standard web server (`laravel serve`) with
///   [`TauriServiceProvider`](crate::TauriServiceProvider), `Tauri` resolves in a detached state
///   where [`is_desktop`](Self::is_desktop) returns `false`.
/// - In tests, wire [`TauriFake`](crate::testing::TauriFake) via
///   [`with_tauri_fake`](crate::testing::ApplicationBuilderExt::with_tauri_fake) to record and
///   script desktop interactions headlessly.
#[derive(Clone, Debug)]
pub struct Tauri {
    backend: Backend,
}

impl Tauri {
    /// Create a detached handle used outside Tauri (for example during `laravel serve`).
    #[must_use]
    pub const fn detached() -> Self {
        Self {
            backend: Backend::Detached,
        }
    }

    pub(crate) fn live(app_handle: AppHandle, base_url: String, token: LaunchToken, data_dir: PathBuf) -> Self {
        Self {
            backend: Backend::Live(LiveBackend {
                app_handle,
                base_url: Arc::from(base_url),
                token,
                data_dir: Arc::new(data_dir),
            }),
        }
    }

    pub(crate) fn from_fake(state: Arc<Mutex<FakeState>>) -> Self {
        Self {
            backend: Backend::Fake(state),
        }
    }

    /// Returns `true` when running inside a live Tauri desktop app or a [`TauriFake`](crate::testing::TauriFake).
    #[must_use]
    pub fn is_desktop(&self) -> bool {
        !matches!(self.backend, Backend::Detached)
    }

    /// Returns `true` only when running inside a real Tauri process (not a test fake or web server).
    #[must_use]
    pub fn is_live(&self) -> bool {
        matches!(self.backend, Backend::Live(_))
    }

    /// Returns `true` when backed by [`TauriFake`](crate::testing::TauriFake).
    #[must_use]
    pub fn is_fake(&self) -> bool {
        matches!(self.backend, Backend::Fake(_))
    }

    /// Base URL of the embedded loopback server (for example `http://127.0.0.1:54321`).
    pub fn base_url(&self) -> Result<String> {
        match &self.backend {
            Backend::Live(live) => Ok(live.base_url.to_string()),
            Backend::Fake(fake) => Ok(lock_fake(fake).base_url.clone()),
            Backend::Detached => Err(TauriError::NotRunning { operation: "base_url" }),
        }
    }

    /// Writable OS app-data directory prepared for this desktop application.
    pub fn data_dir(&self) -> Result<PathBuf> {
        match &self.backend {
            Backend::Live(live) => Ok((*live.data_dir).clone()),
            Backend::Fake(fake) => Ok(lock_fake(fake).data_dir.clone()),
            Backend::Detached => Err(TauriError::NotRunning { operation: "data_dir" }),
        }
    }

    /// Build a signed bootstrap URL that opens `path` inside an authenticated WebView window.
    pub fn bootstrap_url(&self, path: &str) -> Result<String> {
        match &self.backend {
            Backend::Live(live) => Ok(bootstrap_url(&live.base_url, &live.token, path)),
            Backend::Fake(fake) => {
                let base = lock_fake(fake).base_url.clone();
                let next = sanitize_next_path(path);
                Ok(format!("{}{}", base.trim_end_matches('/'), next))
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "bootstrap_url",
            }),
        }
    }

    /// Escape hatch returning the raw [`tauri::AppHandle`] for advanced Tauri v2 operations.
    pub fn app_handle(&self) -> Result<&AppHandle> {
        match &self.backend {
            Backend::Live(live) => Ok(&live.app_handle),
            Backend::Fake(_) | Backend::Detached => Err(TauriError::NotRunning {
                operation: "app_handle",
            }),
        }
    }

    /// Control or open a named desktop window (for example `"main"` or `"settings"`).
    #[must_use]
    pub fn window<'a>(&'a self, label: impl Into<String>) -> WindowAction<'a> {
        WindowAction::new(self, label.into())
    }

    /// Shorthand for `self.window("main")`.
    #[must_use]
    pub fn main_window(&self) -> WindowAction<'_> {
        self.window("main")
    }

    /// Send a native OS notification with `title` and `body`.
    pub fn notify(&self, title: impl Into<String>, body: impl Into<String>) -> Result<()> {
        self.notification().title(title).body(body).show()
    }

    /// Start building a native OS notification.
    #[must_use]
    pub fn notification(&self) -> NotificationAction<'_> {
        NotificationAction {
            tauri: self,
            title: String::new(),
            body: None,
        }
    }

    /// Access native message, confirmation, and file/folder picker dialogs.
    #[must_use]
    pub fn dialog(&self) -> DialogAction<'_> {
        DialogAction { tauri: self }
    }

    /// Access the system clipboard.
    #[must_use]
    pub fn clipboard(&self) -> ClipboardAction<'_> {
        ClipboardAction { tauri: self }
    }

    /// Open a URL (for example `https://laravel.com/rust`) in the user's default browser.
    pub fn open_url(&self, url: impl Into<String>) -> Result<()> {
        let url = url.into();
        match &self.backend {
            Backend::Fake(fake) => {
                lock_fake(fake).opened_urls.push(url);
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning { operation: "open_url" }),
            Backend::Live(live) => {
                #[cfg(feature = "opener")]
                {
                    use tauri_plugin_opener::OpenerExt as _;
                    live.app_handle
                        .opener()
                        .open_url(url, None::<&str>)
                        .map_err(|err| TauriError::Tauri(err.to_string()))
                }
                #[cfg(not(feature = "opener"))]
                {
                    let _ = (live, url);
                    Err(TauriError::FeatureDisabled { feature: "opener" })
                }
            }
        }
    }

    /// Open a local file or directory with the OS default application.
    pub fn open_path(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        match &self.backend {
            Backend::Fake(fake) => {
                lock_fake(fake).opened_paths.push(path.to_path_buf());
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning { operation: "open_path" }),
            Backend::Live(live) => {
                #[cfg(feature = "opener")]
                {
                    use tauri_plugin_opener::OpenerExt as _;
                    live.app_handle
                        .opener()
                        .open_path(path.to_string_lossy().into_owned(), None::<&str>)
                        .map_err(|err| TauriError::Tauri(err.to_string()))
                }
                #[cfg(not(feature = "opener"))]
                {
                    let _ = (live, path);
                    Err(TauriError::FeatureDisabled { feature: "opener" })
                }
            }
        }
    }

    /// Reveal a file or folder in Finder / File Explorer / the system file manager.
    pub fn reveal_in_dir(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        match &self.backend {
            Backend::Fake(fake) => {
                lock_fake(fake).revealed_paths.push(path.to_path_buf());
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "reveal_in_dir",
            }),
            Backend::Live(live) => {
                #[cfg(feature = "opener")]
                {
                    use tauri_plugin_opener::OpenerExt as _;
                    live.app_handle
                        .opener()
                        .reveal_item_in_dir(path)
                        .map_err(|err| TauriError::Tauri(err.to_string()))
                }
                #[cfg(not(feature = "opener"))]
                {
                    let _ = (live, path);
                    Err(TauriError::FeatureDisabled { feature: "opener" })
                }
            }
        }
    }

    /// Emit a Tauri frontend event with a JSON payload to all open windows.
    pub fn emit<P: Serialize + Clone>(&self, event: &str, payload: P) -> Result<()> {
        match &self.backend {
            Backend::Live(live) => live.app_handle.emit(event, payload).map_err(TauriError::from),
            Backend::Fake(fake) => {
                let value = serde_json::to_value(payload).map_err(|err| TauriError::InvalidConfig(err.to_string()))?;
                lock_fake(fake).emitted_events.push(EmittedFrontendEvent {
                    target: None,
                    event: event.to_owned(),
                    payload: value,
                });
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning { operation: "emit" }),
        }
    }

    /// Emit a Tauri frontend event to a specific window label.
    pub fn emit_to<P: Serialize + Clone>(&self, label: &str, event: &str, payload: P) -> Result<()> {
        match &self.backend {
            Backend::Live(live) => live.app_handle.emit_to(label, event, payload).map_err(TauriError::from),
            Backend::Fake(fake) => {
                let value = serde_json::to_value(payload).map_err(|err| TauriError::InvalidConfig(err.to_string()))?;
                lock_fake(fake).emitted_events.push(EmittedFrontendEvent {
                    target: Some(label.to_owned()),
                    event: event.to_owned(),
                    payload: value,
                });
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning { operation: "emit_to" }),
        }
    }

    /// Update the tooltip of the default (`"main"`) system tray icon.
    pub fn set_tray_tooltip(&self, tooltip: impl Into<String>) -> Result<()> {
        self.set_tray_tooltip_by_id("main", tooltip)
    }

    /// Update the tooltip of a named system tray icon.
    pub fn set_tray_tooltip_by_id(&self, id: &str, tooltip: impl Into<String>) -> Result<()> {
        let tooltip = tooltip.into();
        match &self.backend {
            Backend::Fake(fake) => {
                lock_fake(fake).tray_tooltips.push(tooltip);
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "set_tray_tooltip",
            }),
            Backend::Live(live) => {
                #[cfg(feature = "tray")]
                {
                    let tray = live
                        .app_handle
                        .tray_by_id(id)
                        .ok_or_else(|| TauriError::Tauri(format!("tray icon `{id}` not found")))?;
                    tray.set_tooltip(Some(tooltip)).map_err(TauriError::from)
                }
                #[cfg(not(feature = "tray"))]
                {
                    let _ = (live, id, tooltip);
                    Err(TauriError::FeatureDisabled { feature: "tray" })
                }
            }
        }
    }

    /// Quit the desktop application gracefully (exit code `0`).
    pub fn quit(&self) -> Result<()> {
        self.exit(0)
    }

    /// Exit the desktop application with `code`.
    pub fn exit(&self, code: i32) -> Result<()> {
        match &self.backend {
            Backend::Live(live) => {
                live.app_handle.exit(code);
                Ok(())
            }
            Backend::Fake(fake) => {
                let mut state = lock_fake(fake);
                state.quit_requested = true;
                state.exit_code = Some(code);
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning { operation: "exit" }),
        }
    }
}

/// Builder and controller for a single desktop window (`tauri.window("settings")`).
#[derive(Debug)]
pub struct WindowAction<'a> {
    tauri: &'a Tauri,
    label: String,
    title: Option<String>,
    target_path: Option<String>,
    external_url: Option<String>,
    width: f64,
    height: f64,
    min_size: Option<(f64, f64)>,
    resizable: bool,
    decorations: bool,
    always_on_top: bool,
    center: bool,
}

impl<'a> WindowAction<'a> {
    fn new(tauri: &'a Tauri, label: String) -> Self {
        Self {
            tauri,
            label,
            title: None,
            target_path: None,
            external_url: None,
            width: 960.0,
            height: 680.0,
            min_size: None,
            resizable: true,
            decorations: true,
            always_on_top: false,
            center: true,
        }
    }

    /// Set the window title when opening a new window.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Set the relative Laravel route path to load in this window (for example `"/settings"`).
    #[must_use]
    pub fn path(mut self, path: impl Into<String>) -> Self {
        self.target_path = Some(path.into());
        self.external_url = None;
        self
    }

    /// Load an explicit full URL instead of a relative Laravel path.
    #[must_use]
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.external_url = Some(url.into());
        self.target_path = None;
        self
    }

    /// Set the initial logical dimensions (`width`, `height`).
    #[must_use]
    pub const fn size(mut self, width: f64, height: f64) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    /// Set the minimum logical dimensions (`width`, `height`).
    #[must_use]
    pub const fn min_size(mut self, width: f64, height: f64) -> Self {
        self.min_size = Some((width, height));
        self
    }

    /// Control whether the window can be resized (default `true`).
    #[must_use]
    pub const fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Control whether OS window chrome/titlebar is displayed (default `true`).
    #[must_use]
    pub const fn decorations(mut self, decorations: bool) -> Self {
        self.decorations = decorations;
        self
    }

    /// Keep this window above standard windows (default `false`).
    #[must_use]
    pub const fn always_on_top(mut self, always_on_top: bool) -> Self {
        self.always_on_top = always_on_top;
        self
    }

    /// Center the window on screen when opened (default `true`).
    #[must_use]
    pub const fn center(mut self, center: bool) -> Self {
        self.center = center;
        self
    }

    /// Open the window — or, if a window with the same label is already open, navigate it (when a
    /// path or URL was supplied) and bring it to the foreground.
    pub fn open(mut self) -> Result<()> {
        let title = self.title.take().unwrap_or_else(|| self.label.clone());
        let target = self
            .external_url
            .clone()
            .or_else(|| self.target_path.clone())
            .unwrap_or_else(|| "/".to_owned());

        match &self.tauri.backend {
            Backend::Fake(fake) => {
                lock_fake(fake).opened_windows.push(OpenedWindow {
                    label: self.label,
                    title,
                    target,
                    width: self.width,
                    height: self.height,
                });
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "window.open",
            }),
            Backend::Live(live) => {
                if let Some(existing) = live.app_handle.get_webview_window(&self.label) {
                    if let Some(url) = self.resolve_live_url(live)? {
                        existing.navigate(url)?;
                    }
                    let _ = existing.unminimize();
                    existing.show()?;
                    existing.set_focus()?;
                    return Ok(());
                }

                let webview_url = match &self.external_url {
                    Some(raw) => WebviewUrl::External(
                        url::Url::parse(raw)
                            .map_err(|err| TauriError::InvalidConfig(format!("invalid window URL `{raw}`: {err}")))?,
                    ),
                    None => {
                        let path = self.target_path.as_deref().unwrap_or("/");
                        let boot = bootstrap_url(&live.base_url, &live.token, path);
                        WebviewUrl::External(
                            url::Url::parse(&boot).map_err(|err| TauriError::InvalidConfig(err.to_string()))?,
                        )
                    }
                };

                let mut builder = WebviewWindowBuilder::new(&live.app_handle, &self.label, webview_url)
                    .title(title)
                    .inner_size(self.width, self.height)
                    .resizable(self.resizable)
                    .decorations(self.decorations)
                    .always_on_top(self.always_on_top);

                if let Some((min_w, min_h)) = self.min_size {
                    builder = builder.min_inner_size(min_w, min_h);
                }
                if self.center {
                    builder = builder.center();
                }

                builder.build()?;
                Ok(())
            }
        }
    }

    fn resolve_live_url(&self, live: &LiveBackend) -> Result<Option<url::Url>> {
        if let Some(raw) = &self.external_url {
            let parsed = url::Url::parse(raw)
                .map_err(|err| TauriError::InvalidConfig(format!("invalid window URL `{raw}`: {err}")))?;
            return Ok(Some(parsed));
        }
        if let Some(path) = &self.target_path {
            let next = sanitize_next_path(path);
            let full = format!("{}{next}", live.base_url.trim_end_matches('/'));
            let parsed = url::Url::parse(&full).map_err(|err| TauriError::InvalidConfig(err.to_string()))?;
            return Ok(Some(parsed));
        }
        Ok(None)
    }

    /// Navigate an existing window to a relative Laravel route (for example `"/notes/42"`) or full URL.
    pub fn navigate(&self, path_or_url: &str) -> Result<()> {
        match &self.tauri.backend {
            Backend::Fake(fake) => {
                lock_fake(fake)
                    .navigations
                    .push((self.label.clone(), path_or_url.to_owned()));
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "window.navigate",
            }),
            Backend::Live(live) => {
                let window = get_live_window(live, &self.label)?;
                let target = if path_or_url.starts_with("http://") || path_or_url.starts_with("https://") {
                    path_or_url.to_owned()
                } else {
                    let next = sanitize_next_path(path_or_url);
                    format!("{}{next}", live.base_url.trim_end_matches('/'))
                };
                let parsed = url::Url::parse(&target)
                    .map_err(|err| TauriError::InvalidConfig(format!("invalid URL `{target}`: {err}")))?;
                window.navigate(parsed)?;
                Ok(())
            }
        }
    }

    /// Show an existing window.
    pub fn show(&self) -> Result<()> {
        match &self.tauri.backend {
            Backend::Fake(fake) => {
                lock_fake(fake).shown_windows.push(self.label.clone());
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "window.show",
            }),
            Backend::Live(live) => {
                let window = get_live_window(live, &self.label)?;
                let _ = window.unminimize();
                window.show()?;
                Ok(())
            }
        }
    }

    /// Hide an existing window without destroying it.
    pub fn hide(&self) -> Result<()> {
        match &self.tauri.backend {
            Backend::Fake(fake) => {
                lock_fake(fake).hidden_windows.push(self.label.clone());
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "window.hide",
            }),
            Backend::Live(live) => {
                get_live_window(live, &self.label)?.hide()?;
                Ok(())
            }
        }
    }

    /// Focus an existing window (showing and unminimizing it first).
    pub fn focus(&self) -> Result<()> {
        match &self.tauri.backend {
            Backend::Fake(fake) => {
                lock_fake(fake).focused_windows.push(self.label.clone());
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "window.focus",
            }),
            Backend::Live(live) => {
                let window = get_live_window(live, &self.label)?;
                let _ = window.unminimize();
                window.show()?;
                window.set_focus()?;
                Ok(())
            }
        }
    }

    /// Close an existing window.
    pub fn close(&self) -> Result<()> {
        match &self.tauri.backend {
            Backend::Fake(fake) => {
                lock_fake(fake).closed_windows.push(self.label.clone());
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "window.close",
            }),
            Backend::Live(live) => {
                get_live_window(live, &self.label)?.close()?;
                Ok(())
            }
        }
    }

    /// Change an existing window's title.
    pub fn set_title(&self, title: impl Into<String>) -> Result<()> {
        let title = title.into();
        match &self.tauri.backend {
            Backend::Fake(fake) => {
                lock_fake(fake).window_titles.push((self.label.clone(), title));
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "window.set_title",
            }),
            Backend::Live(live) => {
                get_live_window(live, &self.label)?.set_title(&title)?;
                Ok(())
            }
        }
    }

    /// Evaluate a snippet of JavaScript inside an existing window's WebView.
    pub fn eval(&self, script: impl Into<String>) -> Result<()> {
        let script = script.into();
        match &self.tauri.backend {
            Backend::Fake(fake) => {
                lock_fake(fake).evals.push((self.label.clone(), script));
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "window.eval",
            }),
            Backend::Live(live) => {
                get_live_window(live, &self.label)?.eval(script)?;
                Ok(())
            }
        }
    }

    /// Open the WebView developer tools for this window (available in debug builds or with the
    /// `devtools` feature enabled).
    pub fn open_devtools(&self) -> Result<()> {
        match &self.tauri.backend {
            Backend::Fake(_) => Ok(()),
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "window.open_devtools",
            }),
            Backend::Live(live) => {
                #[cfg(any(debug_assertions, feature = "devtools"))]
                {
                    get_live_window(live, &self.label)?.open_devtools();
                    Ok(())
                }
                #[cfg(not(any(debug_assertions, feature = "devtools")))]
                {
                    let _ = live;
                    Err(TauriError::FeatureDisabled { feature: "devtools" })
                }
            }
        }
    }
}

/// Builder for sending a native OS notification.
#[derive(Debug)]
pub struct NotificationAction<'a> {
    tauri: &'a Tauri,
    title: String,
    body: Option<String>,
}

impl<'a> NotificationAction<'a> {
    /// Set the notification title.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Set the notification body.
    #[must_use]
    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// Display the notification.
    pub fn show(self) -> Result<()> {
        match &self.tauri.backend {
            Backend::Fake(fake) => {
                lock_fake(fake).notifications.push(SentNotification {
                    title: self.title,
                    body: self.body,
                });
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "notification.show",
            }),
            Backend::Live(live) => {
                #[cfg(feature = "notification")]
                {
                    use tauri_plugin_notification::NotificationExt as _;
                    let mut builder = live.app_handle.notification().builder().title(self.title);
                    if let Some(body) = self.body {
                        builder = builder.body(body);
                    }
                    builder.show().map_err(|err| TauriError::Tauri(err.to_string()))
                }
                #[cfg(not(feature = "notification"))]
                {
                    let _ = live;
                    Err(TauriError::FeatureDisabled {
                        feature: "notification",
                    })
                }
            }
        }
    }
}

/// Visual icon kind for native message and confirmation dialogs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MessageKind {
    /// Informational message.
    #[default]
    Info,
    /// Warning alert.
    Warning,
    /// Error alert.
    Error,
}

/// Entry point for async, non-blocking native OS dialogs (`tauri.dialog()`).
#[derive(Debug)]
pub struct DialogAction<'a> {
    tauri: &'a Tauri,
}

impl<'a> DialogAction<'a> {
    /// Show an informational message dialog and wait until the user dismisses it.
    pub async fn message(&self, title: impl Into<String>, message: impl Into<String>) -> Result<()> {
        self.message_with_kind(title, message, MessageKind::Info).await
    }

    /// Show a message dialog with a specific [`MessageKind`].
    pub async fn message_with_kind(
        &self,
        title: impl Into<String>,
        message: impl Into<String>,
        kind: MessageKind,
    ) -> Result<()> {
        let title = title.into();
        let message = message.into();
        match &self.tauri.backend {
            Backend::Fake(fake) => {
                lock_fake(fake).dialogs.push(RecordedDialog::Message {
                    title: Some(title),
                    message,
                });
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "dialog.message",
            }),
            Backend::Live(live) => {
                #[cfg(feature = "dialog")]
                {
                    use tauri_plugin_dialog::{DialogExt as _, MessageDialogButtons, MessageDialogKind};
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    let dialog_kind = match kind {
                        MessageKind::Info => MessageDialogKind::Info,
                        MessageKind::Warning => MessageDialogKind::Warning,
                        MessageKind::Error => MessageDialogKind::Error,
                    };
                    live.app_handle
                        .dialog()
                        .message(message)
                        .title(title)
                        .kind(dialog_kind)
                        .buttons(MessageDialogButtons::Ok)
                        .show(move |_| {
                            let _ = tx.send(());
                        });
                    let _ = rx.await;
                    Ok(())
                }
                #[cfg(not(feature = "dialog"))]
                {
                    let _ = (live, title, message, kind);
                    Err(TauriError::FeatureDisabled { feature: "dialog" })
                }
            }
        }
    }

    /// Show a confirmation dialog (OK / Cancel) and return `true` if the user confirmed.
    pub async fn confirm(&self, title: impl Into<String>, message: impl Into<String>) -> Result<bool> {
        let title = title.into();
        let message = message.into();
        match &self.tauri.backend {
            Backend::Fake(fake) => {
                let mut state = lock_fake(fake);
                let accepted = state.confirm_queue.pop_front().unwrap_or(true);
                state.dialogs.push(RecordedDialog::Confirm {
                    title: Some(title),
                    message,
                    accepted,
                });
                Ok(accepted)
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "dialog.confirm",
            }),
            Backend::Live(live) => {
                #[cfg(feature = "dialog")]
                {
                    use tauri_plugin_dialog::{DialogExt as _, MessageDialogButtons, MessageDialogKind};
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    live.app_handle
                        .dialog()
                        .message(message)
                        .title(title)
                        .kind(MessageDialogKind::Warning)
                        .buttons(MessageDialogButtons::OkCancel)
                        .show(move |accepted| {
                            let _ = tx.send(accepted);
                        });
                    Ok(rx.await.unwrap_or(false))
                }
                #[cfg(not(feature = "dialog"))]
                {
                    let _ = (live, title, message);
                    Err(TauriError::FeatureDisabled { feature: "dialog" })
                }
            }
        }
    }

    /// Build a native file or folder picker dialog.
    #[must_use]
    pub fn file(&self) -> FileDialogAction<'a> {
        FileDialogAction {
            tauri: self.tauri,
            title: None,
            directory: None,
            file_name: None,
            filters: Vec::new(),
        }
    }
}

/// Builder for native open-file, open-folder, and save-file dialogs.
#[derive(Debug)]
pub struct FileDialogAction<'a> {
    tauri: &'a Tauri,
    title: Option<String>,
    directory: Option<PathBuf>,
    file_name: Option<String>,
    filters: Vec<(String, Vec<String>)>,
}

impl<'a> FileDialogAction<'a> {
    /// Set the dialog title.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Set the initial directory shown in the picker.
    #[must_use]
    pub fn directory(mut self, dir: impl Into<PathBuf>) -> Self {
        self.directory = Some(dir.into());
        self
    }

    /// Set the suggested file name (used by [`save_file`](Self::save_file)).
    #[must_use]
    pub fn file_name(mut self, name: impl Into<String>) -> Self {
        self.file_name = Some(name.into());
        self
    }

    /// Add an extension filter (for example `.filter("Markdown", &["md", "txt"])`).
    #[must_use]
    pub fn filter(mut self, name: impl Into<String>, extensions: &[&str]) -> Self {
        self.filters
            .push((name.into(), extensions.iter().map(|ext| (*ext).to_owned()).collect()));
        self
    }

    /// Open a native picker to select a single file.
    pub async fn pick_file(self) -> Result<Option<PathBuf>> {
        match &self.tauri.backend {
            Backend::Fake(fake) => {
                let mut state = lock_fake(fake);
                let selected = state.open_file_queue.pop_front().flatten();
                state.dialogs.push(RecordedDialog::OpenFile {
                    title: self.title,
                    selected: selected.clone(),
                });
                Ok(selected)
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "dialog.file.pick_file",
            }),
            Backend::Live(live) => {
                #[cfg(feature = "dialog")]
                {
                    let builder = self.build_live(live);
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    builder.pick_file(move |picked| {
                        let _ = tx.send(picked.and_then(|p| p.into_path().ok()));
                    });
                    Ok(rx.await.ok().flatten())
                }
                #[cfg(not(feature = "dialog"))]
                {
                    let _ = live;
                    Err(TauriError::FeatureDisabled { feature: "dialog" })
                }
            }
        }
    }

    /// Open a native picker to select multiple files.
    pub async fn pick_files(self) -> Result<Option<Vec<PathBuf>>> {
        match &self.tauri.backend {
            Backend::Fake(fake) => {
                let mut state = lock_fake(fake);
                let selected = state.open_files_queue.pop_front().flatten();
                state.dialogs.push(RecordedDialog::OpenFiles {
                    title: self.title,
                    selected: selected.clone(),
                });
                Ok(selected)
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "dialog.file.pick_files",
            }),
            Backend::Live(live) => {
                #[cfg(feature = "dialog")]
                {
                    let builder = self.build_live(live);
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    builder.pick_files(move |picked| {
                        let paths = picked.map(|items| items.into_iter().filter_map(|p| p.into_path().ok()).collect());
                        let _ = tx.send(paths);
                    });
                    Ok(rx.await.ok().flatten())
                }
                #[cfg(not(feature = "dialog"))]
                {
                    let _ = live;
                    Err(TauriError::FeatureDisabled { feature: "dialog" })
                }
            }
        }
    }

    /// Open a native picker to select a directory.
    pub async fn pick_folder(self) -> Result<Option<PathBuf>> {
        match &self.tauri.backend {
            Backend::Fake(fake) => {
                let mut state = lock_fake(fake);
                let selected = state.open_folder_queue.pop_front().flatten();
                state.dialogs.push(RecordedDialog::OpenFolder {
                    title: self.title,
                    selected: selected.clone(),
                });
                Ok(selected)
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "dialog.file.pick_folder",
            }),
            Backend::Live(live) => {
                #[cfg(feature = "dialog")]
                {
                    let builder = self.build_live(live);
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    builder.pick_folder(move |picked| {
                        let _ = tx.send(picked.and_then(|p| p.into_path().ok()));
                    });
                    Ok(rx.await.ok().flatten())
                }
                #[cfg(not(feature = "dialog"))]
                {
                    let _ = live;
                    Err(TauriError::FeatureDisabled { feature: "dialog" })
                }
            }
        }
    }

    /// Open a native save-file dialog.
    pub async fn save_file(self) -> Result<Option<PathBuf>> {
        match &self.tauri.backend {
            Backend::Fake(fake) => {
                let mut state = lock_fake(fake);
                let selected = state.save_file_queue.pop_front().flatten();
                state.dialogs.push(RecordedDialog::SaveFile {
                    title: self.title,
                    file_name: self.file_name,
                    selected: selected.clone(),
                });
                Ok(selected)
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "dialog.file.save_file",
            }),
            Backend::Live(live) => {
                #[cfg(feature = "dialog")]
                {
                    let builder = self.build_live(live);
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    builder.save_file(move |picked| {
                        let _ = tx.send(picked.and_then(|p| p.into_path().ok()));
                    });
                    Ok(rx.await.ok().flatten())
                }
                #[cfg(not(feature = "dialog"))]
                {
                    let _ = live;
                    Err(TauriError::FeatureDisabled { feature: "dialog" })
                }
            }
        }
    }

    #[cfg(feature = "dialog")]
    fn build_live(self, live: &LiveBackend) -> tauri_plugin_dialog::FileDialogBuilder<tauri::Wry> {
        use tauri_plugin_dialog::DialogExt as _;

        let mut builder = live.app_handle.dialog().file();
        if let Some(title) = self.title {
            builder = builder.set_title(title);
        }
        if let Some(dir) = self.directory {
            builder = builder.set_directory(dir);
        }
        if let Some(file_name) = self.file_name {
            builder = builder.set_file_name(file_name);
        }
        for (name, exts) in &self.filters {
            let refs: Vec<&str> = exts.iter().map(String::as_str).collect();
            builder = builder.add_filter(name, &refs);
        }
        builder
    }
}

/// Access to the system clipboard (`tauri.clipboard()`).
#[derive(Debug)]
pub struct ClipboardAction<'a> {
    tauri: &'a Tauri,
}

impl<'a> ClipboardAction<'a> {
    /// Write plain text to the system clipboard.
    pub fn write_text(&self, text: impl Into<String>) -> Result<()> {
        let text = text.into();
        match &self.tauri.backend {
            Backend::Fake(fake) => {
                lock_fake(fake).clipboard = Some(text);
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "clipboard.write_text",
            }),
            Backend::Live(live) => {
                #[cfg(feature = "clipboard")]
                {
                    use tauri_plugin_clipboard_manager::ClipboardExt as _;
                    live.app_handle
                        .clipboard()
                        .write_text(text)
                        .map_err(|err| TauriError::Tauri(err.to_string()))
                }
                #[cfg(not(feature = "clipboard"))]
                {
                    let _ = (live, text);
                    Err(TauriError::FeatureDisabled { feature: "clipboard" })
                }
            }
        }
    }

    /// Read plain text from the system clipboard.
    pub fn read_text(&self) -> Result<String> {
        match &self.tauri.backend {
            Backend::Fake(fake) => Ok(lock_fake(fake).clipboard.clone().unwrap_or_default()),
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "clipboard.read_text",
            }),
            Backend::Live(live) => {
                #[cfg(feature = "clipboard")]
                {
                    use tauri_plugin_clipboard_manager::ClipboardExt as _;
                    live.app_handle
                        .clipboard()
                        .read_text()
                        .map_err(|err| TauriError::Tauri(err.to_string()))
                }
                #[cfg(not(feature = "clipboard"))]
                {
                    let _ = live;
                    Err(TauriError::FeatureDisabled { feature: "clipboard" })
                }
            }
        }
    }

    /// Clear the system clipboard.
    pub fn clear(&self) -> Result<()> {
        match &self.tauri.backend {
            Backend::Fake(fake) => {
                lock_fake(fake).clipboard = None;
                Ok(())
            }
            Backend::Detached => Err(TauriError::NotRunning {
                operation: "clipboard.clear",
            }),
            Backend::Live(live) => {
                #[cfg(feature = "clipboard")]
                {
                    use tauri_plugin_clipboard_manager::ClipboardExt as _;
                    live.app_handle
                        .clipboard()
                        .clear()
                        .map_err(|err| TauriError::Tauri(err.to_string()))
                }
                #[cfg(not(feature = "clipboard"))]
                {
                    let _ = live;
                    Err(TauriError::FeatureDisabled { feature: "clipboard" })
                }
            }
        }
    }
}

fn get_live_window(live: &LiveBackend, label: &str) -> Result<tauri::WebviewWindow> {
    live.app_handle
        .get_webview_window(label)
        .ok_or_else(|| TauriError::WindowNotFound {
            label: label.to_owned(),
        })
}

fn lock_fake(fake: &Mutex<FakeState>) -> std::sync::MutexGuard<'_, FakeState> {
    fake.lock().unwrap_or_else(PoisonError::into_inner)
}
