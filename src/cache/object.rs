//! new objects written in one go, as an archive's members or a mirror's copies: each is made
//! read-only in `tmp/`, hashed as it is written, dated by its birth and flushed before publishing.

use std::fs::{File, FileTimes, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(any(unix, test))]
use std::time::UNIX_EPOCH;
use std::time::{Duration, SystemTime};

use super::{Cache, Staging, Stored};
use crate::digest::{BlobHasher, BlobId, Block, Hasher, Md5, Md5Hasher, Sha256};
use crate::stop::Stop;
use crate::volume::{Volume, is_plain};

/// a new object being written into `tmp/`. dropped before it is sealed, it leaves nothing.
pub(crate) struct NewObject {
    file: File,
    temp: Temporary,
    hasher: Hasher,
    written: u64,
    begun: Option<SystemTime>,
}

/// what [`Cache::copy_in`] made of a file another program keeps, such as a mirror's copy.
pub(crate) enum Copied {
    /// the pinned bytes, sealed in `tmp/` and ready to publish.
    Sealed(Sealed),
    /// a file of another size, left unread, or one that grew while it was read.
    OtherSize,
    /// bytes other than the pinned ones, none of which the cache keeps.
    OtherBytes,
    /// a link or a special file, left unopened.
    NotPlain,
    /// the file could not be read: `NotFound` when nothing is there.
    Unread(io::Error),
}

/// what stopped a copy into the cache: reading the file given, or writing the cache's copy.
pub(super) enum Fault {
    Source(io::Error),
    Cache(io::Error),
}

/// an object written in full and flushed to disk, waiting in `tmp/` to be put in place. dropped
/// before it is published, it leaves nothing.
pub(crate) struct Sealed {
    temp: Temporary,
    pub(crate) digest: Sha256,
    pub(crate) size: u64,
    /// whether the bytes are a clone of the file they came from, sharing its room on the disk.
    pub(crate) cloned: bool,
}

/// the name of a file this process made in `tmp/`. dropped before the file is published, it
/// removes the file.
struct Temporary {
    path: PathBuf,
    volume: Arc<Volume>,
    published: bool,
    // a member may outlive the caller's staging handle while a writer finishes sealing it
    staging: Option<Arc<Staging>>,
}

impl Drop for Temporary {
    fn drop(&mut self) {
        if !self.published {
            if let Some(staging) = &self.staging {
                let _ = staging.remove_member(&self.path);
            } else {
                let _ = self.volume.remove(&self.path);
            }
        }
    }
}

impl Cache {
    /// starts a batch of new objects that [`Batch::flush`] flushes with one call, as
    /// [`batch_in`] says.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn batch(&self) -> io::Result<Option<Batch>> {
        batch_in(&self.root.join("tmp"))
    }

    pub(crate) fn new_object(&self) -> io::Result<NewObject> {
        self.new_object_in(&self.root.join("tmp"), None)
    }

    /// a new object holding the file at `source`, which another program keeps, when its bytes are
    /// the ones `digest` and `size` pin. the file is cloned or copied, never linked. without
    /// `flush` the caller flushes a `Batch` before publishing it.
    ///
    /// # Errors
    ///
    /// a failure to write the object, and `Interrupted` when `stop` asks. failing to read
    /// `source` is [`Copied::Unread`].
    pub(crate) fn copy_in(
        &self,
        source: &Path,
        digest: &Sha256,
        size: u64,
        flush: bool,
        stop: &Stop,
    ) -> io::Result<Copied> {
        match opened(source, size) {
            Ok(input) => self.copy_opened(input, digest, size, flush, stop),
            Err(copied) => Ok(copied),
        }
    }

    /// [`Cache::copy_in`] of `input`, a plain file open to read, which a caller opened without
    /// following a link. its bytes must be the `size` bytes `digest` pins.
    ///
    /// # Errors
    ///
    /// a failure to write the object, and `Interrupted` when `stop` asks. failing to read
    /// `input` is [`Copied::Unread`].
    pub(crate) fn copy_opened(
        &self,
        mut input: File,
        digest: &Sha256,
        size: u64,
        flush: bool,
        stop: &Stop,
    ) -> io::Result<Copied> {
        let most = size.saturating_add(1);
        #[cfg(target_os = "macos")]
        if let Some(object) = self.clone_of(&input, most, stop)? {
            return Self::checked(object, true, digest, size, flush);
        }
        let mut object = self.new_object()?;
        #[cfg(target_os = "linux")]
        let cloned = object.clone_from(&input, most, most, stop)?;
        #[cfg(not(target_os = "linux"))]
        let cloned = false;
        if !cloned {
            match object.copy_from(&mut input, most, stop) {
                Ok(()) => {}
                Err(Fault::Source(err)) => return Ok(Copied::Unread(err)),
                Err(Fault::Cache(err)) => return Err(err),
            }
        }
        Self::checked(object, cloned, digest, size, flush)
    }

    /// `object`, all of it written, sealed when its bytes are the `size` bytes `digest` pins.
    fn checked(
        object: NewObject,
        cloned: bool,
        digest: &Sha256,
        size: u64,
        flush: bool,
    ) -> io::Result<Copied> {
        if object.written != size {
            return Ok(Copied::OtherSize);
        }
        if object.hasher.sha256_so_far() != *digest {
            return Ok(Copied::OtherBytes);
        }
        let mut sealed = object.seal(flush)?;
        sealed.cloned = cloned;
        Ok(Copied::Sealed(sealed))
    }

    /// a new object in `tmp/` that clones `source`, hashed from the clone itself, at most `most`
    /// bytes, and read-only as every object is. none when the disk makes no clone of it, as
    /// another volume or a disk other than apfs.
    #[cfg(target_os = "macos")]
    fn clone_of(&self, source: &File, most: u64, stop: &Stop) -> io::Result<Option<NewObject>> {
        let folder = self.root.join("tmp");
        let name = format!("{:016x}.new", fastrand::u64(..));
        let parent = crate::volume::open_folder(&folder, false)?;
        if let Err(err) =
            rustix::fs::fclonefileat(source, &parent, &name, rustix::fs::CloneFlags::empty())
        {
            tracing::debug!(%err, "no clone, so the bytes are copied");
            return Ok(None);
        }
        let temp = Temporary {
            path: folder.join(&name),
            volume: Arc::clone(&self.volume),
            published: false,
            staging: None,
        };
        // a clone takes its source's mode, which another tool may have left writable
        let file = crate::volume::read_unfollowed(&temp.path)?;
        rustix::fs::fchmod(&file, rustix::fs::Mode::from_raw_mode(0o444))?;
        let begun = begun(&file);
        let mut object = NewObject {
            file,
            temp,
            hasher: Hasher::default(),
            written: 0,
            begun,
        };
        let mut clone = crate::volume::read_unfollowed(&object.temp.path)?;
        let (hasher, written) = (&mut object.hasher, &mut object.written);
        each_block(&mut clone, most, Block::sized(most), stop, |block| {
            hasher.update(block);
            *written += block.len() as u64;
            Ok(())
        })
        .map_err(|(Fault::Source(err) | Fault::Cache(err))| err)?;
        Ok(Some(object))
    }

    pub(super) fn new_object_in(
        &self,
        folder: &Path,
        staging: Option<Arc<Staging>>,
    ) -> io::Result<NewObject> {
        loop {
            let path = folder.join(format!("{:016x}.new", fastrand::u64(..)));
            let created = staging.as_ref().map_or_else(
                || create_sealed(&path).inspect(|file| self.sharing.share(file)),
                |staging| staging.create_member(&path),
            );
            match created {
                Ok(file) => {
                    let begun = begun(&file);
                    return Ok(NewObject {
                        file,
                        temp: Temporary {
                            path,
                            volume: Arc::clone(&self.volume),
                            published: false,
                            staging,
                        },
                        hasher: Hasher::default(),
                        written: 0,
                        begun,
                    });
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err),
            }
        }
    }
}

