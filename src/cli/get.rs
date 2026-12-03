//! `fetchloom get <link>...`: datasets or files into new folders, once, through the projects'
//! cache. a second run moves no bytes when nothing changed; a failed link lets the rest finish.

mod file;
mod folder;
mod preview;
mod remembered;

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use serde::Serialize;
use tokio::task::JoinSet;

use self::folder::{Outcome, check, put_all};
use super::args::Get;
use super::fetch::{self, Job};
use super::sync as engine;
use super::sync::arrange::doubtful;
use super::sync::unpack::{self as unpacking, Unpack};
use super::{Context, links, open_cache};
use crate::archive::{self, Packed, System};
use crate::cache::{Cache, UrlRecord, decompressed_key};
use crate::digest::{Block, Sha256};
use crate::error::{Error, FileFailure, Kind};
use crate::name;
use crate::net::{self, Fetched, Net, Origin};
use crate::output::{Output, Warning};
use crate::place::Method;
use crate::plan::{self, Patterns, Plan};
use crate::project::lock::LockedFile;
use crate::project::manifest::{self, Manifest};
use crate::source::list::Checksum;
use crate::source::search::is_search;
use crate::source::{Listing, Parsed, Reference, Remote};
use crate::units;

/// what `get` did, as `--json` prints it.
#[derive(Serialize)]
pub(super) struct Report {
    /// the file `-o` names, or none when get filled folders.
    file: Option<PathBuf>,
    /// the folder of the one link asked for, or none when several were.
    folder: Option<PathBuf>,
    files: Vec<Got>,
    /// what happened to each link, in the order given.
    items: Vec<Item>,
    /// for `--dry-run`, what the get would change, shaped as a dry run of add shapes it.
    #[serde(flatten)]
    dry: Option<Dry>,
}

#[derive(Serialize)]
struct Dry {
    dry_run: bool,
    changes: engine::arrange::Changes,
}

#[derive(Clone, Serialize)]
struct Got {
    path: String,
    size: u64,
    sha256: Sha256,
    url: String,
    origin: Origin,
    /// how the file was put into the folder, or none when it was there already.
    method: Option<Written>,
    /// the archive the file was unpacked from, by its path in the download.
    unpacked_from: Option<String>,
}

/// how get wrote a file: as a folder is filled, or, for the file `-o` writes from a download
/// nothing else needs, by moving the cache's copy there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Written {
    Reflink,
    Hardlink,
    Copy,
    Move,
}

impl From<Method> for Written {
    fn from(method: Method) -> Written {
        match method {
            Method::Reflink => Written::Reflink,
            Method::Hardlink => Written::Hardlink,
            Method::Copy => Written::Copy,
        }
    }
}

#[derive(Serialize)]
struct Item {
    /// the link as given, a secret in it masked.
    reference: String,
    status: &'static str,
    folder: Option<PathBuf>,
    files: Vec<Got>,
    error: Option<Problem>,
}

/// why one link failed, in the form of the document's own errors.
#[derive(Serialize)]
struct Problem {
    kind: &'static str,
    message: String,
    details: Vec<String>,
    help: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    failures: Vec<FileFailure>,
}

impl Item {
    fn done(link: &str, done: &Done) -> Item {
        Item {
            reference: shown(link),
            status: "ok",
            folder: Some(done.folder.clone()),
            files: done.files.clone(),
            error: None,
        }
    }

    fn failed(link: &str, error: &Error) -> Item {
        Item {
            reference: shown(link),
            status: "error",
            folder: None,
            files: Vec::new(),
            error: Some(Problem {
                kind: error.kind.name(),
                message: error.message.clone(),
                details: error.details.clone(),
                help: error.help.as_deref().map(str::to_owned),
                failures: error.failures.to_vec(),
            }),
        }
    }
}

struct Done {
    folder: PathBuf,
    files: Vec<Got>,
}

/// a link resolved and checked, with the downloads it needs.
struct Wanted {
    parsed: Parsed,
    listing: Listing,
    files: Vec<Remote>,
    jobs: Vec<Job>,
    /// the folder `--dir` names for the one link.
    chosen: Option<PathBuf>,
    /// the folder `--dir` names for several links, each in a folder of its own inside it.
    parent: Option<PathBuf>,
    extract: bool,
    decompress: bool,
    /// the hash `--sha256` or the link's line asks the one file to have.
    expected: Option<Expected>,
    /// what the link is remembered by, when only its source can list it.
    key: Option<String>,
}

pub(super) async fn run(context: &Context, args: Get) -> Result<Report, Error> {
    run_links(context, args)
        .await
        .map_err(|error| unprojected(context.offline, error))
}

async fn run_links(context: &Context, args: Get) -> Result<Report, Error> {
    if let Some(path) = &args.output {
        file::usage(path, &args.links, args.input_file.is_some())?;
    }
    for path in args.output.iter().chain(&args.dir) {
        warn_tilde(context, path);
    }
    if context.mirrors.mirrors.only {
        return Err(super::fetch::mirrors::refused(
            context,
            "get fetches each link from its source",
        ));
    }
    let mut asked = links(context, &args).await?;
    if let Some(sha256) = args.sha256 {
        let [one] = asked.as_mut_slice() else {
            return Err(Error::new(
                Kind::Usage,
                format!(
                    "--sha256 checks one file, and this get has {}",
                    units::count(asked.len() as u64, "link", "links")
                ),
            )
            .help(format!(
                "run one `{}` for each file to check",
                crate::suggested::command("get --sha256")
            )));
        };
        if let Some(listed) = &one.expected
            && listed.checksum != Checksum::Sha256(sha256)
        {
            return Err(Error::new(
                Kind::Usage,
                format!("--sha256 and {} give two hashes", listed.named()),
            )
            .help("leave out --sha256, or give the hash the file has"));
        }
        one.expected.get_or_insert(Expected::flag(sha256));
    }
    let net = Arc::new(context.net());
    if args.dry.dry_run {
        return preview::run(context, &net, &args, &asked).await;
    }
    if let [one] = asked.as_slice()
        && args.input_file.is_none()
    {
        return one_link(context, &net, &args, one.clone()).await;
    }
    many(context, &net, &args, &asked).await
}

/// `error` in the words of a run that keeps no project, so no help names data.toml or a pin.
/// `offline` says what turned offline mode on.
fn unprojected(offline: net::Offline, mut error: Error) -> Error {
    let reworded = |help: &str| -> Option<String> {
        if help == net::MOVED_HELP {
            Some("check the link in a browser. if it moved, run get with the new link".to_owned())
        } else if help == crate::source::UNKNOWN_HELP {
            Some("check the id in a browser, then run get with the right one. a dataset that was removed cannot be fetched".to_owned())
        } else if help == offline.unlearned_help() {
            Some(format!(
                "{} to download it once. after that, `{}` reuses it",
                offline.retry(),
                crate::suggested::command("get <link> --offline")
            ))
        } else if help.contains(archive::FILE_PACKED_HELP) {
            Some(help.replace(archive::FILE_PACKED_HELP, KEEP_PACKED))
        } else if help == archive::FILE_DAMAGED_HELP {
            Some(format!(
                "ask the file's owner for a fixed copy, or {KEEP_PACKED}"
            ))
        } else {
            None
        }
    };
    if let Some(help) = error.help.as_deref().and_then(reworded) {
        error = error.help(help);
    }
    for failure in &mut error.failures {
        if let Some(help) = failure.help.as_deref().and_then(reworded) {
            failure.help = Some(help);
        }
    }
    error
}

/// how a get keeps a single compressed file packed, in place of a project's words for it.
const KEEP_PACKED: &str = "leave out --decompress to keep the file packed";

/// the refusal of a file get would decompress, for `why` its name without the ending is no name a
/// file may take; `one` when the file is the one a link names, which no `--exclude` leaves out.
fn refused_name(why: String, one: bool) -> Error {
    let help = if one {
        "leave out --decompress to keep it packed"
    } else {
        "leave it out with --exclude, or leave out --decompress to keep it packed"
    };
    Error::new(Kind::SourceInvalid, why).help(help)
}

/// a link to fetch, and the SHA-256 its one file must have when one was given.
#[derive(Clone)]
struct Asked {
    link: String,
    expected: Option<Expected>,
}

/// the SHA-256 or MD5 a file must have, and where it was given.
#[derive(Clone)]
struct Expected {
    checksum: Checksum,
    /// the line of a list that gave it, as `line 2 of links.txt`, or none for `--sha256`.
    line: Option<String>,
}

impl Expected {
    /// the hash `--sha256` gives.
    fn flag(sha256: Sha256) -> Expected {
        Expected {
            checksum: Checksum::Sha256(sha256),
            line: None,
        }
    }

    /// the SHA-256 the file must have, when that is the hash given.
    fn sha256(&self) -> Option<Sha256> {
        match self.checksum {
            Checksum::Sha256(sha256) => Some(sha256),
            Checksum::Md5(_) => None,
        }
    }

    /// how messages name the hash: `--sha256`, or the SHA-256 or MD5 on a line of a list.
    fn named(&self) -> String {
        let function = match self.checksum {
            Checksum::Sha256(_) => "SHA-256",
            Checksum::Md5(_) => "MD5",
        };
        match &self.line {
            None => "--sha256".to_owned(),
            Some(line) => format!("the {function} on {line}"),
        }
    }

