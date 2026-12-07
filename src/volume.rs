//! the volume under a folder fetchloom writes to, such as the cache or a data folder. FAT32 and
//! exFAT cannot hardlink, and on windows refuse to remove a read-only file, as every object is.
//! every layer opens, renames and flushes files here: never through a link, never over a file
//! already named, and flushed so a power cut keeps what was published.

pub(crate) mod fresh;
pub(crate) mod stall;

use std::collections::HashSet;
use std::fs::{self, File, Metadata, OpenOptions, Permissions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

/// a new name for a file moved out of the way in its own folder, `.fetchloom-<16 hex>.old`.
pub(crate) fn aside_name() -> String {
    format!(".fetchloom-{:016x}.old", fastrand::u64(..))
}

/// how a volume links, renames and removes files, and whether it can hardlink at all, learned
/// the first time a removal needs to know.
#[derive(Debug)]
pub(crate) struct Volume {
    /// a folder of fetchloom's own on the volume, where the probe link is made: the cache's
    /// `tmp/`, a project's `.fetchloom`, or the folder `get` fills.
    scratch: PathBuf,
    hard_link: fn(&Path, &Path) -> io::Result<()>,
    rename: fn(&Path, &Path) -> io::Result<()>,
    /// a rename that never replaces a file already at the new name.
    rename_new: fn(&Path, &Path) -> io::Result<()>,
    remove_file: fn(&Path) -> io::Result<()>,
    /// removes the file at a path with the removal a caller gives, as through a handle on its
    /// folder, or as `remove_file` does where a test makes removals fail.
    remove_with: RemoveWith,
    links: OnceLock<bool>,
    /// for a volume that only pretends, every existing path a removal named.
    pretended: Option<Mutex<Pretended>>,
}

/// removes the file at a path, given the removal its caller would make.
type RemoveWith = fn(&Volume, &Path, &dyn Fn() -> io::Result<()>) -> io::Result<()>;

/// the paths a pretending volume would have removed, in order, and as a set a sweep can ask.
#[derive(Debug, Default)]
struct Pretended {
    order: Vec<PathBuf>,
    paths: HashSet<PathBuf>,
}

impl Volume {
    pub(crate) fn new(scratch: PathBuf) -> Volume {
        Volume {
            scratch,
            hard_link: |original, link| fs::hard_link(original, link),
            rename: |from, to| fs::rename(from, to),
            rename_new: |from, to| rename_new(from, to),
            remove_file: |path| fs::remove_file(path),
            remove_with: |_, _, unlink| unlink(),
            links: OnceLock::new(),
            pretended: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_removal(mut self, remove: fn(&Path) -> io::Result<()>) -> Volume {
        self.remove_file = remove;
        self.remove_with = |volume, path, _| (volume.remove_file)(path);
        self
    }

    /// probes the volume in `scratch`, the root a placement holds, not a path that may later lead
    /// elsewhere.
    #[cfg(windows)]
    pub(crate) fn set_scratch(&mut self, scratch: &Path) {
        self.scratch = scratch.to_path_buf();
    }

    /// a volume for a dry run: it links, renames and removes nothing, and records each existing
    /// path a removal names, so the code deciding what to remove runs as it would for real.
    pub(crate) fn pretend(scratch: PathBuf) -> Volume {
        Volume {
            scratch,
            hard_link: |_, _| Err(io::Error::other("a dry run links nothing")),
            rename: |_, _| Err(io::Error::other("a dry run renames nothing")),
            rename_new: |_, _| Err(io::Error::other("a dry run renames nothing")),
            remove_file: |path| fs::symlink_metadata(path).map(|_| ()),
            remove_with: |volume, path, _| (volume.remove_file)(path),
            links: OnceLock::new(),
            pretended: Some(Mutex::default()),
        }
    }

    pub(crate) fn is_pretending(&self) -> bool {
        self.pretended.is_some()
    }

    /// the paths a pretending volume would have removed, in order. empty for a real volume.
    pub(crate) fn pretended(&self) -> Vec<PathBuf> {
        self.pretended.as_ref().map_or_else(Vec::new, |paths| {
            paths
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .order
                .clone()
        })
    }

    /// whether a pretending volume already would have removed `path`.
    pub(crate) fn pretends_removed(&self, path: &Path) -> bool {
        self.pretended.as_ref().is_some_and(|paths| {
            paths
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .paths
                .contains(path)
        })
    }

    /// removes the empty folder at `path`.
    pub(crate) fn remove_folder(&self, path: &Path) -> io::Result<()> {
        if self.pretended.is_some() {
            return self.pretend_removal(path);
        }
        fs::remove_dir(path)
    }

    fn pretend_removal(&self, path: &Path) -> io::Result<()> {
        fs::symlink_metadata(path)?;
        if let Some(paths) = &self.pretended {
            let mut pretended = paths.lock().unwrap_or_else(PoisonError::into_inner);
            pretended.order.push(path.to_path_buf());
            pretended.paths.insert(path.to_path_buf());
        }
        Ok(())
    }

    pub(crate) fn hard_link(&self, original: &Path, link: &Path) -> io::Result<()> {
        stall::naming(link, || (self.hard_link)(original, link))
    }

    pub(crate) fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        stall::naming(to, || (self.rename)(from, to))
    }

    /// renames `from` to `to`, refusing a taken name with `AlreadyExists`.
    pub(crate) fn rename_new(&self, from: &Path, to: &Path) -> io::Result<()> {
        stall::naming(to, || (self.rename_new)(from, to))
    }

    /// renames a verified replacement over an old file without leaving its name empty. for placed
    /// hardlinks, it clears a read-only flag that windows refuses the rename for and restores the
    /// flag through the same handle. where that fails, as on fat, the old file waits aside until
    /// the new has its name.
    pub(crate) fn replace(&self, from: &Path, to: &Path) -> io::Result<()> {
        // FAT and exFAT on windows answer a rename over a read-only file with "already exists"
        let refused = match self.rename(from, to) {
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::PermissionDenied | io::ErrorKind::AlreadyExists
                ) =>
            {
                err
            }
            renamed => return renamed,
        };
        let file = open_attributes(to)?;
        let metadata = file.metadata()?;
        let before = metadata.permissions();
        if !is_plain(&metadata) || !before.readonly() {
            return Err(refused);
        }
        file.set_permissions(writable(before.clone()))?;
        if self.can_hardlink() == Some(false) {
            // FAT and exFAT: an open handle blocks renaming over the old file, and some refuse to
            // rename over a file at all. they make no hardlinks, so the cleared flag reaches no
            // other name
            drop(file);
            if self.rename(from, to).is_ok() {
                return Ok(());
            }
            return self.replace_aside(from, to, &before);
        }
        // a hardlink placed in a project may still name the old file, so it gets its flag back
        let renamed = self.rename(from, to);
        let restored = file.set_permissions(before);
        renamed.and(restored)
    }

    /// replaces `to` with `from` by moving the old file aside first, and back when `from` cannot
    /// take its name, sealed again with the permissions it had, `before`.
    fn replace_aside(&self, from: &Path, to: &Path, before: &Permissions) -> io::Result<()> {
        let reseal = || {
            if let Ok(file) = open_attributes(to) {
                let _ = file.set_permissions(before.clone());
            }
        };
        let aside = self.scratch.join(aside_name());
        if let Err(err) = self.rename(to, &aside) {
            reseal();
            return Err(err);
        }
        match self.rename(from, to) {
            Ok(()) => {
                let _ = (self.remove_file)(&aside);
                Ok(())
            }
            Err(err) => {
                // a sealed object another writer published meanwhile refuses the move back, and
                // the old bytes then stay aside, where gc finds them
                if self.rename(&aside, to).is_ok() {
                    reseal();
                }
                Err(err)
            }
        }
    }

    /// removes the file at `path`. on a volume that cannot hardlink, as fat on windows, a
    /// read-only file that is refused has no other name, so it is made writable for a second try.
    /// elsewhere the refusal stands, as the flag is shared with every hardlink of an object.
    pub(crate) fn remove(&self, path: &Path) -> io::Result<()> {
        if self.pretended.is_some() {
            return self.pretend_removal(path);
        }
        match (self.remove_file)(path) {
            Err(refused) if refused.kind() == io::ErrorKind::PermissionDenied => {
                self.remove_read_only(path).unwrap_or(Err(refused))
            }
            removed => removed,
        }
    }

    /// removes the file at `path` as [`Volume::remove`] does, with `unlink`, as through a handle
    /// on its folder that a folder swapped for a link meanwhile cannot redirect.
    pub(crate) fn remove_with(
        &self,
        path: &Path,
        unlink: &dyn Fn() -> io::Result<()>,
    ) -> io::Result<()> {
        if self.pretended.is_some() {
            return self.pretend_removal(path);
        }
        match (self.remove_with)(self, path, unlink) {
            Err(refused) if refused.kind() == io::ErrorKind::PermissionDenied => {
                self.remove_read_only(path).unwrap_or(Err(refused))
            }
            removed => removed,
        }
    }

    /// removes the file at `path`, which fetchloom recorded as a hardlink of a cached object. its
    /// read-only flag is the object's too, so it is never cleared, whatever the volume.
    #[cfg(windows)]
    pub(crate) fn remove_hardlink(&self, path: &Path) -> io::Result<()> {
        if self.pretended.is_some() {
            return self.pretend_removal(path);
        }
        (self.remove_file)(path)
    }

    /// clears the read-only flag of the plain file at `path`, through a handle that never follows a
    /// link, and removes it, putting the flag back when that fails too. none when the file is not
    /// a read-only plain file or has another name, which shares its flag.
    fn remove_read_only(&self, path: &Path) -> Option<io::Result<()>> {
        let file = open_attributes(path).ok()?;
        let before = file.metadata().ok().filter(is_plain)?.permissions();
        // a disk may refuse to ignore the flag, as ReFS on windows server 2022 does, though it
        // links, so the file's own names decide, not the disk's
        if !before.readonly() || name_count(&file).ok()? != 1 {
            return None;
        }
        file.set_permissions(writable(before.clone())).ok()?;
        let removed = (self.remove_file)(path);
        if removed.is_err() {
            let _ = file.set_permissions(before);
        }
        Some(removed)
    }

    /// removes `path`, a read-only file whose only other name is `kept`, as a sealed download is
    /// once linked as a new object, keeping `kept` read-only. a disk that refuses to remove a
    /// read-only file, as `ReFS` on windows server 2022 does, gets the shared flag cleared for the
    /// removal and set again through `kept`.
    pub(crate) fn remove_twin(&self, path: &Path, kept: &Path) -> io::Result<()> {
        let refused = match self.remove(path) {
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied => err,
            removed => return removed,
        };
        let file = open_attributes(path)?;
        let metadata = file.metadata()?;
        let before = metadata.permissions();
        if !is_plain(&metadata) || !before.readonly() || name_count(&file)? != 2 {
            return Err(refused);
        }
        file.set_permissions(writable(before.clone()))?;
        let removed = (self.remove_file)(path);
        let sealed = open_attributes(kept).and_then(|kept| kept.set_permissions(before));
        removed.and(sealed)
    }

    /// whether the volume refuses to remove a read-only file that it removes once writable, as
    /// `ReFS` on windows server 2022 does. it is learned by removing a new hidden read-only file
    /// in `folder`, a folder of fetchloom's own there, and is none when the probe failed in a way
    /// that says nothing.
    #[cfg(windows)]
    pub(crate) fn keeps_read_only(&self, folder: &Path) -> Option<bool> {
        let probe = folder.join(format!(".fetchloom-{:016x}.probe", fastrand::u64(..)));
        drop(create_hidden(&probe).ok()?);
        if set_read_only(&probe, true).is_err() {
            let _ = fs::remove_file(&probe);
            return None;
        }
        let refused = match (self.remove_file)(&probe) {
            Ok(()) => return Some(false),
            Err(refused) => refused,
        };
        let removed = set_read_only(&probe, false).and_then(|()| (self.remove_file)(&probe));
        (refused.kind() == io::ErrorKind::PermissionDenied && removed.is_ok()).then_some(true)
    }

    /// whether the volume can hardlink, learned once by linking a new hidden file in the scratch
    /// folder. none when the probe failed in a way that says nothing about links.
    pub(crate) fn can_hardlink(&self) -> Option<bool> {
        if let Some(links) = self.links.get() {
            return Some(*links);
        }
        let [probe, link] = ["probe", "link"].map(|ending| {
            self.scratch
                .join(format!(".fetchloom-{:016x}.{ending}", fastrand::u64(..)))
        });
        create_hidden(&probe).ok()?;
        let linked = self.hard_link(&probe, &link);
        let _ = fs::remove_file(&probe);
        let links = match linked {
            Ok(()) => {
                let _ = fs::remove_file(&link);
                true
            }
            Err(err) if refuses_links(&err) => false,
            Err(_) => return None,
        };
        Some(*self.links.get_or_init(|| links))
    }
}

/// whether `err`, from taking a file lock, says the disk gives none. such a disk cannot lock at
/// all, as lustre mounted with noflock, or nfs whose lock manager is not running, which answers
/// "no locks available" for every lock.
pub(crate) fn gives_no_locks(err: &io::Error) -> bool {
    #[cfg(unix)]
    if err.raw_os_error() == Some(rustix::io::Errno::NOLCK.raw_os_error()) {
        return true;
    }
    err.kind() == io::ErrorKind::Unsupported
}

/// whether `err`, from making a reflink or a hardlink, says the volume makes no such link. that
/// is so when the system or the filesystem lacks the call, as `ENOSYS`, `EOPNOTSUPP` and macos's
/// own `ENOTSUP` say (hfs+ and exfat answer those there), or when FAT32 or exFAT answer code 1,
/// `ERROR_INVALID_FUNCTION` or `EPERM`. `EPERM` may refuse one file alone under linux's
/// `protected_hardlinks`, which only a probe of fetchloom's own tells apart.
pub(crate) fn refuses_links(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::Unsupported || err.raw_os_error().is_some_and(refusal_code)
}

/// whether the filesystem holding `path`, or the nearest folder above it that is there, counts
/// its files and has none left to give while it still has bytes. a full disk there is then one
/// out of files. false when the system cannot tell, and on windows.
pub(crate) fn no_files_left(path: &Path) -> bool {
    #[cfg(test)]
    if let Some(left) = NO_FILES_LEFT.get() {
        return left;
    }
    #[cfg(unix)]
    {
        path.ancestors()
            .find_map(|at| rustix::fs::statvfs(at).ok())
            .is_some_and(|vfs| vfs.f_files > 0 && vfs.f_favail == 0 && vfs.f_bavail > 0)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

/// whether `err`, the system's own full disk, came from the disk at `path` running out of files
/// with bytes to spare, as a disk of many small files does.
pub(crate) fn out_of_files(err: &io::Error, path: &Path) -> bool {
    err.kind() == io::ErrorKind::StorageFull && err.raw_os_error().is_some() && no_files_left(path)
}

/// `err` as it is, or, when [`out_of_files`] says the disk at `path` ran out of files, an error
/// that says so, with `help`.
pub(crate) fn files_ran_out(err: io::Error, path: &Path, help: &str) -> io::Error {
    if !out_of_files(&err, path) {
        return err;
    }
    io::Error::new(
        err.kind(),
        crate::error::Explained {
            words: crate::error::NO_FILES.to_owned(),
            help: Some(help.to_owned()),
            cause: err,
        },
    )
}

#[cfg(test)]
thread_local! {
    /// what [`no_files_left`] answers in a test that sets it.
    pub(crate) static NO_FILES_LEFT: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// whether the filesystem holding `path` is mounted read-only. false when the system cannot tell,
/// and on windows.
pub(crate) fn read_only(path: &Path) -> bool {
    #[cfg(unix)]
    {
        rustix::fs::statvfs(path)
            .is_ok_and(|vfs| vfs.f_flag.contains(rustix::fs::StatVfsMountFlags::RDONLY))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

/// whether `err` says the two files sit on different volumes, as a link from a cache on another
/// drive does.
pub(crate) fn crosses_volumes(err: &io::Error) -> bool {
    #[cfg(windows)]
    {
        const NOT_SAME_DEVICE: u32 = 17;
        if err
            .raw_os_error()
            .is_some_and(|code| win32(code) == NOT_SAME_DEVICE)
        {
            return true;
        }
    }
    err.kind() == io::ErrorKind::CrossesDevices
}

/// `ERROR_INVALID_FUNCTION` and `ERROR_NOT_SUPPORTED`, the codes of a windows volume that cannot
/// link or clone at all.
#[cfg(windows)]
fn refusal_code(code: i32) -> bool {
    const INVALID_FUNCTION: u32 = 1;
    const NOT_SUPPORTED: u32 = 50;
    matches!(win32(code), INVALID_FUNCTION | NOT_SUPPORTED)
}

/// the windows error code `code` carries. reflink-copy reports windows errors as HRESULTs, which
/// keep the code in their low 16 bits.
#[cfg(windows)]
fn win32(code: i32) -> u32 {
    let code = code.cast_unsigned();
    if code >> 16 == 0x8007 {
        code & 0xffff
    } else {
        code
    }
}

/// `EPERM`, and `ENOTSUP`, which macos keeps apart from `EOPNOTSUPP` and std leaves uncategorized
/// there, while it calls `ENOSYS` and `EOPNOTSUPP` unsupported everywhere.
#[cfg(not(windows))]
fn refusal_code(code: i32) -> bool {
    use rustix::io::Errno;
    code == Errno::PERM.raw_os_error() || code == Errno::NOTSUP.raw_os_error()
}

/// windows takes file flags, access rights and sharing as plain numbers; these carry their
/// documented names.
#[cfg(windows)]
pub(crate) mod win32 {
    pub(crate) const GENERIC_READ: u32 = 0x8000_0000;
    pub(crate) const FILE_READ_ATTRIBUTES: u32 = 0x80;
    pub(crate) const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    pub(crate) const FILE_SHARE_READ: u32 = 0x1;
    pub(crate) const FILE_SHARE_WRITE: u32 = 0x2;
    pub(crate) const FILE_SHARE_DELETE: u32 = 0x4;
    pub(crate) const FILE_SHARE_READ_WRITE: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE;
    pub(crate) const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
    pub(crate) const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    pub(crate) const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    pub(crate) const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    pub(crate) const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
}

/// makes a new empty file that file browsers do not show: windows hides it by its attribute,
/// other systems by the dot its name starts with.
pub(crate) fn create_hidden(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.attributes(win32::FILE_ATTRIBUTE_HIDDEN);
    }
    options.open(path)
}

/// makes the plain file at `path` read-only for everyone, or writable by its owner again, through
/// a handle that never follows a link swapped in for it.
pub(crate) fn set_read_only(path: &Path, read_only: bool) -> io::Result<()> {
    let file = open_attributes(path)?;
    let metadata = file.metadata()?;
    if !is_plain(&metadata) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a plain file", path.display()),
        ));
    }
    let permissions = metadata.permissions();
    if permissions.readonly() == read_only {
        return Ok(());
    }
    file.set_permissions(if read_only {
        let mut permissions = permissions;
        permissions.set_readonly(true);
        permissions
    } else {
        writable(permissions)
    })
}

/// makes the read-only plain file at `path` writable again when it is `len` bytes long and has no
/// other name, so no other file's bytes become writable through it. the checks and the change go
/// through one handle, so no file put in its place between them is changed. says whether it was.
#[cfg(windows)]
pub(crate) fn unseal_alone(path: &Path, len: u64) -> io::Result<bool> {
    let file = open_attributes(path)?;
    let metadata = file.metadata()?;
    let alone = winapi_util::file::information(&file)?.number_of_links() == 1;
    let sealed = is_plain(&metadata) && metadata.permissions().readonly();
    if !(alone && sealed && metadata.len() == len) {
        return Ok(false);
    }
    file.set_permissions(writable(metadata.permissions()))?;
    Ok(true)
}

/// opens `path` only to read and change its attributes, never following a link at its end.
pub(crate) fn open_attributes(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options
            .access_mode(win32::FILE_READ_ATTRIBUTES | win32::FILE_WRITE_ATTRIBUTES)
            .custom_flags(win32::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        // a fifo would hold an open for reading until something wrote to it
        options
            .read(true)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits().cast_signed());
    }
    options.open(path)
}

/// whether `metadata` describes a plain file, not a link, a folder or a device. on windows a
/// reparse point is a link only when it names another path; a file a cloud drive, compression or
/// deduplication keeps as one reads as any file does.
pub(crate) fn is_plain(metadata: &Metadata) -> bool {
    metadata.file_type().is_file()
}

/// how many names the open `file` has.
pub(crate) fn name_count(file: &File) -> io::Result<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(file.metadata()?.nlink())
    }
    #[cfg(windows)]
    {
        Ok(winapi_util::file::information(file)?.number_of_links())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        Ok(1)
    }
}