/// `source` opened as [`Cache::copy_in`] reads it: a plain file of `size` bytes by its name and by
/// its open handle, never followed through a link. anything else is what `copy_in` makes of it.
fn opened(source: &Path, size: u64) -> Result<File, Copied> {
    let found = std::fs::symlink_metadata(source).map_err(Copied::Unread)?;
    if !is_plain(&found) {
        return Err(Copied::NotPlain);
    }
    if found.len() != size {
        return Err(Copied::OtherSize);
    }
    let input = match crate::volume::read_unfollowed(source) {
        Ok(input) => input,
        Err(err) if err.kind() == io::ErrorKind::InvalidInput => return Err(Copied::NotPlain),
        Err(err) => return Err(Copied::Unread(err)),
    };
    match input.metadata() {
        Ok(found) if found.len() == size => Ok(input),
        Ok(_) => Err(Copied::OtherSize),
        Err(err) => Err(Copied::Unread(err)),
    }
}

/// whether the file at `source` holds the bytes `digest` and `size` pin, read as
/// [`Cache::copy_in`] reads it but writing nothing. a file that cannot be read holds nothing.
///
/// # Errors
///
/// `Interrupted` when `stop` asks.
pub(crate) fn holds_pinned(
    source: &Path,
    digest: &Sha256,
    size: u64,
    stop: &Stop,
) -> io::Result<bool> {
    Ok(sha256_of(source, size, stop)? == Some(*digest))
}

/// the SHA-256 of the file at `source` when it is a plain file of `size` bytes, read as
/// [`read_whole`] reads it. a file that cannot be read has none.
///
/// # Errors
///
/// `Interrupted` when `stop` asks.
pub(crate) fn sha256_of(source: &Path, size: u64, stop: &Stop) -> io::Result<Option<Sha256>> {
    let mut hasher = Hasher::default();
    let whole = read_whole(source, size, stop, |block| hasher.update(block))?;
    Ok(whole.then(|| hasher.sha256_so_far()))
}

/// the id git gives the file at `source` when it is a plain file of `size` bytes, read as
/// [`read_whole`] reads it. a file that cannot be read has none.
///
/// # Errors
///
/// `Interrupted` when `stop` asks.
pub(super) fn blob_id_of(source: &Path, size: u64, stop: &Stop) -> io::Result<Option<BlobId>> {
    let mut hasher = BlobHasher::new(size);
    let whole = read_whole(source, size, stop, |block| hasher.update(block))?;
    Ok(whole.then(|| hasher.finish()))
}

/// the MD5 of the file at `source` when it is a plain file of `size` bytes, read as
/// [`read_whole`] reads it. a file that cannot be read has none.
///
/// # Errors
///
/// `Interrupted` when `stop` asks.
pub(super) fn md5_of(source: &Path, size: u64, stop: &Stop) -> io::Result<Option<Md5>> {
    let mut hasher = Md5Hasher::default();
    let whole = read_whole(source, size, stop, |block| hasher.update(block))?;
    Ok(whole.then(|| hasher.finish()))
}

