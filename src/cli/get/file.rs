//! `get -o <file>` writes the one file a link resolves to, at exactly that path, writable and
//! never unpacked from an archive. with `--decompress` it writes the file a single compressed
//! file holds. the file takes its name only once its bytes are checked, never over another file
//! unless `--force`. bytes this run downloaded or decompressed leave the cache unless a project
//! needs them.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use super::super::Context;
use super::super::args::Get;
use super::super::fetch;
use super::super::sync::unpack::{Unpack, unpack_all};
use super::{
    Done, Expected, Got, Written, approve, folder_for, matches_sha256, one_file, tell_fetched, vet,
};
use crate::archive::{self, Packed};
use crate::cache::{Cache, Claim, Partial, UrlRecord, decompressed_key};
use crate::digest::{Block, Sha256};
use crate::error::{Error, Kind};
use crate::net::{Fetched, Net, Origin};
use crate::output::Warning;
use crate::place::{Method, Order, Placer};
use crate::source::{Listing, Parsed, Reference, Remote};
use crate::stop::Stop;
use crate::suggested::shell_word;
use crate::threads::Threads;
use crate::volume::Volume;
use crate::work::Work;

/// refuses an `-o` that cannot name the one file to write, before any request: stdout, several
/// links or a list, a folder, a name no disk here can store, or a path beneath a file.
pub(super) fn usage(path: &Path, links: &[String], listed: bool) -> Result<(), Error> {
    if path == Path::new("-") {
        return Err(Error::new(
            Kind::Usage,
            "get checks a file before it appears, so -o cannot be - for stdout",
        )
        .help("give -o a file name, then read that file; get prints its path"));
    }
    if listed || links.len() > 1 {
        let several = if listed {
            "reads its links from a list".to_owned()
        } else {
            format!("has {} links", crate::units::grouped(links.len() as u64))
        };
        return Err(Error::new(
            Kind::Usage,
            format!("-o writes one file, and this get {several}"),
        )
        .help("use --dir <folder> instead, which gets a folder of its own for each link"));
    }
    let shown = path.display();
    let last = path.as_os_str().to_string_lossy();
    let last = last
        .rsplit(std::path::is_separator)
        .next()
        .unwrap_or_default();
    let folder = matches!(last, "" | "." | "..")
        || !matches!(path.components().next_back(), Some(Component::Normal(_)))
        || fs::metadata(path).is_ok_and(|metadata| metadata.is_dir());
    if folder {
        // --dir would refuse a folder that holds files of its own, as most do
        let named = match links.first().and_then(|link| named_in(link)) {
            Some(name) => shell_word(&path.join(name).display().to_string()).into_owned(),
            None => path.join("<file>").display().to_string(),
        };
        return Err(Error::new(
            Kind::Usage,
            format!("-o needs a file name, and {shown} names a folder"),
        )
        .help(format!("name the file inside it, as in `-o {named}`")));
    }
    super::super::project::refuse_own_file(path)?;
    super::super::project::refuse_unstorable(path)?;
    if let Some((blocked, what)) = blocked(path) {
        let instead = blocked
            .parent()
            .unwrap_or(Path::new(""))
            .join(path.file_name().unwrap_or_default());
        return Err(Error::new(
            Kind::LocalIo,
            format!("cannot write {shown}: {} is {what}", blocked.display()),
        )
        .help(format!(
            "choose another name with -o, such as `-o {}`, or rename {} so a folder can take its name",
            shell_word(&instead.display().to_string()),
            blocked.display()
        )));
    }
    Ok(())
}

/// what stands where a folder of `path` must be, as the file `data.csv` does for
/// `data.csv/x.csv`, and what it is: nothing can be written at `path` then.
fn blocked(path: &Path) -> Option<(&Path, &'static str)> {
    for folder in path.ancestors().skip(1) {
        match fs::metadata(folder) {
            Ok(metadata) if metadata.is_dir() => return None,
            Ok(metadata) if metadata.is_file() => return Some((folder, "a file, not a folder")),
            Ok(_) => return Some((folder, "not a folder")),
            Err(_) => {}
        }
    }
    None
}

/// the name of the file a link points at, as its path ends, when that shows before any source
/// lists it: `iris.csv` for a link to `.../iris.csv`, none for an id such as a DOI.
fn named_in(link: &str) -> Option<String> {
    let parsed = Reference::parse(link).ok()?;
    match (&parsed.file, &parsed.reference) {
        (Some(file), _) => file.rsplit('/').next().and_then(crate::name::sanitize),
        (None, Reference::Url(url)) => crate::name::from_url(url),
        _ => None,
    }
}

/// what is at the path `-o` names.
#[derive(Clone, Debug)]
enum Existing {
    Missing,
    /// a file, or a link to one, by the hash of its bytes.
    Holds(Sha256),
    /// a link that leads nowhere, by where it points.
    Dangling(PathBuf),
    /// a special file such as a pipe.
    Other,
}

/// what says which bytes the file should hold.
#[derive(Clone, Copy)]
enum Wanted {
    /// the bytes the link served this run.
    Served,
    /// the hash `--sha256` names.
    Named,
    /// the hash the link's source states.
    Stated,
    /// what the link served the last time it was fetched here, all an offline run knows.
    Recorded,
}

impl Wanted {
    fn said(self) -> &'static str {
        match self {
            Wanted::Served => "the link serves now",
            Wanted::Named => "--sha256 names",
            Wanted::Stated => "its source states",
            Wanted::Recorded => "the link served last time",
        }
    }

    /// what [`Wanted::said`] says, of the file those bytes decompress to when `decompressed`.
    fn of(self, decompressed: bool) -> String {
        if decompressed {
            format!("{}, decompressed", self.said())
        } else {
            self.said().to_owned()
        }
    }
}

/// what to do about the path `-o` names, given the bytes the link serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// nothing is there, so the file takes the name.
    Write,
    /// the file there holds these bytes already and stays as it is.
    Keep,
    /// something else is there, which `--force` replaces.
    Replace,
    /// something else is there, and nothing replaces it without `--force`.
    Refuse,
}

fn decide(existing: &Existing, wanted: &Sha256, force: bool) -> Step {
    match existing {
        Existing::Missing => Step::Write,
        Existing::Holds(found) if found == wanted => Step::Keep,
        _ if force => Step::Replace,
        _ => Step::Refuse,
    }
}

/// looks at the destination's path, hashing a file there. a link is followed for its bytes, so a
/// file reached through one that holds them stays; `--force` replaces the link itself.
fn existing(destination: &Destination) -> Result<Existing, Error> {
    let path = destination.path.as_path();
    let unreadable =
        |err: &io::Error| Error::io(format_args!("could not read {}", path.display()), err);
    match fs::metadata(path) {
        Ok(metadata) if metadata.is_dir() => Err(Error::new(
            Kind::LocalNotEmpty,
            format!("{} became a folder while downloading", destination.shown),
        )
        .help("choose another name with -o")),
        Ok(metadata) if metadata.is_file() => {
            Sha256::of_file(path, Block::sized(metadata.len().saturating_add(1)))
                .map(Existing::Holds)
                .map_err(|err| unreadable(&err))
        }
        Ok(_) => Ok(Existing::Other),
        Err(err) if err.kind() == io::ErrorKind::NotFound => match fs::symlink_metadata(path) {
            Ok(_) => Ok(Existing::Dangling(fs::read_link(path).unwrap_or_default())),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Existing::Missing),
            Err(err) => Err(unreadable(&err)),
        },
        Err(err) => Err(unreadable(&err)),
    }
}

/// the path `-o` names: as the person typed it, for messages, and made absolute.
struct Destination {
    shown: String,
    path: PathBuf,
    /// with `--decompress`, the name the link's file comes by and the name it decompresses to, as
    /// known before it downloads: the file at the path then holds what it decompresses to.
    decompressing: Option<(String, String)>,
}

