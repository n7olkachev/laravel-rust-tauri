//! Error types returned by `laravel-rust-tauri`.

use std::path::PathBuf;

/// Result alias for `laravel-rust-tauri` operations.
pub type Result<T, E = TauriError> = std::result::Result<T, E>;

/// Errors produced while starting or interacting with the desktop runtime.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TauriError {
    /// A desktop API was called when the application is not running inside Tauri (for example,
    /// during `laravel serve` in web mode).
    #[error("desktop API `{operation}` requires the application to be running inside Tauri")]
    NotRunning {
        /// The desktop operation that was attempted.
        operation: &'static str,
    },

    /// The required Cargo feature is disabled.
    #[error("desktop feature `{feature}` is not enabled in Cargo.toml")]
    FeatureDisabled {
        /// Cargo feature name.
        feature: &'static str,
    },

    /// Invalid configuration or argument supplied by the caller.
    #[error("{0}")]
    InvalidConfig(String),

    /// Failed to bind or serve the embedded localhost HTTP server.
    #[error("embedded localhost server failed: {0}")]
    Server(#[source] std::io::Error),

    /// Failed to prepare desktop data directories or persisted keys.
    #[error("desktop storage error at `{path}`: {source}")]
    Storage {
        /// Path that failed.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },

    /// Cryptographic random number generation failed.
    #[error("failed to generate secure random bytes: {0}")]
    Random(String),

    /// Laravel failed to construct the application from its builder.
    #[error("Laravel application startup failed: {0}")]
    LaravelStartup(String),

    /// Laravel failed to boot its service providers.
    #[error("Laravel application failed to boot: {0}")]
    LaravelBoot(String),

    /// Automatic database migrations exited with a nonzero status.
    #[error("automatic database migrations failed (exit code {exit_code}): {details}")]
    MigrationFailed {
        /// Process/command exit code returned by `migrate --force`.
        exit_code: u8,
        /// Captured stderr/stdout diagnostics.
        details: String,
    },

    /// A requested Tauri window does not exist.
    #[error("window `{label}` was not found")]
    WindowNotFound {
        /// Window label.
        label: String,
    },

    /// A Tauri runtime or plugin operation returned an error.
    #[error("Tauri error: {0}")]
    Tauri(String),
}

impl From<tauri::Error> for TauriError {
    fn from(error: tauri::Error) -> Self {
        Self::Tauri(error.to_string())
    }
}