/// hands each block of the file at `source` to `take`, read as [`Cache::copy_in`] reads it but
/// writing nothing: whether it is a plain file of `size` bytes, read whole.
fn read_whole(source: &Path, size: u64, stop: &Stop, take: impl FnMut(&[u8])) -> io::Result<bool> {
    let Ok(input) = opened(source, size) else {
        return Ok(false);
    };
    let ahead = crate::digest::reads_ahead(size.saturating_add(1));
    read_whole_from(input, size, stop, take, ahead)
}

/// what [`read_whole`] makes of `input`, opened as it opens a file, reading on a second thread when
/// `ahead`. either way it reads `input` in order to its end or one byte past `size` and answers
/// from what the reads gave, so a change the reads meet counts alike.
fn read_whole_from(
    mut input: impl Read + Send,
    size: u64,
    stop: &Stop,
    mut take: impl FnMut(&[u8]),
    ahead: bool,
) -> io::Result<bool> {
    let mut read = 0_u64;
    let most = size.saturating_add(1);
    let mut each = |block: &[u8]| {
        take(block);
        read += block.len() as u64;
        Ok(())
    };
    let block = Block::sized(most);
    let _hashing = crate::digest::Hashing::begin();
    let ended = if ahead {
        each_block_ahead(&mut input, most, block, stop, &mut each)
    } else {
        each_block(&mut input, most, block, stop, each)
    };
    match ended {
        Ok(()) => Ok(read == size),
        Err(Fault::Source(_)) => Ok(false),
        Err(Fault::Cache(err)) => Err(err),
    }
}

/// starts a batch of new files in `folder` that [`Batch::flush`] flushes with one call, or `None`
/// when each must flush alone. it opens the filesystem before the first write, as linux reports a
/// failed write-back only to descriptors opened before it, and to syncfs only from 5.8.
#[cfg(target_os = "linux")]
pub(crate) fn batch_in(folder: &Path) -> io::Result<Option<Batch>> {
    let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    if !crate::volume::syncfs_reports_errors(&release) {
        return Ok(None);
    }
    Ok(Some(Batch::open(folder)?))
}

/// on macos fsync only hands a file to the drive and `F_FULLFSYNC` empties the drive's cache for
/// every file at once, so each file gets fsync as it is sealed and the batch one `F_FULLFSYNC`.
#[cfg(target_os = "macos")]
#[expect(clippy::unnecessary_wraps, reason = "linux may fail to open the batch")]
pub(crate) fn batch_in(folder: &Path) -> io::Result<Option<Batch>> {
    Ok(Some(Batch(folder.to_path_buf())))
}

/// new objects written since the batch began, flushed together.
#[cfg(target_os = "linux")]
#[derive(Debug)]
pub(crate) struct Batch {
    file: File,
    device: u64,
}

#[cfg(target_os = "linux")]
impl Batch {
    pub(super) fn open(folder: &Path) -> io::Result<Batch> {
        use std::os::unix::fs::MetadataExt as _;

        let file = crate::volume::open_folder(folder, false)?;
        let device = file.metadata()?.dev();
        Ok(Batch { file, device })
    }

    #[cfg(test)]
    pub(crate) fn with_file_for_test(file: File) -> Batch {
        use std::os::unix::fs::MetadataExt as _;

        let device = file.metadata().unwrap().dev();
        Batch { file, device }
    }

    /// whether the batch's flush reaches the file `metadata` describes, on its filesystem.
    pub(crate) fn covers(&self, metadata: &std::fs::Metadata) -> bool {
        use std::os::unix::fs::MetadataExt as _;

        self.device == metadata.dev()
    }

    /// flushes everything written to the cache's filesystem. each call reports a write-back
    /// error since the one before, so a batch may flush more than once.
    pub(crate) fn flush(&self) -> io::Result<()> {
        rustix::fs::syncfs(&self.file)?;
        Ok(())
    }

    /// whether the cache is on xfs, where flushing 10,000 new small files took three times as
    /// long as on ext4, and a flush started while they were written made unpacking them faster.
    pub(crate) fn is_xfs(&self) -> bool {
        rustix::fs::fstatfs(&self.file).is_ok_and(|stat| {
            crate::space::Filesystem::of_stat(&stat) == crate::space::Filesystem::Xfs
        })
    }

    /// whether the cache is on btrfs, where every create, link and unlink in it queues on the
    /// subvolume's tree lock.
    pub(crate) fn is_btrfs(&self) -> bool {
        rustix::fs::fstatfs(&self.file).is_ok_and(|stat| {
            crate::space::Filesystem::of_stat(&stat) == crate::space::Filesystem::Btrfs
        })
    }
}

/// new objects sealed with a plain fsync since the batch began, made durable together.
#[cfg(target_os = "macos")]
#[derive(Debug)]
pub(crate) struct Batch(PathBuf);

#[cfg(target_os = "macos")]
impl Batch {
    pub(crate) fn flush(self) -> io::Result<()> {
        let file = tempfile::tempfile_in(&self.0)?;
        match rustix::fs::fcntl_fullfsync(&file) {
            // a drive that takes no `F_FULLFSYNC`, as some external and network ones, has had
            // each object's fsync, which is all it offers
            Err(rustix::io::Errno::NOTSUP | rustix::io::Errno::INVAL) => Ok(()),
            result => result.map_err(Into::into),
        }
    }
}

