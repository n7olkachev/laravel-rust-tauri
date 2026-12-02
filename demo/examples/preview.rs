//! Headless preview server used by `tools/tauri-art/make.sh` to capture README screenshots of
//! DeskNotes with its desktop UI enabled.

use std::net::Ipv4Addr;

use laravel::testing::MakesConsoleRequests as _;
use laravel_rust_tauri::testing::{ApplicationBuilderExt as _, TauriFake};

#[tokio::main]
async fn main() {
    let port: u16 = std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(19847);

    let fake = TauriFake::new()
        .with_base_url("http://127.0.0.1:54812")
        .with_data_dir("~/Library/Application Support/com.laravelrust.desknotes");

    let app = desknotes_demo::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("APP_URL", "http://127.0.0.1:54812")
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", "sqlite::memory:")
        .with_tauri_fake(&fake)
        .create();

    app.boot().await.expect("boot desknotes preview");
    app.command("migrate --force").await.assert_successful();

    println!("READY http://127.0.0.1:{port}");
    app.serve((Ipv4Addr::LOCALHOST, port))
        .await
        .expect("serve desknotes preview");
}
