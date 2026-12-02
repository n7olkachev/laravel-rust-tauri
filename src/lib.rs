//! Build native macOS, Windows, and Linux desktop applications with
//! [Laravel for Rust](https://laravel.com/rust) and [Tauri v2](https://v2.tauri.app).
//!
//! Both Laravel for Rust (Axum + Tokio) and Tauri v2 (Rust + Tokio) compile into a **single
//! native binary** using the OS WebView — no Electron, no bundled Node or PHP runtime, and no
//! sidecar process. Your existing routes, SQLite database, compiled migrations, sessions, CSRF,
//! Inertia/MiniJinja views, queues, ticks, Reverb WebSockets, and durable workflows all run
//! inside the desktop app.
//!
//! # Quick start
//!
//! Register [`TauriServiceProvider`] in `src/app.rs`:
//!
//! ```no_run
//! use laravel::Application;
//! use laravel_rust_tauri::TauriServiceProvider;
//!
//! pub fn configure() -> laravel::foundation::ApplicationBuilder {
//!     Application::configure().with_providers(|providers| {
//!         providers.add(TauriServiceProvider);
//!     })
//! }
//! ```
//!
//! Scaffold `tauri.conf.json`, `build.rs`, `icons/icon.png`, and `src/bin/desktop.rs`:
//!
//! ```shell
//! laravel tauri:init
//! cargo run --bin desktop
//! ```
//!
//! Or launch directly from `src/bin/desktop.rs` (passing `tauri::generate_context!()`):
//!
//! ```no_run
//! use laravel_rust_tauri::{Desktop, TraySpec};
//!
//! # fn configure() -> laravel::foundation::ApplicationBuilder { laravel::Application::configure() }
//! fn launch(context: tauri::Context<tauri::Wry>) {
//!     Desktop::new(configure)
//!         .title("DeskNotes")
//!         .size(1180.0, 780.0)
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
//!         .expect("failed to start desktop app");
//! }
//! ```
//!
//! Inject [`Tauri`] in any Laravel handler, job, workflow, or listener:
//!
//! ```no_run
//! use laravel::container::Inject;
//! use laravel::http::StatusCode;
//! use laravel_rust_tauri::Tauri;
//!
//! pub async fn export(tauri: Inject<Tauri>) -> laravel::Result<StatusCode> {
//!     if let Some(path) = tauri
//!         .dialog()
//!         .file()
//!         .title("Export Notes")
//!         .file_name("notes.md")
//!         .filter("Markdown", &["md"])
//!         .save_file()
//!         .await?
//!     {
//!         std::fs::write(&path, "# Exported\n")?;
//!         tauri.notify("Export complete", format!("Saved to {}", path.display()))?;
//!     }
//!     Ok(StatusCode::NO_CONTENT)
//! }
//! ```
//!
//! # Headless testing
//!
//! Test desktop handlers in `cargo test` without a GUI or display server using
//! [`testing::TauriFake`] and [`testing::ApplicationBuilderExt::with_tauri_fake`]:
//!
//! ```no_run
//! use std::path::PathBuf;
//! use laravel::Application;
//! use laravel_rust_tauri::testing::{ApplicationBuilderExt, TauriFake};
//!
//! let fake = TauriFake::new();
//! fake.script_save_file(Some(PathBuf::from("/tmp/notes.md")));
//!
//! let app = Application::configure()
//!     .for_testing(env!("CARGO_MANIFEST_DIR"))
//!     .with_tauri_fake(&fake)
//!     .create();
//! ```
//!
//! # Features
//!
//! | Feature | Default | Enables |
//! | --- | --- | --- |
//! | `tray` | yes | System tray icon & popup menus (`tauri/tray-icon`) |
//! | `dialog` | yes | Native file open/save and message/confirm dialogs (`tauri-plugin-dialog`) |
//! | `notification` | yes | Native OS notifications (`tauri-plugin-notification`) |
//! | `opener` | yes | Open external URLs/files and reveal in file manager (`tauri-plugin-opener`) |
//! | `clipboard` | yes | System clipboard read/write/clear (`tauri-plugin-clipboard-manager`) |
//! | `deep-link` | no | OS custom URL scheme events (`tauri-plugin-deep-link`) |
//! | `global-shortcut` | no | Global OS keyboard shortcuts (`tauri-plugin-global-shortcut`) |
//! | `devtools` | no | Allow opening WebView devtools in release builds (`tauri/devtools`) |
//! | `database` / `database-sqlite` | no | Opt into Laravel's database layer / SQLite driver |

pub mod command;
pub mod config;
pub mod desktop;
pub mod error;
pub mod events;
pub mod handle;
pub mod menu;
pub mod provider;
pub mod security;
pub mod server;
pub mod storage;
pub mod testing;

pub use tauri;

pub use crate::config::TauriConfig;
pub use crate::desktop::Desktop;
pub use crate::error::{Result, TauriError};
pub use crate::handle::{
    ClipboardAction, DialogAction, FileDialogAction, LaravelApp, MessageKind, NotificationAction, Tauri, WindowAction,
    laravel_app, scope,
};
pub use crate::menu::{MenuAction, MenuEntry, MenuItemSpec, MenuSpec, PredefinedKind, SubmenuSpec, TraySpec};
pub use crate::provider::TauriServiceProvider;
pub use crate::security::LaunchToken;
pub use crate::server::{EmbeddedServer, ServerOptions};
pub use crate::storage::DesktopPaths;
