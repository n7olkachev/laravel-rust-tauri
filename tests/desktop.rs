use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use laravel::Application;
use laravel::container::Inject;
use laravel::event::Event;
use laravel::http::{Json, Request, StatusCode};
use laravel::session::Session;
use laravel::testing::{MakesConsoleRequests as _, MakesHttpRequests as _};
use laravel_rust_tauri::events::{
    AppExiting, DeepLinkOpened, DesktopReady, MenuItemClicked, ShortcutTriggered, TrayClickButton, TrayIconClicked,
    WindowBlurred, WindowCloseRequested, WindowClosed, WindowFocused,
};
use laravel_rust_tauri::security::{BOOTSTRAP_PATH, SESSION_COOKIE, TOKEN_HEADER};
use laravel_rust_tauri::testing::{ApplicationBuilderExt as _, TauriFake};
use laravel_rust_tauri::{EmbeddedServer, ServerOptions, Tauri, TauriError, TauriServiceProvider};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

laravel::db::migrations!(fn migrations = "tests/migrations");

struct RawHttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl RawHttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn cookies(&self) -> Vec<(String, String)> {
        self.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
            .filter_map(|(_, v)| {
                let first = v.split(';').next()?.trim();
                let (name, val) = first.split_once('=')?;
                Some((name.trim().to_owned(), val.trim().to_owned()))
            })
            .collect()
    }
}

async fn raw_http(addr: SocketAddr, method: &str, path_and_query: &str, headers: &[(&str, &str)]) -> RawHttpResponse {
    let mut stream = TcpStream::connect(addr).await.expect("connect to embedded server");

    let has_host = headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host"));
    let mut req = format!("{method} {path_and_query} HTTP/1.1\r\n");
    if !has_host {
        req.push_str(&format!("Host: {}\r\n", addr));
    }
    req.push_str("Connection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");

    stream.write_all(req.as_bytes()).await.expect("write HTTP request");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read HTTP response");

    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").expect("valid HTTP response");
    let mut lines = head.lines();
    let status_line = lines.next().expect("status line");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse()
        .expect("numeric status");

    let parsed_headers = lines
        .filter_map(|line| {
            let (k, v) = line.split_once(':')?;
            Some((k.trim().to_owned(), v.trim().to_owned()))
        })
        .collect();

    RawHttpResponse {
        status,
        headers: parsed_headers,
        body: body.to_owned(),
    }
}

