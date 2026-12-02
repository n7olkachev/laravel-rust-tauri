//! Desktop application runner tying a Laravel for Rust [`Application`] to a native Tauri v2 shell.
//!
//! Call `.run(tauri::generate_context!())` from your desktop binary crate's `main`:
//!
//! ```no_run
//! use laravel::Application;
//! use laravel_rust_tauri::{Desktop, TraySpec};
//!
//! fn configure() -> laravel::foundation::ApplicationBuilder {
//!     Application::configure()
//! }
//!
//! fn launch(context: tauri::Context<tauri::Wry>) {
//!     Desktop::new(configure)
//!         .title("DeskNotes")
//!         .size(1100.0, 760.0)
//!         .sqlite("desknotes.sqlite")
//!         .auto_migrate(true)
//!         .default_menu()
//!         .tray(
//!             TraySpec::new()
//!                 .tooltip("DeskNotes")
//!                 .menu(|menu| {
//!                     menu.show_main_window("show", "Show Window")
//!                         .separator()
//!                         .quit("quit", "Quit")
//!                 }),
//!         )
//!         .run(context)
//!         .expect("failed to start desktop application");
//! }
//! ```

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::config::TauriConfig;
use crate::error::{Result, TauriError};
use crate::events::{
    AppExiting, DesktopReady, MenuItemClicked, WindowBlurred, WindowCloseRequested, WindowClosed, WindowFocused,
    dispatch_in_background,
};
use crate::handle::{LaravelApp, Tauri};
use crate::menu::{MenuAction, MenuSpec, TraySpec};
use crate::server::{EmbeddedServer, ServerOptions};

type ConfigureFn = Box<dyn FnOnce() -> ApplicationBuilder + Send + 'static>;
type BuilderHook = Box<dyn FnOnce(ApplicationBuilder) -> ApplicationBuilder + Send + 'static>;
type TauriHook = Box<dyn FnOnce(tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> + 'static>;
type ReadyHook = Box<dyn FnOnce(Application, Tauri) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + 'static>;

/// Builder that boots a Laravel for Rust application inside a native Tauri v2 desktop shell.
pub struct Desktop {
    configure: ConfigureFn,
    builder_hook: Option<BuilderHook>,
    tauri_hook: Option<TauriHook>,
    ready_hook: Option<ReadyHook>,
    title: Option<String>,
    width: Option<f64>,
    height: Option<f64>,
    min_size: Option<(f64, f64)>,
    start_path: Option<String>,
    dev_url: Option<String>,
    resizable: bool,
    decorations: bool,
    center: bool,
    hide_on_close: Option<bool>,
    open_devtools: Option<bool>,
    data_dir: Option<PathBuf>,
    sqlite: Option<String>,
    auto_migrate: Option<bool>,
    env_vars: Vec<(String, String)>,
    menu: Option<MenuSpec>,
    use_default_menu: bool,
    tray: Option<TraySpec>,
    #[cfg(feature = "global-shortcut")]
    shortcuts: Vec<String>,
    #[cfg(feature = "deep-link")]
    deep_links: bool,
    shutdown_timeout: Duration,
}

impl std::fmt::Debug for Desktop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Desktop")
            .field("title", &self.title)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("start_path", &self.start_path)
            .field("sqlite", &self.sqlite)
            .field("auto_migrate", &self.auto_migrate)
            .finish_non_exhaustive()
    }
}

impl Desktop {
    /// Start configuring a desktop shell around your Laravel application's `configure` function
    /// (typically `app::configure`).
    #[must_use]
    pub fn new(configure: impl FnOnce() -> ApplicationBuilder + Send + 'static) -> Self {
        Self {
            configure: Box::new(configure),
            builder_hook: None,
            tauri_hook: None,
            ready_hook: None,
            title: None,
            width: None,
            height: None,
            min_size: None,
            start_path: None,
            dev_url: None,
            resizable: true,
            decorations: true,
            center: true,
            hide_on_close: None,
            open_devtools: None,
            data_dir: None,
            sqlite: None,
            auto_migrate: None,
            env_vars: Vec::new(),
            menu: None,
            use_default_menu: false,
            tray: None,
            #[cfg(feature = "global-shortcut")]
            shortcuts: Vec::new(),
            #[cfg(feature = "deep-link")]
            deep_links: false,
            shutdown_timeout: Duration::from_secs(3),
        }
    }

