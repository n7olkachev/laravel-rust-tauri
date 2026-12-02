<p align="center">
  <img src="https://raw.githubusercontent.com/n7olkachev/laravel-rust-tauri/main/art/logo.svg" width="72" alt="Laravel Rust Tauri">
</p>

<h1 align="center">Laravel Rust Tauri</h1>

<p align="center">
  Build native macOS, Windows, and Linux desktop apps with <a href="https://laravel.com/rust">Laravel for Rust</a> and <a href="https://v2.tauri.app">Tauri v2</a>.<br>
  One compiled Rust binary, the OS WebView, and zero Electron.
</p>

<p align="center">
  <a href="https://crates.io/crates/laravel-rust-tauri"><img src="https://img.shields.io/crates/v/laravel-rust-tauri?label=crates.io&color=f53003" alt="The crate on crates.io"></a>
  <a href="https://docs.rs/laravel-rust-tauri"><img src="https://img.shields.io/docsrs/laravel-rust-tauri?label=docs.rs" alt="The documentation on docs.rs"></a>
  <a href="https://github.com/n7olkachev/laravel-rust-tauri/actions/workflows/ci.yml"><img src="https://github.com/n7olkachev/laravel-rust-tauri/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status"></a>
  <a href="https://github.com/n7olkachev/laravel-rust-tauri/blob/main/LICENSE"><img src="https://img.shields.io/badge/license-MIT-3b82f6" alt="MIT license"></a>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#native-desktop-apis">Native APIs</a> ·
  <a href="#architecture--security">Architecture</a> ·
  <a href="#headless-testing">Testing</a> ·
  <a href="#try-the-demo">Try the demo</a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/n7olkachev/laravel-rust-tauri/main/art/desknotes-dark.webp">
  <source media="(prefers-color-scheme: light)" srcset="https://raw.githubusercontent.com/n7olkachev/laravel-rust-tauri/main/art/desknotes-light.webp">
  <img src="https://raw.githubusercontent.com/n7olkachev/laravel-rust-tauri/main/art/desknotes-dark.webp" alt="DeskNotes running natively in Tauri v2 backed by Laravel for Rust and local SQLite">
</picture>

Laravel for Rust (Axum + Tokio) and Tauri v2 (Rust + Tokio) share **the same process and runtime**. Your existing routes, sessions, CSRF protection, SQLite database, compiled migrations, Inertia or MiniJinja views, queues, ticks, Reverb WebSockets, and durable workflows all run inside one standalone native executable — no Electron, no bundled PHP or Node runtime, and no sidecar process.

> `laravel-rust-tauri` is a community package. It isn't affiliated with Laravel or Tauri.

---

## Quick start

### 1. Add dependencies

```toml
# Cargo.toml
[dependencies]
laravel-rust-tauri = "0.1"
tauri = "2"

[build-dependencies]
tauri-build = "2"
```

### 2. Register the service provider

Add `TauriServiceProvider` in `src/app.rs`. Your application keeps working normally as a web server (`laravel serve`) — in web mode, `Inject<Tauri>` resolves cleanly with `tauri.is_desktop() == false`.

```rust
use laravel::Application;
use laravel_rust_tauri::TauriServiceProvider;

pub fn configure() -> laravel::foundation::ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(TauriServiceProvider);
        })
        // ...your routes, migrations, views, and listeners
}
```

### 3. Scaffold desktop files and launch

```shell
laravel tauri:init --name "DeskNotes" --identifier "com.acme.desknotes"
cargo run --bin desktop
```

`tauri:init` writes `tauri.conf.json`, `capabilities/default.json`, `build.rs`, `icons/icon.png`, and `src/bin/desktop.rs`:

