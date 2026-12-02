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

    tx.query("INSERT INTO notes (title, body, pinned) VALUES (?, ?, ?)")
        .bind("Welcome to DeskNotes")
        .bind(
            "This native desktop app is powered by Laravel for Rust + Tauri v2.\n\n\
             • Single compiled Rust binary — zero Electron, zero bundled PHP or Node runtime\n\
             • Local SQLite database inside your OS app-data folder with automatic migrations\n\
             • Native Save File dialog, OS notifications, system clipboard, menu bar, tray icon, and multi-window support\n\
             • Exact same routes, CSRF protection, encrypted sessions, and SQLite queries as web mode\n\n\
             Try the native toolbar actions above — Export .md opens a native OS Save dialog, Copy Markdown writes directly to your system clipboard, and Settings opens a second native window.",
        )
        .bind(true)
        .insert()
        .await?;

    tx.query("INSERT INTO notes (title, body, pinned) VALUES (?, ?, ?)")
        .bind("Security & Loopback Isolation")
        .bind(
            "Every desktop launch binds an ephemeral 127.0.0.1:0 port protected by DesktopGuardLayer:\n\n\
             1. 256-bit OS-CSPRNG LaunchToken verified in constant time\n\
             2. /__tauri/bootstrap sets an HttpOnly; SameSite=Lax cookie and redirects safely\n\
             3. Strict Host and Origin header validation blocks DNS rebinding and browser CSRF\n\
             4. Transport credentials are stripped before Laravel's router and EncryptCookies",
        )
        .bind(true)
        .insert()
        .await?;

    tx.query("INSERT INTO notes (title, body, pinned) VALUES (?, ?, ?)")
        .bind("Keyboard Shortcuts & Tray")
        .bind(
            "• Press Cmd/Ctrl+N from the File menu to create a new note\n\
             • Press Cmd/Ctrl+, to open the secondary Settings window\n\
             • Closing the main window hides it to the system tray (click the tray or dock icon to restore)\n\
             • All menu, tray, and window events dispatch straight onto Laravel's event bus",
        )
        .bind(false)
        .insert()
        .await?;

    Ok(())
}