    /// `error`, a download whose bytes have another MD5 than the one given, in words that name
    /// the file and where its MD5 was given; any other error as it is.
    fn reworded(&self, path: &str, mut error: Error) -> Error {
        if matches!(self.checksum, Checksum::Md5(_)) && error.kind == Kind::IntegrityMismatch {
            error.message = format!("{path} does not match {}", self.named());
            error = error.help(self.help());
        }
        error
    }

    /// what to do about bytes other than the hash names.
    fn help(&self) -> String {
        let given = match &self.line {
            None => "the hash given to --sha256".to_owned(),
            Some(line) => format!("the hash on {line}"),
        };
        format!("check {given}, or ask the file's owner which bytes are right")
    }
}

/// the links to fetch: those on the command line, then those `--input-file` lists, with any SHA-256
/// its line gives. only a link alone may be search words, as several download together.
async fn links(context: &Context, args: &Get) -> Result<Vec<Asked>, Error> {
    context.stop.check()?;
    if args.input_file.is_none()
        && let Some(words) = super::add::one_search(&args.links, false)?
    {
        return Ok(vec![Asked {
            link: words,
            expected: None,
        }]);
    }
    let links = &args.links;
    let several = links.len() > 1 || args.input_file.is_some();
    if several && let Some(word) = links.iter().find(|link| is_search(link)) {
        let error = Error::new(
            Kind::Usage,
            format!("\"{word}\" is not a link, a DOI or an id"),
        )
        .detail("several links download together, so each one names what it fetches");
        if links.len() == 1 {
            return Err(error.help(format!(
                "find its id with `{}`, then pass that",
                crate::suggested::anywhere(&format!(
                    "search {}",
                    crate::suggested::shell_word(word)
                ))
            )));
        }
        let example = if links.iter().all(|link| is_search(link)) {
            links.join(" ")
        } else {
            "fashion mnist".to_owned()
        };
        return Err(error.help(format!(
            "quote the words of one search, as in `{}`, or get one dataset at a time",
            crate::suggested::command(&format!("get \"{example}\""))
        )));
    }
    let mut asked = Vec::with_capacity(links.len());
    for link in links {
        asked.push(Asked {
            link: super::ftp::over_https(context, link).await?,
            expected: None,
        });
    }
    let Some(path) = &args.input_file else {
        return Ok(asked);
    };
    let listed = links::read(
        path,
        context.settings.most_files.value,
        &context.output,
        &context.stop,
    )
    .await?;
    asked.extend(listed.into_iter().map(|listed| Asked {
        expected: listed.checksum.map(|checksum| Expected {
            checksum,
            line: Some(listed.at),
        }),
        link: listed.link,
    }));
    Ok(asked)
}

/// warns of a path that starts with a folder named `~`, as a quoted `~` reaches fetchloom: it
/// reads as the home folder, and get makes a folder of that name here.
fn warn_tilde(context: &Context, path: &Path) {
    let mut parts = path.components();
    if parts.next() != Some(std::path::Component::Normal(std::ffi::OsStr::new("~"))) {
        return;
    }
    let shown = path.display();
    let home = std::env::home_dir().map_or_else(
        || "the whole path of your home folder".to_owned(),
        |home| home.join(parts.as_path()).display().to_string(),
    );
    context.output.warn_with(
        Warning::PathTilde,
        &format!(
            "{shown} starts with a folder named ~ here, not your home folder, since a shell turns ~ into it only outside quotes"
        ),
        &format!("write {home}, or ./{shown} to keep a folder named ~"),
    );
}

/// a link or search words alone: into the file `-o` names, the folder `--dir` names, or one named
/// after the download.
async fn one_link(
    context: &Context,
    net: &Arc<Net>,
    args: &Get,
    asked: Asked,
) -> Result<Report, Error> {
    let mut link = asked.link;
    super::search::refuse_local(&link, false)?;
    if is_search(&link) {
        link = super::search::pick(context, net.as_ref(), &link, "get").await?;
    }
    let mut parsed =
        Reference::parse(&link).map_err(|error| super::typed::scheme_meant(error, &link, "get"))?;
    parsed.reference = parsed.reference.taking_page(args.web_page);
    engine::tell_raw(&context.output, &link, &parsed.reference);
    let cache = open_cache()?;
    let key = remembered::key(args, &parsed);
    // offline, what the link kept last time stands in for a listing only its source can give
    let offline = key.as_deref().filter(|_| context.offline.enabled());
    if let (Some(path), Some(key)) = (&args.output, offline)
        && let Some((file, done)) =
            file::again_offline(context, net, &cache, args, path, &parsed, key).await?
    {
        return Ok(wrote(context, args, &link, file, &done));
    }
    let remembered = offline
        .and_then(|key| cache.vouched_url_record(key, None))
        .and_then(|kept| {
            remembered::listing(
                &parsed,
                &kept,
                asked.expected.as_ref().and_then(Expected::sha256),
            )
        });
    let (listing, files) = if let Some(listing) = remembered {
        let files = selected(args, &parsed, &listing)?;
        (listing, files)
    } else {
        let listing = listed(context, net, args, (&link, &parsed)).await?;
        let files = told(context, args, &parsed, &listing)?;
        (listing, files)
    };
    if let Some(path) = &args.output {
        let (file, done) = file::one(
            context,
            net,
            &cache,
            args,
            path,
            (&parsed, &listing, files),
            key.as_deref(),
        )
        .await?;
        return Ok(wrote(context, args, &link, file, &done));
    }
    let mut wanted = prepare(
        &cache,
        args,
        (args.dir.as_deref(), None),
        (parsed, listing, files),
        asked.expected,
    )?;
    hint_shards(context, &wanted);
    let cached = in_cache(&cache, &wanted.jobs);
    let plan = approve(context, &cache, &wanted.jobs, &cached)?;
    let started = Instant::now();
    let jobs = std::mem::take(&mut wanted.jobs);
    // nothing is placed before every file is in, so a download cancelled at its question
    // changed nothing
    let fetched = fetch::all(context, net, &cache, (jobs, cached), plan)
        .await
        .map_err(Error::unchanged)?;
    let done = finish(
        context,
        &cache,
        wanted,
        fetched,
        Some(started),
        (&mut Taken::default(), true),
    )
    .await?;
    context.output.answer(&done.folder.display().to_string());
    tell_next(context, args, &link);
    Ok(Report {
        file: None,
        folder: Some(done.folder.clone()),
        files: done.files.clone(),
        items: vec![Item::done(&link, &done)],
        dry: None,
    })
}

/// tells the file `-o` wrote and what to do next, and reports it.
fn wrote(context: &Context, args: &Get, link: &str, file: PathBuf, done: &Done) -> Report {
    context.output.answer(&file.display().to_string());
    tell_next(context, args, link);
    Report {
        file: Some(file),
        folder: Some(done.folder.clone()),
        files: done.files.clone(),
        items: vec![Item::done(link, done)],
        dry: None,
    }
}

/// a source's refusal to list a link offline, with what works offline for get, which keeps no
/// project. `offline` says what turned offline mode on, so the help says how to turn it off.
fn unlisted_offline(offline: net::Offline, error: Error) -> Error {
    if error.kind != Kind::OfflineMissing {
        return error;
    }
    error.help(format!(
        "{}. after that, a link that keeps one file works offline too",
        offline.retry()
    ))
}

/// several links in one run, resolved and downloaded together, each placed in a folder of its own.
/// a link that fails stays in the report while the others go on, and is named in the run's error.
async fn many(
    context: &Context,
    net: &Arc<Net>,
    args: &Get,
    asked: &[Asked],
) -> Result<Report, Error> {
    let cache = open_cache()?;
    let links: Vec<String> = asked.iter().map(|asked| asked.link.clone()).collect();
    let links = links.as_slice();
    let resolved = resolve_all(context, net, &cache, args, links).await?;
    let mut wanted = Vec::with_capacity(links.len());
    for ((link, asked), resolved) in links.iter().zip(asked).zip(resolved) {
        let prepared = resolved.and_then(|found| {
            prepare(
                &cache,
                args,
                (None, args.dir.as_deref()),
                found,
                asked.expected.clone(),
            )
        });
        match &prepared {
            Ok(wanted) => hint_shards(context, wanted),
            Err(error) => tell_failed(context, link, error),
        }
        wanted.push(prepared);
    }
    let mut jobs = Vec::new();
    let mut owners = Vec::new();
    for (index, item) in wanted.iter_mut().enumerate() {
        if let Ok(item) = item {
            owners.extend(std::iter::repeat_n(index, item.jobs.len()));
            jobs.append(&mut item.jobs);
        }
    }
    let cached = in_cache(&cache, &jobs);
    let plan = approve(context, &cache, &jobs, &cached)?;
    let mut fetched: Vec<Vec<Result<Fetched, Error>>> = links.iter().map(|_| Vec::new()).collect();
    if !jobs.is_empty() {
        let fetched_all = fetch::apart(context, net, &cache, (jobs, cached), plan)
            .await
            .map_err(Error::unchanged)?;
        for (owner, result) in owners.into_iter().zip(fetched_all) {
            fetched[owner].push(result);
        }
    }
    let mut items = Vec::with_capacity(links.len());
    let mut failed = Vec::new();
    let mut taken = Taken::default();
    for (index, ((link, wanted), fetched)) in links.iter().zip(wanted).zip(fetched).enumerate() {
        let wanted = match wanted {
            Ok(wanted) => wanted,
            Err(error) => {
                let error = unprojected(context.offline, error);
                items.push(Item::failed(link, &error));
                failed.push((index, error));
                continue;
            }
        };
        let last = index + 1 == links.len();
        match settle(context, &cache, wanted, fetched, (&mut taken, last)).await {
            Ok(done) => {
                context.output.answer(&done.folder.display().to_string());
                items.push(Item::done(link, &done));
            }
            // the run's error, told next, names it
            Err(error) => {
                let error = unprojected(context.offline, error);
                items.push(Item::failed(link, &error));
                failed.push((index, error));
            }
        }
    }
    let placed: usize = items.iter().map(|item| item.files.len()).sum();
    let report = Report {
        file: None,
        folder: None,
        files: Vec::new(),
        items,
        dry: None,
    };
    if failed.is_empty() {
        context.output.done(
            "Finished",
            &format!(
                "{} · {}",
                units::count(links.len() as u64, "link", "links"),
                units::count(placed as u64, "file", "files")
            ),
        );
        return Ok(report);
    }
    Err(some_failed(links, &failed).with_report(&report))
}

