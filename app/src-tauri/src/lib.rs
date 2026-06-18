//! Tauri shell — a thin consumer of `lineup_core`. It owns the menu-bar tray,
//! the panel window, and two commands: fetch the queue, open a PR in the browser.

use lineup_core::auth::{device, Keychain, TokenSource};
use lineup_core::config::Config;
use lineup_core::poll::NotifyEvent;
use lineup_core::store::Store;
use lineup_core::view::Inbox;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{
    image::Image,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager,
};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_positioner::{Position, WindowExt};

/// The snapshot DB lives in the app-data dir so the diff survives restarts.
fn db_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("snapshot.sqlite3"))
}

/// Swaps the menu-bar icon between the plain glyph and the dotted variant. The
/// dot is the only signal that unacknowledged activity is waiting — kept as a
/// subtle indicator, never a count.
fn set_tray_dot(app: &AppHandle, active: bool) {
    let bytes: &[u8] = if active {
        include_bytes!("../icons/tray-active.png")
    } else {
        include_bytes!("../icons/tray.png")
    };
    if let (Some(tray), Ok(icon)) = (app.tray_by_id("main"), Image::from_bytes(bytes)) {
        let _ = tray.set_icon(Some(icon));
        // The active glyph carries a red dot, so it can't be a monochrome template.
        let _ = tray.set_icon_as_template(!active);
    }
}

/// Manual refresh (panel open / refresh button). Fetch off the UI thread — the
/// core uses a blocking HTTP client.
#[tauri::command]
async fn get_inbox(app: AppHandle) -> Result<Inbox, String> {
    let db = db_path(&app)?;
    let inbox = tauri::async_runtime::spawn_blocking(move || lineup_core::inbox::fetch(&db))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    set_tray_dot(&app, inbox.unseen_count > 0);
    Ok(inbox)
}

/// The user opened a PR from its row — acknowledge it, clearing its dot. Returns
/// the remaining unseen count so the frontend can update the header.
#[tauri::command]
async fn acknowledge(app: AppHandle, repo: String, number: u64) -> Result<usize, String> {
    let db = db_path(&app)?;
    let count =
        tauri::async_runtime::spawn_blocking(move || lineup_core::inbox::acknowledge(&db, &repo, number))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
    set_tray_dot(&app, count > 0);
    Ok(count)
}

/// Clear all — empties the unseen set and turns the dot off.
#[tauri::command]
async fn clear_unseen(app: AppHandle) -> Result<usize, String> {
    let db = db_path(&app)?;
    let count = tauri::async_runtime::spawn_blocking(move || lineup_core::inbox::clear_unseen(&db))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    set_tray_dot(&app, count > 0);
    Ok(count)
}

/// Background poller: notifications-as-change-detector decides when to escalate
/// to a search; new/changed PRs fire native notifications and the open panel
/// refreshes live. Sleeps the interval GitHub asks for between polls.
fn poll_loop(app: AppHandle) {
    loop {
        let interval = match db_path(&app).and_then(|db| {
            lineup_core::poll::poll(&db).map_err(|e| e.to_string())
        }) {
            Ok(outcome) => {
                set_tray_dot(&app, outcome.unseen_count > 0);
                if let Some(inbox) = &outcome.inbox {
                    let _ = app.emit("inbox-updated", inbox);
                }
                for event in &outcome.events {
                    notify(&app, event);
                }
                outcome.poll_interval_secs
            }
            Err(e) => {
                eprintln!("poll failed: {e}");
                lineup_core::github::notifications::MIN_POLL_INTERVAL_SECS
            }
        };
        std::thread::sleep(Duration::from_secs(interval));
    }
}

/// Fires a native macOS notification. Clicking it activates the app (the
/// notification plugin can't deep-link on macOS); the panel opens the PR.
fn notify(app: &AppHandle, event: &NotifyEvent) {
    let verb = if event.kind == "new" { "Needs you" } else { "Updated" };
    let _ = app
        .notification()
        .builder()
        .title(format!("{verb}: {} #{}", event.repo, event.number))
        .body(&event.title)
        .show();
}

#[tauri::command]
fn open_url(app: tauri::AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}

/// What the settings UI shows about the token — never the token itself.
#[derive(Serialize)]
struct AuthStatus {
    configured: bool,
    /// `"keychain"`, `"env"`, or `null` when no token resolves.
    source: Option<&'static str>,
    /// The GitHub login the token belongs to, when it verifies — lets the UI
    /// show "Signed in as X" and a sign-out affordance instead of the sign-in
    /// button. `null` if no token, or a token that no longer authenticates.
    login: Option<String>,
}

#[tauri::command]
async fn auth_status() -> AuthStatus {
    tauri::async_runtime::spawn_blocking(|| match lineup_core::auth::resolve_with_source() {
        Ok((token, source)) => AuthStatus {
            configured: true,
            source: Some(match source {
                TokenSource::Keychain => "keychain",
                TokenSource::Env => "env",
            }),
            login: device::verify(&lineup_core::github::client(), &token).ok(),
        },
        Err(_) => AuthStatus { configured: false, source: None, login: None },
    })
    .await
    .unwrap_or(AuthStatus { configured: false, source: None, login: None })
}