/// opens `path` to read and write without following a link at its end, and refuses anything
/// that is not a plain file. `create` makes a missing file.
pub(crate) fn open_unfollowed(path: &Path, create: bool) -> io::Result<File> {
    #[cfg(target_os = "linux")]
    {
        raw_plain(path, true, create)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let mut options = OpenOptions::new();
        options
            .read(true)
            .write(true)
            .create(create)
            .truncate(false);
        open_plain(path, &mut options)
    }
}

#[cfg(test)]
thread_local! {
    /// whether [`try_lock`] and [`lock`] act as a disk that gives no locks does, as lustre
    /// mounted with noflock answers every flock.
    pub(crate) static NO_LOCKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(all(test, unix))]
thread_local! {
    /// whether [`try_lock`] acts as nfs and smb do, whose flock locks byte ranges and so refuses
    /// an exclusive lock through a handle open only to read.
    pub(crate) static LOCKS_NEED_A_WRITER: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

/// takes an exclusive lock on `lock` at once, as [`File::try_lock`] does.
pub(crate) fn try_lock(lock: &File) -> Result<(), std::fs::TryLockError> {
    #[cfg(test)]
    if NO_LOCKS.get() {
        return Err(std::fs::TryLockError::Error(
            io::ErrorKind::Unsupported.into(),
        ));
    }
    #[cfg(all(test, unix))]
    if LOCKS_NEED_A_WRITER.get()
        && rustix::fs::fcntl_getfl(lock).is_ok_and(|flags| {
            !flags.intersects(rustix::fs::OFlags::WRONLY | rustix::fs::OFlags::RDWR)
        })
    {
        return Err(std::fs::TryLockError::Error(rustix::io::Errno::BADF.into()));
    }
    lock.try_lock()
}

/// takes an exclusive lock on `lock`, waiting for it, as [`File::lock`] does.
pub(crate) fn lock(lock: &File) -> io::Result<()> {
    #[cfg(test)]
    if NO_LOCKS.get() {
        return Err(io::ErrorKind::Unsupported.into());
    }
    lock.lock()
}

/// opens the plain file at `path` to read, checked as [`open_unfollowed`] checks it, so reading an
/// object needs no write access to it.
pub(crate) fn read_unfollowed(path: &Path) -> io::Result<File> {
    #[cfg(target_os = "linux")]
    {
        raw_plain(path, false, false)
    }
    #[cfg(not(target_os = "linux"))]
    open_plain(path, OpenOptions::new().read(true))
}

/// the bytes `file` holds when they are at most `most`: a larger file is refused with
/// `FileTooLarge` before a byte is read, and so is one that grows past `most` as it is read.
pub(crate) fn read_at_most(file: File, most: u64) -> io::Result<Vec<u8>> {
    use std::io::Read as _;
    let held = file.metadata()?.len();
    if held > most {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let mut bytes = Vec::with_capacity(usize::try_from(held).unwrap_or_default());
    file.take(most.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > most {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(bytes)
}

/// whether `a` and `b` name one file, a link never being the file it names. unix compares their
/// devices and inodes without opening either, so a fifo a clone or a co-user put at one never
/// holds the look; windows asks the files, whose opens never wait.
pub(crate) fn is_same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        match (fs::symlink_metadata(a), fs::symlink_metadata(b)) {
            (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    same_file::is_same_file(a, b).unwrap_or(false)
}

/// the folder at `path` opened to flush it or to make files in it by handle, never waiting on a
/// fifo or a device a co-user of a shared cache put in its place: anything but a folder is
/// refused, and a link too unless `follow`.
#[cfg(unix)]
pub(crate) fn open_folder(path: &Path, follow: bool) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags};
    let mut flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NONBLOCK | OFlags::CLOEXEC;
    if !follow {
        flags |= OFlags::NOFOLLOW;
    }
    let folder = rustix::io::retry_on_intr(|| rustix::fs::open(path, flags, Mode::empty()))?;
    Ok(File::from(folder))
}

/// opens `path` as `open_plain` does on other systems, through one `open` of rustix's, since std's
/// open on musl sets close-on-exec again with a second call. it reads, writes with `write`, makes
/// a missing file with `create`, never follows a link, never waits on a fifo, closes on exec, and
/// refuses anything but a plain file in the same way.
#[cfg(target_os = "linux")]
fn raw_plain(path: &Path, write: bool, create: bool) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags};
    let mut flags = if write { OFlags::RDWR } else { OFlags::RDONLY };
    if create {
        flags |= OFlags::CREATE;
    }
    flags |= OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let opened = rustix::io::retry_on_intr(|| {
        rustix::fs::open(path, flags, Mode::from_bits_truncate(0o666))
    });
    let file = match opened {
        Ok(file) => File::from(file),
        Err(rustix::io::Errno::LOOP) => return Err(not_plain(path)),
        Err(err) => return Err(err.into()),
    };
    if is_plain(&file.metadata()?) {
        Ok(file)
    } else {
        Err(not_plain(path))
    }
}

/// the refusal to read or write `path`, a link or a special file.
pub(crate) fn not_plain(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!(
            "{} is a link or a special file, which fetchloom never reads or writes",
            path.display()
        ),
    )
}

