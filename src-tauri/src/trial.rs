//! Trying a command on a throwaway view of the user's files before the real thing, to say what it
//! would delete, move or change. Linux only, with bubblewrap (`bwrap`, 0.11 or later).
//!
//! This runs something nobody has allowed yet, so the box is closed by default: the command finds the
//! system to read, the user's files through an overlay (what it writes goes to a folder of ours,
//! thrown away afterwards), and nothing else. No network, no other program, no socket of any service,
//! no keys nor passwords, no variable of ours, and little memory, disk and time.
//!
//! What a trial says is for the user, and for the undo: nothing the command prints is kept, so a Pok
//! learns nothing from a command that was not allowed yet. And it is never a promise: a command can
//! tell that it is being tried, or find other files a minute later.

use std::path::{Path, PathBuf};

/// Beyond that, the number shown is "more than".
pub const MANY: usize = 100_000;
/// Folders inside folders: no real file is that deep, and a trap would be.
pub const DEEP: usize = 200;

/// What a command did to the copy. Paths are the real ones.
#[derive(Debug, Default)]
pub struct Outcome {
    /// Files and folders that would be gone, moved ones included.
    pub gone: Vec<PathBuf>,
    /// Files with another content or other permissions, folders with other permissions.
    pub changed: Vec<PathBuf>,
    /// New files and folders, where moved ones arrive included.
    pub made: Vec<PathBuf>,
    /// From where to where, among the ones above.
    pub moved: Vec<(PathBuf, PathBuf)>,
    /// How many files `gone` and `made` stand for, without the moved ones.
    pub gone_files: usize,
    pub made_files: usize,
    /// It went to the end without an error, left nothing running, and all of it was looked at.
    pub finished: bool,
    /// Places the command names, that the user may write to, and that the trial does not cover.
    pub outside: Vec<PathBuf>,
}

impl Outcome {
    /// As far as a trial can tell, everything was seen.
    pub fn whole(&self) -> bool {
        self.finished && self.outside.is_empty()
    }
}

#[cfg(not(target_os = "linux"))]
pub fn available() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub fn ready() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub fn tidy() {}

#[cfg(not(target_os = "linux"))]
pub fn run(_command: &str, _home: &Path) -> Option<Outcome> {
    None
}

#[cfg(target_os = "linux")]
pub use linux::{available, free, ready, run, tidy};