/// creates a file read-only from the start. the handle that created it may still write, so the
/// file never needs sealing later.
fn create_sealed(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.attributes(crate::volume::win32::FILE_ATTRIBUTE_READONLY);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o444);
    }
    options.open(path)
}

impl NewObject {
    /// writes what `input` holds into the object, at most `most` bytes, looking for a stop
    /// between blocks.
    pub(super) fn copy_from(
        &mut self,
        input: &mut impl Read,
        most: u64,
        stop: &Stop,
    ) -> Result<(), Fault> {
        each_block(input, most, Block::sized(most), stop, |block| {
            self.write_all(block)
        })
    }

    /// clones `source` into the object and hashes the clone itself, at most `most` bytes, through a
    /// buffer for about `expected`. false when the disk makes no clone, leaving the object empty.
    #[cfg(target_os = "linux")]
    pub(super) fn clone_from(
        &mut self,
        source: &File,
        most: u64,
        expected: u64,
        stop: &Stop,
    ) -> io::Result<bool> {
        if let Err(err) = rustix::fs::ioctl_ficlone(&self.file, source) {
            tracing::debug!(%err, "no reflink, so the bytes are copied");
            return Ok(false);
        }
        let mut clone = crate::volume::read_unfollowed(&self.temp.path)?;
        let (hasher, written) = (&mut self.hasher, &mut self.written);
        each_block(&mut clone, most, Block::sized(expected), stop, |block| {
            hasher.update(block);
            *written += block.len() as u64;
            Ok(())
        })
        .map_err(|(Fault::Source(err) | Fault::Cache(err))| err)?;
        Ok(true)
    }

    /// another handle on the object's open file. a flush through it reports what a flush through
    /// the writing handle would, since both share one open file.
    pub(crate) fn handle(&self) -> io::Result<File> {
        self.file.try_clone()
    }

    /// another handle on the object, for [`start_writeback`] elsewhere, once it holds at least
    /// `from` bytes.
    pub(crate) fn writeback_handle(&self, from: u64) -> Option<File> {
        if self.written < from {
            return None;
        }
        self.file.try_clone().ok()
    }

    /// closes the object. with `flush` its bytes reach the disk first, so a power cut cannot
    /// leave it empty; without, the caller flushes a whole batch at once before publishing any.
    pub(crate) fn seal(self, flush: bool) -> io::Result<Sealed> {
        self.seal_flushing(flush, File::sync_all)
    }

    /// [`NewObject::seal`], flushing through `sync` when `flush` asks, as an archive's member
    /// flushes through [`crate::volume::flush_member`].
    pub(crate) fn seal_flushing(
        self,
        flush: bool,
        sync: impl FnOnce(&File) -> io::Result<()>,
    ) -> io::Result<Sealed> {
        let NewObject {
            file,
            temp,
            hasher,
            written,
            begun,
        } = self;
        // dated before the flush, so the time reaches the disk with the bytes
        if let Err(err) = date_by_birth(&file, begun) {
            tracing::debug!(%err, "could not date an object by its birth");
        }
        if flush {
            sync(&file)?;
        }
        // a batched object still needs its plain fsync on macos for the batch's `F_FULLFSYNC` to
        // make it durable
        #[cfg(target_os = "macos")]
        if !flush {
            rustix::fs::fsync(&file)?;
        }
        drop(file);
        let (digest, _) = hasher.finish();
        Ok(Sealed {
            temp,
            digest,
            size: written,
            cloned: false,
        })
    }
}

/// starts the disk writing `file`'s bytes without waiting for them. on linux, `fadvise` with
/// `DONTNEED` starts write-back of dirty pages, as `sync_file_range` would without unsafe code, and
/// leaves those still dirty or being written in memory. it can wait while the disk is busy, so a
/// writer leaves it to another thread. elsewhere it does nothing.
pub(crate) fn start_writeback(file: &File) {
    #[cfg(target_os = "linux")]
    if let Err(err) = rustix::fs::fadvise(file, 0, None, rustix::fs::Advice::DontNeed) {
        tracing::debug!(%err, "could not start writing an archive's member to the disk");
    }
    #[cfg(not(target_os = "linux"))]
    let _ = file;
}

impl Sealed {
    /// puts the object in place under its hash.
    pub(crate) fn publish(self, cache: &Cache) -> io::Result<Stored> {
        let Sealed {
            mut temp,
            digest,
            size,
            ..
        } = self;
        if let Some(staging) = &temp.staging {
            staging.check_member_parent(&temp.path)?;
        }
        let stored = cache.link_object(&temp.path, digest, size, None)?;
        // linking moved or removed the file, and whatever has its name now is not ours to touch
        temp.published = true;
        Ok(stored)
    }
}