/// opens an object to hash it and then date it again: to read, and on windows also to set its
/// times, which a read-only file allows. unix lets the owner set times through any handle.
pub(crate) fn open_to_redate(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        open_plain(
            path,
            OpenOptions::new().access_mode(win32::GENERIC_READ | win32::FILE_WRITE_ATTRIBUTES),
        )
    }
    #[cfg(not(windows))]
    read_unfollowed(path)
}

#[cfg(any(not(target_os = "linux"), test))]
fn open_plain(path: &Path, options: &mut OpenOptions) -> io::Result<File> {
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        // a fifo must not block opening before its handle can be refused
        options.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits().cast_signed());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // a link opens as itself rather than as what it points at, and is refused below
        options.custom_flags(win32::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let refused = || not_plain(path);
    let opened = options.open(path);
    // what unix answers when the name is a link
    #[cfg(unix)]
    let opened = opened.map_err(|err| {
        if err.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) {
            refused()
        } else {
            err
        }
    });
    let file = opened?;
    if is_plain(&file.metadata()?) {
        Ok(file)
    } else {
        Err(refused())
    }
}

/// held by the one flush of an archive's member under way on windows.
#[cfg(windows)]
static FLUSHING: Mutex<()> = Mutex::new(());

/// flushes what was written through `file`, an archive's member, to the disk, as `File::sync_all`
/// does. on windows no other member's flush runs meanwhile: on a runner's NTFS four flushes at once
/// took fourteen times as long in all as one after another.
pub(crate) fn flush_member(file: &File) -> io::Result<()> {
    #[cfg(windows)]
    {
        one_at_a_time(|| file.sync_all())
    }
    #[cfg(not(windows))]
    file.sync_all()
}

