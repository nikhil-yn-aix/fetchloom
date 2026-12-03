//! archives in a run. they are unpacked a few at a time, checked against data.lock, and dropped
//! from the cache once their files are in unless still needed, so a 50 GB zip costs 50 GB and
//! not 100.

use std::cell::Cell;
use std::num::NonZero;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use tokio::task::JoinSet;

use super::super::Context;
use super::super::cache::needed_for_drop;
use super::super::fetch::{Job, Told as Named, alike};
use super::arrange::Placing;
use super::draft::{self, Draft, Unit, Why};
use super::{Loop, job};
use crate::archive::{self, Decompressed, Left, System, Unpacked, parts};
use crate::cache::{Cache, decompressed_key, parts_key};
use crate::digest::Sha256;
use crate::error::{Error, Kind};
use crate::output::{Bar, Output, Ticker, Warning};
use crate::plan;
use crate::project::lock::archives::{self, Archive};
use crate::project::lock::{Lock, Locked, LockedFile};
use crate::project::manifest::Manifest;
use crate::source::local;
use crate::threads::Threads;
use crate::units;

/// an archive the cache holds, or a single compressed file, to unpack on this machine.
pub(in crate::cli) struct Unpack {
    /// its record's key. for a whole archive it is its SHA-256, for a split archive it is
    /// [`parts_key`] of its parts, and for a single compressed file it is [`decompressed_key`] of
    /// its SHA-256 and the name it decompresses to.
    pub(in crate::cli) archive: Sha256,
    /// a split archive's parts, each with its SHA-256 and size, in order. it is empty for an
    /// archive in one file.
    pub(in crate::cli) parts: Vec<(Sha256, u64)>,
    pub(in crate::cli) size: u64,
    pub(in crate::cli) label: String,
    /// the tree that data.lock pins for it. it is the only tree recorded once known.
    pub(in crate::cli) tree: Option<Sha256>,
    /// a first part alone, with no tree pinned yet. it may be the start of an archive whose other
    /// parts are elsewhere, so bytes that do not unpack stay packed with a warning, not an error.
    pub(in crate::cli) lone: bool,
    /// for a single compressed file, its SHA-256 and the name it decompresses to.
    pub(in crate::cli) decompressed: Option<(Sha256, String)>,
}

impl Unpack {
    /// an archive in one file.
    pub(in crate::cli) fn whole(
        archive: Sha256,
        size: u64,
        label: String,
        tree: Option<Sha256>,
    ) -> Unpack {
        Unpack {
            archive,
            parts: Vec::new(),
            size,
            label,
            tree,
            lone: false,
            decompressed: None,
        }
    }

    /// an archive split into `parts`, each SHA-256 and size, in order.
    pub(in crate::cli) fn split(
        parts: Vec<(Sha256, u64)>,
        label: String,
        tree: Option<Sha256>,
    ) -> Unpack {
        Unpack {
            archive: parts_key(parts.iter().copied()),
            size: parts.iter().map(|(_, size)| size).sum(),
            lone: parts.len() == 1 && tree.is_none(),
            parts,
            label,
            tree,
            decompressed: None,
        }
    }

    /// a single compressed file of `size` bytes, `packed`, that decompresses to `name`.
    pub(in crate::cli) fn decompressed(
        packed: Sha256,
        size: u64,
        name: String,
        label: String,
        tree: Option<Sha256>,
    ) -> Unpack {
        Unpack {
            archive: decompressed_key(&packed, &name),
            parts: Vec::new(),
            size,
            label,
            tree,
            lone: false,
            decompressed: Some((packed, name)),
        }
    }

    /// the archive data.lock pins as `archive`, labelled `label`.
    pub(in crate::cli) fn pinned(archive: &Archive<'_>, label: String) -> Unpack {
        let tree = archive.file.unpacks_to;
        let file = archive.file;
        if let Some(name) = archive.decompressed() {
            return Unpack::decompressed(file.sha256, file.size, name, label, tree);
        }
        if archive.parts.is_empty() {
            return Unpack::whole(file.sha256, file.size, label, tree);
        }
        let parts = archive.parts.iter().map(|part| (part.sha256, part.size));
        Unpack::split(parts.collect(), label, tree)
    }

    /// the cache objects holding its bytes.
    fn objects(&self) -> Vec<Sha256> {
        if let Some((packed, _)) = &self.decompressed {
            return vec![*packed];
        }
        if self.parts.is_empty() {
            vec![self.archive]
        } else {
            self.parts.iter().map(|(part, _)| *part).collect()
        }
    }
}

/// unpacks archives that the cache holds and records what each holds. an archive's record is none
/// for bytes that are no archive after all. a few run at once, each with a bar on a terminal. an
/// archive that fails leaves the others to unpack, and the error names every one that failed, as
/// [`unpacks_failed`] joins them.
pub(in crate::cli) async fn unpack_all(
    context: &Context,
    cache: &Cache,
    archives: Vec<Unpack>,
) -> Result<Vec<Option<Unpacked>>, Error> {
    let (results, failed) = unpack_batch(context, cache, archives).await?;
    match unpacks_failed(failed) {
        Some(error) => Err(error),
        None => Ok(results),
    }
}

/// [`unpack_all`], giving every unpacking that failed beside what the others unpacked to, instead
/// of one error for them. it fails itself only when an unpacking's thread ended unexpectedly.
async fn unpack_batch(
    context: &Context,
    cache: &Cache,
    archives: Vec<Unpack>,
) -> Result<Noted, Error> {
    let mut results: Vec<Option<Unpacked>> = archives
        .iter()
        .map(|unpack| recorded(cache, unpack))
        .collect();
    let archives: Vec<(usize, Unpack)> = archives
        .into_iter()
        .enumerate()
        .filter(|(index, _)| results[*index].is_none())
        .collect();
    if archives.is_empty() {
        return Ok((results, Vec::new()));
    }
    let what = match archives.as_slice() {
        [(_, only)] => only.label.clone(),
        _ => units::count(archives.len() as u64, "archive", "archives"),
    };
    let sizes = archives.iter().map(|(_, unpack)| Some(unpack.size));
    let ticker = Arc::new(context.output.ticker("Unpacking", what, sizes));
    let running = Running::new(context, archives.len(), ticker);
    let mut tasks = JoinSet::new();
    let mut queue = archives.into_iter();
    let mut failed: Vec<Failed> = Vec::new();
    loop {
        while tasks.len() < running.at_once
            && let Some((index, unpack)) = queue.next()
        {
            running.start(context, cache, &mut tasks, index, unpack);
        }
        let Some(joined) = tasks.join_next().await else {
            break;
        };
        match settle(
            context,
            cache,
            joined.map_err(|err| Error::task_ended("unpacking", &err))?,
        ) {
            Ok((index, Some(unpacked))) => results[index] = Some(unpacked),
            Ok((_, None)) => {}
            Err(failure) => failed.push(*failure),
        }
    }
    Ok((results, failed))
}

/// [`unpack_batch`] of the archives that `arriving` sends as their files come into the cache,
/// each with its place among `count`, a few at once, until the sender is gone and every archive
/// ended. an archive that never arrived has nothing. `what` and `sizes` name all `count` for the
/// run's progress line.
pub(in crate::cli) async fn unpack_arriving(
    context: &Context,
    cache: &Cache,
    mut arriving: tokio::sync::mpsc::UnboundedReceiver<(usize, Unpack)>,
    count: usize,
    (what, sizes): (String, Vec<u64>),
) -> Result<Noted, Error> {
    let mut results: Vec<Option<Unpacked>> = std::iter::repeat_with(|| None).take(count).collect();
    // the progress line starts with the first archive to unpack, not with the downloads
    let mut named = Some((what, sizes));
    let mut running: Option<Running> = None;
    let mut tasks = JoinSet::new();
    let mut waiting = std::collections::VecDeque::new();
    let mut failed: Vec<Failed> = Vec::new();
    let mut open = true;
    loop {
        if let Some(running) = &running {
            while tasks.len() < running.at_once
                && let Some((index, unpack)) = waiting.pop_front()
            {
                running.start(context, cache, &mut tasks, index, unpack);
            }
        }
        if !open && tasks.is_empty() && waiting.is_empty() {
            break;
        }
        tokio::select! {
            arrived = arriving.recv(), if open => match arrived {
                Some((index, unpack)) => {
                    if let Some(unpacked) = recorded(cache, &unpack) {
                        results[index] = Some(unpacked);
                    } else {
                        if let Some((what, sizes)) = named.take() {
                            let sizes = sizes.into_iter().map(Some);
                            let ticker = Arc::new(context.output.ticker("Unpacking", what, sizes));
                            running = Some(Running::new(context, count, ticker));
                        }
                        waiting.push_back((index, unpack));
                    }
                }
                None => open = false,
            },
            Some(joined) = tasks.join_next(), if !tasks.is_empty() => {
                match settle(context, cache, joined.map_err(|err| Error::task_ended("unpacking", &err))?) {
                    Ok((index, Some(unpacked))) => results[index] = Some(unpacked),
                    Ok((_, None)) => {}
                    Err(failure) => failed.push(*failure),
                }
            }
        }
    }
    Ok((results, failed))
}

