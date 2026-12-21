// No console window on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod config;
mod control;
mod input;
mod launcher;
mod link;
mod media;
mod notify;
mod policy;
mod screen;
mod tailnet;
mod tray;
mod trial;
mod undo;
mod update;
mod web;
#[cfg(windows)]
mod win;

use config::{Config, Place};
use policy::Mode;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::webview::{PageLoadEvent, PermissionKind, PermissionResponse};
use tauri::{AppHandle, Manager, State, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

#[derive(Clone, Serialize)]
pub struct Entry {
    at: u64,
    place: String,
    who: String,
    what: String,
    ok: bool,
    /// The number to undo it, when something was kept aside.
    undo: Option<u64>,
}

#[derive(Default)]
struct Inner {
    config: Config,
    /// For each instance: online, offline or off, and why.
    status: HashMap<u64, (String, String)>,
    /// The instances a thread already follows.
    followed: HashSet<u64>,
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
            // Said while it lasts: once saving works again, the error goes.
            inner.error = match inner.config.save() {
                Ok(()) => String::new(),
                Err(error) => format!("Réglages non enregistrés : {error}"),
            };
        }
        tray::refresh();
        link::listen(self);
    }
    /// `place` as it was when the server was asked: a late answer for an old address or an old token, or
    /// for an instance that left, says nothing about the one here now.
    pub fn set_status(&self, place: &Place, status: &str, error: &str) {
        let mut inner = self.0.lock().unwrap();
        if inner.config.place(place.id).is_some_and(|p| p.url == place.url && (p.token == place.token || p.token.is_empty())) {
            inner.status.insert(place.id, (status.into(), error.into()));
        }
    }
    /// The connected instances nobody follows yet, without what was said of them before. The caller must
    /// follow them.
    pub fn to_start(&self) -> Vec<u64> {
        let mut inner = self.0.lock().unwrap();
        let ids: Vec<u64> = inner.config.places.iter().filter(|p| !p.token.is_empty() && !inner.followed.contains(&p.id)).map(|p| p.id).collect();
        inner.followed.extend(&ids);
        inner.status.retain(|id, _| !ids.contains(id));
        ids
    }
    /// The instance as it is now, and whether all is paused. `None`: disconnected, stop following it.
    pub fn still_follows(&self, id: u64) -> Option<(Place, bool)> {
        let mut inner = self.0.lock().unwrap();
        let place = inner.config.place(id).filter(|p| !p.token.is_empty()).cloned();
        if place.is_none() {
            inner.followed.remove(&id);
        }
        place.map(|p| (p, inner.config.paused))
    }
    /// May instance `id` have something run here now?
    pub fn allows(&self, id: u64) -> bool {
        let inner = self.0.lock().unwrap();
        !inner.config.paused && inner.config.place(id).is_some_and(|p| !p.token.is_empty() && !p.paused)
    }
    pub fn log(&self, place: &str, who: &str, what: &str, ok: bool, undo: Option<u64>) {
        let at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let mut inner = self.0.lock().unwrap();
        inner.log.insert(0, Entry { at, place: place.into(), who: who.into(), what: what.chars().take(200).collect(), ok, undo });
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
/// same origin (scheme, host and port) as an instance this Nest is connected to.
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
    let places: Vec<Value> = c.places.iter().map(|p| {
        let (status, error) = inner.status.get(&p.id).cloned().unwrap_or_default();
        // The token stays here.
        json!({ "id": p.id, "url": p.url, "host": p.host(), "connected": !p.token.is_empty(), "name": p.name, "mode": p.mode, "remote": p.remote, "control": p.control, "web": p.web, "paused": p.paused, "status": status, "error": error })
    }).collect();
    Ok(json!({
        "connected": c.connected(), "places": places, "active": c.shown().map(|p| p.id), "paused": c.paused,
        "dialog": window.label() == SETTINGS, "opening": OPENING.load(std::sync::atomic::Ordering::Relaxed),
        "error": inner.error, "log": inner.log, "hostname": hostname(),
        "net": !c.no_net, "tries": trial::ready(), "undo": undo::list(),
    }))
}

/// Asked once: on macOS it starts a program, and the settings ask for it every second.
fn hostname() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(read_hostname)
}