impl Destination {
    /// the path `-o` names, for `args`, with what the link's file `remote` decompresses to as the
    /// cache knows its name before it downloads.
    fn new(cache: &Cache, args: &Get, remote: &Remote, path: &Path) -> Result<Destination, Error> {
        let shown = path.display().to_string();
        let decompressing = match args.decompress.then(|| coming_name(cache, remote)) {
            None => None,
            Some(came) => match decompressing(args, &came) {
                Ok(to) => to.map(|to| (came, to)),
                // a name its server may still change is judged once the file came
                Err(_) if remote.named_by_server => None,
                Err(error) => return Err(error),
            },
        };
        Ok(Destination {
            path: std::path::absolute(path)
                .map_err(|err| Error::io(format_args!("could not find where {shown} is"), &err))?,
            shown,
            decompressing,
        })
    }

    /// the name the link's file decompresses to, with `--decompress`.
    fn to(&self) -> Option<&str> {
        self.decompressing.as_ref().map(|(_, to)| to.as_str())
    }

    /// the bytes the file at the path should hold for the link's bytes `digest`. they are those
    /// bytes, or with `--decompress` what the cache's record says they decompressed to here
    /// before. it is none when no record says.
    fn holding(&self, cache: &Cache, digest: Sha256) -> Option<Sha256> {
        match self.to() {
            None => Some(digest),
            Some(to) => decompressed_of(cache, &digest, to).map(|(digest, _)| digest),
        }
    }
}

/// the name the link's file comes by before it downloads: the name its server gave last time, for
/// a file its server names, else its listed path.
pub(super) fn coming_name(cache: &Cache, remote: &Remote) -> String {
    remote
        .named_by_server
        .then(|| cache.url_record(remote.url.as_str()))
        .flatten()
        .and_then(|record| record.name)
        .and_then(|name| crate::name::sanitize(&name))
        .unwrap_or_else(|| remote.path.clone())
}

/// the name the link's file decompresses to when `--decompress` asks for it, judged by `name`, the
/// name it comes by; a name no file may take is refused.
fn decompressing(args: &Get, name: &str) -> Result<Option<String>, Error> {
    match archive::decompressed_as(args.decompress, name) {
        Some(Ok(to)) => Ok(Some(to)),
        Some(Err(why)) => Err(super::refused_name(why, true)),
        None => Ok(None),
    }
}

/// what the bytes `packed` decompressed to here before as `to`, by the cache's record: the
/// SHA-256 and size of the one file.
fn decompressed_of(cache: &Cache, packed: &Sha256, to: &str) -> Option<(Sha256, u64)> {
    match cache
        .unpacked(&decompressed_key(packed, to), None)?
        .as_slice()
    {
        [only] => Some((only.sha256, only.size)),
        _ => None,
    }
}

/// the bytes the file at the path takes: the link's as they arrived, or those they decompressed
/// to, from the file the link's file came by.
struct Arrived {
    fetched: Fetched,
    from: Option<String>,
}

/// fetches the one file of `files` and writes it at `path`, unless a file there holds its bytes
/// already. `key` remembers what the link kept, for a link only its source can list.
pub(super) async fn one(
    context: &Context,
    net: &Arc<Net>,
    cache: &Cache,
    args: &Get,
    path: &Path,
    (parsed, listing, files): (&Parsed, &Listing, Vec<Remote>),
    key: Option<&str>,
) -> Result<(PathBuf, Done), Error> {
    let remote = only(files, parsed, listing)?;
    put(context, net, cache, args, path, parsed, &remote, None, key).await
}

/// `-o` offline for a link only its source can list: what the link kept when last fetched here, or
/// the bytes `--sha256` names, stands in for the listing. none when neither says what it holds.
pub(super) async fn again_offline(
    context: &Context,
    net: &Arc<Net>,
    cache: &Cache,
    args: &Get,
    path: &Path,
    parsed: &Parsed,
    key: &str,
) -> Result<Option<(PathBuf, Done)>, Error> {
    let kept = cache.vouched_url_record(key, None);
    let name = kept
        .as_ref()
        .and_then(|kept| kept.name.clone())
        .or_else(|| parsed.file.clone())
        .or_else(|| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_default();
    let Some(remote) = super::remembered::file(parsed, name, kept.as_ref(), args.sha256) else {
        return Ok(None);
    };
    put(
        context,
        net,
        cache,
        args,
        path,
        parsed,
        &remote,
        kept.as_ref(),
        Some(key),
    )
    .await
    .map(Some)
}

/// writes `remote` at `path` as [`one`] does. `last` is what the link kept last time, which
/// decides offline where its listing cannot.
#[expect(
    clippy::too_many_arguments,
    reason = "the run's context and the file, as get resolved it"
)]
async fn put(
    context: &Context,
    net: &Arc<Net>,
    cache: &Cache,
    args: &Get,
    path: &Path,
    parsed: &Parsed,
    remote: &Remote,
    last: Option<&UrlRecord>,
    key: Option<&str>,
) -> Result<(PathBuf, Done), Error> {
    let expected = args.sha256.map(Expected::flag);
    if let Some(expected) = &expected {
        one_file(std::slice::from_ref(remote), expected, parsed)?;
    }
    // held from before the path is looked at until the file is settled, and lent to the download:
    // another run of the link decides only once this one has settled, and takes no bytes out of
    // the cache in between. an offline run holds none
    let decide = || -> Result<(Destination, Early), Error> {
        let destination = Destination::new(cache, args, remote, path)?;
        let early = decided_early(context, cache, remote, args, &destination, last)?;
        Ok((destination, early))
    };
    let (link, (destination, early)) = if context.offline.enabled() {
        (None, decide()?)
    } else {
        // so a CLI test can hold a run just before it claims the link
        #[cfg(debug_assertions)]
        crate::stop::hold("FETCHLOOM_TEST_HOLD_CLAIMING");
        after_claim(
            claimed(context, cache, remote).await?,
            decide,
            |error, destination| unproven(error, &destination.path),
        )?
    };
    let mut packed = None;
    let done = match early {
        Early::Kept(kept) => kept,
        Early::Download(mut known) => {
            let mut again = false;
            loop {
                let fetched = download(
                    context,
                    net,
                    cache,
                    remote,
                    (
                        known.held,
                        args.web_page,
                        expected.as_ref().and_then(Expected::sha256),
                    ),
                    (destination.to(), link.as_ref()),
                )
                .await?;
                // so a CLI test can hold a run with the bytes in the cache and no file yet
                #[cfg(debug_assertions)]
                crate::stop::hold("FETCHLOOM_TEST_HOLD_FETCHED");
                if let Some(expected) = &expected
                    && let Some(sha256) = expected.sha256()
                {
                    matches_sha256(&remote.path, &fetched.digest, &sha256, expected)?;
                }
                refuse_zipped(cache, remote, &fetched.digest)?;
                packed = Some((fetched.digest, fetched.size));
                let arrived = arrived(context, cache, args, remote, fetched, &destination).await?;
                let settled = match &arrived {
                    Some(arrived) => settle(
                        context,
                        cache,
                        remote,
                        arrived,
                        args.force,
                        &destination,
                        &known,
                    )?,
                    None => None,
                };
                if let Some(done) = settled {
                    // the bytes it decompressed from leave the cache, as a one-off's do
                    if let (Some(arrived), Some((digest, _))) = (&arrived, packed)
                        && arrived.from.is_some()
                        && one_off(context, cache, &digest)
                    {
                        forget(cache, &digest);
                    }
                    break done;
                }
                // another run took the bytes out of the cache meanwhile, as a one-off `-o` of
                // another link to them does: they come once more, and the path is looked at anew
                if again || context.offline.enabled() {
                    return Err(lost(remote));
                }
                again = true;
                context.output.mark(
                    "Restarting",
                    &format!(
                        "{} · its bytes left the cache before they were saved",
                        remote.path
                    ),
                );
                known = Known::default();
            }
        }
    };
    // what the link kept is its own bytes, which a decompressed file is not
    let kept = match (packed, done.1.files.as_slice()) {
        (Some(packed), _) => Some(packed),
        (None, [got]) if got.unpacked_from.is_none() => Some((got.sha256, got.size)),
        _ => None,
    };
    if let (Some(key), Some((sha256, size))) = (key, kept) {
        super::remembered::keep(cache, key, &remote.path, sha256, size);
    }
    Ok(done)
}

