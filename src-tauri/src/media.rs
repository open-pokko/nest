//! Sound and microphone inside the AppImage.
//!
//! The AppImage ships its own WebKit and GStreamer *libraries* but no GStreamer *plugins*, and its
//! launcher points GStreamer at a plugin folder inside the image that does not exist. The result: no
//! sound (WAV files cannot even be decoded), no microphone, no recording. Everything works when the
//! plugins of the system are used instead, so that is what we do, before the web view starts.

use std::path::{Path, PathBuf};

/// Where distributions keep GStreamer plugins, and the helper that scans them.
const PLUGINS: &[&str] = &[
    "/usr/lib/gstreamer-1.0",
    "/usr/lib64/gstreamer-1.0",
    "/usr/lib/x86_64-linux-gnu/gstreamer-1.0",
    "/usr/lib/aarch64-linux-gnu/gstreamer-1.0",
    "/usr/lib/arm-linux-gnueabihf/gstreamer-1.0",
];
const SCANNERS: &[&str] = &[
    "/usr/lib/gstreamer-1.0/gst-plugin-scanner",
    "/usr/lib64/gstreamer-1.0/gst-plugin-scanner",
    "/usr/libexec/gstreamer-1.0/gst-plugin-scanner",
    "/usr/lib/x86_64-linux-gnu/gstreamer1.0/gstreamer-1.0/gst-plugin-scanner",
    "/usr/lib/aarch64-linux-gnu/gstreamer1.0/gstreamer-1.0/gst-plugin-scanner",
    "/usr/lib/arm-linux-gnueabihf/gstreamer1.0/gstreamer-1.0/gst-plugin-scanner",
];

/// What to tell GStreamer: the plugin folder and, when there is one, the scanner.
#[derive(Debug, PartialEq)]
pub struct Choice {
    pub plugins: PathBuf,
    pub scanner: Option<PathBuf>,
}

/// Picks the system plugins, if there are any. `appdir` is the mounted image: its own (missing) folder
/// is not a choice, and when the image does carry plugins we leave everything alone.
pub fn choose(exists: impl Fn(&Path) -> bool, appdir: Option<&Path>) -> Option<Choice> {
    if let Some(dir) = appdir {
        if exists(&dir.join("usr/lib/gstreamer-1.0")) {
            return None;
        }
    }
    let plugins = PLUGINS.iter().map(Path::new).find(|p| exists(&p.join("libgstapp.so")))?;
    let scanner = SCANNERS.iter().map(Path::new).find(|p| exists(p)).map(Path::to_path_buf);
    Some(Choice { plugins: plugins.to_path_buf(), scanner })
}

/// Must run first thing in `main`, before any thread starts (it changes the environment).
pub fn use_system_gstreamer() {
    if !cfg!(target_os = "linux") {
        return;
    }
    let appdir = std::env::var_os("APPDIR").map(PathBuf::from);
    // Not an AppImage: WebKit already finds the plugins of the system.
    if appdir.is_none() {
        return;
    }
    let Some(choice) = choose(|p| p.exists(), appdir.as_deref()) else { return };
    // SAFETY: called at the start of `main`, while the program is still single-threaded.
    unsafe {
        std::env::set_var("GST_PLUGIN_SYSTEM_PATH_1_0", &choice.plugins);
        std::env::set_var("GST_PLUGIN_SYSTEM_PATH", &choice.plugins);
        // The launcher points Python at the image; the system's Python plugin (scanned by the helper)
        // would crash on it and flood the terminal. Nothing in Nest uses Python.
        std::env::remove_var("PYTHONHOME");
        std::env::remove_var("PYTHONPATH");
        match &choice.scanner {
            Some(scanner) => std::env::set_var("GST_PLUGIN_SCANNER", scanner),
            // Without the helper, load the plugins in the process itself rather than failing to start it.
            None => std::env::set_var("GST_REGISTRY_FORK", "no"),
        }
    }
}

