//! The screen as text, for models that don't see images: what is written where (Tesseract, when it
//! is installed), a click on a word, and the applications by their name. The same jobs as in a burrow,
//! with the same answers, but on the user's own desktop: only with "Mouse and keyboard" on.

// The menu of applications is read on Linux only.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use crate::input::{Input, LEFT};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Debug, PartialEq)]
pub enum Screen {
    /// The text on the screen, line by line with its position, and the windows.
    Read,
    /// Clicks on a text seen on the screen. `nth`: which one, when it appears several times (1 = first).
    ClickText { text: String, nth: usize, double: bool },
    /// Opens, brings forward or closes an application, or lists the windows.
    App { action: String, name: String },
}

/// A line of text on the screen: its words, with their box in pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub text: String,
    pub words: Vec<(String, i64, i64, i64, i64)>,
}

const NO_OCR: &str = "Pour lire l'écran en texte, installe Tesseract sur cet ordinateur (paquet « tesseract » et sa langue, ex. « tesseract-data-fra » ou « tesseract-ocr-fra »), puis réessaie.";

impl Screen {
    pub fn parse(kind: &str, args: &Value) -> Result<Screen, String> {
        let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string();
        match kind {
            "screen_read" => Ok(Screen::Read),
            "click_text" => {
                let wanted = text("text");
                if wanted.is_empty() {
                    return Err("Il manque le texte sur lequel cliquer.".into());
                }
                let nth = args.get("nth").and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok())).unwrap_or(1).max(1) as usize;
                Ok(Screen::ClickText { text: wanted.chars().take(100).collect(), nth, double: args["double"] == true })
            }
            "app" => {
                let action = text("action");
                let name = text("name").to_lowercase();
                if !["open", "focus", "close", "list"].contains(&action.as_str()) {
                    return Err("action : open, focus, close ou list.".into());
                }
                // A name, never a command: no path, no arguments.
                if action != "list" && (name.is_empty() || name.len() > 60 || !name.chars().all(|c| c.is_alphanumeric() || " ._-".contains(c)) || name.split_whitespace().any(|w| w.starts_with('-'))) {
                    return Err("Il faut le nom de l'application, ex. firefox.".into());
                }
                Ok(Screen::App { action, name })
            }
            other => Err(format!("Action inconnue : {other}.")),
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Screen::Read => "Écran : lire le texte".into(),
            Screen::ClickText { text, .. } => format!("Écran : cliquer sur « {text} »"),
            Screen::App { action, name } => match action.as_str() {
                "open" => format!("Application : ouvrir {name}"),
                "focus" => format!("Application : mettre au premier plan {name}"),
                "close" => format!("Application : fermer {name}"),
                _ => "Application : lister les fenêtres".into(),
            },
        }
    }

    /// Needs the screen, so the "Mouse and keyboard" switch.
    pub fn needs_control(&self) -> bool {
        matches!(self, Screen::Read | Screen::ClickText { .. })
    }

    pub fn execute(self) -> Result<Value, String> {
        match self {
            Screen::Read => {
                let seen = read()?;
                Ok(json!({ "lines": shown(&seen.lines), "windows": windows(), "image": seen.image, "width": seen.width, "height": seen.height }))
            }
            Screen::ClickText { text, nth, double } => {
                let seen = read()?;
                let spots = find(&seen.lines, &text);
                let Some(&(x, y)) = spots.get(nth - 1) else {
                    let visible: Vec<String> = seen.lines.iter().map(|l| l.text.clone()).take(60).collect();
                    return Err(if spots.is_empty() {
                        format!("« {text} » n'est pas à l'écran. Textes visibles : {}", visible.join(" | "))
                    } else {
                        format!("« {text} » n'apparaît que {} fois.", spots.len())
                    });
                };
                let click = Input::Click { x: x as f64, y: y as f64, button: LEFT, double };
                tauri::async_runtime::block_on(crate::control::perform(&click))?;
                std::thread::sleep(Duration::from_millis(1200));
                let after = read().ok();
                let mut answer = json!({ "output": format!("Cliqué sur « {text} » ({x}, {y})."), "others": spots.len() - 1, "lines": after.as_ref().map(|a| shown(&a.lines)).unwrap_or_default(), "windows": windows() });
                if let Some(after) = after {
                    answer["image"] = after.image.into();
                }
                Ok(answer)
            }
            Screen::App { action, name } => app(&action, &name),
        }
    }
}

/// The screen once read: its lines in the coordinates of the picture the Pok gets, and that picture.
struct Seen {
    lines: Vec<Line>,
    image: String,
    width: u32,
    height: u32,
}

