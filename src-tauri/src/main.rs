// No console window on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod config;
mod control;
mod input;
mod link;
mod media;
mod notify;
mod policy;
mod screen;
mod tailnet;
mod tray;
mod update;
mod web;
#[cfg(windows)]
mod win;

use config::Config;
use policy::Mode;
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::webview::{PermissionKind, PermissionResponse};
use tauri::{AppHandle, Manager, State, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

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
        {
            let mut inner = self.0.lock().unwrap();
            change(&mut inner.config);
            if let Err(error) = inner.config.save() {
                inner.error = format!("Réglages non enregistrés : {error}");
            }
        }
        tray::refresh();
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

/// The main window shows the welcome screens, then the web interface of the instance. The settings open
/// in a small window above it.
/// The web page cannot call the app; it can only ask to show the settings, by going to this address.
const SETTINGS_HOST: &str = "nest.pokko.invalid";
const SETTINGS: &str = "settings";

/// Runs in every page: tells the web interface it is inside Nest, and adds Ctrl+, for the settings.
/// The web view does not open new tabs (a link with target="_blank", window.open) and would leave the
/// interface for another site: those links go to the user's own browser instead.
const BRIDGE: &str = r#"
window.__POKKO_NEST__ = true;
window.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key === ",") { e.preventDefault(); location.href = "https://nest.pokko.invalid/settings"; }
});
(() => {
  const outside = (href) => { location.href = "https://nest.pokko.invalid/open?url=" + encodeURIComponent(href); };
  const address = (value) => { try { const url = new URL(String(value), location.href); return /^(https?|mailto):$/.test(url.protocol) ? url : null; } catch { return null; } };
  const follow = (e) => {
    if (e.defaultPrevented || (e.type === "click" && e.button !== 0) || (e.type === "auxclick" && e.button !== 1)) return;
    const link = e.target instanceof Element ? e.target.closest("a[href]") : null;
    if (!link || link.hasAttribute("download")) return;
    const url = address(link.href);
    // Our own addresses (the settings) are for the app, not for the browser.
    if (url?.host === "nest.pokko.invalid") { e.preventDefault(); location.href = url.href; return; }
    if (!url || (link.target !== "_blank" && e.type === "click" && !e.ctrlKey && !e.metaKey && url.origin === location.origin)) return;
    e.preventDefault();
    outside(url.href);
  };
  document.addEventListener("click", follow);
  document.addEventListener("auxclick", follow);
  const original = window.open;
  window.open = function (value, ...rest) {
    // An empty tab filled in later (tab.location.href = …): the address goes to the browser when it comes.
    if (!value || value === "about:blank") {
      const later = { href: "", assign: (u) => outside(u), replace: (u) => outside(u) };
      Object.defineProperty(later, "href", { set: (u) => outside(u), get: () => "" });
      return { closed: false, opener: null, close() { this.closed = true; }, focus() {}, location: later };
    }
    const url = address(value);
    if (!url) return original.call(window, value, ...rest);
    outside(url.href);
    return null;
  };
})();
"#;

/// Address of the app's own page, as the webview knows it.
struct Home(Url);

/// The microphone is for the user's own Open-Pokko, nothing else: the page asking must be on the very
/// same origin (scheme, host and port) as the instance this Nest is connected to.
fn may_listen(page: &Url, instance: &str) -> bool {
    let Ok(instance) = Url::parse(instance) else { return false };
    page.scheme() == instance.scheme()
        && page.host_str().is_some()
        && page.host_str() == instance.host_str()
        && page.port_or_known_default() == instance.port_or_known_default()
}

fn is_local(url: &Url) -> bool {
    url.scheme() == "tauri" || url.host_str() == Some("tauri.localhost")
}

/// Every command checks that it comes from the app's own page, never from a web page.
fn guard(window: &WebviewWindow) -> Result<(), String> {
    match window.url() {
        Ok(url) if is_local(&url) => Ok(()),
        _ => Err("Refusé.".into()),
    }
}

#[tauri::command]
fn state(window: WebviewWindow, shared: State<Shared>) -> Result<Value, String> {
    guard(&window)?;
    let inner = shared.0.lock().unwrap();
    let c = &inner.config;
    Ok(json!({
        "connected": !c.token.is_empty(), "url": c.url, "name": c.name, "mode": c.mode, "remote": c.remote, "paused": c.paused, "control": c.control, "web": c.web,
        "dialog": window.label() == SETTINGS, "opening": OPENING.load(std::sync::atomic::Ordering::Relaxed),
        "status": inner.status, "error": inner.error, "log": inner.log, "hostname": hostname(),
    }))
}

