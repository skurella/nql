//! A file that appears whole or not at all.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// A temporary file next to a target, renamed to it on `commit` and removed
/// when dropped before that. What is written goes to the `File` that `create`
/// gives, which the caller closes or flushes before committing.
///
/// A link is followed: the file it leads to is replaced, and keeps its mode.
/// What cannot be replaced, a pipe, a device or a file the process has open
/// (`/dev/stdout`), is written to as it is, so there a failed write leaves
/// what was written.
#[derive(Debug)]
pub struct AtomicFile {
    /// The temporary file and what it becomes; None where the target is
    /// written to directly, or once committed.
    rename: Option<(PathBuf, PathBuf)>,
}

/// As many links as Linux follows.
const LINKS: usize = 40;

/// What a write to a path goes to.
enum Target {
    /// A regular file, or none yet, at this path.
    Replaced(PathBuf),
    /// A pipe or a device.
    Special,
    /// A file the process holds open, named through `/proc`.
    Open,
}

fn target_of(path: &Path) -> io::Result<Target> {
    // Asked of the path itself first: a link in `/proc` may name no path.
    match fs::metadata(path) {
        Ok(found) if found.is_dir() => return Err(io::ErrorKind::IsADirectory.into()),
        Ok(found) if !found.is_file() => return Ok(Target::Special),
        _ => {}
    }
    let mut path = path.to_path_buf();
    for _ in 0..=LINKS {
        match fs::read_link(&path) {
            Ok(_) if path.starts_with("/proc") => return Ok(Target::Open),
            // A relative link is from its own directory.
            Ok(next) => path = path.parent().unwrap_or(Path::new("")).join(next),
            // Not a link, or not there.
            Err(_) => return Ok(Target::Replaced(path)),
        }
    }
    Err(io::Error::other("too many levels of symbolic links"))
}

/// A name beside `target` that no other write has, within the length a file
/// system allows.
fn temporary(target: &Path) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = target
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a file's path"))?;
    let name = name.to_string_lossy();
    let mut short = name.len().min(100);
    while !name.is_char_boundary(short) {
        short -= 1;
    }
    let name = format!(".{}.{}-{number}.tmp", &name[..short], std::process::id());
    Ok(target.with_file_name(name))
}