fn read_hostname() -> String {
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
    let scheme = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let url = if scheme.starts_with("http://") || scheme.starts_with("https://") {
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
    // Copied from the address bar: Open-Pokko is always at the root, whatever page was open.
    Ok(parsed.origin().ascii_serialization())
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
    find_instance(&url)
}

/// The full address of the Open-Pokko the user means, once it answered.
fn find_instance(url: &str) -> Result<String, String> {
    first(candidates(full_tailnet_name(normalize(url)?)), Duration::from_secs(2), link::check)
}

/// Tries them all at once, and gives the most likely one that answers. Once one did, those before it in
/// the list only have `grace` left: a machine that drops calls (a firewall) must not hold the answer for
/// the 15 seconds a call may take.
fn first(urls: Vec<String>, grace: Duration, check: fn(&str) -> Result<(), String>) -> Result<String, String> {
    let (send, answers) = std::sync::mpsc::channel();
    let mut results = vec![None; urls.len()];
    for (n, url) in urls.into_iter().enumerate() {
        let send = send.clone();
        std::thread::spawn(move || send.send((n, check(&url).map(|()| url))));
    }
    drop(send);
    let mut end: Option<Instant> = None;
    loop {
        // Everything before it failed: nothing better can come.
        let settled = results.iter().take_while(|r| matches!(r, Some(Err(_)))).count();
        if settled == results.len() || matches!(results[settled], Some(Ok(_))) {
            break;
        }
        let answer = match end {
            None => answers.recv().ok(),
            Some(end) => answers.recv_timeout(end.saturating_duration_since(Instant::now())).ok(),
        };
        let Some((n, result)) = answer else { break };
        if result.is_ok() && end.is_none() {
            end = Some(Instant::now() + grace);
        }
        results[n] = Some(result);
    }
    let mut failed = None;
    for result in results.into_iter().flatten() {
        match result {
            Ok(url) => return Ok(url),
            Err(error) => failed = failed.or(Some(error)),
        }
    }
    Err(failed.unwrap_or_else(|| "Adresse invalide.".into()))
}

/// Where Open-Pokko may be, the most likely first. What was written always comes first when it names a
/// port. On a private network people write just the machine: Open-Pokko is then behind Tailscale's
/// https, which has no port, or on its usual port.
fn candidates(url: String) -> Vec<String> {
    let Ok(parsed) = Url::parse(&url) else { return vec![url] };
    let Some(host) = parsed.host().filter(private) else { return vec![url] };
    let plain = |scheme: &str, port: Option<u16>| format!("{scheme}://{host}{}", port.map_or(String::new(), |p| format!(":{p}")));
    let tailnet = matches!(&host, url::Host::Domain(name) if name.ends_with(".ts.net"));
    let mut all = match parsed.port() {
        Some(port) => {
            let other = if parsed.scheme() == "https" { "http" } else { "https" };
            vec![url.clone(), plain(other, Some(port))]
        }
        None if tailnet => vec![plain("https", None), plain("http", Some(3000)), plain("http", None)],
        None => vec![url.clone(), plain("http", Some(3000)), plain("http", None), plain("https", None)],
    };
    if tailnet {
        all.push(plain("https", None));
    }
    let mut seen = HashSet::new();
    all.retain(|u| seen.insert(u.clone()));
    all
}

/// The machines of the user's Tailscale, suggested under the address.
#[tauri::command]
async fn tailnet_machines(window: WebviewWindow) -> Result<Vec<String>, String> {
    guard(&window)?;
    Ok(tailnet::machines())
}

/// Signs in to an instance, a first one or one more, and returns its id.
#[tauri::command]
async fn connect(window: WebviewWindow, shared: State<'_, Shared>, url: String, email: String, password: String, name: String) -> Result<u64, String> {
    guard(&window)?;
    let url = normalize(&url)?;
    let name = if name.trim().is_empty() { hostname().to_string() } else { name.trim().to_string() };
    let body = json!({ "email": email, "password": password, "name": name, "platform": std::env::consts::OS });
    let answer = link::post(&url, "/api/nest/pair", None, body, 20).map_err(|e| e.1)?;
    let token = answer["token"].as_str().ok_or("Réponse inattendue du serveur. Est-il à jour ?")?.to_string();
    let (mut id, mut old) = (0, String::new());
    shared.update(|c| (id, old) = c.join(url.clone(), token, name));
    // Signed in again at the same address: this computer must not be there twice.
    if !old.is_empty() {
        let _ = link::post(&url, "/api/nest/leave", Some(&old), json!({}), 10);
    }
    give_back(&shared).await;
    // Added from the settings: the interface behind them changes right away.
    if window.label() == SETTINGS {
        let (app, shared) = (window.app_handle().clone(), shared.inner().clone());
        std::thread::spawn(move || {
            let _ = open(&app, &shared, id);
        });
    }
    Ok(id)
}

/// The browser and the control are shared: they stop once no instance may use them.
async fn give_back(shared: &Shared) {
    let config = shared.config();
    if !config.places.iter().any(|p| p.web) {
        let _ = tauri::async_runtime::spawn_blocking(web::shut).await;
    }
    if !config.places.iter().any(|p| p.control) {
        control::stop().await;
    }
}

/// On its way to the web interface: our page shows the Pok waking up rather than the settings.
/// Stays on once the window navigates, since the web interface takes a moment to replace our page.
static OPENING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Shows an instance in the main window. If its server does not answer, the window stays as it is.
pub fn open(app: &AppHandle, shared: &Shared, id: u64) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    let window = app.get_webview_window("main").ok_or("Adresse invalide.")?;
    let place = shared.config().place(id).cloned().ok_or("Adresse invalide.")?;
    OPENING.store(true, Ordering::Relaxed);
    let opened = link::post(&place.url, "/api/nest/open", Some(&place.token), json!({}), 20).map_err(|e| e.1).and_then(|answer| {
        shared.update(|c| c.active = id);
        show_instance(&window, &place.url, answer["code"].as_str().unwrap_or(""))
    });
    if opened.is_err() {
        OPENING.store(false, Ordering::Relaxed);
    }
    opened
}

