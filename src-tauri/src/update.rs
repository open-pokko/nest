//! New versions: Nest looks for one a little after it starts, then every few hours, and asks before
//! installing it. The file it downloads must carry the signature of our release key (the public half
//! is in `tauri.conf.json`), so nobody else can push an update.
//!
//! On Linux only the AppImage can replace itself; a .deb install is pointed to the download page.

use crate::notify::tr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::AppHandle;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_updater::{Update, UpdaterExt};

const FIRST_LOOK: Duration = Duration::from_secs(20);
const EVERY: Duration = Duration::from_secs(6 * 3600);
const PAGE: &str = "https://github.com/open-pokko/nest/releases/latest";

/// The version found and not installed yet: the tray offers it.
static FOUND: Mutex<Option<String>> = Mutex::new(None);
/// The version the user already said "later" to: not asked again on its own.
static DECLINED: Mutex<Option<String>> = Mutex::new(None);
/// One question at a time.
static BUSY: AtomicBool = AtomicBool::new(false);

pub fn found() -> Option<String> {
    FOUND.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

pub fn start(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_LOOK);
        loop {
            tauri::async_runtime::block_on(check(&app, false));
            std::thread::sleep(EVERY);
        }
    });
}

/// `asked`: the user clicked in the tray, so they hear back even when there is nothing new.
pub async fn check(app: &AppHandle, asked: bool) {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let found = match app.updater() {
        Ok(updater) => updater.check().await.map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    match found {
        Ok(Some(update)) => {
            *FOUND.lock().unwrap_or_else(|p| p.into_inner()) = Some(update.version.clone());
            crate::tray::refresh();
            let declined = DECLINED.lock().unwrap_or_else(|p| p.into_inner()).as_deref() == Some(update.version.as_str());
            if asked || !declined {
                propose(app, update).await;
            }
        }
        Ok(None) if asked => say(app, &tr("Pokko Nest est à jour ({0}).").replace("{0}", &app.package_info().version.to_string())),
        Err(error) if asked => say(app, &tr("Impossible de chercher une mise à jour : {0}").replace("{0}", &error)),
        _ => {}
    }
    BUSY.store(false, Ordering::SeqCst);
}

/// An AppImage replaces itself; anything else on Linux was installed by the system.
fn can_install() -> bool {
    !cfg!(target_os = "linux") || std::env::var_os("APPIMAGE").is_some()
}

async fn propose(app: &AppHandle, update: Update) {
    let current = app.package_info().version.to_string();
    let text = tr("Pokko Nest {0} est disponible (tu as la {1}).").replace("{0}", &update.version).replace("{1}", &current);
    let (yes, text) = if can_install() {
        (tr("Mettre à jour"), format!("{text}\n\n{}", tr("Nest redémarre tout seul une fois installé.")))
    } else {
        (tr("Ouvrir la page"), format!("{text}\n\n{}", tr("Télécharge-la depuis la page des versions.")))
    };
    let answer = ask(app, &text, yes, tr("Plus tard")).await;
    if !answer {
        *DECLINED.lock().unwrap_or_else(|p| p.into_inner()) = Some(update.version.clone());
        return;
    }
    if !can_install() {
        open_page();
        return;
    }
    match update.download_and_install(|_, _| {}, || {}).await {
        Ok(()) => {
            crate::before_exit();
            app.restart();
        }
        Err(error) => say(app, &tr("La mise à jour a échoué : {0}").replace("{0}", &error.to_string())),
    }
}

async fn ask(app: &AppHandle, text: &str, yes: String, no: String) -> bool {
    let (send, receive) = std::sync::mpsc::channel();
    app.dialog()
        .message(text)
        .title(tr("Mise à jour"))
        .kind(MessageDialogKind::Info)
        .buttons(MessageDialogButtons::OkCancelCustom(yes, no))
        .show(move |answer| {
            let _ = send.send(answer);
        });
    tauri::async_runtime::spawn_blocking(move || receive.recv().unwrap_or(false)).await.unwrap_or(false)
}

fn say(app: &AppHandle, text: &str) {
    app.dialog().message(text).title(tr("Mise à jour")).kind(MessageDialogKind::Info).show(|_| {});
}

fn open_page() {
    let program = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let _ = std::process::Command::new(program).arg(PAGE).spawn();
}