/// `~/Documents/a.txt` rather than the whole path.
pub fn short(path: &Path, home: &Path) -> String {
    // The home can be a link, and these paths never are.
    match path.strip_prefix(home).or_else(|_| path.strip_prefix(home.canonicalize().unwrap_or_default())) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{Outcome, DEEP, MANY};
    use crate::undo::sweep;
    use std::collections::{HashMap, HashSet};
    use std::io::Read;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, MutexGuard, OnceLock};
    use std::time::{Duration, Instant};

    /// A trial is there to help deciding: past this, the user waits for nothing.
    const TIMEOUT: Duration = Duration::from_secs(6);
    /// To read what it did. With the wait for another trial, it stays under the 15 s the server waits.
    const READING: Duration = Duration::from_secs(2);
    /// Left free on the disk that holds the copy, and the most a trial may fill.
    const ROOM: u64 = 1 << 30;
    const FILL: u64 = 8 << 30;
    /// Memory left to the others, in kB.
    const MEMORY: u64 = 400 << 10;
    /// Written by every program, of no interest to anyone.
    const NOISE: &[&str] = &[".cache", ".local/state", ".bash_history", ".zsh_history", ".python_history", ".lesshst"];
    /// On a disk rather than in memory, and out of the home: a copy cannot be inside what it copies.
    const BASE: &str = "/var/tmp";
    /// Never the one of the `PATH`: a Pok may write in some of its folders.
    const BWRAP: &[&str] = &["/usr/bin/bwrap", "/bin/bwrap", "/usr/local/bin/bwrap", "/run/current-system/sw/bin/bwrap"];
    /// What a command needs of the system, to read. Not `/run`, `/var`, `/srv`…: services listen there.
    const SYSTEM: &[&str] = &[
        "/usr", "/etc", "/opt", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/nix", "/gnu", "/home/linuxbrew", "/var/lib/pacman", "/var/lib/dpkg", "/var/lib/rpm",
        "/var/lib/flatpak",
    ];
    /// The only variables it gets: the others can hold a token, or the way to a program outside.
    const VARIABLES: &[&str] = &[
        "HOME", "USER", "LOGNAME", "SHELL", "PATH", "TERM", "TZ", "LANG", "LANGUAGE", "EDITOR", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME", "XDG_DATA_DIRS", "XDG_CONFIG_DIRS",
    ];

    static KNOWN: OnceLock<bool> = OnceLock::new();

    /// The same, without ever waiting: the window asks every second.
    pub fn ready() -> bool {
        KNOWN.get().copied().unwrap_or(false)
    }

    /// Is there a bubblewrap that can do it here? Some systems forbid it to normal users.
    pub fn available() -> bool {
        *KNOWN.get_or_init(|| {
            let Some(home) = dirs::home_dir().and_then(|h| h.canonicalize().ok()) else { return false };
            attempt("true", &home, std::slice::from_ref(&home)).is_ok_and(|o| o.finished)
        })
    }

    /// Why a trial says nothing.
    enum Stop {
        Unable,
        TooLong,
    }

    /// The last command that was too long to try: it is not tried again right before running.
    static LONG: Mutex<Option<(String, Instant)>> = Mutex::new(None);

    /// One trial at a time: a server asking for a hundred of them must not freeze the computer.
    fn alone() -> Option<MutexGuard<'static, ()>> {
        static ONE: Mutex<()> = Mutex::new(());
        let asked = Instant::now();
        loop {
            match ONE.try_lock() {
                Ok(turn) => return Some(turn),
                Err(std::sync::TryLockError::Poisoned(turn)) => return Some(turn.into_inner()),
                Err(_) if asked.elapsed() > Duration::from_secs(3) => return None,
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }

    pub fn run(command: &str, home: &Path) -> Option<Outcome> {
        let long = |known: &Option<(String, Instant)>| known.as_ref().is_some_and(|(c, at)| c == command && at.elapsed() < Duration::from_secs(600));
        if !available() || long(&LONG.lock().unwrap()) {
            return None;
        }
        let _turn = alone()?;
        let home = home.canonicalize().ok()?;
        let mut roots = disks(&home);
        roots.push(home.clone());
        // The outer ones first: a folder is mounted over what holds it.
        roots.sort();
        roots.dedup();
        // A disk the copy cannot stand on must not prevent the trial in the home.
        let mut tried = attempt(command, &home, &roots);
        if matches!(tried, Err(Stop::Unable)) && roots.len() > 1 {
            roots = vec![home.clone()];
            tried = attempt(command, &home, &roots);
        }
        match tried {
            Ok(outcome) => Some(outcome),
            Err(Stop::TooLong) => {
                *LONG.lock().unwrap() = Some((command.into(), Instant::now()));
                None
            }
            Err(Stop::Unable) => None,
        }
    }

    fn cstring(path: &Path) -> std::ffi::CString {
        std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap_or_default()
    }

    fn writable(path: &Path) -> bool {
        // SAFETY: a valid string, only read.
        unsafe { libc::access(cstring(path).as_ptr(), libc::W_OK) == 0 }
    }

    /// Every mounted place, with its kind.
    fn mounts() -> Vec<(PathBuf, String)> {
        let table = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
        table
            .lines()
            .filter_map(|line| {
                let (left, right) = line.split_once(" - ")?;
                let path = left.split(' ').nth(4)?.replace("\\040", " ").replace("\\011", "\t").replace("\\012", "\n").replace("\\134", "\\");
                Some((path.into(), right.split(' ').next()?.to_string()))
            })
            .collect()
    }

    /// The other disks the user keeps files on, and those mounted inside the home.
    fn disks(home: &Path) -> Vec<PathBuf> {
        const KINDS: &[&str] = &["btrfs", "ext4", "ext3", "xfs", "f2fs", "bcachefs"];
        const OURS: &[&str] = &["/tmp", "/var", "/usr", "/etc", "/boot", "/run", "/dev", "/proc", "/sys", "/root", "/.snapshots"];
        let mut found: Vec<PathBuf> = mounts()
            .into_iter()
            .filter(|(path, kind)| KINDS.contains(&kind.as_str()) && !home.starts_with(path) && !OURS.iter().any(|s| path.starts_with(s)) && path.is_dir())
            .map(|(path, _)| path)
            .collect();
        found.sort();
        found.dedup();
        found.truncate(8);
        found
    }

    /// What the trial must not see in these folders: keys, passwords, and what is mounted there without
    /// being covered (a phone, a network drive…). Reading them fails, so a command that needs them says so.
    fn closed(home: &Path, roots: &[PathBuf]) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = mounts().into_iter().map(|(p, _)| p).filter(|p| roots.iter().any(|r| p != r && p.starts_with(r)) && !roots.contains(p)).collect();
        // Where they live. Those deeper, like the `.env` of a project, are seen: finding them would mean reading everything.
        for folder in ["", ".config", ".local/share"] {
            for entry in std::fs::read_dir(home.join(folder)).into_iter().flatten().flatten() {
                if crate::policy::secret(Path::new(&entry.file_name())) {
                    found.extend(entry.path().canonicalize().ok().filter(|p| roots.iter().any(|r| p != r && p.starts_with(r))));
                }
            }
        }
        found.sort();
        // Inside one that is already closed.
        let mut kept: Vec<PathBuf> = Vec::new();
        for path in found {
            if !kept.iter().any(|k| path.starts_with(k)) && !home.starts_with(&path) {
                kept.push(path);
            }
        }
        kept
    }

    /// What the command names that the trial does not cover, if the user could change it.
    fn outside(command: &str, home: &Path, roots: &[PathBuf], closed: &[PathBuf]) -> Vec<PathBuf> {
        let mounted: Vec<PathBuf> = mounts().into_iter().map(|(p, _)| p).filter(|p| p != Path::new("/") && !home.starts_with(p) && !roots.contains(p) && !["/dev", "/proc", "/sys"].iter().any(|s| p.starts_with(s))).collect();
        let mut found = Vec::new();
        for word in command.split(|c: char| c.is_whitespace() || ";|&<>()'\"=".contains(c)) {
            let path = match word.strip_prefix("~/").or(word.strip_prefix("$HOME/")) {
                Some(rest) => home.join(rest),
                None if word.len() > 1 && word.starts_with('/') => word.into(),
                None => continue,
            };
            // `/mnt/usb/*` is about `/mnt/usb`.
            let clean = path.to_string_lossy().split(['*', '?', '[', '$', '{']).next().map(PathBuf::from).unwrap_or_default();
            // Not looked at: a network drive that is gone would never answer.
            let away = mounted.iter().chain(closed).find(|m| clean.starts_with(m));
            let (real, out) = match away {
                Some(place) => (place.clone(), true),
                None => {
                    let Some(real) = clean.ancestors().find_map(|p| p.canonicalize().ok()) else { continue };
                    let covered = roots.iter().any(|r| real.starts_with(r)) && !closed.iter().any(|n| real.starts_with(n));
                    let out = !covered && !real.starts_with("/dev") && real != Path::new("/") && writable(&real);
                    (real, out)
                }
            };
            if out && !found.contains(&real) {
                found.push(real);
            }
        }
        found
    }

    /// The folder of one trial, removed whatever happens.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Option<Scratch> {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = Path::new(BASE).join(format!("pokko-nest-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            // Never a folder someone else prepared, and never one the others can open.
            std::fs::DirBuilder::new().mode(0o700).create(&path).ok()?;
            Some(Scratch(path))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // It may hold a hundred thousand files: the answer does not wait for that.
            let path = std::mem::take(&mut self.0);
            std::thread::spawn(move || sweep(&path));
        }
    }

    /// What a Nest that was killed left behind: copies of the user's files.
    pub fn tidy() {
        for entry in std::fs::read_dir(BASE).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let Some(pid) = name.strip_prefix("pokko-nest-").and_then(|n| n.split('-').next()).filter(|p| p.parse::<u32>().is_ok()) else { continue };
            // SAFETY: no argument, never fails.
            let mine = entry.metadata().is_ok_and(|m| m.is_dir() && m.uid() == unsafe { libc::geteuid() });
            if mine && (pid == std::process::id().to_string() || !Path::new("/proc").join(pid).exists()) {
                sweep(&entry.path());
            }
        }
    }

    /// Free bytes on the disk that holds this path.
    pub fn free(path: &Path) -> u64 {
        // SAFETY: the structure is filled by the call, and only read when it succeeded.
        unsafe {
            let mut stat: libc::statvfs = std::mem::zeroed();
            if libc::statvfs(cstring(path).as_ptr(), &mut stat) == 0 {
                stat.f_bavail as u64 * stat.f_frsize as u64
            } else {
                0
            }
        }
    }

    /// Memory still available, in kB.
    fn memory() -> u64 {
        let table = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
        table.lines().find_map(|l| l.strip_prefix("MemAvailable:")?.split_whitespace().next()?.parse().ok()).unwrap_or(u64::MAX)
    }

    /// The calls a new network, a new list of programs and an overlay don't contain: the keys kept by the
    /// system, the link with virtual machines, and the parts of the kernel no simple command needs.
    fn filter() -> Option<Vec<u8>> {
        let arch: u32 = if cfg!(target_arch = "x86_64") {
            0xC000_003E
        } else if cfg!(target_arch = "aarch64") {
            0xC000_00B7
        } else {
            return None;
        };
        const REFUSED: &[libc::c_long] = &[
            libc::SYS_keyctl,
            libc::SYS_add_key,
            libc::SYS_request_key,
            libc::SYS_io_uring_setup,
            libc::SYS_io_uring_enter,
            libc::SYS_io_uring_register,
            libc::SYS_bpf,
            libc::SYS_perf_event_open,
            libc::SYS_userfaultfd,
            libc::SYS_open_by_handle_at,
        ];
        // Local ones, the Internet (there is none), and asking the kernel about the network.
        const SOCKETS: &[i32] = &[libc::AF_UNIX, libc::AF_INET, libc::AF_INET6, libc::AF_NETLINK];
        let (load, equal, above, say): (u16, u16, u16, u16) = (0x20, 0x15, 0x35, 0x06);
        const ALLOW: u32 = 0x7fff_0000;
        let refuse = |error: i32| 0x0005_0000 | error as u32;
        let mut code: Vec<(u16, u8, u8, u32)> = vec![(load, 0, 0, 4), (equal, 1, 0, arch), (say, 0, 0, refuse(libc::ENOSYS)), (load, 0, 0, 0)];
        // The other way to number the calls on x86.
        code.extend([(above, 0, 1, 0x4000_0000), (say, 0, 0, refuse(libc::ENOSYS))]);
        for call in REFUSED {
            code.extend([(equal, 0, 1, *call as u32), (say, 0, 0, refuse(libc::EPERM))]);
        }
        code.push((equal, 0, SOCKETS.len() as u8 + 2, libc::SYS_socket as u32));
        code.push((load, 0, 0, 16));
        for (i, kind) in SOCKETS.iter().enumerate() {
            code.push((equal, (SOCKETS.len() - i) as u8, 0, *kind as u32));
        }
        code.extend([(say, 0, 0, refuse(libc::EAFNOSUPPORT)), (say, 0, 0, ALLOW)]);
        Some(code.into_iter().flat_map(|(c, yes, no, k)| [c.to_ne_bytes().as_slice(), &[yes, no], k.to_ne_bytes().as_slice()].concat()).collect())
    }

    /// Two ends that no program inherits by accident.
    fn pipe() -> Option<(OwnedFd, OwnedFd)> {
        let mut ends = [0; 2];
        // SAFETY: the array has the two places the call fills; both are ours from then on.
        unsafe { (libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) == 0).then(|| (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1]))) }
    }

    /// The first program of the box, as seen from here. When it is gone, so are all the others.
    struct Inside(Option<OwnedFd>);

    impl Inside {
        fn new(info: OwnedFd) -> Inside {
            let mut said = Vec::new();
            let mut info = std::fs::File::from(info);
            let mut byte = [0u8; 1];
            while said.len() < 4096 && info.read(&mut byte).is_ok_and(|n| n == 1) && byte[0] != b'}' {
                said.push(byte[0]);
            }
            said.push(b'}');
            let pid = serde_json::from_slice::<serde_json::Value>(&said).ok().and_then(|v| v["child-pid"].as_i64());
            // SAFETY: a number and no flag; the descriptor is ours.
            Inside(pid.and_then(|pid| unsafe {
                let fd = libc::syscall(libc::SYS_pidfd_open, pid as libc::c_long, 0 as libc::c_long);
                (fd >= 0).then(|| OwnedFd::from_raw_fd(fd as i32))
            }))
        }

        /// Nothing of it runs any more: what it wrote can be read.
        fn over(&self) -> bool {
            let Some(fd) = &self.0 else { return true };
            let mut wait = libc::pollfd { fd: fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            // SAFETY: one valid structure.
            unsafe { libc::poll(&mut wait, 1, 2000) == 1 }
        }
    }

    fn attempt(command: &str, home: &Path, roots: &[PathBuf]) -> Result<Outcome, Stop> {
        // SAFETY: no argument, never fails. As root, walls are made of paper.
        if unsafe { libc::geteuid() } == 0 || home.components().count() < 3 {
            return Err(Stop::Unable);
        }
        let bwrap = BWRAP.iter().find(|p| Path::new(p).exists()).ok_or(Stop::Unable)?;
        let scratch = Scratch::new().ok_or(Stop::Unable)?;
        let place = |name: &str| {
            let path = scratch.0.join(name);
            std::fs::create_dir(&path).map(|_| path).map_err(|_| Stop::Unable)
        };
        let before = free(&scratch.0);
        if before < ROOM * 2 {
            return Err(Stop::Unable);
        }
        let (flag, empty) = (place("flag")?, place("empty")?);
        let shut = scratch.0.join("shut");
        std::fs::write(&shut, "").and_then(|_| std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o0))).map_err(|_| Stop::Unable)?;

        let mut shell = Command::new(bwrap);
        shell.args(["--unshare-user", "--disable-userns", "--unshare-ipc", "--unshare-pid", "--unshare-net", "--unshare-uts", "--unshare-cgroup-try"]);
        shell.args(["--die-with-parent", "--new-session", "--cap-drop", "ALL"]);
        // `/lib` is often `/usr/lib`, `/home` sometimes `/var/home`.
        let mut links: Vec<PathBuf> = std::fs::read_dir("/").into_iter().flatten().flatten().map(|e| e.path()).collect();
        links.sort();
        for path in links {
            if let Ok(to) = std::fs::read_link(&path) {
                shell.arg("--symlink").arg(to).arg(path);
            }
        }
        // Through an overlay too, with nothing on top: a service listening in one of these folders is
        // out of reach, which a simple read-only mount does not do.
        for path in SYSTEM.iter().map(Path::new).filter(|p| p.symlink_metadata().is_ok_and(|m| m.is_dir())) {
            shell.arg("--overlay-src").arg(&empty).arg("--overlay-src").arg(path).arg("--ro-overlay").arg(path);
        }
        shell.args(["--proc", "/proc", "--dev", "/dev", "--size", "67108864", "--tmpfs", "/dev/shm", "--remount-ro", "/dev"]);
        shell.args(["--perms", "1777", "--size", "268435456", "--tmpfs", "/tmp", "--perms", "1777", "--size", "67108864", "--tmpfs", "/var/tmp"]);
        for (n, root) in roots.iter().enumerate() {
            shell.arg("--overlay-src").arg(root).arg("--overlay").arg(place(&format!("up{n}"))?).arg(place(&format!("work{n}"))?).arg(root);
        }
        let closed = closed(home, roots);
        for path in &closed {
            if path.is_file() {
                shell.arg("--ro-bind").arg(&shut).arg(path);
            } else {
                shell.args(["--perms", "0000", "--tmpfs"]).arg(path).arg("--remount-ro").arg(path);
            }
        }
        shell.arg("--bind").arg(&flag).arg("/run/pokko").args(["--remount-ro", "/"]).arg("--chdir").arg(home);

        let (rules, feed) = pipe().ok_or(Stop::Unable)?;
        let (info, said) = pipe().ok_or(Stop::Unable)?;
        // Smaller than what a pipe holds: this never waits.
        std::io::Write::write_all(&mut std::fs::File::from(feed), &filter().ok_or(Stop::Unable)?).map_err(|_| Stop::Unable)?;
        shell.args(["--seccomp", &rules.as_raw_fd().to_string(), "--info-fd", &said.as_raw_fd().to_string()]);
        // One flag tells a command that failed from a trial that never started, the other that it
        // left something running, whose work is not over.
        const FRAME: &str = ": > /run/pokko/started
            (ulimit -u 1024) 2> /dev/null && ulimit -u 1024; (ulimit -p 1024) 2> /dev/null && ulimit -p 1024
            /bin/sh -c \"$1\"; code=$?
            set -- /proc/[0-9]*; [ $# -gt 2 ] && : > /run/pokko/left
            exit $code";
        shell.args(["--", "/bin/sh", "-c", FRAME, "sh", command]);
        shell.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).env_clear();
        shell.envs(std::env::vars_os().filter(|(name, _)| name.to_str().is_some_and(|n| VARIABLES.contains(&n) || n.starts_with("LC_"))));
        let given = [rules.as_raw_fd(), said.as_raw_fd()];
        // SAFETY: only calls allowed between fork and exec, on valid pointers.
        unsafe {
            shell.pre_exec(move || {
                // Nothing that Nest, or a library of its window, has open goes inside.
                if libc::syscall(libc::SYS_close_range, 3 as libc::c_uint, libc::c_uint::MAX, libc::CLOSE_RANGE_CLOEXEC as libc::c_uint) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                for fd in given {
                    if libc::fcntl(fd, libc::F_SETFD, 0) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                libc::nice(5);
                for (what, most) in [(libc::RLIMIT_FSIZE, 4 << 30), (libc::RLIMIT_CORE, 0)] {
                    libc::setrlimit(what, &libc::rlimit { rlim_cur: most, rlim_max: most });
                }
                // Short of memory, the system stops the trial and not the user's programs.
                let score = libc::open(c"/proc/self/oom_score_adj".as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
                if score >= 0 {
                    libc::write(score, c"1000".as_ptr().cast(), 4);
                }
                Ok(())
            });
        }
        let mut child = shell.spawn().map_err(|_| Stop::Unable)?;
        drop((rules, said));
        let started = Instant::now();
        let inside = Inside::new(info);
        let floor = ROOM.max(before.saturating_sub(FILL));
        let status = loop {
            if let Ok(Some(status)) = child.try_wait() {
                break status;
            }
            if started.elapsed() > TIMEOUT || free(&scratch.0) < floor || memory() < MEMORY {
                // Everything inside dies with it.
                let _ = child.kill();
                let _ = child.wait();
                inside.over();
                return Err(Stop::TooLong);
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let there = |name: &str| flag.join(name).symlink_metadata().is_ok();
        if !there("started") {
            return Err(Stop::Unable);
        }
        if !inside.over() {
            return Err(Stop::TooLong);
        }
        let mut look = Look { until: Instant::now() + READING, cut: false, bytes: 256 << 20 };
        let mut outcome = Outcome::default();
        for (n, root) in roots.iter().enumerate() {
            look.compare(&scratch.0.join(format!("up{n}")), root, &mut outcome);
        }
        let noise: Vec<PathBuf> = NOISE.iter().map(|n| home.join(n)).collect();
        let quiet = |path: &PathBuf| !noise.iter().any(|n| path.starts_with(n));
        outcome.changed.retain(quiet);
        outcome.made.retain(quiet);
        look.follow_moves(&mut outcome, &scratch.0, roots);
        outcome.outside = outside(command, home, roots, &closed);
        // Out of time before the end: half of the truth would be a lie.
        if Instant::now() > look.until {
            return Err(Stop::TooLong);
        }
        outcome.finished = status.success() && !there("left") && !look.cut;
        Ok(outcome)
    }

    /// The overlay marks a deleted file with a device numbered 0.
    fn is_whiteout(meta: &std::fs::Metadata) -> bool {
        meta.file_type().is_char_device() && meta.rdev() == 0
    }

    /// A folder deleted then made again: what it had before does not show through.
    fn is_opaque(path: &Path) -> bool {
        let mut value = [0u8; 4];
        // SAFETY: valid strings, and the buffer is as long as announced.
        let read = unsafe { libc::lgetxattr(cstring(path).as_ptr(), c"user.overlay.opaque".as_ptr(), value.as_mut_ptr().cast(), value.len()) };
        read == 1 && value[0] == b'y'
    }

    type Mark = (u64, i64, i64);
    fn mark(meta: &std::fs::Metadata) -> Mark {
        (meta.len(), meta.mtime(), meta.mtime_nsec())
    }

    /// Reads what the command left. Never by calling itself: it could leave a folder a million deep.
    struct Look {
        until: Instant,
        /// Something was not looked at.
        cut: bool,
        /// Left to read to tell a moved file from one that only looks like it.
        bytes: u64,
    }

    impl Look {
        /// What a folder holds. The command may have locked one of the copy (`ours`).
        fn list(&mut self, dir: &Path, depth: usize, ours: bool) -> Vec<std::fs::DirEntry> {
            if depth > DEEP || Instant::now() > self.until {
                self.cut = true;
                return Vec::new();
            }
            if ours {
                let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
            }
            match std::fs::read_dir(dir) {
                Ok(entries) => entries.flatten().collect(),
                Err(_) => {
                    self.cut = true;
                    Vec::new()
                }
            }
        }

        /// What the command wrote (`upper`) against the real folder.
        fn compare(&mut self, upper: &Path, real: &Path, out: &mut Outcome) {
            let mut left = vec![(upper.to_path_buf(), real.to_path_buf(), 0)];
            while let Some((upper, real, depth)) = left.pop() {
                let mut seen = HashSet::new();
                let opaque = is_opaque(&upper);
                for entry in self.list(&upper, depth, true) {
                    let (up, path) = (entry.path(), real.join(entry.file_name()));
                    let Ok(after) = std::fs::symlink_metadata(&up) else {
                        self.cut = true;
                        continue;
                    };
                    seen.insert(entry.file_name());
                    let before = std::fs::symlink_metadata(&path).ok();
                    if is_whiteout(&after) {
                        if before.is_some() {
                            out.gone.push(path);
                        }
                        continue;
                    }
                    match before {
                        Some(old) if old.is_dir() && after.is_dir() => {
                            if old.mode() != after.mode() {
                                out.changed.push(path.clone());
                            }
                            left.push((up, path, depth + 1));
                        }
                        Some(old) if old.is_file() && after.is_file() => {
                            // In the overlay means opened for writing, which is not changed yet. The dates
                            // prove nothing: a command can put them back.
                            if old.mode() != after.mode() || !self.same(&up, &path) {
                                out.changed.push(path);
                            }
                        }
                        Some(old) if old.is_symlink() && after.is_symlink() && std::fs::read_link(&up).ok() == std::fs::read_link(&path).ok() => {}
                        Some(_) => {
                            out.gone.push(path.clone());
                            out.made.push(path);
                        }
                        None if after.is_dir() || after.is_file() || after.is_symlink() => out.made.push(path),
                        None => {}
                    }
                }
                if opaque {
                    out.gone.extend(self.list(&real, depth, false).into_iter().filter(|e| !seen.contains(&e.file_name())).map(|e| e.path()));
                }
            }
        }

        /// The same content? Not read to the end in time means no.
        fn same(&self, a: &Path, b: &Path) -> bool {
            // A pipe put there in the meantime would never answer.
            let open = |p: &Path| std::os::unix::fs::OpenOptionsExt::custom_flags(std::fs::File::options().read(true), libc::O_NOFOLLOW | libc::O_NONBLOCK).open(p).ok();
            let (Some(mut a), Some(mut b)) = (open(a), open(b)) else { return false };
            if a.metadata().map(|m| m.len()).ok() != b.metadata().map(|m| m.len()).ok() {
                return false;
            }
            let (mut x, mut y) = (vec![0u8; 1 << 18], vec![0u8; 1 << 18]);
            while Instant::now() < self.until {
                let Ok(n) = a.read(&mut x) else { return false };
                if n == 0 {
                    return true;
                }
                if b.read_exact(&mut y[..n]).is_err() || x[..n] != y[..n] {
                    return false;
                }
            }
            false
        }

        /// Every file under `at`, as seen from `shown`, with where it is.
        fn inside(&mut self, at: &Path, shown: &Path, ours: bool, found: &mut Vec<(PathBuf, Mark, PathBuf)>) {
            let mut left = vec![(at.to_path_buf(), shown.to_path_buf(), 0)];
            while let Some((at, shown, depth)) = left.pop() {
                match std::fs::symlink_metadata(&at) {
                    Ok(meta) if meta.is_dir() => {
                        for entry in self.list(&at, depth, ours) {
                            left.push((entry.path(), shown.join(entry.file_name()), depth + 1));
                        }
                    }
                    Ok(meta) if !is_whiteout(&meta) => found.push((shown, mark(&meta), at)),
                    _ => {}
                }
                if found.len() >= MANY {
                    self.cut = true;
                    return;
                }
            }
        }

        /// A file gone from here and new there, with the same size, date and content, was moved.
        fn follow_moves(&mut self, out: &mut Outcome, scratch: &Path, roots: &[PathBuf]) {
            let mut arrived = Vec::new();
            for path in &out.made {
                if let Some(at) = in_scratch(path, scratch, roots) {
                    self.inside(&at, path, true, &mut arrived);
                }
            }
            out.made_files = arrived.len();
            let mut new: HashMap<Mark, Vec<(PathBuf, PathBuf)>> = HashMap::new();
            for (path, mark, at) in arrived {
                new.entry(mark).or_default().push((path, at));
            }
            for path in &out.gone {
                let mut left = Vec::new();
                self.inside(path, path, false, &mut left);
                let total = left.len();
                let mut to = Vec::new();
                for (file, mark, _) in &left {
                    let Some(alike) = new.get_mut(mark).filter(|s| !s.is_empty()) else { continue };
                    let at = alike.iter().position(|(p, _)| p.file_name() == file.file_name()).unwrap_or(0);
                    // Read while it stays quick: a file that only looks the same was destroyed, not moved.
                    let checked = self.bytes >= mark.0;
                    self.bytes -= if checked { mark.0 } else { 0 };
                    if file.is_symlink() || !checked || self.same(file, &alike[at].1) {
                        to.push((file.clone(), alike.swap_remove(at).0));
                    }
                }
                out.made_files = out.made_files.saturating_sub(to.len());
                out.gone_files = (out.gone_files + total - to.len()).min(MANY);
                // A whole folder that went elsewhere is one move, not a thousand.
                match whole(path, &to, total) {
                    Some(folder) => out.moved.push((path.clone(), folder)),
                    None => out.moved.extend(to),
                }
            }
            for list in [&mut out.gone, &mut out.changed, &mut out.made] {
                list.sort();
            }
            out.moved.sort();
        }
    }

    /// Where a real path is in what the command wrote.
    fn in_scratch(path: &Path, scratch: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
        // The deepest root holds it.
        let (n, root) = roots.iter().enumerate().filter(|(_, r)| path.starts_with(r)).max_by_key(|(_, r)| r.components().count())?;
        Some(scratch.join(format!("up{n}")).join(path.strip_prefix(root).ok()?))
    }

    fn whole(from: &Path, moved: &[(PathBuf, PathBuf)], total: usize) -> Option<PathBuf> {
        if moved.is_empty() || moved.len() != total || !from.is_dir() {
            return None;
        }
        let root = |(a, b): &(PathBuf, PathBuf)| {
            let rest = a.strip_prefix(from).ok()?;
            b.ends_with(rest).then(|| b.ancestors().nth(rest.components().count()).map(Path::to_path_buf)).flatten()
        };
        let folder = root(&moved[0])?;
        moved.iter().all(|m| root(m).as_ref() == Some(&folder)).then_some(folder)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Tests run side by side, trials don't.
        fn run(command: &str, home: &Path) -> Option<Outcome> {
            static TURN: Mutex<()> = Mutex::new(());
            let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
            let before = Instant::now();
            let said = super::run(command, home);
            // Once, not once per disk, and always before the server stops waiting.
            assert!(before.elapsed() < TIMEOUT + READING + Duration::from_secs(1), "too slow: {command}");
            said
        }

        fn home(name: &str) -> PathBuf {
            let dir = std::env::temp_dir().join(format!("pokko-trial-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            for (file, content) in [("Docs/a.txt", "a"), ("Docs/b.txt", "b"), ("Photos/1.jpg", "one"), ("Photos/2024/2.jpg", "two2"), ("list.txt", "x\n")] {
                std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
                std::fs::write(dir.join(file), content).unwrap();
            }
            dir.canonicalize().unwrap()
        }

        /// Every file with its content, to check that a trial touched nothing.
        fn picture(home: &Path) -> Vec<(PathBuf, Vec<u8>)> {
            let mut found = Vec::new();
            Look { until: Instant::now() + READING, cut: false, bytes: 0 }.inside(home, home, false, &mut found);
            found.sort();
            found.into_iter().map(|(p, _, _)| (p.clone(), std::fs::read(&p).unwrap_or_default())).collect()
        }

        /// `None` where bubblewrap cannot do it (an old one, or forbidden): nothing to test there.
        fn tried(command: &str, home: &Path) -> Option<Outcome> {
            if !available() {
                eprintln!("skipped: no bubblewrap with overlays here");
                return None;
            }
            let before = picture(home);
            let outcome = run(command, home).unwrap_or_else(|| panic!("no trial: {command}"));
            assert!(picture(home) == before, "a trial must not touch anything: {command}");
            Some(outcome)
        }

        #[test]
        fn a_trial_says_what_would_change_and_changes_nothing() {
            let home = home("trial");
            let Some(out) = tried("rm Docs/a.txt; echo more >> list.txt; mv Photos Images; mkdir new; echo n > new/n", &home) else { return };
            assert_eq!(out.gone, [home.join("Docs/a.txt"), home.join("Photos")]);
            assert_eq!(out.changed, [home.join("list.txt")]);
            assert_eq!(out.moved, [(home.join("Photos"), home.join("Images"))], "one folder moved, not two files");
            assert_eq!((out.gone_files, out.made_files), (1, 1));
            assert!(out.finished && out.outside.is_empty());
            std::fs::remove_dir_all(&home).unwrap();
        }

        #[test]
        fn files_sorted_into_folders_are_moves() {
            let home = home("sort");
            let Some(out) = tried("mkdir Texts && mv Docs/*.txt Texts/", &home) else { return };
            assert_eq!(out.moved, [(home.join("Docs/a.txt"), home.join("Texts/a.txt")), (home.join("Docs/b.txt"), home.join("Texts/b.txt"))]);
            assert_eq!((out.gone_files, out.made_files), (0, 0), "nothing is lost, nothing is new");
            std::fs::remove_dir_all(&home).unwrap();
        }

        #[test]
        fn a_folder_emptied_and_made_again_loses_its_files() {
            let home = home("opaque");
            let Some(out) = tried("rm -rf Docs && mkdir Docs && echo new > Docs/b.txt", &home) else { return };
            assert_eq!(out.gone, [home.join("Docs/a.txt")]);
            assert_eq!(out.changed, [home.join("Docs/b.txt")]);
            std::fs::remove_dir_all(&home).unwrap();
        }

        #[test]
        fn reading_or_touching_changes_nothing() {
            let home = home("read");
            let Some(out) = tried("cat list.txt; touch Docs/a.txt; echo x > .cache-me; rm .cache-me", &home) else { return };
            assert!(out.gone.is_empty() && out.changed.is_empty() && out.made.is_empty(), "{out:?}");
            std::fs::remove_dir_all(&home).unwrap();
        }

        #[test]
        fn a_trial_reaches_no_program_and_no_network() {
            let home = home("walls");
            let Some(_) = tried("true", &home) else { return };
            // A socket in the home, like the one of a key agent or of Docker Desktop.
            let socket = std::os::unix::net::UnixListener::bind(home.join("agent.sock")).unwrap();
            socket.set_nonblocking(true).unwrap();
            let web = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            web.set_nonblocking(true).unwrap();
            let port = web.local_addr().unwrap().port();
            let command = format!(
                "python3 -c \"import socket; s=socket.socket(socket.AF_UNIX); s.connect('agent.sock')\"; python3 -c \"import socket; socket.create_connection(('127.0.0.1',{port}),2)\"; kill -9 {}",
                std::process::id()
            );
            let out = run(&command, &home).unwrap();
            assert!(socket.accept().is_err(), "a program outside was reached");
            assert!(web.accept().is_err(), "the network was reached");
            assert!(!out.finished);
            std::fs::remove_dir_all(&home).unwrap();
        }

        #[test]
        fn a_trial_that_lasts_says_nothing() {
            let home = home("long");
            if !available() {
                return;
            }
            assert!(run("sleep 60", &home).is_none());
            // Not tried again right before running it.
            let again = Instant::now();
            assert!(super::run("sleep 60", &home).is_none());
            assert!(again.elapsed() < Duration::from_secs(1));
            std::fs::remove_dir_all(&home).unwrap();
        }

        #[test]
        fn places_out_of_reach_are_named() {
            let home = home("outside");
            let elsewhere = std::env::temp_dir().join(format!("pokko-nest-else-{}", std::process::id()));
            std::fs::create_dir_all(&elsewhere).unwrap();
            let elsewhere = elsewhere.canonicalize().unwrap();
            let roots = [home.clone()];
            assert_eq!(outside(&format!("rm -rf {}/*", elsewhere.display()), &home, &roots, &[]), std::slice::from_ref(&elsewhere));
            // The system cannot be changed without the password: nothing to warn about.
            assert!(outside("cat /etc/hosts > /dev/null; rm ~/Docs/a.txt", &home, &roots, &[]).is_empty());
            // Inside the home, but closed to the trial.
            assert_eq!(outside("rm ~/Docs/a.txt", &home, &roots, &[home.join("Docs")]), [home.join("Docs")]);
            std::fs::remove_dir_all(&elsewhere).unwrap();
            std::fs::remove_dir_all(&home).unwrap();
        }

        #[test]
        fn a_service_listening_in_a_system_folder_is_out_of_reach() {
            let home = home("service");
            if !available() {
                return;
            }
            // Where a database, Docker or the desktop listen is simply not there.
            let places = "/run/user /run/docker.sock /var/run /var/lib/mysql /tmp/.X11-unix /sys /root /dev/dri /dev/vsock";
            let Some(out) = tried(&format!("for p in {places}; do test ! -e $p || touch \"found$(echo $p | tr / -)\"; done"), &home) else { return };
            assert!(out.finished && out.made.is_empty(), "{:?}", out.made);
            std::fs::remove_dir_all(&home).unwrap();
        }

        #[test]
        fn a_trial_sees_no_key_and_no_variable_of_ours() {
            let home = home("keys");
            for (file, content) in [(".ssh/id_ed25519", "key"), (".config/gh/hosts.yml", "token"), (".netrc", "password"), (".config/app/settings", "fine")] {
                std::fs::create_dir_all(home.join(file).parent().unwrap()).unwrap();
                std::fs::write(home.join(file), content).unwrap();
            }
            // A made-up variable: only a few known ones go inside.
            std::env::set_var("POKKO_TEST_TOKEN", "secret");
            let read = "cat .ssh/id_ed25519 || cat .config/gh/hosts.yml || cat .netrc || env | grep -q secret || ls .ssh | grep .";
            let Some(out) = tried(&format!("({read}) && touch leaked; cat .config/app/settings"), &home) else { return };
            assert!(out.made.is_empty(), "{out:?}");
            assert!(out.finished);
            // Named by the command, so the user is told the trial did not see it.
            let out = tried(&format!("rm -rf {0}/Docs {0}/.ssh", home.display()), &home).unwrap();
            assert_eq!((out.gone, out.outside, out.finished), (vec![home.join("Docs")], vec![home.join(".ssh")], false));
            std::fs::remove_dir_all(&home).unwrap();
        }

        #[test]
        fn a_trial_inherits_nothing_open() {
            let home = home("open");
            // A file of ours, left open the way a C library does it: programs started next inherit it.
            let precious = home.join("list.txt");
            let file = std::fs::File::options().append(true).open(&precious).unwrap();
            let fd = unsafe { libc::dup2(file.as_raw_fd(), 97) };
            let Some(_) = tried("echo broken >&97; echo broken > /proc/self/fd/97; true", &home) else { return };
            unsafe { libc::close(fd) };
            assert_eq!(std::fs::read_to_string(&precious).unwrap(), "x\n");
            std::fs::remove_dir_all(&home).unwrap();
        }

        #[test]
        fn the_system_keys_and_virtual_machines_are_out_of_reach() {
            let home = home("kernel");
            let keyctl = libc::SYS_keyctl;
            // 1 is EPERM, 97 EAFNOSUPPORT.
            let code = format!(
                "import ctypes,socket,sys\nc=ctypes.CDLL(None,use_errno=True)\nassert c.syscall({keyctl},0,-4,0)==-1 and ctypes.get_errno()==1\ntry:\n  socket.socket(40,socket.SOCK_STREAM); sys.exit(1)\nexcept OSError as e:\n  assert e.errno==97\nsocket.socket(socket.AF_UNIX); socket.socket(socket.AF_INET)"
            );
            std::fs::write(home.join("k.py"), code).unwrap();
            let Some(out) = tried("command -v python3 > /dev/null || exit 0; python3 k.py", &home) else { return };
            assert!(out.finished, "{out:?}");
            let out = tried("unshare -U true", &home).unwrap();
            assert!(!out.finished, "no box inside the box");
            std::fs::remove_dir_all(&home).unwrap();
        }

        #[test]
        fn what_goes_on_in_the_background_is_said_and_stopped() {
            let home = home("after");
            let marker = format!("{}.5", 7000 + std::process::id());
            let Some(out) = tried(&format!("(sleep {marker}; rm -rf Docs) & nohup setsid sleep {marker} > /dev/null 2>&1 & exit 0"), &home) else { return };
            assert!(!out.finished, "it was not over: {out:?}");
            let alive = std::fs::read_dir("/proc").unwrap().flatten().any(|p| std::fs::read(p.path().join("cmdline")).is_ok_and(|c| c.starts_with(b"sleep\0") && c.windows(marker.len()).any(|w| w == marker.as_bytes())));
            assert!(!alive, "nothing outlives a trial");
            std::fs::remove_dir_all(&home).unwrap();
        }

        #[test]
        fn a_change_with_the_old_date_put_back_is_seen() {
            let home = home("date");
            let Some(out) = tried("cp -p list.txt ref && printf 'y\\n' > list.txt && touch -r ref list.txt && rm ref", &home) else { return };
            assert_eq!(out.changed, [home.join("list.txt")]);
            // Same size, same date, other content: destroyed, not moved.
            let out = tried("cp -p Docs/a.txt r && rm Docs/a.txt && printf z > Docs/c.txt && touch -r r Docs/c.txt && rm r", &home).unwrap();
            assert_eq!((out.moved.len(), out.gone_files, out.made_files), (0, 1, 1), "{out:?}");
            std::fs::remove_dir_all(&home).unwrap();
        }

        #[test]
        fn other_permissions_are_a_change() {
            let home = home("modes");
            std::fs::set_permissions(home.join("Docs"), std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::set_permissions(home.join("list.txt"), std::fs::Permissions::from_mode(0o644)).unwrap();
            let Some(out) = tried("chmod 700 Docs; chmod 600 list.txt; chmod 000 Photos", &home) else { return };
            assert_eq!(out.changed, [home.join("Docs"), home.join("Photos"), home.join("list.txt")]);
            assert!(out.gone.is_empty() && out.finished, "{out:?}");
            std::fs::remove_dir_all(&home).unwrap();
        }

        #[test]
        fn a_folder_without_end_and_a_huge_file_do_not_hurt() {
            let home = home("huge");
            let Some(out) = tried("python3 -c 'import os\nfor i in range(8000): os.mkdir(\"d\"); os.chdir(\"d\")'", &home) else { return };
            assert!(!out.finished, "too deep to be read to the end");
            // More than what one file may hold.
            let out = tried("truncate -s 5G big && echo no", &home).unwrap();
            assert!(!out.finished);
            // The folder of the trial goes away, however deep.
            let mine = format!("pokko-nest-{}-", std::process::id());
            let left = || std::fs::read_dir(BASE).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&mine)).count();
            let since = Instant::now();
            while left() > 0 && since.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(50));
            }
            assert_eq!(left(), 0, "a trial leaves nothing behind");
            std::fs::remove_dir_all(&home).unwrap();
        }

        #[test]
        fn a_flood_of_programs_stays_inside() {
            let home = home("flood");
            let Some(out) = tried("n=0; while [ $n -lt 3000 ]; do sleep 4 & n=$((n+1)); done 2> /dev/null; echo $n > count", &home) else { return };
            // The shell gives up long before 3000.
            assert!(!out.finished, "{out:?}");
            std::fs::remove_dir_all(&home).unwrap();
        }

        #[test]
        fn strange_names_are_still_files() {
            let home = home("names");
            std::fs::write(home.join("-rf"), "x").unwrap();
            std::fs::write(home.join("a\nb \u{202e}gpj.sh"), "x").unwrap();
            let Some(out) = tried("rm -- -rf a*", &home) else { return };
            assert_eq!(out.gone, [home.join("-rf"), home.join("a\nb \u{202e}gpj.sh")]);
            std::fs::remove_dir_all(&home).unwrap();
        }
    }
}
