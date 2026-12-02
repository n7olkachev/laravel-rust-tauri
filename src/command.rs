//! `laravel tauri:init` console command for scaffolding Tauri v2 desktop files into an existing
//! Laravel for Rust application.

use std::fs;
use std::path::Path;

use laravel::ErrorContext as _;
use laravel::console::{Console, clap};

/// Minimal valid 64×64 RGBA PNG icon scaffolded into `icons/icon.png`.
pub const STARTER_ICON_PNG: &[u8] = include_bytes!("assets/starter-icon.png");

/// Minimal valid 64×64 ICO icon scaffolded into `icons/icon.ico` (required by `tauri-build` on Windows).
pub const STARTER_ICON_ICO: &[u8] = include_bytes!("assets/starter-icon.ico");

/// Scaffold Tauri v2 desktop configuration, build script, icon, and `src/bin/desktop.rs`.
#[derive(clap::Parser)]
#[command(name = "tauri:init")]
pub struct TauriInit {
    /// Application product name shown in the OS window bar and bundle (defaults to `APP_NAME`).
    #[arg(long)]
    pub name: Option<String>,

    /// Reverse-DNS bundle identifier (for example `com.acme.notes`).
    #[arg(long)]
    pub identifier: Option<String>,

    /// Overwrite existing scaffolded files.
    #[arg(long)]
    pub force: bool,
}

#[laravel::console::command]
impl TauriInit {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let base_path = laravel::config().app.base_path.clone();
        let product_name = self.name.unwrap_or_else(|| laravel::config().app.name.clone());
        let slug = slugify(&product_name);
        let identifier = self.identifier.unwrap_or_else(|| format!("com.example.{slug}"));

        let files: Vec<(&str, Vec<u8>)> = vec![
            (
                "tauri.conf.json",
                tauri_conf_json(&product_name, &identifier).into_bytes(),
            ),
            ("capabilities/default.json", capabilities_default_json().into_bytes()),
            ("build.rs", build_rs().into_bytes()),
            ("src/bin/desktop.rs", desktop_bin_rs(&product_name, &slug).into_bytes()),
            ("icons/icon.png", STARTER_ICON_PNG.to_vec()),
            ("icons/icon.ico", STARTER_ICON_ICO.to_vec()),
        ];

        let mut written = 0usize;
        let mut skipped = 0usize;

        for (relative, contents) in files {
            let target = base_path.join(relative);
            if target.exists() && !self.force {
                console.warn(format!("Skipped existing `{relative}` (pass `--force` to overwrite)."));
                skipped += 1;
                continue;
            }
            write_file(&target, &contents).with_context(|| format!("failed to write `{relative}`"))?;
            console.success(format!("Created `{relative}`."));
            written += 1;
        }

        console.line("");
        console.info(format!(
            "Scaffolded {written} file(s){}.",
            if skipped > 0 {
                format!(", skipped {skipped}")
            } else {
                String::new()
            }
        ));
        console.line("Add these dependencies to your `Cargo.toml` if not already present:");
        console.line("");
        console.line("  [dependencies]");
        console.line("  laravel-rust-tauri = \"0.1\"");
        console.line("  tauri = \"2\"");
        console.line("");
        console.line("  [build-dependencies]");
        console.line("  tauri-build = \"2\"");
        console.line("");
        console.line("Then launch your native desktop app with:");
        console.line("  cargo run --bin desktop");

        Ok(())
    }
}

fn write_file(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, contents)
}

fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "laravel-app".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn tauri_conf_json(product_name: &str, identifier: &str) -> String {
    let payload = serde_json::json!({
        "$schema": "https://schema.tauri.app/config/2",
        "productName": product_name,
        "version": "0.1.0",
        "identifier": identifier,
        "build": {},
        "app": {
            "windows": [],
            "security": {
                "csp": null
            }
        },
        "bundle": {
            "active": true,
            "targets": "all",
            "icon": ["icons/icon.png", "icons/icon.ico"]
        }
    });
    serde_json::to_string_pretty(&payload).expect("static JSON template serializes") + "\n"
}

fn capabilities_default_json() -> String {
    let payload = serde_json::json!({
        "$schema": "https://schema.tauri.app/config/2",
        "identifier": "default",
        "description": "Default desktop capabilities for Laravel for Rust",
        "windows": ["*"],
        "permissions": [
            "core:default"
        ]
    });
    serde_json::to_string_pretty(&payload).expect("static JSON template serializes") + "\n"
}

fn build_rs() -> String {
    r#"fn main() {
    println!("cargo::rerun-if-changed=database/migrations");
    tauri_build::build();
}
"#
    .to_owned()
}

fn desktop_bin_rs(product_name: &str, slug: &str) -> String {
    let product_lit = serde_json::to_string(product_name).expect("string literal");
    let sqlite_lit = serde_json::to_string(&format!("{slug}.sqlite")).expect("string literal");
    format!(
        r#"#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use laravel_rust_tauri::{{Desktop, TraySpec}};

fn main() {{
    Desktop::new(app::configure)
        .title({product_lit})
        .size(1180.0, 780.0)
        .min_size(800.0, 560.0)
        .sqlite({sqlite_lit})
        .auto_migrate(true)
        .default_menu()
        .tray(
            TraySpec::new()
                .tooltip({product_lit})
                .menu(|menu| {{
                    menu.show_main_window("show", "Show Window")
                        .separator()
                        .quit("quit", "Quit")
                }}),
        )
        .run(tauri::generate_context!())
        .expect("failed to launch desktop application");
}}
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugifies_product_names() {
        assert_eq!(slugify("Desk Notes Pro!"), "desk-notes-pro");
        assert_eq!(slugify("   "), "laravel-app");
    }

    #[test]
    fn generated_json_is_valid() {
        let conf: serde_json::Value =
            serde_json::from_str(&tauri_conf_json("DeskNotes", "com.acme.desknotes")).unwrap();
        assert_eq!(conf["productName"], "DeskNotes");
        assert_eq!(conf["identifier"], "com.acme.desknotes");

        let caps: serde_json::Value = serde_json::from_str(&capabilities_default_json()).unwrap();
        assert_eq!(caps["identifier"], "default");
    }
}