#[tokio::test]
async fn embedded_server_bootstrap_security_sessions_and_cookie_isolation() {
    let temp = tempfile::tempdir().unwrap();
    let mut options = ServerOptions::new(temp.path());
    options.init_logging = false;

    let mut server = EmbeddedServer::start(options, |_base_url, _token, _paths| {
        Application::configure()
            .replace_env(laravel::config::Env::default())
            .with_providers(|providers| {
                providers.add(TauriServiceProvider);
            })
            .with_routing(|routing, _| {
                routing.web(|route| {
                    route.get("/whoami", |request: Request| async move {
                        let raw_cookie = request.header("cookie").unwrap_or("").to_owned();
                        let raw_token_hdr = request.header(TOKEN_HEADER).unwrap_or("").to_owned();
                        Json(serde_json::json!({
                            "app_url": laravel::config().app.url,
                            "cookie_header": raw_cookie,
                            "token_header": raw_token_hdr,
                        }))
                    });
                    route.get("/session/set", |session: Session| async move {
                        session.put("greeting", "hello-from-desktop");
                        "saved"
                    });
                    route.get("/session/get", |session: Session| async move {
                        let value: String = session.get("greeting").unwrap_or_default();
                        value
                    });
                });
            })
    })
    .await
    .expect("embedded server starts");

    let addr = server.addr();
    let token = server.token().as_str().to_owned();

    // 1. Direct unauthenticated request is rejected.
    let unauthed = raw_http(addr, "GET", "/whoami", &[]).await;
    assert_eq!(unauthed.status, 403);

    // 2. Wrong bootstrap token is rejected.
    let bad_boot = raw_http(addr, "GET", &format!("{BOOTSTRAP_PATH}?token=nope&next=/whoami"), &[]).await;
    assert_eq!(bad_boot.status, 403);

    // 3. POST to bootstrap is rejected with 405.
    let post_boot = raw_http(addr, "POST", &format!("{BOOTSTRAP_PATH}?token={token}"), &[]).await;
    assert_eq!(post_boot.status, 405);

    // 4. Open-redirect payload in `next` is sanitized back to `/`.
    let evil_next = raw_http(
        addr,
        "GET",
        &format!("{BOOTSTRAP_PATH}?token={token}&next=https://evil.example/steal"),
        &[],
    )
    .await;
    assert_eq!(evil_next.status, 302);
    assert_eq!(evil_next.header("location"), Some("/"));

    // 5. Valid bootstrap exchanges token for an HttpOnly SameSite=Lax cookie and redirects.
    let boot = raw_http(
        addr,
        "GET",
        &format!("{BOOTSTRAP_PATH}?token={token}&next=%2Fwhoami"),
        &[],
    )
    .await;
    assert_eq!(boot.status, 302);
    assert_eq!(boot.header("location"), Some("/whoami"));
    let set_cookie = boot.header("set-cookie").expect("bootstrap sets session cookie");
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Lax"));
    let cookies = boot.cookies();
    let desktop_cookie = cookies
        .iter()
        .find(|(k, _)| k == SESSION_COOKIE)
        .map(|(_, v)| v.clone())
        .expect("desktop session cookie present");
    assert_eq!(desktop_cookie, token);

    // 6. Authenticated request succeeds, sees dynamic APP_URL, and never sees the internal desktop cookie.
    let cookie_header = format!("{SESSION_COOKIE}={desktop_cookie}");
    let ok = raw_http(addr, "GET", "/whoami", &[("Cookie", &cookie_header)]).await;
    assert_eq!(ok.status, 200);
    let body: serde_json::Value = serde_json::from_str(&ok.body).unwrap();
    assert_eq!(body["app_url"], server.base_url());
    assert_eq!(body["cookie_header"], "");

    // 7. Header-based token auth also succeeds and is stripped before reaching Laravel.
    let via_hdr = raw_http(addr, "GET", "/whoami", &[(TOKEN_HEADER, &token)]).await;
    assert_eq!(via_hdr.status, 200);
    let body: serde_json::Value = serde_json::from_str(&via_hdr.body).unwrap();
    assert_eq!(body["token_header"], "");

    // 8. Forged Host header (DNS rebinding) is rejected even with a valid token.
    let bad_host = raw_http(
        addr,
        "GET",
        "/whoami",
        &[("Host", "evil.example:9999"), (TOKEN_HEADER, &token)],
    )
    .await;
    assert_eq!(bad_host.status, 403);

    // 9. Cross-origin Origin header is rejected, while matching Origin succeeds.
    let bad_origin = raw_http(
        addr,
        "GET",
        "/whoami",
        &[("Origin", "https://attacker.example"), ("Cookie", &cookie_header)],
    )
    .await;
    assert_eq!(bad_origin.status, 403);

    let good_origin = raw_http(
        addr,
        "GET",
        "/whoami",
        &[("Origin", server.base_url()), ("Cookie", &cookie_header)],
    )
    .await;
    assert_eq!(good_origin.status, 200);

    // 10. Laravel's encrypted session cookies coexist cleanly alongside the desktop transport cookie.
    let set_sess = raw_http(addr, "GET", "/session/set", &[("Cookie", &cookie_header)]).await;
    assert_eq!(set_sess.status, 200);
    let session_cookies: Vec<String> = set_sess
        .cookies()
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    assert!(!session_cookies.is_empty(), "Laravel should issue a session cookie");

    let combined_cookies = format!("{cookie_header}; {}", session_cookies.join("; "));
    let get_sess = raw_http(addr, "GET", "/session/get", &[("Cookie", &combined_cookies)]).await;
    assert_eq!(get_sess.status, 200);
    assert_eq!(get_sess.body, "hello-from-desktop");

    server.shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn embedded_server_sqlite_in_spaced_directory_auto_migrates_and_reuses_app_key() {
    let temp = tempfile::tempdir().unwrap();
    // Deliberately includes a space, matching macOS `~/Library/Application Support/...`.
    let data_dir = temp.path().join("Application Support").join("com.example.desknotes");

    let start_server = |dir: PathBuf| async move {
        let mut options = ServerOptions::new(dir);
        options.sqlite = Some("desknotes.sqlite".to_owned());
        options.auto_migrate = true;
        options.init_logging = false;

        EmbeddedServer::start(options, |_base_url, _token, _paths| {
            Application::configure()
                .replace_env(laravel::config::Env::default())
                .with_migrations(migrations())
                .with_routing(|routing, _| {
                    routing.api(|route| {
                        route.post("/items", || async {
                            laravel::db::query!("INSERT INTO items (name) VALUES ('First Note')")
                                .insert()
                                .await?;
                            Ok::<_, laravel::Error>(StatusCode::CREATED)
                        });
                        route.get("/items/count", || async {
                            let count: i64 = laravel::db::query!("SELECT COUNT(*) FROM items")
                                .scalar::<i64>()
                                .await?
                                .unwrap_or(0);
                            Ok::<_, laravel::Error>(count.to_string())
                        });
                    });
                })
        })
        .await
    };

    // First launch: creates SQLite DB, runs migrations, persists APP_KEY, inserts a row.
    let mut first = start_server(data_dir.clone())
        .await
        .expect("first boot with SQLite + auto-migrate");
    let key_1 = first.app().config().app.key.clone().expect("APP_KEY generated");
    assert!(data_dir.join("desknotes.sqlite").exists());

    let create_res = raw_http(
        first.addr(),
        "POST",
        "/api/items",
        &[(TOKEN_HEADER, first.token().as_str())],
    )
    .await;
    assert_eq!(create_res.status, 201);
    first.shutdown(Duration::from_secs(2)).await;

    // Second launch: reuses the exact same APP_KEY and preserves persisted SQLite rows.
    let mut second = start_server(data_dir.clone())
        .await
        .expect("second boot reuses DB and key");
    let key_2 = second.app().config().app.key.clone().expect("APP_KEY reloaded");
    assert_eq!(key_1, key_2);

    let count_res = raw_http(
        second.addr(),
        "GET",
        "/api/items/count",
        &[(TOKEN_HEADER, second.token().as_str())],
    )
    .await;
    assert_eq!(count_res.status, 200);
    assert_eq!(count_res.body, "1");
    second.shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn provider_binds_detached_tauri_handle_for_web_mode() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(TauriServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.routes(|route| {
                route.get("/mode", |tauri: Inject<Tauri>| async move {
                    let err = tauri.notify("Hi", "Body").unwrap_err();
                    let is_not_running = matches!(err, TauriError::NotRunning { .. });
                    Json(serde_json::json!({
                        "is_desktop": tauri.is_desktop(),
                        "is_not_running": is_not_running,
                    }))
                });
            });
        })
        .create();

    app.get("/mode")
        .await
        .assert_ok()
        .assert_json_path("is_desktop", false)
        .assert_json_path("is_not_running", true);
}