/// Tesseract, if it is installed.
fn tesseract() -> Option<PathBuf> {
    let name = if cfg!(windows) { "tesseract.exe" } else { "tesseract" };
    let folders: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    folders.into_iter().map(|f| f.join(name)).chain([PathBuf::from(r"C:\Program Files\Tesseract-OCR\tesseract.exe")]).find(|p| p.is_file())
}

/// French and English when they are there, else whatever is.
fn languages(program: &Path) -> String {
    let out = Command::new(program).arg("--list-langs").output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let have: Vec<&str> = out.lines().skip(1).map(str::trim).collect();
    let chosen: Vec<&str> = ["fra", "eng"].into_iter().filter(|l| have.contains(l)).collect();
    if chosen.is_empty() {
        "eng".into()
    } else {
        chosen.join("+")
    }
}

/// Reads the screen: a screenshot, enlarged twice when it is small (Tesseract reads small screen text
/// much better), then words with their boxes, brought back to the picture the Pok gets (the one
/// `computer_click` also uses).
fn read() -> Result<Seen, String> {
    let program = tesseract().ok_or(NO_OCR)?;
    let png = crate::actions::screenshot()?;
    let (image, width, height) = crate::control::picture(&png)?;
    let full = image::load_from_memory(&png).map_err(|e| format!("Capture illisible : {e}"))?;
    let factor = if full.width() <= 1920 { 2 } else { 1 };
    let big = if factor == 2 { full.resize(full.width() * 2, full.height() * 2, image::imageops::FilterType::Triangle) } else { full.clone() };
    let (file, path) = picture_file().map_err(|e| format!("Capture illisible : {e}"))?;
    let saved = big.write_to(&mut std::io::BufWriter::new(file), image::ImageFormat::Png);
    let file = path;
    saved.map_err(|e| {
        let _ = std::fs::remove_file(&file);
        format!("Capture illisible : {e}")
    })?;
    let out = Command::new(&program)
        .arg(&file)
        .args(["-", "-l", &languages(&program), "--psm", "11", "-c", "tessedit_create_tsv=1"])
        .stdin(Stdio::null())
        .output();
    // The picture may show something private: never leave it behind.
    let _ = std::fs::remove_file(&file);
    let out = out.map_err(|e| format!("Lecture de l'écran impossible : {e}"))?;
    let scale = full.width() as f64 * factor as f64 / width as f64;
    let mut found = lines(&String::from_utf8_lossy(&out.stdout));
    for line in &mut found {
        for word in &mut line.words {
            let s = |v: i64| (v as f64 / scale).round() as i64;
            (word.1, word.2, word.3, word.4) = (s(word.1), s(word.2), s(word.3), s(word.4));
        }
    }
    Ok(Seen { lines: found, image, width, height })
}

/// A new file for the picture, readable only by this user: several Poks may read the screen at once,
/// and the temporary folder is shared with the other users of the computer.
fn picture_file() -> std::io::Result<(std::fs::File, PathBuf)> {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("pokko-nest-screen-{}-{n}.png", std::process::id()));
    Ok((options.open(&path)?, path))
}

/// Tesseract's table → lines of words, top to bottom.
pub fn lines(tsv: &str) -> Vec<Line> {
    let mut groups: Vec<((i64, i64, i64), Line)> = Vec::new();
    for row in tsv.lines().skip(1) {
        let cols: Vec<&str> = row.split('\t').collect();
        if cols.len() < 12 || cols[0] != "5" {
            continue;
        }
        let word = cols[11].trim();
        let conf: f64 = cols[10].parse().unwrap_or(-1.0);
        if word.is_empty() || conf < 30.0 {
            continue;
        }
        let n = |i: usize| cols[i].parse::<i64>().unwrap_or(0);
        let key = (n(2), n(3), n(4));
        let entry = (word.to_string(), n(6), n(7), n(8), n(9));
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, line)) => line.words.push(entry),
            None => groups.push((key, Line { text: String::new(), words: vec![entry] })),
        }
    }
    let mut out: Vec<Line> = groups
        .into_iter()
        .map(|(_, mut l)| {
            l.text = l.words.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(" ");
            l
        })
        .collect();
    out.sort_by_key(|l| (l.words[0].2 / 10, l.words[0].1));
    out
}

fn shown(lines: &[Line]) -> Vec<String> {
    lines
        .iter()
        .take(150)
        .map(|l| {
            let (x, y) = center(&l.words);
            format!("« {} » ({x}, {y})", l.text)
        })
        .collect()
}

