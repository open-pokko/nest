//! Going back: what a Pok deletes, replaces or moves is kept aside first, for a few days, so that
//! one click puts it back. What was changed since is never touched.
//!
//! Other people can write in some folders (a shared disk), and time passes between an action and its
//! undo. So a path is never trusted twice: it is opened folder by folder without following any link,
//! and nothing is ever written over something else.

use crate::trial::{Outcome, DEEP, MANY};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{Error, ErrorKind, Result as Done};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const KEEP: usize = 30;
const DAYS: Duration = Duration::from_secs(7 * 86_400);
/// Real copies for one action, when the disk cannot share the blocks.
const COPIES: u64 = 300 << 20;
/// Kept for one action, and for all of them: someone who deletes 50 GB wants the room back.
const ONE: u64 = 2 << 30;
const ALL: u64 = 5 << 30;
/// Setting aside must not make the user wait.
const SLOW: Duration = Duration::from_secs(10);

/// One path, and what was there before: stored under its number, or nothing (something new).
#[derive(Clone, Serialize, Deserialize)]
struct Kept {
    n: usize,
    path: PathBuf,
    had: bool,
    /// A folder that only got other permissions: the ones before.
    mode: Option<u32>,
    /// How the stored one looked, and how the real one looked once the Pok had finished.
    stored: String,
    left: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    /// The date, in milliseconds.
    pub id: u64,
    pub place: u64,
    pub host: String,
    pub who: String,
    pub what: String,
    pub undone: bool,
    size: u64,
    kept: Vec<Kept>,
}

/// What is set aside, before the action.
pub struct Pending {
    id: u64,
    dir: PathBuf,
    size: u64,
    kept: Vec<Kept>,
    /// What should be gone afterwards. Otherwise the action did something else than what was tried.
    gone: Vec<PathBuf>,
}

static KNOWN: Mutex<Option<Vec<Entry>>> = Mutex::new(None);

fn store() -> PathBuf {
    #[cfg(test)]
    return std::env::temp_dir().canonicalize().unwrap().join(format!("pokko-nest-undo-{}", std::process::id()));
    #[cfg(not(test))]
    dirs::data_local_dir().unwrap_or_default().join("pokko-nest").join("undo")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Too old, or dated from a clock that was wrong.
fn expired(id: u64, now: u64) -> bool {
    id.abs_diff(now) > DAYS.as_millis() as u64
}

/// Works on the list kept in memory, read from the disk the first time.
fn with<T>(work: impl FnOnce(&mut Vec<Entry>) -> T) -> T {
    let mut known = KNOWN.lock().unwrap_or_else(|p| p.into_inner());
    work(known.get_or_insert_with(|| {
        let mut all = Vec::new();
        for folder in std::fs::read_dir(store()).into_iter().flatten().flatten() {
            match std::fs::read(folder.path().join("entry.json")).ok().and_then(|b| serde_json::from_slice::<Entry>(&b).ok()) {
                Some(entry) => all.push(entry),
                // Stopped in the middle: nobody can use it.
                None => sweep(&folder.path()),
            }
        }
        all.sort_by_key(|e| e.id);
        all
    }))
}

fn folder(id: u64) -> PathBuf {
    store().join(id.to_string())
}

/// Forgets what is too old. Called at the start, then every hour: nobody has to use a Pok for that.
pub fn prune() {
    let now = now();
    let old = with(|all| {
        let (old, kept) = std::mem::take(all).into_iter().partition(|e| expired(e.id, now));
        *all = kept;
        old
    });
    for entry in old as Vec<Entry> {
        sweep(&folder(entry.id));
    }
}

/// Removes a folder of ours, whatever a command left in it: locked, or so deep that its path has no
/// name any more. Each folder found is first brought to the top, so nothing is ever far away.
pub fn sweep(root: &Path) {
    let is_dir = |p: &Path| p.symlink_metadata().is_ok_and(|m| m.is_dir());
    if !is_dir(root) {
        let _ = std::fs::remove_file(root);
        return;
    }
    let mut count = 0;
    let mut left = vec![root.to_path_buf()];
    while let Some(dir) = left.pop() {
        unlock(&dir);
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if !is_dir(&path) {
                let _ = std::fs::remove_file(&path);
            } else if dir == root {
                left.push(path);
            } else {
                count += 1;
                let near = root.join(format!(".sweep-{count}"));
                unlock(&path);
                if std::fs::rename(&path, &near).is_ok() {
                    left.push(near);
                }
            }
        }
        if dir != root {
            let _ = std::fs::remove_dir(&dir);
        }
    }
    let _ = std::fs::remove_dir(root);
}

/// Lets us work in a folder of ours.
fn unlock(_dir: &Path) {
    #[cfg(unix)]
    let _ = std::fs::set_permissions(_dir, std::os::unix::fs::PermissionsExt::from_mode(0o700));
}