#[tokio::test]
async fn tauri_fake_records_and_scripts_all_desktop_handlers_headlessly() {
    let fake = TauriFake::new()
        .with_base_url("http://127.0.0.1:43210")
        .with_data_dir("/tmp/desknotes-test");
    fake.script_confirm(true);
    fake.script_confirm(false);
    fake.script_save_file(Some(PathBuf::from("/tmp/exported.md")));
    fake.script_open_file(Some(PathBuf::from("/tmp/imported.md")));
    fake.script_open_files(Some(vec![PathBuf::from("/tmp/a.md"), PathBuf::from("/tmp/b.md")]));
    fake.script_open_folder(Some(PathBuf::from("/tmp/notes")));
    fake.script_clipboard("initial clipboard");

    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(TauriServiceProvider);
        })
        .with_tauri_fake(&fake)
        .with_routing(|routing, _| {
            routing.routes(|route| {
                route.post("/actions", |tauri: Inject<Tauri>| async move {
                    assert!(tauri.is_desktop());
                    assert!(tauri.is_fake());
                    assert_eq!(tauri.base_url().unwrap(), "http://127.0.0.1:43210");
                    assert_eq!(tauri.data_dir().unwrap(), PathBuf::from("/tmp/desknotes-test"));

                    tauri
                        .window("settings")
                        .title("Settings")
                        .path("/settings")
                        .size(640.0, 480.0)
                        .open()?;
                    tauri.main_window().navigate("/notes/7")?;
                    tauri.main_window().set_title("DeskNotes — Note #7")?;
                    tauri.main_window().focus()?;
                    tauri.window("settings").close()?;

                    let confirmed_first = tauri.dialog().confirm("Delete?", "Remove note?").await?;
                    let confirmed_second = tauri.dialog().confirm("Really?", "Sure?").await?;
                    tauri.dialog().message("Done", "All set").await?;

                    let saved = tauri
                        .dialog()
                        .file()
                        .title("Export")
                        .file_name("note.md")
                        .filter("Markdown", &["md"])
                        .save_file()
                        .await?;
                    let opened = tauri.dialog().file().pick_file().await?;
                    let opened_many = tauri.dialog().file().pick_files().await?;
                    let folder = tauri.dialog().file().pick_folder().await?;

                    let prev_clip = tauri.clipboard().read_text()?;
                    tauri.clipboard().write_text("copied note")?;

                    tauri.notify("Export complete", "Saved note.md")?;
                    tauri.open_url("https://laravel.com/rust")?;
                    tauri.open_path("/tmp/exported.md")?;
                    tauri.reveal_in_dir("/tmp/exported.md")?;
                    tauri.emit("notes:saved", serde_json::json!({ "id": 7 }))?;
                    tauri.set_tray_tooltip("DeskNotes (1 note)")?;
                    tauri.quit()?;

                    Ok::<_, laravel::Error>(Json(serde_json::json!({
                        "confirmed_first": confirmed_first,
                        "confirmed_second": confirmed_second,
                        "saved": saved,
                        "opened": opened,
                        "opened_many_len": opened_many.map(|v| v.len()),
                        "folder": folder,
                        "prev_clip": prev_clip,
                    })))
                });
            });
        })
        .create();

    app.post("/actions")
        .await
        .assert_ok()
        .assert_json_path("confirmed_first", true)
        .assert_json_path("confirmed_second", false)
        .assert_json_path("saved", "/tmp/exported.md")
        .assert_json_path("opened", "/tmp/imported.md")
        .assert_json_path("opened_many_len", 2)
        .assert_json_path("folder", "/tmp/notes")
        .assert_json_path("prev_clip", "initial clipboard");

    fake.assert_window_opened("settings")
        .assert_window_closed("settings")
        .assert_navigated("main", "/notes/7")
        .assert_notified("Export complete")
        .assert_notified_count(1)
        .assert_clipboard_equals("copied note")
        .assert_opened_url("https://laravel.com/rust")
        .assert_opened_path("/tmp/exported.md")
        .assert_revealed_in_dir("/tmp/exported.md")
        .assert_frontend_emitted("notes:saved")
        .assert_quit_requested();
}