/// the bytes the file at the path takes from `fetched`, the link's file as it arrived: decompressed
/// when `--decompress` asks it of the name it came by, which its server may give.
async fn arrived(
    context: &Context,
    cache: &Cache,
    args: &Get,
    remote: &Remote,
    fetched: Fetched,
    destination: &Destination,
) -> Result<Option<Arrived>, Error> {
    if !args.decompress {
        return Ok(Some(Arrived {
            fetched,
            from: None,
        }));
    }
    let came = fetched
        .name
        .as_deref()
        .and_then(crate::name::sanitize)
        .filter(|_| remote.named_by_server)
        .unwrap_or_else(|| remote.path.clone());
    match decompressing(args, &came)? {
        Some(to) => decompressed(context, cache, came, fetched, &to, destination).await,
        None => Ok(Some(Arrived {
            fetched,
            from: None,
        })),
    }
}

/// the bytes the file at the path takes once the link's file, which came by the name `came`,
/// decompressed as `to`. these are the bytes the cache's record says they decompress to, when the
/// cache or the file there already holds them. otherwise they are decompressed now, as a sync
/// unpacks, within its archive limits. the bytes as they came are used when they are no compressed
/// stream to decompress. it is none when they left the cache before they decompressed.
async fn decompressed(
    context: &Context,
    cache: &Cache,
    came: String,
    fetched: Fetched,
    to: &str,
    destination: &Destination,
) -> Result<Option<Arrived>, Error> {
    if let Some((digest, size)) = decompressed_of(cache, &fetched.digest, to) {
        let there =
            || matches!(existing(destination), Ok(Existing::Holds(found)) if found == digest);
        if cache.find(&digest, Some(size)).is_some() || there() {
            return Ok(Some(Arrived {
                fetched: Fetched {
                    digest,
                    size,
                    ..fetched
                },
                from: Some(came),
            }));
        }
    }
    if cache.find(&fetched.digest, Some(fetched.size)).is_none() {
        return Ok(None);
    }
    let unpack = Unpack::decompressed(
        fetched.digest,
        fetched.size,
        to.to_owned(),
        came.clone(),
        None,
    );
    let unpacked = unpack_all(context, cache, vec![unpack])
        .await?
        .into_iter()
        .next()
        .flatten();
    Ok(Some(
        match unpacked
            .as_ref()
            .and_then(|unpacked| unpacked.members.first())
        {
            Some(member) => Arrived {
                fetched: Fetched {
                    digest: member.sha256,
                    size: member.size,
                    ..fetched
                },
                from: Some(came),
            },
            // no compressed stream, as unpacking told: the file takes the bytes as they came
            None => Arrived {
                fetched,
                from: None,
            },
        },
    ))
}

/// what a run decided before downloading: the file there kept, or what it learned.
enum Early {
    Kept((PathBuf, Done)),
    Download(Known),
}

/// what a run learned before downloading.
#[derive(Default)]
struct Known {
    /// what is at the path, when it was looked at.
    found: Option<Existing>,
    /// the bytes the link served last time, when the cache or the file at the path still holds
    /// them, so the server is asked whether they changed.
    held: Option<Sha256>,
}

/// what a known hash decides about a file at the path before downloading, with no request, or
/// what the run learned for the download. `last`, what the link kept last time, decides offline.
/// with no hash at all, what it served last time decides offline, and online its server is asked.
fn decided_early(
    context: &Context,
    cache: &Cache,
    remote: &Remote,
    args: &Get,
    destination: &Destination,
    last: Option<&UrlRecord>,
) -> Result<Early, Error> {
    let (digest, wanted) = match (args.sha256, last, stated(cache, remote)) {
        (Some(named), _, _) => (named, Wanted::Named),
        (None, Some(last), _) => (last.sha256, Wanted::Recorded),
        (None, None, Some(stated)) => (stated, Wanted::Stated),
        (None, None, None) => {
            let Some(record) = recorded(cache, remote) else {
                unhashed(context, remote, args.force, destination)?;
                return Ok(Early::Download(Known::default()));
            };
            if !context.offline.enabled() {
                return held(cache, &record, destination).map(Early::Download);
            }
            (record.sha256, Wanted::Recorded)
        }
    };
    // with --decompress, the file holds what those bytes decompress to, which only a record of an
    // earlier decompressing here tells before they download
    let Some(digest) = destination.holding(cache, digest) else {
        unhashed(context, remote, args.force, destination)?;
        return Ok(Early::Download(Known::default()));
    };
    let found = existing(destination)?;
    let from = destination
        .decompressing
        .as_ref()
        .map(|(came, _)| came.as_str());
    match decide(&found, &digest, args.force) {
        Step::Keep => {
            let size = fs::metadata(&destination.path)
                .map_err(|err| {
                    Error::io(format_args!("could not read {}", destination.shown), &err)
                })?
                .len();
            let got = got(
                destination,
                remote,
                digest,
                size,
                Origin::Cache,
                (None, from),
            );
            Ok(Early::Kept(kept(context, wanted, destination, got)))
        }
        Step::Refuse => Err(refused(
            &destination.shown,
            &found,
            wanted,
            &digest,
            from.is_some(),
        )),
        Step::Write | Step::Replace => Ok(Early::Download(Known {
            found: Some(found),
            held: None,
        })),
    }
}

/// looks at a file already at the path before downloading a link that no hash names. a file of
/// another size than stated is refused at once, and any other waits for the download, which is
/// told first. `--force` replaces it either way.
fn unhashed(
    context: &Context,
    remote: &Remote,
    force: bool,
    destination: &Destination,
) -> Result<(), Error> {
    if !there_unhashed(remote, force, destination)? {
        return Ok(());
    }
    if !context.offline.enabled() {
        context.output.step(
            "Checking",
            &format!(
                "{} · already there, so the link downloads first to compare",
                destination.shown
            ),
        );
    }
    Ok(())
}

/// what writing `remote` at `path` would do, decided as a get decides before downloading, with
/// nothing downloaded or written: a file there that no hash speaks for is `Compare`, and one the
/// get would refuse is refused alike.
pub(super) fn foreseen(
    context: &Context,
    cache: &Cache,
    args: &Get,
    remote: &Remote,
    path: &Path,
) -> Result<Foreseen, Error> {
    let destination = Destination::new(cache, args, remote, path)?;
    let known = match (args.sha256, stated(cache, remote)) {
        (Some(named), _) => Some((named, Wanted::Named)),
        (None, Some(stated)) => Some((stated, Wanted::Stated)),
        (None, None) => recorded(cache, remote)
            .filter(|_| context.offline.enabled())
            .map(|record| (record.sha256, Wanted::Recorded)),
    };
    // with --decompress, only a record of an earlier decompressing says what the file holds
    let known = known.and_then(|(digest, wanted)| {
        destination
            .holding(cache, digest)
            .map(|digest| (digest, wanted))
    });
    let found = existing(&destination)?;
    let Some((digest, wanted)) = known else {
        return Ok(match found {
            Existing::Missing => Foreseen::Write,
            _ if args.force => Foreseen::Replace,
            _ => {
                there_unhashed(remote, false, &destination)?;
                Foreseen::Compare
            }
        });
    };
    let decompressed = destination.decompressing.is_some();
    match decide(&found, &digest, args.force) {
        Step::Write => Ok(Foreseen::Write),
        Step::Keep => Ok(Foreseen::Keep),
        Step::Replace => Ok(Foreseen::Replace),
        Step::Refuse => Err(refused(
            &destination.shown,
            &found,
            wanted,
            &digest,
            decompressed,
        )),
    }
}

/// what a get would do with the file `-o` names, as [`foreseen`] finds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Foreseen {
    /// nothing is there, so the file takes the name.
    Write,
    /// the file there holds these bytes already and stays.
    Keep,
    /// `--force` replaces what is there.
    Replace,
    /// a file is there whose bytes only the download can compare.
    Compare,
}

/// whether a file no hash speaks for is at the path, which only the download can compare, refusing
/// one of another size than stated, which a file decompressed from it may well have. `--force`
/// replaces whatever is there.
fn there_unhashed(remote: &Remote, force: bool, destination: &Destination) -> Result<bool, Error> {
    let size = match fs::metadata(&destination.path) {
        Ok(metadata) if metadata.is_file() && !force => metadata.len(),
        _ => return Ok(false),
    };
    if let Some(stated) = remote
        .size
        .filter(|stated| *stated != size && destination.decompressing.is_none())
    {
        return Err(
            other_bytes(&destination.shown, Wanted::Served, false).detail(format!(
                "{} is {}, and the link's file {}",
                destination.shown,
                crate::units::size(size),
                crate::units::size(stated)
            )),
        );
    }
    Ok(true)
}