#[tauri::command]
async fn open_instance(window: WebviewWindow, shared: State<'_, Shared>, id: u64) -> Result<(), String> {
    guard(&window)?;
    open(window.app_handle(), &shared, id)?;
    if window.label() == SETTINGS {
        let _ = window.close();
    }
    Ok(())
}

/// The server moved: same account, same permissions, new address. Only if it knows this computer.
#[tauri::command]
async fn move_instance(window: WebviewWindow, shared: State<'_, Shared>, id: u64, url: String) -> Result<(), String> {
    guard(&window)?;
    let url = find_instance(&url)?;
    let config = shared.config();
    let mut place = config.place(id).cloned().ok_or("Adresse invalide.")?;
    if place.url == url {
        return Ok(());
    }
    if config.places.iter().any(|p| p.url == url) {
        return Err("Cet Open-Pokko est déjà dans ta liste.".into());
    }
    place.url = url.clone();
    link::knows(&place, config.paused).map_err(|(status, message)| match status {
        401 => "Cet Open-Pokko ne connaît pas cet ordinateur. Ajoute-le plutôt à ta liste.".to_string(),
        _ => message,
    })?;
    shared.update(|c| {
        if let Some(p) = c.place_mut(id) {
            p.url = url;
        }
    });
    shared.set_status(&place, "online", "");
    if shared.config().shown().is_some_and(|p| p.id == id) {
        let (app, shared) = (window.app_handle().clone(), shared.inner().clone());
        std::thread::spawn(move || {
            let _ = open(&app, &shared, id);
        });
    }
    Ok(())
}

/// Pauses or resumes all of them.
#[tauri::command]
fn pause(window: WebviewWindow, shared: State<Shared>, on: bool) -> Result<(), String> {
    guard(&window)?;
    shared.update(|c| c.paused = on);
    link::announce(&shared);
    Ok(())
}

