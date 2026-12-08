//! unfinished downloads: the bytes so far, a record of them, and a lock keeping each to one
//! process. none is ever opened through a link, which anyone who can write the cache could plant.

mod hashing;

use std::fs::{File, Metadata, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use serde::{Deserialize, Serialize};

use super::deferred::Finished;
use super::folder::Folder;
use super::{Cache, NewObject, Stored, Validators};
use crate::digest::{self, Hasher, Sha256};
use crate::error::{Error, Kind};
use crate::volume::is_plain;
#[cfg(test)]
use crate::volume::open_unfollowed;

pub(crate) use hashing::Hashing;

use hashing::HashPipe;

/// how often a download records its progress, so a killed run loses about this much of it.
pub(crate) const SAVE_EVERY: Duration = Duration::from_secs(1);
/// how much a download writes before it asks the disk to start writing it while it arrives, and how
/// much more between those asks. a small download leaves that to the system, and one that arrives
/// quickly has at most this much not yet asked for when the flush before it is published starts.
const WRITEBACK_STEP: u64 = 8 << 20;
/// the longest [`WRITEBACK_STEP`] bytes may take to arrive and still have the disk start on them.
/// pages older than the kernel's flush age (30 s by default) are written back without advice, and
/// the advice would drop those already written from memory.
const WRITEBACK_SLOWEST: Duration = Duration::from_secs(10);
const BUFFER: usize = 1024 * 1024;
/// the largest download hashed without a thread of its own.
const SMALL: u64 = 1024 * 1024;
/// what a download a full disk stopped gives back of its last bytes, so the record of the rest
/// finds a block.
const RECORD_ROOM: u64 = 1024 * 1024;

pub(crate) enum Claim {
    Owned(Partial),
    /// another process is downloading the same URL right now.
    Busy,
}

/// an unfinished download of one URL, or of one pinned file from any link. this process owns it
/// until every clone is dropped.
#[derive(Clone)]
pub(crate) struct Partial {
    cache: Cache,
    // a box, so the flag below leaves a claim no larger than one of a link alone
    url: Box<str>,
    /// whether the download is keyed by the pinned SHA-256, so bytes another link of the same file
    /// left, as a mirror's or a dead link's, are continued, their hash checked once all are in.
    pinned: bool,
    /// the folder `bytes` and `record` are in, held as it was claimed: every file of the download
    /// is made, read and removed through it, so a link put at its name never takes one elsewhere.
    folder: Arc<Folder>,
    bytes: PathBuf,
    // a box too, so the claim stays as small where a path takes more room, as on windows
    record: Box<Path>,
    lock: Option<Arc<Claimed>>,
}

/// the locked file keeping a download to one process. the last clone removes it, still locked,
/// when nothing is left to resume; a run that opened it before then notices in [`lock_named`].
#[derive(Debug)]
pub(super) struct Claimed {
    file: File,
    folder: Arc<Folder>,
    /// the names of the lock, the bytes and their record in `folder`.
    names: [String; 3],
}

impl Drop for Claimed {
    fn drop(&mut self) {
        let [lock, bytes, record] = &self.names;
        // a name that moved on to another run's file stays with that run
        if self.folder.lacks(bytes)
            && self.folder.lacks(record)
            && self.folder.names(lock, &self.file).unwrap_or(false)
            && let Err(err) = self.folder.remove(lock)
        {
            tracing::debug!(%err, "could not remove the lock file of a finished download");
        }
    }
}

/// the most of a download's [`Record`] a read takes, many times what one holds: one a co-user of a
/// shared cache made larger is no record.
const RECORD_MOST: u64 = 1 << 20;

#[derive(Debug, Serialize, Deserialize)]
struct Record {
    // written as its hash, so no credential in the link reaches the disk; deferred publication
    // still needs the link itself in memory
    #[serde(serialize_with = "super::serialize_url")]
    url: String,
    received: u64,
    /// the SHA-256 of the first `received` bytes, which a resume checks before it trusts them.
    sha256: Sha256,
    #[serde(deserialize_with = "Option::deserialize")]
    length: Option<u64>,
    validators: Validators,
    /// what the streams of a split download finished past the prefix.
    ranges: Vec<Range>,
    /// the file name the server gave the bytes, which an answer that brings none of them, as a
    /// 416 past them, does not give again. records from before it was kept have none.
    #[serde(default)]
    name: Option<String>,
    /// whether a credential of this machine went with an answer that brought some of the bytes,
    /// so the object they make is marked as one a key came with, whichever link finishes it.
    /// records from before it was kept have none.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    keyed: bool,
}

/// bytes written past the prefix, from `start` up to `end`, and their SHA-256, which a resume
/// checks before it keeps them.
#[derive(Debug, Serialize, Deserialize)]
struct Range {
    start: u64,
    end: u64,
    sha256: Sha256,
}

impl Record {
    /// whether the record names every byte of a part `size` long and no gap: the last record of
    /// a download whose bytes all arrived, of the length its server stated if it stated one.
    fn names_all(&self, size: u64) -> bool {
        self.received == size
            && self.ranges.is_empty()
            && self.length.is_none_or(|length| length == size)
    }
}

/// a run of bytes one stream wrote past the prefix, hashed on its own for the checkpoint.
struct Run {
    start: u64,
    end: u64,
    hasher: Hasher,
}

impl Cache {
    /// claims the unfinished download of `url` for this process, unless another process has it.
    pub(crate) fn claim(&self, url: &str) -> io::Result<Claim> {
        self.claim_pinned(url, None)
    }

    /// [`Cache::claim`], keyed by `pinned`, the SHA-256 the bytes must hash to, when there is one,
    /// so any link to the same file goes on from the bytes another link left.
    pub(crate) fn claim_pinned(&self, url: &str, pinned: Option<&Sha256>) -> io::Result<Claim> {
        let key = partial_key(url, pinned);
        let partial = self.partial_folder(&key);
        let below = partial.strip_prefix(&self.root).unwrap_or(&partial);
        // a folder that cannot be made is refused by the one it would be made in
        let shard = Folder::open(&self.root, below, self.sharing)
            .map_err(|err| self.explained(partial.parent().unwrap_or(&self.root), err))?;
        let shard = Arc::new(shard);
        // the lock gets its own file because windows locks are mandatory: a locked download
        // could not be read through the object it turns into
        let lock_name = format!("{key}.lock");
        let made = shard.lacks(&lock_name);
        let opened = open_claim(&shard, &lock_name).map_err(|err| self.explained(&partial, err))?;
        let taken = lock_named(
            opened,
            |file| shard.names(&lock_name, file),
            || open_claim(&shard, &lock_name),
        );
        #[cfg(test)]
        let taken = taken.and_then(|lock| {
            if self.locks {
                Ok(lock)
            } else {
                Err(TryLockError::Error(io::ErrorKind::Unsupported.into()))
            }
        });
        let (folder, stem, lock) = match taken {
            Ok(lock) => (shard, key, Some(lock)),
            Err(TryLockError::WouldBlock) => return Ok(Claim::Busy),
            // without locks, a private file keeps processes apart, at the cost of resuming
            Err(TryLockError::Error(_)) => {
                // a lock file this claim made locks nothing on this disk, and nothing removes it
                if made {
                    let _ = shard.remove(&lock_name);
                }
                let tmp = Folder::open(&self.root, Path::new("tmp"), self.sharing)
                    .map_err(|err| self.explained(&self.root, err))?;
                let stem = format!("{key}.{:016x}", fastrand::u64(..));
                (Arc::new(tmp), stem, None)
            }
        };
        let names = [lock_name, format!("{stem}.part"), format!("{stem}.json")];
        let bytes = folder.join(&names[1]);
        let record = folder.join(&names[2]).into_boxed_path();
        let lock = lock.map(|file| {
            Arc::new(Claimed {
                file,
                folder: Arc::clone(&folder),
                names,
            })
        });
        Ok(Claim::Owned(Partial {
            cache: self.clone(),
            url: url.into(),
            pinned: pinned.is_some(),
            folder,
            bytes,
            record,
            lock,
        }))
    }
}

/// the name an unfinished download's files take: of the pinned SHA-256 when there is one, so
/// every link to the file shares them, else of the URL.
pub(crate) fn partial_key(url: &str, pinned: Option<&Sha256>) -> String {
    match pinned {
        Some(digest) => digest::sha256(format!("sha256:{}", digest.hex()).as_bytes()).hex(),
        None => digest::sha256(url.as_bytes()).hex(),
    }
}

/// locks the claim file `opened` from `path`, opening `path` again until the file locked is the
/// one it names: gc removes lock files nobody holds, and a lock on a file with no name keeps
/// nobody out. an error that keeps the lock from being checked counts as having no locks.
#[cfg(test)]
pub(super) fn take_lock(path: &Path, opened: File) -> Result<File, TryLockError> {
    let retries = if cfg!(windows) { 50 } else { 0 };
    lock_named(
        opened,
        |file| names(path, file),
        || {
            retry_denied(retries, Duration::from_millis(10), || {
                open_unfollowed(path, true)
            })
        },
    )
}

/// locks the claim file `opened`, opening it again until the file locked is the one it names,
/// with `names` saying whether the claim file still has its name and `reopen` opening it again.
fn lock_named(
    mut opened: File,
    names: impl Fn(&File) -> io::Result<bool>,
    reopen: impl Fn() -> io::Result<File>,
) -> Result<File, TryLockError> {
    loop {
        opened.try_lock()?;
        if names(&opened).map_err(TryLockError::Error)? {
            return Ok(opened);
        }
        opened = reopen().map_err(TryLockError::Error)?;
    }
}

/// opens the claim file `name` in `folder`, creating it. windows denies opening a removed file
/// until its last handle closes, keeping its name meanwhile, so there a refusal is retried for half
/// a second.
fn open_claim(folder: &Folder, name: &str) -> io::Result<File> {
    let retries = if cfg!(windows) { 50 } else { 0 };
    retry_denied(retries, Duration::from_millis(10), || {
        folder.open_or_make(name)
    })
}

/// `open`, tried up to `retries` more times, `pause` apart, while it is refused as denied. a
/// refusal that outlasts them is a real one and comes back as it was.
fn retry_denied(
    retries: u32,
    pause: Duration,
    mut open: impl FnMut() -> io::Result<File>,
) -> io::Result<File> {
    let mut refusals = 0;
    loop {
        match open() {
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied && refusals < retries => {
                refusals += 1;
                std::thread::sleep(pause);
            }
            opened => return opened,
        }
    }
}

/// the lock file `opened` from `path`, locked, when no download holds it and `path` still names
/// it, rather than a new file another run made: one gc may remove with what it guarded.
pub(super) fn unheld(path: &Path, opened: File) -> Option<File> {
    opened.try_lock().ok()?;
    names(path, &opened).ok()?.then_some(opened)
}

/// whether `path` still names the file `file` has open.
pub(crate) fn names(path: &Path, file: &File) -> io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let held = file.metadata()?;
        match std::fs::symlink_metadata(path) {
            Ok(named) => Ok(named.dev() == held.dev() && named.ino() == held.ino()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(err),
        }
    }
    #[cfg(windows)]
    {
        let held = winapi_util::file::information(file)?;
        let named = match crate::volume::read_unfollowed(path) {
            Ok(named) => winapi_util::file::information(&named)?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err),
        };
        Ok(held.volume_serial_number() == named.volume_serial_number()
            && held.file_index() == named.file_index())
    }
}

