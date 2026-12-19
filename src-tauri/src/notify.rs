//! Telling the user when a Pok waits for them and the window is not in front: a system
//! notification, and a click on it brings the window back, where the request is. Nothing for what
//! is done without asking.
//!
//! The words are French here; the page sends its English ones (`ui/en.js`), so the tray and the
//! notifications speak the language chosen in the app.

use crate::Shared;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;

static APP: OnceLock<AppHandle> = OnceLock::new();
static WORDS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
/// The last notification and when: the same one is not shown twice in a row.
static LAST: Mutex<Option<(String, Instant)>> = Mutex::new(None);
/// The instance the last notification is about: a click shows that one.
static ABOUT: Mutex<Option<u64>> = Mutex::new(None);

pub fn start(app: &AppHandle) {
    let _ = APP.set(app.clone());
    let handle = app.clone();
    let _ = app.notification().on_action(move |performed| {
        if performed.action_id() == "tap" {
            crate::bring_to_front(&handle);
            let about = ABOUT.lock().unwrap_or_else(|p| p.into_inner()).take();
            let shared = handle.state::<Shared>().inner().clone();
            if let Some(id) = about.filter(|id| shared.config().shown().is_some_and(|p| p.id != *id)) {
                let handle = handle.clone();
                std::thread::spawn(move || crate::open(&handle, &shared, id));
            }
        }
    });
}

pub fn app() -> Option<&'static AppHandle> {
    APP.get()
}

/// The words of the language chosen in the app (none for French).
pub fn set_words(words: HashMap<String, String>) {
    *WORDS.lock().unwrap_or_else(|p| p.into_inner()) = Some(words);
    crate::tray::refresh();
}

/// A French sentence in the chosen language. `{0}`, `{1}` stand for names or numbers.
pub fn tr(text: &str) -> String {
    let guard = WORDS.lock().unwrap_or_else(|p| p.into_inner());
    let Some(words) = guard.as_ref() else { return text.into() };
    translate(words, text)
}

fn translate(words: &HashMap<String, String>, text: &str) -> String {
    if let Some(found) = words.get(text) {
        return found.clone();
    }
    // Sentences with a hole, the most precise first.
    let mut patterns: Vec<(&String, &String)> = words.iter().filter(|(k, _)| k.contains("{0}")).collect();
    patterns.sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
    for (key, to) in patterns {
        if let Some(holes) = holes(key, text) {
            let mut out = to.clone();
            for (n, hole) in holes.iter().enumerate() {
                out = out.replace(&format!("{{{n}}}"), hole);
            }
            return out;
        }
    }
    text.into()
}

/// What fills the holes of `pattern` to give `text`, if it does.
fn holes(pattern: &str, text: &str) -> Option<Vec<String>> {
    let mut pieces = Vec::new();
    let mut rest = pattern;
    while let Some(start) = rest.find('{') {
        let end = rest[start..].find('}')? + start;
        pieces.push(&rest[..start]);
        rest = &rest[end + 1..];
    }
    pieces.push(rest);
    let mut text = text.strip_prefix(pieces[0])?;
    let mut found = Vec::new();
    for (i, piece) in pieces.iter().enumerate().skip(1) {
        let at = if i == pieces.len() - 1 {
            if !text.ends_with(piece) || text.len() == piece.len() {
                return None;
            }
            text.len() - piece.len()
        } else {
            // The shortest hole, like `([\s\S]+?)`.
            text.char_indices().skip(1).map(|(n, _)| n).find(|&n| text[n..].starts_with(piece))?
        };
        found.push(text[..at].to_string());
        text = &text[at + piece.len()..];
    }
    Some(found)
}

/// Is the user looking at the app right now?
fn looking(app: &AppHandle) -> bool {
    app.webview_windows().values().any(|w| w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false) && !w.is_minimized().unwrap_or(false))
}

fn show(shared: &Shared, id: u64, title: String, body: String) {
    let Some(app) = APP.get() else { return };
    // Looking at another Open-Pokko: the request is not under their eyes.
    if looking(app) && shared.config().shown().is_some_and(|p| p.id == id) {
        return;
    }
    {
        let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
        let key = format!("{title}\n{body}");
        if last.as_ref().is_some_and(|(k, at)| *k == key && at.elapsed() < Duration::from_secs(20)) {
            return;
        }
        *last = Some((key, Instant::now()));
    }
    *ABOUT.lock().unwrap_or_else(|p| p.into_inner()) = Some(id);
    let _ = app.notification().builder().title(title).body(body).show();
}

/// The Pok's name, with its instance when there are several.
fn named(shared: &Shared, id: u64, who: &str) -> String {
    let config = shared.config();
    match config.place(id).filter(|_| config.places.len() > 1) {
        Some(place) => format!("{} ({})", tr(who), place.host()),
        None => tr(who),
    }
}

/// A Pok needs the user's yes, in the conversation.
pub fn ask(shared: &Shared, id: u64, who: &str, what: &str) {
    show(shared, id, tr("{0} te demande une autorisation").replace("{0}", &named(shared, id, who)), tr(what));
}

/// A Pok waits for the user in its browser: a captcha, a code, a password.
pub fn help(shared: &Shared, id: u64, who: &str) {
    show(shared, id, tr("{0} a besoin de toi").replace("{0}", &named(shared, id, who)), tr("Fais-le dans la fenêtre du navigateur, puis clique sur « C’est fait » dans la conversation."));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_with_holes_are_translated() {
        let words: HashMap<String, String> = [
            ("Toi", "You"),
            ("Lire {0}", "Read {0}"),
            ("Clic en {0}, {1}", "Click at {0}, {1}"),
            ("Navigateur : {0}", "Browser: {0}"),
            ("Navigateur : cliquer sur « {0} »", "Browser: click “{0}”"),
        ]
        .into_iter()
        .map(|(a, b)| (a.into(), b.into()))
        .collect();
        assert_eq!(translate(&words, "Toi"), "You");
        assert_eq!(translate(&words, "Lire /home/sam/a.txt"), "Read /home/sam/a.txt");
        assert_eq!(translate(&words, "Clic en 10, 20"), "Click at 10, 20");
        // The most precise sentence wins.
        assert_eq!(translate(&words, "Navigateur : cliquer sur « OK »"), "Browser: click “OK”");
        assert_eq!(translate(&words, "Navigateur : lire"), "Browser: lire");
        // Looks like it, but isn't.
        assert_eq!(translate(&words, "Lire"), "Lire");
        assert_eq!(translate(&HashMap::new(), "Toi"), "Toi");
    }
}