/// resolves every link at once within the network's limits, each to its listing or to why it
/// could not be, in the links' order. only an interruption stops them all.
async fn resolve_all(
    context: &Context,
    net: &Arc<Net>,
    cache: &Cache,
    args: &Get,
    links: &[String],
) -> Result<Vec<Result<Resolved, Error>>, Error> {
    let mut results: Vec<Option<Result<Resolved, Error>>> = links.iter().map(|_| None).collect();
    let mut tasks = JoinSet::new();
    let mut asked = Vec::new();
    for (index, link) in links.iter().enumerate() {
        let mut parsed = match Reference::parse(link) {
            Ok(parsed) => parsed,
            Err(error) => {
                results[index] = Some(Err(error));
                continue;
            }
        };
        parsed.reference = parsed.reference.taking_page(args.web_page);
        engine::tell_raw(&context.output, link, &parsed.reference);
        // offline, what the link kept last time stands in for a listing only its source can give
        if let Some(listing) = remembered::key(args, &parsed)
            .filter(|_| context.offline.enabled())
            .and_then(|key| cache.vouched_url_record(&key, None))
            .and_then(|kept| remembered::listing(&parsed, &kept, None))
        {
            let files = selected(args, &parsed, &listing);
            results[index] = Some(files.map(|files| (parsed, listing, files)));
            continue;
        }
        // a list comes from a file anyone could have written, as data.toml does
        if index < args.links.len() {
            net.trust(parsed.reference.written_origin());
        }
        if !engine::resolves_locally(&parsed.reference) {
            asked.push(parsed.reference.shown());
        }
        let net = net.clone();
        let select = crate::glob::patterns_of(&wanted_patterns(args, &parsed));
        let offline = context.offline;
        tasks.spawn(async move {
            let listing = parsed
                .reference
                .resolve_in(&*net, &select)
                .await
                .map_err(|error| unlisted_offline(offline, error));
            (index, parsed, listing)
        });
    }
    let _waiting = match asked.as_slice() {
        [] => None,
        [only] => Some(context.output.wait("Resolving", only.clone())),
        several => Some(context.output.wait(
            "Resolving",
            units::count(several.len() as u64, "link", "links"),
        )),
    };
    while let Some(joined) = tasks.join_next().await {
        let (index, parsed, resolved) =
            joined.map_err(|err| Error::task_ended("resolving", &err))?;
        let resolved = match resolved {
            Err(error) if error.kind == Kind::Interrupted => {
                tasks.abort_all();
                return Err(error);
            }
            Err(error) => {
                let link = links[index].as_str();
                Err(super::add::near_miss(context, net, ("get", link), &parsed, error).await)
            }
            Ok(listing) => {
                told(context, args, &parsed, &listing).map(|files| (parsed, listing, files))
            }
        };
        results[index] = Some(resolved);
    }
    Ok(results
        .into_iter()
        .map(|result| {
            result
                .unwrap_or_else(|| Err(Error::new(Kind::LocalIo, "resolving stopped unexpectedly")))
        })
        .collect())
}

/// the files a resolved link keeps and the downloads they need. a lone link checks its known
/// destination before downloading; batches check once final names and suffixes are known.
fn prepare(
    cache: &Cache,
    args: &Get,
    (chosen, parent): (Option<&Path>, Option<&Path>),
    (parsed, listing, files): Resolved,
    expected: Option<Expected>,
) -> Result<Wanted, Error> {
    if let Some(expected) = &expected {
        one_file(&files, expected, &parsed)?;
    }
    let (extract, decompress) = (!args.no_extract, args.decompress);
    // before any byte moves; a name a download may still change is refused once the file came
    for remote in files
        .iter()
        .filter(|remote| decompress && !crate::source::may_rename(remote, &remote.path))
    {
        if let Some(Err(why)) = archive::decompressed_as(decompress, &remote.path) {
            return Err(refused_name(why, files.len() == 1));
        }
    }
    let (names, foreseen) = foresee(cache, &files, (extract, decompress));
    // a batch's final folder can gain a suffix or a server-provided name after downloading
    let lone = (args.input_file.is_none() && args.links.len() == 1).then(|| {
        folder_for(
            chosen,
            parent,
            &listing,
            &parsed,
            &unwrapped(&files, &names),
        )
    });
    if let Some(lone) = &lone {
        check(lone, foreseen.as_deref())?;
    }
    let jobs: Vec<Job> = files
        .iter()
        .zip(&names)
        .map(|(remote, name)| {
            let mut job = fetch::listed_job(remote, name, extract);
            job.fetch.listed = listing.listed(remote);
            job.fetch.page = args.web_page;
            job.fetch.decompressed =
                archive::decompressed_as(decompress, name).and_then(Result::ok);
            job.fetch.stated = expected.as_ref().and_then(Expected::sha256);
            // a line's MD5 is checked as the bytes arrive, as a source's is
            if let Some(Expected {
                checksum: Checksum::Md5(md5),
                ..
            }) = &expected
            {
                job.fetch.expect.md5 = Some(*md5);
                job.fetch.revalidate = false;
            }
            let placed = lone
                .as_deref()
                .filter(|_| !job.fetch.unpacks())
                .map(|lone| folder::within(lone, name));
            job.fetch.held = held(cache, &job, placed.as_deref());
            job
        })
        .collect();
    vet(cache, &files, &names, (extract, decompress))?;
    Ok(Wanted {
        key: remembered::key(args, &parsed),
        parsed,
        listing,
        files,
        jobs,
        chosen: chosen.map(Path::to_path_buf),
        parent: parent.map(Path::to_path_buf),
        extract,
        decompress,
        expected,
    })
}

/// the bytes a download that asks whether its link changed may find unchanged: what it served last
/// time, while the cache holds them or the file at `placed`, where it would go, has them.
fn held(cache: &Cache, job: &Job, placed: Option<&Path>) -> Option<Sha256> {
    if !job.fetch.revalidate {
        return None;
    }
    let record = cache.vouched_url_record(job.fetch.url.as_str(), None)?;
    let there = || {
        placed.is_some_and(|path| {
            std::fs::metadata(path).is_ok_and(|found| found.is_file() && found.len() == record.size)
                && Sha256::of_file(path, Block::sized(record.size.saturating_add(1)))
                    .is_ok_and(|digest| digest == record.sha256)
        })
    };
    (job.fetch.remembered(cache).is_some() || there()).then_some(record.sha256)
}

/// hints `--no-extract` before anything downloads when the files a link keeps are numbered tar
/// shards that would unpack.
fn hint_shards(context: &Context, wanted: &Wanted) {
    if wanted.extract
        && context.output.shows_hints()
        && let Some(shards) = archive::shards(wanted.files.iter().map(|file| file.path.as_str()))
    {
        context
            .output
            .hint(&shards.hint(&wanted.parsed.reference.shown(), "--no-extract", None));
    }
}

/// refuses a hash for anything but one file, and a file whose source states another hash,
/// before it downloads.
fn one_file(files: &[Remote], expected: &Expected, parsed: &Parsed) -> Result<(), Error> {
    let [file] = files else {
        let help = match &expected.line {
            None => "keep one file with --select, or leave out --sha256".to_owned(),
            Some(line) => format!("list a link to one file on {line}, or leave its hash off"),
        };
        return Err(Error::new(
            Kind::Usage,
            format!(
                "{} checks one file, and {} has {}",
                expected.named(),
                parsed.reference.shown(),
                units::count(files.len() as u64, "file", "files")
            ),
        )
        .help(help));
    };
    let differs = match expected.checksum {
        Checksum::Sha256(sha256) => file
            .sha256
            .filter(|stated| *stated != sha256)
            .map(|stated| ("sha256", sha256.hex(), stated.hex())),
        Checksum::Md5(md5) => file
            .md5
            .filter(|stated| *stated != md5)
            .map(|stated| ("md5", md5.hex(), stated.hex())),
    };
    match differs {
        Some((function, given, stated)) => Err(Error::new(
            Kind::IntegrityMismatch,
            format!("{} is not the file {} names", file.path, expected.named()),
        )
        .detail(format!(
            "expected {function} {given}, the source states {stated}"
        ))
        .help(expected.help())),
        None => Ok(()),
    }
}