/// what the link served the last time it was downloaded here, for a link whose source states
/// no hash, when that record may stand for those bytes: never one in a cache others may write,
/// since a get has no data.lock pin a record there must name.
fn recorded(cache: &Cache, remote: &Remote) -> Option<UrlRecord> {
    if remote.sha256.is_some() || remote.md5.is_some() {
        return None;
    }
    cache.vouched_url_record(remote.url.as_str(), None)
}

/// what this run knows about the bytes `record` says the link served last time. the server is
/// asked whether they changed only while the cache or the file at the path still holds them. with
/// `--decompress`, it is what those bytes decompressed to.
fn held(cache: &Cache, record: &UrlRecord, destination: &Destination) -> Result<Known, Error> {
    if cache.find(&record.sha256, Some(record.size)).is_some() {
        return Ok(Known {
            found: None,
            held: Some(record.sha256),
        });
    }
    let found = existing(destination)?;
    let holding = destination.holding(cache, record.sha256);
    let held =
        matches!((&found, holding), (Existing::Holds(digest), Some(holding)) if *digest == holding)
            .then_some(record.sha256);
    Ok(Known {
        found: Some(found),
        held,
    })
}

/// the SHA-256 the link's source states for its file: itself, or through the MD5 it states, the
/// hash of the bytes an earlier download found to match it.
fn stated(cache: &Cache, remote: &Remote) -> Option<Sha256> {
    remote.sha256.or_else(|| {
        let md5 = remote.md5?;
        cache
            .stated_md5(&md5, remote.url.as_str())
            .map(|(digest, _)| digest)
    })
}

/// how often a run waiting for another fetchloom's hold on its link asks again.
const WAITING: std::time::Duration = std::time::Duration::from_millis(250);

/// the link's claim, its download's too, once no other fetchloom here holds it, or why the cache
/// would not give it, which `after_claim` weighs. while held, no download or `-o` move of the
/// link's bytes starts.
async fn claimed(
    context: &Context,
    cache: &Cache,
    remote: &Remote,
) -> Result<Result<Partial, Error>, Error> {
    let mut waiting = None;
    let mut waited = false;
    loop {
        match cache.claim(remote.url.as_str()) {
            Ok(Claim::Owned(link)) => {
                if waited {
                    cache.ask_afresh(
                        remote.sha256.as_ref(),
                        remote.md5.as_ref(),
                        remote.url.as_str(),
                    );
                }
                return Ok(Ok(link));
            }
            Ok(Claim::Busy) => {
                waited = true;
                // so a CLI test can hold a run that found the link busy
                #[cfg(debug_assertions)]
                crate::stop::hold("FETCHLOOM_TEST_HOLD_CLAIMED");
            }
            Err(err) => return Ok(Err(crate::cache::unwritten(&err))),
        }
        if waiting.is_none() {
            waiting = Some(context.output.wait(
                "Waiting",
                format!("{} · another fetchloom is downloading it", remote.path),
            ));
        }
        tokio::select! {
            () = tokio::time::sleep(WAITING) => {}
            () = context.stop.asked() => return Err(Stop::stopped()),
        }
    }
}

/// what a run does once it tried to claim its link, with `decide` its look at the path. it goes
/// on holding the claim it got. when the cache would not give a claim, as a full or read-only
/// cache does, it decides without one, as an offline run does, and keeps a file that already holds
/// the bytes. anything that needs the cache, a download first, ends with the claim's own error,
/// worded by `refuse` for the destination, so nothing is written after the claim was lost.
fn after_claim<T, D>(
    claim: Result<T, Error>,
    decide: impl FnOnce() -> Result<(D, Early), Error>,
    refuse: impl FnOnce(Error, &D) -> Error,
) -> Result<(Option<T>, (D, Early)), Error> {
    match claim {
        Ok(held) => Ok((Some(held), decide()?)),
        Err(refused) => match decide()? {
            (destination, early @ Early::Kept(_)) => Ok((None, (destination, early))),
            (destination, Early::Download(_)) => Err(refuse(refused, &destination)),
        },
    }
}

/// the claim's error `refused`, with a help that names the two proofs that keep a file already
/// at `path` when the cache is read-only for this account: neither needs a write to the cache.
fn unproven(refused: Error, path: &Path) -> Error {
    if refused.help.as_deref() == Some(crate::cache::READ_ONLY)
        && fs::symlink_metadata(path).is_ok()
    {
        return refused.help(
            "the cache is read-only for you, so the link cannot download to compare the file there: give its hash with `--sha256 <hash>`, or add `--offline` to keep it when it holds what the link served last time. FETCHLOOM_CACHE can name a folder you may write to",
        );
    }
    refused
}

/// downloads the one file into the cache, or finds it there, and says so. `to` is the name it
/// decompresses to with `--decompress`, whose file the cache may hold in its place. `link` is the
/// link's claim that the run holds, which the download goes by instead of claiming it. `sha256`
/// is the hash that `--sha256` gives.
async fn download(
    context: &Context,
    net: &Arc<Net>,
    cache: &Cache,
    remote: &Remote,
    (held, page, sha256): (Option<Sha256>, bool, Option<Sha256>),
    (to, link): (Option<&str>, Option<&Partial>),
) -> Result<Fetched, Error> {
    let mut job = fetch::listed_job(remote, &remote.path, false);
    job.named_by_caller = true;
    job.fetch.held = held;
    job.fetch.page = page;
    job.fetch.stated = sha256;
    job.fetch.decompressed = to.map(str::to_owned);
    job.fetch.claimed = link.cloned();
    vet(
        cache,
        std::slice::from_ref(remote),
        std::slice::from_ref(&remote.path),
        (false, to.is_some()),
    )?;
    let cached = vec![job.fetch.cached(cache).is_some()];
    let plan = approve(context, cache, std::slice::from_ref(&job), &cached)?;
    let started = Instant::now();
    // nothing is written before the download is in, so a download cancelled at its question
    // changed nothing
    let [fetched] = <[Fetched; 1]>::try_from(
        fetch::all(context, net, cache, (vec![job], cached), plan)
            .await
            .map_err(Error::unchanged)?,
    )
    .map_err(|_| Error::new(Kind::LocalIo, "the download went missing"))?;
    tell_fetched(
        context,
        std::slice::from_ref(&remote.path),
        std::slice::from_ref(&fetched),
        std::slice::from_ref(remote),
        Some(started),
    );
    Ok(fetched)
}

