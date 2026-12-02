//! Embedded loopback HTTP server running a Laravel [`Application`] inside the desktop process.
//!
//! [`EmbeddedServer`] is intentionally decoupled from Tauri's GUI event loop so it can be booted
//! both inside [`Desktop::run`](crate::Desktop::run) and headlessly in automated integration tests.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use laravel::Application;
use laravel::foundation::{ApplicationBuilder, LogGuard, LoggingError};
use laravel::testing::MakesConsoleRequests as _;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::error::{Result, TauriError};
use crate::security::{DesktopGuardLayer, LaunchToken, bootstrap_url};
use crate::storage::DesktopPaths;

/// Options controlling how [`EmbeddedServer::start`] configures and boots Laravel.
#[derive(Debug, Clone)]
pub struct ServerOptions {
    /// Writable OS app-data directory.
    pub data_dir: PathBuf,
    /// Optional SQLite database filename (relative to `data_dir`) or absolute path.
    pub sqlite: Option<String>,
    /// Whether to execute `migrate --force` after booting Laravel.
    pub auto_migrate: bool,
    /// Extra environment variables applied on top of `.env` / process environment.
    pub env_vars: Vec<(String, String)>,
    /// Whether to install Laravel's configured `tracing` logger (ignoring `AlreadyInstalled`).
    pub init_logging: bool,
}

impl ServerOptions {
    /// Create default options targeting `data_dir`.
    #[must_use]
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            sqlite: None,
            auto_migrate: false,
            env_vars: Vec::new(),
            init_logging: true,
        }
    }
}

/// A running loopback Laravel HTTP server with graceful shutdown support.
pub struct EmbeddedServer {
    addr: SocketAddr,
    base_url: String,
    token: LaunchToken,
    paths: DesktopPaths,
    app: Application,
    _log_guard: Option<LogGuard>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<std::io::Result<()>>>,
}

impl std::fmt::Debug for EmbeddedServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmbeddedServer")
            .field("addr", &self.addr)
            .field("base_url", &self.base_url)
            .field("paths", &self.paths)
            .finish_non_exhaustive()
    }
}

impl EmbeddedServer {
    /// Bind `127.0.0.1:0`, prepare desktop storage & environment variables, build and boot
    /// Laravel, optionally run pending database migrations, and spawn the guarded Axum server.
    ///
    /// `build_app` receives the bound base URL, launch token, prepared [`DesktopPaths`], and
    /// returns the configured [`ApplicationBuilder`] (with any desktop DI bindings attached).
    pub async fn start<F>(options: ServerOptions, build_app: F) -> Result<Self>
    where
        F: FnOnce(&str, &LaunchToken, &DesktopPaths) -> ApplicationBuilder,
    {
        let paths = DesktopPaths::prepare(&options.data_dir, options.sqlite.as_deref())?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(TauriError::Server)?;
        let addr = listener.local_addr().map_err(TauriError::Server)?;
        let base_url = format!("http://127.0.0.1:{}", addr.port());
        let token = LaunchToken::generate()?;

        let mut env_overrides = Vec::new();

        // Provide a persistent APP_KEY when neither `.env`/process env nor caller overrides supply one.
        let env_has_key = laravel::config::Env::from_process()
            .get::<String>("APP_KEY")
            .is_some_and(|v| !v.trim().is_empty())
            || options
                .env_vars
                .iter()
                .any(|(k, v)| k == "APP_KEY" && !v.trim().is_empty());
        if !env_has_key {
            let key = paths.load_or_create_app_key()?;
            env_overrides.push(("APP_KEY".to_owned(), key));
        }

        if let Some(sqlite_url) = paths.sqlite_url() {
            env_overrides.push(("DB_CONNECTION".to_owned(), "sqlite".to_owned()));
            env_overrides.push(("DATABASE_URL".to_owned(), sqlite_url));
        }

        // Loopback transport is plain HTTP on 127.0.0.1, so cookies cannot require HTTPS.
        env_overrides.push(("SESSION_SECURE_COOKIE".to_owned(), "false".to_owned()));
        // Caller-specified env vars take precedence over desktop defaults...
        env_overrides.extend(options.env_vars);
        // ...except APP_URL, which must always match the freshly bound ephemeral port.
        env_overrides.push(("APP_URL".to_owned(), base_url.clone()));

        let builder = build_app(&base_url, &token, &paths).with_envs(env_overrides);
        let app = builder
            .try_create()
            .map_err(|err| TauriError::LaravelStartup(err.to_string()))?;

        let log_guard = if options.init_logging {
            match app.init_logging() {
                Ok(guard) => Some(guard),
                Err(LoggingError::AlreadyInstalled) => None,
                Err(err) => {
                    tracing::warn!(error = %err, "Failed to install Laravel logger in desktop mode");
                    None
                }
            }
        } else {
            None
        };

        app.boot()
            .await
            .map_err(|err| TauriError::LaravelBoot(format!("{err:#}")))?;

        if options.auto_migrate {
            let result = app.command("migrate --force").await;
            if result.exit_code() != 0 {
                let details = if !result.error_output().trim().is_empty() {
                    result.error_output().trim().to_owned()
                } else {
                    result.output().trim().to_owned()
                };
                return Err(TauriError::MigrationFailed {
                    exit_code: result.exit_code(),
                    details,
                });
            }
        }

        let router = app
            .clone()
            .into_router()
            .layer(DesktopGuardLayer::new(addr, token.clone()));

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
                .with_graceful_shutdown(async move {
                    let _ = shutdown_rx.await;
                })
                .await
        });

        Ok(Self {
            addr,
            base_url,
            token,
            paths,
            app,
            _log_guard: log_guard,
            shutdown_tx: Some(shutdown_tx),
            task: Some(task),
        })
    }

    /// Bound loopback socket address (`127.0.0.1:<port>`).
    #[must_use]
    pub const fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Ephemeral TCP port bound on `127.0.0.1`.
    #[must_use]
    pub const fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Base URL (`http://127.0.0.1:<port>`).
    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Per-launch secret token guarding the server.
    #[must_use]
    pub const fn token(&self) -> &LaunchToken {
        &self.token
    }

    /// Prepared OS app-data paths.
    #[must_use]
    pub const fn paths(&self) -> &DesktopPaths {
        &self.paths
    }

    /// Running Laravel [`Application`] handle.
    #[must_use]
    pub const fn app(&self) -> &Application {
        &self.app
    }

    /// Build the authenticated bootstrap URL for `target_path`.
    #[must_use]
    pub fn bootstrap_url(&self, target_path: &str) -> String {
        bootstrap_url(&self.base_url, &self.token, target_path)
    }

    /// Trigger graceful HTTP shutdown and wait up to `timeout` for in-flight requests to drain.
    pub async fn shutdown(&mut self, timeout: Duration) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = tokio::time::timeout(timeout, task).await;
        }
    }
}

impl Drop for EmbeddedServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}
