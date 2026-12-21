//! A browser window your Poks drive, in front of you. It is the Chrome (or Chromium, Brave, Edge)
//! already installed, with its own empty profile: none of your accounts or passwords are in it.
//!
//! A Pok doesn't need to see it: it gets the text of the page and a numbered list of what can be
//! clicked. We talk to the browser through a private pipe, so no port is ever opened.

use serde::Deserialize;
use serde_json::{json, Value};
use crate::policy::resolve;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::Url;

const PAGE: &str = include_str!("page.js");
const BUBBLE: &str = include_str!("bubble.js");
const RECORDER: &str = include_str!("recorder.js");

#[derive(Debug)]
pub enum Web {
    Open(String),
    /// `quiet`: the server is only checking on the page, no picture needed.
    Read { find: String, part: u64, quiet: bool },
    Click(Target),
    Type { target: Target, text: String, submit: bool },
    /// Fills several fields of a form at once, found by their label: `(label, value)`.
    Fill { fields: Vec<(String, String)>, agreed: Option<(String, String)> },
    /// Puts a file of this computer in a file field of the page.
    Upload { target: Target, path: PathBuf },
    Back,
    /// Brings the window forward, for the user to do something in it.
    Show,
    Close,
    /// The user signs in themselves, in an ordinary window nobody drives: some sites, Google first,
    /// refuse to sign you in otherwise. The session stays in the profile.
    SignIn(String),
    /// A note in the page telling the user what to do.
    Say { step: String, title: String, text: String },
    /// The user shows a task: opens the page, then notes what they click and type until `RecordStop`.
    RecordStart(String),
    RecordStop,
}

/// A text to write in a page, as it is: a letter or a message is longer than a name. Never cut
/// without a word, which would send half of it.
fn whole(text: String) -> Result<String, String> {
    const MAX: usize = 20_000;
    if text.chars().count() > MAX {
        return Err(format!("Texte trop long : {MAX} caractères au maximum. Écris-le en plusieurs fois."));
    }
    Ok(text)
}

/// An element of the page, as the Pok named it.
#[derive(Debug)]
pub struct Target {
    number: u64,
    /// Set when the user was asked first: what they agreed to.
    agreed: Option<(String, String)>,
}

#[derive(Clone, Deserialize)]
struct Element {
    #[serde(rename = "ref")]
    number: u64,
    name: String,
    /// Clicking it commits to something.
    click: bool,
    /// Typing in it gives away something personal.
    #[serde(rename = "type")]
    typing: bool,
    /// It belongs to a form that sends data.
    post: bool,
    /// `champ`, `liste`, `bouton`… as the Pok reads it.
    #[serde(default)]
    kind: String,
}

impl Web {
    pub fn parse(kind: &str, args: &Value, home: &Path) -> Result<Web, String> {
        let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        let target = || -> Result<Target, String> {
            let number = args.get("ref").and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok())).ok_or("Il manque le numéro de l'élément.")?;
            let agreed = match (args.get("page").and_then(Value::as_str), args.get("element").and_then(Value::as_str)) {
                (Some(page), Some(element)) => Some((page.to_string(), element.to_string())),
                _ => None,
            };
            Ok(Target { number, agreed })
        };
        Ok(match kind {
            "web_open" => {
                let mut url = text("url").trim().to_string();
                if url.is_empty() {
                    return Err("Il manque « url ».".into());
                }
                if !url.contains("://") {
                    url = format!("https://{url}");
                }
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    return Err("Seules les adresses web (http, https) s'ouvrent.".into());
                }
                Web::Open(url)
            }
            "web_read" => Web::Read { find: text("find"), part: args.get("part").and_then(Value::as_u64).unwrap_or(1).clamp(1, 1000), quiet: args["quiet"] == true },
            "web_click" => Web::Click(target()?),
            "web_type" => Web::Type { target: target()?, text: whole(text("text"))?, submit: args["submit"] == true },
            "web_fill" => {
                let fields: Vec<(String, String)> = args["fields"]
                    .as_object()
                    .map(|o| o.iter().map(|(k, v)| (k.trim().chars().take(100).collect(), v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))).filter(|(k, _): &(String, String)| !k.is_empty()).take(40).collect())
                    .unwrap_or_default();
                let fields = fields.into_iter().map(|(k, v)| Ok((k, whole(v)?))).collect::<Result<Vec<_>, String>>()?;
                if fields.is_empty() {
                    return Err("Donne au moins un champ : { \"Nom\": \"Dupont\" }.".into());
                }
                let agreed = match (args.get("page").and_then(Value::as_str), args.get("element").and_then(Value::as_str)) {
                    (Some(page), Some(element)) => Some((page.to_string(), element.to_string())),
                    _ => None,
                };
                Web::Fill { fields, agreed }
            }
            "web_upload" => {
                let path = resolve(&text("path"), home);
                if text("path").trim().is_empty() || !path.is_file() {
                    return Err("Il faut le chemin d'un fichier de cet ordinateur, ex. ~/Documents/cv.pdf.".into());
                }
                Web::Upload { target: target()?, path }
            }
            "web_back" => Web::Back,
            "web_show" => Web::Show,
            "web_close" => Web::Close,
            "web_signin" => {
                let url = text("url");
                if !url.starts_with("https://") && !url.starts_with("http://") {
                    return Err("Il manque l'adresse de connexion.".into());
                }
                Web::SignIn(url)
            }
            "web_say" => Web::Say { step: text("step"), title: text("title"), text: text("text") },
            "web_record_start" => {
                let url = text("url").trim().to_string();
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    return Err("Seules les adresses web (http, https) s'ouvrent.".into());
                }
                Web::RecordStart(url)
            }
            "web_record_stop" => Web::RecordStop,
            other => return Err(format!("Action inconnue : {other}.")),
        })
    }

    pub fn summary(&self) -> String {
        match self {
            Web::Open(url) => format!("Navigateur : ouvrir {url}"),
            Web::Read { .. } => "Navigateur : lire la page".into(),
            Web::Click(t) => format!("Navigateur : cliquer sur {}", label(t.number)),
            Web::Type { target, .. } => format!("Navigateur : écrire dans {}", label(target.number)),
            Web::Fill { fields, .. } => format!("Navigateur : remplir {}", fields.iter().map(|f| f.0.as_str()).collect::<Vec<_>>().join(", ")),
            Web::Upload { path, .. } => format!("Navigateur : joindre le fichier {}", path.display()),
            Web::Back => "Navigateur : page précédente".into(),
            Web::Show => "Navigateur : te demande un coup de main".into(),
            Web::Close => "Navigateur : fermé".into(),
            Web::SignIn(_) => "Navigateur : fenêtre de connexion".into(),
            Web::Say { title, .. } => format!("Navigateur : {title}"),
            Web::RecordStart(_) => "Navigateur : enregistrer une tâche".into(),
            Web::RecordStop => "Navigateur : fin de l'enregistrement".into(),
        }
    }

    /// Would this click or this text commit to something? When in doubt, yes.
    pub fn sensitive(&self) -> bool {
        match self {
            Web::Click(t) => element(t.number).is_none_or(|e| e.click),
            Web::Type { target, submit, .. } => element(target.number).is_none_or(|e| e.typing || (*submit && e.post)),
            // A field we can't find, or one for something personal.
            Web::Fill { fields, .. } => lock().as_ref().is_none_or(|c| fill_sensitive(&c.elements, fields)),
            // A file leaves this computer: always worth asking in the careful modes.
            Web::Upload { .. } => true,
            _ => false,
        }
    }

    /// What the user is asked to agree to: the page and the element's name.
    pub fn subject(&self) -> Option<(String, String)> {
        let guard = lock();
        let chrome = guard.as_ref()?;
        let number = match self {
            Web::Click(t) => t.number,
            Web::Type { target, .. } | Web::Upload { target, .. } => target.number,
            Web::Fill { fields, .. } => return Some((chrome.url.clone(), names(&matched(&chrome.elements, fields)))),
            _ => return None,
        };
        let element = chrome.elements.iter().find(|e| e.number == number)?;
        Some((chrome.url.clone(), element.name.clone()))
    }
}