fn center(words: &[(String, i64, i64, i64, i64)]) -> (i64, i64) {
    let left = words.iter().map(|w| w.1).min().unwrap_or(0);
    let top = words.iter().map(|w| w.2).min().unwrap_or(0);
    let right = words.iter().map(|w| w.1 + w.3).max().unwrap_or(0);
    let bottom = words.iter().map(|w| w.2 + w.4).max().unwrap_or(0);
    ((left + right) / 2, (top + bottom) / 2)
}

fn simple(text: &str) -> String {
    text.to_lowercase().chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).collect()
}

/// Where a text is on the screen: the exact words first, then lines that contain it.
pub fn find(lines: &[Line], wanted: &str) -> Vec<(i64, i64)> {
    let target: Vec<String> = simple(wanted).split_whitespace().map(str::to_string).collect();
    if target.is_empty() {
        return Vec::new();
    }
    let mut exact = Vec::new();
    let mut partial = Vec::new();
    for line in lines {
        let words: Vec<String> = line.words.iter().map(|w| simple(&w.0)).collect();
        for start in 0..words.len() {
            if start + target.len() > words.len() {
                break;
            }
            let span = &words[start..start + target.len()];
            if span.iter().zip(&target).all(|(a, b)| a == b) {
                exact.push(center(&line.words[start..start + target.len()]));
            } else if span.iter().zip(&target).all(|(a, b)| a.contains(b.as_str())) {
                partial.push(center(&line.words[start..start + target.len()]));
            }
        }
    }
    if exact.is_empty() {
        partial
    } else {
        exact
    }
}

fn found(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

/// The open windows, the one in front first. Only where the desktop tells (X11 with wmctrl):
/// Wayland keeps the list to itself.
pub fn windows() -> Vec<Value> {
    if !cfg!(target_os = "linux") || !found("wmctrl") {
        return Vec::new();
    }
    let active = Command::new("xdotool").arg("getactivewindow").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).and_then(|id| id.parse::<u64>().ok());
    let out = Command::new("wmctrl").arg("-l").output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let mut list: Vec<Value> = out
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, char::is_whitespace).filter(|p| !p.is_empty());
            let id = u64::from_str_radix(parts.next()?.trim_start_matches("0x"), 16).ok()?;
            let title = line.split_whitespace().skip(3).collect::<Vec<_>>().join(" ");
            (!title.is_empty()).then(|| json!({ "title": title, "front": Some(id) == active }))
        })
        .collect();
    list.sort_by_key(|w| w["front"] != true);
    list
}

/// An application of the menu (a `.desktop` file): its file and its name.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub file: PathBuf,
    pub name: String,
    /// Other names it answers to: the file's own name, the generic name, keywords.
    pub also: Vec<String>,
}

/// Reads one `.desktop` file. Hidden ones and those that aren't applications don't count.
pub fn entry(file: &Path, content: &str) -> Option<Entry> {
    let mut inside = false;
    let (mut name, mut localized, mut also) = (None, None, Vec::new());
    let lang = std::env::var("LANG").unwrap_or_default();
    let lang = lang.split(['_', '.']).next().unwrap_or("");
    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[Desktop Entry]";
            continue;
        }
        if !inside {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "Type" if value != "Application" => return None,
            "NoDisplay" | "Hidden" if value == "true" => return None,
            "Name" => name = Some(value.to_string()),
            "GenericName" | "Keywords" => also.extend(value.split(';').map(str::trim).filter(|v| !v.is_empty()).map(str::to_string)),
            _ if !lang.is_empty() && key == format!("Name[{lang}]") => localized = Some(value.to_string()),
            _ if !lang.is_empty() && (key == format!("GenericName[{lang}]") || key == format!("Keywords[{lang}]")) => {
                also.extend(value.split(';').map(str::trim).filter(|v| !v.is_empty()).map(str::to_string))
            }
            _ => {}
        }
    }
    let name = name?;
    let stem = file.file_stem()?.to_string_lossy().to_string();
    // `org.mozilla.firefox` answers to `firefox`.
    also.push(stem.rsplit('.').next().unwrap_or(&stem).to_string());
    also.push(stem);
    if let Some(local) = localized {
        also.push(name.clone());
        return Some(Entry { file: file.into(), name: local, also });
    }
    Some(Entry { file: file.into(), name, also })
}

