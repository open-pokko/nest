//! Mouse and keyboard, through the desktop's "remote desktop" portal. The system itself asks the
//! user for permission, shows that the screen is being controlled, and lets them stop it.

use crate::input::Input;
use base64::Engine;
use std::sync::Mutex;

/// Screenshots are shrunk to this width before the model sees them. Clicks use the same scale.
const WIDTH: u32 = 1280;

/// Size of the last picture the model saw.
static SEEN: Mutex<Option<(u32, u32)>> = Mutex::new(None);

/// Shrinks a screenshot and remembers its size, so that clicks can be put back at the right place.
pub fn picture(png: &[u8]) -> Result<(String, u32, u32), String> {
    let full = image::load_from_memory(png).map_err(|e| format!("Capture illisible : {e}"))?;
    let small = if full.width() > WIDTH { full.resize(WIDTH, u32::MAX, image::imageops::FilterType::Triangle) } else { full };
    let (width, height) = (small.width(), small.height());
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 75)
        .encode_image(&small.to_rgb8())
        .map_err(|e| e.to_string())?;
    *SEEN.lock().unwrap() = Some((width, height));
    Ok((base64::engine::general_purpose::STANDARD.encode(jpeg), width, height))
}

/// A place on the picture, turned into a place on the screen.
fn place(point: (f64, f64), seen: (u32, u32), screen: (i32, i32)) -> Result<(f64, f64), String> {
    let (width, height) = (seen.0 as f64, seen.1 as f64);
    // A screenshot covers every monitor, but we only control one: they must have the same shape.
    if ((width / height) - (screen.0 as f64 / screen.1 as f64)).abs() > 0.03 {
        return Err("Avec plusieurs écrans, la souris n'est pas encore prise en charge.".into());
    }
    if point.0 >= width || point.1 >= height {
        return Err(format!("Hors de l'écran ({width:.0}×{height:.0})."));
    }
    Ok((point.0 * screen.0 as f64 / width, point.1 * screen.1 as f64 / height))
}

#[cfg(target_os = "linux")]
mod portal {
    use super::*;
    use crate::input::keysym;
    use ashpd::desktop::remote_desktop::{Axis, DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions};
    use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
    use ashpd::desktop::{PersistMode, Session};
    use std::sync::Arc;
    use std::time::Duration;

    struct Control {
        proxy: RemoteDesktop,
        session: Session<RemoteDesktop>,
        stream: u32,
        screen: (i32, i32),
    }

    static CONTROL: Mutex<Option<Arc<Control>>> = Mutex::new(None);

    fn current() -> Option<Arc<Control>> {
        CONTROL.lock().unwrap().clone()
    }

    /// Asks the system for the mouse and keyboard. `restore` avoids asking again next time;
    /// the new one is returned.
    pub async fn start(restore: &str) -> Result<String, String> {
        if current().is_some() {
            return Ok(restore.into());
        }
        let failed = |e: ashpd::Error| format!("Le système n'a pas donné la main : {e}");
        let proxy = RemoteDesktop::new().await.map_err(failed)?;
        let cast = Screencast::new().await.map_err(failed)?;
        let session = proxy.create_session(Default::default()).await.map_err(failed)?;
        let devices = SelectDevicesOptions::default()
            .set_devices(DeviceType::KEYBOARD | DeviceType::POINTER)
            .set_restore_token(Some(restore).filter(|r| !r.is_empty()))
            .set_persist_mode(PersistMode::ExplicitlyRevoked);
        proxy
            .select_devices(&session, devices)
            .await
            .and_then(|r| r.response())
            .map_err(failed)?;
        // The screen is only needed to say where the pointer goes.
        let sources = SelectSourcesOptions::default()
            .set_cursor_mode(CursorMode::EMBEDDED)
            .set_sources(SourceType::MONITOR)
            .set_multiple(false)
            .set_persist_mode(PersistMode::DoNot);
        cast.select_sources(&session, sources)
            .await
            .and_then(|r| r.response())
            .map_err(failed)?;
        let granted = proxy.start(&session, None, Default::default()).await.and_then(|r| r.response()).map_err(failed)?;
        let stream = granted.streams().first().ok_or("Choisis un écran à partager.")?;
        let screen = stream.size().ok_or("Le système n'a pas donné la taille de l'écran.")?;
        let token = granted.restore_token().unwrap_or("").to_string();
        let control = Control { stream: stream.pipe_wire_node_id(), screen, proxy, session };
        *CONTROL.lock().unwrap() = Some(Arc::new(control));
        Ok(token)
    }

