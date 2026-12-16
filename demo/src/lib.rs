//! DeskNotes — a local-first notes desktop & web application powered by Laravel for Rust + Tauri v2.
//!
//! Run the exact same application either as a standard web server (`cargo run -p desknotes-demo`)
//! or as a native desktop app (`cargo run -p desknotes-demo --bin desktop`).

use std::fs;

use laravel::Application;
use laravel::container::Inject;
use laravel::event::Event;
use laravel::foundation::ApplicationBuilder;
use laravel::http::{Redirect, Request};
use laravel::routing::Params;
use laravel::session::Session;
use laravel::view::{View, data, view};
use laravel_rust_tauri::events::{AppExiting, DesktopReady, MenuItemClicked, TrayIconClicked};
use laravel_rust_tauri::{Tauri, TauriServiceProvider};
use serde::Serialize;

laravel::db::migrations!(fn migrations = "database/migrations");

#[derive(Debug, Clone, Serialize)]
struct Note {
    id: i64,
    title: String,
    body: String,
    pinned: bool,
    preview: String,
}

#[laravel::input]
struct NoteForm {
    title: String,
    #[serde(default)]
    body: Option<String>,
}

/// Configure the shared Laravel for Rust application used in web mode, desktop mode, and tests.
pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(TauriServiceProvider);
        })
        .with_migrations(migrations())
        .with_views(|views, _| {
            views.namespace("desknotes", laravel::embed!("resources/views"));
        })
        .with_events(|events, _| {
            events.listen(|event: Event<DesktopReady>| async move {
                tracing::info!(
                    url = %event.url,
                    data_dir = %event.data_dir.display(),
                    "DeskNotes desktop shell ready"
                );
            });
            events.listen(|event: Event<MenuItemClicked>| async move {
                tracing::info!(id = %event.id, "DeskNotes menu item clicked");
            });
            events.listen(|event: Event<TrayIconClicked>| async move {
                tracing::info!(id = %event.id, button = ?event.button, "DeskNotes tray icon clicked");
            });
            events.listen(|_event: Event<AppExiting>| async move {
                tracing::info!("DeskNotes shutting down");
            });
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/", index);
                route.get("/notes/new", create_form);
                route.post("/notes", store_note);
                route.get("/notes/{id}", show_note);
                route.post("/notes/{id}", update_note);
                route.post("/notes/{id}/pin", toggle_pin);
                route.post("/notes/{id}/delete", delete_note);
                route.post("/notes/{id}/copy", copy_note);
                route.post("/notes/{id}/export", export_note);
                route.get("/settings", settings_page);
                route.post("/desktop/settings", open_settings_window);
                route.post("/desktop/open-data-dir", open_data_dir);
                route.post("/desktop/open-docs", open_docs);
            });
        })
}

async fn load_notes() -> laravel::Result<Vec<Note>> {
    let rows = laravel::db::query!("SELECT id, title, body, pinned FROM notes ORDER BY pinned DESC, id DESC")
        .select()
        .await?;

    let mut notes = Vec::with_capacity(rows.len());
    for row in rows {
        let id: i64 = row.try_get("id")?;
        let title: String = row.try_get("title")?;
        let body: String = row.try_get("body")?;
        let pinned: bool = row.try_get("pinned")?;
        let preview = body
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("Empty note")
            .trim()
            .to_owned();
        notes.push(Note {
            id,
            title,
            body,
            pinned,
            preview,
        });
    }
    Ok(notes)
}

async fn find_note(id: i64) -> laravel::Result<Option<Note>> {
    let row = laravel::db::query!("SELECT id, title, body, pinned FROM notes WHERE id = {id}")
        .select_one()
        .await?;

    let Some(row) = row else {
        return Ok(None);
    };
    let title: String = row.try_get("title")?;
    let body: String = row.try_get("body")?;
    let pinned: bool = row.try_get("pinned")?;
    let preview = body.lines().next().unwrap_or_default().trim().to_owned();
    Ok(Some(Note {
        id,
        title,
        body,
        pinned,
        preview,
    }))
}

async fn index(tauri: Inject<Tauri>, session: Session) -> laravel::Result<View> {
    let notes = load_notes().await?;
    let active_note = notes.first().cloned();
    let creating = false;
    let flash: Option<String> = session.get("flash");
    let csrf_token = laravel::session::csrf_token()?;
    let is_desktop = tauri.is_desktop();

    Ok(view(
        "desknotes::index",
        data! { notes, active_note, creating, flash, csrf_token, is_desktop },
    ))
}

