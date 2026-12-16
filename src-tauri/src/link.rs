//! The link with the instance. The computer calls the server (never the other way round),
//! waits for something to do, does it, and sends the answer back.

use crate::actions::{self, Job};
use crate::config::Config;
use crate::control;
use crate::policy::{judge, Verdict};
use crate::screen::Screen;
use crate::Shared;
use serde_json::{json, Value};
use std::time::Duration;

pub fn agent(timeout: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout)))
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into()
}

/// Is there really an Open-Pokko at this address?
pub fn check(url: &str) -> Result<(), String> {
    let mut response = agent(15).get(&format!("{url}/api/setup")).call().map_err(|e| format!("Personne ne répond à cette adresse ({e})."))?;
    let json: Result<Value, _> = response.body_mut().read_json();
    match (response.status().is_success(), json) {
        (true, Ok(Value::Object(_))) => Ok(()),
        _ => Err("Cette adresse répond, mais ce n'est pas Open-Pokko.".into()),
    }
}

/// A POST to the instance. Errors come back as readable sentences.
pub fn post(url: &str, path: &str, token: Option<&str>, body: Value, timeout: u64) -> Result<Value, (u16, String)> {
    let mut request = agent(timeout).post(&format!("{url}{path}"));
    if let Some(token) = token {
        request = request.header("Authorization", &format!("Bearer {token}"));
    }
    let mut response = request.send_json(body).map_err(|e| (0, format!("Serveur injoignable ({e}).")))?;
    let status = response.status().as_u16();
    let json: Value = response.body_mut().with_config().limit(20_000_000).read_json().unwrap_or(Value::Null);
    if (200..300).contains(&status) {
        Ok(json)
    } else {
        let message = json["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("Le serveur a répondu {status}. Est-il à jour ?"));
        Err((status, message))
    }
}

fn handle(shared: &Shared, job: &Value) -> Value {
    let home = dirs::home_dir().unwrap_or_default();
    let config = shared.config();
    let kind = job["kind"].as_str().unwrap_or("");
    let from_user = job["from"] == "user";
    let who = job["by"].as_str().unwrap_or("Un Pok").to_string();
    let parsed = match Job::parse(kind, &job["args"], &home) {
        Ok(parsed) => parsed,
        Err(error) => return json!({ "error": error }),
    };
    if config.paused {
        return json!({ "error": "L'ordinateur est en pause." });
    }
    // Commands typed on the web need their own switch.
    if from_user && kind != "screen" && !config.remote {
        return json!({ "error": "Le contrôle à distance est coupé. Active-le dans Pokko Nest, sur l'ordinateur." });
    }
    // A click on a word moves the mouse too.
    let input = matches!(parsed, Job::Input(_) | Job::Text(Screen::ClickText { .. }));
    // Reading the screen as text shows it, like a screenshot the Pok can read.
    let reads_screen = matches!(&parsed, Job::Text(screen) if screen.needs_control());
    // Mouse and keyboard have their own switch, and are for Poks only.
    if (input || reads_screen) && (!config.control || from_user) {
        return json!({ "error": "La souris et le clavier sont désactivés. L'interrupteur est dans Pokko Nest, sur l'ordinateur." });
    }
    // Files and applications are for Poks only too.
    if from_user && matches!(parsed, Job::Text(_) | Job::FileGet(_) | Job::FilePut(..)) {
        return json!({ "error": "Cette action est réservée aux Poks." });
    }
    let browser = matches!(parsed, Job::Web(_));
    // So has the browser.
    if browser && (!config.web || from_user) {
        return json!({ "error": "Le navigateur est désactivé. L'interrupteur est dans Pokko Nest, sur l'ordinateur." });
    }
    let verdict = judge(config.mode, &parsed.action(), &home);
    // The server only wants to know whether it has to ask first.
    if job["check"] == true {
        let mut answer = match verdict {
            Verdict::Allow => json!({ "verdict": "allow" }),
            Verdict::Ask => {
                // The user is asked in the conversation: tell them if they are not looking.
                crate::notify::ask(&who, &parsed.summary());
                json!({ "verdict": "ask" })
            }
            Verdict::Deny(reason) => json!({ "verdict": "deny", "error": reason }),
        };
        // So the user sees what they are agreeing to.
        if let Job::Web(web) = &parsed {
            if let Some((page, element)) = web.subject() {
                answer["page"] = page.into();
                answer["element"] = element.into();
            }
        }
        return answer;
    }
    match verdict {
        Verdict::Deny(reason) if !from_user => return json!({ "error": reason }),
        Verdict::Ask if !from_user && job["approved"] != true => return json!({ "error": "Cette action demande l'accord de l'utilisateur." }),
        _ => {}
    }
    if input {
        // After a restart, take the control back first.
        match tauri::async_runtime::block_on(control::start(&config.restore)) {
            Ok(restore) => shared.update(|c| c.restore = restore),
            Err(error) => return json!({ "error": error }),
        }
    }
    let summary = parsed.summary();
    // A captcha, a code: the Pok waits for the user in the browser.
    if kind == "web_show" {
        crate::notify::help(&who);
    }
    let screen = matches!(parsed, Job::Screen);
    let mouse = matches!(parsed, Job::Input(_));
    // A click on a word brings its own picture.
    let shows = mouse || matches!(parsed, Job::Open(_));
    let mut result = parsed.execute(&home, &config.url);
    // The checks made while waiting for you to sign in would fill the log.
    if !(kind == "web_say" || kind == "web_read" && job["args"]["quiet"] == true) {
        shared.log(if from_user { "Toi" } else { &who }, &summary, result.is_ok());
    }
    // With the control on, a Pok gets pictures it can click on, and sees what its action did.
    if config.control && !from_user && result.is_ok() && (screen || shows) {
        if shows {
            std::thread::sleep(Duration::from_millis(if mouse { 900 } else { 3000 }));
        }
        let seen = actions::screenshot().and_then(|png| control::picture(&png));
        match (seen, &mut result) {
            (Ok((image, width, height)), Ok(value)) => {
                value["image"] = image.into();
                value["width"] = width.into();
                value["height"] = height.into();
            }
            (Err(error), _) if screen => result = Err(error),
            _ => {}
        }
    }
    result.unwrap_or_else(|error| json!({ "error": error }))
}

/// What this version of Nest knows how to do on this system, beyond commands and files. The server
/// only offers a Pok the tools listed here.
pub fn features() -> Vec<&'static str> {
    let mut all = vec!["file_get", "file_put", "web_fill", "web_upload"];
    if cfg!(target_os = "linux") {
        all.extend(["screen_read", "click_text"]);
    }
    if cfg!(any(target_os = "linux", target_os = "macos")) {
        all.push("app");
    }
    all
}