```rust
// src/bin/desktop.rs
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use laravel_rust_tauri::{Desktop, TraySpec};

fn main() {
    Desktop::new(app::configure)
        .title("DeskNotes")
        .size(1180.0, 780.0)
        .min_size(800.0, 560.0)
        .sqlite("desknotes.sqlite")
        .auto_migrate(true)
        .hide_on_close(true)
        .default_menu()
        .tray(
            TraySpec::new()
                .tooltip("DeskNotes")
                .menu(|menu| {
                    menu.show_main_window("show", "Show Window")
                        .route("new", "New Note", "/notes/new")
                        .separator()
                        .quit("quit", "Quit")
                }),
        )
        .run(tauri::generate_context!())
        .expect("failed to launch desktop application");
}
```

---

## Native desktop APIs

Inject `Tauri` into any Laravel route handler, queued job, durable workflow, or event listener. Open secondary windows pointed at Laravel routes, prompt with async non-blocking OS dialogs, copy to the system clipboard, or send native notifications without writing JS IPC boilerplate:

```rust
use laravel::container::Inject;
use laravel::http::{Redirect, StatusCode};
use laravel_rust_tauri::Tauri;

pub async fn open_settings(tauri: Inject<Tauri>) -> laravel::Result<StatusCode> {
    tauri
        .window("settings")
        .title("DeskNotes — Settings")
        .path("/settings")
        .size(660.0, 380.0)
        .open()?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn export_markdown(tauri: Inject<Tauri>) -> laravel::Result<Redirect> {
    if let Some(path) = tauri
        .dialog()
        .file()
        .title("Export Note")
        .file_name("note.md")
        .filter("Markdown", &["md", "txt"])
        .save_file()
        .await?
    {
        std::fs::write(&path, "# Exported from Laravel for Rust\n")?;
        tauri.notify("Export complete", format!("Saved to {}", path.display()))?;
        tauri.reveal_in_dir(&path)?;
    }

    Ok(Redirect::to("/"))
}
```

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/n7olkachev/laravel-rust-tauri/main/art/settings-dark.webp">
    <source media="(prefers-color-scheme: light)" srcset="https://raw.githubusercontent.com/n7olkachev/laravel-rust-tauri/main/art/settings-light.webp">
    <img src="https://raw.githubusercontent.com/n7olkachev/laravel-rust-tauri/main/art/settings-dark.webp" width="680" alt="Secondary native Settings window showing runtime mode, ephemeral loopback URL, and OS app-data directory">
  </picture>
</p>

### What `Inject<Tauri>` provides

| Area | Methods |
| --- | --- |
| **Runtime** | `is_desktop()`, `is_live()`, `is_fake()`, `base_url()`, `data_dir()`, `app_handle()`, `quit()`, `exit(code)` |
| **Windows** | `window(label)` / `main_window()` → `.title()`, `.path()`, `.url()`, `.size()`, `.min_size()`, `.resizable()`, `.decorations()`, `.always_on_top()`, `.center()`, `.open()`, `.navigate()`, `.show()`, `.hide()`, `.focus()`, `.close()`, `.set_title()`, `.eval()`, `.open_devtools()` |
| **Dialogs** *(async, non-blocking)* | `dialog().message()`, `dialog().message_with_kind()`, `dialog().confirm()`, `dialog().file()` → `.title()`, `.directory()`, `.file_name()`, `.filter()`, `.pick_file()`, `.pick_files()`, `.pick_folder()`, `.save_file()` |
| **Notifications** | `notify(title, body)`, `notification().title(...).body(...).show()` |
| **Clipboard** | `clipboard().write_text(...)`, `clipboard().read_text()`, `clipboard().clear()` |
| **OS Opener** | `open_url(...)`, `open_path(...)`, `reveal_in_dir(...)` |
| **Tray & Frontend** | `set_tray_tooltip(...)`, `set_tray_tooltip_by_id(...)`, `emit(event, payload)`, `emit_to(label, event, payload)` |

### Native OS events on Laravel's event bus

Native window, menu, tray, deep-link, global shortcut, and shutdown callbacks automatically dispatch standard Laravel `#[derive(Event)]` types inside `app.scope(...)`:

