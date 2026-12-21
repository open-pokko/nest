//! The link with the instance. The computer calls the server (never the other way round),
//! waits for something to do, does it, and sends the answer back.

use crate::actions::{self, Job};
use crate::config::Place;
use crate::control;
use crate::policy::{judge, Verdict};
use crate::screen::Screen;
use crate::Shared;
use crate::{trial, undo};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

/// One for all requests: it keeps the connections open, so a new request does not shake hands again.
/// Node closes a quiet connection after 5 seconds; we drop it before.
static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).max_idle_age(Duration::from_secs(3)).build().into()
});

/// Is there really an Open-Pokko at this address?
pub fn check(url: &str) -> Result<(), String> {
    let mut response = AGENT.get(&format!("{url}/api/setup")).config().timeout_global(Some(Duration::from_secs(15))).build().call().map_err(|e| format!("Personne ne répond à cette adresse ({e})."))?;
    let json: Result<Value, _> = response.body_mut().read_json();
    match (response.status().is_success(), json) {
        (true, Ok(Value::Object(_))) => Ok(()),
        _ => Err("Cette adresse répond, mais ce n'est pas Open-Pokko.".into()),
    }
}

/// A POST to the instance. Errors come back as readable sentences.
pub fn post(url: &str, path: &str, token: Option<&str>, body: Value, timeout: u64) -> Result<Value, (u16, String)> {
    let mut request = AGENT.post(&format!("{url}{path}")).config().timeout_global(Some(Duration::from_secs(timeout))).build();
    if let Some(token) = token {
        request = request.header("Authorization", &format!("Bearer {token}"));
    }
    let mut response = request.send_json(body).map_err(|e| (0, format!("Serveur injoignable ({e}).")))?;
    let status = response.status().as_u16();
    let json: Value = response.body_mut().with_config().limit(40_000_000).read_json().unwrap_or(Value::Null);
    if (200..300).contains(&status) {
        Ok(json)
    } else {
        let message = json["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("Le serveur a répondu {status}. Est-il à jour ?"));
        Err((status, message))
    }
}

/// What an action would change, for the user to decide, and what to keep aside to undo it.
/// A command is tried on a throwaway copy; a file to write is known without trying.
fn foresee(job: &Job, home: &Path) -> Option<trial::Outcome> {
    let mut outcome = trial::Outcome { finished: true, ..Default::default() };
    let path = match job {
        Job::Run(command) => return trial::run(command, home),
        Job::Write(path, content) => match path.symlink_metadata() {
            Ok(meta) if !meta.is_file() => return None,
            Ok(meta) if meta.len() == content.len() as u64 && std::fs::read(path).is_ok_and(|old| old == content.as_bytes()) => return Some(outcome),
            Ok(_) => {
                outcome.changed.push(path.clone());
                return Some(outcome);
            }
            Err(_) => path.clone(),
        },
        Job::FilePut(path, _) => actions::free_name(path),
        _ => return None,
    };
    // The first folder that has to be made, if any: undoing removes it too.
    outcome.made.push(path.ancestors().take_while(|p| !p.exists()).last().unwrap_or(&path).into());
    outcome.made_files = 1;
    Some(outcome)
}

/// The same for the card in the conversation: only names and numbers, never a content.
fn told(outcome: &trial::Outcome, tried: bool, home: &Path) -> Value {
    const SHOWN: usize = 5;
    let names = |paths: &[PathBuf]| paths.iter().take(SHOWN).map(|p| trial::short(p, home)).collect::<Vec<_>>();
    let moved = |path: &&PathBuf, arrives: bool| outcome.moved.iter().any(|(a, b)| if arrives { b.starts_with(path) } else { a.starts_with(path) });
    let only = |paths: &[PathBuf], arrives: bool| paths.iter().filter(|p| !moved(p, arrives)).cloned().collect::<Vec<_>>();
    let mut said = counts(outcome);
    said["deleted"] = json!({ "count": said["deleted"], "names": names(&only(&outcome.gone, false)) });
    said["changed"] = json!({ "count": said["changed"], "names": names(&outcome.changed) });
    said["moved"] = json!({ "count": said["moved"], "names": outcome.moved.iter().take(SHOWN).map(|(a, b)| [trial::short(a, home), trial::short(b, home)]).collect::<Vec<_>>() });
    said["created"] = json!({ "count": said["created"], "names": names(&only(&outcome.made, true)) });
    said["finished"] = outcome.finished.into();
    said["outside"] = names(&outcome.outside).into();
    said["tried"] = tried.into();
    said["undoable"] = undo::can(outcome).into();
    said
}

fn counts(outcome: &trial::Outcome) -> Value {
    json!({ "deleted": outcome.gone_files, "changed": outcome.changed.len(), "moved": outcome.moved.len(), "created": outcome.made_files })
}

/// Does what instance `id` asks, within the permissions given to that one.
fn handle(shared: &Shared, id: u64, job: &Value) -> Value {
    let home = dirs::home_dir().unwrap_or_default();
    let all = shared.config();
    let Some(config) = all.place(id) else { return json!({ "error": "Cet ordinateur a été retiré. Reconnecte-le." }) };
    let kind = job["kind"].as_str().unwrap_or("");
    let from_user = job["from"] == "user";
    let who = job["by"].as_str().unwrap_or("Un Pok").to_string();
    let parsed = match Job::parse(kind, &job["args"], &home) {
        Ok(parsed) => parsed,
        Err(error) => return json!({ "error": error }),
    };
    if all.paused || config.paused {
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
                crate::notify::ask(shared, id, &who, &parsed.summary());
                json!({ "verdict": "ask" })
            }
            Verdict::Deny(reason) => json!({ "verdict": "deny", "error": reason }),
        };
        // What it would do, seen on a copy: worth the wait only when the user has to decide.
        if answer["verdict"] == "ask" && !all.no_net {
            if let Some(outcome) = foresee(&parsed, &home) {
                answer["trial"] = told(&outcome, matches!(parsed, Job::Run(_)), &home);
            }
        }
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
        match tauri::async_runtime::block_on(control::start(&all.restore)) {
            Ok(restore) => shared.update(|c| c.restore = restore),
            Err(error) => return json!({ "error": error }),
        }
    }
    let summary = parsed.summary();
    // A captcha, a code: the Pok waits for the user in the browser.
    if kind == "web_show" {
        crate::notify::help(shared, id, &who);
    }
    let screen = matches!(parsed, Job::Screen);
    let mouse = matches!(parsed, Job::Input(_));
    // A click on a word brings its own picture.
    let shows = mouse || matches!(parsed, Job::Open(_));
    let instances: Vec<String> = all.places.iter().map(|p| p.url.clone()).collect();
    // What it touches is put aside first. Tried again here: things may have changed since the card.
    let net = if all.no_net || matches!(parsed, Job::Run(ref c) if crate::policy::harmless(c)) {
        None
    } else {
        foresee(&parsed, &home).and_then(|o| undo::keep(&o).map(|net| (o, net)))
    };
    let mut result = match parsed {
        Job::Undo(number) => undo::undo(number, Some(id)),
        parsed => parsed.execute(&home, &instances, &|| shared.allows(id)),
    };
    // Even when it failed: a command stopped in the middle is the one you want to undo.
    let mut kept = None;
    if let Some((outcome, net)) = net {
        let sure = outcome.whole() && result.as_ref().is_ok_and(|r| r["code"].as_i64().unwrap_or(0) == 0);
        if let Some((number, whole)) = net.finish(id, config.host(), &who, &summary, sure) {
            kept = Some((number, json!({ "id": number, "whole": whole, "did": counts(&outcome) })));
        }
    }
    // The checks made while waiting for you to sign in would fill the log.
    if !(kind == "web_say" || kind == "web_read" && job["args"]["quiet"] == true) {
        shared.log(config.host(), if from_user { "Toi" } else { &who }, &summary, result.is_ok(), kept.as_ref().map(|k| k.0));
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
    let mut answer = result.unwrap_or_else(|error| json!({ "error": error }));
    if let Some((_, undo)) = kept {
        answer["undo"] = undo;
    }
    answer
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

fn describe(place: &Place, paused: bool, hello: bool) -> Value {
    let paused = paused || place.paused;
    json!({ "mode": place.mode, "remote": place.remote, "paused": paused, "control": place.control && !paused, "web": place.web && !paused, "hello": hello, "features": features() })
}

/// Tells the servers about a changed setting right away.
pub fn announce(shared: &Shared) {
    let config = shared.config();
    for place in config.places.into_iter().filter(|p| !p.token.is_empty()) {
        std::thread::spawn(move || {
            let _ = post(&place.url, "/api/nest/poll", Some(&place.token), describe(&place, config.paused, true), 15);
        });
    }
}

/// Does the instance at this address know this computer? Used before changing an address.
pub fn knows(place: &Place, paused: bool) -> Result<(), (u16, String)> {
    post(&place.url, "/api/nest/poll", Some(&place.token), describe(place, paused, true), 15).map(|_| ())
}

/// Follows the connected instances nobody follows yet: one thread each, so that a server that is down
/// never holds the others back. Called at the start and after every change of the settings.
pub fn listen(shared: &Shared) {
    // Nest may still restart into a new version: the launcher calls again once that is settled.
    if crate::launcher::holds() {
        return;
    }
    for id in shared.to_start() {
        let shared = shared.clone();
        std::thread::spawn(move || follow(&shared, id));
    }
}

/// Sends what a job gave. The Pok waits for it up to 150 seconds on the server: while the network is
/// down, try again.
fn deliver(shared: &Shared, id: u64, place: Place, body: Value) {
    let end = std::time::Instant::now() + Duration::from_secs(150);
    let mut place = place;
    loop {
        match post(&place.url, "/api/nest/result", Some(&place.token), body.clone(), 60) {
            Err((0 | 502..=504, _)) if std::time::Instant::now() < end => std::thread::sleep(Duration::from_secs(2)),
            _ => return,
        }
        // The address may have changed meanwhile; the instance is the same. Removed: nobody waits.
        match shared.config().place(id).filter(|p| !p.token.is_empty()) {
            Some(now) => place = now.clone(),
            None => return,
        }
    }
}

/// Waits for what one instance asks, until it is disconnected.
fn follow(shared: &Shared, id: u64) {
    // The address and token greeted: the first call is answered right away, so "connected" shows
    // without waiting.
    let mut greeted = None;
    while let Some((place, paused)) = shared.still_follows(id) {
        let here = (place.url.clone(), place.token.clone());
        match post(&place.url, "/api/nest/poll", Some(&place.token), describe(&place, paused, greeted.as_ref() != Some(&here)), 40) {
            // Open-Pokko always says whether there is a job, even none. Something else answered (the
            // page of a hotel Wi-Fi): asked again at once, it would be asked hundreds of times a second.
            Ok(answer) if answer.get("job").is_none() => {
                greeted = None;
                shared.set_status(&place, "offline", "Cette adresse répond, mais ce n'est pas Open-Pokko.");
                std::thread::sleep(Duration::from_secs(5));
            }
            Ok(answer) => {
                greeted = Some(here);
                shared.set_status(&place, "online", "");
                let job = answer["job"].clone();
                if job.is_object() {
                    let shared = shared.clone();
                    // Each job on its own thread: a long command doesn't block the next one.
                    std::thread::spawn(move || {
                        let result = handle(&shared, id, &job);
                        deliver(&shared, id, place, json!({ "id": job["id"], "result": result }));
                    });
                }
            }
            Err((401, _)) => {
                // Removed from the web interface: forget the token, unless it was just replaced.
                shared.update(|c| {
                    if let Some(p) = c.place_mut(id).filter(|p| p.token == place.token && p.url == place.url) {
                        p.token.clear();
                    }
                });
                shared.set_status(&place, "off", "Cet ordinateur a été retiré. Reconnecte-le.");
            }
            Err((_, message)) => {
                greeted = None;
                shared.set_status(&place, "offline", &message);
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two instances: the first one careful, the second with everything on.
    fn two() -> (Shared, u64, u64) {
        let shared = Shared::default();
        let mut inner = shared.0.lock().unwrap();
        let (careful, _) = inner.config.join("http://127.0.0.1:1".into(), "a".into(), "PC".into());
        let (open, _) = inner.config.join("http://127.0.0.1:2".into(), "b".into(), "PC".into());
        let place = inner.config.place_mut(open).unwrap();
        (place.mode, place.remote, place.control, place.web) = (crate::policy::Mode::Bypass, true, true, true);
        drop(inner);
        (shared, careful, open)
    }

    /// A server answering every request with `answer`, and the number of requests it got.
    fn serve(listener: std::net::TcpListener, answer: impl Fn(&str) -> String + Send + 'static) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
        use std::io::{BufRead, BufReader, Read, Write};
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = count.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream);
                let (mut first, mut length) = (String::new(), 0);
                let _ = reader.read_line(&mut first);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap_or(0);
                    }
                }
                let _ = reader.by_ref().take(length).read_to_end(&mut Vec::new());
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let body = answer(first.split_whitespace().nth(1).unwrap_or(""));
                let _ = write!(reader.get_mut(), "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            }
        });
        count
    }

    fn local() -> (std::net::TcpListener, String) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        (listener, url)
    }

    #[test]
    fn a_big_file_from_the_conversation_arrives() {
        // 25 MB, the most a Pok may send, in base64.
        let (listener, url) = local();
        serve(listener, |_| json!({ "job": { "kind": "file_put", "args": { "base64": "A".repeat(34_000_000) } } }).to_string());
        let answer = post(&url, "/api/nest/poll", Some("t"), json!({}), 30).unwrap();
        assert_eq!(answer["job"]["args"]["base64"].as_str().map(str::len), Some(34_000_000));
    }

    #[test]
    fn a_page_that_is_not_open_pokko_is_not_asked_again_and_again() {
        // A hotel Wi-Fi, a router: 200, but not what Open-Pokko answers.
        let (listener, url) = local();
        let calls = serve(listener, |_| "{}".into());
        let shared = Shared::default();
        let (id, _) = shared.0.lock().unwrap().config.join(url, "t".into(), "PC".into());
        let follower = shared.clone();
        std::thread::spawn(move || follow(&follower, id));
        std::thread::sleep(Duration::from_millis(1500));
        shared.0.lock().unwrap().config.leave(id);
        assert!(calls.load(std::sync::atomic::Ordering::SeqCst) <= 2, "{calls:?}");
    }

    #[test]
    fn a_result_waits_for_the_network_to_come_back() {
        let (listener, url) = local();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let shared = Shared::default();
        let (id, _) = shared.0.lock().unwrap().config.join(url, "t".into(), "PC".into());
        let place = shared.config().place(id).cloned().unwrap();
        // The server is back after 5 seconds.
        let results = std::sync::Arc::new(std::sync::Mutex::new(None));
        let got = results.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(5));
            *got.lock().unwrap() = Some(serve(std::net::TcpListener::bind(address).unwrap(), |_| "{}".into()));
        });
        deliver(&shared, id, place, json!({ "id": "x", "result": {} }));
        let count = results.lock().unwrap().clone().unwrap();
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn each_instance_has_its_own_permissions() {
        let (shared, careful, open) = two();
        for (kind, args) in [("write", json!({ "path": "~/a.txt", "content": "" })), ("run", json!({ "command": "touch /tmp/x" }))] {
            let job = json!({ "kind": kind, "args": args, "check": true });
            assert_eq!(handle(&shared, careful, &job)["verdict"], "ask", "{kind}");
            assert_eq!(handle(&shared, open, &job)["verdict"], "allow", "{kind}");
        }
        // One paused: the other carries on.
        let look = json!({ "kind": "app", "args": { "action": "list" }, "check": true });
        shared.0.lock().unwrap().config.place_mut(open).unwrap().paused = true;
        assert!(handle(&shared, open, &look)["error"].as_str().unwrap().contains("pause"));
        assert_eq!(handle(&shared, careful, &look)["verdict"], "allow");
        shared.0.lock().unwrap().config.place_mut(open).unwrap().paused = false;
        // Pausing everything stops all of them, and an instance that left gets nothing.
        shared.0.lock().unwrap().config.paused = true;
        assert!(handle(&shared, open, &look)["error"].as_str().unwrap().contains("pause"));
        shared.0.lock().unwrap().config.paused = false;
        shared.0.lock().unwrap().config.leave(open);
        assert!(handle(&shared, open, &look)["error"].is_string());
        assert_eq!(handle(&shared, careful, &look)["verdict"], "allow");
    }

    #[test]
    fn a_late_answer_says_nothing_about_a_new_sign_in() {
        let (shared, id, _) = two();
        let status = || shared.0.lock().unwrap().status.get(&id).map(|s| s.0.clone());
        let before = shared.config().place(id).cloned().unwrap();
        shared.set_status(&before, "online", "");
        // Signed in again while the old token was still waiting for its answer: "removed".
        shared.0.lock().unwrap().config.join(before.url.clone(), "new".into(), "PC".into());
        shared.set_status(&before, "off", "removed");
        assert_eq!(status().as_deref(), Some("online"));
        // Really removed: the token is forgotten first, then it is said.
        let now = shared.config().place(id).cloned().unwrap();
        shared.0.lock().unwrap().config.place_mut(id).unwrap().token.clear();
        shared.set_status(&now, "off", "removed");
        assert_eq!(status().as_deref(), Some("off"));
        // Moved, or gone: the old address has nothing left to say.
        shared.0.lock().unwrap().config.place_mut(id).unwrap().url = "http://127.0.0.1:9".into();
        shared.set_status(&now, "offline", "down");
        assert_eq!(status().as_deref(), Some("off"));
        shared.0.lock().unwrap().config.leave(id);
        shared.0.lock().unwrap().status.clear();
        shared.set_status(&now, "offline", "down");
        assert_eq!(status(), None);
    }

    #[test]
    #[cfg(unix)]
    fn pausing_or_removing_stops_a_running_command() {
        let (shared, careful, open) = two();
        shared.0.lock().unwrap().config.place_mut(careful).unwrap().mode = crate::policy::Mode::Bypass;
        // Nothing tried on a copy first: only the command itself.
        shared.0.lock().unwrap().config.no_net = true;
        type Change = fn(&mut crate::config::Config, u64);
        let changes: [(u64, Change); 3] = [
            (open, |c, id| c.place_mut(id).unwrap().paused = true),
            (open, |c, _| c.paused = true),
            (careful, |c, id| c.leave(id)),
        ];
        for (id, change) in changes {
            let running = shared.clone();
            let job = std::thread::spawn(move || handle(&running, id, &json!({ "kind": "run", "args": { "command": "sleep 30" } })));
            std::thread::sleep(Duration::from_millis(300));
            let start = std::time::Instant::now();
            change(&mut shared.0.lock().unwrap().config, id);
            let answer = job.join().unwrap();
            assert!(answer["error"].as_str().unwrap().contains("pause"), "{answer}");
            assert!(start.elapsed() < Duration::from_secs(2));
            shared.0.lock().unwrap().config.paused = false;
            if let Some(p) = shared.0.lock().unwrap().config.place_mut(id) {
                p.paused = false;
            }
        }
    }

    #[test]
    fn the_screen_is_read_only_with_mouse_and_keyboard_on() {
        let (shared, id, _) = two();
        for kind in ["screen_read", "click_text"] {
            let answer = handle(&shared, id, &json!({ "kind": kind, "args": { "text": "OK" }, "by": "Pip" }));
            assert!(answer["error"].as_str().unwrap_or("").contains("souris"), "{kind}: {answer}");
        }
        // Applications don't need it.
        let answer = handle(&shared, id, &json!({ "kind": "app", "args": { "action": "list" }, "check": true }));
        assert_eq!(answer["verdict"], "allow");
    }

    #[test]
    fn files_and_screen_are_for_poks_only() {
        let (shared, _, id) = two();
        let answer = handle(&shared, id, &json!({ "kind": "app", "args": { "action": "list" }, "from": "user" }));
        assert!(answer["error"].is_string(), "{answer}");
    }

    #[test]
    fn the_server_learns_what_this_nest_can_do() {
        let state = describe(&Place::default(), false, true);
        let features: Vec<&str> = state["features"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        for always in ["file_get", "file_put", "web_fill", "web_upload"] {
            assert!(features.contains(&always), "{always}");
        }
        assert_eq!(features.contains(&"screen_read"), cfg!(target_os = "linux"));
    }

    #[test]
    fn undoing_follows_the_mode_and_the_instance() {
        let (shared, careful, open) = two();
        let set = |id: u64, mode| shared.0.lock().unwrap().config.place_mut(id).unwrap().mode = mode;
        let job = |check: bool, approved: bool| json!({ "kind": "undo", "args": { "id": 1 }, "check": check, "approved": approved });
        use crate::policy::Mode;
        // Never by a Pok alone, except with No limits; never in Plan, even approved.
        for (mode, verdict) in [(Mode::Plan, "deny"), (Mode::Ask, "ask"), (Mode::Auto, "ask"), (Mode::Bypass, "allow")] {
            set(careful, mode);
            assert_eq!(handle(&shared, careful, &job(true, false))["verdict"], verdict);
        }
        set(careful, Mode::Plan);
        assert!(handle(&shared, careful, &job(false, true))["error"].as_str().unwrap().contains("Plan"));
        set(careful, Mode::Ask);
        assert!(handle(&shared, careful, &job(false, false))["error"].as_str().unwrap().contains("accord"));
        // Saying it comes from the user's hand needs the same switch as a command.
        let mut typed = job(false, true);
        typed["from"] = "user".into();
        assert!(handle(&shared, careful, &typed)["error"].as_str().unwrap().contains("distance"));
        // Nothing with this number for this instance, and a number is needed.
        assert!(handle(&shared, careful, &job(false, true))["error"].as_str().unwrap().contains("défaire"));
        assert!(handle(&shared, open, &json!({ "kind": "undo", "args": {} }))["error"].is_string());
    }

    #[test]
    fn a_file_to_write_is_known_without_trying() {
        let home = std::env::temp_dir().canonicalize().unwrap().join(format!("pokko-foresee-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("a.txt"), "old").unwrap();
        let seen = |path: &str, content: &str| foresee(&Job::Write(home.join(path), content.into()), &home).unwrap();
        assert_eq!(seen("a.txt", "new").changed, [home.join("a.txt")]);
        assert!(seen("a.txt", "old").changed.is_empty());
        assert_eq!(seen("x/y/b.txt", "new").made, [home.join("x")]);
        assert!(foresee(&Job::Write(home.clone(), "new".into()), &home).is_none());
        let card = told(&seen("a.txt", "new"), false, &home);
        assert_eq!((&card["changed"]["names"][0], &card["tried"], &card["undoable"]), (&json!("~/a.txt"), &json!(false), &json!(true)));
        assert_eq!(foresee(&Job::FilePut(home.join("a.txt"), vec![]), &home).unwrap().made, [home.join("a (2).txt")]);
        std::fs::remove_dir_all(&home).unwrap();
    }
}