async fn create_form(tauri: Inject<Tauri>, session: Session) -> laravel::Result<View> {
    let notes = load_notes().await?;
    let active_note: Option<Note> = None;
    let creating = true;
    let flash: Option<String> = session.get("flash");
    let csrf_token = laravel::session::csrf_token()?;
    let is_desktop = tauri.is_desktop();

    Ok(view(
        "desknotes::index",
        data! { notes, active_note, creating, flash, csrf_token, is_desktop },
    ))
}

async fn show_note(Params(id): Params<i64>, tauri: Inject<Tauri>, session: Session) -> laravel::Result<View> {
    let notes = load_notes().await?;
    let active_note = notes.iter().find(|n| n.id == id).cloned();
    let creating = false;
    let flash: Option<String> = session.get("flash");
    let csrf_token = laravel::session::csrf_token()?;
    let is_desktop = tauri.is_desktop();

    Ok(view(
        "desknotes::index",
        data! { notes, active_note, creating, flash, csrf_token, is_desktop },
    ))
}

async fn store_note(tauri: Inject<Tauri>, session: Session, request: Request) -> laravel::Result<Redirect> {
    let form: NoteForm = request.parse()?;
    let title = form.title;
    let body = form.body.unwrap_or_default();

    let inserted = laravel::db::query!("INSERT INTO notes (title, body, pinned) VALUES ({title}, {body}, 0)")
        .insert()
        .await?;

    let id = inserted.last_insert_id()?.unwrap_or(1);
    session.flash("flash", "Note created.");
    if tauri.is_desktop() {
        let count = load_notes().await?.len();
        let _ = tauri.set_tray_tooltip(format!("DeskNotes ({count} notes)"));
    }

    Ok(Redirect::to(format!("/notes/{id}")))
}

async fn update_note(Params(id): Params<i64>, session: Session, request: Request) -> laravel::Result<Redirect> {
    let form: NoteForm = request.parse()?;
    let title = form.title;
    let body = form.body.unwrap_or_default();

    laravel::db::query!("UPDATE notes SET title = {title}, body = {body} WHERE id = {id}")
        .update()
        .await?;

    session.flash("flash", "Saved.");
    Ok(Redirect::to(format!("/notes/{id}")))
}

async fn toggle_pin(Params(id): Params<i64>, session: Session) -> laravel::Result<Redirect> {
    laravel::db::query!("UPDATE notes SET pinned = NOT pinned WHERE id = {id}")
        .update()
        .await?;

    session.flash("flash", "Updated pin state.");
    Ok(Redirect::to(format!("/notes/{id}")))
}

async fn delete_note(Params(id): Params<i64>, tauri: Inject<Tauri>, session: Session) -> laravel::Result<Redirect> {
    if tauri.is_desktop() {
        let confirmed = tauri
            .dialog()
            .confirm("Delete Note", "Are you sure you want to permanently delete this note?")
            .await?;
        if !confirmed {
            session.flash("flash", "Deletion cancelled.");
            return Ok(Redirect::to(format!("/notes/{id}")));
        }
    }

    laravel::db::query!("DELETE FROM notes WHERE id = {id}")
        .delete()
        .await?;

    session.flash("flash", "Note deleted.");
    Ok(Redirect::to("/"))
}

async fn copy_note(Params(id): Params<i64>, tauri: Inject<Tauri>, session: Session) -> laravel::Result<Redirect> {
    if let Some(note) = find_note(id).await? {
        let markdown = format!("# {}\n\n{}\n", note.title, note.body);
        if tauri.is_desktop() {
            tauri.clipboard().write_text(markdown)?;
            tauri.notify("Copied to Clipboard", format!("Copied \"{}\"", note.title))?;
            session.flash("flash", "Copied note as Markdown to system clipboard.");
        }
    }
    Ok(Redirect::to(format!("/notes/{id}")))
}

async fn export_note(Params(id): Params<i64>, tauri: Inject<Tauri>, session: Session) -> laravel::Result<Redirect> {
    if let Some(note) = find_note(id).await?
        && tauri.is_desktop()
    {
        let suggested = format!("{}.md", note.title.to_lowercase().replace(' ', "-"));
        if let Some(path) = tauri
            .dialog()
            .file()
            .title("Export Note as Markdown")
            .file_name(suggested)
            .filter("Markdown", &["md", "txt"])
            .save_file()
            .await?
        {
            let markdown = format!("# {}\n\n{}\n", note.title, note.body);
            fs::write(&path, markdown)?;
            tauri.notify("Note Exported", format!("Saved to {}", path.display()))?;
            let _ = tauri.reveal_in_dir(&path);
            session.flash("flash", format!("Exported to {}", path.display()));
        } else {
            session.flash("flash", "Export cancelled.");
        }
    }
    Ok(Redirect::to(format!("/notes/{id}")))
}