static BROWSER: Mutex<Option<Chrome>> = Mutex::new(None);

/// The events of the browser we act upon.
const WANTED: &[&str] = &["Target.targetCreated", "Runtime.bindingCalled", "Page.javascriptDialogOpening", "Page.javascriptDialogClosed"];

/// A question of the page (`confirm`, `prompt`) is the user's to answer, never a Pok's.
fn asked(text: &str) -> String {
    format!("La page pose une question (« {text} ») : demande à l'utilisateur d'y répondre dans la fenêtre du navigateur, puis relis la page.")
}

fn lock() -> std::sync::MutexGuard<'static, Option<Chrome>> {
    BROWSER.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn element(number: u64) -> Option<Element> {
    lock().as_ref()?.elements.iter().find(|e| e.number == number).cloned()
}

/// Lowercase, no accents, no punctuation, no spaces: « E-mail » and « email » are the same field.
fn simple(text: &str) -> String {
    let plain: String = text
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c if c.is_alphanumeric() || c == '@' => c,
            _ => ' ',
        })
        .collect();
    plain.split_whitespace().collect()
}

/// The field of the page for each label: same name first, then a name that starts with it, then one that contains it.
fn matched(elements: &[Element], fields: &[(String, String)]) -> Vec<Option<Element>> {
    let mut used = Vec::new();
    fields
        .iter()
        .map(|(label, _)| {
            let want = simple(label);
            let free: Vec<&Element> = elements.iter().filter(|e| (e.kind == "champ" || e.kind == "liste") && !used.contains(&e.number)).collect();
            let name = |e: &&Element| simple(&e.name);
            let found = free
                .iter()
                .find(|e| name(e) == want)
                .or_else(|| free.iter().find(|e| name(e).starts_with(&want)))
                .or_else(|| free.iter().find(|e| !want.is_empty() && name(e).contains(&want)))
                .map(|e| (*e).clone());
            if let Some(e) = &found {
                used.push(e.number);
            }
            found
        })
        .collect()
}

/// Filling these fields asks in Auto when one of them is personal (password, e-mail, card…) or can't be found.
fn fill_sensitive(elements: &[Element], fields: &[(String, String)]) -> bool {
    matched(elements, fields).iter().any(|m| m.as_ref().is_none_or(|e| e.typing))
}

fn names(found: &[Option<Element>]) -> String {
    found.iter().map(|e| e.as_ref().map(|e| e.name.as_str()).unwrap_or("?")).collect::<Vec<_>>().join(", ")
}

fn label(number: u64) -> String {
    element(number).map(|e| format!("« {} »", e.name)).unwrap_or_else(|| format!("l'élément {number}"))
}

/// The browser we can drive, if one is installed.
pub fn find() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("POKKO_NEST_BROWSER") {
        return Some(path.into());
    }
    const NAMES: &[&str] = &["chromium", "chromium-browser", "google-chrome-stable", "google-chrome", "brave", "brave-browser", "microsoft-edge-stable"];
    let folders: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    NAMES
        .iter()
        .flat_map(|name| folders.iter().map(move |f| f.join(name)))
        .chain(["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".into()])
        .find(|p| p.is_file())
}

pub fn close() {
    // Dropping it stops the browser.
    lock().take();
}

/// Closes everything, the sign-in window too: the user switched the browser off.
pub fn shut() {
    if let Some(mut window) = SIGN_IN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take() {
        let _ = window.kill();
        let _ = window.wait();
    }
    close();
}