fn hostname() -> String {
    let name = if cfg!(windows) {
        std::env::var("COMPUTERNAME").ok()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("scutil").args(["--get", "ComputerName"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    } else {
        std::fs::read_to_string("/etc/hostname").ok()
    };
    name.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Pokko Nest".into())
}

/// A machine of the home network or of the user's Tailscale: http is fine there.
/// Tailscale encrypts everything between its machines, with names like `work` or `work.tail1234.ts.net`
/// and addresses in 100.64.0.0/10 and fd7a:115c:a1e0::/48.
fn private(host: &url::Host<&str>) -> bool {
    match host {
        url::Host::Domain(name) => {
            let name = name.to_ascii_lowercase();
            name == "localhost" || name.ends_with(".local") || name.ends_with(".ts.net") || !name.contains('.')
        }
        url::Host::Ipv4(ip) => ip.is_loopback() || ip.is_private() || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1])),
        url::Host::Ipv6(ip) => ip.is_loopback() || ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

/// `http://work:3000` → `http://work.tail1234.ts.net:3000` when Tailscale knows `work` (see `tailnet::full_name`).
fn full_tailnet_name(url: String) -> String {
    let Ok(mut parsed) = Url::parse(&url) else { return url };
    let Some(url::Host::Domain(host)) = parsed.host() else { return url };
    if host.contains('.') || host.eq_ignore_ascii_case("localhost") {
        return url;
    }
    match tailnet::full_name(host) {
        Some(full) if parsed.set_host(Some(&full)).is_ok() => parsed.as_str().trim_end_matches('/').to_string(),
        _ => url,
    }
}

fn normalize(url: &str) -> Result<String, String> {
    let url = url.trim().trim_end_matches('/');
    let url = if url.starts_with("http://") || url.starts_with("https://") {
        url.into()
    } else {
        // No scheme: http at home and on Tailscale, https everywhere else.
        let home = Url::parse(&format!("http://{url}")).ok().is_some_and(|u| u.host().is_some_and(|h| private(&h)));
        format!("{}://{url}", if home { "http" } else { "https" })
    };
    // A password must not travel in clear over the internet.
    let parsed = Url::parse(&url).map_err(|_| "Cette adresse n'est pas valide.".to_string())?;
    let Some(host) = parsed.host() else { return Err("Cette adresse n'est pas valide.".into()) };
    if parsed.scheme() == "http" && !private(&host) {
        return Err("Utilise une adresse en https:// : en http, ton mot de passe circulerait en clair.".into());
    }
    Ok(url)
}

/// Replaces the content of the window with the web interface, already logged in.
fn show_instance(window: &WebviewWindow, url: &str, code: &str) -> Result<(), String> {
    let address = Url::parse(&format!("{url}/api/nest/session?code={code}")).map_err(|_| "Adresse invalide.".to_string())?;
    window.navigate(address).map_err(|e| e.to_string())
}

// The commands below are `async` so that the network never freezes the window.

/// First step of the welcome screens.
#[tauri::command]
async fn check_instance(window: WebviewWindow, url: String) -> Result<String, String> {
    guard(&window)?;
    let url = full_tailnet_name(normalize(&url)?);
    match link::check(&url) {
        Ok(()) => Ok(url),
        // At home or on Tailscale, many instances only speak http: `https://work:3000` then fails, `http://` works.
        Err(error) => {
            let plain = url.replacen("https://", "http://", 1);
            if plain != url && normalize(&plain).is_ok() && link::check(&plain).is_ok() {
                Ok(plain)
            } else {
                Err(error)
            }
        }
    }
}

/// The machines of the user's Tailscale, suggested under the address.
#[tauri::command]
async fn tailnet_machines(window: WebviewWindow) -> Result<Vec<String>, String> {
    guard(&window)?;
    Ok(tailnet::machines())
}

#[tauri::command]
async fn connect(window: WebviewWindow, shared: State<'_, Shared>, url: String, email: String, password: String, name: String) -> Result<(), String> {
    guard(&window)?;
    let url = normalize(&url)?;
    let name = if name.trim().is_empty() { hostname() } else { name.trim().to_string() };
    let body = json!({ "email": email, "password": password, "name": name, "platform": std::env::consts::OS });
    let answer = link::post(&url, "/api/nest/pair", None, body, 20).map_err(|e| e.1)?;
    let token = answer["token"].as_str().ok_or("Réponse inattendue du serveur. Est-il à jour ?")?.to_string();
    shared.update(|c| {
        c.url = url;
        c.token = token;
        c.name = name;
        c.mode = Mode::Ask;
        c.remote = false;
        c.paused = false;
        c.control = false;
        c.web = false;
        c.restore.clear();
    });
    Ok(())
}

/// On its way to the web interface: our page shows the Pok waking up rather than the settings.
/// Stays on once the window navigates, since the web interface takes a moment to replace our page.
static OPENING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn open(window: &WebviewWindow, shared: &Shared) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    OPENING.store(true, Ordering::Relaxed);
    let config = shared.config();
    let opened = link::post(&config.url, "/api/nest/open", Some(&config.token), json!({}), 20)
        .map_err(|e| e.1)
        .and_then(|answer| show_instance(window, &config.url, answer["code"].as_str().unwrap_or("")));
    if opened.is_err() {
        OPENING.store(false, Ordering::Relaxed);
    }
    opened
}