/// the downloads of one of several links put in place, or every one of its files that failed.
async fn settle(
    context: &Context,
    cache: &Cache,
    wanted: Wanted,
    fetched: Vec<Result<Fetched, Error>>,
    taken: (&mut Taken, bool),
) -> Result<Done, Error> {
    let labels: Vec<String> = wanted.files.iter().map(|file| file.path.clone()).collect();
    let mut found = Vec::with_capacity(fetched.len());
    let mut failed = Vec::new();
    for (index, result) in fetched.into_iter().enumerate() {
        match result {
            Ok(fetched) => found.push(fetched),
            Err(error) => failed.push((index, error)),
        }
    }
    if let Some(error) = fetch::together(&labels, failed) {
        return Err(match (&wanted.expected, labels.as_slice()) {
            (Some(expected), [path]) => expected.reworded(path, error),
            _ => error,
        });
    }
    finish(context, cache, wanted, found, None, taken).await
}

/// checks what arrived, unpacks archives and puts each file in the link's folder unless an earlier
/// link took it; the `last` link marks the run finishing, and a lone link is timed from `started`.
async fn finish(
    context: &Context,
    cache: &Cache,
    wanted: Wanted,
    fetched: Vec<Fetched>,
    started: Option<Instant>,
    (taken, last): (&mut Taken, bool),
) -> Result<Done, Error> {
    let Wanted {
        parsed,
        listing,
        files,
        chosen,
        parent,
        extract,
        decompress,
        expected,
        key,
        ..
    } = wanted;
    let paths: Vec<String> = files
        .iter()
        .zip(&fetched)
        .map(|(remote, fetched)| {
            let path = match fetched.name.as_deref().and_then(name::sanitize) {
                Some(given) if remote.named_by_server => given,
                _ => remote.path.clone(),
            };
            fetch::wrapped(cache, remote, path, &fetched.digest)
        })
        .collect();
    let folder = folder_for(
        chosen.as_deref(),
        parent.as_deref(),
        &listing,
        &parsed,
        &unwrapped(&files, &paths),
    );
    let folder = if chosen.is_some() {
        folder
    } else {
        unclaimed(folder, taken)
    };
    if chosen.is_none() {
        folder::check_generated_root(&folder)?;
    }
    tell_fetched(context, &paths, &fetched, &files, started);
    vouch(&folder, &paths, &fetched, expected.as_ref(), taken)?;
    let mut locked: Vec<LockedFile> = files
        .iter()
        .zip(&paths)
        .zip(&fetched)
        .map(|((remote, path), fetched)| LockedFile {
            path: path.clone(),
            size: fetched.size,
            sha256: fetched.digest,
            md5: remote.md5,
            // what get reports, so a secret in the link stays masked
            url: crate::shown::Shown(&remote.url).to_string(),
            unpacks_to: None,
        })
        .collect();
    let unpacked = unpack(context, cache, &mut locked, &folder, (extract, decompress)).await?;
    let planned = planned(cache, &locked, unpacked.trees)?;
    let placed: Vec<String> = planned
        .targets
        .iter()
        .map(|target| target.path.clone())
        .collect();
    check(&folder, Some(&placed))?;
    let named = (chosen.is_some(), last);
    let outcomes = put_all(context, cache, &folder, &planned.targets, named)?;
    unpacking::drop_archives(cache, &unpacked.archives, None, context.threads);
    if let (Some(key), [remote], [fetched]) = (&key, files.as_slice(), fetched.as_slice()) {
        remembered::keep(cache, key, &remote.path, fetched.digest, fetched.size);
    }
    let folder = std::path::absolute(&folder).unwrap_or(folder);
    let origins: HashMap<&str, Origin> = locked
        .iter()
        .zip(&fetched)
        .map(|(file, fetched)| (file.path.as_str(), fetched.origin))
        .collect();
    let files = planned
        .targets
        .iter()
        .zip(outcomes)
        .map(|(target, outcome)| {
            let file = target.file;
            Got {
                path: target.path.clone(),
                size: target.size,
                sha256: target.sha256,
                url: file.url.clone(),
                origin: origins
                    .get(file.path.as_str())
                    .copied()
                    .unwrap_or(Origin::Cache),
                method: match outcome {
                    Outcome::Placed(method) | Outcome::Replaced(method) => Some(method.into()),
                    Outcome::AlreadyThere => None,
                },
                unpacked_from: file.unpacks_to.is_some().then(|| file.path.clone()),
            }
        })
        .collect();
    Ok(Done { folder, files })
}

/// the checks between a download and its placing: the hash `--sha256` or the link's line asks
/// for, and a folder no earlier link of the run took, which then counts as taken.
fn vouch(
    folder: &Path,
    paths: &[String],
    fetched: &[Fetched],
    expected: Option<&Expected>,
    taken: &mut Taken,
) -> Result<(), Error> {
    if let ([path], [found], Some(expected)) = (paths, fetched, expected)
        && let Some(sha256) = expected.sha256()
    {
        matches_sha256(path, &found.digest, &sha256, expected)?;
    }
    // a folder another link filled could hold files of the same name, which its bytes in the
    // cache would let this link replace
    if !taken.claim(folder) {
        return Err(Error::new(
            Kind::LocalNotEmpty,
            format!(
                "{} already holds the files of another link in this run",
                folder.display()
            ),
        )
        .help("fetch these links in separate runs, each with its own --dir folder"));
    }
    Ok(())
}

fn matches_sha256(
    path: &str,
    digest: &Sha256,
    sha256: &Sha256,
    expected: &Expected,
) -> Result<(), Error> {
    if sha256 == digest {
        return Ok(());
    }
    Err(Error::new(
        Kind::IntegrityMismatch,
        format!("{path} does not match {}", expected.named()),
    )
    .detail(format!(
        "expected sha256 {}, got {}",
        sha256.hex(),
        digest.hex()
    ))
    .help(expected.help()))
}

/// the folders the links of one run filled, folded as [`name::fold`] does on every system, since
/// windows and macos see `Data` and `data` as one, and resolved through links and junctions.
#[derive(Default)]
struct Taken(std::collections::HashSet<String>);

impl Taken {
    fn key(folder: &Path) -> String {
        let whole = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
        name::fold(&resolved(&whole).to_string_lossy())
    }

    fn holds(&self, folder: &Path) -> bool {
        self.0.contains(&Self::key(folder))
    }

    /// takes `folder` for one link, or says another link took it already.
    fn claim(&mut self, folder: &Path) -> bool {
        self.0.insert(Self::key(folder))
    }
}