/// Verifies the token against GitHub before storing it, so a bad token fails at
/// save time (with the login it belongs to) instead of as a later failed fetch.
#[tauri::command]
async fn save_token(token: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let client = lineup_core::github::client();
        let login = device::verify(&client, &token).map_err(|e| e.to_string())?;
        Keychain::new()
            .and_then(|kc| kc.set(&token))
            .map_err(|e| e.to_string())?;
        Ok(login)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// What the sign-in view shows: the code the user types at GitHub and where.
/// The `device_code` (the polling credential) stays in the backend.
#[derive(Serialize, Clone)]
struct DeviceCodeView {
    user_code: String,
    verification_uri: String,
    expires_in: u64,
}

/// The result of the background poll, emitted once the user finishes (or the
/// code is denied/expires). The frontend listens and reloads on success.
#[derive(Serialize, Clone)]
struct DeviceLoginResult {
    ok: bool,
    login: Option<String>,
    error: Option<String>,
}

/// Starts device-flow sign-in: fetch a user code to display, then poll for the
/// token on a background thread. On success the token lands in the same keychain
/// entry the rest of the app reads, and `device-login` fires with the login.
#[tauri::command]
async fn start_device_login(app: AppHandle) -> Result<DeviceCodeView, String> {
    let code = tauri::async_runtime::spawn_blocking(|| {
        device::request_code(&lineup_core::github::client())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;

    let view = DeviceCodeView {
        user_code: code.user_code.clone(),
        verification_uri: code.verification_uri.clone(),
        expires_in: code.expires_in,
    };

    std::thread::spawn(move || {
        let client = lineup_core::github::client();
        let result = device::poll_for_token(&client, &code, std::thread::sleep)
            .and_then(|token| {
                Keychain::new().and_then(|kc| kc.set(&token))?;
                device::verify(&client, &token)
            });
        let payload = match result {
            Ok(login) => DeviceLoginResult { ok: true, login: Some(login), error: None },
            Err(e) => DeviceLoginResult { ok: false, login: None, error: Some(e.to_string()) },
        };
        let _ = app.emit("device-login", payload);
    });

    Ok(view)
}

/// Reads the persisted settings (scope, poll override, muted categories) from
/// the same DB the diff snapshot lives in.
#[tauri::command]
fn get_config(app: AppHandle) -> Result<Config, String> {
    let store = Store::open(&db_path(&app)?).map_err(|e| e.to_string())?;
    lineup_core::config::load(&store).map_err(|e| e.to_string())
}

/// Persists settings. Takes effect on the next fetch/poll — scope feeds the
/// search, the interval override slows the poll loop, muted categories silence
/// notifications.
#[tauri::command]
fn save_config(app: AppHandle, config: Config) -> Result<(), String> {
    let store = Store::open(&db_path(&app)?).map_err(|e| e.to_string())?;
    lineup_core::config::save(&store, &config).map_err(|e| e.to_string())
}

#[tauri::command]
fn clear_token() -> Result<(), String> {
    Keychain::new()
        .and_then(|kc| kc.clear())
        .map_err(|e| e.to_string())
}

/// When the panel auto-hides on focus loss, the same click that stole focus may
/// be a tray-icon click. We record the hide so `toggle_panel` can tell that
/// click apart from a fresh "open me" and not bounce the panel back open.
#[derive(Default)]
struct PanelState {
    last_auto_hide: Mutex<Option<Instant>>,
}

const AUTO_HIDE_DEBOUNCE: Duration = Duration::from_millis(250);

fn toggle_panel(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if window.is_visible().unwrap_or(false) {
        let _ = window.hide();
        return;
    }
    if let Some(state) = app.try_state::<PanelState>() {
        let mut last = state.last_auto_hide.lock().unwrap();
        if last.is_some_and(|t| t.elapsed() < AUTO_HIDE_DEBOUNCE) {
            *last = None;
            return;
        }
    }
    let _ = window.move_window(Position::TrayCenter);
    let _ = window.show();
    let _ = window.set_focus();
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_positioner::init())
        .plugin(tauri_plugin_notification::init())
        .invoke_handler(tauri::generate_handler![
            get_inbox,
            acknowledge,
            clear_unseen,
            open_url,
            auth_status,
            save_token,
            clear_token,
            start_device_login,
            get_config,
            save_config
        ])
        .manage(PanelState::default())
        .setup(|app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let handle = app.handle().clone();
            std::thread::spawn(move || poll_loop(handle));

            if let Some(window) = app.get_webview_window("main") {
                let app_handle = app.handle().clone();
                window.on_window_event(move |event| {
                    if let tauri::WindowEvent::Focused(false) = event {
                        let Some(window) = app_handle.get_webview_window("main") else {
                            return;
                        };
                        if !window.is_visible().unwrap_or(false) {
                            return;
                        }
                        if let Some(state) = app_handle.try_state::<PanelState>() {
                            *state.last_auto_hide.lock().unwrap() = Some(Instant::now());
                        }
                        let _ = window.hide();
                    }
                });
            }

            let quit = MenuItem::with_id(app, "quit", "Quit Lineup", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&quit])?;
            let icon = Image::from_bytes(include_bytes!("../icons/tray.png"))?;

            TrayIconBuilder::with_id("main")
                .icon(icon)
                .icon_as_template(true)
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| {
                    if event.id.as_ref() == "quit" {
                        app.exit(0);
                    }
                })
                .on_tray_icon_event(|tray, event| {
                    tauri_plugin_positioner::on_tray_event(tray.app_handle(), &event);
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        toggle_panel(tray.app_handle());
                    }
                })
                .build(app)?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error building Lineup")
        .run(|_app, event| {
            // Keep running with no windows (menu-bar app); don't exit on window close.
            if let tauri::RunEvent::ExitRequested { api, .. } = event {
                api.prevent_exit();
            }
        });
}