    /// Set the main window title. Falls back to `TAURI_WINDOW_TITLE`, then Laravel's `APP_NAME`.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Set the main window initial dimensions in logical pixels.
    #[must_use]
    pub const fn size(mut self, width: f64, height: f64) -> Self {
        self.width = Some(width);
        self.height = Some(height);
        self
    }

    /// Set the main window minimum dimensions in logical pixels.
    #[must_use]
    pub const fn min_size(mut self, width: f64, height: f64) -> Self {
        self.min_size = Some((width, height));
        self
    }

    /// Set the initial relative Laravel route opened in the main window (default `"/"`).
    #[must_use]
    pub fn start_path(mut self, path: impl Into<String>) -> Self {
        self.start_path = Some(path.into());
        self
    }

    /// Load an explicit external URL instead of the embedded server (for example a Vite proxy
    /// during development).
    #[must_use]
    pub fn dev_url(mut self, url: impl Into<String>) -> Self {
        self.dev_url = Some(url.into());
        self
    }

    /// Control whether the main window can be resized (default `true`).
    #[must_use]
    pub const fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Control whether OS window decorations/titlebar are shown (default `true`).
    #[must_use]
    pub const fn decorations(mut self, decorations: bool) -> Self {
        self.decorations = decorations;
        self
    }

    /// Center the main window on screen when created (default `true`).
    #[must_use]
    pub const fn center(mut self, center: bool) -> Self {
        self.center = center;
        self
    }

    /// Hide the main window instead of closing it when the close button is clicked (ideal for
    /// tray apps; clicking the macOS Dock icon or tray icon brings the window back).
    #[must_use]
    pub const fn hide_on_close(mut self, enabled: bool) -> Self {
        self.hide_on_close = Some(enabled);
        self
    }

    /// Open WebView developer tools when the main window launches (effective in debug builds or
    /// with the `devtools` feature).
    #[must_use]
    pub const fn open_devtools(mut self, enabled: bool) -> Self {
        self.open_devtools = Some(enabled);
        self
    }