/// runs `flush` holding the one gate.
#[cfg(windows)]
fn one_at_a_time<T>(flush: impl FnOnce() -> T) -> T {
    static TOLD: std::sync::Once = std::sync::Once::new();
    TOLD.call_once(|| tracing::debug!("unpacked files flush to disk one at a time"));
    let _one = FLUSHING.lock().unwrap_or_else(PoisonError::into_inner);
    flush()
}

/// flushes the entries of the folder `path` on unix, where flushing a file does not make its name
/// last. elsewhere it does nothing.
#[cfg_attr(
    not(unix),
    expect(
        clippy::unnecessary_wraps,
        reason = "unix directory flush errors share this platform-independent interface"
    )
)]
pub(crate) fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        open_folder(path, true)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

/// the most files a run flushes one by one rather than with one flush of their filesystem, which
/// also waits for everything other programs wrote there. on a busy disk that flush took 0.4 to
/// 15 s, where 64 small files flushed one by one took 0.2 s. on an idle disk 64 small files cost
/// 3 to 9 ms more one by one, and one large file the same either way.
pub(crate) const MOST_FLUSHED_ALONE: usize = 64;

/// whether a linux kernel of `release`, as `uname -r` gives it, reports write-back errors to
/// syncfs, which it does from 5.8.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn syncfs_reports_errors(release: &str) -> bool {
    let mut numbers = release.split(['.', '-']).map(str::parse::<u32>);
    match (numbers.next(), numbers.next()) {
        (Some(Ok(major)), Some(Ok(minor))) => (major, minor) >= (5, 8),
        _ => false,
    }
}