/// `path` with the longest part of it that exists resolved, links and all, and the rest kept.
fn resolved(path: &Path) -> PathBuf {
    let mut missing = Vec::new();
    let mut existing = path;
    loop {
        if let Ok(real) = std::fs::canonicalize(existing) {
            return missing
                .iter()
                .rev()
                .fold(real, |whole, part| whole.join(part));
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(part)) => {
                missing.push(part);
                existing = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// `folder`, or the first of `folder-2`, `folder-3` and on that no earlier link of the run took.
fn unclaimed(folder: PathBuf, taken: &Taken) -> PathBuf {
    if !taken.holds(&folder) {
        return folder;
    }
    let name = folder.file_name().map_or_else(
        || "download".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    );
    (2..=u32::MAX)
        .map(|number| folder.with_file_name(format!("{name}-{number}")))
        .find(|candidate| !taken.holds(candidate))
        .unwrap_or(folder)
}

/// a link as reports show it, a secret in it masked.
fn shown(link: &str) -> String {
    crate::shown::mask_query(link.trim()).into_owned()
}

/// says at once that one of several links failed before the downloads, as the others go on.
fn tell_failed(context: &Context, link: &str, error: &Error) {
    context
        .output
        .step("Failed", &format!("{} · {}", shown(link), error.message));
}

/// one error for the links that failed, of the first one's kind, naming each link once in order,
/// those that failed alike under one line. every link keeps its own error in the report.
fn some_failed(links: &[String], failed: &[(usize, Error)]) -> Error {
    let Some((_, first)) = failed.first() else {
        return Error::new(Kind::LocalIo, "a link failed without a reason");
    };
    let shared_help = failed
        .iter()
        .all(|(_, error)| error.help == first.help)
        .then(|| first.help.clone())
        .flatten();
    let failed_links = format!(
        "{} of {} could not be fetched",
        units::grouped(failed.len() as u64),
        units::count(links.len() as u64, "link", "links")
    );
    // a stop says first that it stopped, as every stop does
    let message = if first.kind == Kind::Interrupted {
        format!("stopped, and {failed_links}")
    } else {
        failed_links
    };
    let mut error = Error::new(first.kind, message);
    error.failures = failed
        .iter()
        .map(|(index, failure)| FileFailure {
            file: shown(&links[*index]),
            kind: failure.kind.name(),
            message: failure.message.clone(),
            details: failure.details.clone(),
            help: failure.help.as_deref().map(str::to_owned),
        })
        .collect();
    let told: Vec<fetch::Told<'_>> = failed
        .iter()
        .map(|(index, failure)| {
            let label = shown(&links[*index]);
            fetch::Told {
                alone: if failure.message.contains(&label) {
                    failure.message.clone()
                } else {
                    format!("{label}: {}", failure.message)
                },
                label,
                error: failure,
            }
        })
        .collect();
    error.details = fetch::alike(&told, shared_help.is_some());
    error.help(shared_help.unwrap_or_else(|| {
        "fetched links stay in place and downloaded files stay in the cache. fix the errors above, then run the same command again"
            .into()
    }))
}

/// asks before the run's downloads when they are large, so a cancel changes nothing. a download
/// that may find its bytes unchanged asks only once its server sends them, so a rerun asks
/// nothing. it gives the line the downloads tell once one goes ahead.
fn approve(
    context: &Context,
    cache: &Cache,
    jobs: &[Job],
    cached: &[bool],
) -> Result<Option<String>, Error> {
    if context.offline.enabled() {
        return Ok(None);
    }
    let missing: Vec<&Job> = jobs
        .iter()
        .zip(cached)
        .filter(|(job, cached)| job.fetch.held.is_none() && !**cached)
        .map(|(job, _)| job)
        .collect();
    crate::space::cache_holds(
        cache.root(),
        missing
            .iter()
            .filter_map(|job| Some((job.label.as_str(), job.fetch.expect.size?))),
    )
    .map_err(Error::unchanged)?;
    let (size, room) = needs(&missing);
    let what = units::count(missing.len() as u64, "file", "files");
    let doing = if room > size {
        format!("downloading and unpacking {what}")
    } else {
        format!("downloading {what}")
    };
    over_budget(context, cache, &doing, room)?;
    let planned = fetch::planned(
        context,
        missing
            .iter()
            .map(|job| (fetch::host_of(job), fetch::size_of(job))),
    );
    let called = fetch::called(missing.iter().map(|job| job.label.as_str()), planned.files);
    super::confirm_doing(
        &context.output,
        context.yes,
        context.settings.ask_above.value,
        &what,
        planned.size(),
        Some((cache.root(), room)),
        &doing,
    )
    .map_err(Error::unchanged)?;
    Ok(fetch::planned_line(&context.output, &called, &planned))
}

/// which of `jobs` the cache holds the bytes of already, which neither the question before the
/// downloads nor their batch counts.
fn in_cache(cache: &Cache, jobs: &[Job]) -> Vec<bool> {
    jobs.iter()
        .map(|job| job.fetch.cached(cache).is_some())
        .collect()
}

/// asks once, as a sync does, when the `adding` bytes `doing` brings would take the cache past the
/// `cache_budget` setting. only then are the cache's files read.
fn over_budget(context: &Context, cache: &Cache, doing: &str, adding: u64) -> Result<(), Error> {
    use super::sync::cache_budget;
    let (threads, stop) = (context.threads, &context.stop);
    let mut scan = None;
    let budget = context.settings.cache_budget.value;
    let Some(past) = cache_budget::weigh(budget, adding, || {
        let (held, found) = cache_budget::held(cache, threads, stop)?;
        scan = Some(found);
        Some(held)
    }) else {
        return Ok(());
    };
    let now = std::time::SystemTime::now();
    let over = cache_budget::Over {
        doing,
        past,
        freeable: scan.and_then(|scan| super::cache::unneeded_in(cache, &scan, now, threads, stop)),
        largest: Vec::new(),
        by_variable: context.settings.cache_budget.origin == crate::settings::Origin::Environment,
        projectless: true,
    };
    cache_budget::ask(&context.output, context.yes, &over).map_err(Error::unchanged)
}

/// the bytes the downloads `missing` move, and the room they need on the cache's disk. an archive
/// that unpacks counts twice, its files landing beside it. the room is a lower bound, since an
/// archive may unpack to more and an unstated size counts nothing.
fn needs(missing: &[&Job]) -> (u64, u64) {
    let sized = || {
        missing
            .iter()
            .filter_map(|job| Some((job.fetch.expect.size?, job.fetch.unpacks())))
    };
    let moved = sized().map(|(size, _)| size).fold(0, u64::saturating_add);
    let unpacked = sized()
        .filter(|(_, unpack)| *unpack)
        .map(|(size, _)| size)
        .fold(0, u64::saturating_add);
    (moved, moved.saturating_add(unpacked))
}

/// the names the files will have, and their paths in the folder when the cache knows them. a file
/// the server names keeps last time's name, an archive unpacked here before stands for its files,
/// and a file that decompresses stands for the one it decompresses to. there are no paths while
/// an archive among them was never unpacked here.
fn foresee(
    cache: &Cache,
    files: &[Remote],
    (extract, decompress): (bool, bool),
) -> (Vec<String>, Option<Vec<String>>) {
    let alone = files.len() == 1;
    let mut names = Vec::with_capacity(files.len());
    let mut paths = Some(Vec::with_capacity(files.len()));
    for remote in files {
        let record = cache.url_record(remote.url.as_str());
        let given = record
            .as_ref()
            .and_then(|record| record.name.as_deref())
            .and_then(name::sanitize);
        let name = match given {
            Some(given) if remote.named_by_server => given,
            _ => remote.path.clone(),
        };
        // a file its source sent wrapped in a zip is that zip again, so its unpacked files can
        // stand for it
        let name = match known(cache, remote, record.as_ref()) {
            Some((digest, _)) => fetch::wrapped(cache, remote, name, &digest),
            None => name,
        };
        if extract && archive::by_name(&name) == Some(Packed::Archive) {
            let members = known(cache, remote, record.as_ref())
                .and_then(|(digest, _)| cache.unpacked(&digest, None));
            match (members, paths.as_mut()) {
                (Some(members), Some(paths)) => {
                    paths.extend(plan::unpacked_paths(&name, alone, &members));
                }
                _ => paths = None,
            }
        } else if let Some(paths) = paths.as_mut() {
            paths.push(match archive::decompressed_as(decompress, &name) {
                Some(Ok(to)) => beside(&name, &to),
                _ => name.clone(),
            });
        }
        names.push(name);
    }
    (names, paths)
}

/// the path of the file `name` decompresses to, `to`, beside it in the same folder.
fn beside(name: &str, to: &str) -> String {
    match name.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/{to}"),
        None => to.to_owned(),
    }
}

/// the bytes a listed file is known to have before it downloads: by a checksum its source states,
/// or by what its link served last time.
fn known(
    cache: &Cache,
    remote: &Remote,
    record: Option<&UrlRecord>,
) -> Option<(Sha256, Option<u64>)> {
    if let Some(digest) = remote.sha256 {
        return Some((digest, remote.size));
    }
    if let Some((digest, size)) = remote
        .md5
        .and_then(|md5| cache.stated_md5(&md5, remote.url.as_str()))
    {
        return Some((digest, Some(size)));
    }
    record.map(|record| (record.sha256, Some(record.size)))
}

/// hashes the cached objects in doubt that this run would take for `files`, and those an archive
/// among them unpacked or a file decompressed to, before anything downloads, so changed bytes are
/// marked for replacement.
fn vet(
    cache: &Cache,
    files: &[Remote],
    names: &[String],
    (extract, decompress): (bool, bool),
) -> Result<(), Error> {
    let marks = cache.doubts()?;
    for (remote, name) in files.iter().zip(names) {
        let record = cache.url_record(remote.url.as_str());
        let Some((digest, size)) = known(cache, remote, record.as_ref()) else {
            continue;
        };
        cache
            .trusted(&digest, size, &marks)
            .map_err(|doubt| doubtful(&doubt))?;
        let key = match archive::decompressed_as(decompress, name) {
            Some(Ok(to)) => Some(decompressed_key(&digest, &to)),
            _ => (extract && archive::by_name(name) == Some(Packed::Archive)).then_some(digest),
        };
        if let Some(members) = key.and_then(|key| cache.unpacked(&key, None)) {
            for member in &members {
                cache
                    .trusted(&member.sha256, Some(member.size), &marks)
                    .map_err(|doubt| doubtful(&doubt))?;
            }
        }
    }
    Ok(())
}

type Trees = HashMap<(String, Sha256, Sha256), Vec<crate::cache::Member>>;

#[derive(Default)]
struct UnpackedFiles {
    archives: Vec<Sha256>,
    trees: Trees,
}

/// unpacks each fetched archive, and decompresses each single compressed file, not unpacked here
/// before, returning every one whose files are in the cache, so its own bytes can go. an archive
/// left packed is told how to unpack it in `folder`.
async fn unpack(
    context: &Context,
    cache: &Cache,
    files: &mut [LockedFile],
    folder: &Path,
    (extract, decompress): (bool, bool),
) -> Result<UnpackedFiles, Error> {
    let mut done = UnpackedFiles::default();
    let one = files.len() == 1;
    let mut slots = Vec::new();
    let mut todo = Vec::new();
    let tell_packed = |path: &str, said: String| {
        let placed = format!("{}/{path}", folder.display());
        context.output.warn_with(
            Warning::ArchivePacked,
            &said,
            &archive::unpack_elsewhere(System::RUNNING, &placed, "", "--no-extract"),
        );
    };
    for (index, file) in files.iter_mut().enumerate() {
        let to = match archive::by_name(&file.path) {
            Some(Packed::Archive) if extract => None,
            Some(Packed::Unsupported(format)) if extract => {
                let said = format!(
                    "{} stays packed, since fetchloom does not unpack {format}",
                    file.path
                );
                tell_packed(&file.path, said);
                continue;
            }
            _ => match archive::decompressed_as(decompress, &file.path) {
                Some(Ok(to)) => Some(to),
                Some(Err(why)) => return Err(refused_name(why, one)),
                None => continue,
            },
        };
        let key = to
            .as_deref()
            .map_or(file.sha256, |to| decompressed_key(&file.sha256, to));
        if let Some((tree, members)) = cache.unpacked_with_tree(&key, None)
            && members
                .iter()
                .all(|member| cache.find(&member.sha256, Some(member.size)).is_some())
        {
            file.unpacks_to = Some(tree);
            done.archives.push(file.sha256);
            done.trees
                .insert((file.path.clone(), file.sha256, tree), members);
            continue;
        }
        slots.push(index);
        let label = file.path.clone();
        todo.push(match to {
            Some(to) => Unpack::decompressed(file.sha256, file.size, to, label, None),
            None => Unpack::whole(file.sha256, file.size, label, None),
        });
    }
    let results = unpacking::unpack_all(context, cache, todo).await?;
    for (index, result) in slots.into_iter().zip(results) {
        let file = &files[index];
        if result.is_none()
            && let Some(format) = archive::unsupported(cache, &file.sha256, file.size)
        {
            let said = format!(
                "{} stays packed: its bytes are a {format}, which fetchloom does not unpack",
                file.path
            );
            tell_packed(&file.path, said);
        }
        if let Some(result) = result {
            files[index].unpacks_to = Some(result.tree);
            done.archives.push(files[index].sha256);
            done.trees.insert(
                (files[index].path.clone(), files[index].sha256, result.tree),
                result.members,
            );
        }
    }
    Ok(done)
}

/// where every file lands in the folder, each archive standing for the files it unpacked to.
fn planned<'a>(cache: &Cache, files: &'a [LockedFile], trees: Trees) -> Result<Plan<'a>, Error> {
    let mut planned = Plan::default();
    let trees = std::cell::RefCell::new(trees);
    let members = |archive: &crate::project::lock::archives::Archive<'_>| {
        let file = archive.file;
        let tree = file.unpacks_to?;
        trees
            .borrow_mut()
            .remove(&(file.path.clone(), file.sha256, tree))
            .or_else(|| archive.recorded(cache))
    };
    plan::expand(
        &mut planned,
        "",
        "",
        false,
        files,
        &crate::project::manifest::Members::new(),
        &members,
    )?;
    if let Some((_, file)) = planned.unknown.first() {
        return Err(Error::new(
            Kind::LocalIo,
            format!("the cache lost what {} unpacked to", file.path),
        )
        .help("run the same command again to unpack it"));
    }
    plan::check(&planned.targets, Patterns::OnCommandLine)?;
    Ok(planned)
}