#[tokio::test]
async fn native_desktop_events_dispatch_to_laravel_listeners() {
    let seen: Arc<Mutex<HashMap<&'static str, String>>> = Arc::new(Mutex::new(HashMap::new()));

    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_events({
            let seen = Arc::clone(&seen);
            move |events, _| {
                let s = Arc::clone(&seen);
                events.listen(move |e: Event<DesktopReady>| {
                    let s = Arc::clone(&s);
                    async move {
                        s.lock().unwrap().insert("ready", e.url.clone());
                    }
                });
                let s = Arc::clone(&seen);
                events.listen(move |e: Event<MenuItemClicked>| {
                    let s = Arc::clone(&s);
                    async move {
                        s.lock().unwrap().insert("menu", e.id.clone());
                    }
                });
                let s = Arc::clone(&seen);
                events.listen(move |e: Event<TrayIconClicked>| {
                    let s = Arc::clone(&s);
                    async move {
                        s.lock().unwrap().insert("tray", format!("{}:{:?}", e.id, e.button));
                    }
                });
                let s = Arc::clone(&seen);
                events.listen(move |e: Event<WindowFocused>| {
                    let s = Arc::clone(&s);
                    async move {
                        s.lock().unwrap().insert("focused", e.label.clone());
                    }
                });
                let s = Arc::clone(&seen);
                events.listen(move |e: Event<WindowBlurred>| {
                    let s = Arc::clone(&s);
                    async move {
                        s.lock().unwrap().insert("blurred", e.label.clone());
                    }
                });
                let s = Arc::clone(&seen);
                events.listen(move |e: Event<WindowCloseRequested>| {
                    let s = Arc::clone(&s);
                    async move {
                        s.lock()
                            .unwrap()
                            .insert("close_req", format!("{}:{}", e.label, e.hidden_instead));
                    }
                });
                let s = Arc::clone(&seen);
                events.listen(move |e: Event<WindowClosed>| {
                    let s = Arc::clone(&s);
                    async move {
                        s.lock().unwrap().insert("closed", e.label.clone());
                    }
                });
                let s = Arc::clone(&seen);
                events.listen(move |e: Event<DeepLinkOpened>| {
                    let s = Arc::clone(&s);
                    async move {
                        s.lock().unwrap().insert("deep_link", e.urls.join(","));
                    }
                });
                let s = Arc::clone(&seen);
                events.listen(move |e: Event<ShortcutTriggered>| {
                    let s = Arc::clone(&s);
                    async move {
                        s.lock().unwrap().insert("shortcut", e.shortcut.clone());
                    }
                });
                let s = Arc::clone(&seen);
                events.listen(move |_e: Event<AppExiting>| {
                    let s = Arc::clone(&s);
                    async move {
                        s.lock().unwrap().insert("exiting", "yes".to_owned());
                    }
                });
            }
        })
        .create();

    app.scope(async || {
        laravel::event::dispatch(DesktopReady {
            url: "http://127.0.0.1:50000".to_owned(),
            port: 50000,
            data_dir: PathBuf::from("/tmp/app"),
        })
        .await
        .unwrap();
        laravel::event::dispatch(MenuItemClicked {
            id: "export".to_owned(),
        })
        .await
        .unwrap();
        laravel::event::dispatch(TrayIconClicked {
            id: "main".to_owned(),
            button: TrayClickButton::Left,
        })
        .await
        .unwrap();
        laravel::event::dispatch(WindowFocused {
            label: "main".to_owned(),
        })
        .await
        .unwrap();
        laravel::event::dispatch(WindowBlurred {
            label: "main".to_owned(),
        })
        .await
        .unwrap();
        laravel::event::dispatch(WindowCloseRequested {
            label: "main".to_owned(),
            hidden_instead: true,
        })
        .await
        .unwrap();
        laravel::event::dispatch(WindowClosed {
            label: "settings".to_owned(),
        })
        .await
        .unwrap();
        laravel::event::dispatch(DeepLinkOpened {
            urls: vec!["desknotes://open/42".to_owned()],
        })
        .await
        .unwrap();
        laravel::event::dispatch(ShortcutTriggered {
            shortcut: "CmdOrCtrl+Shift+N".to_owned(),
        })
        .await
        .unwrap();
        laravel::event::dispatch(AppExiting).await.unwrap();
    })
    .await;

    let recorded = seen.lock().unwrap();
    assert_eq!(
        recorded.get("ready").map(String::as_str),
        Some("http://127.0.0.1:50000")
    );
    assert_eq!(recorded.get("menu").map(String::as_str), Some("export"));
    assert_eq!(recorded.get("tray").map(String::as_str), Some("main:Left"));
    assert_eq!(recorded.get("focused").map(String::as_str), Some("main"));
    assert_eq!(recorded.get("blurred").map(String::as_str), Some("main"));
    assert_eq!(recorded.get("close_req").map(String::as_str), Some("main:true"));
    assert_eq!(recorded.get("closed").map(String::as_str), Some("settings"));
    assert_eq!(
        recorded.get("deep_link").map(String::as_str),
        Some("desknotes://open/42")
    );
    assert_eq!(recorded.get("shortcut").map(String::as_str), Some("CmdOrCtrl+Shift+N"));
    assert_eq!(recorded.get("exiting").map(String::as_str), Some("yes"));
}