impl Write for NewObject {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let written = self.file.write(buffer)?;
        self.hasher.update(&buffer[..written]);
        self.written += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// hands `each` what `input` holds a block at a time, read through `block`, at most `most` bytes
/// in all, and stops between blocks when `stop` asks, which is the cache's side's `Interrupted`.
fn each_block(
    input: &mut impl Read,
    most: u64,
    mut block: Block,
    stop: &Stop,
    mut each: impl FnMut(&[u8]) -> io::Result<()>,
) -> Result<(), Fault> {
    let block = block.get();
    let mut left = most;
    while left > 0 {
        stop.check_io().map_err(Fault::Cache)?;
        let want = usize::try_from(left).map_or(block.len(), |left| left.min(block.len()));
        let read = match input.read(&mut block[..want]) {
            Ok(0) => return Ok(()),
            Ok(read) => read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(Fault::Source(err)),
        };
        each(&block[..read]).map_err(Fault::Cache)?;
        left -= read as u64;
    }
    Ok(())
}

/// [`each_block`] with the same reads through `block`, and one more like it once they go on a second
/// thread a block ahead of `each`.
fn each_block_ahead(
    input: &mut (impl Read + Send),
    most: u64,
    block: Block,
    stop: &Stop,
    each: &mut dyn FnMut(&[u8]) -> io::Result<()>,
) -> Result<(), Fault> {
    if most == 0 {
        return Ok(());
    }
    if let Err(err) = stop.check_io() {
        return Err(Fault::Cache(err));
    }
    let (mut unread, mut left) = (most, most);
    let taken = crate::digest::taken_ahead(
        block,
        &mut |buffer| loop {
            let want = usize::try_from(unread).map_or(buffer.len(), |left| left.min(buffer.len()));
            if want == 0 {
                return Ok(0);
            }
            match input.read(&mut buffer[..want]) {
                Ok(read) => {
                    unread -= read as u64;
                    return Ok(read);
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        },
        &mut |block| {
            if let Err(err) = each(block) {
                return std::ops::ControlFlow::Break(err);
            }
            left -= block.len() as u64;
            match stop.check_io() {
                Err(err) if left > 0 => std::ops::ControlFlow::Break(err),
                _ => std::ops::ControlFlow::Continue(()),
            }
        },
    );
    match taken {
        Ok(None) => Ok(()),
        Ok(Some(err)) => Err(Fault::Cache(err)),
        Err(err) => Err(Fault::Source(err)),
    }
}

/// how far apart a sealed object's modification and birth times may lie: FAT and exFAT round a
/// modification time up to two seconds.
const SEALED_WITHIN: Duration = Duration::from_secs(2);

/// how far past its start a seal dates an object, the least step a time takes.
const PAST_BIRTH: Duration = Duration::from_nanos(1);

/// dates a sealed object by its birth. its modification time becomes a step past the time the file
/// was made, or past `begun`, its [`begun`] time, since an nfs 4.2 server keeps only times newer
/// than those at a write delegation's start. a filesystem that keeps no birth time leaves it
/// undated. windows keeps no ctime for gc to age an object by, so there the birth moves up to the
/// seal instead. that is because a download a later run finished was born with its first run,
/// maybe days ago.
pub(super) fn date_by_birth(file: &File, begun: Option<SystemTime>) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTimesExt;
        let _ = begun;
        let now = SystemTime::now();
        file.set_times(
            FileTimes::new()
                .set_created(now)
                .set_modified(now + PAST_BIRTH),
        )
    }
    #[cfg(not(windows))]
    {
        let found = file.metadata()?;
        let born = found.created().ok();
        #[cfg(target_os = "linux")]
        let born = born.or_else(|| statx_birth(file, "", rustix::fs::AtFlags::EMPTY_PATH));
        match born {
            Some(born) => {
                let start = begun.map_or(born, |begun| begun.max(born));
                file.set_times(FileTimes::new().set_modified(start + PAST_BIRTH))
            }
            None => Ok(()),
        }
    }
}

/// when `file`, newly made, last had its times or details set. on nfs 4.2 a write delegation
/// the making began starts there.
pub(super) fn begun(file: &File) -> Option<SystemTime> {
    changed(&file.metadata().ok()?)
}

/// when a file's details last changed, as `metadata` tells: its ctime on unix. windows keeps no
/// such time that std reads.
pub(super) fn changed(metadata: &Metadata) -> Option<SystemTime> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let since = Duration::new(
            u64::try_from(metadata.ctime()).ok()?,
            u32::try_from(metadata.ctime_nsec()).ok()?,
        );
        UNIX_EPOCH.checked_add(since)
    }
    #[cfg(windows)]
    {
        let _ = metadata;
        None
    }
}

/// whether the object at `path` may have been written since sealing: its modification time moved
/// past its birth, as any write moves it. a time moved back, or no birth time, says no.
pub(crate) fn rewritten(path: &Path, metadata: &Metadata) -> bool {
    let (Some(born), Ok(modified)) = (birth(path, metadata), metadata.modified()) else {
        return false;
    };
    modified
        .duration_since(born)
        .is_ok_and(|later| later > SEALED_WITHIN)
}

/// dates `file`, an object a hash has vouched for, by its birth again, so the next use need not
/// hash it, unless it changed since `seen` or has another name: a placed hardlink's time is the
/// project's file's, which moving would make look edited.
pub(super) fn redate(file: &File, seen: &Metadata) {
    let unchanged = file
        .metadata()
        .is_ok_and(|now| now.len() == seen.len() && now.modified().ok() == seen.modified().ok());
    if unchanged
        && alone(file)
        && let Err(err) = date_by_birth(file, None)
    {
        tracing::debug!(%err, "could not date an object by its birth");
    }
}

/// whether `file` has no name but its own.
fn alone(file: &File) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        file.metadata().is_ok_and(|found| found.nlink() == 1)
    }
    #[cfg(windows)]
    {
        winapi_util::file::information(file).is_ok_and(|found| found.number_of_links() == 1)
    }
}