/// The targets this process has looked beside.
static SWEPT: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Removes the temporary files that writes of `target` by processes that are
/// gone have left, once in a process: a stop leaves one as large as the file.
/// Where the system does not list its processes under `/proc`, none is taken
/// to be gone.
fn remove_abandoned(target: &Path, temporary: &Path) {
    if !SWEPT
        .lock()
        .expect("the targets")
        .insert(target.to_path_buf())
    {
        return;
    }
    // `.name.PID-NUMBER.tmp`: all of the name up to the process.
    let name = temporary.file_name().unwrap_or_default().to_string_lossy();
    let own = format!("{}-", std::process::id());
    let Some(start) = name.rfind(&own).map(|at| &name[..at]) else {
        return;
    };
    let listed = |pid: u32| Path::new(&format!("/proc/{pid}")).exists();
    if !listed(std::process::id()) {
        return;
    }
    let directory = temporary.parent().filter(|p| !p.as_os_str().is_empty());
    let entries = fs::read_dir(directory.unwrap_or(Path::new(".")));
    for entry in entries.into_iter().flatten().flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        let made = file
            .strip_prefix(start)
            .and_then(|rest| rest.strip_suffix(".tmp"))
            .and_then(|rest| rest.split_once('-'));
        let Some((pid, number)) = made else {
            continue;
        };
        let (Ok(pid), Ok(_)) = (pid.parse::<u32>(), number.parse::<u64>()) else {
            continue;
        };
        if !listed(pid) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

impl AtomicFile {
    pub fn create(target: &Path) -> io::Result<(AtomicFile, File)> {
        let direct = |append| {
            let file = OpenOptions::new().write(true).append(append).open(target)?;
            Ok((AtomicFile { rename: None }, file))
        };
        let target = match target_of(target)? {
            Target::Replaced(target) => target,
            Target::Special => return direct(false),
            // Where the process's own writing goes on.
            Target::Open => return direct(true),
        };
        let temporary = temporary(&target)?;
        remove_abandoned(&target, &temporary);
        let file = File::create_new(&temporary)?;
        let atomic = AtomicFile {
            rename: Some((temporary, target.clone())),
        };
        if let Ok(old) = fs::metadata(&target) {
            file.set_permissions(old.permissions())?;
        }
        Ok((atomic, file))
    }

    pub fn commit(mut self) -> io::Result<()> {
        if let Some((temporary, target)) = &self.rename {
            fs::rename(temporary, target)?;
            self.rename = None;
        }
        Ok(())
    }
}

impl Drop for AtomicFile {
    fn drop(&mut self) {
        if let Some((temporary, _)) = &self.rename {
            let _ = fs::remove_file(temporary);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::io::{Read, Write};
    use std::os::unix::fs::{symlink, FileTypeExt, PermissionsExt};

    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nql-atomic-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(target: &Path, text: &str) {
        let (atomic, mut file) = AtomicFile::create(target).unwrap();
        file.write_all(text.as_bytes()).unwrap();
        drop(file);
        atomic.commit().unwrap();
    }

    fn names(dir: &Path) -> usize {
        std::fs::read_dir(dir).unwrap().count()
    }

    #[test]
    fn a_link_is_followed() {
        let dir = dir("link");
        std::fs::create_dir(dir.join("real")).unwrap();
        std::fs::write(dir.join("real/a"), "old").unwrap();
        // Relative, through another link, and one to nothing yet.
        symlink("real/a", dir.join("one")).unwrap();
        symlink("one", dir.join("two")).unwrap();
        symlink("real/b", dir.join("none")).unwrap();
        put(&dir.join("two"), "new");
        put(&dir.join("none"), "made");
        for link in ["one", "two", "none"] {
            let kind = std::fs::symlink_metadata(dir.join(link)).unwrap();
            assert!(kind.file_type().is_symlink(), "{link} was replaced");
        }
        assert_eq!(std::fs::read_to_string(dir.join("real/a")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(dir.join("real/b")).unwrap(), "made");
        assert_eq!(names(&dir.join("real")), 2);
        // A link to itself is an error, not a loop.
        symlink("self", dir.join("self")).unwrap();
        assert!(AtomicFile::create(&dir.join("self")).is_err());
    }

    #[test]
    fn the_mode_is_kept() {
        let dir = dir("mode");
        for mode in [0o600, 0o755, 0o400, 0o666] {
            let path = dir.join(format!("{mode:o}"));
            std::fs::write(&path, "old").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            put(&path, "new");
            let kept = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(kept & 0o7777, mode);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        }
    }

    #[test]
    fn a_pipe_and_a_device_are_written_to() {
        let dir = dir("pipe");
        let pipe = dir.join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        let reader = std::thread::spawn({
            let pipe = pipe.clone();
            move || {
                let mut text = String::new();
                File::open(pipe).unwrap().read_to_string(&mut text).unwrap();
                text
            }
        });
        // Through a link too.
        symlink("pipe", dir.join("link")).unwrap();
        put(&dir.join("link"), "through");
        // Checked first: a replaced pipe or link would leave the reader waiting.
        let link = std::fs::symlink_metadata(dir.join("link")).unwrap();
        assert!(link.file_type().is_symlink(), "the link was replaced");
        let kind = std::fs::metadata(&pipe).unwrap().file_type();
        assert!(kind.is_fifo(), "the pipe was replaced");
        assert_eq!(reader.join().unwrap(), "through");
        assert_eq!(names(&dir), 2);

        put(Path::new("/dev/null"), "gone");
        let kind = std::fs::metadata("/dev/null").unwrap().file_type();
        assert!(kind.is_char_device());
    }

    #[test]
    fn what_a_stopped_process_left_is_removed() {
        let dir = dir("abandoned");
        let target = dir.join("v.json");
        // No process has so high a number; process 1 is there.
        let gone = dir.join(".v.json.4294967294-0.tmp");
        let live = dir.join(".v.json.1-0.tmp");
        let other = dir.join(".w.json.4294967294-0.tmp");
        for file in [&gone, &live, &other] {
            std::fs::write(file, "half").unwrap();
        }
        put(&target, "whole");
        assert_eq!(gone.exists(), !Path::new("/proc/self").exists());
        assert!(live.exists() && other.exists());
    }

    #[test]
    fn a_long_name() {
        let dir = dir("long");
        let path = dir.join("x".repeat(255));
        put(&path, "whole");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "whole");
    }

    /// `-o /dev/stdout` writes where standard output goes, and replaces nothing.
    #[test]
    fn an_open_file_of_the_process_is_written_to() {
        use std::os::fd::AsRawFd;
        let dir = dir("proc");
        let path = dir.join("out");
        std::fs::write(&path, "before,").unwrap();
        let open = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        let link = PathBuf::from(format!("/proc/self/fd/{}", open.as_raw_fd()));
        put(&link, "after");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "before,after");
        assert_eq!(names(&dir), 1);
    }
}