/// renames `from` to `to`, refusing a taken name with `AlreadyExists`, as [`rename_new_at`] does.
#[cfg(unix)]
pub(crate) fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    rename_new_at(rustix::fs::CWD, from, rustix::fs::CWD, to, Lacking::Nothing)
}

/// what a disk lacks that [`rename_new_at`] would use. only tests say anything but
/// [`Lacking::Nothing`], to take the way a disk lacking it takes.
#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lacking {
    Nothing,
    /// a rename that refuses a taken name, as linux before 3.15.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "only tests ask for this way on purpose")
    )]
    RenameNew,
    /// that rename and links, as exfat on macos.
    RenameNewAndLinks,
}

/// renames `from` in `from_parent` to `to` in `to_parent` without replacing anything. it uses the
/// rename linux and macos have that refuses a taken name, else a link to the new name and the old
/// name's removal, else, on a disk with neither, [`rename_over_reserved`], which promises less.
#[cfg(unix)]
pub(crate) fn rename_new_at<P: rustix::path::Arg + Copy, Q: rustix::path::Arg + Copy>(
    from_parent: std::os::fd::BorrowedFd<'_>,
    from: P,
    to_parent: std::os::fd::BorrowedFd<'_>,
    to: Q,
    lacking: Lacking,
) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if lacking == Lacking::Nothing {
        match rustix::fs::renameat_with(
            from_parent,
            from,
            to_parent,
            to,
            rustix::fs::RenameFlags::NOREPLACE,
        ) {
            Ok(()) => return Ok(()),
            Err(error) if !lacks_rename_new(error) => return Err(error.into()),
            Err(_) => {}
        }
    }
    let linked = if lacking == Lacking::RenameNewAndLinks {
        Err(rustix::io::Errno::NOTSUP)
    } else {
        rustix::fs::linkat(
            from_parent,
            from,
            to_parent,
            to,
            rustix::fs::AtFlags::empty(),
        )
    };
    match linked.map_err(io::Error::from) {
        Ok(()) => rustix::fs::unlinkat(from_parent, from, rustix::fs::AtFlags::empty())
            .map_err(Into::into),
        Err(error) if refuses_links(&error) => {
            rename_over_reserved(from_parent, from, to_parent, to)
        }
        Err(error) => Err(error),
    }
}

/// renames `from` to `to` on a disk with neither a rename that refuses a taken name nor links, as
/// exfat on macos. it makes a new empty file at `to`, which refuses a taken name, then renames
/// over it once it is still empty. what someone writes into that empty file between the look and
/// the rename is replaced, and a run killed in that moment leaves the empty file at `to`.
#[cfg(unix)]
fn rename_over_reserved<P: rustix::path::Arg + Copy, Q: rustix::path::Arg + Copy>(
    from_parent: std::os::fd::BorrowedFd<'_>,
    from: P,
    to_parent: std::os::fd::BorrowedFd<'_>,
    to: Q,
) -> io::Result<()> {
    use rustix::fs::{AtFlags, FileType, Mode, OFlags};
    let empty = || {
        rustix::fs::statat(to_parent, to, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|found| {
            FileType::from_raw_mode(found.st_mode) == FileType::RegularFile && found.st_size == 0
        })
    };
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    drop(rustix::fs::openat(
        to_parent,
        to,
        flags,
        Mode::from_bits_truncate(0o600),
    )?);
    if !empty() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    rustix::fs::renameat(from_parent, from, to_parent, to).map_err(|error| {
        if empty() {
            let _ = rustix::fs::unlinkat(to_parent, to, AtFlags::empty());
        }
        error.into()
    })
}