impl Partial {
    /// whether this is the claim of the download of `url` alone, as [`Cache::claim`] makes it.
    pub(crate) fn is_claimed_by_url(&self, url: &str) -> bool {
        !self.pinned && &*self.url == url
    }

    /// whether the download is claimed without a lock, on a disk that cannot lock files: its bytes
    /// are then in a file of its own in `tmp/`, which no later run can find.
    pub(crate) fn lockless(&self) -> bool {
        self.lock.is_none()
    }

    /// how many bytes an earlier run kept from the first on, and how the server identified them
    /// then. a split download may have kept ranges past them with none at the start.
    pub(crate) fn resumable(&self) -> Option<(u64, Validators)> {
        let record = self.kept()?;
        Some((record.received, record.validators))
    }

    /// the length the server stated for the file when the bytes an earlier run kept came, when
    /// it stated one and a run may go on from them: all of it once they are that many.
    pub(crate) fn length(&self) -> Option<u64> {
        self.kept()?.length
    }

    /// the file name the server gave the bytes an earlier run kept, when it gave one.
    pub(crate) fn named(&self) -> Option<String> {
        self.kept()?.name
    }

    /// the bytes an earlier run kept past the prefix [`Partial::resumable`] counts, in the ranges
    /// a split download finished there that the part still reaches. a resume checks each one
    /// again before it keeps it.
    pub(crate) fn kept_past(&self) -> u64 {
        self.ranges_past()
            .iter()
            .map(|(start, end)| end - start)
            .sum()
    }

