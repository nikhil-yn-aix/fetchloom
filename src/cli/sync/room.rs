//! the questions a sync asks before it downloads: whether to go on without room, whether the
//! cache's budget and both disks have room for the files, and what a cancel leaves.

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::time::SystemTime;

use super::arrange::Placing;
use super::{Loop, cache_budget, room_for};
use crate::cli::fetch;
use crate::error::{Error, Kind};
use crate::net::estimate;
use crate::project::lock::archives::{self, Archive};
use crate::project::lock::{Lock, LockedFile};
use crate::units;

impl Loop<'_> {
    /// whether downloads go on without asking, because of `--yes` or a yes to going on without
    /// room.
    pub(super) fn yes(&self) -> bool {
        self.context.yes || self.roomy.load(Ordering::Relaxed)
    }

    /// whether the room checks pass even if the run downloads every object `placing` needs, judged
    /// by the sizes in the plan. [`Loop::ask_room`] would then neither ask nor warn, so its look at
    /// what the cache lacks can be skipped, and the look after the fill finds what is missing. it
    /// is never true where those checks could weigh more than the room: offline, already asked, a
    /// cache budget, an archive to unpack or one that stands for files, or a file too large for
    /// some disk.
    pub(super) fn room_by_bound(&self, placing: &Placing<'_>) -> Result<bool, Error> {
        if self.roomy.load(Ordering::Relaxed)
            || self.net.offline().enabled()
            || self.context.settings.cache_budget.value.is_some()
            || !placing.unknown().is_empty()
        {
            return Ok(false);
        }
        let Some(bound) = placing.placing_bound() else {
            return Ok(false);
        };
        let free = crate::space::free(self.cache.root());
        room_for(bound, free, || {
            let clones = || self.cache.clones();
            let copies = placing.copies(self.cache.root(), &clones)?;
            Ok(copies.map(|copies| {
                let free = crate::space::free(&copies.at);
                (copies.bytes, copies.beside_cache, free)
            }))
        })
    }

    /// refuses, before anything downloads, a file that the data folder's disk cannot take, such as
    /// a file of 4 GiB on FAT32, and names it. no answer makes the disk hold it, so an earlier yes
    /// waives nothing. a disk without such a limit costs one look. a file that the cache's disk
    /// cannot take either is left for `download_room` to refuse for the cache.
    pub(super) fn refuse_too_large(&self, placing: &Placing<'_>) -> Result<(), Error> {
        let folder = placing.data_folder();
        let Some(at) = folder.ancestors().find(|path| path.is_dir()) else {
            return Ok(());
        };
        let Some(largest) = crate::space::Filesystem::of(at).largest_file() else {
            return Ok(());
        };
        let cache = crate::space::Filesystem::of(self.cache.root());
        let Some((path, size)) = placing.too_large_to_place(largest, |size| cache.holds(size))
        else {
            return Ok(());
        };
        let place = format!("the data folder at {}", units::path(&folder));
        Err(self.as_left(
            Error::new(Kind::LocalIo, crate::space::too_large(place, path, size))
                .help("use a data folder on a disk formatted as exFAT, NTFS, APFS or ext4"),
        ))
    }

    /// asks once before anything downloads when the cache's disk may lack room for everything
    /// placing needs, which the per-download questions miss. it then does the same for the data
    /// folder's copies.
    pub(super) fn ask_room(&self, lock: &Lock, placing: &Placing<'_>) -> Result<(), Error> {
        if self.roomy.load(Ordering::Relaxed) {
            return Ok(());
        }
        let (needed, unpacks) = if self.net.offline().enabled() {
            (0, false)
        } else {
            self.download_room(lock, placing)?
        };
        self.ask_budget(self.run, needed, Some(lock))?;
        let free = crate::space::free(self.cache.root());
        if crate::space::short(needed, free).is_none() {
            return self.ask_room_to_place(placing, needed);
        }
        if self.context.yes {
            crate::cli::warn_short(
                &self.context.output,
                self.run,
                (needed, free.unwrap_or_default()),
                &format!("the cache at {}", units::path(self.cache.root())),
            );
            return self.ask_room_to_place(placing, needed);
        }
        crate::cli::ask_room(
            &self.context.output,
            self.run,
            (needed, unpacks),
            free.unwrap_or_default(),
            self.cache.root(),
        )
        .map_err(|error| self.as_left(error))?;
        self.roomy.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// asks once, as for a disk without room, when the `adding` bytes that `doing` downloads would
    /// take the cache past the `cache_budget` setting. only then are the cache's files read, and
    /// what frees room reported: gc's share and the largest datasets of `lock`, or else of
    /// data.lock.
    pub(super) fn ask_budget(
        &self,
        doing: &str,
        adding: u64,
        lock: Option<&Lock>,
    ) -> Result<(), Error> {
        // a run that finds its downloads take the cache past the budget asks once
        let output = &self.context.output;
        if output.said_once("cache budget") {
            return Ok(());
        }
        let (threads, stop) = (self.context.threads, &self.context.stop);
        let mut scan = None;
        let budget = self.context.settings.cache_budget.value;
        let Some(past) = cache_budget::weigh(budget, adding, || {
            let (held, found) = cache_budget::held(&self.cache, threads, stop)?;
            scan = Some(found);
            Some(held)
        }) else {
            return Ok(());
        };
        output.once("cache budget");
        let now = SystemTime::now();
        let freeable = scan.and_then(|scan| {
            crate::cli::cache::unneeded_in(&self.cache, &scan, now, threads, stop)
        });
        let pinned = match lock {
            Some(_) => None,
            None => self.project.lock().ok().flatten(),
        };
        // a dataset that this add brings is no candidate for removal
        let mut largest = lock
            .or(pinned.as_ref())
            .map_or_default(|lock| cache_budget::largest(lock, usize::MAX));
        largest.retain(|(name, _)| !self.told.contains(name));
        largest.truncate(cache_budget::LARGEST);
        let over = cache_budget::Over {
            doing,
            past,
            freeable,
            largest,
            by_variable: self.context.settings.cache_budget.origin
                == crate::settings::Origin::Environment,
            projectless: false,
        };
        cache_budget::ask(&self.context.output, self.context.yes, &over)
            .map_err(|error| self.as_left(error))
    }

    /// asks before placing downloads `untold`, the files that relocking did not ask about or
    /// report ahead, when their size or the `room` taken by all its downloads needs it. it then
    /// gives the line that reports them, for the downloads to print once one goes ahead.
    pub(super) fn ask_then_tell(
        &self,
        untold: &[&fetch::Description],
        room: u64,
    ) -> Result<Option<String>, Error> {
        let size = untold
            .iter()
            .filter_map(|description| description.size)
            .fold(0, u64::saturating_add);
        let planned = fetch::planned(
            self.context,
            untold
                .iter()
                .map(|description| (description.host.clone(), description.size)),
        );
        let roomy = crate::cli::confirm(
            &self.context.output,
            self.yes(),
            self.context.settings.ask_above.value,
            &units::count(planned.files, "file", "files"),
            estimate::Size::Bytes(size),
            Some((self.cache.root(), room)),
        )
        .map_err(|error| self.as_left(error))?;
        self.roomy.fetch_or(roomy, Ordering::Relaxed);
        let called = fetch::called(
            untold.iter().map(|description| description.label.as_str()),
            planned.files,
        );
        Ok(fetch::planned_line(&self.context.output, &called, &planned))
    }

    /// what downloading for placing takes on the cache's disk, and whether an archive of unknown
    /// files is among it, which counts twice. a file the disk cannot hold, such as 4 GiB on FAT32,
    /// is refused first.
    fn download_room(&self, lock: &Lock, placing: &Placing<'_>) -> Result<(u64, bool), Error> {
        let lacks = |file: &LockedFile| self.cache.find(&file.sha256, Some(file.size)).is_none();
        let none = HashSet::new();
        let missing = archives::of(lock, placing.missing_as_is(&self.cache, &none, &none)?);
        let unknown = archives::of(lock, placing.unknown());
        let files = |archives: &[(String, Archive<'_>)]| -> Vec<(String, LockedFile)> {
            archives
                .iter()
                .flat_map(|(dataset, archive)| {
                    let files = archive.files().into_iter();
                    files.map(move |file| (dataset.clone(), file.clone()))
                })
                .collect()
        };
        let (missing, unknown_files) = (files(&missing), files(&unknown));
        let large: Vec<(String, u64)> = missing
            .iter()
            .chain(&unknown_files)
            .filter(|(_, file)| file.size > crate::space::FAT_LARGEST && lacks(file))
            .map(|(dataset, file)| (format!("{dataset}/{}", file.path), file.size))
            .collect();
        crate::space::cache_holds(
            self.cache.root(),
            large.iter().map(|(label, size)| (label.as_str(), *size)),
        )
        .map_err(|error| self.as_left(error))?;
        let mut needed = missing
            .iter()
            .filter(|(_, file)| lacks(file))
            .map(|(_, file)| file.size)
            .fold(0, u64::saturating_add);
        for (_, file) in &unknown_files {
            let download = if lacks(file) { file.size } else { 0 };
            needed = needed.saturating_add(download).saturating_add(file.size);
        }
        Ok((needed, !unknown_files.is_empty()))
    }

    /// asks, as [`Loop::ask_room`] does, when the data folder's disk may lack room for the files
    /// placing copies there, less what `downloads` take of it when the cache shares that disk.
    fn ask_room_to_place(&self, placing: &Placing<'_>, downloads: u64) -> Result<(), Error> {
        let clones = || self.cache.clones();
        let Some(copies) = placing.copies(self.cache.root(), &clones)? else {
            return Ok(());
        };
        let needed = if copies.beside_cache {
            copies.bytes.saturating_add(downloads)
        } else {
            copies.bytes
        };
        let free = crate::space::free(&copies.at);
        if crate::space::short(needed, free).is_none() {
            return Ok(());
        }
        let place = format!("the data folder at {}", units::path(&copies.folder));
        if self.context.yes {
            let room = (needed, free.unwrap_or_default());
            crate::cli::warn_short(&self.context.output, self.run, room, &place);
            return Ok(());
        }
        crate::cli::ask_room_on(
            &self.context.output,
            self.run,
            (needed, free.unwrap_or_default()),
            &place,
            "free space on that disk, then run the same command again. add --yes to go on anyway, as on a disk that compresses what it stores",
        )
        .map_err(|error| self.as_left(error))?;
        self.roomy.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// `error`, saying that a cancel left everything as it was, unless this run wrote data.lock
    /// before it. a run downloads before it places, and places only once every file is in.
    pub(super) fn as_left(&self, error: Error) -> Error {
        if self.wrote_lock.load(Ordering::Relaxed) {
            error
        } else {
            error.unchanged()
        }
    }
}