/// when the file at `path`, which `metadata` describes, was made. std reads it everywhere but on
/// linux with musl, where statx does. none where the filesystem keeps no birth time.
pub(crate) fn birth(path: &Path, metadata: &Metadata) -> Option<SystemTime> {
    let born = metadata.created().ok();
    #[cfg(target_os = "linux")]
    let born =
        born.or_else(|| statx_birth(rustix::fs::CWD, path, rustix::fs::AtFlags::SYMLINK_NOFOLLOW));
    #[cfg(not(target_os = "linux"))]
    let _ = path;
    born
}

/// the birth time statx reads for `path` under `folder`, when the filesystem keeps one.
#[cfg(target_os = "linux")]
fn statx_birth<P: rustix::path::Arg>(
    folder: impl rustix::fd::AsFd,
    path: P,
    flags: rustix::fs::AtFlags,
) -> Option<SystemTime> {
    use rustix::fs::{StatxFlags, statx};
    let found = statx(folder, path, flags, StatxFlags::BTIME).ok()?;
    if found.stx_mask & StatxFlags::BTIME.bits() == 0 {
        return None;
    }
    let since = Duration::new(
        u64::try_from(found.stx_btime.tv_sec).ok()?,
        found.stx_btime.tv_nsec,
    );
    UNIX_EPOCH.checked_add(since)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::tests::{cache, fat};
    use super::*;

    /// an object whose bytes took long to arrive, as a large download's do, is dated by its birth
    /// once sealed, so only a later write moves its time away from it.
    #[test]
    fn sealing_dates_an_object_by_its_birth() {
        let (_dir, cache) = cache();
        let mut object = cache.new_object().unwrap();
        object.write_all(b"slow bytes").unwrap();
        let Some(born) = birth(&object.temp.path, &object.file.metadata().unwrap()) else {
            return crate::test_skips::skip("birth-time", "this disk keeps no birth time");
        };
        object
            .file
            .set_modified(born + std::time::Duration::from_secs(3600))
            .unwrap();
        let stored = object.seal(true).unwrap().publish(&cache).unwrap();
        let path = cache.object_path(&stored.digest);
        assert!(!rewritten(&path, &fs::metadata(&path).unwrap()));
    }

    /// an nfs 4.2 server keeps a time its client sets under a write delegation only if it is newer
    /// than the file's birth.
    #[test]
    fn sealing_dates_an_object_just_past_its_birth() {
        let (_dir, cache) = cache();
        let mut object = cache.new_object().unwrap();
        object.write_all(b"bytes").unwrap();
        let Some(born) = birth(&object.temp.path, &object.file.metadata().unwrap()) else {
            return crate::test_skips::skip("birth-time", "this disk keeps no birth time");
        };
        let stored = object.seal(true).unwrap().publish(&cache).unwrap();
        let path = cache.object_path(&stored.digest);
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        // ntfs keeps a time to 100 nanoseconds and fat to far coarser, and both drop the nanosecond
        let fine = born.duration_since(UNIX_EPOCH).unwrap().subsec_nanos() % 100 != 0;
        if fine {
            assert!(modified > born, "{modified:?} is not past {born:?}");
        }
        assert!(!rewritten(&path, &fs::metadata(&path).unwrap()));
    }

    /// windows keeps no ctime for gc to age an object by, so a seal moves the birth of one born
    /// days before, as a download a later run finished was, up to the seal. gc then gives it a
    /// day.
    #[cfg(windows)]
    #[test]
    fn an_object_born_days_ago_still_gets_a_day_on_windows() {
        use std::os::windows::fs::FileTimesExt;
        let (_dir, cache) = cache();
        let mut object = cache.new_object().unwrap();
        object.write_all(b"resumed").unwrap();
        let first_run = SystemTime::now() - super::super::GRACE * 2;
        object
            .file
            .set_times(FileTimes::new().set_created(first_run))
            .unwrap();
        let stored = object.seal(true).unwrap().publish(&cache).unwrap();
        let path = cache.object_path(&stored.digest);
        let freed = cache.sweep(&super::super::Needed::default(), SystemTime::now());
        assert_eq!(freed.removed_objects, 0);
        assert!(path.exists());
        assert!(!rewritten(&path, &fs::metadata(&path).unwrap()));
    }

    #[test]
    fn objects_never_published_leave_nothing_on_fat() {
        let (_dir, cache) = fat();
        let mut written = cache.new_object().unwrap();
        written.write_all(b"abc").unwrap();
        let mut sealed = cache.new_object().unwrap();
        sealed.write_all(b"def").unwrap();
        let sealed = sealed.seal(true).unwrap();
        drop((written, sealed));
        assert_eq!(fs::read_dir(cache.root().join("tmp")).unwrap().count(), 0);
    }

    /// a file holding `bytes`, as a mirror keeps one.
    fn kept(folder: &Path, bytes: &[u8]) -> PathBuf {
        let path = folder.join("kept");
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn copy_in_keeps_the_pinned_bytes_and_leaves_their_file_alone() {
        let (dir, cache) = cache();
        let source = kept(dir.path(), b"pinned bytes");
        let pin = crate::digest::sha256(b"pinned bytes");
        let copied = cache.copy_in(&source, &pin, 12, true, &Stop::default());
        let Ok(Copied::Sealed(sealed)) = copied else {
            panic!("the pinned bytes were not copied");
        };
        assert_eq!(sealed.publish(&cache).unwrap().digest, pin);
        let object = cache.find(&pin, Some(12)).unwrap();
        assert_eq!(fs::read(object).unwrap(), b"pinned bytes");
        assert_eq!(fs::read(&source).unwrap(), b"pinned bytes");
    }

    #[test]
    fn copy_in_publishes_nothing_when_bytes_differ() {
        let (dir, cache) = cache();
        let source = kept(dir.path(), b"other bytes!");
        let pin = crate::digest::sha256(b"pinned bytes");
        let copied = cache.copy_in(&source, &pin, 12, true, &Stop::default());
        assert!(matches!(copied, Ok(Copied::OtherBytes)));
        assert!(cache.find(&pin, None).is_none());
        assert!(
            cache
                .find(&crate::digest::sha256(b"other bytes!"), None)
                .is_none()
        );
        assert_eq!(fs::read_dir(cache.root().join("tmp")).unwrap().count(), 0);
    }

    /// a file of another size is never opened, so one nobody may read gives the same answer
    /// whether fetchloom runs as root or not.
    #[cfg(unix)]
    #[test]
    fn copy_in_never_opens_a_file_of_another_size() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, cache) = cache();
        let source = kept(dir.path(), b"longer than the pin");
        fs::set_permissions(&source, fs::Permissions::from_mode(0o000)).unwrap();
        let pin = crate::digest::sha256(b"pinned");
        let copied = cache.copy_in(&source, &pin, 6, true, &Stop::default());
        fs::set_permissions(&source, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(copied, Ok(Copied::OtherSize)));
    }

    /// a file that grows while it is read is read one byte past its pin and no further.
    #[test]
    fn copy_in_stops_one_byte_past_the_pin() {
        struct Counted<'a>(&'a [u8], usize);
        impl io::Read for Counted<'_> {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                let read = io::Read::read(&mut self.0, buffer)?;
                self.1 += read;
                Ok(read)
            }
        }
        let (_dir, cache) = cache();
        let mut object = cache.new_object().unwrap();
        let mut input = Counted(&[7; 100], 0);
        assert!(object.copy_from(&mut input, 11, &Stop::default()).is_ok());
        assert_eq!((object.written, input.1), (11, 11));
    }

    #[cfg(unix)]
    #[test]
    fn copy_in_refuses_a_link_in_place_of_an_object() {
        let (dir, cache) = cache();
        let target = kept(dir.path(), b"pinned bytes");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let pin = crate::digest::sha256(b"pinned bytes");
        let copied = cache.copy_in(&link, &pin, 12, true, &Stop::default());
        assert!(matches!(copied, Ok(Copied::NotPlain)));
        assert!(cache.find(&pin, None).is_none());
    }

    /// the cache's copy is a file of its own, so a later edit of the mirror's cannot reach it.
    #[cfg(unix)]
    #[test]
    fn a_copied_object_shares_no_inode_with_the_mirror() {
        use std::os::unix::fs::MetadataExt;
        let (dir, cache) = cache();
        let source = kept(dir.path(), b"pinned bytes");
        let pin = crate::digest::sha256(b"pinned bytes");
        let Ok(Copied::Sealed(sealed)) = cache.copy_in(&source, &pin, 12, true, &Stop::default())
        else {
            panic!("the pinned bytes were not copied");
        };
        sealed.publish(&cache).unwrap();
        let object = fs::metadata(cache.object_path(&pin)).unwrap();
        let mirror = fs::metadata(&source).unwrap();
        assert_ne!((object.dev(), object.ino()), (mirror.dev(), mirror.ino()));
        assert_eq!(mirror.nlink(), 1);
    }

    #[test]
    fn a_stopped_copy_leaves_nothing() {
        let (dir, cache) = cache();
        let source = kept(dir.path(), b"pinned bytes");
        let pin = crate::digest::sha256(b"pinned bytes");
        let stop = Stop::default();
        stop.ask();
        let copied = cache.copy_in(&source, &pin, 12, true, &stop);
        assert!(copied.is_err_and(|err| err.kind() == io::ErrorKind::Interrupted));
        assert!(cache.find(&pin, None).is_none());
        assert_eq!(fs::read_dir(cache.root().join("tmp")).unwrap().count(), 0);
    }

    /// a file that grows or shrinks while it is read is not read whole, so no digest stands for it:
    /// what was read is not the `size` bytes it held when opened. one longer than a block is cut
    /// after its first, since a shorter one is read in one go.
    #[test]
    fn a_file_that_changes_size_while_read_is_not_read_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("changing");
        let stop = Stop::default();
        // whether a file of `size` bytes, which `change` changes after its first block, is read whole
        let read_changing = |size: u64, change: &dyn Fn(&Path)| {
            fs::write(&path, vec![7; usize::try_from(size).unwrap()]).unwrap();
            let mut first = true;
            read_whole(&path, size, &stop, |_| {
                if std::mem::take(&mut first) {
                    change(&path);
                }
            })
            .unwrap()
        };
        let grown = read_changing(10, &|path| {
            let mut file = OpenOptions::new().append(true).open(path).unwrap();
            file.write_all(b"more").unwrap();
        });
        assert!(!grown, "a file that grew while read was read whole");
        let shrunk = read_changing(crate::digest::BLOCK as u64 + 10, &|path| {
            let file = OpenOptions::new().write(true).open(path).unwrap();
            file.set_len(0).unwrap();
        });
        assert!(!shrunk, "a file that shrank while read was read whole");
    }

    /// reading ahead on a second thread hands `each` the same bytes that reading in turn hands it,
    /// through smaller blocks, and ends the same way. it ends at `most` bytes, at the end of the
    /// input, when `each` fails, or when a stop is asked while a block was taken, unless no byte
    /// is left. the stop and the failure take effect once a given count of bytes is taken, whatever
    /// the block size.
    #[test]
    fn each_block_ahead_takes_the_bytes_each_block_takes() {
        let _alone = crate::digest::AloneInTests::set(true);
        let block = crate::digest::BLOCK;
        let bytes: Vec<u8> = (0..=250).cycle().take(3 * block + 5).collect();
        // the bytes `each` was handed, and how it ended: the fault's side and kind
        let run = |ahead: bool, most: u64, stop_from: Option<usize>, fail_from: Option<usize>| {
            let stop = Stop::default();
            let mut taken = Vec::new();
            let mut each = |block: &[u8]| {
                taken.extend_from_slice(block);
                if stop_from.is_some_and(|from| taken.len() >= from) {
                    stop.ask();
                }
                match fail_from {
                    Some(from) if taken.len() >= from => Err(io::Error::other("disk full")),
                    _ => Ok(()),
                }
            };
            let mut input = &bytes[..];
            let ended = if ahead {
                each_block_ahead(&mut input, most, Block::sized(most), &stop, &mut each)
            } else {
                each_block(&mut input, most, Block::sized(most), &stop, each)
            };
            let ended = match ended {
                Ok(()) => "whole".to_owned(),
                Err(Fault::Source(err)) => format!("source {:?}", err.kind()),
                Err(Fault::Cache(err)) => format!("cache {:?} {err}", err.kind()),
            };
            (taken, ended)
        };
        let total = bytes.len() as u64;
        let from = 300 << 10;
        for most in [
            0,
            1,
            block as u64 - 1,
            block as u64,
            block as u64 + 1,
            total,
            total + 1,
        ] {
            let all = usize::try_from(most).unwrap().min(bytes.len());
            let whole = run(false, most, None, None);
            assert_eq!(whole, (bytes[..all].to_vec(), "whole".to_owned()), "{most}");
            assert_eq!(run(true, most, None, None), whole, "{most}");
            for ahead in [false, true] {
                let (taken, ended) = run(ahead, most, None, Some(from));
                let failed = all >= from;
                assert_eq!(
                    ended == "cache Other disk full",
                    failed,
                    "{most} {ahead} {ended}"
                );
                assert_eq!(taken.len() >= from, failed, "{most} {ahead}");
                let (taken, ended) = run(ahead, most, Some(from), None);
                let stopped = ended == "cache Interrupted stopped at your request";
                assert_eq!(stopped, taken.len() < all, "{most} {ahead} {ended}");
                assert!(stopped || ended == "whole", "{most} {ahead} {ended}");
                assert!(!stopped || taken.len() >= from, "{most} {ahead}");
            }
        }
    }

    /// a file that changes while it is read. it holds `bytes` until the change comes, either when
    /// a read starting at or past a position finds the file grown or cut, or after the read that
    /// finds the end leaves it grown or cut.
    struct Changing {
        bytes: Vec<u8>,
        position: usize,
        when: When,
        change: Change,
    }

    #[derive(Clone, Copy, Debug)]
    enum When {
        Never,
        ReadAt(usize),
        AfterEnd,
    }

    #[derive(Clone, Copy, Debug)]
    enum Change {
        Grow,
        Cut(usize),
    }

    impl Changing {
        fn apply(&mut self) {
            match self.change {
                Change::Grow => self.bytes.extend_from_slice(b"more"),
                Change::Cut(len) => self.bytes.truncate(len),
            }
            self.when = When::Never;
        }
    }

    impl Read for Changing {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if matches!(self.when, When::ReadAt(at) if self.position >= at) {
                self.apply();
            }
            let size = buffer
                .len()
                .min(self.bytes.len().saturating_sub(self.position));
            if size > 0 {
                buffer[..size].copy_from_slice(&self.bytes[self.position..self.position + size]);
                self.position += size;
            }
            if size == 0 && matches!(self.when, When::AfterEnd) {
                self.apply();
            }
            Ok(size)
        }
    }

    /// whether a file is read whole is the same with or without reading ahead. a file that grows
    /// before the read that would find its end, or is cut short before its last bytes, is not read
    /// whole. a file cut exactly at its end, or changed after its end was read, is read whole
    /// either way. the change is tied to where the reads are in the file, not to a time.
    #[test]
    fn a_file_changed_near_its_end_is_read_whole_alike_either_way() {
        let _alone = crate::digest::AloneInTests::set(true);
        let size = 2 * crate::digest::BLOCK + 10;
        let bytes = vec![7; size];
        let stop = Stop::default();
        for (when, change, whole) in [
            (When::Never, Change::Grow, true),
            (When::ReadAt(size), Change::Grow, false),
            (When::AfterEnd, Change::Grow, true),
            (When::ReadAt(size), Change::Cut(0), true),
            (When::ReadAt(size / 2), Change::Cut(size / 2), false),
            (When::ReadAt(1), Change::Grow, false),
        ] {
            for ahead in [false, true] {
                let file = Changing {
                    bytes: bytes.clone(),
                    position: 0,
                    when,
                    change,
                };
                let read = read_whole_from(file, size as u64, &stop, |_| {}, ahead).unwrap();
                assert_eq!(read, whole, "{when:?} {change:?} ahead {ahead}");
            }
        }
    }
}