    /// where the first of those ranges starts, which a request for the bytes before it ends at.
    pub(crate) fn next_kept(&self) -> Option<u64> {
        self.ranges_past().first().map(|(start, _)| *start)
    }

    /// the ranges past the prefix an earlier run recorded that the part still reaches, in order,
    /// as [`PartialWriter::keep`] takes them.
    fn ranges_past(&self) -> Vec<(u64, u64)> {
        let Some(record) = self.kept() else {
            return Vec::new();
        };
        let held = self
            .folder
            .read_file(name_of(&self.bytes))
            .and_then(|file| file.metadata())
            .map_or(0, |metadata| metadata.len());
        let mut at = record.received;
        let mut past = Vec::new();
        for range in &record.ranges {
            let fits = range.start > record.received
                && range.start >= at
                && range.end > range.start
                && range.end <= held
                && record.length.is_none_or(|length| range.end <= length);
            if fits {
                past.push((range.start, range.end));
                at = range.end;
            }
        }
        past
    }

    /// the record of the bytes an earlier run kept, when a run may go on from them: a part it
    /// may write on, or one sealed to publish that holds every byte the record names.
    fn kept(&self) -> Option<Record> {
        let record = self.recorded()?;
        let kept = self
            .folder
            .read_file(name_of(&self.bytes))
            .and_then(|file| file.metadata())
            .ok()?;
        let any = record.received > 0 || !record.ranges.is_empty();
        let open = continuable(&kept) || (record.names_all(kept.len()) && self.sealed(&kept));
        (any && open && kept.len() >= record.received).then_some(record)
    }

    /// how many bytes a part holds that no record names, as a run killed before its first record,
    /// or once every byte of a small file was in, leaves: a part it may write on, or one sealed to
    /// publish. only a hash the source states can prove them, once the file is in.
    pub(crate) fn unrecorded(&self) -> Option<u64> {
        if self.recorded().is_some() {
            return None;
        }
        let kept = self
            .folder
            .read_file(name_of(&self.bytes))
            .and_then(|file| file.metadata())
            .ok()?;
        let open = continuable(&kept) || self.sealed(&kept);
        (open && kept.len() > 0).then_some(kept.len())
    }

    /// whether `metadata` is of a part a run sealed to publish and never published: read-only,
    /// and otherwise one it could write on, with no other name, so no object's.
    fn sealed(&self, metadata: &Metadata) -> bool {
        metadata.permissions().readonly()
            && alone(metadata)
            && !(cfg!(windows) && crate::place::has_other_names(&self.bytes))
    }

    /// makes such a sealed part writable again when it holds the `offset` bytes its record names.
    /// with `unrecorded` it does so for the `offset` bytes of a part no record names, which a hash
    /// then checks, so it is published as any finished download is.
    fn unseal(&self, offset: u64, unrecorded: bool) {
        let Ok(file) = self.folder.read_file(name_of(&self.bytes)) else {
            return;
        };
        let Ok(metadata) = file.metadata() else {
            return;
        };
        let named = match self.recorded() {
            Some(record) => record.names_all(offset),
            None => unrecorded,
        };
        if !named || metadata.len() != offset || !self.sealed(&metadata) {
            return;
        }
        #[cfg(unix)]
        let unsealed = {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = metadata.permissions();
            permissions.set_mode(permissions.mode() | 0o200);
            file.set_permissions(permissions)
        };
        // windows changes attributes only through a handle that may write them, which checks the
        // file it changes again itself
        #[cfg(windows)]
        let unsealed = {
            drop(file);
            crate::volume::unseal_alone(&self.bytes, offset).map(drop)
        };
        if let Err(err) = unsealed {
            tracing::debug!(%err, "could not open a sealed download to publish it");
        }
    }