/// Every application of the menu, the user's own first.
fn installed() -> Vec<Entry> {
    let home = dirs::home_dir().unwrap_or_default();
    let data_home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
    let data_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    let mut folders = vec![data_home];
    folders.extend(data_dirs.split(':').filter(|d| !d.is_empty()).map(PathBuf::from));
    folders.extend([home.join(".local/share/flatpak/exports/share"), "/var/lib/flatpak/exports/share".into(), "/var/lib/snapd/desktop".into()]);
    let mut seen = std::collections::HashSet::new();
    let mut all = Vec::new();
    for folder in folders {
        let Ok(files) = std::fs::read_dir(folder.join("applications")) else { continue };
        for file in files.filter_map(Result::ok).map(|f| f.path()) {
            let id = file.file_name().map(|n| n.to_owned());
            if file.extension().is_some_and(|e| e == "desktop") && seen.insert(id) {
                if let Some(found) = std::fs::read_to_string(&file).ok().and_then(|c| entry(&file, &c)) {
                    all.push(found);
                }
            }
        }
    }
    all
}

/// The application a name means: the same name first, then another name it has, then a name that contains it.
pub fn pick<'a>(apps: &'a [Entry], wanted: &str) -> Option<&'a Entry> {
    let want = simple(wanted);
    let same = |a: &str| simple(a) == want;
    apps.iter()
        .find(|a| same(&a.name))
        .or_else(|| apps.iter().find(|a| a.also.iter().any(|n| same(n))))
        .or_else(|| apps.iter().find(|a| simple(&a.name).contains(&want)))
}

fn launch(entry: &Entry) -> Result<(), String> {
    let id = entry.file.file_name().unwrap_or_default().to_string_lossy().to_string();
    let tries: [(&str, Vec<String>); 2] = [("gio", vec!["launch".into(), entry.file.to_string_lossy().into()]), ("gtk-launch", vec![id])];
    for (program, args) in tries {
        if !found(program) {
            continue;
        }
        let mut command = Command::new(program);
        command.args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        crate::actions::plain_env(&mut command);
        if command.status().is_ok_and(|s| s.success()) {
            return Ok(());
        }
    }
    Err(format!("« {} » ne s'est pas ouvert.", entry.name))
}

#[cfg(target_os = "linux")]
fn app(action: &str, name: &str) -> Result<Value, String> {
    if action == "list" {
        let mut names: Vec<String> = installed().into_iter().map(|a| a.name).collect();
        names.sort();
        names.dedup();
        names.truncate(120);
        let windows = windows();
        let note = if windows.is_empty() { "Ce bureau ne donne pas la liste des fenêtres. Voici les applications installées." } else { "Les fenêtres ouvertes, et les applications installées." };
        return Ok(json!({ "output": note, "windows": windows, "apps": names }));
    }
    if action == "close" {
        if !found("wmctrl") {
            return Err("Sur ce bureau, je ne sais pas fermer une fenêtre. Demande à l'utilisateur de la fermer.".into());
        }
        // Closed like a person would: the program saves what it has to.
        let done = Command::new("wmctrl").args(["-c", name]).status().is_ok_and(|s| s.success());
        if !done {
            return Err(format!("Aucune fenêtre « {name} » ouverte."));
        }
        std::thread::sleep(Duration::from_secs(2));
        return Ok(json!({ "output": format!("{name} est fermé."), "windows": windows() }));
    }
    // On X11, a window already open comes forward.
    if action == "focus" && found("wmctrl") && Command::new("wmctrl").args(["-a", name]).status().is_ok_and(|s| s.success()) {
        return Ok(json!({ "output": format!("{name} est devant."), "windows": windows() }));
    }
    let apps = installed();
    let chosen = pick(&apps, name).ok_or_else(|| {
        let mut some: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
        some.sort();
        some.truncate(40);
        format!("Aucune application « {name} » sur cet ordinateur. Installées, entre autres : {}.", some.join(", "))
    })?;
    // Opening an application that is already running brings it forward.
    launch(chosen)?;
    std::thread::sleep(Duration::from_secs(3));
    let done = if action == "focus" { "est devant" } else { "est ouvert" };
    Ok(json!({ "output": format!("{} {done}.", chosen.name), "windows": windows() }))
}