fn describe(config: &Config, hello: bool) -> Value {
    json!({ "mode": config.mode, "remote": config.remote, "paused": config.paused, "control": config.control && !config.paused, "web": config.web && !config.paused, "hello": hello, "features": features() })
}

/// Tells the server about a changed setting right away.
pub fn announce(shared: &Shared) {
    let config = shared.config();
    if config.token.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let _ = post(&config.url, "/api/nest/poll", Some(&config.token), describe(&config, true), 15);
    });
}

/// Runs for as long as the app is open.
pub fn listen(shared: Shared) {
    // The first call is answered right away, so "connected" shows without waiting.
    let mut greeted = false;
    loop {
        let config = shared.config();
        if config.token.is_empty() {
            greeted = false;
            shared.set_status("off", "");
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }
        match post(&config.url, "/api/nest/poll", Some(&config.token), describe(&config, !greeted), 40) {
            Ok(answer) => {
                greeted = true;
                shared.set_status("online", "");
                let job = answer["job"].clone();
                if job.is_object() {
                    let shared = shared.clone();
                    // Each job on its own thread: a long command doesn't block the next one.
                    std::thread::spawn(move || {
                        let result = handle(&shared, &job);
                        let config = shared.config();
                        let body = json!({ "id": job["id"], "result": result });
                        let _ = post(&config.url, "/api/nest/result", Some(&config.token), body, 60);
                    });
                }
            }
            Err((401, _)) => {
                // Removed from the web interface: forget the token.
                shared.update(|c| c.token.clear());
                shared.set_status("off", "Cet ordinateur a été retiré. Reconnecte-le.");
            }
            Err((_, message)) => {
                greeted = false;
                shared.set_status("offline", &message);
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screen_is_read_only_with_mouse_and_keyboard_on() {
        let shared = Shared::default();
        for kind in ["screen_read", "click_text"] {
            let answer = handle(&shared, &json!({ "kind": kind, "args": { "text": "OK" }, "by": "Pip" }));
            assert!(answer["error"].as_str().unwrap_or("").contains("souris"), "{kind}: {answer}");
        }
        // Applications don't need it.
        let answer = handle(&shared, &json!({ "kind": "app", "args": { "action": "list" }, "check": true }));
        assert_eq!(answer["verdict"], "allow");
    }

    #[test]
    fn files_and_screen_are_for_poks_only() {
        let shared = Shared::default();
        shared.0.lock().unwrap().config.remote = true;
        let answer = handle(&shared, &json!({ "kind": "app", "args": { "action": "list" }, "from": "user" }));
        assert!(answer["error"].is_string(), "{answer}");
    }

    #[test]
    fn the_server_learns_what_this_nest_can_do() {
        let state = describe(&Config::default(), true);
        let features: Vec<&str> = state["features"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        for always in ["file_get", "file_put", "web_fill", "web_upload"] {
            assert!(features.contains(&always), "{always}");
        }
        assert_eq!(features.contains(&"screen_read"), cfg!(target_os = "linux"));
    }
}