| Event | Dispatched when |
| --- | --- |
| `events::DesktopReady` | Embedded server & main window finished starting (`url`, `port`, `data_dir`) |
| `events::WindowFocused` / `WindowBlurred` | Any native window gains or loses focus |
| `events::WindowCloseRequested` | User clicks close (reports `hidden_instead` when `hide_on_close` intercepts it) |
| `events::WindowClosed` | Window is destroyed |
| `events::MenuItemClicked` | Any application menu or tray menu item is clicked |
| `events::TrayIconClicked` | System tray icon is clicked (`Left`, `Right`, `Middle`) |
| `events::DeepLinkOpened` | OS opens a registered custom URL scheme (`deep-link` feature) |
| `events::ShortcutTriggered` | Global hotkey fires (`global-shortcut` feature) |
| `events::AppExiting` | Desktop app begins shutting down |

```rust
use laravel::event::{Event, listener};
use laravel_rust_tauri::events::MenuItemClicked;

#[listener]
pub async fn on_menu_click(event: Event<MenuItemClicked>) {
    tracing::info!(id = %event.id, "Native menu item activated");
}
```

### Calling Laravel from custom `#[tauri::command]` handlers

If you also use Tauri's JS↔Rust IPC commands, wrap them in `laravel_rust_tauri::scope` to get full access to Laravel's DB, models, cache, and DI container:

```rust
#[tauri::command]
async fn note_count(app: tauri::AppHandle) -> Result<i64, String> {
    laravel_rust_tauri::scope(&app, async || {
        laravel::db::query!("SELECT COUNT(*) FROM notes")
            .scalar::<i64>()
            .await
            .map(|n| n.unwrap_or(0))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}
```

Register custom commands through `.configure_tauri(|b| b.invoke_handler(tauri::generate_handler![note_count]))`.

---

## Architecture & security

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/n7olkachev/laravel-rust-tauri/main/art/architecture-dark.webp">
  <source media="(prefers-color-scheme: light)" srcset="https://raw.githubusercontent.com/n7olkachev/laravel-rust-tauri/main/art/architecture-light.webp">
  <img src="https://raw.githubusercontent.com/n7olkachev/laravel-rust-tauri/main/art/architecture-dark.webp" alt="Single-binary architecture connecting Tauri v2, DesktopGuardLayer on 127.0.0.1:0, and Laravel for Rust">
</picture>

Instead of tunneling HTTP over custom WebView URI schemes (which break `Set-Cookie`, sessions, CSRF, streaming SSE, and Reverb WebSockets across OS WebViews), `laravel-rust-tauri` binds an ephemeral loopback port (`127.0.0.1:0`) inside Tauri's Tokio runtime and wraps `app.into_router()` in `DesktopGuardLayer`:

1. **Per-launch 256-bit `LaunchToken`** — generated from the OS CSPRNG on every startup, verified in constant time, and redacted in `Debug`.
2. **Bootstrap cookie exchange (`/__tauri/bootstrap`)** — every window opens at `/__tauri/bootstrap?token=<secret>&next=<path>`, verifies the token, sanitizes `next` against open redirects, sets an `HttpOnly; SameSite=Lax; Path=/` cookie (`__laravel_tauri_session`), and redirects (`302`) to the target route. Normal links, forms, Inertia visits, SSE streams, and Reverb WebSockets authenticate automatically.
3. **Strict `Host` and `Origin` checks** — rejects DNS rebinding and cross-origin browser tab probing with `403 Forbidden`.
4. **Transport credential isolation** — strips `__laravel_tauri_session` and `X-Laravel-Tauri-Token` before forwarding into Laravel's router, so `EncryptCookies` never tries to decrypt them and handlers/logs never see them.
5. **Least-privilege WebView capabilities** — because dialogs, notifications, clipboard, and openers execute on the Rust side, `capabilities/default.json` only grants `core:default`.
6. **Zero-config OS storage** — packaged apps run from read-only bundles (`/Applications/...`, `Program Files/...`). `DesktopPaths` prepares a writable OS app-data folder, persists a `0600` `APP_KEY` across restarts, encodes SQLite URLs safely for paths with spaces (like `Application Support`) and Windows drive letters, forces `SESSION_SECURE_COOKIE=false` on loopback HTTP, and runs `migrate --force` on boot when `.auto_migrate(true)` is enabled.