#[cfg(unix)]
fn mode(meta: &std::fs::Metadata) -> u32 {
    std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o7777
}
#[cfg(not(unix))]
fn mode(meta: &std::fs::Metadata) -> u32 {
    meta.permissions().readonly().into()
}

/// The folder of a path, opened step by step without following a link, and the path to use instead:
/// nobody can make it lead somewhere else afterwards. `make`: adds the folders that are gone.
#[cfg(target_os = "linux")]
fn hold(path: &Path, make: bool) -> Done<(std::os::fd::OwnedFd, PathBuf)> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    let odd = || Error::from(ErrorKind::InvalidInput);
    let name = path.file_name().ok_or_else(odd)?;
    let open = |at: i32, name: &std::ffi::CStr| {
        // SAFETY: a valid string; the descriptor is ours.
        let fd = unsafe { libc::openat(at, name.as_ptr(), libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
        if fd < 0 { Err(Error::last_os_error()) } else { Ok(unsafe { OwnedFd::from_raw_fd(fd) }) }
    };
    let mut dir = open(libc::AT_FDCWD, c"/")?;
    for part in path.parent().ok_or_else(odd)?.components() {
        let part = match part {
            Component::RootDir => continue,
            Component::Normal(part) => std::ffi::CString::new(part.as_bytes()).map_err(|_| odd())?,
            _ => return Err(odd()),
        };
        dir = match open(dir.as_raw_fd(), &part) {
            Err(error) if make && error.kind() == ErrorKind::NotFound => {
                // SAFETY: a valid string and an open folder.
                unsafe { libc::mkdirat(dir.as_raw_fd(), part.as_ptr(), 0o755) };
                open(dir.as_raw_fd(), &part)?
            }
            other => other?,
        };
    }
    let real = Path::new("/proc/self/fd").join(dir.as_raw_fd().to_string()).join(name);
    Ok((dir, real))
}

/// Elsewhere, only files written by a Pok itself are kept: checking that no link appeared is enough.
#[cfg(not(target_os = "linux"))]
fn hold(path: &Path, make: bool) -> Done<((), PathBuf)> {
    let odd = || Error::from(ErrorKind::InvalidInput);
    let parent = path.parent().ok_or_else(odd)?;
    if make {
        std::fs::create_dir_all(parent)?;
    }
    if crate::policy::resolve(&parent.to_string_lossy(), parent) != parent || path.file_name().is_none() {
        return Err(odd());
    }
    Ok(((), path.into()))
}

/// What is at this path, in a few words: enough to tell whether it changed. `-` for nothing, and
/// `?` when it cannot be told, which is never the same as anything.
fn stamp(path: &Path) -> String {
    stamp_of(path).unwrap_or_else(|| "?".into())
}

fn same(a: &str, b: &str) -> bool {
    a == b && a != "?"
}

fn stamp_of(path: &Path) -> Option<String> {
    let describe = |path: &Path, meta: &std::fs::Metadata| {
        if meta.is_symlink() {
            return format!("link {:?}", std::fs::read_link(path).unwrap_or_default());
        }
        if meta.is_dir() {
            return format!("folder {:o}", mode(meta));
        }
        let date = meta.modified().ok().and_then(|d| d.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
        format!("{} {:o} {} {date}", if meta.is_file() { "file" } else { "other" }, mode(meta), meta.len())
    };
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == ErrorKind::NotFound => return Some("-".into()),
        Err(_) => return None,
    };
    let top = describe(path, &meta);
    if !meta.is_dir() {
        return Some(top);
    }
    // Every name and what it is, added up: the order of a folder means nothing.
    let (mut count, mut sum) = (0usize, 0u64);
    let mut left = vec![(path.to_path_buf(), 0)];
    while let Some((dir, depth)) = left.pop() {
        if depth > DEEP {
            return None;
        }
        for entry in std::fs::read_dir(&dir).ok()? {
            let one = entry.ok()?.path();
            let meta = one.symlink_metadata().ok()?;
            count += 1;
            if count > MANY {
                return None;
            }
            let line = format!("{:?} {}", one.strip_prefix(path).ok()?, describe(&one, &meta));
            // FNV-1a.
            sum = sum.wrapping_add(line.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)));
            if meta.is_dir() {
                left.push((one, depth + 1));
            }
        }
    }
    Some(format!("{top} {count} {sum:x}"))
}

/// Shares the blocks of a file with a new one, on the disks that can (btrfs, XFS…).
#[cfg(target_os = "linux")]
fn clone(from: &std::fs::File, to: &std::fs::File) -> bool {
    use std::os::fd::AsRawFd;
    // SAFETY: two open files.
    unsafe { libc::ioctl(to.as_raw_fd(), libc::FICLONE as _, from.as_raw_fd()) == 0 }
}

#[cfg(not(target_os = "linux"))]
fn clone(_from: &std::fs::File, _to: &std::fs::File) -> bool {
    false
}