    /// Override the OS app-data directory instead of using Tauri's platform app-data directory.
    #[must_use]
    pub fn data_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.data_dir = Some(path.into());
        self
    }

    /// Configure Laravel to use a local SQLite database stored inside the OS app-data directory
    /// (for example `"notes.sqlite"`).
    #[must_use]
    pub fn sqlite(mut self, filename: impl Into<String>) -> Self {
        self.sqlite = Some(filename.into());
        self
    }

    /// Automatically run `migrate --force` during startup before opening the main window.
    #[must_use]
    pub const fn auto_migrate(mut self, enabled: bool) -> Self {
        self.auto_migrate = Some(enabled);
        self
    }

    /// Set a desktop-specific environment variable override for Laravel.
    #[must_use]
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env_vars.push((key.into(), value.into()));
        self
    }

    /// Set multiple desktop-specific environment variable overrides for Laravel.
    #[must_use]
    pub fn envs<K: Into<String>, V: Into<String>>(mut self, vars: impl IntoIterator<Item = (K, V)>) -> Self {
        self.env_vars
            .extend(vars.into_iter().map(|(k, v)| (k.into(), v.into())));
        self
    }

    /// Attach a declarative native application menu bar.
    #[must_use]
    pub fn menu(mut self, menu: MenuSpec) -> Self {
        self.menu = Some(menu);
        self.use_default_menu = false;
        self
    }

    /// Install a cross-platform default application menu bar (App/File, Edit, Window).
    #[must_use]
    pub const fn default_menu(mut self) -> Self {
        self.use_default_menu = true;
        self
    }

    /// Configure a native system tray icon and optional popup menu.
    #[must_use]
    pub fn tray(mut self, tray: TraySpec) -> Self {
        self.tray = Some(tray);
        self
    }

    /// Register a global keyboard shortcut that dispatches
    /// [`ShortcutTriggered`](crate::events::ShortcutTriggered) on Laravel's event bus.
    #[cfg(feature = "global-shortcut")]
    #[must_use]
    pub fn shortcut(mut self, accelerator: impl Into<String>) -> Self {
        self.shortcuts.push(accelerator.into());
        self
    }

    /// Enable OS deep-link handling, dispatching [`DeepLinkOpened`](crate::events::DeepLinkOpened)
    /// on Laravel's event bus when custom URLs open the app.
    #[cfg(feature = "deep-link")]
    #[must_use]
    pub const fn deep_links(mut self, enabled: bool) -> Self {
        self.deep_links = enabled;
        self
    }

    /// Set how long graceful HTTP server shutdown waits for in-flight requests on exit (default 3s).
    #[must_use]
    pub const fn shutdown_timeout(mut self, timeout: Duration) -> Self {
        self.shutdown_timeout = timeout;
        self
    }

    /// Customize Laravel's [`ApplicationBuilder`] for desktop mode only (for example adding
    /// desktop-only routes, services, or middleware).
    #[must_use]
    pub fn configure_laravel(
        mut self,
        hook: impl FnOnce(ApplicationBuilder) -> ApplicationBuilder + Send + 'static,
    ) -> Self {
        self.builder_hook = Some(Box::new(hook));
        self
    }

    /// Escape hatch to customize the underlying [`tauri::Builder`] (for example adding extra Tauri
    /// plugins or registering custom `#[tauri::command]` invoke handlers).
    #[must_use]
    pub fn configure_tauri(
        mut self,
        hook: impl FnOnce(tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> + 'static,
    ) -> Self {
        self.tauri_hook = Some(Box::new(hook));
        self
    }

    /// Run an async callback once the embedded Laravel server and main window are ready.
    #[must_use]
    pub fn on_ready<F, Fut>(mut self, hook: F) -> Self
    where
        F: FnOnce(Application, Tauri) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.ready_hook = Some(Box::new(move |app, tauri| Box::pin(hook(app, tauri))));
        self
    }

    /// Boot the embedded Laravel server and run the Tauri v2 native desktop event loop.
    ///
    /// Pass `tauri::generate_context!()` from your desktop binary crate.
    pub fn run(self, context: tauri::Context<tauri::Wry>) -> Result<()> {
        let mut tauri_builder = tauri::Builder::default();

        #[cfg(feature = "dialog")]
        {
            tauri_builder = tauri_builder.plugin(tauri_plugin_dialog::init());
        }
        #[cfg(feature = "notification")]
        {
            tauri_builder = tauri_builder.plugin(tauri_plugin_notification::init());
        }
        #[cfg(feature = "opener")]
        {
            tauri_builder = tauri_builder.plugin(tauri_plugin_opener::init());
        }
        #[cfg(feature = "clipboard")]
        {
            tauri_builder = tauri_builder.plugin(tauri_plugin_clipboard_manager::init());
        }
        #[cfg(feature = "deep-link")]
        if self.deep_links {
            tauri_builder = tauri_builder.plugin(tauri_plugin_deep_link::init());
        }

        #[cfg(feature = "global-shortcut")]
        if !self.shortcuts.is_empty() {
            let mut plugin = tauri_plugin_global_shortcut::Builder::new();
            for shortcut in &self.shortcuts {
                plugin = plugin
                    .with_shortcut(shortcut.as_str())
                    .map_err(|err| TauriError::InvalidConfig(format!("invalid global shortcut `{shortcut}`: {err}")))?;
            }
            plugin = plugin.with_handler(|app_handle, shortcut, event| {
                if event.state == tauri_plugin_global_shortcut::ShortcutState::Pressed
                    && let Some(laravel_state) = app_handle.try_state::<LaravelApp>()
                {
                    dispatch_in_background(
                        &laravel_state.0,
                        crate::events::ShortcutTriggered {
                            shortcut: shortcut.to_string(),
                        },
                    );
                }
            });
            tauri_builder = tauri_builder.plugin(plugin.build());
        }

        if let Some(tauri_hook) = self.tauri_hook {
            tauri_builder = tauri_hook(tauri_builder);
        }

        let shutdown_timeout = self.shutdown_timeout;
        let server_slot: Arc<Mutex<Option<EmbeddedServer>>> = Arc::new(Mutex::new(None));
        let server_slot_setup = Arc::clone(&server_slot);
        let hide_on_close_flag: Arc<Mutex<bool>> = Arc::new(Mutex::new(false));
        let hide_on_close_setup = Arc::clone(&hide_on_close_flag);

        let configure = self.configure;
        let builder_hook = self.builder_hook;
        let ready_hook = self.ready_hook;
        let title_override = self.title;
        let width_override = self.width;
        let height_override = self.height;
        let min_size = self.min_size;
        let start_path_override = self.start_path;
        let dev_url_override = self.dev_url;
        let resizable = self.resizable;
        let decorations = self.decorations;
        let center = self.center;
        let hide_on_close_override = self.hide_on_close;
        let open_devtools_override = self.open_devtools;
        let data_dir_override = self.data_dir;
        let sqlite = self.sqlite;
        let auto_migrate_override = self.auto_migrate;
        let env_vars = self.env_vars;
        let menu_spec = self.menu;
        let use_default_menu = self.use_default_menu;
        let tray_spec = self.tray;
        #[cfg(feature = "deep-link")]
        let deep_links = self.deep_links;

        let tauri_app = tauri_builder
            .setup(move |app| {
                let data_dir = match data_dir_override {
                    Some(dir) => dir,
                    None => app.path().app_data_dir()?,
                };

                let auto_migrate_env = laravel::config::Env::from_process()
                    .get::<bool>("TAURI_AUTO_MIGRATE")
                    .unwrap_or(false);
                let auto_migrate = auto_migrate_override.unwrap_or(auto_migrate_env);

                let server_options = ServerOptions {
                    data_dir: data_dir.clone(),
                    sqlite,
                    auto_migrate,
                    env_vars,
                    init_logging: true,
                };

                let app_handle = app.handle().clone();
                let mut live_tauri_holder: Option<Tauri> = None;

                let server =
                    tauri::async_runtime::block_on(EmbeddedServer::start(server_options, |base_url, token, paths| {
                        let tauri_handle = Tauri::live(
                            app_handle.clone(),
                            base_url.to_owned(),
                            token.clone(),
                            paths.data_dir.clone(),
                        );
                        live_tauri_holder = Some(tauri_handle.clone());

                        let mut builder = configure();
                        if let Some(hook) = builder_hook {
                            builder = hook(builder);
                        }
                        builder.with_services(move |services| {
                            services.instance(tauri_handle);
                        })
                    }))?;

                let live_tauri = live_tauri_holder.expect("build_app closure always populates live Tauri handle");
                let laravel_app = server.app().clone();
                let section = laravel_app.config().get::<TauriConfig>().cloned().unwrap_or_default();

                let window_title = title_override
                    .or(section.window_title)
                    .unwrap_or_else(|| laravel_app.config().app.name.clone());
                let width = width_override.unwrap_or(section.window_width);
                let height = height_override.unwrap_or(section.window_height);
                let start_path = start_path_override.unwrap_or(section.start_path);
                let dev_url = dev_url_override.or(section.dev_url);
                let hide_on_close = hide_on_close_override.unwrap_or(section.hide_on_close);
                let open_devtools = open_devtools_override.unwrap_or(section.open_devtools);

                *hide_on_close_setup.lock().unwrap_or_else(PoisonError::into_inner) = hide_on_close;

                app.manage(LaravelApp(laravel_app.clone()));
                app.manage(live_tauri.clone());

                // Collect menu action handlers from both the application menu bar and tray menu.
                let mut menu_actions: HashMap<String, MenuAction> = HashMap::new();
                let effective_menu =
                    menu_spec.or_else(|| use_default_menu.then(|| MenuSpec::default_app(window_title.clone())));
                if let Some(ref spec) = effective_menu {
                    spec.collect_actions(&mut menu_actions);
                    let native_menu = spec.build_tauri_menu(app.handle())?;
                    app.set_menu(native_menu)?;
                }
                if let Some(ref tray) = tray_spec
                    && let Some(ref tray_menu) = tray.menu
                {
                    tray_menu.collect_actions(&mut menu_actions);
                }
                let menu_actions = Arc::new(menu_actions);

                if !menu_actions.is_empty() || effective_menu.is_some() || tray_spec.is_some() {
                    let actions_ref = Arc::clone(&menu_actions);
                    let laravel_for_menu = laravel_app.clone();
                    let tauri_for_menu = live_tauri.clone();
                    app.on_menu_event(move |_handle, event| {
                        let id = event.id().as_ref().to_owned();
                        if let Some(action) = actions_ref.get(&id) {
                            execute_menu_action(action, &tauri_for_menu);
                        }
                        dispatch_in_background(&laravel_for_menu, MenuItemClicked { id });
                    });
                }

                #[cfg(feature = "tray")]
                if let Some(tray) = tray_spec {
                    install_tray(app, tray, laravel_app.clone(), live_tauri.clone())?;
                }
                #[cfg(not(feature = "tray"))]
                if tray_spec.is_some() {
                    return Err(Box::new(TauriError::FeatureDisabled { feature: "tray" }));
                }

                #[cfg(feature = "deep-link")]
                if deep_links {
                    use tauri_plugin_deep_link::DeepLinkExt as _;
                    let laravel_for_dl = laravel_app.clone();
                    if let Ok(Some(initial)) = app.deep_link().get_current() {
                        let urls: Vec<String> = initial.into_iter().map(|u| u.to_string()).collect();
                        if !urls.is_empty() {
                            dispatch_in_background(&laravel_for_dl, crate::events::DeepLinkOpened { urls });
                        }
                    }
                    let laravel_for_dl = laravel_app.clone();
                    app.deep_link().on_open_url(move |event| {
                        let urls: Vec<String> = event.urls().into_iter().map(|u| u.to_string()).collect();
                        if !urls.is_empty() {
                            dispatch_in_background(&laravel_for_dl, crate::events::DeepLinkOpened { urls });
                        }
                    });
                }

                // Create the main window if `tauri.conf.json` did not already define one, or
                // navigate an existing `"main"` window to the authenticated bootstrap URL.
                let target_url = match dev_url {
                    Some(raw) => raw,
                    None => server.bootstrap_url(&start_path),
                };
                let parsed_url = url::Url::parse(&target_url)
                    .map_err(|err| TauriError::InvalidConfig(format!("invalid start URL `{target_url}`: {err}")))?;

                let main_window = if let Some(existing) = app.get_webview_window("main") {
                    existing.set_title(&window_title)?;
                    existing.navigate(parsed_url)?;
                    existing
                } else {
                    let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(parsed_url))
                        .title(&window_title)
                        .inner_size(width, height)
                        .resizable(resizable)
                        .decorations(decorations);

                    if let Some((min_w, min_h)) = min_size {
                        builder = builder.min_inner_size(min_w, min_h);
                    }
                    if center {
                        builder = builder.center();
                    }
                    builder.build()?
                };

                #[cfg(any(debug_assertions, feature = "devtools"))]
                if open_devtools {
                    main_window.open_devtools();
                }
                #[cfg(not(any(debug_assertions, feature = "devtools")))]
                let _ = (open_devtools, &main_window);

                let ready_event = DesktopReady {
                    url: server.base_url().to_owned(),
                    port: server.port(),
                    data_dir: server.paths().data_dir.clone(),
                };

                *server_slot_setup.lock().unwrap_or_else(PoisonError::into_inner) = Some(server);

                dispatch_in_background(&laravel_app, ready_event);

                if let Some(hook) = ready_hook {
                    let app_clone = laravel_app.clone();
                    let tauri_clone = live_tauri.clone();
                    tauri::async_runtime::spawn(async move {
                        hook(app_clone, tauri_clone).await;
                    });
                }

                Ok(())
            })
            .build(context)?;

        tauri_app.run(move |app_handle, event| match event {
            RunEvent::WindowEvent { label, event, .. } => {
                handle_window_event(app_handle, &label, event, &hide_on_close_flag);
            }
            #[cfg(target_os = "macos")]
            RunEvent::Reopen {
                has_visible_windows: false,
                ..
            } => {
                if let Some(window) = app_handle.get_webview_window("main") {
                    let _ = window.unminimize();
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            RunEvent::Exit => {
                if let Some(laravel_state) = app_handle.try_state::<LaravelApp>() {
                    let laravel_app = laravel_state.0.clone();
                    let _ = tauri::async_runtime::block_on(tokio::time::timeout(
                        Duration::from_secs(1),
                        laravel_app.scope(async || {
                            let _ = AppExiting.dispatch().await;
                        }),
                    ));
                }

                let server = server_slot.lock().unwrap_or_else(PoisonError::into_inner).take();
                if let Some(mut server) = server {
                    tauri::async_runtime::block_on(server.shutdown(shutdown_timeout));
                }
            }
            _ => {}
        });

        Ok(())
    }
}