    /// writes from byte `offset` on, after hashing the bytes before it again, which fail with
    /// [`io::ErrorKind::InvalidData`] when they no longer hash as recorded or may not be continued.
    /// `unrecorded` takes the bytes of a part no record names at all as they are, for a download
    /// whose stated hash checks them once the file is in. bytes past `offset` are cut unless
    /// `keep` keeps a split download's ranges that still hash as recorded. `md5` also computes
    /// the MD5, to check one a source stated. a download too small for a hash worker of its own
    /// hashes inline; a larger one hashes as `hashing` says.
    pub(crate) fn writer_with(
        &self,
        offset: u64,
        length: Option<u64>,
        validators: Validators,
        md5: bool,
        (keep, unrecorded): (bool, bool),
        hashing: &Hashing,
    ) -> io::Result<PartialWriter> {
        let lean = offset == 0 && !keep && length.is_some_and(|length| length <= SMALL);
        let (file, begun) = self
            .open(offset, keep, lean, unrecorded)
            .map_err(|err| self.cache.explained(&self.folder.path(), err))?;
        let file = Arc::new(file);
        let mut hasher = if md5 {
            Hasher::with_md5()
        } else {
            Hasher::default()
        };
        if offset > 0 {
            hash_range(&file, &mut hasher, 0, offset).map_err(|err| {
                if err.kind() == io::ErrorKind::UnexpectedEof {
                    io::Error::new(io::ErrorKind::InvalidData, err)
                } else {
                    err
                }
            })?;
        }
        let sha256 = hasher.sha256_so_far();
        let record = if lean { None } else { self.recorded() };
        let vouched = unrecorded && record.is_none();
        let recorded = record.filter(|record| record.received == offset);
        if offset > 0 && !vouched && recorded.as_ref().map(|record| record.sha256) != Some(sha256) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the bytes kept from an earlier download are not the ones it recorded",
            ));
        }
        // a small download hashes faster than a thread starts, so it hashes on the writer's own
        let small = length.is_some_and(|length| length <= SMALL);
        let hasher = if small {
            HashPipe::inline(hasher, Arc::clone(&file), offset)
        } else {
            HashPipe::new(hasher, Arc::clone(&file), offset, hashing)?
        };
        let mut writer = PartialWriter {
            cache: self.cache.clone(),
            file,
            hasher,
            _lock: self.lock.clone(),
            prefix: offset,
            pending: Vec::with_capacity(BUFFER),
            lean,
            begun,
            runs: Vec::new(),
            read_back: 0,
            writeback: cfg!(target_os = "linux").then(Writeback::download),
            saved: Instant::now(),
            named: recorded.is_some(),
            folder: Arc::clone(&self.folder),
            bytes: self.bytes.clone(),
            record_path: self.record.to_path_buf(),
            record: Record {
                url: self.url.to_string(),
                received: offset,
                sha256,
                length,
                validators,
                ranges: Vec::new(),
                name: recorded.as_ref().and_then(|record| record.name.clone()),
                keyed: recorded.as_ref().is_some_and(|record| record.keyed),
            },
            #[cfg(debug_assertions)]
            full_at: crate::machine::pretended("FETCHLOOM_TEST_FULL_AT"),
            unzip: None,
        };
        if keep && let Some(record) = recorded {
            writer.keep(record.ranges, length)?;
        }
        writer.record.sha256 = writer.hasher.sha256_so_far(writer.prefix)?;
        Ok(writer)
    }

    /// [`Partial::writer_with`] at the default [`Hashing`].
    #[cfg(test)]
    pub(crate) fn writer(
        &self,
        offset: u64,
        length: Option<u64>,
        validators: Validators,
        md5: bool,
        keep: bool,
    ) -> io::Result<PartialWriter> {
        self.writer_with(
            offset,
            length,
            validators,
            md5,
            (keep, false),
            &Hashing::default(),
        )
    }

    /// forgets the bytes so far, so the download starts again from the first byte.
    pub(crate) fn discard(&self) {
        self.cache.forget_deferred(&self.bytes);
        let _ = self.folder.remove(name_of(&self.bytes));
        let _ = self.folder.remove(name_of(&self.record));
    }

    /// forgets a download that kept no byte, as one refused at its question, since a later run
    /// could continue nothing. its lock goes once the claim ends.
    pub(crate) fn discard_unstarted(&self) {
        let kept = self
            .folder
            .read_file(name_of(&self.bytes))
            .and_then(|file| file.metadata());
        if !kept.is_ok_and(|kept| kept.len() > 0) {
            self.discard();
        }
    }

    /// the file for the bytes, cut to `offset` unless `keep`, with its [`super::object::begun`]
    /// time when this run made it. from the first byte, kept bytes it may not continue get a new
    /// file, as a read-only one may be a name of the object, which must never become writable;
    /// only a sealed part with no other name, holding the `offset` bytes its record names, is
    /// opened again.
    fn open(
        &self,
        offset: u64,
        keep: bool,
        lean: bool,
        unrecorded: bool,
    ) -> io::Result<(File, Option<SystemTime>)> {
        let name = name_of(&self.bytes);
        if lean && let Ok(file) = self.folder.create_new(name) {
            let begun = super::object::begun(&file);
            return Ok((file, begun));
        }
        if offset > 0 {
            self.unseal(offset, unrecorded);
        }
        // unix counts a second name in the metadata `continuable` reads; windows reports no link
        // count there, so it is asked for apart
        let kept = self.folder.open_file(name).ok().filter(|file| {
            file.metadata().is_ok_and(|metadata| continuable(&metadata))
                && !(cfg!(windows) && crate::place::has_other_names(&self.bytes))
        });
        let (file, begun) = match kept {
            Some(file) => (file, None),
            None if offset > 0 => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the bytes kept from an earlier download cannot be continued",
                ));
            }
            None => {
                let unlink = || self.folder.remove(name);
                if let Err(err) = self.cache.volume.remove_with(&self.bytes, &unlink)
                    && err.kind() != io::ErrorKind::NotFound
                {
                    return Err(err);
                }
                let file = self.folder.create_new(name)?;
                let begun = super::object::begun(&file);
                (file, begun)
            }
        };
        if !keep {
            file.set_len(offset)?;
        }
        Ok((file, begun))
    }

    fn recorded(&self) -> Option<Record> {
        let text = self.folder.read(name_of(&self.record), RECORD_MOST).ok()?;
        let mut record: Record = serde_json::from_slice(&text).ok()?;
        if !super::recorded_url_matches(&record.url, &self.url) {
            if !self.pinned {
                return None;
            }
            // another link's server named the version and the name, which this one never stated
            record.validators = Validators::default();
            record.name = None;
        }
        record.url = self.url.to_string();
        Some(record)
    }
}

/// the name of the file at `path` in its folder.
fn name_of(path: &Path) -> &str {
    path.file_name()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or_default()
}

/// whether this process may write on into the file `metadata` describes: a writable plain file,
/// on unix this user's own with no other name, so writing changes nothing outside the download.
fn continuable(metadata: &Metadata) -> bool {
    alone(metadata) && !metadata.permissions().readonly()
}

/// whether `metadata` describes a plain file, on unix this user's own with no other name.
fn alone(metadata: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.uid() != super::made_as() || metadata.nlink() != 1 {
            return false;
        }
    }
    is_plain(metadata)
}

/// keeps the download claimed while its writer and hash worker still use the unfinished file.
pub(crate) struct PartialWriter {
    cache: Cache,
    file: Arc<File>,
    hasher: HashPipe,
    // the worker must stop before another writer can claim the download
    _lock: Option<Arc<Claimed>>,
    prefix: u64,
    /// the end of the prefix, not yet in the file.
    pending: Vec<u8>,
    lean: bool,
    /// when the file this run made began, which its seal dates the download past.
    begun: Option<SystemTime>,
    /// what other streams wrote past the prefix, by start.
    runs: Vec<Run>,
    /// bytes read back from the file to hash them, since another stream wrote them.
    read_back: u64,
    /// what was written since the disk last started writing it, on linux.
    writeback: Option<Writeback>,
    saved: Instant,
    /// whether a record on the disk names this download's bytes, as one does from its first save.
    named: bool,
    folder: Arc<Folder>,
    bytes: PathBuf,
    record_path: PathBuf,
    record: Record,
    /// a disk that is full once the file holds this many bytes, for CLI tests. release builds
    /// never read it.
    #[cfg(debug_assertions)]
    full_at: Option<u64>,
    /// the file to take out of the bytes once they are in, when they are a zip of only it.
    unzip: Option<Unzip>,
}

/// a file its server may send as a zip of only that file, as kaggle sends a large one, and what
/// it must be once it is taken out.
#[derive(Clone)]
pub(crate) struct Unzip {
    /// the file's path in its dataset. the zip may name it by that or by its last part.
    pub(crate) path: String,
    /// the SHA-256 and the size the file must have, as the download's expectations bind them.
    pub(crate) sha256: Option<Sha256>,
    pub(crate) size: Option<u64>,
    /// what knows zips and takes the file out within the settings' limits.
    pub(crate) zips: Arc<dyn SoleFiles>,
    /// the run's stop, which ends the taking out.
    pub(crate) stop: Arc<crate::stop::Stop>,
}