---

## Headless testing

Test handlers that open windows, show confirmation dialogs, export files, copy to clipboard, or send notifications in plain `cargo test` with **no GUI or display server** using `TauriFake`:

```rust
use std::path::PathBuf;
use laravel::testing::MakesHttpRequests as _;
use laravel_rust_tauri::testing::{ApplicationBuilderExt as _, TauriFake};

#[tokio::test]
async fn exports_note_with_native_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let export_path = dir.path().join("welcome.md");

    let fake = TauriFake::new().with_data_dir(dir.path());
    fake.script_save_file(Some(export_path.clone()));
    fake.script_confirm(false);

    let app = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_tauri_fake(&fake)
        .create();

    app.post("/notes/1/export").await.assert_redirect();

    assert!(export_path.is_file());
    fake.assert_notified("Note Exported")
        .assert_revealed_in_dir(&export_path);
}
```

---

## Cargo features

| Feature | Default | Enables |
| --- | --- | --- |
| `tray` | yes | System tray icon & popup menus (`tauri/tray-icon`, `tauri/image-png`) |
| `dialog` | yes | Native open/save file and message/confirm dialogs (`tauri-plugin-dialog`) |
| `notification` | yes | Native OS notifications (`tauri-plugin-notification`) |
| `opener` | yes | Open external URLs/files & reveal in Finder/Explorer (`tauri-plugin-opener`) |
| `clipboard` | yes | System clipboard read/write/clear (`tauri-plugin-clipboard-manager`) |
| `deep-link` | no | Custom URL scheme handling (`tauri-plugin-deep-link`) |
| `global-shortcut` | no | Global OS keyboard shortcuts (`tauri-plugin-global-shortcut`) |
| `devtools` | no | Enable `window.open_devtools()` in release builds (`tauri/devtools`) |
| `database` / `database-sqlite` | no | Opt into Laravel's database layer / SQLite driver |

## Environment variables (`TauriConfig`)

When `TauriServiceProvider` is registered, optional `TAURI_*` variables provide defaults (explicit calls on `Desktop::new(...)` always take precedence):

| Variable | Default | Purpose |
| --- | --- | --- |
| `TAURI_WINDOW_TITLE` | `APP_NAME` | Main window title |
| `TAURI_WINDOW_WIDTH` | `1200.0` | Initial window width (logical px) |
| `TAURI_WINDOW_HEIGHT` | `800.0` | Initial window height (logical px) |
| `TAURI_START_PATH` | `/` | Initial Laravel route loaded on launch |
| `TAURI_DEV_URL` | none | Optional external dev server URL |
| `TAURI_AUTO_MIGRATE` | `false` | Run `migrate --force` on startup |
| `TAURI_OPEN_DEVTOOLS` | `false` | Open WebView devtools on startup |
| `TAURI_HIDE_ON_CLOSE` | `false` | Hide main window on close (tray apps) |

---

## Try the demo

The repository ships with **DeskNotes** (`demo/`), a local-first SQLite + MiniJinja notes app running from a single shared Laravel for Rust codebase in both desktop and web mode:

```shell
# Native desktop app (OS WebView + SQLite in App Data + Menu Bar + System Tray)
cargo run -p desknotes-demo --bin desktop

# Exact same app as a standard Laravel web server (http://127.0.0.1:8000)
cargo run -p desknotes-demo
```

On macOS (`aarch64-apple-darwin`), the full stripped release binary of DeskNotes (Laravel for Rust + Axum + Tokio + SQLx/SQLite + MiniJinja + Tauri v2 + native dialog/notification/clipboard/opener/tray plugins, default release profile without LTO) compiles to **38 MB** as a single standalone executable.

### Platform prerequisites

- **macOS:** Xcode Command Line Tools (`WKWebView` is built into macOS)
- **Windows:** MSVC Build Tools (`WebView2` is built into Windows 10/11)
- **Linux (Debian/Ubuntu):** `sudo apt-get install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf libxdo-dev`

---

## License

MIT
