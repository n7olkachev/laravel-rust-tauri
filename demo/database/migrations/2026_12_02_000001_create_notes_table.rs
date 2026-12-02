use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("notes", |table| {
            table.id();
            table.string("title");
            table.text("body");
            table.boolean("pinned").default(false);
            table.timestamps();
        })
        .await?;

    tx.query(
        "INSERT INTO notes (title, body, pinned) VALUES (?, ?, ?)",
    )
    .bind("Welcome to DeskNotes")
    .bind(
        "This native desktop app is powered by Laravel for Rust + Tauri v2.\n\n\
         - Single compiled Rust binary (no Electron, no bundled PHP or Node runtime)\n\
         - Local SQLite database inside your OS app-data folder with auto-migrations\n\
         - Native Save File dialog, OS notifications, clipboard, menu bar, tray icon, and multi-window support\n\n\
         Try the native actions in the toolbar above, or run the exact same app in a browser via `cargo run -p desknotes-demo`.",
    )
    .bind(true)
    .insert()
    .await?;

    tx.query(
        "INSERT INTO notes (title, body, pinned) VALUES (?, ?, ?)",
    )
    .bind("Keyboard Shortcuts & Tray")
    .bind(
        "- Press Cmd/Ctrl+N from the File menu to create a new note\n\
         - Press Cmd/Ctrl+, to open the Settings window\n\
         - Closing the main window hides it to the system tray (click the tray or dock icon to restore)",
    )
    .bind(false)
    .insert()
    .await?;

    Ok(())
}
