# Changelog

All notable changes to `laravel-rust-tauri` will be documented in this file.

## [Unreleased]

### Changed
- Upgraded direct `laravel-rust` dependencies to v0.4.0.
- Updated application and test migrations to the module-level `migrations!` declaration and `db::Transaction` API.
- No session or queue migration is added: the demo uses Laravel's cookie session driver and does not dispatch database-queued jobs. Applications opting into database sessions or database queues must register the corresponding `session::table!()` or `queue::tables!()` migration; Laravel's queue macro now creates the `(queue, id)` index.

## [0.1.1] - 2026-12-02

### Fixed
- `laravel tauri:init` now also scaffolds `icons/icon.ico` (required by `tauri-build` on Windows) and lists it in `tauri.conf.json`.
- `sqlite_url_for_path` now formats Windows drive paths as `sqlite://C:/...` so `SQLx` preserves `Path::is_absolute()` on Windows.
- Removed `unused_mut` warning in `MenuSpec::default_app` on non-macOS targets.
- Omitted `common-controls-v6` from the library crate's `tauri` dependency so downstream Windows library tests don't require a manifest (desktop binaries still get `common-controls-v6` from their own `tauri = "2"` + `tauri-build`).

## [0.1.0] - 2026-12-02

### Added
- `Desktop` runner booting a Laravel for Rust application inside a native Tauri v2 desktop shell in a single compiled binary.
- `EmbeddedServer` binding an ephemeral `127.0.0.1:0` loopback port with `DesktopGuardLayer`:
  - 256-bit OS-CSPRNG `LaunchToken` with constant-time comparison and redacted `Debug`.
  - `/__tauri/bootstrap` cookie exchange setting an `HttpOnly; SameSite=Lax; Path=/` session cookie with open-redirect sanitization.
  - Strict `Host` and `Origin` header enforcement against DNS rebinding and cross-origin probing.
  - Stripping of internal desktop transport credentials before forwarding into Laravel's router and `EncryptCookies`.
- `DesktopPaths` zero-config OS app-data directory setup, persisted `0600` `APP_KEY` generation, space- and Windows-safe SQLite URLs, and optional `auto_migrate(true)` (`migrate --force` on boot).
- Injectable `Tauri` DI service (`Inject<Tauri>`) covering windows (multi-window pointed at Laravel routes), native async non-blocking dialogs (message, confirm, open/save file, folder picker), OS notifications, system clipboard, external URL/path opener and file-manager reveal, tray tooltip updates, frontend event emission, and raw `tauri::AppHandle` escape hatch.
- `laravel_app` and `scope` helpers for calling Laravel models, DB, cache, and DI services from custom `#[tauri::command]` handlers.
- Declarative `MenuSpec` and `TraySpec` builders with built-in navigation, secondary window, show/hide, and quit actions, plus macOS Dock reopen and `hide_on_close` tray behavior.
- Native OS event bridge dispatching `DesktopReady`, `WindowFocused`, `WindowBlurred`, `WindowCloseRequested`, `WindowClosed`, `MenuItemClicked`, `TrayIconClicked`, `DeepLinkOpened`, `ShortcutTriggered`, and `AppExiting` as standard Laravel `#[derive(Event)]` types.
- `TauriServiceProvider` with `TauriConfig` (`TAURI_*` env vars), web-mode detached `Tauri` binding, and `laravel tauri:init` scaffolding console command.
- `TauriFake` and `ApplicationBuilderExt::with_tauri_fake` for headless testing of desktop handlers in `cargo test` without a display server.
- `demo/` (`desknotes-demo`): complete local-first notes application sharing one Laravel Rust codebase across both web mode (`src/main.rs`) and native Tauri v2 desktop mode (`src/bin/desktop.rs`).