/// whether `error`, from a rename asked never to replace, says the system or the filesystem has
/// no such rename.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn lacks_rename_new(error: rustix::io::Errno) -> bool {
    use rustix::io::Errno;
    matches!(
        error,
        Errno::NOSYS | Errno::NOTSUP | Errno::INVAL | Errno::NOTDIR
    )
}

/// renames `from` to `to`, refusing a taken name with `AlreadyExists`. it makes a second link and
/// removes the old name, since std's rename replaces. on fat and exfat, which make no links, it
/// uses tempfile's rename, which clears attributes, so a read-only file is made read-only again.
#[cfg(windows)]
pub(crate) fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    match fs::hard_link(from, to) {
        Ok(()) => fs::remove_file(from).inspect_err(|_| {
            let _ = fs::remove_file(to);
        }),
        Err(error) if refuses_links(&error) => {
            let read_only = fs::symlink_metadata(from)?.permissions().readonly();
            let mut named = tempfile::TempPath::try_from_path(from)?;
            // the file is someone's, so a failed rename must not delete it
            named.disable_cleanup(true);
            let renamed = named.persist_noclobber(to).map_err(|error| error.error);
            if read_only {
                let now = if renamed.is_ok() { to } else { from };
                let _ = set_read_only(now, true);
            }
            renamed
        }
        Err(error) => Err(error),
    }
}

/// `permissions` that let the file's owner write it.
fn writable(mut permissions: Permissions) -> Permissions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(permissions.mode() | 0o200);
    }
    #[cfg(not(unix))]
    #[expect(
        clippy::permissions_set_readonly_false,
        reason = "windows has one read-only flag, not write bits for other users"
    )]
    permissions.set_readonly(false);
    permissions
}

#[cfg(test)]
impl Volume {
    /// a volume whose hardlinks answer with `hard_link`, as one whose names the client has not
    /// heard of yet does.
    pub(crate) fn linking_with(
        scratch: PathBuf,
        hard_link: fn(&Path, &Path) -> io::Result<()>,
    ) -> Volume {
        Volume {
            hard_link,
            ..Volume::new(scratch)
        }
    }

