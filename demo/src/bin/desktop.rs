//! Run DeskNotes as a native macOS, Windows, or Linux desktop application using Tauri v2.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use laravel_rust_tauri::{Desktop, MenuItemSpec, MenuSpec, PredefinedKind, TraySpec};

fn main() {
    let menu = build_app_menu();
    let tray = TraySpec::new().tooltip("DeskNotes").menu(|menu| {
        menu.show_main_window("tray-show", "Show DeskNotes")
            .route("tray-new", "Quick Note", "/notes/new")
            .entry(MenuItemSpec::new("tray-settings", "Settings…").open_window(
                "settings",
                "DeskNotes — Settings",
                "/settings",
                560.0,
                420.0,
            ))
            .separator()
            .quit("tray-quit", "Quit DeskNotes")
    });

    Desktop::new(desknotes_demo::configure)
        .title("DeskNotes")
        .size(1120.0, 740.0)
        .min_size(760.0, 520.0)
        .sqlite("desknotes.sqlite")
        .auto_migrate(true)
        .hide_on_close(true)
        .menu(menu)
        .tray(tray)
        .run(tauri::generate_context!())
        .expect("failed to launch DeskNotes desktop app");
}

fn build_app_menu() -> MenuSpec {
    let mut menu = MenuSpec::new();

    #[cfg(target_os = "macos")]
    {
        menu = menu.submenu("DeskNotes", |sub| {
            sub.predefined(PredefinedKind::About)
                .separator()
                .entry(
                    MenuItemSpec::new("app-settings", "Settings…")
                        .accelerator("CmdOrCtrl+,")
                        .open_window("settings", "DeskNotes — Settings", "/settings", 560.0, 420.0),
                )
                .separator()
                .predefined(PredefinedKind::Hide)
                .predefined(PredefinedKind::HideOthers)
                .predefined(PredefinedKind::ShowAll)
                .separator()
                .predefined(PredefinedKind::Quit)
        });
    }

    menu.submenu("File", |sub| {
        let sub = sub
            .entry(
                MenuItemSpec::new("file-new", "New Note")
                    .accelerator("CmdOrCtrl+N")
                    .navigate("/notes/new"),
            )
            .separator()
            .predefined(PredefinedKind::CloseWindow);

        #[cfg(not(target_os = "macos"))]
        let sub = sub
            .entry(
                MenuItemSpec::new("file-settings", "Settings…")
                    .accelerator("CmdOrCtrl+,")
                    .open_window("settings", "DeskNotes — Settings", "/settings", 560.0, 420.0),
            )
            .separator()
            .predefined(PredefinedKind::Quit);

        sub
    })
    .submenu("Edit", |sub| {
        sub.predefined(PredefinedKind::Undo)
            .predefined(PredefinedKind::Redo)
            .separator()
            .predefined(PredefinedKind::Cut)
            .predefined(PredefinedKind::Copy)
            .predefined(PredefinedKind::Paste)
            .predefined(PredefinedKind::SelectAll)
    })
    .submenu("Window", |sub| {
        sub.predefined(PredefinedKind::Minimize)
            .predefined(PredefinedKind::Maximize)
            .predefined(PredefinedKind::Fullscreen)
    })
}