fn handle_window_event(app_handle: &AppHandle, label: &str, event: WindowEvent, hide_on_close_flag: &Mutex<bool>) {
    let laravel_app = app_handle.try_state::<LaravelApp>().map(|s| s.0.clone());
    match event {
        WindowEvent::Focused(true) => {
            if let Some(app) = laravel_app {
                dispatch_in_background(
                    &app,
                    WindowFocused {
                        label: label.to_owned(),
                    },
                );
            }
        }
        WindowEvent::Focused(false) => {
            if let Some(app) = laravel_app {
                dispatch_in_background(
                    &app,
                    WindowBlurred {
                        label: label.to_owned(),
                    },
                );
            }
        }
        WindowEvent::CloseRequested { api, .. } => {
            let hide_on_close = *hide_on_close_flag.lock().unwrap_or_else(PoisonError::into_inner);
            let hidden_instead = if hide_on_close && label == "main" {
                api.prevent_close();
                if let Some(window) = app_handle.get_webview_window(label) {
                    let _ = window.hide();
                }
                true
            } else {
                false
            };
            if let Some(app) = laravel_app {
                dispatch_in_background(
                    &app,
                    WindowCloseRequested {
                        label: label.to_owned(),
                        hidden_instead,
                    },
                );
            }
        }
        WindowEvent::Destroyed => {
            if let Some(app) = laravel_app {
                dispatch_in_background(
                    &app,
                    WindowClosed {
                        label: label.to_owned(),
                    },
                );
            }
        }
        _ => {}
    }
}

