//! helpers the unit tests of many modules share: a runtime to block on, objects to put in a
//! cache and damage in the ways a person's tools can, and an output that prints nothing.

use std::fs;
use std::future::Future;
use std::io::Write as _;
use std::path::Path;

use crate::cache::{Cache, Claim, Partial, Stored};
use crate::output::{Level, Output, Style};

/// runs `future` to completion on a new single-thread runtime.
pub(crate) fn block_on<F: Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

/// an output with no color, no terminal and no json, which shows at `level`.
pub(crate) fn plain_output(level: Level) -> Output {
    let style = Style {
        color: false,
        unicode: false,
        interactive: false,
        watched: false,
        links: false,
        accessible: false,
    };
    Output::new(style, level, false, false)
}

/// whether the volume under `dir` can hardlink. FAT32 and exFAT cannot.
pub(crate) fn hardlinks(dir: &Path) -> bool {
    let probe = dir.join("probe");
    let link = dir.join("probe link");
    fs::write(&probe, b"").unwrap();
    let linked = fs::hard_link(&probe, &link).is_ok();
    for path in [probe, link] {
        let _ = fs::remove_file(path);
    }
    linked
}

/// makes the file at `path` read-only, as every object is.
pub(crate) fn seal(path: &Path) {
    let mut permissions = fs::metadata(path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(path, permissions).unwrap();
}

/// keeps `path` from being removed while the result lives. on windows the file is held open
/// without sharing, and on unix its folder is made read-only until the result is dropped.
#[cfg(windows)]
pub(crate) fn hold(path: &Path) -> impl Sized {
    use crate::volume::win32::FILE_SHARE_READ;
    use std::os::windows::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .unwrap()
}

#[cfg(unix)]
pub(crate) fn hold(path: &Path) -> impl Sized {
    use std::os::unix::fs::PermissionsExt;
    struct Locked(std::path::PathBuf);
    impl Drop for Locked {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }
    let folder = path.parent().unwrap().to_path_buf();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
    Locked(folder)
}

/// puts `bytes` in `cache` as a new sealed object and returns its digest and size.
pub(crate) fn store(cache: &Cache, bytes: &[u8]) -> Stored {
    let mut object = cache.new_object().unwrap();
    object.write_all(bytes).unwrap();
    object.seal(true).unwrap().publish(cache).unwrap()
}

/// the download of `url`, claimed; the test fails when another process holds it.
pub(crate) fn owned(cache: &Cache, url: &str) -> Partial {
    match cache.claim(url).unwrap() {
        Claim::Owned(partial) => partial,
        Claim::Busy => panic!("nothing else holds {url}"),
    }
}

/// writes `bytes` over the object at `path`, as an edit through a hardlink someone made
/// writable does.
pub(crate) fn rewrite(path: &Path, bytes: &[u8]) {
    let mut permissions = fs::metadata(path).unwrap().permissions();
    #[expect(
        clippy::permissions_set_readonly_false,
        reason = "the test damages an object on purpose"
    )]
    permissions.set_readonly(false);
    fs::set_permissions(path, permissions).unwrap();
    fs::write(path, bytes).unwrap();
}