/// What the Poks of one instance may do here.
#[tauri::command]
async fn set(window: WebviewWindow, shared: State<'_, Shared>, id: u64, mode: Option<Mode>, remote: Option<bool>, web: Option<bool>, paused: Option<bool>) -> Result<(), String> {
    guard(&window)?;
    if web == Some(true) && cfg!(windows) {
        return Err("Le navigateur n'est pas encore disponible sous Windows.".into());
    }
    if web == Some(true) && web::find().is_none() {
        return Err("Aucun navigateur compatible : installe Chromium, Chrome, Brave ou Edge.".into());
    }
    shared.update(|c| {
        let Some(p) = c.place_mut(id) else { return };
        p.mode = mode.unwrap_or(p.mode);
        p.remote = remote.unwrap_or(p.remote);
        p.web = web.unwrap_or(p.web);
        p.paused = paused.unwrap_or(p.paused);
    });
    link::announce(&shared);
    if web == Some(false) {
        give_back(&shared).await;
    }
    Ok(())
}

/// Tries commands on a copy first, and keeps aside what they change. Turning it off forgets what was kept.
#[tauri::command]
async fn set_net(window: WebviewWindow, shared: State<'_, Shared>, on: bool) -> Result<(), String> {
    guard(&window)?;
    shared.update(|c| c.no_net = !on);
    if !on {
        undo::forget();
    }
    Ok(())
}

/// Puts back what an action changed.
#[tauri::command]
async fn undo_one(window: WebviewWindow, shared: State<'_, Shared>, id: u64) -> Result<String, String> {
    guard(&window)?;
    let host = undo::list().iter().find(|e| e["id"] == id).and_then(|e| e["place"].as_str().map(str::to_string)).unwrap_or_default();
    let done = undo::undo(id, None);
    shared.log(&host, "Toi", "Défaire", done.is_ok(), None);
    let done = done?;
    // What was left alone is said, the rest shows in the list.
    let left: Vec<&str> = done["left"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    Ok(left.join(", "))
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
    if !shared.config().places.iter().any(|p| p.web) {
        return Err("Active d'abord le navigateur.".into());
    }
    web::open_for_user(None)
}

/// Mouse and keyboard on or off. Turning it on makes the system ask for permission.
#[tauri::command]
async fn set_control(window: WebviewWindow, shared: State<'_, Shared>, id: u64, on: bool) -> Result<(), String> {
    guard(&window)?;
    let restore = if on { Some(control::start(&shared.config().restore).await?) } else { None };
    shared.update(|c| {
        if let Some(p) = c.place_mut(id) {
            p.control = on;
        }
        if let Some(restore) = restore {
            c.restore = restore;
        }
    });
    if !on {
        give_back(&shared).await;
    }
    link::announce(&shared);
    Ok(())
}

/// Leaves one instance. The others stay connected; without any, back to the welcome screens.
#[tauri::command]
async fn disconnect(window: WebviewWindow, shared: State<'_, Shared>, id: u64) -> Result<(), String> {
    guard(&window)?;
    let app = window.app_handle();
    let before = shared.config();
    let Some(place) = before.place(id).cloned() else { return Ok(()) };
    let shown = before.shown().is_some_and(|p| p.id == id);
    if !place.token.is_empty() {
        let _ = link::post(&place.url, "/api/nest/leave", Some(&place.token), json!({}), 10);
    }
    shared.update(|c| {
        c.leave(id);
        if !c.places.iter().any(|p| p.control) {
            c.restore.clear();
        }
    });
    shared.0.lock().unwrap().status.remove(&id);
    give_back(&shared).await;
    let after = shared.config();
    if !after.connected() {
        OPENING.store(false, std::sync::atomic::Ordering::Relaxed);
        // Forget the web session too.
        let _ = window.clear_all_browsing_data();
        leave_settings(app, &shared);
        return Ok(());
    }
    // Only this one's session. Cookies ignore the port: kept if another instance has the same host.
    let host = |url: &str| Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string));
    if !after.places.iter().any(|p| host(&p.url) == host(&place.url)) {
        if let Ok(url) = Url::parse(&place.url) {
            for cookie in window.cookies_for_url(url).unwrap_or_default() {
                let _ = window.delete_cookie(cookie);
            }
        }
    }
    if shown {
        // Its interface must not stay in the window.
        let next = after.shown().map_or(0, |p| p.id);
        if open(app, &shared, next).is_err() {
            go_home(app);
        }
    }
    Ok(())
}

/// The main window goes back to our own page: the welcome screens, or the settings.
fn go_home(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.navigate(app.state::<Home>().0.clone());
    }
}