/// keeps, refuses or writes the file once the link's bytes are in the cache or the server said the
/// file's are unchanged. a file looked at before a slow download is looked at again. none when
/// the bytes left the cache before the file had them.
fn settle(
    context: &Context,
    cache: &Cache,
    remote: &Remote,
    arrived: &Arrived,
    force: bool,
    destination: &Destination,
    known: &Known,
) -> Result<Option<(PathBuf, Done)>, Error> {
    let fetched = &arrived.fetched;
    let decompressed = arrived.from.is_some();
    let found = match &known.found {
        Some(found) if fetched.origin != Origin::Network => found.clone(),
        _ => existing(destination)?,
    };
    let step = decide(&found, &fetched.digest, force);
    let record = |method| {
        got(
            destination,
            remote,
            fetched.digest,
            fetched.size,
            fetched.origin,
            (method, arrived.from.as_deref()),
        )
    };
    if step == Step::Refuse {
        if !decompressed && matches!(found, Existing::Holds(digest) if Some(digest) == known.held) {
            return Err(Error::new(
                Kind::LocalNotEmpty,
                format!(
                    "{} already exists and holds what the link served last time, and its source changed it since",
                    destination.shown
                ),
            )
            .help("add --force to replace it with what the link serves now, or choose another name with -o to keep both"));
        }
        return Err(refused(
            &destination.shown,
            &found,
            Wanted::Served,
            &fetched.digest,
            decompressed,
        ));
    }
    if step == Step::Keep {
        if one_off(context, cache, &fetched.digest) {
            forget(cache, &fetched.digest);
        }
        return Ok(Some(kept(
            context,
            Wanted::Served,
            destination,
            record(None),
        )));
    }
    // another run of the link may write the file between that look and this write, moving the
    // bytes out of the cache to do so. a file it wrote with them is kept, as a rerun keeps it
    let holds_them = || {
        matches!(
            existing(destination),
            Ok(Existing::Holds(found)) if found == fetched.digest
        )
    };
    let Some(object) = cache.find(&fetched.digest, Some(fetched.size)) else {
        if holds_them() {
            return Ok(Some(kept(
                context,
                Wanted::Served,
                destination,
                record(None),
            )));
        }
        return Ok(None);
    };
    // the last look for a stop: once the file is being written, the get ends as it would
    context.stop.check().map_err(Error::unchanged)?;
    context.stop.finish();
    let replace = step == Step::Replace;
    let one_off = one_off(context, cache, &fetched.digest);
    let how = match write(
        context,
        cache,
        (&object, &fetched.digest),
        &destination.path,
        replace,
        one_off,
    ) {
        Ok(how) => how,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists && holds_them() => {
            if one_off {
                forget(cache, &fetched.digest);
            }
            return Ok(Some(kept(
                context,
                Wanted::Served,
                destination,
                record(None),
            )));
        }
        Err(err) => return Err(unwritten(&destination.shown, &err)),
    };
    context.output.done(
        if replace { "Replaced" } else { "Saved" },
        &destination.shown,
    );
    warn_packed(context, remote, fetched, destination);
    Ok(Some(written(destination, record(Some(how)))))
}

/// the bytes left the cache before the file had them, again after one more download.
fn lost(remote: &Remote) -> Error {
    Error::new(
        Kind::LocalIo,
        format!("the cache lost {} while writing it", remote.path),
    )
    .help("run the same command again to download it")
}

/// gives `path` the bytes of `object`, the cache's copy of `digest`: moved out of the cache for a
/// one-off, else published beside it and counted, the one-off's copy then dropped.
fn write(
    context: &Context,
    cache: &Cache,
    (object, digest): (&Path, &Sha256),
    path: &Path,
    replace: bool,
    one_off: bool,
) -> io::Result<Written> {
    if one_off && take(object, path, replace)? {
        return Ok(Written::Move);
    }
    let method = publish(object, path, replace, context.threads, &context.stop)?;
    let counter = match method {
        Method::Reflink => &context.work.reflinks,
        Method::Hardlink => &context.work.hardlinks,
        Method::Copy => &context.work.copies,
    };
    Work::add(counter, 1);
    if context.work.cached_before(digest) {
        Work::add(&context.work.placed_from_cache, 1);
    }
    if one_off {
        forget(cache, digest);
    }
    Ok(Written::from(method))
}

/// warns of an archive saved under a name that does not say so, as a zip saved as `data.csv`:
/// `-o` keeps it packed, which a reader of that name would not expect.
fn warn_packed(context: &Context, remote: &Remote, fetched: &Fetched, destination: &Destination) {
    let came = fetched.name.as_deref().unwrap_or(&remote.path);
    let saved = destination
        .path
        .file_name()
        .map_or_default(|name| name.to_string_lossy().into_owned());
    if archive::by_name(came) != Some(Packed::Archive) || archive::by_name(&saved).is_some() {
        return;
    }
    let file = came.rsplit('/').next().unwrap_or(came);
    let unpack = unpack_instead(file);
    // a name with no type of its own, as `-o uci`, gives no hint that the file is a zip
    let help = match file.strip_prefix(crate::name::folder_for(file).as_str()) {
        Some(ending) if ending.starts_with('.') && !crate::name::has_file_type(&saved) => {
            let named = format!("{}{ending}", destination.shown);
            format!(
                "{unpack}, or `-o {}` to save it with the archive's ending",
                crate::suggested::shell_word(&named)
            )
        }
        _ => unpack,
    };
    context.output.warn_with(
        Warning::ArchivePacked,
        &format!(
            "{} holds the archive {file}, kept packed as it came",
            destination.shown
        ),
        &help,
    );
}

/// the help that names `--dir` for `file`, its folder quoted for a shell, since a server or a
/// listing chose the name.
fn unpack_instead(file: &str) -> String {
    let folder = crate::name::folder_for(file);
    // a word starting with `-` would be read as an option
    let folder = if folder.starts_with('-') {
        format!("./{folder}")
    } else {
        folder
    };
    format!(
        "use `--dir {}` to unpack it into a folder",
        crate::suggested::shell_folder(&folder)
    )
}

/// refuses a file its source sent inside a zip, as kaggle may send a competition's file: `-o`
/// writes a file as it comes, and those bytes are not the file the name promises.
fn refuse_zipped(cache: &Cache, remote: &Remote, digest: &Sha256) -> Result<(), Error> {
    if fetch::wrapped(cache, remote, remote.path.clone(), digest) == remote.path {
        return Ok(());
    }
    Err(Error::new(
        Kind::Usage,
        format!(
            "{} came inside a zip, and -o writes a file as it comes",
            remote.path
        ),
    )
    .help(unpack_instead(&remote.path)))
}

/// the one file a link keeps for `-o`, or why `--dir` fits it instead. a size a folder listing
/// states is left out: the file may have grown since, and `-o` judges a file by its bytes.
pub(super) fn only(
    mut files: Vec<Remote>,
    parsed: &Parsed,
    listing: &Listing,
) -> Result<Remote, Error> {
    if files.len() == 1
        && let Some(mut remote) = files.pop()
    {
        if listing.listed(&remote) != crate::net::Listed::No {
            remote.size = None;
        }
        return Ok(remote);
    }
    let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
    let folder = folder_for(None, None, listing, parsed, &paths);
    Err(Error::new(
        Kind::Usage,
        format!(
            "-o writes one file, and {} has {}",
            parsed.reference.shown(),
            crate::units::count(files.len() as u64, "file", "files")
        ),
    )
    .help(format!(
        "keep one with --select, or use `--dir {}` for all of them",
        crate::suggested::shell_folder(&folder.display().to_string())
    )))
}

/// the report of the file at the path, holding `sha256`, and the file it decompressed `from`.
fn got(
    destination: &Destination,
    remote: &Remote,
    sha256: Sha256,
    size: u64,
    origin: Origin,
    (method, from): (Option<Written>, Option<&str>),
) -> Got {
    Got {
        path: destination
            .path
            .file_name()
            .map_or_default(|name| name.to_string_lossy().into_owned()),
        size,
        sha256,
        // what get reports, so a secret in the link stays masked
        url: crate::shown::Shown(&remote.url).to_string(),
        origin,
        method,
        unpacked_from: from.map(str::to_owned),
    }
}

/// the file and the record of its folder, as the report gives them.
fn written(destination: &Destination, got: Got) -> (PathBuf, Done) {
    let folder = destination
        .path
        .parent()
        .map_or_else(|| destination.path.clone(), Path::to_path_buf);
    (
        destination.path.clone(),
        Done {
            folder,
            files: vec![got],
        },
    )
}

/// says that the file holds the bytes already, and leaves it as it is.
fn kept(context: &Context, wanted: Wanted, destination: &Destination, got: Got) -> (PathBuf, Done) {
    let what = wanted.of(got.unpacked_from.is_some());
    context.output.done(
        "Ok",
        &format!("{} already holds what {what}", destination.shown),
    );
    written(destination, got)
}