    /// a volume that refuses to remove a read-only file, as FAT32 and exFAT do on windows, and
    /// that hardlinks only when `links` says so, which FAT cannot.
    pub(crate) fn refusing(scratch: PathBuf, links: bool) -> Volume {
        let hard_link: fn(&Path, &Path) -> io::Result<()> = if links {
            |original, link| fs::hard_link(original, link)
        } else {
            // what FAT32 and exFAT answer
            |_, _| Err(io::Error::from_raw_os_error(1))
        };
        Volume {
            scratch,
            hard_link,
            rename: |from, to| {
                if fs::symlink_metadata(to).is_ok_and(|metadata| metadata.permissions().readonly())
                {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                fs::rename(from, to)
            },
            rename_new: |from, to| rename_new(from, to),
            remove_file: |path| {
                if fs::symlink_metadata(path)?.permissions().readonly() {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                fs::remove_file(path)
            },
            remove_with: |volume, path, _| (volume.remove_file)(path),
            links: OnceLock::new(),
            pretended: None,
        }
    }

    /// this volume, losing every rename to another writer, which publishes the same bytes at the
    /// destination right before, read-only and dated [`other_writers_time`]: a rename that replaces
    /// takes the name from it, as on linux and macos, and one that never replaces is refused.
    pub(crate) fn losing_renames(self) -> Volume {
        Volume {
            rename: |from, to| {
                publish_first(from, to)?;
                fs::rename(from, to)
            },
            rename_new: |from, to| {
                publish_first(from, to)?;
                rename_new(from, to)
            },
            ..self
        }
    }

    /// this volume without a rename that refuses a taken name: asked for one, it answers as its
    /// link refuses, as a disk without either does once linux falls back to a link.
    pub(crate) fn replacing_only(self) -> Volume {
        Volume {
            rename_new: |_, _| Err(io::Error::from_raw_os_error(1)),
            ..self
        }
    }
}

/// when the other writer of [`Volume::losing_renames`] dated the file it published.
#[cfg(test)]
pub(crate) fn other_writers_time() -> std::time::SystemTime {
    // 2001 began on an even second, which FAT's two-second clock keeps
    std::time::UNIX_EPOCH + std::time::Duration::from_hours(271_752)
}

/// another writer publishing the bytes of `from` at `to`, as [`Volume::losing_renames`] has it.
#[cfg(test)]
fn publish_first(from: &Path, to: &Path) -> io::Result<()> {
    fs::write(to, fs::read(from)?)?;
    OpenOptions::new()
        .write(true)
        .open(to)?
        .set_modified(other_writers_time())?;
    crate::test_support::seal(to);
    Ok(())
}

/// `path` opened to read, sharing it with a run that replaces or removes it: on windows a reader
/// that does not allow that refuses the change.
pub(crate) fn open_shared(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        options.share_mode(
            win32::FILE_SHARE_READ | win32::FILE_SHARE_WRITE | win32::FILE_SHARE_DELETE,
        );
    }
    options.open(path)
}

/// how often [`replace`] tries again before the move fails: half a second in all.
const REPLACE_TRIES: u32 = 20;

/// puts `staged` at `path` in one step. on windows a run reading or replacing the file refuses
/// the move while it holds it, which it does for a moment, so the move is tried again for up to
/// half a second.
pub(crate) fn replace(
    mut staged: tempfile::NamedTempFile,
    path: &Path,
) -> Result<(), tempfile::PersistError> {
    let mut tries = 0;
    loop {
        match staged.persist(path) {
            Ok(_) => return Ok(()),
            Err(err)
                if cfg!(windows)
                    && err.error.kind() == io::ErrorKind::PermissionDenied
                    && tries < REPLACE_TRIES =>
            {
                staged = err.file;
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(err) => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{hardlinks, hold, seal};

    /// a read-only file, as every object is.
    fn sealed(path: &Path) {
        fs::write(path, b"abc").unwrap();
        seal(path);
    }

    fn volume(dir: &Path, links: bool) -> Volume {
        let tmp = dir.join("tmp");
        fs::create_dir(&tmp).unwrap();
        Volume::refusing(tmp, links)
    }

    fn probes_left(dir: &Path) -> usize {
        fs::read_dir(dir.join("tmp")).unwrap().count()
    }

    /// a member's flush runs holding the gate, so no other starts until it returns.
    #[cfg(windows)]
    #[test]
    fn a_flush_holds_the_gate_while_it_runs() {
        let (inside, entered) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let flushing = std::thread::spawn(move || {
            one_at_a_time(|| {
                inside.send(()).unwrap();
                released.recv().unwrap();
            });
        });
        entered.recv().unwrap();
        assert!(
            FLUSHING.try_lock().is_err(),
            "the flush under way holds the gate"
        );
        release.send(()).unwrap();
        flushing.join().unwrap();
        assert!(FLUSHING.try_lock().is_ok(), "the gate is let go after it");
    }

    /// a record is read whole up to its cap and refused past it, since a co-user of a shared cache
    /// can make one as large as a sparse file allows.
    #[test]
    fn a_file_past_its_cap_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("record");
        fs::write(&path, b"0123456789").unwrap();
        let read = |most| read_at_most(File::open(&path).unwrap(), most);
        assert_eq!(read(10).unwrap(), b"0123456789");
        assert_eq!(read(9).unwrap_err().kind(), io::ErrorKind::FileTooLarge);
        let sparse = File::options().write(true).open(&path).unwrap();
        sparse.set_len(4097).unwrap();
        assert_eq!(read(4096).unwrap_err().kind(), io::ErrorKind::FileTooLarge);
    }

    /// a file is itself and its hardlink, never a link to it nor a fifo, which is looked at
    /// without waiting for a writer.
    #[cfg(unix)]
    #[test]
    fn a_file_is_the_same_as_its_hardlink_alone() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, b"bytes").unwrap();
        let hardlink = dir.path().join("hardlink");
        fs::hard_link(&file, &hardlink).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let fifo = dir.path().join("fifo");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        assert!(is_same_file(&file, &hardlink));
        assert!(!is_same_file(&link, &file), "a link to it");
        assert!(!is_same_file(&fifo, &file));
        assert!(!is_same_file(&dir.path().join("gone"), &file));
    }

    /// a folder fetchloom flushes or makes files in by handle opens at once whatever a co-user of
    /// a shared cache put there. a fifo or a file is refused without waiting for a writer, and a
    /// link is followed only where the caller allows it.
    #[cfg(unix)]
    #[test]
    fn a_folder_opens_without_waiting_or_following_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&folder, &link).unwrap();
        let fifo = dir.path().join("fifo");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        let file = dir.path().join("file");
        fs::write(&file, b"").unwrap();
        for follow in [false, true] {
            assert!(
                open_folder(&folder, follow)
                    .unwrap()
                    .metadata()
                    .unwrap()
                    .is_dir()
            );
            assert_eq!(open_folder(&link, follow).is_ok(), follow, "the link");
            for path in [&fifo, &file] {
                let refused = open_folder(path, follow).unwrap_err();
                assert_eq!(refused.kind(), io::ErrorKind::NotADirectory, "{path:?}");
            }
        }
        sync_directory(&link).unwrap();
    }

    /// a sealed part is made writable again only while it has no other name and is as long as
    /// its record says. a part hardlinked to an object, or of another length, stays read-only.
    #[cfg(windows)]
    #[test]
    fn a_sealed_part_is_unsealed_only_alone_and_whole() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("a.part");
        sealed(&part);
        assert!(!unseal_alone(&part, 4).unwrap(), "another length");
        assert!(fs::metadata(&part).unwrap().permissions().readonly());
        let object = dir.path().join("object");
        if fs::hard_link(&part, &object).is_err() {
            // fat32 and exfat make no hardlinks, so only a part alone is left to check
            assert!(unseal_alone(&part, 3).unwrap());
            assert!(!fs::metadata(&part).unwrap().permissions().readonly());
            return crate::test_skips::skip("hardlinks", "this disk makes no hardlinks");
        }
        assert!(!unseal_alone(&part, 3).unwrap(), "a second name");
        assert!(fs::metadata(&object).unwrap().permissions().readonly());
        // windows keeps one read-only flag for every name of a file, and removes no read-only one
        set_read_only(&object, false).unwrap();
        fs::remove_file(&object).unwrap();
        seal(&part);
        assert!(unseal_alone(&part, 3).unwrap());
        assert!(!fs::metadata(&part).unwrap().permissions().readonly());
    }

    /// a dry run removes nothing and keeps each removal, in the order made, for a sweep to ask
    /// about. the names go in out of sorted order, so a sorted list could not pass for that order.
    #[test]
    fn a_dry_run_preserves_removal_membership_order_and_files() {
        let dir = tempfile::tempdir().unwrap();
        let volume = Volume::pretend(dir.path().to_path_buf());
        let paths: Vec<PathBuf> = ["object2", "object0", "object1"]
            .iter()
            .map(|name| dir.path().join(name))
            .collect();
        for path in &paths {
            fs::write(path, b"").unwrap();
            volume.remove(path).unwrap();
        }
        for path in &paths {
            assert!(volume.pretends_removed(path));
        }
        assert!(!volume.pretends_removed(&dir.path().join("other")));
        assert_eq!(volume.pretended(), paths, "in the order removed");
        assert!(paths.iter().all(|path| path.exists()), "nothing removed");
    }

    #[test]
    fn a_volume_without_hardlinks_removes_a_read_only_file() {
        let dir = tempfile::tempdir().unwrap();
        let fat = volume(dir.path(), false);
        let object = dir.path().join("object");
        sealed(&object);
        fat.remove(&object).unwrap();
        assert!(!object.exists());
        assert_eq!(probes_left(dir.path()), 0);
    }

    #[test]
    fn a_volume_with_hardlinks_keeps_the_flag_a_placed_link_shares() {
        let dir = tempfile::tempdir().unwrap();
        // FAT32 and exFAT cannot hardlink, so no placed file can share an object there
        if !hardlinks(dir.path()) {
            return crate::test_skips::skip("hardlinks", "this disk makes no hardlinks");
        }
        let volume = volume(dir.path(), true);
        let object = dir.path().join("object");
        sealed(&object);
        let placed = dir.path().join("placed.csv");
        fs::hard_link(&object, &placed).unwrap();
        let refused = volume.remove(&object).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
        assert!(object.exists());
        assert!(fs::metadata(&placed).unwrap().permissions().readonly());
        assert_eq!(probes_left(dir.path()), 0);
    }

    /// fat on windows may rename over no file at all, so the old file moves aside first and, when
    /// the new one cannot take its name, goes back, read-only as it was.
    #[test]
    fn a_replacement_on_fat_keeps_the_old_file_until_the_new_one_has_its_name() {
        let renaming_over_nothing: fn(&Path, &Path) -> io::Result<()> = |from, to| {
            if fs::symlink_metadata(to).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(from, to)
        };
        let refusing_the_new_file: fn(&Path, &Path) -> io::Result<()> = |from, to| {
            if fs::symlink_metadata(to).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            if from.file_name().is_some_and(|name| name == "new") {
                return Err(io::Error::other("the disk refused the new file"));
            }
            fs::rename(from, to)
        };
        for (rename, replaced) in [
            (refusing_the_new_file, false),
            (renaming_over_nothing, true),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let fat = Volume {
                rename,
                ..volume(dir.path(), false)
            };
            let old = dir.path().join("object");
            sealed(&old);
            let new = dir.path().join("new");
            fs::write(&new, b"new").unwrap();
            seal(&new);

            let result = fat.replace(&new, &old);

            assert_eq!(result.is_ok(), replaced, "{result:?}");
            let expected: &[u8] = if replaced { b"new" } else { b"abc" };
            assert_eq!(fs::read(&old).unwrap(), expected);
            assert_eq!(new.exists(), !replaced);
            if !replaced {
                assert!(fs::metadata(&old).unwrap().permissions().readonly());
            }
            assert_eq!(probes_left(dir.path()), 0, "nothing is left aside");
        }
    }

    #[test]
    fn a_file_refused_again_stays_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let fat = volume(dir.path(), false);
        let folder = dir.path().join("objects");
        fs::create_dir(&folder).unwrap();
        let object = folder.join("object");
        sealed(&object);
        let held = hold(&object);
        let removed = fat.remove(&object).is_ok();
        drop(held);
        // root on unix removes it anyway
        assert_eq!(removed, !object.exists());
        if !removed {
            assert!(fs::metadata(&object).unwrap().permissions().readonly());
        }
    }

    #[test]
    fn only_kernels_that_report_write_back_errors_flush_a_batch_at_once() {
        assert!(syncfs_reports_errors("6.6.87.2-microsoft-standard-WSL2"));
        assert!(syncfs_reports_errors("5.8.0"));
        assert!(syncfs_reports_errors("5.15.0-122-generic"));
        assert!(syncfs_reports_errors("5.14.0-503.el9.aarch64"));
        assert!(!syncfs_reports_errors("5.7.19"));
        assert!(!syncfs_reports_errors("4.18.0-553.el8_10.x86_64"));
        assert!(!syncfs_reports_errors("4.18.0-553.el8_10.aarch64"));
        assert!(!syncfs_reports_errors("3.10.0-1160.el7.x86_64"));
        assert!(!syncfs_reports_errors(""));
        assert!(!syncfs_reports_errors("unknown"));
    }

    /// a disk that makes no such link says so by any of its codes. the call may be missing from
    /// the system or the disk, as ENOSYS, EOPNOTSUPP and ENOTSUP say (macos keeps ENOTSUP apart
    /// and answers it on hfs+ and exfat), or FAT may answer EPERM. a full disk, a missing file or
    /// a link across drives is another failure.
    #[test]
    fn a_disk_that_makes_no_such_link_says_so_by_each_of_its_codes() {
        #[cfg(unix)]
        let codes = {
            use rustix::io::Errno;
            [
                (Errno::PERM, true),
                (Errno::NOSYS, true),
                (Errno::OPNOTSUPP, true),
                (Errno::NOTSUP, true),
                (Errno::NOSPC, false),
                (Errno::IO, false),
                (Errno::ACCESS, false),
                (Errno::EXIST, false),
                (Errno::NOENT, false),
                (Errno::XDEV, false),
                (Errno::MLINK, false),
            ]
            .map(|(errno, refuses)| (errno.raw_os_error(), refuses))
        };
        // reflink-copy wraps a windows code in an HRESULT, 0x8007 above it
        #[cfg(windows)]
        let codes = [
            (1, true),
            (50, true),
            (0x8007_0001_u32.cast_signed(), true),
            (0x8007_0032_u32.cast_signed(), true),
            (5, false),
            (17, false),
            (32, false),
            (112, false),
        ];
        for (code, refuses) in codes {
            let error = io::Error::from_raw_os_error(code);
            assert_eq!(refuses_links(&error), refuses, "{error}");
        }
        assert!(refuses_links(&io::ErrorKind::Unsupported.into()));
        assert!(!refuses_links(&io::ErrorKind::Other.into()));
    }

    /// on linux a file opens with one call and comes out as std's open gives it. a plain file
    /// opens to read, or to read and write, made where asked. a link, a folder, a fifo, a missing
    /// name or one the user may not read is refused with the same error.
    #[cfg(target_os = "linux")]
    #[test]
    fn one_call_opens_and_refuses_as_std_does() {
        use std::io::{Read as _, Write as _};
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("plain");
        fs::write(&plain, b"bytes").unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&plain, &link).unwrap();
        let fifo = dir.path().join("fifo");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &fifo,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::from_bits_truncate(0o600),
            0,
        )
        .unwrap();
        let locked = dir.path().join("locked");
        fs::write(&locked, b"secret").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        // root reads any file, so the locked case says nothing there
        let root = rustix::process::geteuid().is_root();
        let missing = dir.path().join("missing");
        let said = |opened: io::Result<File>| match opened {
            Ok(mut file) => {
                let metadata = file.metadata().unwrap();
                let mut read = Vec::new();
                file.read_to_end(&mut read).unwrap();
                Ok((read, metadata.len(), metadata.is_file()))
            }
            Err(err) => Err((err.kind(), err.raw_os_error(), err.to_string())),
        };
        let paths = [&plain, &link, dir.path(), &fifo, &locked, &missing];
        for path in paths.map(Path::new) {
            if root && path == locked {
                continue;
            }
            for write in [false, true] {
                let mut options = OpenOptions::new();
                options.read(true).write(write).truncate(false);
                let std = said(open_plain(path, &mut options));
                let raw = said(raw_plain(path, write, false));
                assert_eq!(std, raw, "{} {write}", path.display());
            }
        }
        assert_eq!(said(read_unfollowed(&plain)).unwrap().0, b"bytes");
        let made = dir.path().join("made");
        let mut file = open_unfollowed(&made, true).unwrap();
        file.write_all(b"new").unwrap();
        assert_eq!(fs::read(&made).unwrap(), b"new");
        let kept = open_unfollowed(&plain, true).unwrap().metadata().unwrap();
        assert_eq!(
            kept.len(),
            5,
            "an open that may make a file never empties one"
        );
    }
}