/// What some programs note beside the content: tags, the site a file came from, finer permissions.
#[cfg(target_os = "linux")]
fn notes(from: &std::fs::File, to: &std::fs::File) {
    use std::os::fd::AsRawFd;
    let (from, to) = (from.as_raw_fd(), to.as_raw_fd());
    let (mut names, mut value) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    // SAFETY: two open files, and buffers as long as announced; each name ends with a zero.
    unsafe {
        let length = libc::flistxattr(from, names.as_mut_ptr().cast(), names.len());
        for name in names[..length.max(0) as usize].split_inclusive(|b| *b == 0) {
            let size = libc::fgetxattr(from, name.as_ptr().cast(), value.as_mut_ptr().cast(), value.len());
            if size >= 0 {
                libc::fsetxattr(to, name.as_ptr().cast(), value.as_ptr().cast(), size as usize, 0);
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn notes(_from: &std::fs::File, _to: &std::fs::File) {}

struct Budget {
    /// Real copies, all that is kept, and how many files.
    copies: u64,
    total: u64,
    files: usize,
    until: Instant,
}

/// Opens what is there, and never what it points to. A pipe nobody writes to does not block.
fn open(path: &Path) -> Done<std::fs::File> {
    let mut options = std::fs::File::options();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    options.open(path)
}

/// Keeps a copy of a file or a folder. `leaves`: it is about to be deleted, so another name for the
/// same file can do when it is too big to copy; a file about to be written to needs a real copy.
fn copy(from: &Path, to: &Path, leaves: bool, budget: &mut Budget, depth: usize) -> Done<()> {
    let full = || Error::from(ErrorKind::StorageFull);
    budget.files = budget.files.checked_sub(1).ok_or_else(full)?;
    if depth > DEEP || Instant::now() > budget.until {
        return Err(full());
    }
    let meta = std::fs::symlink_metadata(from)?;
    if meta.is_symlink() {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(std::fs::read_link(from)?, to);
        #[cfg(not(unix))]
        return Err(ErrorKind::Unsupported.into());
    }
    if !meta.is_dir() && !meta.is_file() {
        // The socket or the pipe of a program: nothing to keep.
        return Ok(());
    }
    let source = open(from)?;
    // The one that is open, whatever the name leads to by now.
    let meta = source.metadata()?;
    let dates = std::fs::FileTimes::new().set_modified(meta.modified()?);
    if meta.is_dir() {
        std::fs::create_dir(to)?;
        unlock(to);
        #[cfg(target_os = "linux")]
        let from = &Path::new("/proc/self/fd").join(std::os::fd::AsRawFd::as_raw_fd(&source).to_string());
        for entry in std::fs::read_dir(from)? {
            let name = entry?.file_name();
            copy(&from.join(&name), &to.join(&name), leaves, budget, depth + 1)?;
        }
        let target = open(to)?;
        notes(&source, &target);
        let _ = target.set_times(dates);
        return std::fs::set_permissions(to, meta.permissions());
    }
    budget.total = budget.total.checked_sub(meta.len()).ok_or_else(full)?;
    let mut options = std::fs::File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut target = options.open(to)?;
    if !clone(&source, &target) {
        if budget.copies < meta.len() {
            drop(target);
            std::fs::remove_file(to)?;
            return if leaves { std::fs::hard_link(from, to) } else { Err(full()) };
        }
        budget.copies -= meta.len();
        std::io::copy(&mut &source, &mut target)?;
    }
    notes(&source, &target);
    target.set_permissions(meta.permissions())?;
    target.set_times(dates)
}

/// The room there is for one action.
fn room() -> u64 {
    #[cfg(target_os = "linux")]
    {
        let home = dirs::home_dir().unwrap_or_default();
        ONE.min(crate::trial::free(&home) / 2)
    }
    #[cfg(not(target_os = "linux"))]
    ONE
}

/// Could all of this be kept? Said on the card, so that nobody counts on an undo that will not be there.
pub fn can(outcome: &Outcome) -> bool {
    let (until, mut files) = (Instant::now() + Duration::from_secs(1), 0);
    let mut size = |paths: &[PathBuf], whole: bool| -> Option<u64> {
        let mut total = 0;
        let mut left: Vec<(PathBuf, usize)> = paths.iter().map(|p| (p.clone(), 0)).collect();
        while let Some((path, depth)) = left.pop() {
            let meta = path.symlink_metadata().ok()?;
            files += 1;
            if files > MANY || depth > DEEP || Instant::now() > until || path.to_str().is_none() && depth == 0 {
                return None;
            }
            if meta.is_dir() {
                if whole {
                    left.extend(std::fs::read_dir(&path).ok()?.flatten().map(|e| (e.path(), depth + 1)));
                }
            } else if meta.is_file() {
                open(&path).ok()?;
                total += meta.len();
            }
        }
        Some(total)
    };
    let (Some(gone), Some(changed)) = (size(&outcome.gone, true), size(&outcome.changed, false)) else { return false };
    changed <= COPIES && gone + changed <= room() && outcome.made.iter().all(|p| p.to_str().is_some())
}

fn private(dir: &Path) -> Done<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Sets aside what is about to go, to be written to or to appear. All or nothing: half an undo
/// would be worse than none.
pub fn keep(outcome: &Outcome) -> Option<Pending> {
    if outcome.gone.is_empty() && outcome.changed.is_empty() && outcome.made.is_empty() {
        return None;
    }
    std::fs::create_dir_all(store().parent()?).ok()?;
    let _ = private(&store());
    unlock(&store());
    let mut id = now();
    let dir = loop {
        match private(&folder(id)) {
            Ok(()) => break folder(id),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => id += 1,
            Err(_) => return None,
        }
    };
    let mut pending = Pending { id, dir, size: 0, kept: Vec::new(), gone: outcome.gone.iter().filter(|p| !outcome.made.contains(p)).cloned().collect() };
    let total = room();
    let mut budget = Budget { copies: COPIES, total, files: MANY, until: Instant::now() + SLOW };
    let all = outcome.gone.iter().map(|p| (p, true)).chain(outcome.changed.iter().map(|p| (p, false))).chain(outcome.made.iter().map(|p| (p, false)));
    let mut seen = std::collections::HashSet::new();
    for (path, leaves) in all.filter(|(p, _)| seen.insert(p.to_path_buf())) {
        let n = pending.kept.len();
        let aside = pending.dir.join(n.to_string());
        let mut kept = Kept { n, path: path.clone(), had: false, mode: None, stored: "-".into(), left: String::new() };
        // No parent yet: it is all new.
        let held = hold(path, false).ok();
        if let Some((_, real)) = &held {
            if let Ok(meta) = real.symlink_metadata() {
                if meta.is_dir() && !leaves {
                    kept.mode = Some(mode(&meta));
                } else {
                    kept.had = true;
                    copy(real, &aside, leaves, &mut budget, 0).ok()?; // dropped with what it kept
                    kept.stored = stamp(&aside);
                }
            }
        }
        pending.kept.push(kept);
    }
    pending.size = total - budget.total;
    Some(pending)
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.dir.join("entry.json").exists() {
            sweep(&self.dir);
        }
    }
}

impl Pending {
    /// The action is over. Returns the number to undo it if it changed anything, and whether that
    /// puts everything back, as far as one can tell (`sure`: what was tried is what was done).
    pub fn finish(mut self, place: u64, host: &str, who: &str, what: &str, sure: bool) -> Option<(u64, bool)> {
        let mut whole = sure;
        let mut kept = std::mem::take(&mut self.kept);
        kept.retain_mut(|k| {
            let aside = self.dir.join(k.n.to_string());
            let held = hold(&k.path, false);
            let now = held.as_ref().ok().map(|(_, real)| real.as_path());
            if let Some(before) = k.mode {
                let after = now.and_then(|p| p.symlink_metadata().ok()).filter(|m| m.is_dir()).map(|m| mode(&m));
                k.left = after.map_or("-".into(), |m| m.to_string());
                whole &= after.is_some_and(|m| m != before);
                return after.is_some_and(|m| m != before);
            }
            k.left = now.map_or("-".into(), stamp);
            if same(&k.left, &k.stored) {
                whole = false;
                sweep(&aside);
                return false;
            }
            // Only another name for the same file, and the command wrote in it: lost.
            if k.had && !same(&stamp(&aside), &k.stored) {
                whole = false;
                sweep(&aside);
                return false;
            }
            whole &= k.left == "-" || !self.gone.contains(&k.path);
            true
        });
        if kept.is_empty() {
            return None;
        }
        let entry = Entry { id: self.id, place, host: host.into(), who: who.into(), what: what.chars().take(200).collect(), undone: false, size: self.size, kept };
        write(&entry).ok()?;
        let old = with(|all| {
            all.push(entry);
            let mut old = Vec::new();
            while all.len() > 1 && (all.len() > KEEP || all.iter().map(|e| e.size).sum::<u64>() > ALL) {
                old.push(all.remove(0));
            }
            old
        });
        for entry in old {
            sweep(&folder(entry.id));
        }
        Some((self.id, whole))
    }
}

fn write(entry: &Entry) -> Done<()> {
    crate::config::replace(&folder(entry.id).join("entry.json"), &serde_json::to_vec(entry)?)
}

/// Gives another name, never one that is taken.
fn rename(from: &Path, to: &Path) -> Done<()> {
    // Moving a folder writes in it: one that is read-only is opened the time to move it.
    let locked = from.symlink_metadata().ok().filter(|m| m.is_dir() && mode(m) & 0o300 != 0o300 && cfg!(unix));
    if locked.is_some() {
        unlock(from);
    }
    let done = exclusive(from, to);
    if let Some(meta) = locked {
        let _ = std::fs::set_permissions(if done.is_ok() { to } else { from }, meta.permissions());
    }
    done
}

fn exclusive(from: &Path, to: &Path) -> Done<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let name = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|_| Error::from(ErrorKind::InvalidInput));
        let (a, b) = (name(from)?, name(to)?);
        // SAFETY: two valid strings.
        let done = unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::RENAME_NOREPLACE) };
        let error = Error::last_os_error();
        // Some disks don't know how to refuse.
        if done == 0 || !matches!(error.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS)) {
            return if done == 0 { Ok(()) } else { Err(error) };
        }
    }
    if to.symlink_metadata().is_ok() {
        return Err(ErrorKind::AlreadyExists.into());
    }
    std::fs::rename(from, to)
}