/// the step after a download for a person at a terminal: pinning the same link in a project,
/// this one when the download ran inside one.
fn tell_next(context: &Context, args: &Get, link: &str) {
    if let Some(command) = pin_command(args, link) {
        let inside = std::env::current_dir()
            .ok()
            .and_then(|here| crate::project::Project::find(&here))
            .is_some();
        context.output.next(&if inside {
            format!("to pin it in this project instead, run `{command}`")
        } else {
            format!("to pin this dataset in a project, run `{command}` there")
        });
    }
}

fn pin_command(args: &Get, link: &str) -> Option<String> {
    // add refuses links holding secrets, and no hint may repeat them
    let Cow::Borrowed(link) = crate::shown::mask_query(link.trim()) else {
        return None;
    };
    let mut parts = vec![
        "fetchloom add".to_owned(),
        crate::suggested::shell_word(link).into_owned(),
    ];
    for (flag, patterns) in [
        ("--select", &args.filter.select),
        ("--exclude", &args.filter.exclude),
    ] {
        for pattern in patterns {
            parts.push(flag.to_owned());
            parts.push(crate::suggested::shell_word(pattern).into_owned());
        }
    }
    if args.no_extract {
        parts.push("--no-extract".to_owned());
    }
    if args.decompress {
        parts.push("--decompress".to_owned());
    }
    if args.web_page {
        parts.push("--web-page".to_owned());
    }
    Some(parts.join(" "))
}

/// the select patterns of a download: `--select`, or else the one file or folder a pasted link
/// names.
fn wanted_patterns(args: &Get, parsed: &Parsed) -> Vec<String> {
    if args.filter.select.is_empty() {
        parsed.select()
    } else {
        args.filter.select.clone()
    }
}

/// a link resolved to its listing, and the files of it this get keeps.
type Resolved = (Parsed, Listing, Vec<Remote>);

/// the files a link its source listed keeps, told on the Resolved line, which counts them among
/// all the listing holds: one file of a repository's four reads as one of four.
fn told(
    context: &Context,
    args: &Get,
    parsed: &Parsed,
    listing: &Listing,
) -> Result<Vec<Remote>, Error> {
    let files = selected(args, parsed, listing);
    let kept = files.as_deref().unwrap_or(listing.files.as_slice());
    engine::tell_kept(&context.output, listing, kept);
    if files.is_ok() {
        let exclude: Vec<crate::glob::Glob> = args
            .filter
            .exclude
            .iter()
            .filter_map(|pattern| crate::glob::Glob::new(pattern).ok())
            .collect();
        engine::tell_unmatched_excludes(
            &context.output,
            (
                &parsed.reference.shown(),
                crate::plan::Patterns::OnCommandLine,
            ),
            (&exclude, !args.no_extract),
            listing,
        );
    }
    files
}

/// the listing `parsed` resolves to at its source. a name its source does not show, one typo
/// from a public dataset, gets the command meant, as `add` gives it.
async fn listed(
    context: &Context,
    net: &Net,
    args: &Get,
    (link, parsed): (&str, &Parsed),
) -> Result<Listing, Error> {
    net.trust(parsed.reference.written_origin());
    let select = crate::glob::patterns_of(&wanted_patterns(args, parsed));
    let pruning = crate::glob::patterns_of(&args.filter.exclude);
    match engine::resolve(&context.output, &parsed.reference, net, &select, &pruning).await {
        Ok(listing) => Ok(listing),
        Err(error) => {
            let error = unlisted_offline(context.offline, error);
            Err(super::add::near_miss(context, net, ("get", link), parsed, error).await)
        }
    }
}

/// the files `--select` and `--exclude` keep, or the one file or folder a pasted link names.
fn selected(args: &Get, parsed: &Parsed, listing: &Listing) -> Result<Vec<Remote>, Error> {
    if let Some(file) = &parsed.file
        && args.filter.select.is_empty()
        && !listing.paths().any(|path| path == file)
    {
        return Err(missing_file(parsed, listing, file));
    }
    let select = wanted_patterns(args, parsed);
    if select.is_empty()
        && args.filter.exclude.is_empty()
        && listing.unavailable.is_empty()
        && !listing
            .paths()
            .any(|path| listing.kept_only_if_selected(path))
    {
        return Ok(listing.files.clone());
    }
    let alone = Manifest::parse(&manifest::with_dataset(
        "",
        "get",
        "get",
        &select,
        &args.filter.exclude,
        true,
    )?)?;
    let mut entry = alone.datasets["get"].clone();
    entry.lines.clear();
    engine::filter(&parsed.reference.shown(), &entry, listing)
}

/// the error for a pasted link to `file`, which its listing lacks, naming the file likely meant:
/// one differing only in case, as hugging face's `Iris.csv` for `iris.csv`, else a near typo.
fn missing_file(parsed: &Parsed, listing: &Listing, file: &str) -> Error {
    let error = Error::new(
        Kind::Usage,
        format!("{} has no file {file}", parsed.reference.shown()),
    );
    let folded = name::fold(file);
    if let Some(meant) = listing.paths().find(|path| name::fold(path) == folded) {
        return error.help(format!("its name is {meant}: write that in the link"));
    }
    if let Some(meant) = name::closest(file, listing.paths()) {
        return error.help(format!("did you mean {meant}? write that in the link"));
    }
    let error = match name::nearest(file, listing.paths(), 1).first() {
        Some(nearest) => error.detail(format!(
            "{} considered, the nearest {nearest}",
            units::count(listing.paths().count() as u64, "file was", "files were")
        )),
        None => error,
    };
    error.help("check the file's name in the link")
}

/// the names to call a folder after: a file its source wrapped in a zip by its listed name, so
/// the folder is the same whether or not kaggle wrapped it.
fn unwrapped(files: &[Remote], names: &[String]) -> Vec<String> {
    files
        .iter()
        .zip(names)
        .map(|(remote, name)| {
            if crate::source::may_wrap(&remote.url) {
                remote.path.clone()
            } else {
                name.clone()
            }
        })
        .collect()
}

