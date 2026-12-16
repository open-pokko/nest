//! The machines of the user's Tailscale, to suggest them as the address of the instance.
//! Read from the `tailscale` command that comes with the app: nothing is sent anywhere.

use serde_json::Value;
use std::process::Command;

const PROGRAMS: &[&str] = &[
    "tailscale",
    "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
    r"C:\Program Files\Tailscale\tailscale.exe",
];

fn status() -> Option<Value> {
    PROGRAMS.iter().find_map(|program| {
        let mut command = Command::new(program);
        command.args(["status", "--json"]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let output = command.output().ok().filter(|o| o.status.success())?;
        serde_json::from_slice(&output.stdout).ok()
    })
}

/// The short names of the machines online now (`work`, not `work.tail1234.ts.net`).
/// Empty without Tailscale, or when it is stopped.
pub fn machines() -> Vec<String> {
    status().map(|s| names(&s)).unwrap_or_default()
}

/// The full name of a machine written short: `work` → `work.tail1234.ts.net`.
/// WebKit on Linux keeps no cookie for `work`, which is also a public domain (.work): the session would never hold.
pub fn full_name(short: &str) -> Option<String> {
    status().and_then(|s| full(&s, short))
}

fn full(status: &Value, short: &str) -> Option<String> {
    let me = status.get("Self").into_iter();
    let peers = status.get("Peer").and_then(Value::as_object).into_iter().flat_map(|p| p.values());
    me.chain(peers).find_map(|machine| {
        let name = machine.get("DNSName").and_then(Value::as_str)?.trim_end_matches('.');
        let (first, rest) = name.split_once('.')?;
        (first.eq_ignore_ascii_case(short) && rest.ends_with(".ts.net")).then(|| name.to_lowercase())
    })
}

fn names(status: &Value) -> Vec<String> {
    if status.get("BackendState").and_then(Value::as_str) != Some("Running") {
        return vec![];
    }
    let Some(peers) = status.get("Peer").and_then(Value::as_object) else { return vec![] };
    let mut names: Vec<String> = peers
        .values()
        // Shared exit nodes (Mullvad) have a location and run no Open-Pokko.
        .filter(|p| p.get("Online").and_then(Value::as_bool) == Some(true) && p.get("Location").is_none())
        .filter_map(|p| {
            let name = p.get("DNSName").and_then(Value::as_str).and_then(|d| d.split('.').next()).filter(|n| !n.is_empty());
            name.or_else(|| p.get("HostName").and_then(Value::as_str)).map(str::to_lowercase)
        })
        .filter(|n| n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .collect();
    names.sort();
    names.dedup();
    names.truncate(8);
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_machines_online_by_their_short_name() {
        let status = json!({
            "BackendState": "Running",
            "Peer": {
                "a": { "DNSName": "work.tail1234.ts.net.", "HostName": "Work", "Online": true },
                "b": { "DNSName": "old-laptop.tail1234.ts.net.", "Online": false },
                "c": { "DNSName": "se-sto.mullvad.ts.net.", "Online": true, "Location": { "City": "Stockholm" } },
                "d": { "DNSName": "", "HostName": "Phone", "Online": true },
            }
        });
        assert_eq!(names(&status), ["phone", "work"]);
        assert!(names(&json!({ "BackendState": "Stopped", "Peer": status["Peer"] })).is_empty());
    }

    #[test]
    fn a_short_name_becomes_the_full_one() {
        let status = json!({
            "Self": { "DNSName": "laptop.tail1234.ts.net." },
            "Peer": { "a": { "DNSName": "work.tail1234.ts.net." } }
        });
        assert_eq!(full(&status, "WORK").as_deref(), Some("work.tail1234.ts.net"));
        assert_eq!(full(&status, "laptop").as_deref(), Some("laptop.tail1234.ts.net"));
        assert_eq!(full(&status, "nas"), None);
    }
}
