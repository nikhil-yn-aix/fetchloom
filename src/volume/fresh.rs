//! lookups that a network drive's client can answer wrongly for a while. an NFS client keeps the
//! fact that a name was missing for its attribute time, 30 s by default. so after another machine
//! made the name it still answers "not found", even to a lookup right after the server refused to
//! make the name because it exists. opening the folder asks the server again and drops that
//! memory, and a stat of the folder, or of a handle opened earlier, does not.

use std::fs::{self, Metadata};
use std::io;
use std::path::Path;
#[cfg(debug_assertions)]
use std::path::PathBuf;
#[cfg(debug_assertions)]
use std::sync::{Mutex, PoisonError};

/// the folders a debug build has asked afresh, which a test's stale view then stops hiding.
#[cfg(debug_assertions)]
static ASKED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

#[cfg(all(test, unix, debug_assertions))]
thread_local! {
    /// the folders a unit test makes stale, as `FETCHLOOM_TEST_STALE_NAMES` does for a run.
    static STALE: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// whether a debug build pretends this machine's view of `path` is stale: with the variable
/// `FETCHLOOM_TEST_STALE_NAMES` naming folders, every name directly in one is missing until that
/// folder is asked afresh, as a network drive's client reports a name another machine made.
/// release builds never read it.
#[cfg(debug_assertions)]
pub(crate) fn hidden(path: &Path) -> bool {
    // off unix nothing refreshes, so nothing is ever stale
    if !cfg!(unix) {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    #[cfg(all(test, unix))]
    let mut stale = STALE.with(|stale| stale.borrow().clone());
    #[cfg(not(all(test, unix)))]
    let mut stale = Vec::<PathBuf>::new();
    if let Some(named) = std::env::var_os("FETCHLOOM_TEST_STALE_NAMES") {
        stale.extend(std::env::split_paths(&named));
    }
    stale.iter().any(|folder| folder == parent)
        && !ASKED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|folder| folder == parent)
}

#[cfg(not(debug_assertions))]
pub(crate) fn hidden(_: &Path) -> bool {
    false
}

/// makes the client ask the server afresh what the folder `below` the cache's `root` holds, so a
/// name another machine made meanwhile is found. the root is opened as it is named, since the
/// cache's folder is often a link. each folder below it is opened without following a link,
/// so a link someone sharing the cache planted is never opened. on a disk of this machine the
/// opens change nothing, and off unix nothing is opened, as a network client there keeps no such
/// memory.
pub(crate) fn folder(root: &Path, below: &Path) {
    #[cfg(unix)]
    {
        use std::path::Component;

        use rustix::fs::{Mode, OFlags};
        let Ok(mut handle) = rustix::fs::open(
            root,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        ) else {
            return;
        };
        let mut at = root.to_path_buf();
        asked(&at);
        for part in below.components() {
            let Component::Normal(name) = part else {
                return;
            };
            let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let Ok(next) = rustix::fs::openat(&handle, name, flags, Mode::empty()) else {
                return;
            };
            handle = next;
            at.push(name);
            asked(&at);
        }
    }
    #[cfg(not(unix))]
    let _ = (root, below);
}

/// [`folder`] for the folder that holds `path`, when it is below `root`.
pub(crate) fn beside(root: &Path, path: &Path) {
    if let Some(below) = path
        .parent()
        .and_then(|parent| parent.strip_prefix(root).ok())
    {
        folder(root, below);
    }
}

/// [`folder`] for a folder already held open, which a stat of the handle would not refresh: it is
/// opened again through the handle.
#[cfg(unix)]
pub(crate) fn held(handle: &std::fs::File, path: &Path) {
    use rustix::fs::{Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    if rustix::fs::openat(handle, ".", flags, Mode::empty()).is_ok() {
        asked(path);
    }
}

#[cfg(all(unix, debug_assertions))]
fn asked(path: &Path) {
    ASKED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(path.to_path_buf());
}

#[cfg(all(unix, not(debug_assertions)))]
fn asked(_: &Path) {}

/// `fs::symlink_metadata` of `path`, below the cache's `root`. a name found missing is looked up
/// once more after its folder is asked afresh, which a caller that has been told the name exists
/// needs. on a disk of this machine the second look finds it missing again at the cost of one open.
///
/// # Errors
///
/// as `fs::symlink_metadata`.
pub(crate) fn symlink_metadata(root: &Path, path: &Path) -> io::Result<Metadata> {
    let look = || {
        if hidden(path) {
            return Err(io::ErrorKind::NotFound.into());
        }
        fs::symlink_metadata(path)
    };
    match look() {
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            beside(root, path);
            look()
        }
        found => found,
    }
}

/// makes this thread's view of the names directly in `folders` stale, as the variable does for a
/// run.
#[cfg(all(test, unix, debug_assertions))]
pub(crate) fn pretend_stale(folders: &[&Path]) {
    STALE.with(|stale| {
        *stale.borrow_mut() = folders.iter().map(|folder| folder.to_path_buf()).collect();
    });
}

#[cfg(all(test, unix, debug_assertions))]
mod tests {
    use super::*;

    /// a name another machine made, which this one still reports missing, is found by the second
    /// look; a name that is missing stays missing.
    #[test]
    fn a_name_the_view_hides_is_found_once_its_folder_is_asked_afresh() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("83")).unwrap();
        pretend_stale(&[dir.path()]);

        let root = dir.path();
        assert!(symlink_metadata(root, &root.join("83")).unwrap().is_dir());
        assert_eq!(
            symlink_metadata(root, &root.join("84")).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    /// a link below the root is never opened, so its target is not asked and the names directly in
    /// the link stay hidden; a real folder below the root is opened.
    #[test]
    fn a_link_below_the_root_is_not_followed_when_asking_afresh() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("cache");
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir_all(root.join("real")).unwrap();
        fs::create_dir(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join("link")).unwrap();
        pretend_stale(&[&root.join("link"), &root.join("real"), &elsewhere]);

        folder(&root, Path::new("link"));
        folder(&root, Path::new("real"));

        assert!(
            hidden(&root.join("link").join("x")),
            "the link was not opened"
        );
        assert!(hidden(&elsewhere.join("x")), "its target was not asked");
        assert!(!hidden(&root.join("real").join("x")), "a real folder was");
    }
}