#[tauri::command]
async fn open_instance(window: WebviewWindow, shared: State<'_, Shared>) -> Result<(), String> {
    guard(&window)?;
    open(&window, &shared)
}

#[tauri::command]
fn set(window: WebviewWindow, shared: State<Shared>, mode: Option<Mode>, remote: Option<bool>, paused: Option<bool>, web: Option<bool>) -> Result<(), String> {
    guard(&window)?;
    if web == Some(true) && cfg!(windows) {
        return Err("Le navigateur n'est pas encore disponible sous Windows.".into());
    }
    if web == Some(true) && web::find().is_none() {
        return Err("Aucun navigateur compatible : installe Chromium, Chrome, Brave ou Edge.".into());
    }
    shared.update(|c| {
        c.mode = mode.unwrap_or(c.mode);
        c.remote = remote.unwrap_or(c.remote);
        c.paused = paused.unwrap_or(c.paused);
        c.web = web.unwrap_or(c.web);
    });
    link::announce(&shared);
    if web == Some(false) {
        std::thread::spawn(web::shut);
    }
    Ok(())
}

/// The page tells the app its language, with its English words (none for French).
#[tauri::command]
fn language(window: WebviewWindow, words: std::collections::HashMap<String, String>) -> Result<(), String> {
    guard(&window)?;
    notify::set_words(words);
    Ok(())
}

/// Start with the computer, hidden near the clock: read with `on` missing, changed otherwise.
#[tauri::command]
fn autostart(window: WebviewWindow, on: Option<bool>) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    guard(&window)?;
    let launcher = window.app_handle().autolaunch();
    match on {
        Some(true) => launcher.enable(),
        Some(false) => launcher.disable(),
        None => Ok(()),
    }
    .map_err(|e| format!("Le lancement au démarrage n'a pas pu changer : {e}"))?;
    launcher.is_enabled().map_err(|e| e.to_string())
}

/// Shows the Poks' browser, so the user can sign in there.
#[tauri::command]
async fn open_browser(window: WebviewWindow, shared: State<'_, Shared>) -> Result<(), String> {
    guard(&window)?;
    if !shared.config().web {
        return Err("Active d'abord le navigateur.".into());
    }
    web::open_for_user(None)
}

/// Mouse and keyboard on or off. Turning it on makes the system ask for permission.
#[tauri::command]
async fn set_control(window: WebviewWindow, shared: State<'_, Shared>, on: bool) -> Result<(), String> {
    guard(&window)?;
    if !on {
        shared.update(|c| c.control = false);
        control::stop().await;
        link::announce(&shared);
        return Ok(());
    }
    let restore = control::start(&shared.config().restore).await?;
    shared.update(|c| {
        c.control = true;
        c.restore = restore;
    });
    link::announce(&shared);
    Ok(())
}

#[tauri::command]
async fn disconnect(window: WebviewWindow, shared: State<'_, Shared>) -> Result<(), String> {
    guard(&window)?;
    OPENING.store(false, std::sync::atomic::Ordering::Relaxed);
    let config = shared.config();
    let _ = link::post(&config.url, "/api/nest/leave", Some(&config.token), json!({}), 10);
    shared.update(|c| {
        c.token.clear();
        c.control = false;
        c.web = false;
        c.restore.clear();
    });
    web::shut();
    control::stop().await;
    shared.set_status("off", "");
    // Forget the web session too.
    let _ = window.clear_all_browsing_data();
    leave_settings(window.app_handle(), &shared);
    Ok(())
}