/// The browser we started, while it runs: Nest may have to stop it while an action holds it.
static PID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Nest stops. An action may be waiting for a page for a while: then stop the browser without
/// waiting for it (`quit` runs on the main thread, the whole window would hang).
pub fn end() {
    use std::sync::TryLockError;
    if let Some(mut window) = SIGN_IN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take() {
        let _ = window.kill();
        let _ = window.wait();
    }
    match BROWSER.try_lock() {
        Ok(mut chrome) => drop(chrome.take()),
        Err(TryLockError::Poisoned(poisoned)) => drop(poisoned.into_inner().take()),
        Err(TryLockError::WouldBlock) => {
            let pid = PID.load(std::sync::atomic::Ordering::SeqCst);
            #[cfg(unix)]
            if pid != 0 {
                // Asked to stop, it saves the profile first.
                unsafe { libc::kill(pid as i32, libc::SIGTERM) };
            }
        }
    }
}

/// The same server, however its address is written.
fn same_server(a: &str, b: &str) -> bool {
    let (Ok(a), Ok(b)) = (Url::parse(a), Url::parse(b)) else { return false };
    let host = |u: &Url| match u.host_str().unwrap_or("").trim_end_matches('.') {
        "127.0.0.1" | "[::1]" | "0.0.0.0" => "localhost".to_string(),
        other => other.to_ascii_lowercase(),
    };
    host(&a) == host(&b) && a.port_or_known_default() == b.port_or_known_default()
}

/// One of the user's own Open-Pokko.
fn own(url: &str, instances: &[String]) -> bool {
    instances.iter().any(|instance| same_server(url, instance))
}

/// A Pok must never reach the page where its own requests are approved.
const OWN: &str = "C'est Open-Pokko lui-même : tu n'y as pas accès.";

/// The ordinary window the user signs in with, while it is open.
static SIGN_IN: Mutex<Option<std::process::Child>> = Mutex::new(None);

fn signing_in() -> bool {
    let mut window = SIGN_IN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let open = window.as_mut().is_some_and(|child| matches!(child.try_wait(), Ok(None)));
    if !open {
        window.take();
    }
    open
}