/// what finds the one file a zip holds and writes it out, which the archive module gives, so the
/// cache leaves zips to it.
pub(crate) trait SoleFiles: Send + Sync {
    /// the file `path` names in the `len` bytes of `file`, when they are a zip of only it; none when
    /// they are not such a zip.
    fn sole<'z>(
        &'z self,
        file: &'z File,
        len: u64,
        path: &str,
    ) -> Result<Option<Box<dyn SoleFile + 'z>>, Refused>;
}

/// one file found in a zip of only it.
pub(crate) trait SoleFile {
    /// the size it unpacks to, as the zip states it.
    fn size(&self) -> u64;
    /// writes it to `to`, ended by `watch` and the settings' limits.
    fn write(
        &self,
        cache: &Cache,
        watch: &dyn Fn(u64) -> bool,
        to: &mut dyn Write,
    ) -> Result<(), Refused>;
}

/// why the bytes of a download that may come as a zip of its file were not kept. none of them is.
#[derive(Debug)]
pub(crate) enum Refused {
    /// the bytes, as they came or as they were taken out, are not the file expected: they hash to
    /// `digest` when that is known, and hold `size` bytes.
    Other { digest: Option<Sha256>, size: u64 },
    /// a zip of the file that is damaged or disagrees with itself, as one joined from answers of
    /// two versions does.
    Damaged(Error),
    /// a limit, the room on the disk, a stop or the disk itself ended the taking out.
    Ended(Error),
}