/// Closes the settings window. Once disconnected, the main window goes back to the welcome screens.
fn leave_settings(app: &AppHandle, shared: &Shared) {
    let Some(settings) = app.get_webview_window(SETTINGS) else { return };
    if shared.config().token.is_empty() {
        if let Some(main) = app.get_webview_window("main") {
            let _ = main.navigate(app.state::<Home>().0.clone());
        }
    }
    let _ = settings.close();
}

#[tauri::command]
async fn close_settings(window: WebviewWindow, shared: State<'_, Shared>) -> Result<(), String> {
    guard(&window)?;
    leave_settings(window.app_handle(), &shared);
    Ok(())
}

/// Opens the settings from an event of a window or of the menu. Those run on the main thread, inside
/// the web view's own callback on Windows: creating a window right there never finishes, and leaves
/// a white window that cannot be closed. From another thread, the window is made by the event loop.
pub fn open_settings(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let _ = show_settings(&app);
    });
}

/// The settings, in a window above the interface: the conversation stays where it is.
fn show_settings(app: &AppHandle) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(SETTINGS) {
        return window.set_focus();
    }
    let Some(main) = app.get_webview_window("main") else { return Ok(()) };
    WebviewWindowBuilder::new(app, SETTINGS, WebviewUrl::App("index.html".into()))
        .title("Pokko Nest")
        .inner_size(600.0, 740.0)
        .min_inner_size(380.0, 480.0)
        .center()
        .parent(&main)?
        // Only our own page belongs here.
        .on_navigation(is_local)
        .build()?;
    Ok(())
}

pub fn bring_to_front(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window("main") else { return };
        let _ = window.unminimize();
        let _ = window.show();
        // A window manager may only flash the taskbar for a plain focus request; passing briefly
        // "always on top" is what gets it raised.
        let _ = window.set_always_on_top(true);
        let _ = window.set_focus();
        let _ = window.set_always_on_top(false);
    });
}

/// The only way to stop Nest: the Poks lose their access.
pub fn quit(app: &AppHandle) {
    before_exit();
    app.exit(0);
}

/// Before stopping or restarting: the browser and the control of the computer end with Nest.
pub fn before_exit() {
    web::shut();
    tauri::async_runtime::block_on(control::stop());
}

/// Started with the computer: stay near the clock.
const HIDDEN: &str = "--hidden";

fn create_window(app: &AppHandle) -> tauri::Result<()> {
    let handle = app.clone();
    let shared = app.state::<Shared>().inner().clone();
    let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Pokko Nest")
        .inner_size(1200.0, 800.0)
        .min_inner_size(400.0, 600.0)
        .center()
        .visible(!std::env::args().any(|a| a == HIDDEN))
        .initialization_script(BRIDGE)
        // Lets files be dropped on the chat.
        .disable_drag_drop_handler()
        // Without an answer WebKitGTK refuses the microphone silently, and voice chat never starts.
        .on_permission_request(move |webview, kind| match kind {
            PermissionKind::Microphone => match webview.url() {
                Ok(page) if may_listen(&page, &shared.config().url) => PermissionResponse::Allow,
                _ => PermissionResponse::Deny,
            },
            _ => PermissionResponse::Default,
        })
        .on_navigation(move |url| {
            if url.host_str() != Some(SETTINGS_HOST) {
                return true;
            }
            // A link for the user's browser (see BRIDGE). Only web and mail addresses.
            if url.path() == "/open" {
                if let Some(target) = url.query_pairs().find(|(k, _)| k == "url").map(|(_, v)| v.into_owned()) {
                    if Url::parse(&target).is_ok_and(|t| ["http", "https", "mailto"].contains(&t.scheme())) {
                        let _ = actions::open_with_system(&target);
                    }
                }
                return false;
            }
            // « Hey Akali » : la page demande à revenir devant. Elle reste où elle est.
            if url.path() == "/front" {
                bring_to_front(&handle);
                return false;
            }
            open_settings(&handle);
            false
        })
        .build()?;
    let handle = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            if let Some(settings) = handle.get_webview_window(SETTINGS) {
                let _ = settings.close();
            }
            // Closing hides: the Poks keep their access. « Quit », near the clock, stops everything.
            api.prevent_close();
            if let Some(main) = handle.get_webview_window("main") {
                let _ = main.hide();
            }
        }
    });
    // The address of our page is only known once the window exists.
    let fallback = if cfg!(windows) { "http://tauri.localhost/index.html" } else { "tauri://localhost/index.html" };
    let home = window.url().ok().filter(is_local).unwrap_or_else(|| Url::parse(fallback).unwrap());
    app.manage(Home(home));
    Ok(())
}