/// where the files go. it is the folder asked for. otherwise it is a folder named after the file,
/// when the link names one file or the dataset holds only that file. otherwise it is named after
/// the dataset, inside the folder asked for when there are several links.
fn folder_for(
    chosen: Option<&Path>,
    parent: Option<&Path>,
    listing: &Listing,
    parsed: &Parsed,
    paths: &[String],
) -> PathBuf {
    if let Some(chosen) = chosen {
        return chosen.to_path_buf();
    }
    // the one file a select kept of several is still the dataset's
    let one_file = parsed.file.is_some() || (listing.files.len() == 1 && listing.within.is_empty());
    let name = match paths {
        [only] if one_file && listing.names_its_file() => {
            name::folder_for(only.rsplit('/').next().unwrap_or(only))
        }
        _ => listing
            .naming_title()
            .and_then(name::title_name)
            .or_else(|| name::reference_name(&parsed.reference.naming()))
            .unwrap_or_else(|| "download".to_owned()),
    };
    // a folder named con or aux cannot exist on windows
    let name = if name::is_reserved_on_windows(&name) {
        format!("{name}-data")
    } else {
        name
    };
    parent.map_or_else(|| PathBuf::from(&name), |parent| parent.join(&name))
}

/// tells one link's downloads as [`fetched_step`] words them, with a lone file's hash at `-v`.
fn tell_fetched(
    context: &Context,
    paths: &[String],
    fetched: &[Fetched],
    files: &[Remote],
    started: Option<Instant>,
) {
    let (verb, text) = fetched_step(&context.output, paths, fetched, files, started);
    context.output.step(verb, &text);
    if let [fetched] = fetched {
        context.output.detail(&format!("sha256 {}", fetched.digest));
    }
}

/// the step telling what one link's downloads brought, timed from `started` to their last byte, not
/// the disk's time after; without `started`, beside other links, by its own downloads alone.
fn fetched_step(
    output: &Output,
    paths: &[String],
    fetched: &[Fetched],
    files: &[Remote],
    started: Option<Instant>,
) -> (&'static str, String) {
    let took = output.took(match started {
        Some(started) => Fetched::transfer(fetched, started),
        None => Fetched::transfer_alone(fetched),
    });
    if let ([path], [fetched], [remote]) = (paths, fetched, files) {
        return match fetched.origin {
            Origin::Network => (
                "Downloaded",
                format!(
                    "{path} · {}",
                    units::downloaded([(fetched.size, fetched.moved)], took)
                ),
            ),
            // a 304 confirms the bytes downloaded last, which a one-off may have moved out of the
            // cache and a destination an earlier run filled may not hold
            Origin::NotModified => (
                "Checked",
                format!(
                    "{path} · {} still serves the bytes downloaded last time",
                    net::host(&remote.url)
                ),
            ),
            Origin::Cache => ("Found", format!("{path} in the cache")),
        };
    }
    let downloaded: Vec<&Fetched> = fetched
        .iter()
        .filter(|fetched| fetched.origin == Origin::Network)
        .collect();
    if downloaded.is_empty() {
        return (
            "Found",
            format!(
                "{} · in the cache or unchanged",
                units::count(fetched.len() as u64, "file", "files")
            ),
        );
    }
    (
        "Downloaded",
        format!(
            "{} · {}",
            units::count(downloaded.len() as u64, "file", "files"),
            units::downloaded(
                downloaded
                    .iter()
                    .map(|fetched| (fetched.size, fetched.moved)),
                took
            )
        ),
    )
}

