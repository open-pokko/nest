//! What a Pok can do with the mouse and keyboard, checked before anything happens.

use serde_json::Value;

#[derive(Debug, PartialEq)]
pub enum Input {
    Click { x: f64, y: f64, button: i32, double: bool },
    Type(String),
    Key(Vec<i32>),
    Scroll { x: Option<(f64, f64)>, up: bool, steps: i32 },
}

// Linux button codes.
pub const LEFT: i32 = 0x110;
pub const RIGHT: i32 = 0x111;
pub const MIDDLE: i32 = 0x112;

/// X11 "keysym" of a character.
pub fn keysym(c: char) -> i32 {
    match c {
        '\n' => 0xff0d,
        '\t' => 0xff09,
        ' '..='~' | '\u{a0}'..='\u{ff}' => c as i32,
        other => 0x0100_0000 | other as i32,
    }
}

fn named(key: &str) -> Option<i32> {
    Some(match key.to_ascii_lowercase().as_str() {
        "ctrl" | "control" => 0xffe3,
        "shift" => 0xffe1,
        "alt" => 0xffe9,
        "super" | "meta" => 0xffeb,
        "return" | "enter" => 0xff0d,
        "tab" => 0xff09,
        "escape" | "esc" => 0xff1b,
        "backspace" => 0xff08,
        "delete" => 0xffff,
        "space" => 0x20,
        "home" => 0xff50,
        "left" => 0xff51,
        "up" => 0xff52,
        "right" => 0xff53,
        "down" => 0xff54,
        "prior" | "page_up" | "pageup" => 0xff55,
        "next" | "page_down" | "pagedown" => 0xff56,
        "end" => 0xff57,
        f if f.starts_with('f') && f.len() > 1 => {
            let n: i32 = f[1..].parse().ok().filter(|n| (1..=12).contains(n))?;
            0xffbe + n - 1
        }
        one if one.len() == 1 && one.chars().all(|c| c.is_ascii_alphanumeric()) => keysym(one.chars().next()?),
        _ => return None,
    })
}

impl Input {
    pub fn parse(kind: &str, args: &Value) -> Result<Input, String> {
        let point = || match (args["x"].as_f64(), args["y"].as_f64()) {
            (Some(x), Some(y)) if x >= 0.0 && y >= 0.0 => Some((x, y)),
            _ => None,
        };
        Ok(match kind {
            "click" => {
                let (x, y) = point().ok_or("Il faut x et y.")?;
                let button = match args["button"].as_str() {
                    Some("right") => RIGHT,
                    Some("middle") => MIDDLE,
                    _ => LEFT,
                };
                Input::Click { x, y, button, double: args["double"] == true }
            }
            "type" => {
                let text = args["text"].as_str().unwrap_or("");
                if text.is_empty() || text.chars().count() > 2000 {
                    return Err("Texte vide ou trop long.".into());
                }
                Input::Type(text.into())
            }
            "key" => {
                let unknown = "Touche inconnue. Exemples : Return, Tab, Escape, ctrl+l.";
                let keys = args["keys"].as_str().unwrap_or("").trim();
                let syms: Option<Vec<i32>> = keys.split('+').map(named).collect();
                match syms {
                    Some(syms) if syms.len() <= 4 => Input::Key(syms),
                    _ => return Err(unknown.into()),
                }
            }
            "scroll" => Input::Scroll {
                x: point(),
                up: args["direction"] == "up",
                steps: args["amount"].as_i64().unwrap_or(5).clamp(1, 30) as i32,
            },
            other => return Err(format!("Action inconnue : {other}.")),
        })
    }

    /// One line for the activity log. Typed text stays out of it: it can be a password.
    pub fn summary(&self) -> String {
        match self {
            Input::Click { x, y, .. } => format!("Clic en {x:.0}, {y:.0}"),
            Input::Type(text) => format!("Saisie de {} caractères", text.chars().count()),
            Input::Key(_) => "Raccourci clavier".into(),
            Input::Scroll { up, .. } => format!("Défilement vers le {}", if *up { "haut" } else { "bas" }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keys_become_keysyms() {
        assert_eq!(Input::parse("key", &json!({ "keys": "ctrl+l" })), Ok(Input::Key(vec![0xffe3, 'l' as i32])));
        assert_eq!(Input::parse("key", &json!({ "keys": "Return" })), Ok(Input::Key(vec![0xff0d])));
        assert_eq!(Input::parse("key", &json!({ "keys": "F5" })), Ok(Input::Key(vec![0xffc2])));
        for bad in ["", "ctrl+", "rm -rf", "F13", "a+b+c+d+e"] {
            assert!(Input::parse("key", &json!({ "keys": bad })).is_err(), "{bad}");
        }
    }

    #[test]
    fn accents_and_emoji_can_be_typed() {
        assert_eq!(keysym('é'), 0xe9);
        assert_eq!(keysym('€'), 0x0100_20ac);
    }

    #[test]
    fn a_click_needs_a_place() {
        assert!(Input::parse("click", &json!({ "x": 3, "y": 4 })).is_ok());
        assert!(Input::parse("click", &json!({ "x": -3, "y": 4 })).is_err());
        assert!(Input::parse("click", &json!({})).is_err());
    }

    #[test]
    fn typed_text_stays_out_of_the_log() {
        assert!(!Input::Type("hunter2".into()).summary().contains("hunter2"));
    }
}