    pub async fn stop() {
        let control = CONTROL.lock().unwrap().take();
        if let Some(control) = control {
            let _ = control.session.close().await;
        }
    }

    pub async fn perform(input: &Input) -> Result<(), String> {
        let control = current().ok_or("La souris et le clavier ne sont pas disponibles.")?;
        let Control { proxy, session, stream, screen } = &*control;
        let failed = |e: ashpd::Error| format!("L'action a échoué : {e}");
        let pause = |ms| std::thread::sleep(Duration::from_millis(ms));
        let seen = SEEN.lock().unwrap().ok_or("Prends d'abord une capture d'écran.");
        let go = |point: (f64, f64)| -> Result<(f64, f64), String> { place(point, seen?, *screen) };
        match input {
            Input::Click { x, y, button, double } => {
                let (x, y) = go((*x, *y))?;
                proxy.notify_pointer_motion_absolute(session, *stream, x, y, Default::default()).await.map_err(failed)?;
                pause(60);
                for _ in 0..if *double { 2 } else { 1 } {
                    proxy.notify_pointer_button(session, *button, KeyState::Pressed, Default::default()).await.map_err(failed)?;
                    pause(30);
                    proxy.notify_pointer_button(session, *button, KeyState::Released, Default::default()).await.map_err(failed)?;
                    pause(60);
                }
            }
            Input::Type(text) => {
                for c in text.chars() {
                    proxy.notify_keyboard_keysym(session, keysym(c), KeyState::Pressed, Default::default()).await.map_err(failed)?;
                    proxy.notify_keyboard_keysym(session, keysym(c), KeyState::Released, Default::default()).await.map_err(failed)?;
                    pause(8);
                }
            }
            Input::Key(keys) => {
                let mut result = Ok(());
                for key in keys {
                    result = result.and(proxy.notify_keyboard_keysym(session, *key, KeyState::Pressed, Default::default()).await);
                    pause(15);
                }
                // Always let go, even after an error: a stuck Ctrl would be a nightmare.
                for key in keys.iter().rev() {
                    result = result.and(proxy.notify_keyboard_keysym(session, *key, KeyState::Released, Default::default()).await);
                }
                result.map_err(failed)?;
            }
            Input::Scroll { x, up, steps } => {
                if let Some(point) = x {
                    let (x, y) = go(*point)?;
                    proxy.notify_pointer_motion_absolute(session, *stream, x, y, Default::default()).await.map_err(failed)?;
                }
                let direction = if *up { -1 } else { 1 };
                for _ in 0..*steps {
                    proxy.notify_pointer_axis_discrete(session, Axis::Vertical, direction, Default::default()).await.map_err(failed)?;
                    pause(25);
                }
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
pub use portal::{perform, start, stop};

/// Windows asks nothing: the switch in the settings is the consent. It only remembers it is on.
#[cfg(windows)]
mod windows {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    static ON: AtomicBool = AtomicBool::new(false);

    pub async fn start(restore: &str) -> Result<String, String> {
        ON.store(true, Ordering::Relaxed);
        Ok(restore.into())
    }

    pub async fn stop() {
        ON.store(false, Ordering::Relaxed);
    }

    pub async fn perform(input: &Input) -> Result<(), String> {
        if !ON.load(Ordering::Relaxed) {
            return Err("La souris et le clavier ne sont pas disponibles.".into());
        }
        let seen = SEEN.lock().unwrap().ok_or("Prends d'abord une capture d'écran.");
        let screen = crate::win::screen();
        crate::win::perform(input, |point| place(point, seen?, screen))
    }
}

#[cfg(windows)]
pub use windows::{perform, start, stop};

#[cfg(not(any(target_os = "linux", windows)))]
mod unsupported {
    use super::*;
    const SOON: &str = "La souris et le clavier ne sont pas encore disponibles sur ce système.";
    pub async fn start(_restore: &str) -> Result<String, String> {
        Err(SOON.into())
    }
    pub async fn stop() {}
    pub async fn perform(_input: &Input) -> Result<(), String> {
        Err(SOON.into())
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub use unsupported::{perform, start, stop};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_are_scaled_to_the_screen() {
        assert_eq!(place((640.0, 360.0), (1280, 720), (2560, 1440)), Ok((1280.0, 720.0)));
        assert!(place((1300.0, 10.0), (1280, 720), (2560, 1440)).is_err());
        // Two monitors side by side: the picture is much wider than the controlled screen.
        assert!(place((10.0, 10.0), (1280, 360), (1920, 1080)).is_err());
    }
}
