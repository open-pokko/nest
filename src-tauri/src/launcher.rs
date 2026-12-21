//! The small window of the start: it looks for a new version, installs it, then gives way to the app.
//! Nothing here may keep Nest from opening: every wait has an end, and a failure only means that this
//! version opens. Started with the computer, Nest stays near the clock and this window is not shown.

use crate::{link, update, Shared};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

const LABEL: &str = "launcher";
/// The one of our pages (`--bg`).
pub const BACKGROUND: tauri::window::Color = tauri::window::Color(11, 11, 13, 255);
/// Long enough to be read, even when everything answers at once.
const SHORTEST: Duration = Duration::from_millis(1300);
/// A slow server: the main window shows by itself what it is waiting for.
const OPENING: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    Check,
    Download,
    Install,
    Open,
}

#[derive(Clone, Serialize)]
pub struct Progress {
    pub step: Step,
    pub version: String,
    /// Unknown when the server does not say how big the file is.
    pub percent: Option<u8>,
}

static PROGRESS: Mutex<Progress> = Mutex::new(Progress { step: Step::Check, version: String::new(), percent: None });
/// The launcher is there, the main window is still hidden.
static SHOWN: AtomicBool = AtomicBool::new(false);
/// Nest may still restart: no Pok gets work here before that is settled.
static HOLD: AtomicBool = AtomicBool::new(false);
/// The user would rather open Nest than wait for the download.
static SKIPPED: AtomicBool = AtomicBool::new(false);
/// The web interface is in the main window.
static LOADED: AtomicBool = AtomicBool::new(false);

pub fn say(step: Step, version: &str, percent: Option<u8>) {
    *PROGRESS.lock().unwrap_or_else(|p| p.into_inner()) = Progress { step, version: version.into(), percent };
}

pub fn holds() -> bool {
    HOLD.load(Ordering::SeqCst)
}

pub fn skipped() -> bool {
    SKIPPED.load(Ordering::Relaxed)
}

pub fn loaded() {
    LOADED.store(true, Ordering::Relaxed);
}

/// Nest is started again meanwhile: the launcher comes to the front, not the window it prepares.
pub fn window(app: &AppHandle) -> Option<WebviewWindow> {
    SHOWN.load(Ordering::SeqCst).then(|| app.get_webview_window(LABEL)).flatten()
}

#[tauri::command]
pub fn launching(window: WebviewWindow) -> Result<Progress, String> {
    crate::guard(&window)?;
    Ok(PROGRESS.lock().unwrap_or_else(|p| p.into_inner()).clone())
}

#[tauri::command]
pub fn skip_update(window: WebviewWindow) -> Result<(), String> {
    crate::guard(&window)?;
    SKIPPED.store(true, Ordering::Relaxed);
    Ok(())
}

/// Before the main window, which stays hidden until `run` is done.
pub fn show(app: &AppHandle) {
    HOLD.store(true, Ordering::SeqCst);
    SHOWN.store(true, Ordering::SeqCst);
    let made = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("launcher.html".into()))
        .title("Pokko Nest")
        .inner_size(300.0, 340.0)
        .resizable(false)
        .maximizable(false)
        .decorations(false)
        .center()
        // Not a white square while the page loads.
        .background_color(BACKGROUND)
        .on_navigation(crate::is_local)
        .build();
    // Without it, Nest still starts the same way.
    if let Err(error) = made {
        eprintln!("No launcher: {error}");
    }
}

/// `opened`: whether the instance answered, when there is one to show.
pub fn run(app: &AppHandle, shared: &Shared, opened: Option<Receiver<bool>>) {
    let app = app.clone();
    let shared = shared.clone();
    std::thread::spawn(move || {
        let start = Instant::now();
        // Does not come back when a new version is installed.
        let settled = update::at_launch(&app, &shared);
        HOLD.store(false, Ordering::SeqCst);
        link::listen(&shared);
        say(Step::Open, "", None);
        if let Some(opened) = opened {
            wait_for(opened, &LOADED, OPENING);
        }
        std::thread::sleep(SHORTEST.saturating_sub(start.elapsed()));
        let launcher = window(&app);
        SHOWN.store(false, Ordering::SeqCst);
        crate::bring_to_front(&app);
        if let Some(launcher) = launcher {
            let _ = launcher.destroy();
        }
        update::start(&app, settled);
    });
}

/// Until the interface is there, or it is known that it will not come.
fn wait_for(opened: Receiver<bool>, loaded: &AtomicBool, most: Duration) {
    let end = Instant::now() + most;
    if opened.recv_timeout(most) != Ok(true) {
        return;
    }
    while !loaded.load(Ordering::Relaxed) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn the_app_opens_whatever_the_server_does() {
        let took = |answer: Option<bool>, loaded: bool| {
            let (send, receive) = channel();
            if let Some(answer) = answer {
                send.send(answer).unwrap();
            }
            let start = Instant::now();
            wait_for(receive, &AtomicBool::new(loaded), Duration::from_millis(200));
            start.elapsed().as_millis()
        };
        assert!(took(Some(true), true) < 150);
        // Refused: the settings show at once, with the reason.
        assert!(took(Some(false), false) < 150);
        // No answer, or a page that never finishes: not for ever.
        assert!((190..1500).contains(&took(None, false)));
        assert!((190..1500).contains(&took(Some(true), false)));
    }
}