fn main() {
    // Before anything else: it changes the environment the web view will inherit.
    media::use_system_gstreamer();
    media::allow_raising_the_window();
    let shared = Shared::default();
    shared.0.lock().unwrap().config = Config::load();
    let background = shared.clone();
    std::thread::spawn(move || link::listen(background));

    let app = tauri::Builder::default()
        // Started again: show the one already running.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| bring_to_front(app)))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::Builder::new().args([HIDDEN]).build())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .manage(shared)
        .invoke_handler(tauri::generate_handler![state, check_instance, tailnet_machines, connect, open_instance, set, set_control, open_browser, disconnect, close_settings, language, autostart])
        .setup(|app| {
            notify::start(app.handle());
            create_window(app.handle())?;
            // Some desktops have no place for it (GNOME without an extension): the window still works.
            if let Err(error) = tray::start(app.handle()) {
                eprintln!("No tray icon: {error}");
            }
            update::start(app.handle());
            // Already connected: go straight to the web interface.
            let window = app.get_webview_window("main").expect("the window was just created");
            let shared = app.state::<Shared>().inner().clone();
            if !shared.config().token.is_empty() {
                std::thread::spawn(move || {
                    // If the server is down, we simply stay on the settings page.
                    let _ = open(&window, &shared);
                });
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Pokko Nest could not start");
    app.run(|app, event| {
        // macOS: a click on the icon in the Dock shows the hidden window.
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen { .. } = event {
            bring_to_front(app);
        }
        let _ = (app, event);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn http_only_at_home_and_on_tailscale() {
        // No scheme: http where it stays private, https elsewhere.
        assert_eq!(normalize("localhost:3000/").unwrap(), "http://localhost:3000");
        assert_eq!(normalize("work:7531").unwrap(), "http://work:7531");
        assert_eq!(normalize("10.0.0.4:3000").unwrap(), "http://10.0.0.4:3000");
        assert_eq!(normalize("100.101.102.103:3000").unwrap(), "http://100.101.102.103:3000");
        assert_eq!(normalize("work.tail1234.ts.net:3000").unwrap(), "http://work.tail1234.ts.net:3000");
        assert_eq!(normalize("pokko.example.com").unwrap(), "https://pokko.example.com");
        // Written by hand, http is accepted only there.
        for ok in ["http://work:7531", "http://[fd7a:115c:a1e0::1]:3000", "http://WORK.tail1234.TS.NET", "https://work:7531"] {
            assert!(normalize(ok).is_ok(), "{ok}");
        }
        for clear in ["http://pokko.example.com", "http://100.128.0.1", "http://8.8.8.8:3000", "http://[2001:db8::1]"] {
            assert!(normalize(clear).is_err(), "{clear}");
        }
    }

    #[test]
    fn the_instance_may_use_the_microphone() {
        assert!(may_listen(&url("http://127.0.0.1:4040/#/agent/1"), "http://127.0.0.1:4040"));
        assert!(may_listen(&url("https://pokko.example.com/"), "https://pokko.example.com"));
        // Default ports are the same thing written differently.
        assert!(may_listen(&url("https://pokko.example.com:443/x"), "https://pokko.example.com"));
    }

    #[test]
    fn nothing_else_may() {
        let instance = "https://pokko.example.com";
        assert!(!may_listen(&url("https://evil.example.com/"), instance));
        assert!(!may_listen(&url("https://pokko.example.com.evil.net/"), instance));
        assert!(!may_listen(&url("http://pokko.example.com/"), instance)); // other scheme
        assert!(!may_listen(&url("https://pokko.example.com:8443/"), instance)); // other port
        assert!(!may_listen(&url("tauri://localhost/index.html"), instance)); // the app's own page
        assert!(!may_listen(&url("https://pokko.example.com/"), "")); // no instance set
        assert!(!may_listen(&url("https://pokko.example.com/"), "not a url"));
    }
}