fn profile() -> PathBuf {
    std::env::var_os("POKKO_NEST_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::data_dir().unwrap_or_default().join("pokko-nest"))
        .join("browser")
}

/// The installed browser, on the Poks' profile.
fn browser() -> Result<std::process::Command, String> {
    let program = find().ok_or("Aucun navigateur compatible : installe Chromium, Chrome, Brave ou Edge.")?;
    std::fs::create_dir_all(profile()).map_err(|e| e.to_string())?;
    let mut command = std::process::Command::new(program);
    command
        .arg(format!("--user-data-dir={}", profile().display()))
        .args(["--no-first-run", "--no-default-browser-check", "--window-size=1100,800"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    crate::actions::plain_env(&mut command);
    Ok(command)
}

/// Opens that window, with a first tab saying what to do. `url`: where to sign in, if known.
pub fn open_for_user(url: Option<&str>) -> Result<(), String> {
    if signing_in() {
        return Ok(());
    }
    // Two browsers cannot share a profile.
    close();
    let note = profile().with_file_name("connexion.html");
    let escape = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    let link = url.map(|u| format!("<p><a href=\"{}\">Se connecter &rarr;</a></p>", escape(u))).unwrap_or_default();
    let mut command = browser()?;
    std::fs::write(&note, include_str!("sign-in.html").replace("<!--link-->", &link)).map_err(|e| e.to_string())?;
    // No background mode: closing the window must really close the browser.
    command.args(["--disable-background-mode", "--new-window"]).arg(format!("file://{}", note.display()));
    let child = command.spawn().map_err(|e| format!("Le navigateur ne démarre pas : {e}"))?;
    *SIGN_IN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(child);
    Ok(())
}

/// Waits for the user to close it.
fn sign_in(url: &str) -> Result<Value, String> {
    open_for_user(Some(url))?;
    let end = Instant::now() + Duration::from_secs(330);
    while signing_in() {
        if Instant::now() > end {
            return Err("La fenêtre de connexion est restée ouverte. Connecte-toi, ferme-la, puis redemande-moi.".into());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Ok(json!({ "output": "Fenêtre de connexion fermée." }))
}

pub fn execute(web: Web, instances: &[String]) -> Result<Value, String> {
    if matches!(web, Web::Close) {
        close();
        return Ok(json!({ "output": "Navigateur fermé." }));
    }
    if let Web::SignIn(url) = &web {
        return sign_in(url);
    }
    if signing_in() {
        return Err("La fenêtre de connexion est ouverte : ferme-la pour que je continue.".into());
    }
    let mut guard = lock();
    // The user may have closed the window.
    if guard.as_mut().is_some_and(|c| !c.alive()) {
        guard.take();
    }
    if guard.is_none() {
        if !matches!(web, Web::Open(_) | Web::RecordStart(_)) {
            return Err("Le navigateur est fermé : ouvre d'abord une page.".into());
        }
        *guard = Some(Chrome::launch()?);
    }
    let chrome = guard.as_mut().unwrap();
    let mut result = chrome.act(web, instances);
    if let Ok(page) = &mut result {
        // Only the text reaches the Pok.
        for message in std::mem::take(&mut chrome.said) {
            let text = page["text"].as_str().unwrap_or("").to_string();
            page["text"] = format!("{text}\n\nLa page a affiché ce message, fermé depuis : « {message} »").trim_start().into();
        }
    }
    if result.is_err() && !chrome.alive() {
        guard.take();
    }
    result
}

struct Chrome {
    child: std::process::Child,
    input: std::fs::File,
    messages: Receiver<Value>,
    last_id: u64,
    /// The tab we drive, and our connection to it.
    tab: String,
    session: String,
    /// A tab the page has just opened: we follow it.
    opened: Option<String>,
    /// What the Pok saw last.
    elements: Vec<Element>,
    url: String,
    /// While the user shows a task: what the page script injected, and what it has noted so far.
    recording: Option<String>,
    recorded: Vec<Value>,
    /// The messages of the page (`alert`) closed during this action, for the Pok to know.
    said: Vec<String>,
    /// The message of the page still open, and its kind.
    dialog: Option<(String, String)>,
    /// The server only checks on the page: a message is for the user, who may be there.
    quiet: bool,
}

impl Drop for Chrome {
    fn drop(&mut self) {
        // Ask nicely first, so the profile is saved.
        let _ = self.send(json!({ "id": 0, "method": "Browser.close" }));
        let end = Instant::now() + Duration::from_secs(3);
        while Instant::now() < end && self.alive() {
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        PID.store(0, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Chrome {
    #[cfg(unix)]
    fn launch() -> Result<Chrome, String> {
        use std::io::{BufRead, BufReader};
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::process::CommandExt;

        // Two pipes: the browser reads our requests on 3 and answers on 4.
        let pipe = || -> Result<(OwnedFd, OwnedFd), String> {
            let mut ends = [0i32; 2];
            if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 {
                return Err("Impossible de préparer le navigateur.".into());
            }
            // Moved out of the way of 3 and 4, and not inherited by other programs.
            let moved = ends.map(|fd| unsafe {
                let new = libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 10);
                libc::close(fd);
                new
            });
            Ok(unsafe { (OwnedFd::from_raw_fd(moved[0]), OwnedFd::from_raw_fd(moved[1])) })
        };
        let (their_input, our_output) = pipe()?;
        let (our_input, their_output) = pipe()?;
        let (read, write) = (their_input.as_raw_fd(), their_output.as_raw_fd());

        let mut command = browser()?;
        command
            .args(["--remote-debugging-pipe", "--disable-features=Translate"])
            .args(std::env::var("POKKO_NEST_BROWSER_ARGS").unwrap_or_default().split_whitespace())
            .arg("about:blank");
        unsafe {
            command.pre_exec(move || {
                if libc::dup2(read, 3) < 0 || libc::dup2(write, 4) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command.spawn().map_err(|e| format!("Le navigateur ne démarre pas : {e}"))?;
        PID.store(child.id(), std::sync::atomic::Ordering::SeqCst);
        drop((their_input, their_output));

        let (send, messages) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(std::fs::File::from(our_input));
            let mut buffer = Vec::new();
            while reader.read_until(0, &mut buffer).is_ok_and(|n| n > 0) {
                if buffer.last() == Some(&0) {
                    buffer.pop();
                }
                if let Ok(message) = serde_json::from_slice::<Value>(&buffer) {
                    // Only answers and what we act upon: the rest would pile up while nobody asks.
                    if (message.get("id").is_some() || message["method"].as_str().is_some_and(|m| WANTED.contains(&m))) && send.send(message).is_err() {
                        break;
                    }
                }
                buffer.clear();
            }
        });

        let mut chrome = Chrome {
            child,
            input: std::fs::File::from(our_output),
            messages,
            last_id: 0,
            tab: String::new(),
            session: String::new(),
            opened: None,
            elements: Vec::new(),
            url: String::new(),
            recording: None,
            recorded: Vec::new(),
            said: Vec::new(),
            dialog: None,
            quiet: false,
        };
        chrome.call("Target.setDiscoverTargets", json!({ "discover": true }), false)?;
        // Only tabs opened from now on are worth following.
        chrome.opened = None;
        Ok(chrome)
    }

    #[cfg(not(unix))]
    fn launch() -> Result<Chrome, String> {
        Err("Le navigateur n'est pas encore disponible sur ce système.".into())
    }

    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn send(&mut self, message: Value) -> Result<(), String> {
        use std::io::Write;
        let mut bytes = message.to_string().into_bytes();
        bytes.push(0);
        self.input.write_all(&bytes).map_err(|_| "Le navigateur s'est fermé.".to_string())
    }

    /// One request to the browser, and its answer. `in_tab`: meant for the page, not the browser.
    fn call(&mut self, method: &str, params: Value, in_tab: bool) -> Result<Value, String> {
        self.last_id += 1;
        let id = self.last_id;
        let mut message = json!({ "id": id, "method": method, "params": params });
        if in_tab {
            message["sessionId"] = self.session.clone().into();
        }
        self.send(message)?;
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let answer = self.messages.recv_timeout(left).map_err(|_| "Le navigateur ne répond pas.".to_string())?;
            if answer["method"] == "Target.targetCreated" {
                let info = &answer["params"]["targetInfo"];
                if info["type"] == "page" && info["openerId"].is_string() {
                    self.opened = info["targetId"].as_str().map(str::to_string);
                }
            }
            self.note(&answer);
            if let Some(error) = self.dialog(&answer) {
                return Err(error);
            }
            if answer["id"] != id {
                continue;
            }
            return match answer.get("error") {
                Some(error) => Err(error["message"].as_str().unwrap_or("Le navigateur a refusé.").to_string()),
                None => Ok(answer["result"].clone()),
            };
        }
    }

    /// A message of the page blocks it until it is closed.
    fn dialog(&mut self, message: &Value) -> Option<String> {
        match message["method"].as_str() {
            Some("Page.javascriptDialogClosed") => self.dialog = None,
            Some("Page.javascriptDialogOpening") if message["sessionId"] == self.session.as_str() => {
                let text = message["params"]["message"].as_str().unwrap_or("").chars().take(300).collect();
                self.dialog = Some((message["params"]["type"].as_str().unwrap_or("").to_string(), text));
                return self.answer();
            }
            _ => {}
        }
        None
    }

    /// A plain message, or "leave this page?" when the Pok asked to leave it, has nothing to decide:
    /// closed. A question is left to the user, and so is everything while the user may be looking.
    fn answer(&mut self) -> Option<String> {
        let (kind, text) = self.dialog.clone()?;
        let plain = matches!(kind.as_str(), "alert" | "beforeunload");
        if plain && !self.quiet {
            self.last_id += 1;
            let close = json!({ "id": self.last_id, "method": "Page.handleJavaScriptDialog", "params": { "accept": true }, "sessionId": self.session });
            let _ = self.send(close);
            if kind == "alert" && !text.is_empty() {
                self.said.push(text);
            }
            self.dialog = None;
            return None;
        }
        Some(if plain { "La page affiche un message.".into() } else { asked(&text) })
    }

    /// A step the page script noted while the user shows a task.
    fn note(&mut self, answer: &Value) {
        if answer["method"] == "Runtime.bindingCalled" && answer["params"]["name"] == "pokkoRecord" && self.recorded.len() < 200 {
            if let Some(step) = answer["params"]["payload"].as_str().and_then(|p| serde_json::from_str::<Value>(p).ok()) {
                self.recorded.push(step);
            }
        }
    }

    /// Connects to the right tab: a new one the page opened, the current one, or any.
    fn attach(&mut self) -> Result<(), String> {
        let targets = self.call("Target.getTargets", json!({}), false)?;
        let pages: Vec<String> = targets["targetInfos"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["type"] == "page")
            .filter_map(|t| t["targetId"].as_str().map(str::to_string))
            .collect();
        let wanted = match self.opened.take().filter(|t| pages.contains(t)) {
            Some(new) => new,
            None if pages.contains(&self.tab) => return Ok(()),
            None => match pages.first() {
                Some(any) => any.clone(),
                None => self.call("Target.createTarget", json!({ "url": "about:blank" }), false)?["targetId"].as_str().unwrap_or("").to_string(),
            },
        };
        let attached = self.call("Target.attachToTarget", json!({ "targetId": wanted, "flatten": true }), false)?;
        self.session = attached["sessionId"].as_str().ok_or("Onglet inaccessible.")?.to_string();
        self.tab = wanted;
        self.dialog = None;
        // Without it, a message of the page is never seen, and blocks everything.
        let _ = self.call("Page.enable", json!({}), true);
        let _ = self.call("Target.activateTarget", json!({ "targetId": self.tab }), false);
        Ok(())
    }

    fn evaluate(&mut self, expression: String) -> Result<Value, String> {
        let answer = self.call("Runtime.evaluate", json!({ "expression": expression, "returnByValue": true, "awaitPromise": true }), true)?;
        if answer.get("exceptionDetails").is_some() {
            return Err("La page n'a pas pu être lue.".into());
        }
        Ok(answer["result"]["value"].clone())
    }

    /// Waits for the page to be done loading.
    fn settle(&mut self) -> Result<(), String> {
        std::thread::sleep(Duration::from_millis(600));
        let end = Instant::now() + Duration::from_secs(12);
        loop {
            self.attach()?;
            // While a page changes, questions can fail: just ask again.
            if self.evaluate("document.readyState".into()).is_ok_and(|v| v == "complete") || Instant::now() > end {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        std::thread::sleep(Duration::from_millis(300));
        self.attach()
    }

    /// The text of the page, its numbered elements, and a picture for the user.
    fn look(&mut self, find: &str, part: u64, quiet: bool) -> Result<Value, String> {
        // The server's own checks need every element; a model gets the first ones.
        let max = if quiet { 250 } else { 60 };
        let mut page = self.evaluate(format!("({PAGE})({}, {part}, {max})", json!(find)))?;
        self.elements = serde_json::from_value(page["all"].take()).map_err(|_| "La page n'a pas pu être lue.".to_string())?;
        self.url = page["url"].as_str().unwrap_or("").to_string();
        if let Some(object) = page.as_object_mut() {
            object.remove("all");
        }
        // What the address bar says, even when the page itself could not load.
        if let Ok(history) = self.call("Page.getNavigationHistory", json!({}), true) {
            let index = history["currentIndex"].as_u64().unwrap_or(0) as usize;
            page["address"] = history["entries"][index]["url"].clone();
        }
        if !quiet {
            if let Ok(shot) = self.call("Page.captureScreenshot", json!({ "format": "jpeg", "quality": 60 }), true) {
                page["image"] = shot["data"].clone();
            }
        }
        Ok(page)
    }

    /// Writes in a field, replacing what is there. A list picks the matching choice.
    fn type_into(&mut self, target: &Target, text: &str, submit: bool) -> Result<(), String> {
        // Select what is already there, so the new text replaces it. A list picks the matching choice.
        let script = format!(
            "const text = {}; e.focus(); if (e.tagName === 'SELECT') {{ const o = [...e.options].find((o) => o.text.trim().toLowerCase() === text.trim().toLowerCase() || o.value === text); if (!o) return 'missing'; e.value = o.value; e.dispatchEvent(new Event('input', {{ bubbles: true }})); e.dispatchEvent(new Event('change', {{ bubbles: true }})); return 'chosen'; }} if (e.select) e.select(); else getSelection().selectAllChildren(e); return 'ready';",
            json!(text)
        );
        match self.on_element(target, &script)?.as_str() {
            Some("missing") => return Err("Ce choix n'est pas dans la liste.".into()),
            Some("ready") => {
                self.call("Input.insertText", json!({ "text": text }), true)?;
            }
            _ => {}
        }
        if submit {
            let enter = json!({ "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13 });
            let mut down = enter.clone();
            down["type"] = "keyDown".into();
            down["text"] = "\r".into();
            let mut up = enter;
            up["type"] = "keyUp".into();
            self.call("Input.dispatchKeyEvent", down, true)?;
            self.call("Input.dispatchKeyEvent", up, true)?;
        }
        Ok(())
    }

    /// Checks the element is still the one the Pok (and the user) saw, then runs `script` on it.
    fn on_element(&mut self, target: &Target, script: &str) -> Result<Value, String> {
        let name = self.elements.iter().find(|e| e.number == target.number).map(|e| e.name.clone()).ok_or("Élément introuvable : relis la page.")?;
        if let Some((page, element)) = &target.agreed {
            let current = self.evaluate("location.href".into())?;
            if current != page.as_str() || &name != element {
                return Err("La page a changé depuis la demande : relis-la.".into());
            }
        }
        let value = self.evaluate(format!(
            "(() => {{ const e = document.querySelector('[data-pokko=\"{}\"]'); if (!e) return null; document.getElementById('pokko-help')?.remove(); e.scrollIntoView({{ block: 'center', inline: 'center' }}); {script} }})()",
            target.number
        ))?;
        if value.is_null() {
            return Err("Élément introuvable : relis la page.".into());
        }
        Ok(value)
    }

    fn act(&mut self, web: Web, instances: &[String]) -> Result<Value, String> {
        self.said.clear();
        self.quiet = matches!(web, Web::Read { quiet: true, .. });
        self.attach()?;
        // What the page did meanwhile: a question may have been answered, or asked.
        while let Ok(message) = self.messages.try_recv() {
            self.note(&message);
            let _ = self.dialog(&message);
        }
        if let Some(error) = self.answer() {
            return Err(error);
        }
        if matches!(web, Web::Click(_) | Web::Type { .. } | Web::Fill { .. } | Web::Upload { .. }) {
            let current = self.evaluate("location.href".into())?;
            if own(current.as_str().unwrap_or(""), instances) {
                return Err(OWN.into());
            }
        }
        let (mut find, mut part, mut quiet) = (String::new(), 1, false);
        match web {
            Web::Open(url) => {
                if own(&url, instances) {
                    return Err(OWN.into());
                }
                let answer = self.call("Page.navigate", json!({ "url": url }), true)?;
                if let Some(error) = answer["errorText"].as_str().filter(|e| !e.is_empty()) {
                    return Err(format!("La page n'a pas pu s'ouvrir ({error})."));
                }
                let _ = self.call("Page.bringToFront", json!({}), true);
                self.settle()?;
            }
            Web::Read { find: wanted, part: which, quiet: silent } => (find, part, quiet) = (wanted, which, silent),
            Web::Show => {
                self.call("Page.bringToFront", json!({}), true)?;
            }
            // Handled before getting here.
            Web::Close | Web::SignIn(_) => {}
            Web::RecordStart(url) => {
                if own(&url, instances) {
                    return Err(OWN.into());
                }
                self.recorded.clear();
                self.call("Page.enable", json!({}), true)?;
                self.call("Runtime.enable", json!({}), true)?;
                let _ = self.call("Runtime.addBinding", json!({ "name": "pokkoRecord" }), true);
                // Runs in every page opened in this tab from now on, and in the one that is open.
                let source = format!("({})()", RECORDER.replace("__PAGE__", PAGE));
                let added = self.call("Page.addScriptToEvaluateOnNewDocument", json!({ "source": source }), true)?;
                self.recording = added["identifier"].as_str().map(str::to_string);
                let answer = self.call("Page.navigate", json!({ "url": url }), true)?;
                if let Some(error) = answer["errorText"].as_str().filter(|e| !e.is_empty()) {
                    return Err(format!("La page n'a pas pu s'ouvrir ({error})."));
                }
                let _ = self.call("Page.bringToFront", json!({}), true);
                self.settle()?;
                self.recorded.push(json!({ "action": "open", "url": url }));
                return Ok(json!({ "output": "Enregistrement en cours." }));
            }
            Web::RecordStop => {
                // What the page sent while nobody was asking anything.
                while let Ok(message) = self.messages.try_recv() {
                    self.note(&message);
                }
                if let Some(identifier) = self.recording.take() {
                    let _ = self.call("Page.removeScriptToEvaluateOnNewDocument", json!({ "identifier": identifier }), true);
                    let _ = self.call("Runtime.removeBinding", json!({ "name": "pokkoRecord" }), true);
                    let _ = self.call("Runtime.disable", json!({}), true);
                }
                let _ = self.evaluate("(() => { window.__pokkoRecording = false; document.getElementById('pokko-rec')?.remove(); return true; })()".into());
                let steps = std::mem::take(&mut self.recorded);
                return Ok(json!({ "output": "Enregistrement terminé.", "steps": steps }));
            }
            Web::Say { step, title, text } => {
                self.evaluate(format!("({BUBBLE})({}, {}, {})", json!(step), json!(title), json!(text)))?;
                return Ok(json!({ "output": "Affiché." }));
            }
            Web::Click(target) => {
                // A real click, where the element is. Links stay in the same tab.
                let spot = self.on_element(&target, "if (e.tagName === 'A') e.target = '_self'; const b = e.getBoundingClientRect(); return [b.x + b.width / 2, b.y + b.height / 2];")?;
                let (x, y) = (spot[0].as_f64().unwrap_or(0.0), spot[1].as_f64().unwrap_or(0.0));
                self.call("Input.dispatchMouseEvent", json!({ "type": "mouseMoved", "x": x, "y": y }), true)?;
                for kind in ["mousePressed", "mouseReleased"] {
                    self.call("Input.dispatchMouseEvent", json!({ "type": kind, "x": x, "y": y, "button": "left", "clickCount": 1 }), true)?;
                }
                self.settle()?;
            }
            Web::Type { target, text, submit } => {
                self.type_into(&target, &text, submit)?;
                self.settle()?;
            }
            Web::Fill { fields, agreed } => {
                let found = matched(&self.elements, &fields);
                if let Some((page, element)) = &agreed {
                    let current = self.evaluate("location.href".into())?;
                    if current != page.as_str() || &names(&found) != element {
                        return Err("La page a changé depuis la demande : relis-la.".into());
                    }
                }
                let (mut filled, mut missing) = (Vec::new(), Vec::new());
                for ((label, value), element) in fields.iter().zip(found) {
                    let Some(element) = element else {
                        missing.push(label.clone());
                        continue;
                    };
                    let target = Target { number: element.number, agreed: None };
                    match self.type_into(&target, value, false) {
                        Ok(()) => filled.push(format!("{label} → « {} »", element.name)),
                        Err(error) => missing.push(format!("{label} ({error})")),
                    }
                }
                self.settle()?;
                let mut page = self.look("", 1, false)?;
                page["filled"] = json!(filled);
                page["missing"] = json!(missing);
                return Ok(page);
            }
            Web::Upload { target, path } => {
                if self.on_element(&target, "return e.tagName === 'INPUT' && e.type === 'file' ? 'file' : 'other';")?.as_str() != Some("file") {
                    return Err("Cet élément n'est pas un champ de fichier : cherche celui qui dit « Parcourir », « Choisir un fichier » ou « Joindre ».".into());
                }
                let found = self.call("Runtime.evaluate", json!({ "expression": format!("document.querySelector('[data-pokko=\"{}\"]')", target.number) }), true)?;
                let object = found["result"]["objectId"].as_str().ok_or("Élément introuvable : relis la page.")?.to_string();
                self.call("DOM.setFileInputFiles", json!({ "files": [path.to_string_lossy()], "objectId": object }), true)?;
                self.settle()?;
            }
            Web::Back => {
                let history = self.call("Page.getNavigationHistory", json!({}), true)?;
                let index = history["currentIndex"].as_u64().unwrap_or(0) as usize;
                if index == 0 {
                    return Err("Il n'y a pas de page précédente.".into());
                }
                self.call("Page.navigateToHistoryEntry", json!({ "entryId": history["entries"][index - 1]["id"] }), true)?;
                self.settle()?;
            }
        }
        self.look(&find, part, quiet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_addresses_open() {
        assert!(matches!(Web::parse("web_open", &json!({ "url": "wikipedia.org" }), Path::new("/")), Ok(Web::Open(u)) if u == "https://wikipedia.org"));
        for bad in ["file:///etc/passwd", "chrome://settings", ""] {
            assert!(Web::parse("web_open", &json!({ "url": bad }), Path::new("/")).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_web_addresses_are_recorded() {
        assert!(matches!(Web::parse("web_record_start", &json!({ "url": "https://example.com" }), Path::new("/")), Ok(Web::RecordStart(u)) if u == "https://example.com"));
        for bad in ["file:///etc/passwd", "wikipedia.org", ""] {
            assert!(Web::parse("web_record_start", &json!({ "url": bad }), Path::new("/")).is_err(), "{bad}");
        }
        assert!(matches!(Web::parse("web_record_stop", &json!({}), Path::new("/")), Ok(Web::RecordStop)));
    }

    #[test]
    fn open_pokko_is_recognised_however_it_is_written() {
        assert!(same_server("http://localhost:4040/chat", "http://127.0.0.1:4040"));
        assert!(same_server("https://pokko.example.com:443/a", "https://pokko.example.com"));
        assert!(!same_server("http://localhost:3000", "http://127.0.0.1:4040"));
        assert!(!same_server("https://example.com", "https://pokko.example.com"));
    }

    fn field(number: u64, name: &str, kind: &str, typing: bool) -> Element {
        Element { number, name: name.into(), click: false, typing, post: true, kind: kind.into() }
    }

    fn fields(names: &[&str]) -> Vec<(String, String)> {
        names.iter().map(|n| (n.to_string(), "x".to_string())).collect()
    }

    #[test]
    fn a_form_is_filled_by_the_labels_people_read() {
        let page = vec![field(1, "Rechercher", "bouton", false), field(2, "Nom de famille", "champ", false), field(3, "Ville", "champ", false), field(4, "E-mail", "champ", true), field(5, "Pays", "liste", false)];
        let found = matched(&page, &fields(&["ville", "Nom", "email", "Pays", "Téléphone"]));
        let numbers: Vec<Option<u64>> = found.iter().map(|e| e.as_ref().map(|e| e.number)).collect();
        assert_eq!(numbers, vec![Some(3), Some(2), Some(4), Some(5), None]);
        // A button is never a field, and one field is never filled twice.
        assert!(matched(&page, &fields(&["Rechercher"]))[0].is_none());
        assert!(matched(&page, &fields(&["Ville", "Ville"]))[1].is_none());
    }

    #[test]
    fn filling_asks_in_auto_only_for_what_is_personal_or_unknown() {
        let page = vec![field(1, "Ville", "champ", false), field(2, "Mot de passe", "champ", true)];
        assert!(!fill_sensitive(&page, &fields(&["Ville"])));
        assert!(fill_sensitive(&page, &fields(&["Ville", "Mot de passe"])));
        assert!(fill_sensitive(&page, &fields(&["Code postal"])));
        // No page read yet: ask.
        assert!(Web::parse("web_fill", &json!({ "fields": { "Ville": "Lyon" } }), Path::new("/")).unwrap().sensitive());
        assert!(Web::parse("web_fill", &json!({ "fields": {} }), Path::new("/")).is_err());
    }

    #[test]
    fn only_a_real_file_is_uploaded() {
        let home = std::env::temp_dir();
        let file = home.join(format!("pokko-upload-{}.txt", std::process::id()));
        std::fs::write(&file, "cv").unwrap();
        let name = file.file_name().unwrap().to_string_lossy().to_string();
        let upload = Web::parse("web_upload", &json!({ "ref": 3, "path": format!("~/{name}") }), &home).unwrap();
        assert!(upload.sensitive(), "a file leaving the computer asks in Auto");
        assert!(Web::parse("web_upload", &json!({ "ref": 3, "path": "~/nowhere.pdf" }), &home).is_err());
        assert!(Web::parse("web_upload", &json!({ "ref": 3, "path": "" }), &home).is_err());
        assert!(Web::parse("web_upload", &json!({ "path": format!("~/{name}") }), &home).is_err());
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn quitting_does_not_wait_for_a_busy_browser() {
        use std::os::unix::fs::PermissionsExt;
        let _env = crate::tests::ENV.lock().unwrap_or_else(|p| p.into_inner());
        let dir = std::env::temp_dir().join(format!("pokko-busy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A browser that never answers: the action waits for it 20 seconds.
        let fake = dir.join("fake-chrome");
        std::fs::write(&fake, "#!/bin/sh\nexec sleep 60\n").unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("POKKO_NEST_BROWSER", &fake);
        std::env::set_var("POKKO_NEST_CONFIG", &dir);
        let action = std::thread::spawn(|| execute(Web::Open("https://example.com".into()), &[]));
        let started = Instant::now();
        // A busy machine (the ARM one of GitHub) may take a while to start it.
        while PID.load(std::sync::atomic::Ordering::SeqCst) == 0 && started.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let pid = PID.load(std::sync::atomic::Ordering::SeqCst);
        assert!(pid != 0, "{:?}", action.is_finished().then(|| action.join()));
        std::thread::sleep(Duration::from_millis(200));
        let start = Instant::now();
        end();
        assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
        assert!(action.join().unwrap().is_err());
        assert!(unsafe { libc::kill(pid as i32, 0) } != 0, "the browser still runs");
        std::env::remove_var("POKKO_NEST_BROWSER");
        std::env::remove_var("POKKO_NEST_CONFIG");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A browser that answers each request with what `respond` says, and whose events the test can send.
    #[cfg(unix)]
    fn fake(respond: impl Fn(&Value) -> Vec<Value> + Send + 'static) -> (Chrome, std::sync::mpsc::Sender<Value>) {
        use std::io::{BufRead, BufReader};
        use std::os::fd::FromRawFd;
        let mut ends = [0i32; 2];
        assert_eq!(unsafe { libc::pipe(ends.as_mut_ptr()) }, 0);
        let (send, messages) = std::sync::mpsc::channel();
        let events = send.clone();
        let requests = unsafe { std::fs::File::from_raw_fd(ends[0]) };
        std::thread::spawn(move || {
            let mut reader = BufReader::new(requests);
            let mut buffer = Vec::new();
            while reader.read_until(0, &mut buffer).is_ok_and(|n| n > 0) {
                buffer.pop();
                for message in respond(&serde_json::from_slice(&buffer).unwrap()) {
                    let _ = send.send(message);
                }
                buffer.clear();
            }
        });
        let chrome = Chrome {
            child: std::process::Command::new("true").spawn().unwrap(),
            input: unsafe { std::fs::File::from_raw_fd(ends[1]) },
            messages,
            last_id: 0,
            tab: "T".into(),
            session: "S".into(),
            opened: None,
            elements: Vec::new(),
            url: String::new(),
            recording: None,
            recorded: Vec::new(),
            said: Vec::new(),
            dialog: None,
            quiet: false,
        };
        (chrome, events)
    }

    fn opening(kind: &str, text: &str) -> Value {
        json!({ "method": "Page.javascriptDialogOpening", "sessionId": "S", "params": { "type": kind, "message": text } })
    }

    #[test]
    #[cfg(unix)]
    fn a_message_of_the_page_is_closed_and_told() {
        // The page shows a message while it is read; once it is closed, the answer comes.
        let waiting = Mutex::new(None);
        let (mut chrome, _) = fake(move |request| match request["method"].as_str() {
            Some("Runtime.evaluate") => {
                *waiting.lock().unwrap() = Some(request["id"].clone());
                vec![opening("alert", "Bienvenue !")]
            }
            Some("Page.handleJavaScriptDialog") => vec![json!({ "id": waiting.lock().unwrap().take(), "result": { "result": { "value": 1 } } })],
            _ => vec![],
        });
        let start = Instant::now();
        assert_eq!(chrome.evaluate("1".into()), Ok(json!(1)));
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(chrome.said, ["Bienvenue !"]);
    }

    #[test]
    #[cfg(unix)]
    fn a_question_of_the_page_is_left_to_the_user() {
        let closed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = closed.clone();
        let (mut chrome, events) = fake(move |request| match request["method"].as_str() {
            Some("Runtime.evaluate") => vec![opening("confirm", "Supprimer le compte ?")],
            Some("Page.handleJavaScriptDialog") => {
                seen.store(true, std::sync::atomic::Ordering::SeqCst);
                vec![]
            }
            _ => vec![],
        });
        let start = Instant::now();
        let error = chrome.evaluate("1".into()).unwrap_err();
        assert!(error.contains("Supprimer le compte ?") && error.contains("utilisateur"), "{error}");
        assert!(start.elapsed() < Duration::from_secs(2));
        // Still open: the next action says so at once. Answered by the user: free again.
        assert!(chrome.answer().is_some());
        events.send(json!({ "method": "Page.javascriptDialogClosed", "sessionId": "S", "params": {} })).unwrap();
        let message = chrome.messages.recv().unwrap();
        assert!(chrome.dialog(&message).is_none() && chrome.answer().is_none());
        std::thread::sleep(Duration::from_millis(100));
        assert!(!closed.load(std::sync::atomic::Ordering::SeqCst), "never answered for the user");
    }

    #[test]
    #[cfg(unix)]
    fn a_message_is_left_alone_while_the_user_may_be_looking() {
        let (mut chrome, _) = fake(|_| vec![]);
        chrome.quiet = true;
        assert!(chrome.dialog(&opening("alert", "Code envoyé")).is_some());
        assert!(chrome.said.is_empty());
        // The Pok carries on: closed then.
        chrome.quiet = false;
        assert!(chrome.answer().is_none());
        assert_eq!(chrome.said, ["Code envoyé"]);
        // A message of another tab is not ours.
        assert!(chrome.dialog(&json!({ "method": "Page.javascriptDialogOpening", "sessionId": "other", "params": { "type": "confirm" } })).is_none());
    }

    #[test]
    fn a_long_text_is_written_whole_or_not_at_all() {
        let letter = "Madame, Monsieur, ".repeat(300);
        let typed = Web::parse("web_type", &json!({ "ref": 1, "text": letter }), Path::new("/")).unwrap();
        assert!(matches!(typed, Web::Type { text, .. } if text == letter));
        let filled = Web::parse("web_fill", &json!({ "fields": { "Message": letter } }), Path::new("/")).unwrap();
        assert!(matches!(filled, Web::Fill { fields, .. } if fields[0].1 == letter));
        let huge = "x".repeat(20_001);
        assert!(Web::parse("web_type", &json!({ "ref": 1, "text": huge }), Path::new("/")).is_err());
        assert!(Web::parse("web_fill", &json!({ "fields": { "Message": huge } }), Path::new("/")).is_err());
    }

    #[test]
    fn an_unknown_element_counts_as_sensitive() {
        assert!(Web::parse("web_click", &json!({ "ref": 999 }), Path::new("/")).unwrap().sensitive());
    }
}