#[cfg(test)]
mod drive_docs_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::Filter;

    #[test]
    fn folders_differing_only_in_case_are_one_folder_for_the_run() {
        let mut taken = Taken::default();
        assert!(taken.claim(Path::new("data")));
        assert!(
            !taken.claim(Path::new("DATA")),
            "windows and macos see one folder"
        );
        assert_eq!(
            unclaimed(PathBuf::from("Data"), &taken),
            PathBuf::from("Data-2")
        );
        assert_eq!(
            unclaimed(PathBuf::from("other"), &taken),
            PathBuf::from("other")
        );
    }

    #[test]
    fn a_dataset_named_like_a_windows_device_gets_a_usable_folder() {
        let parsed = Reference::parse("s3://bucket/aux/").unwrap();
        let listing = Listing {
            within: Vec::new(),
            access: crate::source::Access::Unknown,
            resolved: parsed.reference.clone(),
            title: Some("Aux".to_owned()),
            license: None,
            doi: None,
            files: Vec::new(),
            unavailable: Vec::new(),
            warnings: Vec::new(),
            rounded: None,
        };
        let paths = ["aux/a.csv".to_owned(), "aux/b.csv".to_owned()];
        assert_eq!(
            folder_for(None, None, &listing, &parsed, &paths),
            PathBuf::from("aux-data")
        );
    }

    #[test]
    fn a_link_is_shown_without_its_login_or_secret_query() {
        assert_eq!(
            shown(" https://ada:pw@example.org/a.csv?token=t&v=1 "),
            "https://***@example.org/a.csv?token=***&v=***"
        );
        assert_eq!(shown("zenodo:1"), "zenodo:1");
    }

    /// a slow disk keeping the file, which `-o` waits for, never counts against the link.
    #[test]
    fn a_download_is_told_by_when_its_last_byte_arrived() {
        let started = Instant::now();
        let fetched = Fetched {
            digest: crate::digest::sha256(b"iris"),
            size: 3072,
            moved: 3072,
            name: None,
            origin: Origin::Network,
            version: None,
            began: None,
            arrived: Some(started + std::time::Duration::from_secs(3)),
            asked: std::time::Duration::ZERO,
        };
        let remote = Remote {
            path: "iris.csv".to_owned(),
            size: None,
            sha256: None,
            md5: None,
            url: url::Url::parse("https://example.org/iris.csv").unwrap(),
            named_by_server: false,
            etag: None,
            blob: None,
        };
        assert_eq!(
            fetched_step(
                &approval_context().output,
                &["iris.csv".to_owned()],
                &[fetched],
                &[remote],
                Some(started)
            ),
            (
                "Downloaded",
                "iris.csv · 3.0 KiB in 3.0 s · 1.0 KiB/s".to_owned()
            )
        );
    }

    /// a link downloaded beside others is timed by its own download: the time before it went to
    /// the files ahead of it, and the time after to the rest and the disk they share.
    #[test]
    fn a_link_downloaded_beside_others_is_timed_by_its_own_download() {
        let start = Instant::now();
        let fetched = Fetched {
            digest: crate::digest::sha256(b"0"),
            size: 100_000,
            moved: 100_000,
            name: None,
            origin: Origin::Network,
            version: None,
            began: Some(start + std::time::Duration::from_secs(40)),
            arrived: Some(start + std::time::Duration::from_millis(40_500)),
            asked: std::time::Duration::ZERO,
        };
        let remote = Remote {
            path: "0.bin".to_owned(),
            size: None,
            sha256: None,
            md5: None,
            url: url::Url::parse("https://example.org/0.bin").unwrap(),
            named_by_server: false,
            etag: None,
            blob: None,
        };
        assert_eq!(
            fetched_step(
                &approval_context().output,
                &["0.bin".to_owned()],
                &[fetched],
                &[remote],
                None
            ),
            ("Downloaded", "0.bin · 97.7 KiB in 500 ms".to_owned())
        );
    }

    /// the size question counts only the bytes moved. a file kept packed, one that is no archive
    /// and an archive of no stated size add nothing, and a sum too large stays the largest.
    #[test]
    fn the_room_a_get_needs_counts_each_archive_it_unpacks_once_more() {
        let job = |path: &str, size: Option<u64>, extract: bool| {
            let remote = Remote {
                path: path.to_owned(),
                size,
                sha256: None,
                md5: None,
                url: url::Url::parse(&format!("https://example.org/{path}")).unwrap(),
                named_by_server: false,
                etag: None,
                blob: None,
            };
            fetch::listed_job(&remote, path, extract)
        };
        let zip = job("a.zip", Some(1_000_000), true);
        assert_eq!(needs(&[&zip]), (1_000_000, 2_000_000));
        let packed = job("b.zip", Some(1_000_000), false);
        let csv = job("c.csv", Some(500), true);
        let unstated = job("d.zip", None, true);
        assert_eq!(needs(&[&packed, &csv, &unstated]), (1_000_500, 1_000_500));
        let huge = job("e.tar", Some(u64::MAX - 1), true);
        assert_eq!(needs(&[&huge, &zip]), (u64::MAX, u64::MAX));
    }

    /// the stop says first that it stopped, as every stop does.
    #[test]
    fn links_a_stop_kept_from_their_folders_end_as_a_stop() {
        let links = [
            "https://example.org/a.csv".to_owned(),
            "zenodo:1".to_owned(),
        ];
        let stopped = some_failed(&links, &[(1, crate::stop::Stop::stopped())]);
        assert_eq!(stopped.kind, Kind::Interrupted);
        assert_eq!(
            stopped.message,
            "stopped, and 1 of 2 links could not be fetched"
        );
        let failed = some_failed(&links, &[(0, Error::new(Kind::SourceInvalid, "x"))]);
        assert_eq!(failed.message, "1 of 2 links could not be fetched");
    }

    #[test]
    fn many_failed_links_are_counted_with_thousands_apart() {
        let links: Vec<String> = (0..1200)
            .map(|n| format!("https://a.example/{n}"))
            .collect();
        let failed: Vec<(usize, Error)> = (0..1200)
            .map(|n| (n, Error::new(Kind::ReferenceUnresolved, "missing")))
            .collect();
        assert_eq!(
            some_failed(&links, &failed).message,
            "1,200 of 1,200 links could not be fetched"
        );
    }

    /// the size above which these tests' downloads ask first: far below the room any disk the
    /// tests run on has free, so the room check never answers before the question does.
    const LIMIT: u64 = 1 << 20;

    fn approval_context() -> Context {
        let mut context = Context::new(crate::output::Output::new(
            crate::output::Style {
                color: false,
                unicode: false,
                interactive: false,
                watched: false,
                links: false,
                accessible: false,
            },
            crate::output::Level::Quiet,
            true,
            false,
        ));
        context.settings.ask_above.value = LIMIT;
        context
    }

    #[test]
    fn get_approval_excludes_cached_archives_and_offline_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let digest = crate::digest::sha256(b"a previously unpacked archive");
        cache.record_unpacked(&digest, &[]).unwrap();
        let remote = Remote {
            path: "large.zip".to_owned(),
            size: Some(LIMIT + 1),
            sha256: Some(digest),
            md5: None,
            url: url::Url::parse("https://example.org/large.zip").unwrap(),
            named_by_server: false,
            etag: None,
            blob: None,
        };
        let mut context = approval_context();
        let mut jobs = vec![fetch::listed_job(&remote, &remote.path, true)];
        approve(&context, &cache, &jobs, &in_cache(&cache, &jobs)).unwrap();
        jobs[0].fetch.unpack = false;
        assert_eq!(
            approve(&context, &cache, &jobs, &in_cache(&cache, &jobs))
                .unwrap_err()
                .kind,
            Kind::Unconfirmed
        );
        context.offline = net::Offline::Flag;
        approve(&context, &cache, &jobs, &in_cache(&cache, &jobs)).unwrap();
    }

    #[test]
    fn get_approval_counts_only_missing_files_toward_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let digest = crate::digest::sha256(b"cached archive");
        cache.record_unpacked(&digest, &[]).unwrap();
        let mut remote = Remote {
            path: "cached.zip".to_owned(),
            size: Some(LIMIT),
            sha256: Some(digest),
            md5: None,
            url: url::Url::parse("https://example.org/cached.zip").unwrap(),
            named_by_server: false,
            etag: None,
            blob: None,
        };
        let mut jobs = vec![fetch::listed_job(&remote, &remote.path, true)];
        remote.path = "missing.bin".to_owned();
        remote.sha256 = Some(crate::digest::sha256(b"missing"));
        jobs.push(fetch::listed_job(&remote, &remote.path, false));
        let context = approval_context();
        approve(&context, &cache, &jobs, &in_cache(&cache, &jobs)).unwrap();
        jobs[1].fetch.expect.size = Some(LIMIT + 1);
        let asked = approve(&context, &cache, &jobs, &in_cache(&cache, &jobs)).unwrap_err();
        assert_eq!(
            (asked.kind, asked.message.as_str()),
            (
                Kind::Unconfirmed,
                "downloading 1 file needs 1.0 MiB, and fetchloom cannot ask you here"
            )
        );
    }

    /// a rerun answered 304 asks nothing, since the question waits for the server's answer.
    #[test]
    fn get_approval_leaves_a_file_that_may_be_unchanged_to_its_answer() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let remote = Remote {
            path: "large.bin".to_owned(),
            size: Some(LIMIT + 1),
            sha256: None,
            md5: None,
            url: url::Url::parse("https://example.org/large.bin").unwrap(),
            named_by_server: false,
            etag: None,
            blob: None,
        };
        let mut jobs = vec![fetch::listed_job(&remote, &remote.path, false)];
        let context = approval_context();
        assert_eq!(
            approve(&context, &cache, &jobs, &in_cache(&cache, &jobs))
                .unwrap_err()
                .kind,
            Kind::Unconfirmed
        );
        jobs[0].fetch.held = Some(crate::digest::sha256(b"the bytes fetched before"));
        approve(&context, &cache, &jobs, &in_cache(&cache, &jobs)).unwrap();
    }

    /// a typed `iris.csv` gets hugging face's `Iris.csv`, rather than a pattern nobody typed.
    #[test]
    fn a_link_to_a_missing_file_names_the_one_meant() {
        let listing = |paths: &[&str]| Listing {
            resolved: Reference::parse("hf:datasets/scikit-learn/iris@main")
                .unwrap()
                .reference,
            title: None,
            license: None,
            doi: None,
            access: crate::source::Access::Unknown,
            files: paths
                .iter()
                .map(|path| Remote {
                    path: (*path).to_owned(),
                    size: Some(1),
                    sha256: None,
                    md5: None,
                    url: url::Url::parse(&format!("https://example.org/{path}")).unwrap(),
                    named_by_server: false,
                    etag: None,
                    blob: None,
                })
                .collect(),
            unavailable: Vec::new(),
            warnings: Vec::new(),
            within: Vec::new(),
            rounded: None,
        };
        let args = Get {
            links: Vec::new(),
            output: None,
            force: false,
            dir: None,
            input_file: None,
            sha256: None,
            filter: Filter {
                select: Vec::new(),
                exclude: Vec::new(),
            },
            no_extract: false,
            decompress: false,
            web_page: false,
            dry: crate::cli::args::DryRun { dry_run: false },
        };
        let pasted = |file: &str| {
            Reference::parse(&format!(
                "https://huggingface.co/datasets/scikit-learn/iris/resolve/main/{file}"
            ))
            .unwrap()
        };
        let files = [".gitattributes", "Iris.csv", "README.md", "database.sqlite"];
        for (typed, details, help) in [
            (
                "iris.csv",
                &[][..],
                "its name is Iris.csv: write that in the link",
            ),
            (
                "Iris.cvs",
                &[],
                "did you mean Iris.csv? write that in the link",
            ),
            (
                "flowers.csv",
                &["4 files were considered, the nearest Iris.csv"],
                "check the file's name in the link",
            ),
        ] {
            let error = selected(&args, &pasted(typed), &listing(&files)).unwrap_err();
            assert_eq!(error.kind, Kind::Usage);
            assert_eq!(
                error.message,
                format!("hf:datasets/scikit-learn/iris@main has no file {typed}")
            );
            assert_eq!(error.details, details, "{typed}");
            assert_eq!(error.help.as_deref(), Some(help), "{typed}");
        }
        let kept = selected(&args, &pasted("Iris.csv"), &listing(&files)).unwrap();
        assert_eq!(kept.len(), 1);
    }

    #[test]
    fn the_pin_hint_keeps_filters_and_extraction_settings() {
        let args = Get {
            links: vec!["https://example.org/data.zip".to_owned()],
            output: None,
            force: false,
            dir: Some(PathBuf::from("chosen")),
            input_file: None,
            sha256: None,
            filter: Filter {
                select: vec!["*.zip".to_owned(), "*.csv".to_owned()],
                exclude: vec!["old/*".to_owned()],
            },
            no_extract: true,
            decompress: false,
            web_page: false,
            dry: crate::cli::args::DryRun { dry_run: false },
        };
        assert_eq!(
            pin_command(&args, "https://example.org/data.zip").as_deref(),
            Some(
                "fetchloom add https://example.org/data.zip --select \"*.zip\" --select \"*.csv\" --exclude \"old/*\" --no-extract"
            )
        );
        assert_eq!(
            pin_command(&args, "https://example.org/data.zip?token=secret"),
            None
        );
    }
    #[test]
    fn get_plans_from_the_member_record_it_already_checked() {
        use crate::output::{Level, Output, Style};
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path().join("cache")).unwrap();
        let archive = crate::test_support::store(&cache, b"packed");
        let member = crate::test_support::store(&cache, b"member");
        let members = [crate::cache::Member {
            path: "a.csv".into(),
            size: member.size,
            sha256: member.digest,
        }];
        let tree = cache.record_unpacked(&archive.digest, &members).unwrap();
        let mut files = [LockedFile {
            path: "files.zip".into(),
            size: archive.size,
            sha256: archive.digest,
            md5: None,
            url: "https://example.org/files.zip".into(),
            unpacks_to: None,
        }];
        let context = Context::new(Output::new(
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
        let known = crate::test_support::block_on(unpack(
            &context,
            &cache,
            &mut files,
            Path::new("files"),
            (true, false),
        ))
        .unwrap();
        assert_eq!(files[0].unpacks_to, Some(tree));
        std::fs::remove_file(cache.root().join("unpacked").join(archive.digest.hex())).unwrap();
        let plan = planned(&cache, &files, known.trees).unwrap();
        assert_eq!(plan.targets.len(), 1);
        assert_eq!(plan.targets[0].path, "a.csv");
        assert_eq!(plan.targets[0].sha256, member.digest);
    }
}