async fn settings_page(tauri: Inject<Tauri>) -> laravel::Result<View> {
    let is_desktop = tauri.is_desktop();
    let app_url = laravel::config().app.url.clone();
    let data_dir = tauri
        .data_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "(web mode — using project directory)".to_owned());
    let note_count: i64 = laravel::db::query!("SELECT COUNT(*) FROM notes")
        .scalar::<i64>()
        .await?
        .unwrap_or(0);
    let csrf_token = laravel::session::csrf_token()?;

    Ok(view(
        "desknotes::settings",
        data! { is_desktop, app_url, data_dir, note_count, csrf_token },
    ))
}

async fn open_settings_window(tauri: Inject<Tauri>) -> laravel::Result<Redirect> {
    if tauri.is_desktop() {
        tauri
            .window("settings")
            .title("DeskNotes — Settings")
            .path("/settings")
            .size(560.0, 420.0)
            .min_size(460.0, 340.0)
            .open()?;
    }
    Ok(Redirect::to("/"))
}

async fn open_data_dir(tauri: Inject<Tauri>) -> laravel::Result<Redirect> {
    if tauri.is_desktop() {
        let dir = tauri.data_dir()?;
        tauri.open_path(dir)?;
    }
    Ok(Redirect::to("/settings"))
}

async fn open_docs(tauri: Inject<Tauri>) -> laravel::Result<Redirect> {
    if tauri.is_desktop() {
        tauri.open_url("https://laravel.com/rust/docs")?;
    }
    Ok(Redirect::to("/settings"))
}

#[cfg(test)]
mod tests {
    use laravel::testing::{MakesConsoleRequests as _, MakesHttpRequests as _};
    use laravel_rust_tauri::storage::sqlite_url_for_path;
    use laravel_rust_tauri::testing::{ApplicationBuilderExt as _, TauriFake};

    use super::configure;

    async fn test_app(fake: &TauriFake, db_dir: &std::path::Path) -> laravel::Application {
        let db_url = sqlite_url_for_path(&db_dir.join("test.sqlite"));
        let app = configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_env("DB_CONNECTION", "sqlite")
            .with_env("DATABASE_URL", db_url)
            .with_tauri_fake(fake)
            .create();
        app.boot().await.unwrap();
        app.command("migrate --force").await.assert_successful();
        app
    }

    #[tokio::test]
    async fn renders_seeded_notes_and_handles_native_export_copy_and_confirm() {
        let export_dir = tempfile::tempdir().unwrap();
        let export_path = export_dir.path().join("welcome.md");

        let fake = TauriFake::new().with_data_dir(export_dir.path());
        fake.script_save_file(Some(export_path.clone()));
        fake.script_confirm(false); // first delete attempt cancelled
        fake.script_confirm(true); // second delete attempt confirmed

        let app = test_app(&fake, export_dir.path()).await;

        // Home renders seeded welcome notes in desktop mode.
        app.get("/")
            .await
            .assert_ok()
            .assert_see("Welcome to DeskNotes")
            .assert_see("Tauri v2");

        // Copy note to system clipboard + OS notification.
        app.post("/notes/1/copy")
            .await
            .assert_redirect()
            .assert_header("location", "/notes/1");
        assert!(fake.clipboard().unwrap_or_default().contains("# Welcome to DeskNotes"));
        fake.assert_notified("Copied to Clipboard");

        // Export note via native Save dialog -> writes file, notifies, reveals in Finder/Explorer.
        app.post("/notes/1/export")
            .await
            .assert_redirect()
            .assert_header("location", "/notes/1");
        assert!(export_path.is_file());
        assert!(
            std::fs::read_to_string(&export_path)
                .unwrap()
                .contains("# Welcome to DeskNotes")
        );
        fake.assert_notified("Note Exported")
            .assert_revealed_in_dir(&export_path);

        // Open Settings secondary native window.
        app.post("/desktop/settings")
            .await
            .assert_redirect()
            .assert_header("location", "/");
        fake.assert_window_opened("settings");

        // Delete cancelled by native confirmation dialog keeps the note intact.
        app.post("/notes/1/delete")
            .await
            .assert_redirect()
            .assert_header("location", "/notes/1");
        app.get("/notes/1").await.assert_ok().assert_see("Welcome to DeskNotes");

        // Delete confirmed removes the note.
        app.post("/notes/1/delete")
            .await
            .assert_redirect()
            .assert_header("location", "/");
    }
}