/// Puts one path back. `Err` leaves everything as it was.
fn restore(kept: &Kept, id: u64) -> Done<()> {
    let changed = || Error::from(ErrorKind::Other);
    let (_dir, real) = hold(&kept.path, kept.had)?;
    if let Some(before) = kept.mode {
        let meta = real.symlink_metadata()?;
        if !meta.is_dir() || mode(&meta).to_string() != kept.left {
            return Err(changed());
        }
        #[cfg(unix)]
        std::fs::set_permissions(&real, std::os::unix::fs::PermissionsExt::from_mode(before))?;
        let _ = before;
        return Ok(());
    }
    let aside = folder(id).join(kept.n.to_string());
    if !same(&stamp(&real), &kept.left) || kept.had && !same(&stamp(&aside), &kept.stored) {
        return Err(changed());
    }
    // Moved away first, then looked at again: what is taken is what was checked, even if someone is
    // writing at this very moment. Beside it when our folder is on another disk.
    let beside = real.with_file_name(format!(".pokko-nest-{id}-{}", kept.n));
    let mut away = folder(id).join(format!("{}.now", kept.n));
    let there = kept.left != "-";
    if there {
        if let Err(error) = rename(&real, &away) {
            if error.kind() != ErrorKind::CrossesDevices {
                return Err(error);
            }
            away = beside.clone();
            rename(&real, &away)?;
        }
    }
    let put = || {
        if there && !same(&stamp(&away), &kept.left) {
            return Err(changed());
        }
        if !kept.had {
            return Ok(());
        }
        match rename(&aside, &real) {
            Err(error) if error.kind() == ErrorKind::CrossesDevices => {
                let near = real.with_file_name(format!(".pokko-nest-{id}-{}-back", kept.n));
                let mut free = Budget { copies: u64::MAX, total: u64::MAX, files: usize::MAX, until: Instant::now() + Duration::from_secs(90) };
                let done = copy(&aside, &near, false, &mut free, 0).and_then(|_| rename(&near, &real));
                if done.is_err() {
                    sweep(&near);
                }
                done
            }
            other => other,
        }
    };
    match put() {
        Err(error) => {
            if there {
                let _ = rename(&away, &real);
            }
            Err(error)
        }
        Ok(()) => {
            if there {
                sweep(&away);
            }
            Ok(())
        }
    }
}