/// Closes the settings window. Once disconnected, the main window goes back to the welcome screens.
fn leave_settings(app: &AppHandle, shared: &Shared) {
    let Some(settings) = app.get_webview_window(SETTINGS) else { return };
    if !shared.config().connected() {
        go_home(app);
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
        let Some(window) = launcher::window(&handle).or_else(|| handle.get_webview_window("main")) else { return };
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
    actions::stop_all();
    web::end();
    give_control_back();
}

/// On a thread of its own: after an update this runs inside the async runtime, which cannot wait for
/// itself (a panic, and Nest is gone instead of restarting).
fn give_control_back() {
    let _ = std::thread::spawn(|| tauri::async_runtime::block_on(control::stop())).join();
}

/// Started with the computer: stay near the clock.
const HIDDEN: &str = "--hidden";

/// Hidden until the launcher is done, or until it is asked for near the clock.
fn create_window(app: &AppHandle) -> tauri::Result<()> {
    let handle = app.clone();
    let shared = app.state::<Shared>().inner().clone();
    let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Pokko Nest")
        .inner_size(1200.0, 800.0)
        .min_inner_size(400.0, 600.0)
        .center()
        .visible(false)
        // Not a white flash before the first page.
        .background_color(launcher::BACKGROUND)
        .on_page_load(|_, page| {
            if page.event() == PageLoadEvent::Finished && !is_local(page.url()) {
                launcher::loaded();
            }
        })
        .initialization_script(BRIDGE)
        // Lets files be dropped on the chat.
        .disable_drag_drop_handler()
        // Without an answer WebKitGTK refuses the microphone silently, and voice chat never starts.
        .on_permission_request(move |webview, kind| match kind {
            PermissionKind::Microphone => match webview.url() {
                Ok(page) if shared.config().places.iter().any(|p| !p.token.is_empty() && may_listen(&page, &p.url)) => PermissionResponse::Allow,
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
    #[cfg(target_os = "linux")]
    media::never_wait_for_the_desktop(&window);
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

    let app = tauri::Builder::default()
        // Started again: show the one already running.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| bring_to_front(app)))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::Builder::new().args([HIDDEN]).build())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .manage(shared)
        .invoke_handler(tauri::generate_handler![state, check_instance, tailnet_machines, connect, open_instance, move_instance, pause, set, set_control, open_browser, disconnect, close_settings, language, autostart, set_net, undo_one, launcher::launching, launcher::skip_update])
        // Only from here on is this the one Nest running: a second launch stops before, and must not
        // take a job nor tidy the folders of the first one.
        .setup(|app| {
            let hidden = std::env::args().any(|a| a == HIDDEN);
            if !hidden {
                launcher::show(app.handle());
            }
            link::listen(app.state::<Shared>().inner());
            std::thread::spawn(|| {
                trial::tidy();
                // Known before the first card: asking bubblewrap takes a moment.
                trial::available();
                loop {
                    undo::prune();
                    std::thread::sleep(std::time::Duration::from_secs(3600));
                }
            });
            notify::start(app.handle());
            create_window(app.handle())?;
            // Some desktops have no place for it (GNOME without an extension): the window still works.
            if let Err(error) = tray::start(app.handle()) {
                eprintln!("No tray icon: {error}");
            }
            // Already connected: go straight to the web interface.
            let shared = app.state::<Shared>().inner().clone();
            let mut opened = None;
            if let Some(place) = shared.config().shown().filter(|p| !p.token.is_empty()).cloned() {
                let (tell, told) = std::sync::mpsc::channel();
                opened = Some(told);
                let shared = shared.clone();
                let app = app.handle().clone();
                std::thread::spawn(move || {
                    // If the server is down, we simply stay on the settings page. Started with the
                    // computer, the network often comes a little later: try again while nobody looks.
                    let mut wait = 2;
                    loop {
                        let done = open(&app, &shared, place.id).is_ok();
                        let _ = tell.send(done);
                        if done {
                            return;
                        }
                        std::thread::sleep(Duration::from_secs(wait));
                        wait = (wait * 2).min(30);
                        let Some(main) = app.get_webview_window("main") else { return };
                        let ours = main.url().is_ok_and(|u| is_local(&u));
                        let connected = shared.config().place(place.id).is_some_and(|p| !p.token.is_empty());
                        if main.is_visible().unwrap_or(true) || !ours || !connected {
                            return;
                        }
                    }
                });
            }
            if hidden {
                update::start(app.handle(), false);
            } else {
                launcher::run(app.handle(), &shared, opened);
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
pub(crate) mod tests {
    use super::*;

    /// For the tests that change the environment of the whole program.
    pub static ENV: Mutex<()> = Mutex::new(());

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn the_control_is_given_back_from_an_update_too() {
        // The update is installed inside the async runtime, then Nest restarts.
        tauri::async_runtime::block_on(async { give_control_back() });
    }

    #[test]
    fn a_saving_error_goes_once_saving_works() {
        let dir = std::env::temp_dir().join(format!("pokko-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A file where the folder of the settings should be: nothing can be saved.
        std::fs::write(dir.join("blocked"), "").unwrap();
        let _env = ENV.lock().unwrap_or_else(|p| p.into_inner());
        let shared = Shared::default();
        let error = || shared.0.lock().unwrap().error.clone();
        std::env::set_var("POKKO_NEST_CONFIG", dir.join("blocked"));
        shared.update(|c| c.paused = true);
        assert!(error().contains("non enregistrés"));
        std::env::set_var("POKKO_NEST_CONFIG", dir.join("fine"));
        shared.update(|c| c.paused = false);
        assert_eq!(error(), "");
        std::env::remove_var("POKKO_NEST_CONFIG");
        std::fs::remove_dir_all(&dir).unwrap();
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
        // Copied from the address bar, on any page.
        for copied in ["http://localhost:3000/#/agent/12", "localhost:3000/?x=1", "HTTP://localhost:3000/login", "Http://LocalHost:3000/"] {
            assert_eq!(normalize(copied).unwrap(), "http://localhost:3000", "{copied}");
        }
        assert_eq!(normalize("https://pokko.example.com/#/settings").unwrap(), "https://pokko.example.com");
        for clear in ["http://pokko.example.com", "http://100.128.0.1", "http://8.8.8.8:3000", "http://[2001:db8::1]"] {
            assert!(normalize(clear).is_err(), "{clear}");
        }
    }

    #[test]
    fn open_pokko_is_found_from_the_name_of_its_machine() {
        let tries = |url: &str| candidates(normalize(url).unwrap());
        // Behind Tailscale's https, whatever port was guessed.
        assert_eq!(tries("pokko.tail1234.ts.net")[0], "https://pokko.tail1234.ts.net");
        assert_eq!(tries("pokko.tail1234.ts.net:7531"), ["http://pokko.tail1234.ts.net:7531", "https://pokko.tail1234.ts.net:7531", "https://pokko.tail1234.ts.net"]);
        assert!(tries("192.168.1.5").contains(&"http://192.168.1.5:3000".to_string()));
        assert!(tries("https://work:7531").contains(&"http://work:7531".to_string()));
        // Never anything else than what was written on the internet.
        assert_eq!(tries("pokko.example.com"), ["https://pokko.example.com"]);
        assert_eq!(tries("https://pokko.example.com:8443"), ["https://pokko.example.com:8443"]);
    }

    #[test]
    fn a_machine_that_drops_calls_does_not_hold_the_answer() {
        let check = |url: &str| {
            let (wait, good) = url.split_once(' ').unwrap();
            std::thread::sleep(Duration::from_millis(wait.parse().unwrap()));
            if good == "yes" { Ok(()) } else { Err(url.to_string()) }
        };
        let of = |urls: &[&str]| {
            let start = Instant::now();
            let found = first(urls.iter().map(|u| u.to_string()).collect(), Duration::from_millis(200), check);
            (found, start.elapsed().as_millis())
        };
        // The preferred one is a little slower: still chosen.
        assert_eq!(of(&["100 yes", "0 yes"]).0.unwrap(), "100 yes");
        // It never answers: the other one is given after the grace, not after the whole wait.
        let (found, took) = of(&["2000 no", "0 yes"]);
        assert!(found.unwrap() == "0 yes" && (190..1500).contains(&took), "{took} ms");
        // Refused at once: no wait at all. Nobody: the first reason.
        assert!(of(&["0 no", "10 yes", "2000 yes"]).1 < 190);
        assert_eq!(of(&["50 no", "0 no"]).0.unwrap_err(), "50 no");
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