#[tokio::test]
async fn tauri_init_command_scaffolds_and_respects_force_flag() {
    let temp = tempfile::tempdir().unwrap();
    let app = Application::configure()
        .for_testing(temp.path())
        .with_providers(|providers| {
            providers.add(TauriServiceProvider);
        })
        .create();

    app.command("tauri:init --name DeskNotes --identifier com.acme.desknotes")
        .await
        .assert_successful();

    let conf_path = temp.path().join("tauri.conf.json");
    let caps_path = temp.path().join("capabilities/default.json");
    let build_path = temp.path().join("build.rs");
    let bin_path = temp.path().join("src/bin/desktop.rs");
    let icon_path = temp.path().join("icons/icon.png");
    let ico_path = temp.path().join("icons/icon.ico");

    assert!(conf_path.is_file());
    assert!(caps_path.is_file());
    assert!(build_path.is_file());
    assert!(bin_path.is_file());
    assert!(icon_path.is_file());
    assert!(ico_path.is_file());

    let conf: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&conf_path).unwrap()).unwrap();
    assert_eq!(conf["productName"], "DeskNotes");
    assert_eq!(conf["identifier"], "com.acme.desknotes");

    let icon_bytes = std::fs::read(&icon_path).unwrap();
    assert_eq!(&icon_bytes[..8], b"\x89PNG\r\n\x1a\n");

    // Without --force, existing files are left untouched.
    std::fs::write(&build_path, "// custom build.rs\n").unwrap();
    app.command("tauri:init --name DeskNotes --identifier com.acme.desknotes")
        .await
        .assert_successful();
    assert_eq!(std::fs::read_to_string(&build_path).unwrap(), "// custom build.rs\n");

    // With --force, files are regenerated.
    app.command("tauri:init --name DeskNotes --identifier com.acme.desknotes --force")
        .await
        .assert_successful();
    assert!(
        std::fs::read_to_string(&build_path)
            .unwrap()
            .contains("tauri_build::build()")
    );
}