/// Puts back what was there before an action. What changed since is left alone, and named.
/// `place`: the instance that asks, which may only undo what its own Poks did; `None` for the user, in the app.
pub fn undo(id: u64, place: Option<u64>) -> Result<Value, String> {
    // One at a time, without holding the list: the window reads it every second.
    static WORK: Mutex<()> = Mutex::new(());
    let _turn = WORK.lock().unwrap_or_else(|p| p.into_inner());
    let find = |all: &[Entry]| all.iter().position(|e| e.id == id && place.is_none_or(|p| e.place == p));
    let mut entry = with(|all| find(all).map(|i| all[i].clone())).ok_or("Pokko Nest n'a plus de quoi défaire ça : c'est gardé 7 jours.")?;
    if entry.undone {
        // Asked twice, done once.
        return Ok(json!({ "output": "C'est déjà défait.", "undone": true, "left": [] }));
    }
    let home = dirs::home_dir().unwrap_or_default();
    let (mut done, mut left) = (0, Vec::new());
    for kept in &entry.kept {
        match restore(kept, id) {
            Ok(()) => done += 1,
            Err(_) => left.push(crate::trial::short(&kept.path, &home)),
        }
    }
    if done == 0 {
        return Err("Tout a changé depuis : je n'ai touché à rien.".into());
    }
    // Nothing more to keep: the room is given back, only the line stays.
    (entry.undone, entry.size, entry.kept) = (true, 0, Vec::new());
    let _ = write(&entry);
    for old in std::fs::read_dir(folder(id)).into_iter().flatten().flatten().filter(|e| e.file_name() != "entry.json") {
        sweep(&old.path());
    }
    with(|all| {
        if let Some(i) = find(all) {
            all[i] = entry;
        }
    });
    let more = left.len();
    left.truncate(5);
    Ok(json!({ "output": if more == 0 { "Défait." } else { "Défait en partie." }, "undone": true, "left": left, "more": more.saturating_sub(5) }))
}