/// what a batch's unpackings gave: what each unpacked to, by its place, and each that failed.
type Noted = (Vec<Option<Unpacked>>, Vec<Failed>);

/// for each of the jobs whose files' digests are `digests`, the places in `archives` of the
/// archives that hold its file, and for each archive how many jobs it waits on. one index of
/// every file the archives hold serves both, so the work grows with their files and the jobs, not
/// with the two multiplied.
fn waits(
    archives: &[(String, Archive<'_>)],
    digests: impl Iterator<Item = Option<Sha256>>,
) -> (Vec<Vec<usize>>, Vec<usize>) {
    let mut holders: std::collections::HashMap<Sha256, Vec<usize>> =
        std::collections::HashMap::new();
    for (at, (_, archive)) in archives.iter().enumerate() {
        for file in archive.files() {
            let held = holders.entry(file.sha256).or_default();
            // an archive holding one file twice waits on it once
            if held.last() != Some(&at) {
                held.push(at);
            }
        }
    }
    let owners: Vec<Vec<usize>> = digests
        .map(|digest| {
            digest
                .and_then(|digest| holders.get(&digest))
                .cloned()
                .unwrap_or_default()
        })
        .collect();
    let mut left = vec![0_usize; archives.len()];
    for at in owners.iter().flatten() {
        left[*at] += 1;
    }
    (owners, left)
}

/// the most downloads whose archives unpack as they end, which is
/// [`crate::volume::MOST_FLUSHED_ALONE`]. a debug build's test can lower it with
/// `FETCHLOOM_TEST_UNPACKED_EARLY`, so a small sync stands in for one of many downloads.
fn most_unpacked_early() -> usize {
    lowered(
        crate::machine::pretended("FETCHLOOM_TEST_UNPACKED_EARLY")
            .and_then(|most| usize::try_from(most).ok()),
    )
}

/// [`crate::volume::MOST_FLUSHED_ALONE`], or `asked` when that is lower. a test may lower the
/// bound on unpacking early, never raise it.
fn lowered(asked: Option<usize>) -> usize {
    let alone = crate::volume::MOST_FLUSHED_ALONE;
    asked.map_or(alone, |most| most.min(alone))
}

/// whether a sync's `downloads` unpack their archives as they end, which holds from one download
/// up to [`most_unpacked_early`]. a larger batch may name its downloads only as it ends, so its
/// archives unpack once they all end, and it builds none of the waits.
fn unpacks_early(downloads: usize) -> bool {
    (1..=most_unpacked_early()).contains(&downloads)
}

/// the archive data.lock pins as `archive` in `dataset`, to unpack under its path there.
fn unpack_of((dataset, archive): &(String, Archive<'_>)) -> Unpack {
    Unpack::pinned(archive, format!("{dataset}/{}", archive.file.path))
}

/// what the ends of a batch's downloads leave for unpacking its archives early. it holds the jobs
/// that each archive still waits on, which archives went to be unpacked, and the way to send one.
/// that sender is gone once the downloads end.
type Arrivals = (
    Vec<usize>,
    Vec<bool>,
    Option<tokio::sync::mpsc::UnboundedSender<(usize, Unpack)>>,
);

/// what a batch of unpackings shares: how many run at once, the threads and limits each takes,
/// and the run's progress line.
struct Running {
    at_once: usize,
    writers: Option<usize>,
    limits: archive::Limits,
    stops_for_tests: bool,
    ticker: Arc<Ticker>,
}

/// one unpacking's place in its batch, its archive, how long it took, and what it gave.
type Ended = (
    usize,
    Unpack,
    Duration,
    (Result<Option<Unpacked>, Error>, Option<Left>),
);

impl Running {
    /// the share of the machine that `archives` unpackings take, a few at once.
    fn new(context: &Context, archives: usize, ticker: Arc<Ticker>) -> Running {
        // each archive keeps a core decompressing and a few threads writing files
        let processors = crate::threads::available_parallelism().map_or(1, NonZero::get);
        let at_once = processors.div_ceil(4).min(4);
        let (at_once, writers) = context.threads.archives(at_once, archives);
        let mut limits = context.settings.archive_limits();
        // an xz stream of several blocks decodes on the archive's share of the threads
        let share = writers.map_or_else(|| processors.div_ceil(at_once), |writers| writers + 1);
        limits.xz_threads = u32::try_from(share).unwrap_or(u32::MAX);
        Running {
            at_once,
            writers,
            limits,
            // a debug build's tests stop every unpacking once it has read a byte, as a ctrl-c would
            stops_for_tests: crate::machine::pretended("FETCHLOOM_TEST_STOP_UNPACKING").is_some(),
            ticker,
        }
    }

    /// starts unpacking `unpack`, at `index`, on a thread of `tasks`.
    fn start(
        &self,
        context: &Context,
        cache: &Cache,
        tasks: &mut JoinSet<Ended>,
        index: usize,
        unpack: Unpack,
    ) {
        let cache = cache.clone();
        let stop = context.stop.clone();
        let told = Told::new(&context.output, &unpack, self.ticker.clone());
        let (limits, writers, stops_for_tests) = (self.limits, self.writers, self.stops_for_tests);
        tasks.spawn_blocking(move || {
            let started = Instant::now();
            let watch = |now: u64| {
                told.heard(now);
                stop.is_asked() || stops_for_tests && now > 0
            };
            let unpacked = unpack_one(&cache, &unpack, &limits, &watch, writers);
            drop(told);
            (index, unpack, started.elapsed(), unpacked)
        });
    }
}

/// says what the unpacking `ended` did. it gives what it unpacked to, by its place, or else the
/// failure that its batch's error names.
fn settle(
    context: &Context,
    cache: &Cache,
    ended: Ended,
) -> Result<(usize, Option<Unpacked>), Box<Failed>> {
    let (index, unpack, elapsed, (unpacked, left)) = ended;
    if let (Ok(None), Some(why)) = (&unpacked, left) {
        tell_left(&context.output, &unpack.label, why);
        return Ok((index, None));
    }
    match unpacked {
        Ok(Some(unpacked)) => {
            for digest in &unpacked.added {
                context.work.wrote(digest);
            }
            tell_unpacked(&context.output, &unpack.label, &unpacked, elapsed);
            return Ok((index, Some(unpacked)));
        }
        Ok(None) if unpack.lone => tell_lone(&context.output, &unpack.label),
        // the run says how a person unpacks it where it places the file
        Ok(None) if archive::unsupported(cache, &unpack.archive, unpack.size).is_some() => {}
        Ok(None) => context.output.warn(
            Warning::ArchiveUnreadable,
            &format!(
                "{} is no archive fetchloom can read, so it stays as it is",
                unpack.label
            ),
        ),
        Err(err) if unpack.lone && err.kind == Kind::SourceInvalid => {
            tell_lone(&context.output, &unpack.label);
        }
        Err(err) => {
            tracing::debug!(archive = %unpack.label, "an unpack failed; the others go on");
            return Err(Box::new((index, unpack.label, err)));
        }
    }
    Ok((index, None))
}

/// an unpacking that failed: its place in its batch, its archive's label, and why it failed.
pub(in crate::cli) type Failed = (usize, String, Error);

/// the one error for `failed`, the unpackings of a batch that failed. it is none when none did.
/// one failure alone is returned as it failed, in its archive. several become one error, of the
/// kind of the first in the batch's order, that names each. a stop among them is the error, as the
/// run was stopped.
pub(in crate::cli) fn unpacks_failed(mut failed: Vec<Failed>) -> Option<Error> {
    failed.sort_by_key(|(index, ..)| *index);
    if let Some(at) = failed
        .iter()
        .position(|(_, _, error)| error.kind == Kind::Interrupted)
    {
        failed.swap(0, at);
        failed.truncate(1);
    }
    if failed.len() <= 1 {
        return failed
            .pop()
            .map(|(_, label, error)| error.detail(format!("in {label}")));
    }
    let (_, _, first) = failed.first()?;
    let shared = failed
        .iter()
        .all(|(_, _, error)| error.help == first.help)
        .then(|| first.help.clone())
        .flatten();
    let named: Vec<Named<'_>> = failed
        .iter()
        .map(|(_, label, error)| Named {
            alone: format!("{label}: {}", error.message),
            label: label.clone(),
            error,
        })
        .collect();
    let mut error = Error::new(
        first.kind,
        format!(
            "{} could not be unpacked",
            units::count(failed.len() as u64, "archive", "archives")
        ),
    );
    error.details = alike(&named, shared.is_some());
    Some(error.help(shared.unwrap_or_else(|| {
        "the other archives unpacked. fix the errors above, then run the same command again".into()
    })))
}

/// unpacks `unpack` from the cache, as [`unpack_all`] runs each one. it also says why a file that
/// decompress was asked of stays as it came.
fn unpack_one(
    cache: &Cache,
    unpack: &Unpack,
    limits: &archive::Limits,
    watch: &dyn Fn(u64) -> bool,
    writers: Option<usize>,
) -> (Result<Option<Unpacked>, Error>, Option<Left>) {
    let tree = unpack.tree.as_ref();
    let Some((packed, name)) = &unpack.decompressed else {
        let unpacked = if unpack.parts.is_empty() {
            let (digest, size) = (&unpack.archive, unpack.size);
            archive::unpack_cached(cache, digest, size, tree, limits, watch, writers)
        } else {
            let parts = &unpack.parts;
            archive::unpack_cached_parts(cache, parts, tree, limits, watch, writers)
        };
        return (unpacked, None);
    };
    let packed = (packed, unpack.size);
    match archive::decompress_cached(cache, packed, name, tree, limits, watch, writers) {
        Ok(Decompressed::Unpacked(unpacked)) => (Ok(Some(unpacked)), None),
        Ok(Decompressed::Left(why)) => (Ok(None), Some(why)),
        Err(err) => (Err(err), None),
    }
}

/// what an archive shows while it unpacks: the bytes read, then, while its files are still being
/// written, a finishing bar with no total, so it never stands full with no time left.
struct Told {
    bar: Bar,
    ticker: Arc<Ticker>,
    label: String,
    size: u64,
    read: Cell<u64>,
}

impl Told {
    fn new(output: &Output, unpack: &Unpack, ticker: Arc<Ticker>) -> Told {
        let bar = output.bar("Unpacking", unpack.label.clone());
        bar.start(Some(unpack.size), 0);
        Told {
            bar,
            ticker,
            label: unpack.label.clone(),
            size: unpack.size,
            read: Cell::new(0),
        }
    }

    /// hears that `now` bytes of the archive were read, `size` once the readers are done.
    fn heard(&self, now: u64) {
        let before = self.read.replace(now);
        let bytes = now.saturating_sub(before);
        self.ticker.advance(bytes);
        if now < self.size {
            self.bar.advance(bytes);
        } else if before < self.size {
            // each call redraws. the verb goes first and the count before the total, so no frame
            // shows a full bar or a count against a total of nothing
            self.bar.message("Finishing", self.label.clone());
            self.bar.start(None, 0);
            self.bar.length(0);
        }
    }
}

/// what `unpack` unpacked to when another run recorded it while this one waited, with every file
/// in the cache. it needs neither its own bytes nor a second unpacking.
fn recorded(cache: &Cache, unpack: &Unpack) -> Option<Unpacked> {
    let (tree, members) = cache.unpacked_with_tree(&unpack.archive, unpack.tree.as_ref())?;
    members
        .iter()
        .all(|member| cache.find(&member.sha256, Some(member.size)).is_some())
        .then(|| Unpacked {
            members,
            tree,
            added: Vec::new(),
            skipped: archive::Skipped::default(),
        })
}

/// drops each archive's own bytes now that its files are in, unless a project here or `current`
/// needs them. a project whose data.toml is gone needs none, and an unreadable one keeps them all.
pub(in crate::cli) fn drop_archives(
    cache: &Cache,
    archives: &[Sha256],
    current: Option<&Lock>,
    threads: Threads,
) {
    // an archive that an earlier run dropped has nothing left to drop, and asking what needs it
    // would read every registered project and look at each member of every archive
    let held: Vec<Sha256> = archives
        .iter()
        .filter(|archive| std::fs::symlink_metadata(cache.object_path(archive)).is_ok())
        .copied()
        .collect();
    if held.is_empty() {
        return;
    }
    let stop = crate::stop::Stop::default();
    let needed = match needed_for_drop(cache, current, &held, threads, &stop) {
        Ok(needed) => needed,
        Err(err) => {
            tracing::debug!(err = %err.message, "kept unpacked archives, since a lock could not be read");
            return;
        }
    };
    for archive in held
        .iter()
        .filter(|archive| !needed.objects.contains(archive))
    {
        // a later run downloads the archive again if it is ever needed, so a failure costs disk
        if let Err(err) = cache.drop_object(archive) {
            tracing::debug!(%err, "could not drop an unpacked archive");
        }
    }
}

impl Loop<'_> {
    /// hints, before anything downloads, that `name` holds tar shards that its `draft` would
    /// unpack. `added` means `add`'s command line, where `--no-extract` keeps them packed too.
    pub(super) fn hint_shards(&self, name: &str, draft: &Draft, added: bool) {
        if !self.context.output.shows_hints() {
            return;
        }
        if let Some(shards) = draft.shards() {
            let keep = if added {
                "--no-extract, or extract = false in data.toml"
            } else {
                "extract = false in data.toml"
            };
            self.context
                .output
                .hint(&shards.hint(name, keep, Some(name)));
        }
    }

    /// learns what every new archive in `drafts` unpacks to, and says which archives stay packed
    /// and how a person can unpack them.
    pub(super) async fn unpack_drafts(
        &self,
        manifest: &Manifest,
        drafts: &mut [Draft],
    ) -> Result<(), Error> {
        let mut slots = Vec::new();
        let mut unpacks = Vec::new();
        for (index, draft) in drafts.iter_mut().enumerate() {
            draft.refuse_names(&self.told)?;
            for (dataset, path, why) in draft.left_packed() {
                self.tell_packed(manifest, dataset, path, &why);
            }
            for (file, unpack) in draft.unknown_archives(&self.cache) {
                slots.push((index, file));
                unpacks.push(unpack);
            }
        }
        let trees = self.unpack(unpacks).await?;
        for ((draft, file), tree) in slots.into_iter().zip(trees) {
            drafts[draft].unpacked(file, tree);
        }
        for draft in drafts.iter() {
            self.tell_unportable(manifest, &draft.foreseen(&self.cache));
        }
        Ok(())
    }

    /// warns once for `locked`, a dataset this run pins, naming its files that windows or a fat
    /// disk cannot store. they stay as they are, since this machine stores them.
    fn tell_unportable(&self, manifest: &Manifest, locked: &Locked) {
        const SHOWN: usize = 3;
        let members = |archive: &Archive<'_>| archive.recorded(&self.cache);
        let unportable = plan::unportable(manifest, locked, &members);
        if unportable.is_empty() {
            return;
        }
        let paths: Vec<&str> = unportable.iter().map(|(path, _)| path.as_str()).collect();
        let listed = units::some_of(&paths, SHOWN);
        let name = &locked.name;
        let said = match paths.len() {
            1 => {
                format!("{name} has a file whose name windows and fat disks cannot store: {listed}")
            }
            count => format!(
                "{name} has {} files whose names windows and fat disks cannot store: {listed}",
                units::grouped(count as u64)
            ),
        };
        // windows refuses to unpack an archive holding one, and no members table changes that
        let unpacked = unportable.iter().any(|(_, unpacked)| *unpacked);
        let listed_too = unportable.iter().any(|(_, unpacked)| !*unpacked);
        let help = match (listed_too, unpacked) {
            (true, false) => {
                "a teammate on windows cannot place them; leave them out with exclude in data.toml if one needs to"
            }
            (false, _) => {
                "a teammate on windows cannot unpack the archive that holds them; keep it packed with extract = false in data.toml if one needs to"
            }
            (true, true) => {
                "a teammate on windows cannot place them: leave out the files the source lists with exclude in data.toml, and keep the archives that hold the rest packed with extract = false, if one needs to"
            }
        };
        self.context
            .output
            .warn_with(Warning::PlaceUnportable, &said, help);
    }

    /// the archives that `placing` puts in the data folder and that stay packed, with their
    /// dataset and why. they are kept packed by name, or named as archives but of a format that
    /// fetchloom does not unpack.
    pub(super) fn packed_in<'l>(
        &self,
        manifest: &Manifest,
        lock: &'l Lock,
        placing: &Placing<'_>,
    ) -> Vec<(&'l str, &'l str, Why)> {
        let mut found = Vec::new();
        for locked in lock
            .datasets
            .iter()
            .filter(|locked| self.scope.includes(&locked.name))
        {
            let paths = locked.files.iter().map(|file| file.path.as_str());
            // a file that decompress left as it came was already reported when it was decompressed
            let archives = draft::archives(paths, locked.extract, false);
            for (at, why) in archives.packed {
                found.push((locked.name.as_str(), &locked.files[at], Some(why)));
            }
            for unit in archives.unpack {
                if let Unit::Whole(at) = unit
                    && locked.files[at].unpacks_to.is_none()
                {
                    found.push((locked.name.as_str(), &locked.files[at], None));
                }
            }
        }
        if found.is_empty() {
            return Vec::new();
        }
        let places: Vec<String> = found
            .iter()
            .map(|(dataset, file, _)| format!("{}/{}", plan::folder(manifest, dataset), file.path))
            .collect();
        let put = placing.puts(&places.iter().map(String::as_str).collect());
        found
            .into_iter()
            .zip(&places)
            .filter(|(_, place)| put.contains(place.as_str()))
            .filter_map(|((dataset, file, why), _)| {
                let why = why.or_else(|| {
                    archive::unsupported(&self.cache, &file.sha256, file.size).map(Why::Bytes)
                })?;
                Some((dataset, file.path.as_str(), why))
            })
            .collect()
    }

    /// says that the archive at `path`, a file of `dataset` that came inside its archive `outer`,
    /// stays packed, and how a person unpacks it beside itself. a run says this once for each.
    pub(super) fn tell_nested(&self, manifest: &Manifest, dataset: &str, path: &str, outer: &str) {
        let folder = format!("{}/", plan::folder(manifest, dataset));
        let inside = path.strip_prefix(&folder).unwrap_or(path);
        if !self.context.output.once(&packed(dataset, inside)) {
            return;
        }
        let here = std::env::current_dir().unwrap_or_else(|_| self.project.root.clone());
        let placed = format!("{}{path}", crate::cli::up_to(&self.project.root, &here));
        let beside = placed
            .rsplit_once('/')
            .map_or_else(String::new, |(folder, _)| format!("{folder}/"));
        self.context.output.warn_with(
            Warning::ArchivePacked,
            &format!(
                "{dataset}/{inside} stays packed: it came inside {outer}, and fetchloom unpacks no archive inside another"
            ),
            &archive::unpack_inner(System::RUNNING, &placed, &beside),
        );
    }

    /// says that the archive at `path` in `dataset` stays packed and why, and how to unpack it
    /// beside itself in the data folder, which git ignores. a run says this once for each.
    pub(super) fn tell_packed(&self, manifest: &Manifest, dataset: &str, path: &str, why: &Why) {
        if !self.context.output.once(&packed(dataset, path)) {
            return;
        }
        let here = std::env::current_dir().unwrap_or_else(|_| self.project.root.clone());
        let up = crate::cli::up_to(&self.project.root, &here);
        let placed = format!("{up}{}/{path}", plan::folder(manifest, dataset));
        let beside = placed
            .rsplit_once('/')
            .map_or_else(String::new, |(folder, _)| format!("{folder}/"));
        let stop = "extract = false";
        let (said, help) = match why {
            Why::Format(format) => (
                format!("{dataset}/{path} stays packed, since fetchloom does not unpack {format}"),
                archive::unpack_elsewhere(System::RUNNING, &placed, &beside, stop),
            ),
            Why::Bytes(format) => (
                format!(
                    "{dataset}/{path} stays packed: its bytes are a {format}, which fetchloom does not unpack"
                ),
                archive::unpack_elsewhere(System::RUNNING, &placed, &beside, stop),
            ),
            Why::Volumes {
                format: "rar",
                count,
            } => (
                format!(
                    "{dataset}/{path} stays packed with {} of its rar, since fetchloom does not unpack rar",
                    units::count(*count as u64 - 1, "other volume", "other volumes")
                ),
                archive::unpack_elsewhere(System::RUNNING, &placed, &beside, stop),
            ),
            Why::Volumes { count, .. } => (
                format!(
                    "{dataset}/{path} stays packed with {} it spans, since fetchloom does not unpack a zip spanned over several files",
                    units::count(*count as u64 - 1, "other file", "other files")
                ),
                archive::join_elsewhere(System::RUNNING, &placed, &beside, stop),
            ),
            Why::Missing(missing) => (
                format!(
                    "{dataset}/{missing} is missing, so the parts of {} stay as they are",
                    parts::whole(missing).unwrap_or(missing)
                ),
                "fetchloom joins a split archive only from every one of its parts: check that select and exclude keep them all, or ask the dataset's authors for the missing one".to_owned(),
            ),
        };
        self.context
            .output
            .warn_with(Warning::ArchivePacked, &said, &help);
    }

    /// learns from the cache what every archive of `pinned`, imports pinned whole, unpacks to, and
    /// says which stay packed. an archive the cache lacks was imported elsewhere, since no link
    /// fetches it.
    pub(super) async fn unpack_pinned(
        &self,
        manifest: &Manifest,
        pinned: &mut [Locked],
    ) -> Result<(), Error> {
        let mut slots = Vec::new();
        let mut unpacks = Vec::new();
        for (index, locked) in pinned.iter_mut().enumerate() {
            let found = draft::archives(
                locked.files.iter().map(|file| file.path.as_str()),
                locked.extract,
                locked.decompress,
            );
            if let Some((_, why)) = found.refused.first() {
                let patterns = crate::plan::Patterns::InDataToml;
                return Err(draft::refused_name(&locked.name, why.clone(), patterns));
            }
            for (at, why) in &found.packed {
                self.tell_packed(manifest, &locked.name, &locked.files[*at].path, why);
            }
            for unit in found.unpack {
                let at = unit.first();
                if locked.files[at].unpacks_to.is_some() {
                    continue;
                }
                let key = unit.key(&locked.files, |file| Some((file.sha256, file.size)));
                if let Some(tree) = key.and_then(|key| self.cache.unpacked_tree(&key)) {
                    locked.files[at].unpacks_to = Some(tree);
                    continue;
                }
                let lacks = |index: &usize| {
                    let file = &locked.files[*index];
                    self.cache.find(&file.sha256, Some(file.size)).is_none()
                };
                if unit.files().iter().any(lacks) {
                    return Err(local::imported_elsewhere(
                        &locked.name,
                        &plan::folder(manifest, &locked.name),
                        false,
                    ));
                }
                let label = format!("{}/{}", locked.name, locked.files[at].path);
                let file = &locked.files[at];
                slots.push((index, at));
                unpacks.push(match &unit {
                    Unit::Whole(_) => Unpack::whole(file.sha256, file.size, label, None),
                    Unit::Decompressed(_, name) => {
                        Unpack::decompressed(file.sha256, file.size, name.clone(), label, None)
                    }
                    Unit::Split(set) => {
                        let parts = set.iter().map(|index| {
                            let part = &locked.files[*index];
                            (part.sha256, part.size)
                        });
                        Unpack::split(parts.collect(), label, None)
                    }
                });
            }
        }
        let trees = self.unpack(unpacks).await?;
        for ((index, at), tree) in slots.into_iter().zip(trees) {
            pinned[index].files[at].unpacks_to = tree;
        }
        for locked in pinned.iter() {
            self.tell_unportable(manifest, locked);
        }
        Ok(())
    }

    /// unpacks archives that the cache holds, remembers their bytes for [`Loop::drop_unpacked`],
    /// and says each one's tree hash, or none for a file whose bytes are no archive after all.
    async fn unpack(&self, archives: Vec<Unpack>) -> Result<Vec<Option<Sha256>>, Error> {
        let (trees, failed) = self.unpack_noting(archives).await?;
        match unpacks_failed(failed) {
            Some(error) => Err(error),
            None => Ok(trees),
        }
    }

    /// [`Loop::unpack`], giving every unpacking that failed beside the others' trees, instead of
    /// one error for them.
    async fn unpack_noting(
        &self,
        archives: Vec<Unpack>,
    ) -> Result<(Vec<Option<Sha256>>, Vec<Failed>), Error> {
        // most syncs unpack nothing, and need no progress ticker for it
        if archives.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let objects: Vec<Vec<Sha256>> = archives.iter().map(Unpack::objects).collect();
        // the batch waits on the heap, so the run's own future, which holds every step before it,
        // stays small
        let (unpacked, failed) =
            Box::pin(unpack_batch(self.context, &self.cache, archives)).await?;
        let mut done = self.unpacked.lock().unwrap_or_else(PoisonError::into_inner);
        let trees = objects
            .into_iter()
            .zip(unpacked)
            .map(|(objects, unpacked)| {
                unpacked.map(|unpacked| {
                    done.extend(objects);
                    unpacked.tree
                })
            })
            .collect();
        Ok((trees, failed))
    }

    /// unpacks the pinned archives whose files this machine lacks, downloading what the cache
    /// lacks, and checks each against the lock. an archive that differs is hashed first, so
    /// changed bytes download again. only an intact archive that unpacks to other files is an
    /// error.
    pub(super) async fn unpack_locked(
        &self,
        manifest: &Manifest,
        lock: &Lock,
        archives: &[(String, Archive<'_>)],
    ) -> Result<(), Error> {
        let intact = |dataset: &str, archive: &Archive<'_>| {
            let mut whole = true;
            for file in archive.files() {
                let checked = self.cache.verify(&file.sha256).map_err(|err| {
                    Error::io(
                        format_args!("could not check {dataset}/{}", file.path),
                        &err,
                    )
                })?;
                if !checked {
                    self.context.output.warn(
                        Warning::CacheChanged,
                        &format!(
                            "{dataset}/{} changed in the cache, so it is downloaded again",
                            file.path
                        ),
                    );
                }
                whole &= checked;
            }
            Ok::<bool, Error>(whole)
        };
        let checked = match self.unpack_checked(manifest, lock, archives).await {
            Err(error) if error.kind == Kind::SourceInvalid => {
                // a checksum can fail before a tree exists to compare with the lock
                let mut changed = false;
                for (dataset, archive) in archives {
                    changed |= !intact(dataset, archive)?;
                }
                if !changed {
                    return Err(error);
                }
                self.unpack_checked(manifest, lock, archives).await?
            }
            result => result?,
        };
        let mut damaged = Vec::new();
        for (dataset, archive) in checked {
            if intact(&dataset, &archive)? {
                return Err(other_files(&dataset, archive.file));
            }
            damaged.push((dataset, archive));
        }
        match self.unpack_checked(manifest, lock, &damaged).await?.first() {
            Some((dataset, archive)) => Err(other_files(dataset, archive.file)),
            None => Ok(()),
        }
    }

    /// downloads the archives' files that the cache lacks, unpacks every archive, and returns the
    /// archives that unpacked to other files than the lock says.
    async fn unpack_checked<'f>(
        &self,
        manifest: &Manifest,
        lock: &Lock,
        archives: &[(String, Archive<'f>)],
    ) -> Result<Vec<(String, Archive<'f>)>, Error> {
        if archives.is_empty() {
            return Ok(Vec::new());
        }
        let lacking = || {
            archives.iter().flat_map(|(dataset, archive)| {
                let files = archive.files().into_iter();
                files
                    .filter(|file| self.cache.find(&file.sha256, Some(file.size)).is_none())
                    .map(move |file| (dataset, file))
            })
        };
        // this comes before any link is read, so an archive that cannot be followed stops no mirror
        let folder = super::fetch::data_folder::DataFolder::default();
        super::fetch::mirrors::fill(self.context, &self.net, &self.cache, &folder, || {
            lacking()
                .map(|(dataset, file)| crate::mirror::Wanted {
                    digest: file.sha256,
                    size: file.size,
                    label: format!("{dataset}/{}", file.path),
                    link: (!file.url.is_empty()).then(|| file.url.clone()),
                })
                .collect()
        })
        .await
        .map_err(|error| self.as_left(error))?;
        let lacked: Vec<(&str, &LockedFile)> = lacking()
            .map(|(dataset, file)| (dataset.as_str(), file))
            .collect();
        self.refuse_unfetchable(manifest, &lacked)?;
        let jobs = lacking()
            .map(|(dataset, file)| job(manifest, lock, dataset, file))
            .collect::<Result<Vec<_>, _>>()?;
        if unpacks_early(jobs.len()) {
            return Box::pin(self.unpacked_early(archives, jobs)).await;
        }
        let downloaded = self.download(jobs).await;
        // an archive that came is unpacked though another failed, so its dataset can be placed
        let came: Vec<&(String, Archive<'f>)> = if downloaded.is_ok() {
            archives.iter().collect()
        } else {
            archives
                .iter()
                .filter(|(_, archive)| {
                    archive
                        .files()
                        .into_iter()
                        .all(|file| self.cache.find(&file.sha256, Some(file.size)).is_some())
                })
                .collect()
        };
        let unpacks = came
            .iter()
            .map(|(dataset, archive)| {
                Unpack::pinned(archive, format!("{dataset}/{}", archive.file.path))
            })
            .collect();
        let trees = self.unpack(unpacks).await?;
        downloaded?;
        Ok(came
            .into_iter()
            .zip(trees)
            .filter(|((_, archive), tree)| *tree != archive.file.unpacks_to)
            .map(|(archive, _)| archive.clone())
            .collect())
    }

    /// [`Loop::unpack_checked`] after its downloads begin. `jobs` are the files that `archives`
    /// lack, few enough to unpack early. each archive unpacks as soon as all its files are in the
    /// cache, a few at once on one share of the machine, while the rest download. as when they
    /// unpack after the downloads, an archive that came unpacks even if another failed to download
    /// or unpack, what unpacked is remembered for dropping its bytes, and the error naming every
    /// unpacking that failed goes before a download's.
    async fn unpacked_early<'f>(
        &self,
        archives: &[(String, Archive<'f>)],
        jobs: Vec<Job>,
    ) -> Result<Vec<(String, Archive<'f>)>, Error> {
        tracing::debug!("archives unpack as their downloads end");
        let held = |at: usize| self.holds_all(&archives[at].1);
        let unpack = |at: usize| unpack_of(&archives[at]);
        let (owners, left) = waits(archives, jobs.iter().map(|job| job.fetch.expect.sha256));
        let (sender, arriving) = tokio::sync::mpsc::unbounded_channel();
        let state: std::sync::Mutex<Arrivals> =
            std::sync::Mutex::new((left, vec![false; archives.len()], Some(sender)));
        // sends archive `at` to be unpacked, once, when all its files are in the cache
        let offer = |state: &mut Arrivals, at: usize| {
            if !state.1[at]
                && held(at)
                && let Some(sender) = &state.2
                && sender.send((at, unpack(at))).is_ok()
            {
                state.1[at] = true;
            }
        };
        {
            let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
            for at in 0..archives.len() {
                if state.0[at] == 0 {
                    offer(&mut state, at);
                }
            }
        }
        let ended = |index: usize| {
            let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
            for &at in &owners[index] {
                state.0[at] = state.0[at].saturating_sub(1);
                if state.0[at] == 0 {
                    offer(&mut state, at);
                }
            }
        };
        let downloading = async {
            let downloaded = self.download_telling(jobs, &ended).await;
            // the channel closes once the downloads end, which ends the unpacking below
            state.lock().unwrap_or_else(PoisonError::into_inner).2 = None;
            downloaded
        };
        let what = match archives {
            [(dataset, only)] => format!("{dataset}/{}", only.file.path),
            _ => units::count(archives.len() as u64, "archive", "archives"),
        };
        let sizes = (0..archives.len()).map(|at| unpack(at).size).collect();
        let unpacking = unpack_arriving(
            self.context,
            &self.cache,
            arriving,
            archives.len(),
            (what, sizes),
        );
        let (downloaded, early) = tokio::join!(downloading, unpacking);
        let sent = std::mem::take(&mut state.lock().unwrap_or_else(PoisonError::into_inner).1);
        self.early_ended(archives, (downloaded.map(drop), early), &sent)
            .await
    }

    /// what [`Loop::unpacked_early`] makes of its ended downloads and early unpackings, `ended`,
    /// with the archives that went to be unpacked, `sent`. the archives that came and never went
    /// unpack now. the error naming every unpacking that failed goes first, then a download's.
    /// the archives that unpacked to other files than the lock says come back.
    async fn early_ended<'f>(
        &self,
        archives: &[(String, Archive<'f>)],
        (downloaded, early): (Result<(), Error>, Result<Noted, Error>),
        sent: &[bool],
    ) -> Result<Vec<(String, Archive<'f>)>, Error> {
        // an archive that came is unpacked though another failed, so its dataset can be placed
        let came: Vec<usize> = (0..archives.len())
            .filter(|at| downloaded.is_ok() || self.holds_all(&archives[*at].1))
            .collect();
        let (early, mut failed) = early?;
        let rest: Vec<usize> = came.iter().copied().filter(|at| !sent[*at]).collect();
        let unpacks = rest.iter().map(|at| unpack_of(&archives[*at])).collect();
        let (late, late_failed) = self.unpack_noting(unpacks).await?;
        let late_failed = late_failed
            .into_iter()
            .map(|(index, label, error)| (rest[index], label, error));
        failed.extend(late_failed);
        let mut trees: Vec<Option<Sha256>> = vec![None; archives.len()];
        {
            let mut done = self.unpacked.lock().unwrap_or_else(PoisonError::into_inner);
            for (at, unpacked) in early.into_iter().enumerate() {
                if let Some(unpacked) = unpacked {
                    done.extend(unpack_of(&archives[at]).objects());
                    trees[at] = Some(unpacked.tree);
                }
            }
        }
        if let Some(error) = unpacks_failed(failed) {
            return Err(error);
        }
        downloaded?;
        for (at, tree) in rest.into_iter().zip(late) {
            trees[at] = tree;
        }
        Ok(came
            .into_iter()
            .filter(|at| trees[*at] != archives[*at].1.file.unpacks_to)
            .map(|at| archives[at].clone())
            .collect())
    }

    /// whether the cache holds every file of `archive`.
    fn holds_all(&self, archive: &Archive<'_>) -> bool {
        archive
            .files()
            .into_iter()
            .all(|file| self.cache.find(&file.sha256, Some(file.size)).is_some())
    }

    /// drops archives whose members are now cached, including each part of a split one and
    /// records reused after a failed run, unless something here still needs their packed bytes.
    pub(in crate::cli) fn drop_unpacked(&self, lock: &Lock) {
        let mut unpacked =
            std::mem::take(&mut *self.unpacked.lock().unwrap_or_else(PoisonError::into_inner));
        for dataset in &lock.datasets {
            for pinned in archives::pinned(&dataset.files) {
                if let archives::Pinned::Archive(archive) = pinned {
                    unpacked.extend(archive.files().into_iter().map(|file| file.sha256));
                }
            }
        }
        unpacked.sort_unstable();
        unpacked.dedup();
        drop_archives(&self.cache, &unpacked, Some(lock), self.context.threads);
    }
}

/// the key that a run reports once, as [`Output::once`] keeps it, saying that the archive at
/// `path` in `dataset`, its path in the dataset's folder, stays packed.
fn packed(dataset: &str, path: &str) -> String {
    format!("packed {dataset}/{path}")
}

/// an intact archive that unpacks to other files than data.lock says, as an archive pinned by
/// another version of fetchloom can.
fn other_files(dataset: &str, file: &LockedFile) -> Error {
    Error::new(
        Kind::IntegrityMismatch,
        format!(
            "{dataset}/{} unpacked to other files than data.lock says",
            file.path
        ),
    )
    .help(format!(
        "data.lock may come from another version of fetchloom. if what this one unpacks is intended, run `{}`",
        crate::suggested::command(&format!("lock --upgrade {dataset}"))
    ))
}

/// says that the file `label`, which its dataset decompresses, stays as it came, and why.
fn tell_left(output: &Output, label: &str, why: Left) {
    match why {
        Left::Tar => output.warn(
            Warning::ArchivePacked,
            &format!(
                "{label} stays packed: it is a compressed tar, which only extract unpacks, and only by a name that says so, as .tar.gz does"
            ),
        ),
        Left::Plain => output.warn(
            Warning::ArchiveUnreadable,
            &format!("{label} is not compressed as its name says, so it stays as it is"),
        ),
    }
}

/// says that the lone part `label` stays packed, as its bytes are no archive on their own.
fn tell_lone(output: &Output, label: &str) {
    output.warn_with(
        Warning::ArchivePacked,
        &format!("{label} stays packed, since it does not unpack on its own"),
        "it may be the first part of an archive split into several files, which fetchloom joins only inside one dataset, such as a folder or a record that lists every part",
    );
}

/// says what `label` unpacked to, and what it held that a system writes by itself. that part was
/// left out, as a folder import leaves it out.
fn tell_unpacked(output: &Output, label: &str, unpacked: &Unpacked, elapsed: Duration) {
    let bytes: u64 = unpacked.members.iter().map(|member| member.size).sum();
    output.step(
        "Unpacked",
        &format!(
            "{label} · {} · {} in {}",
            units::count(unpacked.members.len() as u64, "file", "files"),
            units::size(bytes),
            units::duration(elapsed)
        ),
    );
    let skipped = &unpacked.skipped;
    if let Some(first) = &skipped.first {
        let said = match skipped.files {
            1 => format!("{first} in {label}, which the system makes"),
            files => format!(
                "{first} and {} more the system makes in {label}",
                units::grouped(files - 1)
            ),
        };
        output.step("Skipped", &said);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::digest;
    use crate::net::Offline;
    use crate::output::{Level, Style};
    use crate::project::Project;
    use crate::project::lock::Locked;
    use crate::test_support::block_on;
    use crate::test_support::store;

    fn context() -> Context {
        let mut context = Context::new(Output::new(
            Style {
                color: false,
                unicode: false,
                interactive: false,
                watched: false,
                links: false,
                accessible: false,
            },
            Level::Quiet,
            false,
            false,
        ));
        context.offline = Offline::Flag;
        context.threads = crate::threads::Threads::read(&|_| Some("1".into())).unwrap();
        context
    }

    fn tar(bytes: &[u8]) -> Vec<u8> {
        let mut builder = ::tar::Builder::new(Vec::new());
        let mut header = ::tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "member.txt", bytes)
            .unwrap();
        builder.into_inner().unwrap()
    }

    fn lock_for(file: LockedFile) -> Lock {
        Lock {
            datasets: vec![Locked {
                name: "set".to_owned(),
                reference: "https://example.org/set.tar".to_owned(),
                spec: String::new(),
                at: None,
                extract: true,
                decompress: false,
                web_page: false,
                resolved: "https://example.org/set.tar".to_owned(),
                title: None,
                license: None,
                doi: None,
                access: crate::source::Access::Unknown,
                timestamp: "2026-01-01T00:00:00Z".to_owned(),
                files: vec![file],
            }],
            ..Lock::default()
        }
    }

    /// each job waits on the archives holding its file, found through one index. a file that two
    /// archives share holds both back, a split archive waits on each of its parts, and a job that
    /// no archive holds waits for none.
    #[test]
    fn each_job_waits_on_the_archives_holding_its_file() {
        let file = |path: &str, bytes: &[u8]| {
            crate::cli::project::tests::pinned_file(path, "https://example.com/file", bytes)
        };
        let (x, y, z) = (
            file("x.zip", b"x"),
            file("y.zip.001", b"y"),
            file("y.zip.002", b"z"),
        );
        let one = |file| Archive {
            file,
            parts: Vec::new(),
        };
        let archives = [
            ("a".to_owned(), one(&x)),
            (
                "b".to_owned(),
                Archive {
                    file: &y,
                    parts: vec![&y, &z],
                },
            ),
            ("c".to_owned(), one(&x)),
        ];
        let digests = [Some(x.sha256), Some(z.sha256), None, Some(y.sha256)];
        let (owners, left) = waits(&archives, digests.into_iter());
        assert_eq!(owners, [vec![0, 2], vec![1], vec![], vec![1]]);
        assert_eq!(left, [1, 2, 1]);
    }

    /// archives unpack as their downloads end in a sync of one up to as many downloads as are
    /// flushed alone. a larger sync, whose batch may name its downloads only as it ends, builds no
    /// waits.
    #[test]
    fn only_a_sync_of_a_few_downloads_unpacks_early() {
        let alone = crate::volume::MOST_FLUSHED_ALONE;
        let early = [0, 1, alone, alone + 1, 100_000].map(unpacks_early);
        assert_eq!(early, [false, true, true, false, false]);
    }

    /// a test's `FETCHLOOM_TEST_UNPACKED_EARLY` lowers the bound on unpacking early, to 0 for the
    /// path of a sync of many downloads, and never raises it past the count flushed alone.
    #[test]
    fn a_test_lowers_the_early_bound_and_never_raises_it() {
        let alone = crate::volume::MOST_FLUSHED_ALONE;
        let asked = [
            None,
            Some(0),
            Some(1),
            Some(alone),
            Some(alone + 1),
            Some(100_000),
        ];
        assert_eq!(asked.map(lowered), [alone, 0, 1, alone, alone, alone]);
    }

    /// a batch's one failed unpacking is its own error, in its archive. several failures are one
    /// error, of the first's kind in the batch's order, that names each, whatever order they ended
    /// in. a stop among them is the error.
    #[test]
    fn failed_unpackings_are_each_named_and_a_stop_is_the_error() {
        let failed = |index: usize, label: &str, kind: Kind, message: &str| {
            (index, label.to_owned(), Error::new(kind, message))
        };
        assert!(unpacks_failed(Vec::new()).is_none());
        let one = unpacks_failed(vec![failed(1, "b/b.zip", Kind::SourceInvalid, "damaged")]);
        let one = one.unwrap();
        assert_eq!(
            (one.kind, one.message.as_str()),
            (Kind::SourceInvalid, "damaged")
        );
        assert_eq!(one.details, ["in b/b.zip"]);
        let two = unpacks_failed(vec![
            failed(2, "c/c.zip", Kind::LocalIo, "the disk is full"),
            failed(0, "a/a.zip", Kind::SourceInvalid, "damaged"),
        ])
        .unwrap();
        assert_eq!(two.kind, Kind::SourceInvalid);
        assert_eq!(two.message, "2 archives could not be unpacked");
        assert_eq!(
            two.details,
            ["a/a.zip: damaged", "c/c.zip: the disk is full"]
        );
        let stopped = unpacks_failed(vec![
            failed(0, "a/a.zip", Kind::SourceInvalid, "damaged"),
            failed(1, "b/b.zip", Kind::Interrupted, "stopped"),
        ])
        .unwrap();
        assert_eq!(
            (stopped.kind, stopped.message.as_str()),
            (Kind::Interrupted, "stopped")
        );
    }

    /// once the readers are done the bar fills toward nothing, so it never stands full with no time
    /// left, and it stays so until the files are in the cache.
    #[test]
    fn a_bar_read_to_its_end_is_finishing_until_the_files_are_in() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let output = Output::new(
            Style {
                color: false,
                unicode: false,
                interactive: true,
                watched: false,
                links: false,
                accessible: false,
            },
            Level::Normal,
            false,
            false,
        );
        // larger than one read, so the bar hears the archive part way first
        let member = b"0123456789abcdef".repeat(40_000);
        let stored = store(&cache, &tar(&member));
        let unpack = Unpack::whole(stored.digest, stored.size, "set/set.tar".to_owned(), None);
        let ticker = Arc::new(output.ticker("Unpacking", unpack.label.clone(), [None]));
        let told = Told::new(&output, &unpack, ticker);
        let in_cache = || {
            cache
                .find(&digest::sha256(&member), Some(member.len() as u64))
                .is_some()
        };
        let heard = std::cell::RefCell::new(Vec::new());
        let watch = |now: u64| {
            told.heard(now);
            heard.borrow_mut().push((now, told.bar.total(), in_cache()));
            false
        };
        let unpacked = archive::unpack_cached(
            &cache,
            &stored.digest,
            stored.size,
            None,
            &crate::archive::Limits::default(),
            &watch,
            Some(2),
        )
        .unwrap()
        .unwrap();
        let heard = heard.into_inner();
        assert!(
            heard
                .iter()
                .any(|&(now, total, _)| now < stored.size && total == Some(stored.size)),
            "{heard:?}"
        );
        assert_eq!(heard.last(), Some(&(stored.size, Some(0), false)));
        assert!(in_cache());
        assert_eq!(unpacked.members.len(), 1);
        assert_eq!(told.bar.total(), Some(0));
        assert_eq!(told.bar.told().as_deref(), Some("set/set.tar"));
    }

    #[test]
    fn mixed_batches_keep_input_order_and_store_only_real_archive_members() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let context = context();
        let plain = store(&cache, b"not an archive");
        let first = store(&cache, &tar(b"first"));
        let second = store(&cache, &tar(b"second"));
        let archives = [
            ("plain.zip", &plain),
            ("first.tar", &first),
            ("second.tar", &second),
        ]
        .into_iter()
        .map(|(label, stored)| Unpack::whole(stored.digest, stored.size, label.to_owned(), None))
        .collect();
        let unpacked = block_on(unpack_all(&context, &cache, archives)).unwrap();
        assert_eq!(unpacked.len(), 3);
        assert!(unpacked[0].is_none());
        for (index, bytes) in [(1, b"first".as_slice()), (2, b"second")] {
            let unpacked = unpacked[index].as_ref().unwrap();
            assert_eq!(unpacked.members.len(), 1);
            assert_eq!(unpacked.members[0].path, "member.txt");
            assert_eq!(unpacked.members[0].sha256, digest::sha256(bytes));
            assert_eq!(
                std::fs::read(cache.object_path(&unpacked.members[0].sha256)).unwrap(),
                bytes
            );
        }
        assert_eq!(context.work.counts().objects_written, 2);
        assert!(cache.unpacked(&plain.digest, None).is_none());
        assert_eq!(
            cache.unpacked(&first.digest, None).unwrap()[0].sha256,
            digest::sha256(b"first")
        );
    }

    /// a first part alone may be only the start of an archive whose other parts are elsewhere.
    /// parts together that do not unpack are a damaged archive, as one file would be.
    #[test]
    fn a_lone_first_part_that_does_not_unpack_stays_packed() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let whole = tar(&b"a member much longer than one tar block, ".repeat(64));
        let half = store(&cache, &whole[..whole.len() / 2]);
        let first = (half.digest, half.size);
        let lone = Unpack::split(vec![first], "set/set.tar.001".to_owned(), None);
        let unpacked = block_on(unpack_all(&context(), &cache, vec![lone])).unwrap();
        assert!(unpacked[0].is_none(), "stays packed");
        let wrong = store(&cache, b"not the rest of it");
        let parts = vec![first, (wrong.digest, wrong.size)];
        let two = Unpack::split(parts, "set/set.tar.001".to_owned(), None);
        let error = block_on(unpack_all(&context(), &cache, vec![two])).unwrap_err();
        assert_eq!(error.kind, Kind::SourceInvalid, "{}", error.message);
        let pinned = Unpack::split(vec![first], "set/set.tar.001".to_owned(), Some(half.digest));
        let error = block_on(unpack_all(&context(), &cache, vec![pinned])).unwrap_err();
        assert_eq!(error.kind, Kind::SourceInvalid, "a pinned tree must unpack");
    }

    #[test]
    fn an_archive_unpacked_meanwhile_is_not_unpacked_again() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let stored = store(&cache, &tar(b"member"));
        let unpack = || Unpack::whole(stored.digest, stored.size, "set/set.tar".to_owned(), None);
        // another run unpacks the archive, then drops its bytes as a sync does once its files
        // are in, while this run waits for the download
        let theirs = block_on(unpack_all(&context(), &cache, vec![unpack()])).unwrap();
        let theirs = theirs[0].as_ref().unwrap();
        drop_archives(
            &cache,
            &[stored.digest],
            Some(&Lock::default()),
            Threads::default(),
        );
        assert!(cache.find(&stored.digest, None).is_none());
        let context = context();
        let ours = block_on(unpack_all(&context, &cache, vec![unpack()])).unwrap();
        let ours = ours[0].as_ref().unwrap();
        assert_eq!(ours.tree, theirs.tree);
        assert_eq!(ours.members.len(), 1);
        assert_eq!(ours.members[0].sha256, digest::sha256(b"member"));
        assert_eq!(ours.added, Vec::new());
        assert_eq!(context.work.counts().objects_written, 0);
    }

    #[test]
    fn a_missing_archive_reports_which_batch_item_failed() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let context = context();
        let error = block_on(unpack_all(
            &context,
            &cache,
            vec![Unpack::whole(
                digest::sha256(b"missing"),
                7,
                "set/missing.tar".to_owned(),
                None,
            )],
        ))
        .unwrap_err();
        assert_eq!(error.kind, Kind::LocalIo);
        assert_eq!(error.details, ["in set/missing.tar"]);
        assert!(error.help.unwrap().contains("download"));
        assert_eq!(context.work.counts().objects_written, 0);
    }

    #[test]
    fn intact_archives_with_a_different_pinned_tree_require_an_explicit_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        let project = Project::at(dir.path().to_path_buf());
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let stored = store(&cache, &tar(b"actual member"));
        let lock = lock_for(LockedFile {
            path: "set.tar".to_owned(),
            size: stored.size,
            sha256: stored.digest,
            md5: None,
            url: "https://example.org/set.tar".to_owned(),
            unpacks_to: Some(digest::sha256(b"a different tree")),
        });
        let context = context();
        let runner = Loop::new(&context, &project, Arc::new(context.net()), cache);
        let error = block_on(runner.unpack_locked(
            &Manifest::parse("").unwrap(),
            &lock,
            &archives::of(&lock, vec![("set".to_owned(), &lock.datasets[0].files[0])]),
        ))
        .unwrap_err();
        assert_eq!(error.kind, Kind::IntegrityMismatch);
        assert!(error.message.contains("set/set.tar"));
        assert!(error.help.unwrap().contains("lock --upgrade set"));
        assert!(runner.cache.verify(&stored.digest).unwrap());
        assert!(runner.cache.unpacked(&stored.digest, None).is_none());
        assert_eq!(context.work.counts().requests, 0);
    }

    #[test]
    fn dropping_archives_keeps_bytes_needed_by_the_current_lock() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let kept = store(&cache, b"still needed as a file");
        let removed = store(&cache, b"already unpacked");
        let lock = lock_for(LockedFile {
            path: "set.tar".to_owned(),
            size: kept.size,
            sha256: kept.digest,
            md5: None,
            url: "https://example.org/set.tar".to_owned(),
            unpacks_to: None,
        });
        drop_archives(
            &cache,
            &[kept.digest, removed.digest],
            Some(&lock),
            Threads::default(),
        );
        assert_eq!(
            std::fs::read(cache.object_path(&kept.digest)).unwrap(),
            b"still needed as a file"
        );
        assert!(cache.find(&removed.digest, None).is_none());
        drop_archives(
            &cache,
            &[kept.digest],
            Some(&Lock::default()),
            Threads::default(),
        );
        assert!(cache.find(&kept.digest, None).is_none());
    }

    #[test]
    fn an_unreadable_registered_lock_keeps_all_unpacked_archives() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let root = dir.path().join("project");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("data.toml"), b"").unwrap();
        std::fs::write(root.join("data.lock"), b"not a lock").unwrap();
        cache.register(&root).unwrap();
        let archive = store(&cache, b"keep me until the lock can be read");
        drop_archives(&cache, &[archive.digest], None, Threads::default());
        assert_eq!(
            std::fs::read(cache.object_path(&archive.digest)).unwrap(),
            b"keep me until the lock can be read"
        );
        // a data.toml that is there but cannot be read is not a missing one
        std::fs::remove_file(root.join("data.lock")).unwrap();
        std::fs::remove_file(root.join("data.toml")).unwrap();
        std::fs::create_dir(root.join("data.toml")).unwrap();
        drop_archives(&cache, &[archive.digest], None, Threads::default());
        assert!(cache.find(&archive.digest, None).is_some());
    }

    /// archives that an earlier run dropped leave nothing to drop, so asking about them reads no
    /// registered project. an archive that the cache still holds is asked about once and dropped.
    #[test]
    fn dropping_archives_already_gone_reads_no_project() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let root = dir.path().join("project");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("data.toml"), b"").unwrap();
        cache.register(&root).unwrap();
        let gone = digest::sha256(b"dropped by an earlier run");
        let before = crate::project::manifest::tests::reads();
        drop_archives(&cache, &[gone], None, Threads::default());
        assert_eq!(crate::project::manifest::tests::reads() - before, 0);
        let held = store(&cache, b"unpacked by this run");
        drop_archives(&cache, &[gone, held.digest], None, Threads::default());
        assert_eq!(crate::project::manifest::tests::reads() - before, 1);
        assert!(cache.find(&held.digest, None).is_none());
    }

    /// gc forgets a registered project whose data.toml is gone and frees what it alone needed,
    /// so an unpack keeps nothing for it either. only gc forgets the project itself.
    #[test]
    fn a_project_whose_data_toml_is_gone_keeps_no_unpacked_archive() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let root = dir.path().join("deleted");
        std::fs::create_dir(&root).unwrap();
        cache.register(&root).unwrap();
        let archive = store(&cache, b"nobody needs me packed");
        drop_archives(&cache, &[archive.digest], None, Threads::default());
        assert!(cache.find(&archive.digest, None).is_none());
        let registered = cache.registered_projects(&crate::stop::Stop::default());
        assert_eq!(registered.unwrap().len(), 1);
    }

    #[test]
    fn intact_damaged_archives_preserve_the_source_error() {
        let dir = tempfile::tempdir().unwrap();
        let project = Project::at(dir.path().to_path_buf());
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let stored = store(&cache, b"PK\x03\x04broken");
        let lock = lock_for(LockedFile {
            path: "set.zip".to_owned(),
            size: stored.size,
            sha256: stored.digest,
            md5: None,
            url: "https://example.org/set.zip".to_owned(),
            unpacks_to: Some(digest::sha256(b"a pinned tree")),
        });
        let context = context();
        let runner = Loop::new(&context, &project, Arc::new(context.net()), cache);
        let error = block_on(runner.unpack_locked(
            &Manifest::parse("").unwrap(),
            &lock,
            &archives::of(&lock, vec![("set".to_owned(), &lock.datasets[0].files[0])]),
        ))
        .unwrap_err();
        assert_eq!(error.kind, Kind::SourceInvalid);
        assert!(error.message.contains("cut short"), "{}", error.message);
        assert!(runner.cache.changed().is_empty());
        assert_eq!(context.work.counts().requests, 0);
    }
}
