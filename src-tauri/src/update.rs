//! New versions: the launcher installs one before Nest opens, while no Pok works here yet. Then Nest
//! looks for one every few hours, and asks before installing it. The file it downloads must carry the signature of our release key (the public half
//! is in `tauri.conf.json`), so nobody else can push an update.
//!
//! On Linux only the AppImage can replace itself; a .deb install is pointed to the download page.

use crate::launcher::{self, Step};
use crate::notify::tr;
use crate::Shared;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};
use tauri::AppHandle;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_updater::{Update, UpdaterExt};

const FIRST_LOOK: Duration = Duration::from_secs(20);
const EVERY: Duration = Duration::from_secs(6 * 3600);
/// GitHub is slow or out of reach: Nest opens, and looks again later.
const LAUNCH_LOOK: Duration = Duration::from_secs(5);
/// A download that no longer moves.
const STALLED: Duration = Duration::from_secs(15);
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

/// `settled`: the launcher just looked, and there is nothing left to propose.
pub fn start(app: &AppHandle, settled: bool) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(if settled { EVERY } else { FIRST_LOOK });
        loop {
            tauri::async_runtime::block_on(check(&app, false));
            std::thread::sleep(EVERY);
        }
    });
}

/// From the launcher: installs the new version and restarts, without coming back. Otherwise says
/// whether all is settled; if not, Nest looks again once open, and asks.
pub fn at_launch(app: &AppHandle, shared: &Shared) -> bool {
    if BUSY.swap(true, Ordering::SeqCst) {
        return false;
    }
    let settled = install_at_launch(app, shared).unwrap_or_else(|error| {
        eprintln!("No update at launch: {error}");
        false
    });
    BUSY.store(false, Ordering::SeqCst);
    settled
}

fn install_at_launch(app: &AppHandle, shared: &Shared) -> Result<bool, String> {
    let updater = app.updater().map_err(|e| e.to_string())?;
    let (send, receive) = channel();
    let task = tauri::async_runtime::spawn(async move {
        let _ = send.send(updater.check().await);
    });
    let found = receive.recv_timeout(LAUNCH_LOOK).map_err(|_| {
        task.abort();
        "no answer".to_string()
    })?;
    let Some(update) = found.map_err(|e| e.to_string())? else { return Ok(true) };
    *FOUND.lock().unwrap_or_else(|p| p.into_inner()) = Some(update.version.clone());
    crate::tray::refresh();
    if !installs_alone(can_install(), &shared.config().tried, &update.version) {
        return Ok(false);
    }
    let Some(file) = download(&update)? else {
        // « Open without waiting »: not asked again until the next start. The tray still offers it.
        *DECLINED.lock().unwrap_or_else(|p| p.into_inner()) = Some(update.version.clone());
        return Ok(true);
    };
    launcher::say(Step::Install, &update.version, None);
    shared.update(|c| c.tried = update.version.clone());
    // On Windows the installer takes over from here.
    update.install(file).map_err(|e| e.to_string())?;
    crate::before_exit();
    app.restart()
}

fn installs_alone(can_install: bool, tried: &str, version: &str) -> bool {
    can_install && tried != version
}

/// The new version, its signature checked. `None`: the user did not want to wait.
fn download(update: &Update) -> Result<Option<Vec<u8>>, String> {
    enum Said {
        More(u64, Option<u64>),
        Done(Result<Vec<u8>, String>),
    }
    let version = update.version.clone();
    launcher::say(Step::Download, &version, None);
    let (send, receive) = channel();
    let update = update.clone();
    let task = tauri::async_runtime::spawn(async move {
        let more = send.clone();
        let file = update.download(move |got, all| drop(more.send(Said::More(got as u64, all))), || {}).await;
        let _ = send.send(Said::Done(file.map_err(|e| e.to_string())));
    });
    let (mut got, mut moved) = (0, Instant::now());
    loop {
        match receive.recv_timeout(Duration::from_millis(200)) {
            Ok(Said::More(more, all)) => {
                got += more;
                moved = Instant::now();
                launcher::say(Step::Download, &version, percent(got, all));
            }
            Ok(Said::Done(file)) => return file.map(Some),
            Err(RecvTimeoutError::Disconnected) => return Err("the download stopped".into()),
            Err(RecvTimeoutError::Timeout) => {}
        }
        if launcher::skipped() {
            task.abort();
            return Ok(None);
        }
        if moved.elapsed() > STALLED {
            task.abort();
            return Err("the download no longer moves".into());
        }
    }
}

fn percent(got: u64, all: Option<u64>) -> Option<u8> {
    all.filter(|all| *all > 0).map(|all| (got.saturating_mul(100) / all).min(100) as u8)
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
    let _ = crate::actions::open_with_system(PAGE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_that_did_not_take_is_not_installed_again_alone() {
        assert!(installs_alone(true, "", "0.6.0"));
        assert!(installs_alone(true, "0.6.0", "0.6.1"));
        assert!(!installs_alone(true, "0.6.0", "0.6.0"));
        // Installed by the system: only the page of the versions can help.
        assert!(!installs_alone(false, "", "0.6.0"));
    }

    #[test]
    fn the_progress_stays_a_percentage() {
        assert_eq!(percent(42, Some(100)), Some(42));
        assert_eq!(percent(150, Some(100)), Some(100));
        assert_eq!(percent(42, Some(0)), None);
        assert_eq!(percent(42, None), None);
    }
}
