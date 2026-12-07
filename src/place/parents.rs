//! directory handles keep later path swaps out of placement operations.

use std::ffi::{OsStr, OsString};
use std::fs::{File, Metadata};
use std::io;
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock};

#[cfg(target_os = "linux")]
use rustix::fs::ResolveFlags;
use rustix::fs::{self as native, AtFlags, Mode, OFlags};
use rustix::io::Errno;

use crate::space::Filesystem;
use crate::volume::Lacking;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    device: u64,
    inode: u64,
}

impl Identity {
    fn of(file: &File) -> io::Result<Self> {
        #[cfg(test)]
        tests::reading_identity();
        let metadata = file.metadata()?;
        Ok(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }
}

#[derive(Clone)]
struct Parent {
    file: Arc<File>,
    /// read when first needed: a copy needs it, a hardlink never does.
    identity: OnceLock<Identity>,
}

impl Parent {
    fn new(file: Arc<File>) -> Parent {
        Parent {
            file,
            identity: OnceLock::new(),
        }
    }

    fn identity(&self) -> io::Result<Identity> {
        if let Some(identity) = self.identity.get() {
            return Ok(*identity);
        }
        let identity = Identity::of(&self.file)?;
        Ok(*self.identity.get_or_init(|| identity))
    }
}

#[derive(Default)]
pub(super) struct Parents {
    root: OnceLock<Parent>,
}

pub(super) struct Location {
    root: Arc<File>,
    root_device: u64,
    relative: PathBuf,
    parent: Parent,
    name: OsString,
}

/// the folders of a batch of files, which unix never holds for a batch: each placement opens its
/// own folder, so there is no value of this.
pub(super) enum FolderHandles {}

impl Parents {
    /// [`Parents::locate`] of a file of the batch `handles` counts, which unix never has.
    #[expect(
        clippy::unused_self,
        reason = "unix has no batch's folders to locate through"
    )]
    pub(super) fn locate_kept(
        &self,
        handles: &FolderHandles,
        _root: &Path,
        _below: &Path,
        _real_root: bool,
    ) -> io::Result<Location> {
        match *handles {}
    }
}

impl Parents {
    /// where `below`, a path below `root`, goes: its folder, opened through the root without
    /// following a link, and its name. with `make`, missing folders are made.
    pub(super) fn locate(
        &self,
        root: &Path,
        below: &Path,
        real_root: bool,
        make: bool,
    ) -> io::Result<Location> {
        let relative = below
            .parent()
            .ok_or_else(|| invalid("a placement path is outside its root"))?;
        parts(relative).try_for_each(|part| part.map(drop))?;
        let name = below
            .file_name()
            .ok_or_else(|| invalid("a placement has no filename"))?;
        let root = if let Some(root) = self.root.get() {
            root
        } else {
            let opened = Parent::new(Arc::new(open_root(root, make, real_root)?));
            self.root.get_or_init(|| opened)
        };
        // asked of the kept root, not a clone of it, so its device is read once for all placements
        let root_device = root.identity()?.device;
        let file = Arc::new(open_relative(&root.file, relative, make, false)?);
        let parent = Parent::new(file);
        Ok(Location {
            root_device,
            root: Arc::clone(&root.file),
            relative: relative.to_path_buf(),
            parent,
            name: name.to_owned(),
        })
    }
}

impl Location {
    #[cfg(test)]
    pub(super) fn standalone(destination: &Path) -> io::Result<Self> {
        let destination = std::path::absolute(destination)?;
        let (Some(root), Some(name)) = (destination.parent(), destination.file_name()) else {
            return Err(invalid("a placement has no parent"));
        };
        Parents::default().locate(root, Path::new(name), true, false)
    }

    #[cfg(target_os = "macos")]
    pub(super) fn clone_file(&self, object: &File, writable: bool) -> io::Result<Metadata> {
        native::fclonefileat(
            object,
            &self.parent.file,
            &self.name,
            native::CloneFlags::empty(),
        )?;
        let file = self.open(OFlags::RDONLY)?;
        if let Err(error) = super::set_clone_writable(&file, writable) {
            let _ = self.remove_file();
            return Err(error);
        }
        file.metadata()
    }