fn execute_menu_action(action: &MenuAction, tauri: &Tauri) {
    match action {
        MenuAction::Event => {}
        MenuAction::Navigate(path) => {
            let _ = tauri.main_window().focus();
            let _ = tauri.main_window().navigate(path);
        }
        MenuAction::OpenWindow {
            label,
            title,
            path,
            width,
            height,
        } => {
            let _ = tauri.window(label).title(title).path(path).size(*width, *height).open();
        }
        MenuAction::ShowMainWindow => {
            let _ = tauri.main_window().focus();
        }
        MenuAction::HideMainWindow => {
            let _ = tauri.main_window().hide();
        }
        MenuAction::Quit => {
            let _ = tauri.quit();
        }
    }
}

#[cfg(feature = "tray")]
fn install_tray(app: &tauri::App, spec: TraySpec, laravel_app: Application, tauri: Tauri) -> Result<()> {
    use tauri::image::Image;
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    use crate::events::{TrayClickButton, TrayIconClicked};

    let mut builder = TrayIconBuilder::with_id(&spec.id).show_menu_on_left_click(spec.menu_on_left_click);

    if let Some(tooltip) = &spec.tooltip {
        builder = builder.tooltip(tooltip);
    }
    if let Some(title) = &spec.title {
        builder = builder.title(title);
    }
    if let Some(bytes) = &spec.icon_png {
        let image = Image::from_bytes(bytes)?;
        builder = builder.icon(image);
    } else if let Some(default_icon) = app.default_window_icon() {
        builder = builder.icon(default_icon.clone());
    }
    if let Some(ref tray_menu) = spec.menu {
        let built = tray_menu.build_tauri_menu(app.handle())?;
        builder = builder.menu(&built);
    }

    let show_main = spec.show_main_on_left_click;
    let tray_id = spec.id.clone();
    builder = builder.on_tray_icon_event(move |_tray, event| {
        if let TrayIconEvent::Click {
            button,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            let mapped = match button {
                MouseButton::Left => {
                    if show_main {
                        let _ = tauri.main_window().focus();
                    }
                    TrayClickButton::Left
                }
                MouseButton::Right => TrayClickButton::Right,
                MouseButton::Middle => TrayClickButton::Middle,
            };
            dispatch_in_background(
                &laravel_app,
                TrayIconClicked {
                    id: tray_id.clone(),
                    button: mapped,
                },
            );
        }
    });

    builder.build(app)?;
    Ok(())
}
