//! What a Pok may do on this computer. This is the only place that decides it:
//! the server asks, the computer answers.

use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Look only: the Pok reads and proposes a plan.
    Plan,
    /// Reads freely, asks before changing anything.
    #[default]
    Ask,
    /// Works alone, asks before anything risky.
    Auto,
    /// Never asks.
    Bypass,
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Allow,
    Ask,
    Deny(&'static str),
}

pub enum Action<'a> {
    Look,
    Read(&'a Path),
    Write(&'a Path),
    Run(&'a str),
    Open,
    /// Putting back what a Pok changed here.
    Undo,
    /// Mouse and keyboard.
    Input,
    /// A click or some text in the Pok's browser. `true` when it commits to something.
    Page(bool),
}

const PLAN: &str = "L'ordinateur est en mode Plan : tu peux regarder, pas modifier. Propose ton plan à l'utilisateur.";

/// Does this path lead to keys or passwords?
pub fn secret(path: &Path) -> bool {
    touches(path, SECRETS)
}

/// Folders and files that hold keys and passwords.
const SECRETS: &[&str] = &[
    ".ssh", ".gnupg", ".aws", ".kube", ".password-store", "keyrings", ".mozilla", "google-chrome", "chromium",
    ".netrc", ".npmrc", ".pypirc", ".pgpass", ".git-credentials", "pokko-nest", "id_rsa", "id_ed25519", "id_ecdsa", "shadow",
    ".docker", "gh", "credentials.json", "credentials.toml", ".bash_history", ".zsh_history",
    // Other browsers, mail, cloud tools and wallets.
    "BraveSoftware", "bravesoftware", "microsoft-edge", "microsoft edge", "vivaldi", "opera", ".thunderbird", "thunderbird",
    "gcloud", ".azure", ".vault-token", "kwalletd", "rclone", ".electrum", "electrum",
    // `/proc/*/environ`: the variables of running programs often hold tokens.
    "environ",
    // macOS and Windows.
    "keychains", "cookies", "firefox", "chrome", "user data", "credentials", "protect", "vault",
];

/// Files that run by themselves later: writing there is never harmless.
const STARTUP: &[&str] = &[
    ".bashrc", ".bash_profile", ".profile", ".zshrc", ".zshenv", ".zprofile", "config.fish", "autostart", "systemd", ".git", "cron.d",
    ".bash_aliases", ".bash_login", ".bash_logout", ".zlogin", ".zlogout", ".xprofile", ".xinitrc", ".xsession", ".xsessionrc",
    ".pam_environment", "environment.d", ".vimrc", ".gvimrc", ".exrc", ".vim", ".emacs", ".emacs.d", ".tmux.conf",
    // Git reads these, and a folder with a `HEAD` is a repository of its own, settings included.
    ".gitconfig", "HEAD", "head",
    // macOS and Windows.
    "launchagents", "launchdaemons", "startup", "powershell", "windowspowershell",
];

/// The same, as folders of the home: their names alone say nothing.
const STARTUP_IN_HOME: &[&str] = &[".config/git", ".config/fish", ".config/nvim", ".local/share/applications", ".local/bin", "bin"];

fn touches(path: &Path, names: &[&str]) -> bool {
    path.components().any(|c| match c {
        Component::Normal(part) => {
            let part = part.to_string_lossy();
            // Windows and macOS don't tell `.SSH` from `.ssh`.
            let part = if cfg!(target_os = "linux") { part } else { part.to_lowercase().into() };
            names.iter().any(|n| part == *n) || part.starts_with(".env")
        }
        _ => false,
    })
}

/// In Auto mode, a command runs alone only if it is a simple, well-known one that changes nothing.
/// Anything else asks: guessing which commands are dangerous never works.
pub fn harmless(command: &str) -> bool {
    const SAFE: &[&str] = &[
        "ls", "pwd", "cat", "head", "tail", "wc", "grep", "rg", "which", "whoami", "date", "uptime", "df", "du", "free", "uname",
        "ps", "echo", "stat", "file", "tree", "id", "hostname", "lsblk", "nproc",
    ];
    // No way to chain, redirect or substitute another command, nor to write a name in disguise (`.s*h`, `.s"s"h`).
    if command.chars().any(|c| ";|&<>`$\n\r\\(){}*?[]\"'".contains(c)) {
        return false;
    }
    // `cmd` has two more ways to hide something.
    if cfg!(windows) && command.contains(['%', '^']) {
        return false;
    }
    let mut words = command.split_whitespace();
    let Some(first) = words.next() else { return false };
    let rest: Vec<&str> = words.collect();
    // Arguments must not point at secrets.
    if rest.iter().any(|w| touches(Path::new(w), SECRETS)) {
        return false;
    }
    let options: Vec<&str> = rest.iter().copied().filter(|w| w.starts_with('-')).collect();
    // An option can carry a file name: `--file=.ssh/x`, `-f.netrc`.
    if options.iter().any(|o| !o.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || SECRETS.iter().any(|n| o.contains(n))) {
        return false;
    }
    match first {
        "git" => matches!(rest.first(), Some(&("status" | "log" | "diff" | "show" | "branch"))) && rest.len() == 1,
        // Only options known to stay on the given files: no `-r`, which would search the keys too, no `--pre`, which runs a program.
        "grep" | "rg" => options.iter().all(|o| !o.starts_with("--") && o[1..].chars().all(|c| c.is_ascii_digit() || "invclwxEFHhoABCmesqNS".contains(c))),
        // `-o` writes a file.
        "tree" => options.iter().all(|o| !o.contains('o')),
        // `-C` writes a file.
        "file" => options.iter().all(|o| !o.contains('C') && !o.starts_with("--c")),
        // `ps e` shows the variables of every program.
        "ps" => rest.iter().all(|w| !w.contains('E') && (w.starts_with('-') || !w.contains('e'))),
        _ => SAFE.contains(&first),
    }
}

/// A name can be a link: what the arguments really lead to. Commands run in the home.
fn leads_to_secret(command: &str, home: &Path) -> bool {
    command.split_whitespace().skip(1).filter(|w| !w.starts_with('-')).any(|w| touches(&resolve(w, home), SECRETS))
}

pub fn judge(mode: Mode, action: &Action, home: &Path) -> Verdict {
    use Verdict::*;
    if mode == Mode::Bypass {
        return Allow;
    }
    match action {
        Action::Look => Allow,
        Action::Read(path) => {
            if touches(path, SECRETS) {
                Ask
            } else {
                Allow
            }
        }
        _ if mode == Mode::Plan => Deny(PLAN),
        _ if mode == Mode::Ask => Ask,
        // Auto from here.
        Action::Write(path) => {
            let starts = STARTUP_IN_HOME.iter().any(|folder| path.starts_with(home.join(folder)));
            if path.starts_with(home) && !touches(path, SECRETS) && !touches(path, STARTUP) && !starts {
                Allow
            } else {
                Ask
            }
        }
        Action::Run(command) => {
            if harmless(command) && !leads_to_secret(command, home) {
                Allow
            } else {
                Ask
            }
        }
        Action::Open => Allow,
        // A click can do anything: there is no safe way to guess. And what a Pok undoes, the user may have agreed to.
        Action::Input | Action::Undo => Ask,
        // In a web page we can tell: sending, paying or signing in asks, the rest doesn't.
        Action::Page(sensitive) => {
            if *sensitive {
                Ask
            } else {
                Allow
            }
        }
    }
}

/// Windows answers `\\?\C:\x`, which most programs don't understand and which never looks inside the home.
fn plain(path: PathBuf) -> PathBuf {
    if cfg!(windows) {
        if let Some(rest) = path.to_str().and_then(|p| p.strip_prefix(r"\\?\")).filter(|r| r.as_bytes().get(1) == Some(&b':')) {
            return rest.into();
        }
    }
    path
}

/// Turns what the Pok wrote into a real, absolute path (so that `..` and links cannot hide anything).
pub fn resolve(path: &str, home: &Path) -> PathBuf {
    let path = path.trim();
    let full = match path.strip_prefix("~") {
        Some(rest) => home.join(rest.trim_start_matches(std::path::is_separator)),
        None => home.join(path), // an absolute path replaces `home`
    };
    real(&full, 0)
}

fn real(full: &Path, depth: u32) -> PathBuf {
    let mut clean = PathBuf::new();
    for part in full.components() {
        match part {
            Component::ParentDir => {
                clean.pop();
            }
            Component::CurDir => {}
            other => clean.push(other),
        }
        // `C:` alone means "the current folder of C:", not its root.
        if matches!(part, Component::Prefix(_)) {
            continue;
        }
        match clean.canonicalize() {
            Ok(found) => clean = plain(found),
            // A link to what does not exist yet: writing through it makes its target.
            Err(_) if depth < 40 => {
                if let Ok(target) = std::fs::read_link(&clean) {
                    let parent = clean.parent().map(Path::to_path_buf).unwrap_or_default();
                    clean = real(&parent.join(target), depth + 1);
                }
            }
            Err(_) => {}
        }
    }
    clean
}

#[cfg(test)]
mod tests {
    use super::*;

    fn judged(mode: Mode, action: Action) -> Verdict {
        judge(mode, &action, Path::new("/home/sam"))
    }

    #[test]
    fn plan_looks_but_never_changes() {
        assert_eq!(judged(Mode::Plan, Action::Read(Path::new("/home/sam/notes.txt"))), Verdict::Allow);
        assert!(matches!(judged(Mode::Plan, Action::Run("ls")), Verdict::Deny(_)));
        assert!(matches!(judged(Mode::Plan, Action::Write(Path::new("/home/sam/a"))), Verdict::Deny(_)));
    }

    #[test]
    fn browser_profiles_and_stored_passwords_ask_before_being_read() {
        for path in [
            ".config/BraveSoftware/Brave-Browser/Default/Cookies", ".config/microsoft-edge/Default/Login Data", ".config/vivaldi/Default/Cookies",
            ".config/opera/Cookies", ".thunderbird/x.default/logins.json", ".config/gcloud/credentials.db", ".azure/msal_token_cache.json",
            ".vault-token", ".local/share/kwalletd/kdewallet.kwl", ".config/rclone/rclone.conf", ".electrum/wallets/default_wallet",
        ] {
            let path = Path::new("/home/sam").join(path);
            for mode in [Mode::Plan, Mode::Ask, Mode::Auto] {
                assert_eq!(judged(mode, Action::Read(&path)), Verdict::Ask, "{}", path.display());
            }
        }
    }

    #[test]
    fn ask_asks_before_changing() {
        assert_eq!(judged(Mode::Ask, Action::Run("ls")), Verdict::Ask);
        assert_eq!(judged(Mode::Ask, Action::Write(Path::new("/home/sam/a"))), Verdict::Ask);
        assert_eq!(judged(Mode::Ask, Action::Read(Path::new("/home/sam/.ssh/config"))), Verdict::Ask);
    }

    #[test]
    fn auto_only_runs_harmless_commands_alone() {
        for ok in ["ls -la", "cat notes.txt", "git status", "df -h", "grep -in todo notes.txt", "rg todo src", "ps aux", "ps -ef", "tree -L 2", "head -n 20 a.txt", "ls --all"] {
            assert_eq!(judged(Mode::Auto, Action::Run(ok)), Verdict::Allow, "{ok}");
        }
        for risky in [
            "rm -rf /", "ls; rm a", "cat a | sh", "echo x > ~/.bashrc", "cat ~/.ssh/id_rsa", "cat .env", "$(rm a)", "sudo ls",
            "cat .s*h/id_rsa", "cat .ss?/config", "cat .[s]sh/config", "cat .s\"s\"h/id_rsa", "cat .s's'h/id_rsa", "grep -r KEY .", "grep -inR KEY .",
            "grep --recursive KEY .", "grep --file=.ssh/id_rsa x", "grep -f.netrc x", "rg --hidden KEY", "rg -uu KEY", "rg --pre sh x", "date --file=.netrc",
            "wc --files0-from=.ssh/id_rsa", "tree -o .bashrc", "tree -ao x", "file -C -m x", "ps auxe", "cat /proc/self/environ", "cat .docker/config.json",
            "git push", "git branch -D main", "find . -delete", "curl http://x",
        ] {
            assert_eq!(judged(Mode::Auto, Action::Run(risky)), Verdict::Ask, "{risky}");
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_link_does_not_hide_a_secret_from_a_harmless_command() {
        let home = std::env::temp_dir().join(format!("pokko-links-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/id_rsa"), "key").unwrap();
        std::fs::write(home.join("plain.txt"), "hello").unwrap();
        let home = home.canonicalize().unwrap();
        std::os::unix::fs::symlink(home.join(".ssh/id_rsa"), home.join("notes.txt")).unwrap();
        std::os::unix::fs::symlink(home.join(".ssh"), home.join("doc")).unwrap();
        for risky in ["cat notes.txt", "ls doc", "head -n 3 doc/id_rsa", "wc ~/notes.txt"] {
            assert_eq!(judge(Mode::Auto, &Action::Run(risky), &home), Verdict::Ask, "{risky}");
        }
        assert_eq!(judge(Mode::Auto, &Action::Run("cat plain.txt"), &home), Verdict::Allow);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn a_link_to_nothing_yet_is_judged_by_where_it_leads() {
        let home = std::env::temp_dir().join(format!("pokko-dangling-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let home = home.canonicalize().unwrap();
        std::os::unix::fs::symlink(home.join(".ssh/authorized_keys"), home.join("notes.txt")).unwrap();
        std::os::unix::fs::symlink(".bashrc", home.join("relative.txt")).unwrap();
        std::os::unix::fs::symlink("loop-b", home.join("loop-a")).unwrap();
        std::os::unix::fs::symlink("loop-a", home.join("loop-b")).unwrap();
        assert_eq!(resolve("notes.txt", &home), home.join(".ssh/authorized_keys"));
        for name in ["notes.txt", "relative.txt"] {
            assert_eq!(judge(Mode::Auto, &Action::Write(&resolve(name, &home)), &home), Verdict::Ask, "{name}");
        }
        // A loop of links ends.
        resolve("loop-a/x", &home);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn auto_writes_in_home_but_not_in_sensitive_places() {
        for path in ["/home/sam/projet/a.txt", "/home/sam/projet/config", "/home/sam/projet/bin/x", "/home/sam/.config/app/git"] {
            assert_eq!(judged(Mode::Auto, Action::Write(Path::new(path))), Verdict::Allow, "{path}");
        }
        for path in [
            "/etc/hosts", "/home/sam/.bashrc", "/home/sam/.ssh/authorized_keys", "/home/sam/.config/autostart/x.desktop", "/home/sam/p/.git/hooks/pre-commit",
            "/home/sam/HEAD", "/home/sam/p/HEAD", "/home/sam/.gitconfig", "/home/sam/.config/git/config", "/home/sam/.bash_aliases", "/home/sam/.bash_login",
            "/home/sam/.zlogin", "/home/sam/.xprofile", "/home/sam/.config/environment.d/x.conf", "/home/sam/.config/fish/conf.d/x.fish",
            "/home/sam/.local/share/applications/firefox.desktop", "/home/sam/.vimrc", "/home/sam/.local/bin/sudo", "/home/sam/bin/ls",
        ] {
            assert_eq!(judged(Mode::Auto, Action::Write(Path::new(path))), Verdict::Ask, "{path}");
        }
    }

    #[test]
    fn mouse_and_keyboard_follow_the_mode() {
        assert!(matches!(judged(Mode::Plan, Action::Input), Verdict::Deny(_)));
        assert_eq!(judged(Mode::Ask, Action::Input), Verdict::Ask);
        assert_eq!(judged(Mode::Auto, Action::Input), Verdict::Ask);
        assert_eq!(judged(Mode::Bypass, Action::Input), Verdict::Allow);
    }

    #[test]
    fn browsing_asks_only_when_it_matters_in_auto() {
        assert!(matches!(judged(Mode::Plan, Action::Page(false)), Verdict::Deny(_)));
        assert_eq!(judged(Mode::Ask, Action::Page(false)), Verdict::Ask);
        assert_eq!(judged(Mode::Auto, Action::Page(false)), Verdict::Allow);
        assert_eq!(judged(Mode::Auto, Action::Page(true)), Verdict::Ask);
        assert_eq!(judged(Mode::Bypass, Action::Page(true)), Verdict::Allow);
    }

    #[test]
    fn dots_cannot_escape_home() {
        // Folders that exist nowhere: macOS has links in `/etc` and `/home`.
        let root = Path::new(if cfg!(windows) { r"C:\" } else { "/" });
        let home = root.join("pokko-home").join("sam");
        assert_eq!(resolve("../../nowhere/hosts-x", &home), root.join("nowhere").join("hosts-x"));
        assert_eq!(resolve("~/a/../b", &home), home.join("b"));
    }

    #[test]
    fn the_real_home_stays_home() {
        let home = dirs::home_dir().unwrap().canonicalize().map(plain).unwrap();
        let file = resolve("~/pokko-new-file.txt", &home);
        assert_eq!(judge(Mode::Auto, &Action::Write(&file), &home), Verdict::Allow, "{}", file.display());
    }

    #[test]
    #[cfg(not(target_os = "linux"))]
    fn capitals_hide_nothing() {
        assert_eq!(judged(Mode::Auto, Action::Run("cat .SSH/id_rsa")), Verdict::Ask);
        assert_eq!(judged(Mode::Auto, Action::Read(Path::new("/home/sam/.Ssh/config"))), Verdict::Ask);
    }

    #[test]
    #[cfg(windows)]
    fn cmd_tricks_ask() {
        for risky in ["echo %PATH%", "echo a^b"] {
            assert_eq!(judged(Mode::Auto, Action::Run(risky)), Verdict::Ask, "{risky}");
        }
    }
}