impl Refused {
    /// the refusal [`PartialWriter::finish`] carried in `err`, or `err` itself for another failure.
    pub(crate) fn carried(err: io::Error) -> Result<Refused, io::Error> {
        if !err
            .get_ref()
            .is_some_and(<dyn std::error::Error + Send + Sync>::is::<Refused>)
        {
            return Err(err);
        }
        match err
            .into_inner()
            .map(<dyn std::error::Error + Send + Sync>::downcast::<Refused>)
        {
            Some(Ok(refused)) => Ok(*refused),
            _ => Err(io::Error::other("a refusal was lost")),
        }
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Other { size, .. } => {
                write!(formatter, "the download holds other bytes, {size} of them")
            }
            Refused::Damaged(error) | Refused::Ended(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for Refused {}

impl PartialWriter {
    /// takes the file `unzip` names out of the bytes once they are in, when they are a zip of only
    /// that file. the zip then never takes a cache name and is never flushed.
    pub(crate) fn take_out(&mut self, unzip: Unzip) {
        self.unzip = Some(unzip);
    }

    /// the bytes from the first on that the writer has taken in order, hashed yet or not, so a
    /// caller never waits for the hash.
    pub(crate) fn written(&self) -> u64 {
        self.prefix
    }

    /// the file's first `most` bytes, or all of a shorter prefix.
    pub(crate) fn head(&mut self, most: usize) -> io::Result<Vec<u8>> {
        self.flush_pending()?;
        let mut head =
            vec![0; usize::try_from(self.prefix).map_or(most, |prefix| prefix.min(most))];
        read_exact_at(&self.file, 0, &mut head)?;
        Ok(head)
    }

    /// records `name`, the file name the server gave the bytes, for a later run that finishes
    /// them with no answer naming the file.
    pub(crate) fn name(&mut self, name: &str) {
        self.record.name = Some(name.to_owned());
    }

    /// notes that a credential of this machine went with an answer whose bytes this download
    /// keeps, which its records and the object it makes remember.
    pub(crate) fn keyed(&mut self) {
        self.record.keyed = true;
    }

    /// how many bytes past the prefix are written.
    pub(crate) fn kept(&self) -> u64 {
        self.runs.iter().map(|run| run.end - run.start).sum()
    }

    /// the ranges up to `total` that nothing has written, in order.
    pub(crate) fn gaps(&self, total: u64) -> Vec<(u64, u64)> {
        let mut gaps = Vec::new();
        let mut at = self.prefix;
        for run in &self.runs {
            if run.start > at {
                gaps.push((at, run.start.min(total)));
            }
            at = at.max(run.end);
        }
        if at < total {
            gaps.push((at, total));
        }
        gaps
    }

    #[cfg(test)]
    pub(crate) fn read_back(&self) -> u64 {
        self.read_back
    }

    /// [`PartialWriter::write_chunk`] of borrowed `bytes`, copied so the caller may reuse its
    /// buffer while they wait to be hashed.
    pub(crate) fn write_at(&mut self, at: u64, bytes: &[u8]) -> io::Result<()> {
        self.write_chunk(at, &Bytes::copy_from_slice(bytes))
    }

    /// shares response chunks with the hash worker, avoiding a copy on the download path.
    /// bytes past the prefix are read back only once the prefix reaches them.
    pub(crate) fn write_chunk(&mut self, at: u64, bytes: &Bytes) -> io::Result<()> {
        self.put_chunk(at, bytes)
            .map_err(|err| self.cache.explained(folder_of(&self.bytes), err))
    }

    fn put_chunk(&mut self, at: u64, bytes: &Bytes) -> io::Result<()> {
        let end = at + bytes.len() as u64;
        let overlaps =
            at < self.prefix || self.runs.iter().any(|run| at < run.end && run.start < end);
        if overlaps {
            return Err(io::Error::other(
                "two streams of a download wrote the same bytes",
            ));
        }
        if at == self.prefix {
            if self.pending.len() + bytes.len() > BUFFER {
                self.flush_pending()?;
            }
            if bytes.len() >= BUFFER {
                self.put(at, bytes)?;
                self.wrote(at, bytes.len());
            }
            self.hasher.update(bytes.clone())?;
            if bytes.len() < BUFFER {
                self.pending.extend_from_slice(bytes);
            }
            self.prefix = end;
            self.absorb()?;
        } else {
            // a part no record names goes on from its end, so it must never hold a gap
            if !self.named {
                self.checkpoint()?;
            }
            self.put(at, bytes)?;
            self.wrote(at, bytes.len());
            if let Some(run) = self.runs.iter_mut().find(|run| run.end == at) {
                run.hasher.update(bytes);
                run.end = end;
            } else {
                let mut hasher = Hasher::default();
                hasher.update(bytes);
                let index = self.runs.partition_point(|run| run.start < at);
                self.runs.insert(
                    index,
                    Run {
                        start: at,
                        end,
                        hasher,
                    },
                );
            }
        }
        if self.saved.elapsed() >= SAVE_EVERY {
            self.save()?;
        }
        Ok(())
    }

    /// flushes before queuing read-back, so the hash worker only reads bytes already written.
    fn absorb(&mut self) -> io::Result<()> {
        while self
            .runs
            .first()
            .is_some_and(|run| run.start == self.prefix)
        {
            self.flush_pending()?;
            let run = self.runs.remove(0);
            self.hasher.range(run.start, run.end)?;
            self.read_back += run.end - run.start;
            self.prefix = run.end;
        }
        Ok(())
    }

    fn flush_pending(&mut self) -> io::Result<()> {
        if !self.pending.is_empty() {
            let at = self.prefix - self.pending.len() as u64;
            self.put(at, &self.pending)?;
            self.wrote(at, self.pending.len());
            self.pending.clear();
        }
        Ok(())
    }

    /// writes `bytes` into the file at `at`.
    fn put(&self, at: u64, bytes: &[u8]) -> io::Result<()> {
        #[cfg(debug_assertions)]
        if let Some(full) = self.full_at
            && at.saturating_add(bytes.len() as u64) > full
        {
            let fits =
                usize::try_from(full.saturating_sub(at)).map_or(0, |fits| fits.min(bytes.len()));
            write_all_at(&self.file, at, &bytes[..fits])?;
            return Err(io::Error::from_raw_os_error(if cfg!(windows) {
                112
            } else {
                28
            }));
        }
        write_all_at(&self.file, at, bytes)
    }

    /// notes `len` bytes written at `at`, and starts the disk writing what was written since it
    /// last did, once [`Writeback`] says to.
    fn wrote(&mut self, at: u64, len: usize) {
        if let Some(writeback) = &mut self.writeback {
            for (start, end) in writeback.wrote(at, len as u64) {
                start_writeback(&self.file, start, end);
            }
        }
    }

    /// takes on the ranges an earlier run recorded past the prefix whose bytes still hash to
    /// what it recorded. the others are fetched again, as is one that starts at the prefix, which
    /// no run records: the answer the writer is for starts there and brings those bytes.
    fn keep(&mut self, ranges: Vec<Range>, length: Option<u64>) -> io::Result<()> {
        let mut at = self.prefix;
        for range in ranges {
            let fits = range.start > self.prefix
                && range.start >= at
                && range.end > range.start
                && length.is_none_or(|length| range.end <= length);
            if !fits {
                continue;
            }
            let mut hasher = Hasher::default();
            match hash_range(&self.file, &mut hasher, range.start, range.end) {
                Ok(()) if hasher.sha256_so_far() == range.sha256 => {
                    self.runs.push(Run {
                        start: range.start,
                        end: range.end,
                        hasher,
                    });
                    at = range.end;
                }
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => {}
                Err(err) => return Err(err),
            }
        }
        self.absorb()
    }

    /// records the prefix written so far with its hash, without a durable flush, which would stall
    /// every second; a resume rechecks the hashes in case a power cut lost bytes the record counts.
    pub(crate) fn save(&mut self) -> io::Result<()> {
        self.checkpoint()
            .map_err(|err| self.cache.explained(folder_of(&self.record_path), err))
    }

    fn checkpoint(&mut self) -> io::Result<()> {
        self.flush_pending()?;
        if self.lean && self.runs.is_empty() && self.record.length == Some(self.prefix) {
            return Ok(());
        }
        self.record.received = self.prefix;
        self.record.sha256 = self.hasher.sha256_so_far(self.prefix)?;
        self.record.ranges = self
            .runs
            .iter()
            .map(|run| Range {
                start: run.start,
                end: run.end,
                sha256: run.hasher.sha256_so_far(),
            })
            .collect();
        self.write_record()
    }

    fn write_record(&mut self) -> io::Result<()> {
        record_in(&self.cache, &self.folder, &self.record_path, &self.record)?;
        self.saved = Instant::now();
        self.named = true;
        Ok(())
    }

    /// returns `err`, which ended the download, once the bytes of the prefix that reached the file
    /// are recorded, so a later run goes on from them. that applies when no record names any yet,
    /// as in a download's first second. a full disk gives back the last of them first, so the
    /// record has room. what waited to be written is fetched again, and a download with a record
    /// keeps it.
    pub(crate) fn failed(&mut self, err: io::Error) -> io::Error {
        let full = matches!(
            err.kind(),
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
        );
        if !self.named
            && let Err(unkept) = self.keep_written(full)
        {
            tracing::debug!(%unkept, "could not record what a failed download wrote");
        }
        if full {
            return self.full(err);
        }
        err
    }

    /// `err`, from a disk that filled as this download wrote, in words that name the cache's disk
    /// and a help that says what this download's unfinished bytes take there and what frees them.
    /// a disk out of files, not bytes, already says so and what to do.
    fn full(&self, err: io::Error) -> io::Error {
        if crate::error::explained_help(&err).is_some() {
            return err;
        }
        let full = format!(
            "the disk holding the cache at {} is full",
            crate::units::path(self.cache.root())
        );
        let words = match self.cache.unfinished_held() {
            Some(held) => format!("{full}; {held}"),
            None => full,
        };
        // what a later run goes on from is what the record on the disk names
        let kept = if self.named {
            let ranges = self
                .record
                .ranges
                .iter()
                .map(|range| range.end - range.start);
            ranges.fold(self.record.received, u64::saturating_add)
        } else {
            0
        };
        let help = if kept > 0 {
            format!(
                "free some space on that disk, then run the command again to go on from the {} this download kept, if its server lets it. `fetchloom cache gc --now` frees unfinished downloads, this one too, though it then starts over",
                crate::units::size(kept)
            )
        } else {
            "free some space on that disk, then run the command again".to_owned()
        };
        io::Error::new(
            err.kind(),
            crate::error::Explained {
                words,
                help: Some(help),
                cause: err,
            },
        )
    }

    /// records the bytes of the prefix in the file, read back to hash them, since the hash
    /// worker may have taken bytes never written. with `full`, the last [`RECORD_ROOM`] go first.
    /// a download with no record holds nothing past its prefix, as it records the prefix before
    /// its first byte past it.
    fn keep_written(&mut self, full: bool) -> io::Result<()> {
        let written = self.prefix - self.pending.len() as u64;
        self.pending.clear();
        let kept = if full {
            written.saturating_sub(RECORD_ROOM)
        } else {
            written
        };
        self.file.set_len(kept)?;
        if kept == 0 {
            return Ok(());
        }
        let mut hasher = Hasher::default();
        hash_range(&self.file, &mut hasher, 0, kept)?;
        self.prefix = kept;
        self.record.received = kept;
        self.record.sha256 = hasher.sha256_so_far();
        self.record.ranges = Vec::new();
        self.write_record()
    }

    /// puts the finished file into the cache under its hash. a download with bytes missing
    /// before its end fails with [`io::ErrorKind::InvalidData`].
    pub(crate) fn finish(self) -> io::Result<Stored> {
        let cache = self.cache.clone();
        let folder = self.folder.path();
        self.seal_and_publish()
            .map_err(|err| cache.explained(&folder, err))
    }

    fn seal_and_publish(mut self) -> io::Result<Stored> {
        self.flush_pending()?;
        if !self.runs.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "parts of the download are missing",
            ));
        }
        if self.read_back > 0 {
            tracing::debug!(
                read_back = self.read_back,
                "hashed bytes other streams wrote"
            );
        }
        let PartialWriter {
            cache,
            file,
            hasher,
            prefix,
            folder,
            bytes,
            record_path,
            record,
            lean,
            begun,
            _lock: lock,
            unzip,
            ..
        } = self;
        // read-back must finish before resizing could hide a short read
        let (digest, md5) = hasher.finish(prefix)?;
        let taken = unzip
            .filter(|unzip| unzip.sha256 != Some(digest))
            .and_then(|unzip| {
                unzipped(&cache, (&file, prefix), digest, &unzip, record.keyed).transpose()
            });
        if let Some(taken) = taken {
            drop(file);
            if matches!(&taken, Err(Refused::Ended(error)) if error.kind == Kind::Interrupted) {
                // the zip is whole, so a later run takes the file out of it without a request
                let record = Record {
                    received: prefix,
                    sha256: digest,
                    length: Some(prefix),
                    ranges: Vec::new(),
                    ..record
                };
                record_in(&cache, &folder, &record_path, &record)?;
            } else {
                for path in [&bytes, &record_path] {
                    if let Err(err) = folder.remove(name_of(path)) {
                        tracing::debug!(%err, "could not remove a zip whose file was taken out");
                    }
                }
            }
            drop(lock);
            return taken.map_err(|refused| io::Error::new(io::ErrorKind::InvalidData, refused));
        }
        if record.keyed {
            cache
                .mark_keyed(&digest)
                .map_err(|err| cache.explained(&cache.root().join("keyed"), err))?;
        }
        // bytes past the prefix are not in the hash, such as the end of an earlier version
        let metadata = file.metadata()?;
        if metadata.len() != prefix {
            file.set_len(prefix)?;
        }
        // dated while the handle may still set times, before the flag and the flush
        if let Err(err) = super::object::date_by_birth(&file, begun) {
            tracing::debug!(%err, "could not date a download by its birth");
        }
        // sealed through the handle that wrote it: by name, a link swapped in since would be
        // sealed in its place
        let mut permissions = if lean && metadata.len() == prefix {
            metadata.permissions()
        } else {
            file.metadata()?.permissions()
        };
        permissions.set_readonly(true);
        file.set_permissions(permissions)?;
        let finished = Finished {
            url: record.url,
            folder,
            bytes,
            record: record_path,
            digest,
            size: prefix,
            md5,
            lock,
        };
        // in a batch, one flush covers every download before any takes its name
        match cache.defer(finished, &metadata) {
            Ok(stored) => Ok(stored),
            Err(finished) => {
                file.sync_all()?;
                drop(file);
                let objects = cache.object_path(&finished.digest);
                (*finished)
                    .publish(&cache)
                    .map_err(|err| cache.explained(folder_of(&objects), err))
            }
        }
    }
}

