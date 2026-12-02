//! Laravel [`ServiceProvider`] for `laravel-rust-tauri`.
//!
//! Registering [`TauriServiceProvider`] in `src/app.rs` enables:
//! - Reading [`TauriConfig`](crate::TauriConfig) (`TAURI_*` environment variables)
//! - Resolving `Inject<Tauri>` cleanly even when running as a regular web server (`laravel serve`),
//!   where `tauri.is_desktop()` returns `false`
//! - The `laravel tauri:init` scaffolding console command
//!
//! When launched through [`Desktop::run`](crate::Desktop::run), the detached default binding is
//! automatically replaced by the live desktop [`Tauri`] handle.

use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

use crate::command::TauriInit;
use crate::handle::Tauri;

/// Service provider integrating `laravel-rust-tauri` into a Laravel for Rust application.
#[derive(Debug, Clone, Copy, Default)]
pub struct TauriServiceProvider;

impl TauriServiceProvider {
    /// Create a new [`TauriServiceProvider`].
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl ServiceProvider for TauriServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.instance(Tauri::detached());
        app.commands().add::<TauriInit>();
    }
}
