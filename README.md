# laravel-rust-tauri

Build native macOS, Windows, and Linux desktop applications with [Laravel for Rust](https://laravel.com/rust) and [Tauri v2](https://v2.tauri.app).

Both Laravel for Rust (Axum + Tokio) and Tauri v2 (Rust + Tokio) compile into **one native binary** backed by the OS WebView — no Electron, no bundled PHP or Node runtime, and no sidecar process. Your existing routes, sessions, CSRF protection, SQLite database, compiled migrations, Inertia or MiniJinja views, queues, ticks, Reverb WebSockets, and durable workflows all run inside the desktop app.

---

## Quick Start

### 1. Add dependencies

```toml
# Cargo.toml
[dependencies]
laravel-rust-tauri = "0.1"
tauri = "2"

[build-dependencies]
tauri-build = "2"
```

### 2. Register `TauriServiceProvider`

Register the provider in `src/app.rs`. Your application keeps working normally as a web server (`laravel serve`) — in web mode, `Inject<Tauri>` resolves in a detached state where `tauri.is_desktop()` returns `false`.

```rust
use laravel::Application;
use laravel_rust_tauri::TauriServiceProvider;

pub fn configure() -> laravel::foundation::ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(TauriServiceProvider);
        })
        // ...your routes, migrations, views, events
}
```

### 3. Scaffold desktop files and launch

```shell
laravel tauri:init --name "DeskNotes" --identifier "com.acme.desknotes"
cargo run --bin desktop
```

`tauri:init` creates `tauri.conf.json`, `capabilities/default.json`, `build.rs`, `icons/icon.png`, and `src/bin/desktop.rs`:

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

## Using Native Desktop APIs in Laravel

Inject `Tauri` into any Laravel route handler, queued job, durable workflow, or event listener:

```rust
use laravel::container::Inject;
use laravel::http::{Redirect, StatusCode};
use laravel_rust_tauri::Tauri;

pub async fn open_settings(tauri: Inject<Tauri>) -> laravel::Result<StatusCode> {
    tauri
        .window("settings")
        .title("Settings")
        .path("/settings")
        .size(560.0, 420.0)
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

### Available operations on `Inject<Tauri>`

| Area | Methods |
| --- | --- |
| **Runtime** | `is_desktop()`, `is_live()`, `is_fake()`, `base_url()`, `data_dir()`, `app_handle()`, `quit()`, `exit(code)` |
| **Windows** | `window(label)` / `main_window()` → `.title()`, `.path()`, `.url()`, `.size()`, `.min_size()`, `.resizable()`, `.decorations()`, `.always_on_top()`, `.center()`, `.open()`, `.navigate()`, `.show()`, `.hide()`, `.focus()`, `.close()`, `.set_title()`, `.eval()`, `.open_devtools()` |
| **Dialogs** *(async, non-blocking)* | `dialog().message()`, `dialog().message_with_kind()`, `dialog().confirm()`, `dialog().file()` → `.title()`, `.directory()`, `.file_name()`, `.filter()`, `.pick_file()`, `.pick_files()`, `.pick_folder()`, `.save_file()` |
| **Notifications** | `notify(title, body)`, `notification().title(...).body(...).show()` |
| **Clipboard** | `clipboard().write_text(...)`, `clipboard().read_text()`, `clipboard().clear()` |
| **OS Opener** | `open_url(...)`, `open_path(...)`, `reveal_in_dir(...)` |
| **Tray & Frontend** | `set_tray_tooltip(...)`, `set_tray_tooltip_by_id(...)`, `emit(event, payload)`, `emit_to(label, event, payload)` |

### Calling Laravel from custom `#[tauri::command]` handlers

Need direct Tauri JS↔Rust IPC alongside your Laravel routes? Use `laravel_rust_tauri::scope` inside any `#[tauri::command]` to run inside a full Laravel application context (models, DB, cache, DI):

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

Register your command handler via `.configure_tauri(|b| b.invoke_handler(tauri::generate_handler![note_count]))`.

---

## Native OS Events as Laravel Events

Native window, menu, tray, shortcut, deep-link, and exit callbacks automatically dispatch standard Laravel `#[derive(Event)]` types inside `app.scope(...)`:

| Event | Dispatched when |
| --- | --- |
| `events::DesktopReady` | Embedded server & main window finished starting (`url`, `port`, `data_dir`) |
| `events::WindowFocused` / `WindowBlurred` | Any native window gains or loses focus |
| `events::WindowCloseRequested` | User clicks close (includes `hidden_instead` when `hide_on_close` intercepts it) |
| `events::WindowClosed` | Window is destroyed |
| `events::MenuItemClicked` | Any application menu or tray menu item is activated |
| `events::TrayIconClicked` | System tray icon is clicked (`Left`, `Right`, `Middle`) |
| `events::DeepLinkOpened` | OS opens a registered URL scheme (`deep-link` feature) |
| `events::ShortcutTriggered` | Global hotkey fires (`global-shortcut` feature) |
| `events::AppExiting` | Desktop app begins shutting down |

```rust
use laravel::event::{Event, listener};
use laravel_rust_tauri::events::MenuItemClicked;

#[listener]
pub async fn on_menu_click(event: Event<MenuItemClicked>) {
    tracing::info!(id = %event.id, "Menu item activated");
}
```

---

## How It Works & Security Model

Rather than forcing HTTP through custom WebView URI schemes (which break `Set-Cookie`, sessions, CSRF, streaming SSE, and Reverb WebSockets across OS WebViews), `laravel-rust-tauri` binds an ephemeral loopback port (`127.0.0.1:0`) inside the same Tokio runtime and wraps `app.into_router()` in `DesktopGuardLayer`:

1. **Per-launch 256-bit secret (`LaunchToken`):** generated from OS CSPRNG on every startup and compared in constant time.
2. **Bootstrap cookie exchange (`/__tauri/bootstrap`):** every window loads `/__tauri/bootstrap?token=<secret>&next=<path>`, which verifies the token, sanitizes `next` against open redirects, sets an `HttpOnly; SameSite=Lax; Path=/` cookie (`__laravel_tauri_session`), and redirects (`302`) to the requested route. Subsequent HTML links, forms, Inertia visits, SSE streams, and Reverb WebSockets authenticate seamlessly.
3. **Strict `Host` and `Origin` checks:** requests with a mismatched `Host` header (DNS rebinding) or cross-origin `Origin` header (another browser tab probing localhost) are rejected with `403 Forbidden`.
4. **Transport credential isolation:** `__laravel_tauri_session` and `X-Laravel-Tauri-Token` are stripped before forwarding into Laravel's router, so `EncryptCookies` never tries to decrypt them and handlers/logs never see them.
5. **Least-privilege WebView capabilities:** because native dialogs, notifications, clipboard, and openers are called from Rust handlers rather than WebView JS IPC, `capabilities/default.json` only grants `core:default`.
6. **Zero-config writable storage:** packaged apps run from read-only bundles (`/Applications/...`, `Program Files/...`). `DesktopPaths` prepares the OS app-data directory, persists an auto-generated `0600` `APP_KEY` across launches, formats SQLite URLs safely for paths with spaces (such as `Application Support`) and Windows drive letters, forces `SESSION_SECURE_COOKIE=false` on loopback HTTP, and optionally runs `migrate --force` before opening the window.

---

## Headless Testing (`TauriFake`)

Test routes that open windows, show confirmation dialogs, export files, copy to clipboard, or send notifications in plain `cargo test` without a display server:

```rust
use std::path::PathBuf;
use laravel::testing::MakesHttpRequests as _;
use laravel_rust_tauri::testing::{ApplicationBuilderExt as _, TauriFake};

#[tokio::test]
async fn exports_note_with_native_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let export_path = dir.path().join("note.md");

    let fake = TauriFake::new().with_data_dir(dir.path());
    fake.script_save_file(Some(export_path.clone()));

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

## Cargo Features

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

---

## Environment Configuration (`TauriConfig`)

When `TauriServiceProvider` is registered, these optional environment variables provide defaults (explicit calls on `Desktop::new(...)` always win):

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

## Demo App (`demo/` — DeskNotes)

This repository includes **DeskNotes**, a local-first notes application sharing one Laravel for Rust + SQLite + MiniJinja codebase across both targets:

```shell
# Run as a native desktop app (OS WebView + SQLite in App Data + Menu Bar + Tray)
cargo run -p desknotes-demo --bin desktop

# Run the exact same app as a standard Laravel web server (http://127.0.0.1:8000)
cargo run -p desknotes-demo
```

On macOS (`aarch64-apple-darwin`), the full stripped release binary of DeskNotes (Laravel for Rust + Axum + Tokio + SQLx/SQLite + MiniJinja + Tauri v2 + native dialog/notification/clipboard/opener/tray plugins, default release profile without LTO) compiles to **38 MB** as a single standalone executable — no Electron or runtime bundle required.

---

## Platform Prerequisites

Tauri v2 links against each OS's native WebView:

- **macOS:** Xcode Command Line Tools (`WKWebView` built into macOS)
- **Windows:** MSVC Build Tools (WebView2 is built into Windows 10/11)
- **Linux (Debian/Ubuntu):** `sudo apt-get install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf libxdo-dev`

---

## License

MIT
