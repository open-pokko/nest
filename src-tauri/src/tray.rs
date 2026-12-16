//! The icon near the clock: Nest keeps running there when its window is closed, so the Poks keep
//! their access. Open, pause or resume, the current mode, and quit: the only way to stop it.

use crate::notify::{app, tr};
use crate::policy::Mode;
use crate::Shared;
use std::sync::Mutex;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

struct Items {
    open: MenuItem<Wry>,
    pause: MenuItem<Wry>,
    mode: MenuItem<Wry>,
    update: MenuItem<Wry>,
    quit: MenuItem<Wry>,
}

static ITEMS: Mutex<Option<Items>> = Mutex::new(None);

fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Plan => "Plan",
        Mode::Ask => "Demander",
        Mode::Auto => "Auto",
        Mode::Bypass => "Sans limite",
    }
}

pub fn start(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Ouvrir Pokko Nest", true, None::<&str>)?;
    let pause = MenuItem::with_id(app, "pause", "Mettre en pause", true, None::<&str>)?;
    // Changing the mode stays in the settings, where No limits asks first.
    let mode = MenuItem::with_id(app, "mode", "Mode : Demander", true, None::<&str>)?;
    let update = MenuItem::with_id(app, "update", "Rechercher une mise à jour", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quitter", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &PredefinedMenuItem::separator(app)?, &mode, &pause, &PredefinedMenuItem::separator(app)?, &update, &quit])?;
    *ITEMS.lock().unwrap_or_else(|p| p.into_inner()) = Some(Items { open, pause, mode, update, quit });
    TrayIconBuilder::with_id("nest")
        .icon(app.default_window_icon().cloned().ok_or(tauri::Error::InvalidIcon(std::io::Error::other("no icon")))?)
        .tooltip("Pokko Nest")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => crate::bring_to_front(app),
            "mode" => {
                crate::bring_to_front(app);
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || {
                    let _ = crate::show_settings(&handle);
                });
            }
            "pause" => {
                let shared = app.state::<Shared>().inner().clone();
                shared.update(|c| c.paused = !c.paused);
                crate::link::announce(&shared);
            }
            "update" => {
                let handle = app.clone();
                std::thread::spawn(move || tauri::async_runtime::block_on(crate::update::check(&handle, true)));
            }
            "quit" => crate::quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                crate::bring_to_front(tray.app_handle());
            }
        })
        .build(app)?;
    refresh();
    Ok(())
}

/// Puts the menu in step with the settings and the language.
pub fn refresh() {
    let Some(app) = app() else { return };
    let config = app.state::<Shared>().config();
    let guard = ITEMS.lock().unwrap_or_else(|p| p.into_inner());
    let Some(items) = guard.as_ref() else { return };
    let _ = items.open.set_text(tr("Ouvrir Pokko Nest"));
    let _ = items.pause.set_text(tr(if config.paused { "Reprendre" } else { "Mettre en pause" }));
    let _ = items.pause.set_enabled(!config.token.is_empty());
    let mode = if config.paused { tr("En pause") } else { tr(mode_name(config.mode)) };
    let _ = items.mode.set_text(tr("Mode : {0}").replace("{0}", &mode));
    let update = match crate::update::found() {
        Some(version) => tr("Mettre à jour vers {0}").replace("{0}", &version),
        None => tr("Rechercher une mise à jour"),
    };
    let _ = items.update.set_text(update);
    let _ = items.quit.set_text(tr("Quitter"));
}