/// writes `record` for the download whose record is at `path` in `folder`.
fn record_in(cache: &Cache, folder: &Folder, path: &Path, record: &Record) -> io::Result<()> {
    let text = serde_json::to_vec(record).map_err(io::Error::other)?;
    let scratch = Folder::open(cache.root(), Path::new("tmp"), cache.sharing)?;
    folder.replace(name_of(path), &text, &scratch)
}

/// the file `unzip` asks for, taken out of the download's `len` bytes in `file`, which hash to
/// `digest`, when they are a zip of only it, and put in the cache under its own hash once it is
/// flushed and is the file expected. none when the bytes are no such zip and are the file as it
/// came. with `keyed` the file is marked as one a key came with before it takes its name.
fn unzipped(
    cache: &Cache,
    (file, len): (&File, u64),
    digest: Sha256,
    unzip: &Unzip,
    keyed: bool,
) -> Result<Option<Stored>, Refused> {
    let entry = match unzip.zips.sole(file, len, &unzip.path)? {
        Some(entry) => entry,
        // a pin that did not match them, or a size they do not have, refuses the bytes as they came
        None if unzip.sha256.is_some() || unzip.size.is_some_and(|size| size != len) => {
            return Err(Refused::Other {
                digest: Some(digest),
                size: len,
            });
        }
        None => return Ok(None),
    };
    if unzip.size.is_some_and(|size| size != entry.size()) {
        return Err(Refused::Other {
            digest: None,
            size: entry.size(),
        });
    }
    let ended =
        |err: io::Error| Refused::Ended(super::unwritten(&cache.explained(cache.root(), err)));
    let mut object = cache.new_object().map_err(ended)?;
    let watch = |_: u64| unzip.stop.is_asked();
    {
        let mut out = Advancing::new(&mut object);
        entry.write(cache, &watch, &mut out)?;
    }
    // flushed before it takes its name, so a power cut never leaves it there with bytes missing
    let sealed = object.seal(true).map_err(ended)?;
    if unzip.sha256.is_some_and(|pinned| pinned != sealed.digest) {
        return Err(Refused::Other {
            digest: Some(sealed.digest),
            size: sealed.size,
        });
    }
    if keyed {
        cache.mark_keyed(&sealed.digest).map_err(ended)?;
    }
    sealed.publish(cache).map(Some).map_err(ended)
}

/// writes a file taken out of a zip into its new object, starting the disk on each
/// [`WRITEBACK_STEP`] of it as a download's bytes do, so the flush before it takes its name has
/// little left to write.
struct Advancing<'o> {
    object: &'o mut NewObject,
    handle: Option<File>,
    writeback: Writeback,
    written: u64,
}