    fn open(&self, flags: OFlags) -> io::Result<File> {
        native::openat(
            &self.parent.file,
            &self.name,
            flags | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map(File::from)
        .map_err(Into::into)
    }

    /// opens the file to read through its folder's handle, never following a link in its place.
    pub(super) fn open_read(&self) -> io::Result<File> {
        self.open(OFlags::RDONLY)
    }

    /// what has the name now, looked at through its folder's handle without following a link.
    pub(super) fn metadata(&self) -> io::Result<Metadata> {
        metadata(&self.parent.file, &self.name)
    }

    pub(super) fn create_file(&self, readonly: bool) -> io::Result<File> {
        self.create_with(Mode::from_bits_truncate(if readonly {
            0o444
        } else {
            0o600
        }))
    }

    /// creates a new file as a person's own editor makes one, readable and writable as the umask
    /// allows: 0666 less it.
    pub(super) fn create_shared_file(&self) -> io::Result<File> {
        self.create_with(Mode::from_bits_truncate(0o666))
    }

    fn create_with(&self, mode: Mode) -> io::Result<File> {
        native::openat(
            &self.parent.file,
            &self.name,
            OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            mode,
        )
        .map(File::from)
        .map_err(Into::into)
    }

    pub(super) fn create_folder(&self) -> io::Result<()> {
        native::mkdirat(
            &self.parent.file,
            &self.name,
            Mode::from_bits_truncate(0o777),
        )
        .map_err(Into::into)
    }

    pub(super) fn rename_to(&self, target: &Location) -> io::Result<()> {
        native::renameat(
            &self.parent.file,
            &self.name,
            &target.parent.file,
            &target.name,
        )
        .map_err(Into::into)
    }

    /// renames to `target`'s name, refusing a taken name with `AlreadyExists`.
    pub(super) fn rename_new_to(&self, target: &Location) -> io::Result<()> {
        crate::volume::rename_new_at(
            self.parent.file.as_fd(),
            self.name.as_os_str(),
            target.parent.file.as_fd(),
            target.name.as_os_str(),
            Lacking::Nothing,
        )
    }

    pub(super) fn link_to(&self, target: &Location) -> io::Result<()> {
        native::linkat(
            &self.parent.file,
            &self.name,
            &target.parent.file,
            &target.name,
            AtFlags::empty(),
        )
        .map_err(Into::into)
    }

    pub(super) fn remove_file(&self) -> io::Result<()> {
        self.unlink(AtFlags::empty())
    }

    pub(super) fn can_hardlink(&self) -> Option<bool> {
        let (staged, file) = self.create(0o600, true).ok()?;
        let linked = format!(".fetchloom-{:016x}.probe", fastrand::u64(..));
        let result = native::linkat(
            &self.parent.file,
            staged.hidden.as_str(),
            &self.parent.file,
            linked.as_str(),
            AtFlags::empty(),
        );
        drop(file);
        match result {
            Ok(()) => {
                let _ = native::unlinkat(&self.parent.file, linked.as_str(), AtFlags::empty());
                Some(true)
            }
            Err(error) if crate::volume::refuses_links(&error.into()) => Some(false),
            Err(_) => None,
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn flush_handle(&self) -> io::Result<File> {
        native::openat(
            &self.root,
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map(File::from)
        .map_err(Into::into)
    }

    /// the filesystem the opened root is on.
    pub(super) fn filesystem(&self) -> Filesystem {
        native::fstatfs(&self.root).map_or(Filesystem::Other, |stat| Filesystem::of_stat(&stat))
    }

    /// the filesystem this location's own folder is on, which a nested mount makes differ from
    /// the root's.
    #[cfg(target_os = "linux")]
    pub(super) fn folder_filesystem(&self) -> Filesystem {
        native::fstatfs(&self.parent.file)
            .map_or(Filesystem::Other, |stat| Filesystem::of_stat(&stat))
    }

    pub(super) fn other_device(&self) -> bool {
        // a folder that cannot be read is treated as another drive, which flushes its own copy
        self.parent
            .identity()
            .map_or(true, |identity| identity.device != self.root_device)
    }

    pub(super) fn link(&self, object: &Path) -> io::Result<()> {
        native::linkat(
            native::CWD,
            object,
            &self.parent.file,
            &self.name,
            AtFlags::empty(),
        )
        .map_err(Into::into)
    }

    /// gives `object` a second name hidden in this location's folder, which goes again when the
    /// result is dropped, unless it took this location's name.
    pub(super) fn stage_link(&self, object: &Path) -> io::Result<Staged> {
        let identity = self.parent.identity()?;
        loop {
            let hidden = super::copy_temporary_name();
            match native::linkat(
                native::CWD,
                object,
                &self.parent.file,
                hidden.as_str(),
                AtFlags::empty(),
            ) {
                Ok(()) => {
                    return Ok(Staged {
                        root: Arc::clone(&self.root),
                        relative: self.relative.clone(),
                        identity,
                        retained: Some(self.parent.clone()),
                        hidden,
                        published: false,
                        name: self.name.clone(),
                    });
                }
                Err(Errno::EXIST) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    /// clones `object` under a name hidden in this location's folder, read-only as a placed clone
    /// is, which goes again when the result is dropped, unless it took this location's name. one
    /// `fclonefileat` call makes the whole clone, so it needs no flush.
    #[cfg(target_os = "macos")]
    pub(super) fn stage_clone(&self, object: &File) -> io::Result<Staged> {
        let identity = self.parent.identity()?;
        loop {
            let hidden = super::copy_temporary_name();
            match native::fclonefileat(
                object,
                &self.parent.file,
                hidden.as_str(),
                native::CloneFlags::empty(),
            ) {
                Ok(()) => {
                    let staged = Staged {
                        root: Arc::clone(&self.root),
                        relative: self.relative.clone(),
                        identity,
                        retained: Some(self.parent.clone()),
                        hidden,
                        published: false,
                        name: self.name.clone(),
                    };
                    let file = File::from(native::openat(
                        &self.parent.file,
                        staged.hidden.as_str(),
                        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                        Mode::empty(),
                    )?);
                    super::set_clone_writable(&file, false)?;
                    return Ok(staged);
                }
                Err(Errno::EXIST) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    pub(super) fn create(&self, mode: u32, retained: bool) -> io::Result<(Staged, File)> {
        #[cfg(target_os = "macos")]
        let mode = u16::try_from(mode).map_err(|_| invalid("a placement mode is out of range"))?;
        loop {
            let hidden = super::copy_temporary_name();
            match native::openat(
                &self.parent.file,
                hidden.as_str(),
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::from_bits_truncate(mode),
            ) {
                Ok(file) => {
                    return Ok((
                        Staged {
                            root: Arc::clone(&self.root),
                            relative: self.relative.clone(),
                            identity: self.parent.identity()?,
                            retained: retained.then(|| self.parent.clone()),
                            hidden,
                            published: false,
                            name: self.name.clone(),
                        },
                        File::from(file),
                    ));
                }
                Err(Errno::EXIST) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    pub(super) fn remove_dir(&self) -> io::Result<()> {
        self.unlink(AtFlags::REMOVEDIR)
    }

    /// flushes the folder this location's name is in, so what was removed there stays removed.
    pub(super) fn flush_folder(&self) -> io::Result<()> {
        let folder = native::openat(
            &self.parent.file,
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        File::from(folder).sync_all()
    }

    /// removes the name, a folder's with `REMOVEDIR`. exfat on macos lists a name made composed
    /// as decomposed and finds it by either spelling, yet removes it only by the one that made it.
    /// so a name still found is removed by its other composition when that names the same entry.
    fn unlink(&self, flags: AtFlags) -> io::Result<()> {
        let removed = native::unlinkat(&self.parent.file, &self.name, flags);
        #[cfg(target_os = "macos")]
        if removed == Err(Errno::NOENT)
            && let Some(made) = other_composition(&self.parent.file, &self.name)
        {
            return native::unlinkat(&self.parent.file, made.as_str(), flags).map_err(Into::into);
        }
        removed.map_err(Into::into)
    }
}

/// `name` composed or decomposed, as it is not, when that spelling finds the entry in `parent`
/// that `name` finds.
#[cfg(target_os = "macos")]
fn other_composition(parent: &File, name: &OsStr) -> Option<String> {
    use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};
    let name = name.to_str().filter(|name| !name.is_ascii())?;
    let entry = |name: &str| native::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW).ok();
    let found = entry(name)?;
    [
        ComposingNormalizerBorrowed::new_nfc().normalize(name),
        DecomposingNormalizerBorrowed::new_nfd().normalize(name),
    ]
    .into_iter()
    .find(|other| {
        other != name
            && entry(other)
                .is_some_and(|other| (other.st_dev, other.st_ino) == (found.st_dev, found.st_ino))
    })
    .map(std::borrow::Cow::into_owned)
}

pub(super) struct Staged {
    root: Arc<File>,
    relative: PathBuf,
    identity: Identity,
    // a file named right away keeps its folder's handle; a queued copy reopens it from the root
    retained: Option<Parent>,
    hidden: String,
    published: bool,
    name: OsString,
}

impl Staged {
    fn parent(&self) -> io::Result<Arc<File>> {
        if let Some(parent) = &self.retained {
            return Ok(Arc::clone(&parent.file));
        }
        let parent = Arc::new(open_relative(&self.root, &self.relative, false, false)?);
        if Identity::of(&parent)? != self.identity {
            return Err(invalid("a placement parent changed before publication"));
        }
        Ok(parent)
    }

    pub(super) fn publish(mut self) -> io::Result<Metadata> {
        let parent = self.parent()?;
        self.name_in(&parent)?;
        metadata(&parent, &self.name)
    }

    /// gives the staged file its name in place of the plain file there while `unchanged` says that
    /// file still looks as it did, and returns the new look. otherwise it returns none and the
    /// staged file is gone.
    pub(super) fn replace(
        mut self,
        unchanged: impl FnOnce(&Metadata) -> bool,
    ) -> io::Result<Option<Metadata>> {
        let parent = self.parent()?;
        let found = metadata(&parent, &self.name)?;
        if !found.file_type().is_file() || !unchanged(&found) {
            return Ok(None);
        }
        native::renameat(&parent, self.hidden.as_str(), &parent, &self.name)?;
        self.published = true;
        metadata(&parent, &self.name).map(Some)
    }

    fn name_in(&mut self, parent: &File) -> io::Result<()> {
        publish(parent, &self.hidden, &self.name, Lacking::Nothing)?;
        self.published = true;
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.published
            && let Ok(parent) = self.parent()
        {
            let _ = native::unlinkat(&parent, self.hidden.as_str(), AtFlags::empty());
        }
    }
}

fn metadata(parent: &File, name: &OsStr) -> io::Result<Metadata> {
    #[cfg(target_os = "linux")]
    let mode = OFlags::PATH;
    #[cfg(not(target_os = "linux"))]
    let mode = OFlags::RDONLY | OFlags::NONBLOCK;
    let file = File::from(native::openat(
        parent,
        name,
        mode | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    file.metadata()
}

fn publish(parent: &File, hidden: &str, name: &OsStr, lacking: Lacking) -> io::Result<()> {
    crate::volume::rename_new_at(
        parent.as_fd(),
        OsStr::new(hidden),
        parent.as_fd(),
        name,
        lacking,
    )
}

fn flags() -> OFlags {
    #[cfg(target_os = "linux")]
    let mode = OFlags::PATH;
    #[cfg(not(target_os = "linux"))]
    let mode = OFlags::RDONLY;
    mode | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/// the folder names along `path`, refusing any part that would leave its root.
fn parts(path: &Path) -> impl Iterator<Item = io::Result<&OsStr>> {
    path.components().filter_map(|part| match part {
        Component::Normal(name) => Some(Ok(name)),
        Component::CurDir => None,
        _ => Some(Err(invalid("a placement parent must stay below its root"))),
    })
}

/// opens the folder `name` in `parent` without following a link. with `make`, a missing one is
/// made; `absent` says it was found missing, so it is made before it is looked for.
fn component(parent: &File, name: &OsStr, make: bool, absent: bool) -> io::Result<File> {
    let create = || match native::mkdirat(parent, name, Mode::from_bits_truncate(0o777)) {
        Ok(()) | Err(Errno::EXIST) => Ok(()),
        Err(error) => Err(error),
    };
    let opened = if make && absent {
        create()?;
        native::openat(parent, name, flags(), Mode::empty())
    } else {
        match native::openat(parent, name, flags(), Mode::empty()) {
            Err(Errno::NOENT) if make => {
                create()?;
                native::openat(parent, name, flags(), Mode::empty())
            }
            found => found,
        }
    };
    match opened {
        Ok(file) => Ok(File::from(file)),
        Err(error @ (Errno::NOTDIR | Errno::LOOP)) => {
            if native::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|stat| {
                native::FileType::from_raw_mode(stat.st_mode) == native::FileType::Symlink
            }) {
                return Err(invalid(
                    "a placement parent is a link, and fetchloom only places files in real folders",
                ));
            }
            Err(error.into())
        }
        Err(error) => Err(error.into()),
    }
}

pub(super) fn open_root(path: &Path, make: bool, real: bool) -> io::Result<File> {
    let absolute = std::path::absolute(path)?;
    let Some(parent) = absolute.parent() else {
        return native::openat(native::CWD, absolute, flags(), Mode::empty())
            .map(File::from)
            .map_err(Into::into);
    };
    // ancestors of the chosen root may themselves have aliases, such as /var on macos
    let folder = match File::open(parent) {
        Ok(folder) => folder,
        Err(error) if make && error.kind() == io::ErrorKind::NotFound => {
            open_root(parent, true, true)?
        }
        Err(error) => return Err(error),
    };
    let Some(name) = absolute.file_name() else {
        return open_root(&std::fs::canonicalize(&absolute)?, make, real);
    };
    if !real {
        if make {
            match native::mkdirat(&folder, name, Mode::from_bits_truncate(0o777)) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(error) => return Err(error.into()),
            }
        }
        return native::openat(&folder, name, flags() & !OFlags::NOFOLLOW, Mode::empty())
            .map(File::from)
            .map_err(Into::into);
    }
    component(&folder, name, make, false)
}

pub(super) fn open_relative(
    root: &File,
    path: &Path,
    make: bool,
    fallback: bool,
) -> io::Result<File> {
    parts(path).try_for_each(|part| part.map(drop))?;
    #[cfg(target_os = "linux")]
    let absent = if fallback {
        false
    } else {
        let below = if parts(path).next().is_none() {
            Path::new(".")
        } else {
            path
        };
        match native::openat2(
            root,
            below,
            flags(),
            Mode::empty(),
            ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
        ) {
            Ok(file) => return Ok(File::from(file)),
            Err(Errno::NOSYS | Errno::NOTSUP | Errno::INVAL | Errno::NOTDIR) => false,
            // the path is missing, so its last folder surely is
            Err(Errno::NOENT) if make => true,
            Err(Errno::LOOP) => {
                return Err(invalid(
                    "a placement parent is a link, and fetchloom only places files in real folders",
                ));
            }
            Err(error) => return Err(error.into()),
        }
    };
    #[cfg(not(target_os = "linux"))]
    let absent = {
        let _ = fallback;
        false
    };
    let mut folder: Option<File> = None;
    let mut parts = parts(path).peekable();
    while let Some(part) = parts.next() {
        let last = parts.peek().is_none();
        let parent = folder.as_ref().unwrap_or(root);
        folder = Some(component(parent, part?, make, absent && last)?);
    }
    folder.map_or_else(|| root.try_clone(), Ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use std::os::unix::fs::symlink;

    thread_local! {
        static IDENTITY_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    pub(super) fn reading_identity() {
        IDENTITY_READS.set(IDENTITY_READS.get() + 1);
    }

    /// the root's device is read once and kept, so placing many files does not ask the
    /// filesystem about the root again for each.
    #[test]
    fn locating_reads_the_root_once() {
        let dir = tempfile::tempdir().unwrap();
        let parents = Parents::default();
        IDENTITY_READS.set(0);
        for name in ["a", "b"] {
            let location = parents
                .locate(dir.path(), Path::new(name), true, false)
                .unwrap();
            assert_eq!(
                location.root_device,
                fs::metadata(dir.path()).unwrap().dev()
            );
        }
        assert_eq!(IDENTITY_READS.get(), 1);
    }

    #[test]
    fn relative_resolution_rejects_links_and_escapes_in_both_paths() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("real")).unwrap();
        symlink("real", dir.path().join("link")).unwrap();
        let root = open_root(dir.path(), false, true).unwrap();
        for fallback in [false, true] {
            for path in ["../escape", "/escape", "link"] {
                assert!(
                    open_relative(&root, Path::new(path), false, fallback).is_err(),
                    "{path}"
                );
            }
            assert!(open_relative(&root, Path::new("real/new"), true, fallback).is_ok());
        }
    }

    #[test]
    fn publication_and_cleanup_keep_the_parent_that_created_the_file() {
        for retain in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("data");
            let outside = dir.path().join("outside");
            fs::create_dir_all(root.join("set")).unwrap();
            fs::create_dir(&outside).unwrap();
            let parents = Parents::default();
            let location = parents
                .locate(&root, Path::new("set/file"), true, false)
                .unwrap();
            let (staged, mut output) = location.create(0o600, retain).unwrap();
            output.write_all(b"pinned").unwrap();
            let hidden = staged.hidden.clone();
            fs::rename(root.join("set"), root.join("saved")).unwrap();
            symlink(&outside, root.join("set")).unwrap();
            fs::write(outside.join(&hidden), b"foreign").unwrap();
            let result = staged.publish();
            assert_eq!(fs::read(outside.join(&hidden)).unwrap(), b"foreign");
            assert!(!outside.join("file").exists());
            if retain {
                assert!(result.is_ok());
                assert_eq!(fs::read(root.join("saved/file")).unwrap(), b"pinned");
            } else {
                assert!(result.is_err());
            }
        }
    }

    #[test]
    fn publication_releases_ownership_of_the_hidden_name() {
        let dir = tempfile::tempdir().unwrap();
        let parents = Parents::default();
        let location = parents
            .locate(dir.path(), Path::new("file"), true, false)
            .unwrap();
        let (mut staged, mut file) = location.create(0o600, true).unwrap();
        file.write_all(b"placed").unwrap();
        let hidden = dir.path().join(&staged.hidden);
        staged.name_in(&location.parent.file).unwrap();
        fs::write(&hidden, b"another owner").unwrap();
        drop(staged);
        assert_eq!(fs::read(hidden).unwrap(), b"another owner");
        assert_eq!(fs::read(dir.path().join("file")).unwrap(), b"placed");
    }

    #[test]
    fn removal_and_pruning_keep_the_resolved_parent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("data");
        let outside = dir.path().join("outside");
        fs::create_dir_all(root.join("set")).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(root.join("set/file"), b"placed").unwrap();
        fs::write(outside.join("file"), b"foreign").unwrap();
        let parents = Parents::default();
        let location = parents
            .locate(&root, Path::new("set/file"), true, false)
            .unwrap();
        let folder = parents
            .locate(&root, Path::new("set"), true, false)
            .unwrap();
        fs::rename(root.join("set"), root.join("saved")).unwrap();
        symlink(&outside, root.join("set")).unwrap();
        location.remove_file().unwrap();
        assert!(folder.remove_dir().is_err());
        assert_eq!(fs::read(outside.join("file")).unwrap(), b"foreign");
        assert!(!root.join("saved/file").exists());
    }

    #[test]
    fn publication_never_replaces_files_or_links_in_either_kernel_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = open_root(dir.path(), false, true).unwrap();
        fs::write(dir.path().join("source"), b"new").unwrap();
        fs::write(dir.path().join("target"), b"old").unwrap();
        symlink("target", dir.path().join("link")).unwrap();
        for lacking in [
            Lacking::Nothing,
            Lacking::RenameNew,
            Lacking::RenameNewAndLinks,
        ] {
            for name in ["target", "link"] {
                assert_eq!(
                    publish(&root, "source", OsStr::new(name), lacking)
                        .unwrap_err()
                        .kind(),
                    io::ErrorKind::AlreadyExists
                );
                assert_eq!(fs::read(dir.path().join("source")).unwrap(), b"new");
                assert_eq!(fs::read(dir.path().join("target")).unwrap(), b"old");
            }
        }
    }

    /// a disk with neither a rename that refuses a taken name nor links, as exfat on macos, still
    /// gets each file under its name.
    #[test]
    fn publication_names_the_file_where_a_disk_lacks_links_and_rename_new() {
        let dir = tempfile::tempdir().unwrap();
        let root = open_root(dir.path(), false, true).unwrap();
        fs::write(dir.path().join("source"), b"new").unwrap();

        publish(
            &root,
            "source",
            OsStr::new("named"),
            Lacking::RenameNewAndLinks,
        )
        .unwrap();

        assert_eq!(fs::read(dir.path().join("named")).unwrap(), b"new");
        assert!(!dir.path().join("source").exists());
    }

    #[test]
    fn queued_copies_keep_only_the_root_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let parents = Parents::default();
        let mut queued = Vec::new();
        for index in 0..256 {
            let path = PathBuf::from(format!("{index}/file"));
            let location = parents.locate(dir.path(), &path, true, true).unwrap();
            let weak = Arc::downgrade(&location.parent.file);
            let (staged, output) = location.create(0o600, false).unwrap();
            drop(output);
            drop(location);
            queued.push((staged, weak));
        }
        assert_eq!(
            queued
                .iter()
                .filter(|(_, parent)| parent.upgrade().is_some())
                .count(),
            0
        );
        drop(queued);
        assert!(fs::read_dir(dir.path()).unwrap().all(|entry| {
            fs::read_dir(entry.unwrap().path())
                .unwrap()
                .next()
                .is_none()
        }));
    }
}