/// refuses the file at the path, which holds other bytes than `wanted` says, `digest`, or what
/// they decompress to when `decompressed`, or no file fetchloom can read.
fn refused(
    shown: &str,
    existing: &Existing,
    wanted: Wanted,
    digest: &Sha256,
    decompressed: bool,
) -> Error {
    if let (Wanted::Named, Existing::Holds(found), false) = (wanted, existing, decompressed) {
        // a person typed the hash, so it is as likely to be wrong as the file
        return Error::new(
            Kind::LocalNotEmpty,
            format!(
                "{shown} already exists, and its bytes are not the ones --sha256 names: the hash or the file may be wrong"
            ),
        )
        .detail(format!(
            "--sha256 names {}, {shown} holds {}",
            digest.hex(),
            found.hex()
        ))
        .help("check the hash first. if it is right, choose another name with -o, or add --force to replace the file");
    }
    let (what, it) = match existing {
        Existing::Dangling(target) => (
            format!("is a link to {}, which does not exist", target.display()),
            "the link",
        ),
        Existing::Other => ("is a special file, such as a pipe".to_owned(), "it"),
        Existing::Missing | Existing::Holds(_) => return other_bytes(shown, wanted, decompressed),
    };
    Error::new(
        Kind::LocalNotEmpty,
        format!("{shown} already exists and {what}"),
    )
    .help(format!(
        "add --force to replace {it}, or choose another name with -o"
    ))
}

/// refuses the file at the path, which holds other bytes than `wanted` says, or what they
/// decompress to when `decompressed`.
fn other_bytes(shown: &str, wanted: Wanted, decompressed: bool) -> Error {
    Error::new(
        Kind::LocalNotEmpty,
        format!(
            "{shown} already exists and holds other bytes than {}",
            wanted.of(decompressed)
        ),
    )
    .help("add --force to replace it, or choose another name with -o")
}

fn unwritten(shown: &str, err: &io::Error) -> Error {
    if err.kind() == io::ErrorKind::AlreadyExists {
        return Error::new(
            Kind::LocalNotEmpty,
            format!("{shown} appeared while downloading, so it stays as it was"),
        )
        .help("add --force to replace it, or choose another name with -o");
    }
    Error::io(format_args!("could not write {shown}"), err)
}

/// gives `path` a writable file of its own holding `object`'s bytes, flushed under a hidden name
/// and then named. it fails rather than replace a file that appeared meanwhile. `replace` renames
/// over the file there, or, on a drive that cannot, keeps the old one aside until the new is named.
fn publish(
    object: &Path,
    path: &Path,
    replace: bool,
    threads: Threads,
    stop: &Arc<Stop>,
) -> io::Result<Method> {
    let folder = path.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "a file to write needs a folder",
        )
    })?;
    // the person named the path, so its folder may be a link
    let mut placer = Placer::in_named_folder(folder)
        .with_threads(threads)
        .with_stop(Arc::clone(stop));
    let temporary = replace.then(|| folder.join(crate::place::copy_temporary_name()));
    let destination = temporary.as_deref().unwrap_or(path);
    let size = fs::metadata(object)?.len();
    let outcome = placer.place_all(
        1,
        |_| Order {
            object: object.to_path_buf(),
            destination: destination.to_path_buf(),
            writable: true,
            size,
        },
        |_| (),
    );
    let (method, ()) = outcome
        .into_iter()
        .next()
        .unwrap_or_else(|| Err(io::Error::other("the file was not written")))?;
    placer.flush_copies()?;
    if let Some(temporary) = &temporary
        && let Err(err) = Volume::new(folder.to_path_buf()).replace(temporary, path)
    {
        let _ = placer.delete_file(temporary);
        return Err(err);
    }
    Ok(method)
}

/// whether the cache's copy of `digest` is this run's alone, downloaded by it and needed by no
/// project here, so the file may take it or the cache drop it. a later run downloads it again.
fn one_off(context: &Context, cache: &Cache, digest: &Sha256) -> bool {
    if context.work.cached_before(digest) {
        return false;
    }
    match super::super::cache::needed_by_all(cache, None, &context.stop) {
        Ok(needed) => !needed.objects.contains(digest),
        Err(err) => {
            tracing::debug!(err = %err.message, "kept the download, since a lock could not be read");
            false
        }
    }
}

/// drops the cache's copy of `digest`, which the file now holds.
fn forget(cache: &Cache, digest: &Sha256) {
    if let Err(err) = cache.drop_object(digest) {
        tracing::debug!(%err, "could not drop the download from the cache");
    }
}

/// moves `object`, a download nothing else needs, from the cache to `path`, making missing folders
/// first, so its bytes are not written twice. it says whether it moved the object. it never moves
/// across disks, and never moves an object with another name, as a project's hardlink, which an
/// edit would reach, or on windows, which cannot count a file's names. the caller copies then. a
/// failed name gives the object back.
#[cfg(unix)]
fn take(object: &Path, path: &Path, replace: bool) -> io::Result<bool> {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    let Some(folder) = path.parent() else {
        return Ok(false);
    };
    Placer::in_named_folder(folder).check_folders(path, true)?;
    let taken = folder.join(format!(".fetchloom-{:016x}.take", fastrand::u64(..)));
    if fs::rename(object, &taken).is_err() {
        return Ok(false);
    }
    let give_back = |sealed: Option<fs::Permissions>| {
        if let Some(sealed) = sealed {
            let _ = fs::set_permissions(&taken, sealed);
        }
        if fs::rename(&taken, object).is_err() {
            let _ = fs::remove_file(&taken);
        }
    };
    // a link made to the object before it moved shows here, and none can be made after
    let sealed = match fs::symlink_metadata(&taken) {
        Ok(metadata) if metadata.is_file() && metadata.nlink() == 1 => metadata.permissions(),
        _ => {
            give_back(None);
            return Ok(false);
        }
    };
    let writable = fs::Permissions::from_mode(sealed.mode() | 0o200);
    if fs::set_permissions(&taken, writable).is_err() {
        give_back(Some(sealed));
        return Ok(false);
    }
    let volume = Volume::new(folder.to_path_buf());
    let named = if replace {
        volume.replace(&taken, path)
    } else {
        volume.rename_new(&taken, path)
    };
    if let Err(err) = named {
        give_back(Some(sealed));
        return Err(err);
    }
    Ok(true)
}