impl<'o> Advancing<'o> {
    fn new(object: &'o mut NewObject) -> Advancing<'o> {
        Advancing {
            handle: cfg!(target_os = "linux")
                .then(|| object.handle().ok())
                .flatten(),
            object,
            writeback: Writeback::new(WRITEBACK_STEP, WRITEBACK_STEP),
            written: 0,
        }
    }
}

impl Write for Advancing<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let written = self.object.write(buffer)?;
        if let Some(handle) = &self.handle {
            for (start, end) in self.writeback.wrote(self.written, written as u64) {
                start_writeback(handle, start, end);
            }
        }
        self.written += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn folder_of(path: &Path) -> &Path {
    path.parent().unwrap_or(path)
}

/// when a download starts the disk writing, rather than leave every byte for the final flush:
/// once it has written `after` bytes, then each time it has written `every` more.
#[derive(Debug)]
struct Writeback {
    after: u64,
    every: u64,
    /// when the download began, for one that leaves bytes which came slowly to the kernel
    /// ([`worth_starting`]).
    began: Option<Instant>,
    /// all the bytes written.
    written: u64,
    /// the ranges written since the disk last started, one per stream, and their bytes.
    waiting: Vec<(u64, u64)>,
    waiting_bytes: u64,
    /// how far into the download the first of the waiting bytes came.
    since: Option<Duration>,
}

impl Writeback {
    /// a download's: the disk starts on each [`WRITEBACK_STEP`] it writes, unless those bytes came
    /// too slowly to be worth it.
    fn download() -> Writeback {
        Writeback {
            began: Some(Instant::now()),
            ..Writeback::new(WRITEBACK_STEP, WRITEBACK_STEP)
        }
    }

    fn new(after: u64, every: u64) -> Writeback {
        Writeback {
            after,
            every,
            began: None,
            written: 0,
            waiting: Vec::new(),
            waiting_bytes: 0,
            since: None,
        }
    }

    /// notes `len` bytes written at `at`, and says which ranges the disk should start writing
    /// now, as [`Writeback::wrote_after`] does.
    fn wrote(&mut self, at: u64, len: u64) -> Vec<(u64, u64)> {
        let now = self.began.map_or(Duration::ZERO, |began| began.elapsed());
        self.wrote_after(at, len, now)
    }

    /// notes `len` bytes written at `at`, `now` into the download, and says which ranges the disk
    /// should start writing now: every one written since it last started, once it is time, but
    /// none when a download that leaves slow bytes to the kernel took too long over them.
    fn wrote_after(&mut self, at: u64, len: u64, now: Duration) -> Vec<(u64, u64)> {
        if len == 0 {
            return Vec::new();
        }
        self.written += len;
        self.waiting_bytes += len;
        let since = *self.since.get_or_insert(now);
        match self.waiting.iter_mut().find(|range| range.1 == at) {
            Some(range) => range.1 = at + len,
            None => self.waiting.push((at, at + len)),
        }
        if self.written < self.after || self.waiting_bytes < self.every {
            return Vec::new();
        }
        let bytes = std::mem::take(&mut self.waiting_bytes);
        self.since = None;
        let waiting = std::mem::take(&mut self.waiting);
        if self.began.is_some() && !worth_starting(bytes, now.saturating_sub(since)) {
            return Vec::new();
        }
        waiting
    }
}

/// whether the disk should start writing `bytes` that took `elapsed` to arrive: not when they
/// came slower than [`WRITEBACK_STEP`] in [`WRITEBACK_SLOWEST`].
fn worth_starting(bytes: u64, elapsed: Duration) -> bool {
    u128::from(bytes) * WRITEBACK_SLOWEST.as_nanos()
        >= u128::from(WRITEBACK_STEP) * elapsed.as_nanos()
}

/// starts the disk writing `file` from `start` up to `end`, without waiting: `fadvise` with
/// `DONTNEED` starts write-back as `sync_file_range` would, which needs unsafe code. pages still
/// dirty or being written stay in memory; one already written may leave.
#[cfg(target_os = "linux")]
fn start_writeback(file: &File, start: u64, end: u64) {
    // no length would mean the rest of the file
    let Some(len) = std::num::NonZeroU64::new(end.saturating_sub(start)) else {
        return;
    };
    if let Err(err) = rustix::fs::fadvise(file, start, Some(len), rustix::fs::Advice::DontNeed) {
        tracing::debug!(%err, "could not start writing a download to the disk");
    }
}

#[cfg(not(target_os = "linux"))]
fn start_writeback(_: &File, _: u64, _: u64) {}

impl Write for PartialWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.write_at(self.prefix, buffer)?;
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flush_pending()
    }
}

fn hash_range(file: &File, hasher: &mut Hasher, start: u64, end: u64) -> io::Result<()> {
    let ahead = crate::digest::reads_ahead(end.saturating_sub(start));
    hash_range_ahead(file, hasher, start, end, ahead)
}

/// [`hash_range`], whose reads may go ahead on a second thread when `ahead`.
fn hash_range_ahead(
    file: &File,
    hasher: &mut Hasher,
    start: u64,
    end: u64,
    ahead: bool,
) -> io::Result<()> {
    let _hashing = crate::digest::Hashing::begin();
    if ahead {
        let mut next = start;
        let taken = crate::digest::taken_ahead(
            crate::digest::Block::sized(end.saturating_sub(start)),
            &mut |buffer| {
                let size =
                    usize::try_from(end - next).map_or(buffer.len(), |left| left.min(buffer.len()));
                if size > 0 {
                    read_exact_at(file, next, &mut buffer[..size])?;
                    next += size as u64;
                }
                Ok(size)
            },
            &mut |bytes| {
                hasher.update(bytes);
                std::ops::ControlFlow::<()>::Continue(())
            },
        );
        return taken.map(|_| ());
    }
    let mut buffer = vec![0; usize::try_from(end - start).map_or(BUFFER, |left| left.min(BUFFER))];
    let mut at = start;
    while at < end {
        let size = usize::try_from(end - at).map_or(buffer.len(), |left| left.min(buffer.len()));
        read_exact_at(file, at, &mut buffer[..size])?;
        hasher.update(&buffer[..size]);
        at += size as u64;
    }
    Ok(())
}

#[cfg(unix)]
fn write_all_at(file: &File, at: u64, bytes: &[u8]) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, bytes, at)
}

#[cfg(unix)]
fn read_exact_at(file: &File, at: u64, buffer: &mut [u8]) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buffer, at)
}

#[cfg(windows)]
fn write_all_at(file: &File, mut at: u64, mut bytes: &[u8]) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !bytes.is_empty() {
        match file.seek_write(bytes, at) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => {
                bytes = &bytes[written..];
                at += written as u64;
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

#[cfg(windows)]
fn read_exact_at(file: &File, mut at: u64, mut buffer: &mut [u8]) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buffer.is_empty() {
        match file.seek_read(buffer, at) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(read) => {
                buffer = &mut buffer[read..];
                at += read as u64;
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