/// Wayland does not let a window come forward on its own, so "Hey Akali" could not bring Nest up.
/// Through XWayland it can. `POKKO_NEST_WAYLAND=1` (or any `GDK_BACKEND`) keeps the choice to the user.
/// Same rule as above: first thing in `main`, while there is a single thread.
pub fn allow_raising_the_window() {
    if cfg!(target_os = "linux") && prefers_x11(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty())) {
        // SAFETY: called at the start of `main`, while the program is still single-threaded.
        unsafe { std::env::set_var("GDK_BACKEND", "x11") };
        X11.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

static X11: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Did Nest choose X11 for itself? The programs it starts must not inherit it.
pub fn chose_x11() -> bool {
    X11.load(std::sync::atomic::Ordering::Relaxed)
}

fn prefers_x11(set: impl Fn(&str) -> bool) -> bool {
    set("WAYLAND_DISPLAY") && set("DISPLAY") && !set("GDK_BACKEND") && !set("POKKO_NEST_WAYLAND")
}

/// Under X11 (GNOME through XWayland, see above), GTK draws a picture only once the desktop said that
/// the one before was shown. When the desktop forgets one, which happens while a window changes size,
/// GTK waits for ever: the page works but the window looks frozen. So: draw without waiting.
#[cfg(target_os = "linux")]
pub fn never_wait_for_the_desktop(window: &tauri::WebviewWindow) {
    use gtk::prelude::*;
    fn apply(window: &gtk::ApplicationWindow) {
        let Some(surface) = window.window() else { return };
        if surface.type_().name() == "GdkX11Window" {
            // SAFETY: a live window of the X11 kind, on the main thread.
            unsafe { gdk_x11_sys::gdk_x11_window_set_frame_sync_enabled(surface.as_ptr() as *mut _, 0) };
        }
    }
    if let Ok(window) = window.gtk_window() {
        apply(&window);
        // Hidden, it may not exist yet for X11.
        window.connect_realize(apply);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn fs(files: &[&str]) -> impl Fn(&Path) -> bool {
        let set: HashSet<PathBuf> = files.iter().map(PathBuf::from).collect();
        move |p| set.contains(p)
    }

    #[test]
    fn x11_only_when_wayland_has_it_and_nobody_chose() {
        let env = |names: &'static [&'static str]| move |n: &str| names.contains(&n);
        assert!(prefers_x11(env(&["WAYLAND_DISPLAY", "DISPLAY"])));
        assert!(!prefers_x11(env(&["WAYLAND_DISPLAY"]))); // no XWayland: stay where we are
        assert!(!prefers_x11(env(&["DISPLAY"])));
        assert!(!prefers_x11(env(&["WAYLAND_DISPLAY", "DISPLAY", "GDK_BACKEND"])));
        assert!(!prefers_x11(env(&["WAYLAND_DISPLAY", "DISPLAY", "POKKO_NEST_WAYLAND"])));
    }

    #[test]
    fn arch_style_layout() {
        let exists = fs(&["/usr/lib/gstreamer-1.0/libgstapp.so", "/usr/lib/gstreamer-1.0/gst-plugin-scanner"]);
        let c = choose(exists, Some(Path::new("/tmp/.mount_x"))).unwrap();
        assert_eq!(c.plugins, Path::new("/usr/lib/gstreamer-1.0"));
        assert_eq!(c.scanner.as_deref(), Some(Path::new("/usr/lib/gstreamer-1.0/gst-plugin-scanner")));
    }

    #[test]
    fn debian_style_layout() {
        let exists = fs(&[
            "/usr/lib/x86_64-linux-gnu/gstreamer-1.0/libgstapp.so",
            "/usr/lib/x86_64-linux-gnu/gstreamer1.0/gstreamer-1.0/gst-plugin-scanner",
        ]);
        let c = choose(exists, Some(Path::new("/tmp/.mount_x"))).unwrap();
        assert_eq!(c.plugins, Path::new("/usr/lib/x86_64-linux-gnu/gstreamer-1.0"));
        assert!(c.scanner.is_some());
    }

    #[test]
    fn plugins_without_scanner() {
        let exists = fs(&["/usr/lib64/gstreamer-1.0/libgstapp.so"]);
        let c = choose(exists, None).unwrap();
        assert_eq!(c.scanner, None);
    }

    #[test]
    fn image_with_its_own_plugins_is_left_alone() {
        let exists = fs(&["/tmp/.mount_x/usr/lib/gstreamer-1.0", "/usr/lib/gstreamer-1.0/libgstapp.so"]);
        assert_eq!(choose(exists, Some(Path::new("/tmp/.mount_x"))), None);
    }

    #[test]
    fn no_plugins_on_the_system() {
        assert_eq!(choose(fs(&[]), Some(Path::new("/tmp/.mount_x"))), None);
    }
}
