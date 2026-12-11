// No console window on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod config;
mod link;
mod policy;

use config::Config;
use policy::Mode;
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::menu::{Menu, MenuItem, Submenu};
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};

#[derive(Clone, Serialize)]
pub struct Entry {
    at: u64,
    who: String,
    what: String,
    ok: bool,
}

#[derive(Default)]
struct Inner {
    config: Config,
    status: String,
    error: String,
    log: Vec<Entry>,
}

/// What the windows and the link thread share.
#[derive(Clone, Default)]
pub struct Shared(Arc<Mutex<Inner>>);

impl Shared {
    pub fn config(&self) -> Config {
        self.0.lock().unwrap().config.clone()
    }
    pub fn update(&self, change: impl FnOnce(&mut Config)) {
        let mut inner = self.0.lock().unwrap();
        change(&mut inner.config);
        if let Err(error) = inner.config.save() {
            inner.error = format!("Réglages non enregistrés : {error}");
        }
    }
    pub fn set_status(&self, status: &str, error: &str) {
        let mut inner = self.0.lock().unwrap();
        inner.status = status.into();
        // Keep the "removed" message while nothing replaces it.
        if !(status == "off" && error.is_empty()) {
            inner.error = error.into();
        }
    }
    pub fn log(&self, who: &str, what: &str, ok: bool) {
        let at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let mut inner = self.0.lock().unwrap();
        inner.log.insert(0, Entry { at, who: who.into(), what: what.chars().take(200).collect(), ok });
        inner.log.truncate(50);
    }
}

#[tauri::command]
fn state(shared: State<Shared>) -> Value {
    let inner = shared.0.lock().unwrap();
    let c = &inner.config;
    json!({
        "connected": !c.token.is_empty(), "url": c.url, "name": c.name, "mode": c.mode, "remote": c.remote, "paused": c.paused,
        "status": inner.status, "error": inner.error, "log": inner.log,
    })
}

fn hostname() -> String {
    std::fs::read_to_string("/etc/hostname").ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Mon ordi".into())
}

fn normalize(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    if url.starts_with("http://") || url.starts_with("https://") {
        url.into()
    } else if url.starts_with("localhost") || url.starts_with("127.") || url.starts_with("192.168.") {
        format!("http://{url}")
    } else {
        format!("https://{url}")
    }
}

/// Opens the web interface of the instance, already logged in.
fn show_instance(app: &AppHandle, url: &str, code: &str) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("instance") {
        let _ = window.show();
        return window.set_focus().map_err(|e| e.to_string());
    }
    let address = format!("{url}/api/nest/session?code={code}").parse().map_err(|_| "Adresse invalide.".to_string())?;
    let settings = MenuItem::with_id(app, "settings", "Réglages de Nest", true, Some("CmdOrCtrl+,")).map_err(|e| e.to_string())?;
    let menu = Submenu::with_items(app, "Nest", true, &[&settings]).and_then(|s| Menu::with_items(app, &[&s])).map_err(|e| e.to_string())?;
    WebviewWindowBuilder::new(app, "instance", WebviewUrl::External(address))
        .title("Open-Pokko")
        .inner_size(1280.0, 820.0)
        .menu(menu)
        .on_menu_event(|window, event| {
            if event.id() == "settings" {
                if let Some(nest) = window.app_handle().get_webview_window("nest") {
                    let _ = nest.show();
                    let _ = nest.set_focus();
                }
            }
        })
        // Lets files be dropped on the chat.
        .disable_drag_drop_handler()
        .build()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

// The commands below are `async` so that the network never freezes the window.

#[tauri::command]
async fn connect(app: AppHandle, shared: State<'_, Shared>, url: String, email: String, password: String, name: String) -> Result<(), String> {
    let url = normalize(&url);
    let name = if name.trim().is_empty() { hostname() } else { name.trim().to_string() };
    // A password must not travel in clear over the internet.
    let local = ["http://localhost", "http://127.", "http://192.168.", "http://10.", "http://[::1]"].iter().any(|p| url.starts_with(p)) || url.contains(".local");
    if url.starts_with("http://") && !local {
        return Err("Utilise une adresse en https:// : en http, ton mot de passe circulerait en clair.".into());
    }
    let body = json!({ "email": email, "password": password, "name": name, "platform": std::env::consts::OS });
    let answer = link::post(&url, "/api/nest/pair", None, body, 20).map_err(|e| e.1)?;
    let token = answer["token"].as_str().ok_or("Réponse inattendue du serveur. Est-il à jour ?")?.to_string();
    shared.update(|c| {
        c.url = url.clone();
        c.token = token;
        c.name = name;
        c.mode = Mode::Ask;
        c.remote = false;
        c.paused = false;
    });
    show_instance(&app, &url, answer["code"].as_str().unwrap_or(""))
}

#[tauri::command]
async fn open_instance(app: AppHandle, shared: State<'_, Shared>) -> Result<(), String> {
    let config = shared.config();
    if app.get_webview_window("instance").is_some() {
        return show_instance(&app, &config.url, "");
    }
    let answer = link::post(&config.url, "/api/nest/open", Some(&config.token), json!({}), 20).map_err(|e| e.1)?;
    show_instance(&app, &config.url, answer["code"].as_str().unwrap_or(""))
}

#[tauri::command]
fn set(shared: State<Shared>, mode: Option<Mode>, remote: Option<bool>, paused: Option<bool>) {
    shared.update(|c| {
        c.mode = mode.unwrap_or(c.mode);
        c.remote = remote.unwrap_or(c.remote);
        c.paused = paused.unwrap_or(c.paused);
    });
}

#[tauri::command]
async fn disconnect(app: AppHandle, shared: State<'_, Shared>) -> Result<(), String> {
    let config = shared.config();
    let _ = link::post(&config.url, "/api/nest/leave", Some(&config.token), json!({}), 10);
    shared.update(|c| c.token.clear());
    shared.set_status("off", "");
    if let Some(window) = app.get_webview_window("instance") {
        let _ = window.clear_all_browsing_data();
        let _ = window.destroy();
    }
    Ok(())
}

fn main() {
    let shared = Shared::default();
    shared.0.lock().unwrap().config = Config::load();
    let background = shared.clone();
    std::thread::spawn(move || link::listen(background));

    tauri::Builder::default()
        .manage(shared)
        .invoke_handler(tauri::generate_handler![state, connect, open_instance, set, disconnect])
        .setup(|app| {
            // Already connected: go straight to the web interface.
            let handle = app.handle().clone();
            let shared = app.state::<Shared>().inner().clone();
            if !shared.config().token.is_empty() {
                std::thread::spawn(move || {
                    let config = shared.config();
                    if let Ok(answer) = link::post(&config.url, "/api/nest/open", Some(&config.token), json!({}), 20) {
                        let code = answer["code"].as_str().unwrap_or("").to_string();
                        let target = handle.clone();
                        let _ = handle.run_on_main_thread(move || {
                            let _ = show_instance(&target, &config.url, &code);
                        });
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the settings only hides them while the main window is open.
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                if window.label() == "nest" && app.get_webview_window("instance").is_some() {
                    api.prevent_close();
                    let _ = window.hide();
                } else if window.label() == "instance" && app.get_webview_window("nest").is_some_and(|w| !w.is_visible().unwrap_or(false)) {
                    app.exit(0);
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("Pokko Nest could not start");
}