#[cfg(not(unix))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "windows always copies, where unix may fail to name the file"
)]
fn take(_object: &Path, _path: &Path, _replace: bool) -> io::Result<bool> {
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a run whose cache gives no claim, as a full or read-only one, keeps a file that already
    /// holds the bytes, and else fails with the claim's own error, never going on to the cache.
    #[test]
    fn a_lost_claim_keeps_a_held_file_and_stops_a_download() {
        let kept = || {
            let done = Done {
                folder: PathBuf::new(),
                files: Vec::new(),
            };
            Ok(((), Early::Kept((PathBuf::new(), done))))
        };
        let download = || Ok(((), Early::Download(Known::default())));
        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::ReadOnlyFilesystem,
            io::ErrorKind::StorageFull,
        ] {
            let refused = || crate::cache::unwritten(&io::Error::from(kind));
            let (link, ((), early)) =
                after_claim::<u8, ()>(Err(refused()), kept, |error, ()| error).unwrap();
            assert!(
                link.is_none() && matches!(early, Early::Kept(_)),
                "{kind:?}"
            );
            let error = after_claim::<u8, ()>(Err(refused()), download, |error, ()| error)
                .err()
                .unwrap();
            assert_eq!(error.message, refused().message, "{kind:?}");
            assert_eq!(error.help, refused().help, "{kind:?}");
        }
        let (link, ((), early)) = after_claim(Ok(7_u8), download, |error, ()| error).unwrap();
        assert_eq!(link, Some(7));
        assert!(matches!(early, Early::Download(_)));
        let (link, _) = after_claim(Ok(7_u8), kept, |error, ()| error).unwrap();
        assert_eq!(link, Some(7));
    }

    /// a link names the file the help names inside the folder, and a shell would run what its
    /// name holds: the word is quoted, or on windows held back as `<file>`.
    #[test]
    fn a_name_from_the_link_is_quoted_in_the_help() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("downloads");
        fs::create_dir(&folder).unwrap();
        let links = ["https://example.org/data/$(id).csv".to_owned()];
        let error = usage(&folder, &links, false).unwrap_err().told();
        let file = folder.join("$(id).csv").display().to_string();
        let named = if cfg!(windows) {
            r#"name the file inside it, as in `-o "<file>"`"#.to_owned()
        } else {
            format!("name the file inside it, as in `-o '{file}'`")
        };
        assert_eq!(error.help.as_deref(), Some(named.as_str()));
    }

    #[test]
    fn output_takes_one_link_and_a_file_name() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("downloads");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("notes.txt"), "mine").unwrap();
        let folder = folder.display().to_string();
        let separator = std::path::MAIN_SEPARATOR;
        let ending = format!("downloads{separator}");
        let iris = "https://example.org/data/iris.csv";
        let hugging = "https://huggingface.co/datasets/scikit-learn/iris/blob/main/Iris.csv";
        // a path with a backslash between folders is quoted for powershell and cmd
        let quoted = |path: String| {
            if cfg!(windows) {
                format!("\"{path}\"")
            } else {
                path
            }
        };
        for (path, links, listed, message, help) in [
            (
                "-",
                &[iris][..],
                false,
                "get checks a file before it appears, so -o cannot be - for stdout".to_owned(),
                "give -o a file name".to_owned(),
            ),
            (
                "a.csv",
                &[iris, iris],
                false,
                "-o writes one file, and this get has 2 links".to_owned(),
                "use --dir <folder> instead".to_owned(),
            ),
            (
                "a.csv",
                &[],
                true,
                "-o writes one file, and this get reads its links from a list".to_owned(),
                "use --dir <folder> instead".to_owned(),
            ),
            // a folder holding files of its own would refuse --dir, so the file is named in it
            (
                &ending,
                &[iris],
                false,
                format!("-o needs a file name, and {ending} names a folder"),
                format!(
                    "name the file inside it, as in `-o {}`",
                    quoted(format!("downloads{separator}iris.csv"))
                ),
            ),
            (
                ".",
                &[iris],
                false,
                "names a folder".to_owned(),
                format!("as in `-o {}`", quoted(format!(".{separator}iris.csv"))),
            ),
            (
                "..",
                &["zenodo:3608990"],
                false,
                "names a folder".to_owned(),
                format!("as in `-o ..{separator}<file>`"),
            ),
            (
                &folder,
                &[hugging],
                false,
                "names a folder".to_owned(),
                format!(
                    "as in `-o {}`",
                    quoted(format!("{folder}{separator}Iris.csv"))
                ),
            ),
        ] {
            let links: Vec<String> = links.iter().map(|&link| link.to_owned()).collect();
            let error = usage(Path::new(path), &links, listed).unwrap_err();
            assert_eq!(error.kind, Kind::Usage, "{path}");
            assert!(
                error.message.contains(&message),
                "{path}: {}",
                error.message
            );
            assert!(
                error
                    .help
                    .as_deref()
                    .is_some_and(|said| said.contains(&help)),
                "{path}: {:?}",
                error.help
            );
        }
        let one = [iris.to_owned()];
        let long = "x".repeat(300);
        assert_eq!(
            usage(Path::new(&long), &one, false).unwrap_err().kind,
            Kind::Usage
        );
        for path in ["a.csv", "new/a.csv", ".hidden"] {
            usage(Path::new(path), &one, false).unwrap();
        }
    }

    /// a file of the same or no stated size waits for the download, and `--force` replaces either.
    #[test]
    fn a_file_of_another_size_than_stated_is_refused_before_downloading() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.csv");
        fs::write(&path, b"mine").unwrap();
        let destination = Destination {
            shown: "data.csv".to_owned(),
            path,
            decompressing: None,
        };
        let context = crate::cli::project::tests::offline_context();
        let mut remote = crate::cli::project::tests::stated(
            "iris.csv",
            "https://example.org/iris.csv",
            b"0123456789",
        );
        remote.sha256 = None;
        let Err(error) = unhashed(&context, &remote, false, &destination) else {
            panic!("a file of another size went to the download");
        };
        assert_eq!(
            (error.kind, error.message.as_str(), error.details.as_slice()),
            (
                Kind::LocalNotEmpty,
                "data.csv already exists and holds other bytes than the link serves now",
                &["data.csv is 4 B, and the link's file 10 B".to_owned()][..]
            )
        );
        for (size, force) in [(Some(10), true), (Some(4), false), (None, false)] {
            remote.size = size;
            assert!(
                unhashed(&context, &remote, force, &destination).is_ok(),
                "{size:?} {force}"
            );
        }
    }

    #[test]
    fn an_existing_file_stays_unless_force_replaces_other_bytes() {
        let wanted = crate::digest::sha256(b"served");
        let other = crate::digest::sha256(b"mine");
        for (existing, force, step) in [
            (Existing::Missing, false, Step::Write),
            (Existing::Missing, true, Step::Write),
            (Existing::Holds(wanted), false, Step::Keep),
            (Existing::Holds(wanted), true, Step::Keep),
            (Existing::Holds(other), false, Step::Refuse),
            (Existing::Holds(other), true, Step::Replace),
            (
                Existing::Dangling(PathBuf::from("nowhere")),
                false,
                Step::Refuse,
            ),
            (
                Existing::Dangling(PathBuf::from("nowhere")),
                true,
                Step::Replace,
            ),
            (Existing::Other, false, Step::Refuse),
            (Existing::Other, true, Step::Replace),
        ] {
            assert_eq!(
                decide(&existing, &wanted, force),
                step,
                "{existing:?} {force}"
            );
        }
    }

    #[test]
    fn a_dataset_of_several_files_names_dir() {
        let parsed = Reference::parse("s3://bucket/iris/").unwrap();
        let listing = Listing {
            within: Vec::new(),
            access: crate::source::Access::Unknown,
            resolved: parsed.reference.clone(),
            title: Some("Iris".to_owned()),
            license: None,
            doi: None,
            files: Vec::new(),
            unavailable: Vec::new(),
            warnings: Vec::new(),
            rounded: None,
        };
        let remote = |path: &str| Remote {
            path: path.to_owned(),
            size: Some(1),
            sha256: None,
            md5: None,
            url: url::Url::parse(&format!("https://example.org/{path}")).unwrap(),
            named_by_server: false,
            etag: None,
            blob: None,
        };
        let error = only(vec![remote("a.csv"), remote("b.csv")], &parsed, &listing).unwrap_err();
        assert_eq!(error.kind, Kind::Usage);
        assert_eq!(
            error.message,
            "-o writes one file, and s3://bucket/iris/ has 2 files"
        );
        assert_eq!(
            error.help.as_deref(),
            Some("keep one with --select, or use `--dir iris` for all of them")
        );
        assert_eq!(
            only(vec![remote("a.csv")], &parsed, &listing).unwrap().path,
            "a.csv"
        );
    }

    #[test]
    fn writing_never_replaces_a_file_that_appeared_and_force_leaves_one_file() {
        let dir = tempfile::tempdir().unwrap();
        let object = dir.path().join("object");
        fs::write(&object, b"served").unwrap();
        let folder = dir.path().join("out");
        fs::create_dir(&folder).unwrap();
        let path = folder.join("data.csv");
        fs::write(&path, b"mine").unwrap();
        let stop = Arc::new(Stop::default());
        let error = publish(&object, &path, false, Threads::default(), &stop).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), b"mine");
        let names = || -> Vec<String> {
            fs::read_dir(&folder)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(names(), ["data.csv"], "no temporary is left behind");
        publish(&object, &path, true, Threads::default(), &stop).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"served");
        assert!(!fs::metadata(&path).unwrap().permissions().readonly());
        assert_eq!(names(), ["data.csv"]);
        assert_eq!(fs::read(&object).unwrap(), b"served", "the object stays");
    }

    /// --force replaces a link at the path with the file, never the file it leads to.
    #[cfg(unix)]
    #[test]
    fn force_replaces_a_link_and_leaves_what_it_led_to() {
        let dir = tempfile::tempdir().unwrap();
        let object = dir.path().join("object");
        fs::write(&object, b"served").unwrap();
        let elsewhere = dir.path().join("elsewhere.csv");
        fs::write(&elsewhere, b"mine").unwrap();
        let path = dir.path().join("data.csv");
        std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
        let stop = Arc::new(Stop::default());
        publish(&object, &path, true, Threads::default(), &stop).unwrap();
        assert!(fs::symlink_metadata(&path).unwrap().is_file());
        assert_eq!(fs::read(&path).unwrap(), b"served");
        assert_eq!(fs::read(&elsewhere).unwrap(), b"mine");
    }

    /// the names in `folder`, sorted.
    #[cfg(unix)]
    fn names_in(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// an object as the cache keeps one, sealed read-only, in `objects/` below `dir`.
    #[cfg(unix)]
    fn sealed(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let objects = dir.join("objects");
        fs::create_dir(&objects).unwrap();
        let object = objects.join("object");
        fs::write(&object, b"served").unwrap();
        fs::set_permissions(&object, fs::Permissions::from_mode(0o444)).unwrap();
        object
    }

    /// the download's bytes are never written a second time, and the file is the person's to edit.
    #[cfg(unix)]
    #[test]
    fn a_one_off_moves_out_of_the_cache_rather_than_being_copied() {
        use std::os::unix::fs::MetadataExt as _;
        let dir = tempfile::tempdir().unwrap();
        let object = sealed(dir.path());
        let inode = fs::metadata(&object).unwrap().ino();
        let path = dir.path().join("data.csv");
        assert!(take(&object, &path, false).unwrap());
        let metadata = fs::metadata(&path).unwrap();
        assert_eq!(metadata.ino(), inode, "the same bytes, never copied");
        assert!(!metadata.permissions().readonly());
        assert_eq!(fs::read(&path).unwrap(), b"served");
        assert_eq!(names_in(dir.path()), ["data.csv", "objects"]);
        assert_eq!(names_in(&dir.path().join("objects")), Vec::<String>::new());
    }

    /// a missing folder `-o` names is made before the move, so it never turns the move into a copy.
    #[cfg(unix)]
    #[test]
    fn a_one_off_moves_into_a_folder_made_for_it() {
        use std::os::unix::fs::MetadataExt as _;
        let dir = tempfile::tempdir().unwrap();
        let object = sealed(dir.path());
        let inode = fs::metadata(&object).unwrap().ino();
        let folder = dir.path().join("new").join("sub");
        let path = folder.join("data.csv");
        assert!(take(&object, &path, false).unwrap());
        assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
        assert_eq!(names_in(&folder), ["data.csv"]);
        assert_eq!(names_in(&dir.path().join("objects")), Vec::<String>::new());
    }

    /// with --force the download takes the name of the file there, in one rename.
    #[cfg(unix)]
    #[test]
    fn force_moves_a_one_off_over_the_old_file() {
        let dir = tempfile::tempdir().unwrap();
        let object = sealed(dir.path());
        let path = dir.path().join("data.csv");
        fs::write(&path, b"mine").unwrap();
        assert!(take(&object, &path, true).unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"served");
        assert_eq!(names_in(dir.path()), ["data.csv", "objects"]);
    }

    /// an object a project links to stays sealed, or an edit could reach that project.
    #[cfg(unix)]
    #[test]
    fn an_object_with_another_name_stays_in_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let object = sealed(dir.path());
        fs::hard_link(&object, dir.path().join("placed.csv")).unwrap();
        let path = dir.path().join("data.csv");
        assert!(!take(&object, &path, false).unwrap());
        assert!(fs::metadata(&object).unwrap().permissions().readonly());
        assert_eq!(names_in(dir.path()), ["objects", "placed.csv"]);
    }

    /// the object goes back sealed, so a later run still finds the download.
    #[cfg(unix)]
    #[test]
    fn a_file_that_appeared_meanwhile_stays_and_the_object_goes_back() {
        let dir = tempfile::tempdir().unwrap();
        let object = sealed(dir.path());
        let path = dir.path().join("data.csv");
        fs::write(&path, b"mine").unwrap();
        let error = take(&object, &path, false).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), b"mine");
        assert_eq!(fs::read(&object).unwrap(), b"served");
        assert!(fs::metadata(&object).unwrap().permissions().readonly());
        assert_eq!(names_in(dir.path()), ["data.csv", "objects"]);
    }

    /// kaggle may send a competition's file inside a zip, which `-o` would write under the
    /// file's name.
    #[test]
    fn a_file_sent_inside_a_zip_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let mut zip = ::zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("train.csv", ::zip::write::SimpleFileOptions::default())
            .unwrap();
        io::Write::write_all(&mut zip, b"a,b\n1,2\n").unwrap();
        let zipped = crate::test_support::store(&cache, &zip.finish().unwrap().into_inner());
        let plain = crate::test_support::store(&cache, b"a,b\n1,2\n");
        let remote = Remote {
            path: "train.csv".to_owned(),
            size: None,
            sha256: None,
            md5: None,
            url: url::Url::parse(
                "https://api.kaggle.com/v1/competitions/data/download/titanic/train.csv",
            )
            .unwrap(),
            named_by_server: false,
            etag: None,
            blob: None,
        };
        let error = refuse_zipped(&cache, &remote, &zipped.digest).unwrap_err();
        assert_eq!(error.kind, Kind::Usage);
        assert_eq!(
            error.help.as_deref(),
            Some("use `--dir train` to unpack it into a folder")
        );
        refuse_zipped(&cache, &remote, &plain.digest).unwrap();
        // a listing names the file, and a shell would run what its name holds
        let listed = Remote {
            path: "$(touch PWNED).csv".to_owned(),
            ..remote
        };
        let mut zip = ::zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file(&listed.path, ::zip::write::SimpleFileOptions::default())
            .unwrap();
        io::Write::write_all(&mut zip, b"a,b\n1,2\n").unwrap();
        let zipped = crate::test_support::store(&cache, &zip.finish().unwrap().into_inner());
        let error = refuse_zipped(&cache, &listed, &zipped.digest)
            .unwrap_err()
            .told();
        let quoted = if cfg!(windows) {
            r#"use `--dir "<folder>"` to unpack it into a folder"#
        } else {
            "use `--dir '$(touch PWNED)'` to unpack it into a folder"
        };
        assert_eq!(error.help.as_deref(), Some(quoted));
        assert_eq!(
            unpack_instead("-rf.zip"),
            "use `--dir ./-rf` to unpack it into a folder",
            "a folder fetchloom would read as an option"
        );
    }

    /// another run of the same link may write the file between this run's look and its write,
    /// taking the bytes out of the cache or not. a file holding other bytes stays as it is.
    #[test]
    fn a_file_another_run_wrote_meanwhile_is_kept_only_with_the_same_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let context = Context::new(crate::test_support::plain_output(
            crate::output::Level::Quiet,
        ));
        let served = b"served";
        let remote = Remote {
            path: "data.csv".to_owned(),
            size: None,
            sha256: None,
            md5: None,
            url: url::Url::parse("https://example.org/data.csv").unwrap(),
            named_by_server: false,
            etag: None,
            blob: None,
        };
        let arrived = Arrived {
            fetched: Fetched {
                digest: crate::digest::sha256(served),
                size: served.len() as u64,
                moved: 0,
                kept: 0,
                name: None,
                origin: Origin::Cache,
                version: None,
                began: None,
                arrived: None,
                asked: std::time::Duration::ZERO,
            },
            from: None,
        };
        let digest = arrived.fetched.digest;
        // the path was free when the run looked, before it waited for the other run
        let known = Known {
            found: Some(Existing::Missing),
            held: None,
        };
        for (index, (cached, there)) in [
            (true, &served[..]),
            (false, &served[..]),
            (true, &b"mine"[..]),
            (false, &b"mine"[..]),
        ]
        .into_iter()
        .enumerate()
        {
            if cached {
                crate::test_support::store(&cache, served);
            } else if cache.find(&digest, None).is_some() {
                cache.drop_object(&digest).unwrap();
            }
            let path = dir.path().join(index.to_string()).join("data.csv");
            fs::create_dir(path.parent().unwrap()).unwrap();
            fs::write(&path, there).unwrap();
            let destination = Destination {
                shown: path.display().to_string(),
                path: path.clone(),
                decompressing: None,
            };
            let settled = settle(
                &context,
                &cache,
                &remote,
                &arrived,
                false,
                &destination,
                &known,
            );
            if there == served {
                let (written, done) = settled.unwrap().unwrap();
                assert_eq!(written, path, "{index}");
                assert_eq!(done.files[0].method, None, "{index}: nothing was written");
            } else {
                // refused, or the bytes are gone and the run downloads them again
                assert!(!matches!(settled, Ok(Some(_))), "{index}");
            }
            assert_eq!(fs::read(&path).unwrap(), there, "{index}");
        }
    }
}
