//! The screen, the mouse and the keyboard on Windows, straight through the system: a picture of the
//! main screen, and the same clicks and keys a person would make.
//!
//! Windows asks nothing here, unlike Linux: the switch « Souris et clavier » in the settings is the
//! only consent. Windows still keeps programs run as administrator out of reach.

use crate::input::{Input, MIDDLE, RIGHT};
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, CAPTUREBLT, DIB_RGB_COLORS, SRCCOPY,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEINPUT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SetCursorPos, SM_CXSCREEN, SM_CYSCREEN};

/// Size of the main screen, in real pixels (the app is aware of the display scale).
pub fn screen() -> (i32, i32) {
    // SAFETY: plain query, no pointer involved.
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

/// A PNG of the main screen. The mouse only works there, so the picture shows only that one.
pub fn screenshot() -> Result<Vec<u8>, String> {
    let (width, height) = screen();
    if width <= 0 || height <= 0 {
        return Err("Capture impossible : pas d'écran.".into());
    }
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    // SAFETY: every handle is checked, given back in the reverse order, and the buffer holds
    // exactly width × height pixels of 4 bytes, as told to GetDIBits.
    let copied = unsafe {
        let screen_dc = GetDC(null_mut());
        if screen_dc.is_null() {
            return Err("Capture impossible : l'écran est inaccessible.".into());
        }
        let memory = CreateCompatibleDC(screen_dc);
        let bitmap = CreateCompatibleBitmap(screen_dc, width, height);
        let mut lines = 0;
        if !memory.is_null() && !bitmap.is_null() {
            let before = SelectObject(memory, bitmap);
            // CAPTUREBLT: windows drawn above the others (menus, tooltips) are in the picture too.
            let drawn = BitBlt(memory, 0, 0, width, height, screen_dc, 0, 0, SRCCOPY | CAPTUREBLT) != 0;
            // The picture must be taken out of the memory before it is read.
            SelectObject(memory, before);
            if drawn {
                let mut info: BITMAPINFO = zeroed();
                info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                info.bmiHeader.biWidth = width;
                // Negative: the first line is the top of the screen.
                info.bmiHeader.biHeight = -height;
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                lines = GetDIBits(screen_dc, bitmap, 0, height as u32, pixels.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
            }
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !memory.is_null() {
            DeleteDC(memory);
        }
        ReleaseDC(null_mut(), screen_dc);
        lines == height
    };
    if !copied {
        return Err("Capture impossible : Windows n'a pas donné l'image de l'écran.".into());
    }
    // Windows gives blue, green, red, unused.
    let rgb: Vec<u8> = pixels.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    let picture = image::RgbImage::from_raw(width as u32, height as u32, rgb).ok_or("Capture illisible.")?;
    let mut png = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new_with_quality(&mut png, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Sub);
    picture.write_with_encoder(encoder).map_err(|e| e.to_string())?;
    Ok(png)
}

const REFUSED: &str = "Windows a refusé l'action. Une fenêtre lancée en administrateur ne peut pas être pilotée.";

fn send(inputs: &[INPUT]) -> Result<(), String> {
    if inputs.is_empty() {
        return Ok(());
    }
    // SAFETY: the slice is valid and its length and element size are given exactly.
    let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        Err(REFUSED.into())
    }
}

fn mouse(flags: u32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data as _, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

fn keyboard(key: u16, unit: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: key, wScan: unit, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

/// The Windows key code of a key named for Linux (an X11 keysym, see input.rs).
pub fn virtual_key(sym: i32) -> Option<u16> {
    Some(match sym {
        0xffe3 => 0x11, // Ctrl
        0xffe1 => 0x10, // Shift
        0xffe9 => 0x12, // Alt
        0xffeb => 0x5b, // Windows
        0xff0d => 0x0d, // Enter
        0xff09 => 0x09, // Tab
        0xff1b => 0x1b, // Escape
        0xff08 => 0x08, // Backspace
        0xffff => 0x2e, // Delete
        0xff50 => 0x24, // Home
        0xff51 => 0x25, // Left
        0xff52 => 0x26, // Up
        0xff53 => 0x27, // Right
        0xff54 => 0x28, // Down
        0xff55 => 0x21, // Page up
        0xff56 => 0x22, // Page down
        0xff57 => 0x23, // End
        f @ 0xffbe..=0xffc9 => 0x70 + (f - 0xffbe) as u16,
        0x20 => 0x20,
        c @ 0x30..=0x39 | c @ 0x41..=0x5a => c as u16,
        c @ 0x61..=0x7a => (c - 0x20) as u16,
        _ => return None,
    })
}

/// Keys of the grey block, apart from the digits: without this flag Windows takes them for the
/// keypad, and an arrow becomes a digit when Num Lock is on.
fn extended(key: u16) -> u32 {
    if matches!(key, 0x21..=0x28 | 0x2e | 0x5b) {
        KEYEVENTF_EXTENDEDKEY
    } else {
        0
    }
}

fn press(key: u16, down: bool) -> INPUT {
    keyboard(key, 0, extended(key) | if down { 0 } else { KEYEVENTF_KEYUP })
}

fn pause(ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms));
}

fn point_at(x: f64, y: f64) -> Result<(), String> {
    // SAFETY: plain call; the place is on the main screen, which starts at (0, 0).
    if unsafe { SetCursorPos(x.round() as i32, y.round() as i32) } == 0 {
        return Err(REFUSED.into());
    }
    pause(60);
    Ok(())
}

/// Does what the Pok asked. `place` turns a point of the last picture into a point of the screen.
pub fn perform(input: &Input, place: impl Fn((f64, f64)) -> Result<(f64, f64), String>) -> Result<(), String> {
    match input {
        Input::Click { x, y, button, double } => {
            let (x, y) = place((*x, *y))?;
            point_at(x, y)?;
            let (down, up) = match *button {
                RIGHT => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
                MIDDLE => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
                _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
            };
            for _ in 0..if *double { 2 } else { 1 } {
                send(&[mouse(down, 0)])?;
                pause(30);
                send(&[mouse(up, 0)])?;
                pause(60);
            }
        }
        Input::Type(text) => {
            for c in text.chars() {
                let keys = match c {
                    '\r' => vec![],
                    '\n' => vec![press(0x0d, true), press(0x0d, false)],
                    '\t' => vec![press(0x09, true), press(0x09, false)],
                    // Any character, whatever the keyboard layout: accents and emoji included.
                    other => {
                        let mut units = [0u16; 2];
                        other
                            .encode_utf16(&mut units)
                            .iter()
                            .flat_map(|&unit| [keyboard(0, unit, KEYEVENTF_UNICODE), keyboard(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)])
                            .collect()
                    }
                };
                send(&keys)?;
                pause(8);
            }
        }
        Input::Key(syms) => {
            let keys: Vec<u16> = syms.iter().map(|&s| virtual_key(s).ok_or("Touche inconnue sous Windows.")).collect::<Result<_, _>>()?;
            let mut result = Ok(());
            for &key in &keys {
                result = result.and(send(&[press(key, true)]));
                pause(15);
            }
            // Always let go, even after an error: a stuck Ctrl would be a nightmare.
            for &key in keys.iter().rev() {
                let _ = send(&[press(key, false)]);
            }
            result?;
        }
        Input::Scroll { x, up, steps } => {
            if let Some(point) = x {
                let (x, y) = place(*point)?;
                point_at(x, y)?;
            }
            // One notch of the wheel is 120; up is positive.
            let notch = if *up { 120 } else { -120 };
            for _ in 0..*steps {
                send(&[mouse(MOUSEEVENTF_WHEEL, notch)])?;
                pause(25);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::keysym;

    #[test]
    fn keys_have_a_windows_code() {
        assert_eq!(virtual_key(0xffe3), Some(0x11));
        assert_eq!(virtual_key(keysym('l')), Some(0x4c));
        assert_eq!(virtual_key(keysym('7')), Some(0x37));
        assert_eq!(virtual_key(0xffbe + 4), Some(0x74)); // F5
        assert_eq!(virtual_key(keysym('é')), None);
    }
}