#[cfg(target_os = "macos")]
fn app(action: &str, name: &str) -> Result<Value, String> {
    match action {
        "list" => Err("Sur macOS, la liste des fenêtres n'est pas encore disponible. Ouvre l'application par son nom.".into()),
        // `open -a` opens it, or brings it forward when it is already running.
        "open" | "focus" => {
            let done = Command::new("open").args(["-a", name]).status().is_ok_and(|s| s.success());
            if !done {
                return Err(format!("Aucune application « {name} » sur cet ordinateur."));
            }
            std::thread::sleep(Duration::from_secs(3));
            Ok(json!({ "output": format!("{name} est ouvert."), "windows": [] }))
        }
        _ => {
            let done = Command::new("osascript").args(["-e", &format!("quit app \"{name}\"")]).status().is_ok_and(|s| s.success());
            if !done {
                return Err(format!("Aucune application « {name} » ouverte."));
            }
            Ok(json!({ "output": format!("{name} est fermé."), "windows": [] }))
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn app(_action: &str, _name: &str) -> Result<Value, String> {
    Err("Ouvrir une application par son nom n'est pas encore disponible sur ce système.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TSV: &str = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext
5\t1\t1\t1\t1\t1\t100\t50\t60\t20\t95\tSign
5\t1\t1\t1\t1\t2\t170\t50\t30\t20\t95\tin
5\t1\t2\t1\t1\t1\t700\t470\t50\t20\t91\tNext
5\t1\t3\t1\t1\t1\t600\t470\t50\t20\t90\tBack
5\t1\t4\t1\t1\t1\t10\t10\t50\t20\t12\tnoise";

    #[test]
    fn the_screen_is_read_as_lines_and_a_text_is_found() {
        let lines = lines(TSV);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert_eq!(lines[0].text, "Sign in");
        assert_eq!(find(&lines, "next"), vec![(725, 480)]);
        assert_eq!(find(&lines, "Sign in"), vec![(150, 60)]);
        // Looks like it, but isn't there.
        assert!(find(&lines, "Cancel").is_empty());
        assert!(find(&lines, "noise").is_empty(), "a word read with low confidence is not on the screen");
    }

    #[test]
    fn each_reading_of_the_screen_has_its_own_private_picture() {
        let (_, first) = picture_file().unwrap();
        let (_, second) = picture_file().unwrap();
        assert_ne!(first, second);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&first).unwrap().permissions().mode() & 0o777, 0o600);
        }
        for file in [first, second] {
            std::fs::remove_file(file).unwrap();
        }
    }

    #[test]
    fn only_known_actions_and_plain_names() {
        assert!(Screen::parse("app", &json!({ "action": "open", "name": "Firefox" })).is_ok());
        assert!(Screen::parse("app", &json!({ "action": "open", "name": "Éditeur de texte" })).is_ok());
        for bad in ["rm -rf /;", "/usr/bin/sh", "firefox --new-tab x", "a/b", ""] {
            assert!(Screen::parse("app", &json!({ "action": "open", "name": bad })).is_err(), "{bad}");
        }
        assert!(Screen::parse("app", &json!({ "action": "delete", "name": "x" })).is_err());
        assert!(Screen::parse("app", &json!({ "action": "list" })).is_ok());
        assert!(Screen::parse("click_text", &json!({})).is_err());
        assert_eq!(Screen::parse("click_text", &json!({ "text": "OK", "nth": "2" })), Ok(Screen::ClickText { text: "OK".into(), nth: 2, double: false }));
    }

    #[test]
    fn applications_are_found_by_the_names_people_use() {
        let firefox = entry(Path::new("/usr/share/applications/org.mozilla.firefox.desktop"), "[Desktop Entry]\nType=Application\nName=Firefox\nGenericName=Web Browser\nExec=firefox %u\n").unwrap();
        let files = entry(Path::new("/usr/share/applications/org.gnome.Nautilus.desktop"), "[Desktop Entry]\nName=Files\nKeywords=folder;manager;\nExec=nautilus\n[Desktop Action new]\nName=New Window\n").unwrap();
        let hidden = entry(Path::new("/x/hidden.desktop"), "[Desktop Entry]\nName=Hidden\nNoDisplay=true\n");
        assert!(hidden.is_none());
        assert!(entry(Path::new("/x/link.desktop"), "[Desktop Entry]\nType=Link\nName=Site\n").is_none());
        let apps = vec![firefox, files];
        assert_eq!(pick(&apps, "firefox").map(|a| a.name.as_str()), Some("Firefox"));
        assert_eq!(pick(&apps, "nautilus").map(|a| a.name.as_str()), Some("Files"));
        assert_eq!(pick(&apps, "web browser").map(|a| a.name.as_str()), Some("Firefox"));
        // An action of the application is not its name.
        assert_eq!(pick(&apps, "new window"), None);
        assert_eq!(pick(&apps, "thunderbird"), None);
    }
}