/// For the settings: the most recent first.
pub fn list() -> Vec<Value> {
    with(|all| all.iter().rev().map(|e| json!({ "id": e.id, "place": e.host, "who": e.who, "what": e.what, "undone": e.undone })).collect())
}

/// Gives the room back: nothing can be undone any more.
pub fn forget() {
    for entry in with(std::mem::take) {
        sweep(&folder(entry.id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// They share the list: one at a time.
    static TURN: Mutex<()> = Mutex::new(());

    fn home(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("pokko-back-{name}-{}", std::process::id()));
        sweep(&dir);
        std::fs::create_dir_all(dir.join("Photos/2024")).unwrap();
        for (file, content) in [("a.txt", "a"), ("b.txt", "before"), ("Photos/1.jpg", "one"), ("Photos/2024/2.jpg", "two")] {
            std::fs::write(dir.join(file), content).unwrap();
        }
        // The same real path as the actions get, on Windows too.
        crate::policy::resolve(&dir.to_string_lossy(), &dir)
    }
    fn read(path: PathBuf) -> String {
        std::fs::read_to_string(path).unwrap_or_default()
    }
    fn outcome(gone: &[PathBuf], changed: &[PathBuf], made: &[PathBuf]) -> Outcome {
        Outcome { gone: gone.to_vec(), changed: changed.to_vec(), made: made.to_vec(), finished: true, ..Default::default() }
    }
    fn left(answer: &Value) -> Vec<&str> {
        answer["left"].as_array().unwrap().iter().filter_map(Value::as_str).collect()
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn what_was_deleted_changed_and_made_goes_back() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        let home = home("all");
        let before = stamp(&home);
        let pending = keep(&outcome(&[home.join("a.txt"), home.join("Photos")], &[home.join("b.txt")], &[home.join("new")])).unwrap();
        std::fs::remove_file(home.join("a.txt")).unwrap();
        std::fs::remove_dir_all(home.join("Photos")).unwrap();
        std::fs::write(home.join("b.txt"), "after").unwrap();
        std::fs::create_dir(home.join("new")).unwrap();
        std::fs::write(home.join("new/n"), "n").unwrap();
        let (id, whole) = pending.finish(7, "pc", "Pip", "$ rm", true).unwrap();
        assert!(whole);
        // Another instance cannot touch it, nor guess that it exists.
        assert_eq!(undo(id, Some(8)).unwrap_err(), undo(id + 1, Some(7)).unwrap_err());

        assert_eq!(undo(id, Some(7)).unwrap()["undone"], true);
        assert_eq!(stamp(&home), before, "the same files, dates and permissions");
        assert_eq!(read(home.join("Photos/2024/2.jpg")), "two");
        // Asked twice, done once. And what was kept is given back at once.
        std::fs::write(home.join("a.txt"), "mine").unwrap();
        assert_eq!(undo(id, Some(7)).unwrap()["undone"], true);
        assert_eq!(read(home.join("a.txt")), "mine");
        assert_eq!(std::fs::read_dir(folder(id)).unwrap().count(), 1, "only the line of the journal stays");
        sweep(&home);
    }

    #[test]
    fn a_rewritten_file_goes_back_everywhere() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        let home = home("write");
        let pending = keep(&outcome(&[], &[home.join("b.txt")], &[home.join("c.txt")])).unwrap();
        std::fs::write(home.join("b.txt"), "after").unwrap();
        std::fs::write(home.join("c.txt"), "new").unwrap();
        let (id, _) = pending.finish(7, "pc", "Pip", "x", true).unwrap();
        undo(id, None).unwrap();
        assert_eq!((read(home.join("b.txt")).as_str(), home.join("c.txt").exists()), ("before", false));
        sweep(&home);
    }

    #[test]
    fn what_changed_since_is_left_alone() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        let home = home("since");
        let pending = keep(&outcome(&[], &[home.join("a.txt"), home.join("b.txt")], &[home.join("new")])).unwrap();
        std::fs::write(home.join("a.txt"), "after").unwrap();
        std::fs::write(home.join("b.txt"), "after").unwrap();
        std::fs::create_dir(home.join("new")).unwrap();
        let (id, _) = pending.finish(7, "pc", "Pip", "$ x", true).unwrap();
        std::fs::write(home.join("b.txt"), "my own work since then").unwrap();
        // A file of mine in the folder it made: the folder stays.
        std::fs::write(home.join("new/mine"), "mine").unwrap();
        let said = undo(id, None).unwrap();
        assert!(left(&said).len() == 2 && left(&said)[0].ends_with("b.txt"), "{said}");
        assert_eq!((read(home.join("a.txt")).as_str(), read(home.join("b.txt")).as_str(), read(home.join("new/mine")).as_str()), ("a", "my own work since then", "mine"));
        sweep(&home);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_link_put_there_since_leads_nowhere() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        let (home, other) = (home("links"), home("elsewhere"));
        let pending = keep(&outcome(&[home.join("Photos/1.jpg")], &[home.join("b.txt")], &[])).unwrap();
        std::fs::remove_file(home.join("Photos/1.jpg")).unwrap();
        std::fs::write(home.join("b.txt"), "after").unwrap();
        let (id, _) = pending.finish(7, "pc", "Pip", "$ x", true).unwrap();
        std::fs::remove_file(other.join("Photos/1.jpg")).unwrap();
        let elsewhere = stamp(&other);
        // The folder becomes a link to another one, the file a link to another one.
        std::fs::rename(home.join("Photos"), home.join("P")).unwrap();
        std::os::unix::fs::symlink(other.join("Photos"), home.join("Photos")).unwrap();
        std::fs::remove_file(home.join("b.txt")).unwrap();
        std::os::unix::fs::symlink(other.join("b.txt"), home.join("b.txt")).unwrap();
        assert!(undo(id, None).is_err(), "nothing could be put back");
        assert_eq!(stamp(&other), elsewhere, "nothing was written through the links");
        assert_eq!(read(home.join("P/1.jpg")), "");
        // The same when it happens before the action: nothing is read through a link.
        let pending = keep(&outcome(&[home.join("Photos/2024")], &[], &[])).unwrap();
        assert!(!pending.kept[0].had);
        drop(pending);
        sweep(&home);
        sweep(&other);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn files_of_another_disk_come_back_too() {
        use std::os::unix::fs::MetadataExt;
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        let home = home("disk");
        // In memory, so never where things are kept: each way has to copy.
        let other = Path::new("/dev/shm").join(format!("pokko-disk-{}", std::process::id()));
        if std::fs::create_dir(&other).is_err() || other.metadata().unwrap().dev() == home.metadata().unwrap().dev() {
            sweep(&other);
            return;
        }
        assert!(std::process::Command::new("cp").arg("-a").arg(home.join(".")).arg(&other).status().unwrap().success());
        let before = stamp(&other);
        let pending = keep(&outcome(&[other.join("Photos"), other.join("a.txt")], &[other.join("b.txt")], &[other.join("new")])).unwrap();
        std::fs::remove_dir_all(other.join("Photos")).unwrap();
        std::fs::remove_file(other.join("a.txt")).unwrap();
        std::fs::write(other.join("b.txt"), "after").unwrap();
        std::fs::create_dir_all(other.join("new/deep")).unwrap();
        let (id, whole) = pending.finish(7, "pc", "Pip", "$ x", true).unwrap();
        assert!(whole);
        // Something else took the place meanwhile: it stays, and nothing of ours is left beside it.
        std::fs::write(other.join("a.txt"), "mine").unwrap();
        assert_eq!(left(&undo(id, None).unwrap()).len(), 1);
        assert_eq!(read(other.join("a.txt")), "mine");
        std::fs::remove_file(other.join("a.txt")).unwrap();
        std::process::Command::new("cp").arg("-p").arg(home.join("a.txt")).arg(&other).status().unwrap();
        assert_eq!(stamp(&other), before);
        sweep(&home);
        sweep(&other);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn links_are_kept_as_links() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        let home = home("aslinks");
        std::os::unix::fs::symlink("/etc/passwd", home.join("Photos/secret")).unwrap();
        let before = stamp(&home);
        let pending = keep(&outcome(&[home.join("Photos")], &[], &[])).unwrap();
        assert!(pending.dir.join("0/secret").symlink_metadata().unwrap().is_symlink());
        std::fs::remove_dir_all(home.join("Photos")).unwrap();
        let (id, _) = pending.finish(7, "pc", "Pip", "$ x", true).unwrap();
        undo(id, None).unwrap();
        assert_eq!(stamp(&home), before);
        sweep(&home);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn nothing_is_put_over_something_else() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        let home = home("over");
        // Even in the moment between the look and the move.
        assert_eq!(rename(&home.join("a.txt"), &home.join("b.txt")).unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!(rename(&home.join("Photos"), &home.join("b.txt")).unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!(read(home.join("b.txt")), "before");
        sweep(&home);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_file_emptied_then_deleted_comes_back_or_is_not_promised() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        let home = home("shred");
        let empty = |home: &Path| {
            std::fs::write(home.join("b.txt"), "").unwrap();
            std::fs::remove_file(home.join("b.txt")).unwrap();
        };
        // A copy, not another name for the same file.
        let pending = keep(&outcome(&[home.join("b.txt")], &[], &[])).unwrap();
        empty(&home);
        let (id, whole) = pending.finish(7, "pc", "Pip", "$ shred", true).unwrap();
        assert!(whole);
        undo(id, None).unwrap();
        assert_eq!(read(home.join("b.txt")), "before");
        // Too big to be copied: another name, which is emptied with it. Then nothing is promised.
        std::fs::write(home.join("same"), "x").unwrap();
        let mut pending = keep(&outcome(&[home.join("b.txt"), home.join("a.txt")], &[], &[])).unwrap();
        let aside = pending.dir.join("0");
        std::fs::remove_file(&aside).unwrap();
        std::fs::hard_link(home.join("b.txt"), &aside).unwrap();
        pending.kept[0].stored = stamp(&aside);
        empty(&home);
        std::fs::remove_file(home.join("a.txt")).unwrap();
        let (id, whole) = pending.finish(7, "pc", "Pip", "$ shred", true).unwrap();
        assert!(!whole, "one of them is lost, and it is said");
        undo(id, None).unwrap();
        assert_eq!((read(home.join("a.txt")).as_str(), home.join("b.txt").exists()), ("a", false));
        sweep(&home);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn read_only_folders_and_permissions_come_back() {
        use std::os::unix::fs::PermissionsExt;
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        let home = home("modes");
        let set = |path: &str, mode: u32| std::fs::set_permissions(home.join(path), std::fs::Permissions::from_mode(mode)).unwrap();
        set("a.txt", 0o640);
        set("Photos/2024", 0o555);
        set("Photos", 0o555);
        let before = stamp(&home);
        let pending = keep(&outcome(&[home.join("Photos")], &[home.join("a.txt")], &[])).unwrap();
        set("Photos", 0o755);
        sweep(&home.join("Photos"));
        set("a.txt", 0o777);
        let (id, whole) = pending.finish(7, "pc", "Pip", "$ x", true).unwrap();
        assert!(whole);
        undo(id, None).unwrap();
        assert_eq!(stamp(&home), before);
        // Only the permissions of a folder: what it holds is not copied.
        let pending = keep(&outcome(&[], &[home.join("Photos")], &[])).unwrap();
        assert!(!pending.dir.join("0").exists());
        set("Photos", 0o700);
        let (id, _) = pending.finish(7, "pc", "Pip", "$ chmod", true).unwrap();
        undo(id, None).unwrap();
        assert_eq!(stamp(&home), before);
        sweep(&home);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn what_is_kept_is_for_this_user_only_and_for_seven_days() {
        use std::os::unix::fs::PermissionsExt;
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        let home = home("old");
        let pending = keep(&outcome(&[home.join("a.txt")], &[], &[])).unwrap();
        std::fs::remove_file(home.join("a.txt")).unwrap();
        let (id, _) = pending.finish(7, "pc", "Pip", "$ rm", true).unwrap();
        for (path, wanted) in [(store(), 0o700), (folder(id), 0o700), (folder(id).join("entry.json"), 0o600)] {
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, wanted, "{}", path.display());
        }
        // Yesterday stays, eight days ago goes, without anybody using a Pok.
        let day = 86_400_000;
        assert!(!expired(now() - day, now()) && expired(now() - 8 * day, now()) && expired(now() + 8 * day, now()));
        let old = now() - 8 * day;
        with(|all| {
            let i = all.iter().position(|e| e.id == id).unwrap();
            all[i].id = old;
        });
        std::fs::rename(folder(id), folder(old)).unwrap();
        prune();
        assert!(!folder(old).exists() && undo(old, None).is_err());
        sweep(&home);
    }

    #[test]
    fn an_action_that_changed_nothing_leaves_nothing() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        let home = home("nothing");
        assert!(keep(&outcome(&[], &[], &[])).is_none());
        let pending = keep(&outcome(&[], &[home.join("a.txt")], &[])).unwrap();
        let dir = pending.dir.clone();
        assert!(dir.exists());
        assert!(pending.finish(7, "pc", "Pip", "$ true", true).is_none());
        assert!(!dir.exists());
        sweep(&home);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn what_is_too_much_is_not_promised() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        let home = home("much");
        let big = home.join("film.mkv");
        // Empty inside, so it takes no room here.
        std::fs::File::create(&big).unwrap().set_len(ONE + 1).unwrap();
        assert!(!can(&outcome(std::slice::from_ref(&big), &[], &[])));
        assert!(keep(&outcome(std::slice::from_ref(&big), &[], &[])).is_none());
        // A pipe in the way does not block, a hidden file does not count as kept.
        let name = std::ffi::CString::new(home.join("pipe").to_str().unwrap()).unwrap();
        unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
        assert!(can(&outcome(&[home.join("pipe"), home.join("Photos")], &[], &[])));
        std::fs::set_permissions(home.join("a.txt"), std::os::unix::fs::PermissionsExt::from_mode(0o0)).unwrap();
        assert!(!can(&outcome(&[home.join("a.txt")], &[], &[])));
        sweep(&home);
    }
}
