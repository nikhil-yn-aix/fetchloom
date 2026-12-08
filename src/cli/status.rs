//! `fetchloom status`: what differs between the data folder and data.lock, changing and downloading
//! nothing and hashing only files their size and time cannot vouch for, or all for `--verify`.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use serde::Serialize;

use super::Context;
use super::sync::arrange::{Action, Reason, Stale};
use super::sync::disk::{self, Blocker, Entry, Folders, Survey};
use super::sync::placed_archives::PlacedArchives;
use super::sync::{Scope, arrange};
use crate::cache::{Cache, Identity};
use crate::digest::{self, Sha256};
use crate::error::Error;
use crate::output::{Output, Warning};
use crate::plan;
use crate::project::lock::archives;
use crate::project::lock::{Drift, Lock, LockedFile, Waiting};
use crate::project::manifest::{self, Manifest};
use crate::project::{Project, git, native};
use crate::source::local::Reach;
use crate::stop::Stop;
use crate::threads::Threads;
use crate::units;

pub(super) mod ready;

/// the most rows of each kind a terminal shows; a pipe, a file and `--json` get them all.
const SHOWN: usize = 20;

#[derive(Default, Serialize)]
pub(super) struct Status {
    project: PathBuf,
    /// datasets data.toml changed since data.lock was written.
    unlocked: Vec<String>,
    /// datasets still in data.lock whose entries were removed from data.toml.
    removed: Vec<String>,
    /// datasets data.lock pins by what their sources state, which a sync downloads and checks.
    not_downloaded: Vec<String>,
    missing: Vec<String>,
    /// files fetchloom placed that changed since.
    edited: Vec<String>,
    /// files fetchloom did not place at paths the lock places, with other bytes than it pins.
    untracked: Vec<String>,
    /// those of `untracked` in outputs' folders that git tracks: git's own copies, as in a clone
    /// of a project whose author pinned a file again without committing it.
    #[serde(skip)]
    committed: HashSet<String>,
    /// files fetchloom did not place that hold the pinned bytes, as in a copy of the project: no
    /// difference, since `sync` records them as placed.
    adoptable: Vec<String>,
    /// files fetchloom did not place at paths the lock places, of the pinned size, that this
    /// account cannot read, so what they hold is unknown: a sync cannot read them either.
    unreadable: Vec<String>,
    /// files fetchloom placed for an older lock, or read-only for a dataset that now asks for
    /// writable copies, which `sync` replaces.
    outdated: Vec<String>,
    /// files no dataset places, not placed by fetchloom or changed since, which `sync` keeps and
    /// nothing else would show. they are a changed copy sync kept, a file moved aside, one in an
    /// output's folder, or a person's file in a dataset's folder whose .gitignore keeps it out of
    /// git. a person's file git sees is none of these.
    extra: Vec<String>,
    /// the folders of the files of `extra` a person put in a fetched dataset's own folder, where
    /// fetchloom's .gitignore hides them from git.
    #[serde(skip)]
    hidden: BTreeSet<String>,
    /// the files of `extra` named as the changed copy sync keeps of a file it put back, with that
    /// file.
    #[serde(skip)]
    kept_copies: HashMap<String, String>,
    /// the files of `extra` that are a person's file `sync --force` moved out of the way, with the
    /// path it had and whether that path is free, so a sync gives it back.
    #[serde(skip)]
    set_aside: HashMap<String, (String, bool)>,
    /// unchanged files fetchloom placed that no dataset needs now, which the next `sync` removes.
    unneeded: Vec<String>,
    /// archives this machine has not unpacked yet, so the files they hold are missing.
    not_unpacked: Vec<String>,
    /// why the files in place of each of `not_unpacked` that has some cannot stand for it.
    #[serde(skip)]
    unproven: HashMap<String, String>,
    /// the outputs whose folders hold other files than their pins, as sync judges them.
    #[serde(skip)]
    changed_outputs: Vec<arrange::ChangedOutput>,
    /// what a sync refuses before it follows a data folder link the first time, as it would
    /// harm what the folder holds.
    #[serde(skip)]
    refused: Option<Error>,
    /// the imports with files this machine cannot give back, missing or damaged, with those files:
    /// no link fetches them, so no sync places them.
    #[serde(skip)]
    imported_elsewhere: BTreeMap<String, Vec<String>>,
    /// each output's folder as a command run here names it, by name, for the step that pins it
    /// again and the line that says no cache or mirror here holds its files.
    #[serde(skip)]
    outputs: BTreeMap<String, String>,
    /// datasets `fetchloom drop` freed on this machine, which a plain sync leaves out.
    dropped: Vec<String>,
    /// those of `dropped` no source gives back: imports.
    #[serde(skip)]
    dropped_owned: HashSet<String>,
    /// those of `dropped` whose drop was cut short before it freed what the cache holds of them.
    #[serde(skip)]
    dropped_unfreed: HashSet<String>,
    /// entries in the way of files data.lock places, by path, at a file's path or where a folder on
    /// its way belongs; `sync --force` replaces them, except a folder that holds anything.
    #[serde(serialize_with = "blocker_paths")]
    blocked: Vec<Blocker>,
    /// placed files that no longer hold the pinned bytes though no edit of this project's shows:
    /// cache links an edit changed, here or in another project, which `sync` puts back, and copies
    /// only hashing finds, which `sync --verify` puts back.
    damaged: Vec<String>,
    /// what a sync would download for the files it places, with about how long it takes.
    to_download: crate::net::estimate::Total,
    /// those downloads by the link each starts at, and its size.
    #[serde(skip)]
    downloads: Vec<(url::Url, Option<u64>)>,
    /// copies a stopped placement left in the data folder under hidden names, which the next
    /// sync removes.
    #[serde(skip)]
    unfinished: usize,
    /// whether every placed file was hashed, so a match is a match of bytes.
    #[serde(skip)]
    verified: bool,
    /// whether the project has no data.lock, so nothing pins its files yet.
    #[serde(skip)]
    lockless: bool,
    /// for a project with no data.lock, what pins its files' bytes, as the hint and `--check` say.
    #[serde(skip)]
    pins_lockless: String,
    /// damaged files linked to the cache's changed copy, for the reason the terminal gives.
    #[serde(skip)]
    linked: HashSet<String>,
    /// those of `linked` that are still the cache's own copy, so the cache lacks their pinned
    /// bytes too; the rest were, until a sync elsewhere gave the cache those bytes again.
    #[serde(skip)]
    cached_copy: HashSet<String>,
    /// the other projects on this cache that place the files of `linked`, which changed with
    /// them.
    #[serde(skip)]
    shared_with: Vec<PathBuf>,
    /// edited files placed as hardlinks, whose change every project sharing the link sees.
    #[serde(skip)]
    shared: HashSet<String>,
    /// damaged files only hashing every placed file found, which a plain sync cannot see.
    #[serde(skip)]
    hashed_only: HashSet<String>,
    /// what pins each of `not_downloaded`, as its row names it, such as its source's MD5.
    #[serde(skip)]
    pinned_by: HashMap<String, &'static str>,
    /// outdated files that are links to the cache's copy someone made writable.
    #[serde(skip)]
    unsealed: HashSet<String>,
    /// outdated files whose bytes are the pinned ones, placed as the cache's copy where `copy =
    /// true` now asks for a writable copy of their own.
    #[serde(skip)]
    to_copy: HashSet<String>,
    /// the datasets among `unlocked` that data.lock pins under another name data.toml does not
    /// have, which a sync carries over, each with that name.
    #[serde(skip)]
    renamed: BTreeMap<String, String>,
    /// the datasets among `unlocked` that wait for their file list, by name, which a commit of
    /// data.lock.d brings back.
    #[serde(skip)]
    waiting: BTreeMap<String, Waiting>,
    /// the imports among `unlocked` that no sync pins, since no source lists their files, each
    /// with whether data.lock pins it, so its entry in data.toml changed since.
    #[serde(skip)]
    imports: BTreeMap<String, bool>,
    /// the outputs among `unlocked` whose `at` alone changed in data.toml, each with the folder
    /// data.lock pins it at and the one data.toml names now, where a sync moves the pin.
    #[serde(skip)]
    moved: BTreeMap<String, (String, String)>,
    /// whether a plain sync is refused until an import is pinned, as one of `imports` is, or any
    /// import of a project with no data.lock. when true, no row or hint names an import, and
    /// `--check` names the sync of each line's own dataset, which runs.
    #[serde(skip)]
    sync_refused: bool,
    /// the dataset of each file and archive `--check` names while a plain sync is refused.
    #[serde(skip)]
    dataset_of: HashMap<String, String>,
    /// the objects of the files in place with the bytes data.lock pins there, which a sync takes
    /// into the cache from the data folder when it lacks them.
    #[serde(skip)]
    holding: HashSet<Sha256>,
    /// of `unneeded`, the files of each dataset of `dropped` that a drop cut short left, which the
    /// next drop retires, told in its line rather than one by one, with its folder.
    #[serde(skip)]
    retiring: BTreeMap<String, (String, Vec<String>)>,
    /// of `missing`, those in a folder that holds no file now, as one deleted whole, with that
    /// folder, so a person at a terminal reads the folder once.
    #[serde(skip)]
    gone: HashMap<String, String>,
    /// of `extra`, those in a folder that holds no other file, with the highest such folder, as
    /// a derivatives folder kept in a dataset's, so a person at a terminal reads it once.
    #[serde(skip)]
    extra_in: HashMap<String, String>,
}

/// `status`, hashing every placed file for `verify`, as `--verify` asks, and failing with
/// `data.not_ready` for `strict`, as `--check` asks, when the data is not ready to use.
pub(super) fn run(context: &Context, verify: bool, strict: bool) -> Result<Status, Error> {
    let project = super::project::find(context)?;
    let (mut status, manifest, lists) = check(
        &project,
        context.threads,
        &context.stop,
        verify.then_some(&context.output),
        !context.mirrors.mirrors.list.is_empty(),
    )?;
    // what a sync refuses, status refuses alike, but for --check, where it is the one answer: the
    // sync places nothing through the link, so no list or sum of what it would do holds
    if let Some(refused) = status.refused.take() {
        if !strict {
            return Err(refused);
        }
        let unready = [ready::Unready::Refused(ready::line(&refused))];
        if let Err(error) = ready::ready(&unready) {
            return Err(error.with_report(&status));
        }
    }
    let downloads = super::fetch::askable(context, std::mem::take(&mut status.downloads));
    status.to_download = super::fetch::planned(context, downloads);
    let output = &context.output;
    #[cfg(unix)]
    if let Ok(root) = super::cache_root() {
        super::tell_unshared(output, &root);
    }
    warn_git(output, &project, lists.as_deref());
    let waiting: Vec<Waiting> = status.waiting.values().cloned().collect();
    super::project::tell_waiting(output, &waiting, &super::sync::Scope::All);
    list(output, &status);
    if sum_up(output, &status) {
        let total = &status.to_download;
        super::fetch::tell_would(output, &units::count(total.files, "file", "files"), total);
        // a sync would pin what the sources serve now, which a clone may not want
        if status.lockless && !manifest.datasets.is_empty() {
            output.hint(&format!(
                "nothing pins the files' bytes yet: {}",
                status.pins_lockless
            ));
        } else {
            tell_imports(output, &status);
        }
        if !status.lockless && status.needs_sync() {
            let does = match (status.places(), status.unneeded.is_empty()) {
                (false, false) => "removes the files fetchloom placed that no dataset needs now",
                (true, false) => {
                    "places missing or updated files, removes those no dataset needs now and reports any conflicts it keeps"
                }
                (_, true) => "places missing or updated files and reports any conflicts it keeps",
            };
            // a sync refuses while an import waits for the steps above
            let then = if status.sync_refused { "then " } else { "" };
            let online = if context.offline.enabled() && status.to_download.files > 0 {
                ", once this machine is online to download what the cache lacks"
            } else {
                ""
            };
            output.hint(&format!(
                "{then}`{}` {does}{online}",
                crate::suggested::command("sync")
            ));
        }
        tell_imported_elsewhere(output, &status, &manifest);
        tell_repairs(output, &status, strict);
        tell_hidden(output, &status);
    }
    if status.unfinished > 0 {
        let them = if status.unfinished == 1 { "it" } else { "them" };
        let first = if status.sync_refused { FIRST } else { "" };
        output.hint(&format!(
            "the data folder holds {} from a stopped run; {first}`{}` removes {them}",
            units::count(
                status.unfinished as u64,
                "unfinished copy",
                "unfinished copies"
            ),
            crate::suggested::command("sync")
        ));
    }
    if strict {
        ready::ready_by(&ready::of_status(&status, &manifest), &|line| {
            status.only_sync_of(line)
        })
        .map_err(|error| error.with_report(&status))?;
    }
    Ok(status)
}

/// what the hints that name a sync say first while one is refused, after the steps that pin an
/// import.
const FIRST: &str = "once the steps above are done, ";

/// says which other `projects` on the cache place the files whose cache copy changed, since one
/// edit through a link changes every link to that copy.
pub(super) fn shared_hint(projects: &[PathBuf]) -> String {
    const NAMED: usize = 3;
    let mut named: Vec<String> = projects
        .iter()
        .take(NAMED)
        .map(|root| units::path(root))
        .collect();
    if projects.len() > NAMED {
        named.push(units::count(
            (projects.len() - NAMED) as u64,
            "more project",
            "more projects",
        ));
    }
    let (places, there) = if projects.len() == 1 {
        ("places", "there")
    } else {
        ("place", "in each")
    };
    format!(
        "{} {places} the same files from this cache, so a link {there} may hold the changed bytes too: `{}` {there} puts them back",
        units::listed(&named, "and"),
        crate::suggested::command("sync")
    )
}

/// how a sync with more than its plain run sets right what `status` found: hashing every file,
/// replacing a person's file, or reading one this account could not. a `strict` status, as
/// `--check` asks, fails with a line for each such file that says it, so no hint says it again.
fn tell_repairs(output: &Output, status: &Status, strict: bool) {
    let first = if status.sync_refused { FIRST } else { "" };
    if !status.shared_with.is_empty() {
        output.hint(&shared_hint(&status.shared_with));
    }
    if !status.hashed_only.is_empty() {
        output.hint(&format!(
            "{first}`{}` checks every file the same way and puts back those whose bytes changed",
            crate::suggested::command("sync --verify")
        ));
    }
    // an output's rerun is pinned as it is, which comes first; --force discards it
    for changed in &status.changed_outputs {
        output.hint(&changed.said());
    }
    let blocked = status.blocked.iter().map(|blocker| &blocker.path);
    if !strict
        && status
            .edited
            .iter()
            .chain(&status.untracked)
            .chain(blocked)
            .any(|path| !status.left_whole(path))
    {
        output.hint(&format!(
            "{first}save any changes you need, then use `{}` to replace edited or conflicting files at paths in data.lock",
            crate::suggested::command("sync --force")
        ));
    }
    if !strict && !status.unreadable.is_empty() {
        let (files, its) = match status.unreadable.len() {
            1 => ("1 file at a path data.lock places".to_owned(), "its"),
            count => (
                format!(
                    "{} files at paths data.lock places",
                    units::grouped(count as u64)
                ),
                "their",
            ),
        };
        output.hint(&format!(
            "this account cannot read {files}: check {its} permissions, then {first}run `{}`",
            crate::suggested::command("sync")
        ));
    }
}

/// how to pin each import of `status`, which no sync pins, by the words a sync refuses it with:
/// an import whose entry changed since data.lock pinned it, or one data.lock holds no pin of.
fn tell_imports(output: &Output, status: &Status) {
    for (name, pinned) in &status.imports {
        let at = status.outputs.get(name).map(String::as_str);
        let refused = if *pinned {
            crate::source::local::changed(name, at)
        } else {
            crate::source::local::unpinned(name, at)
        };
        if let Some(help) = refused.help {
            output.hint(&help);
        }
    }
}

/// how to bring the files of each import of `status` whose bytes this machine lacks, which no sync
/// fetches, in the words of sync's refusal. an output's come from a machine that has them, by a
/// mirror, or from running its pipeline here.
fn tell_imported_elsewhere(output: &Output, status: &Status, manifest: &Manifest) {
    let names: Vec<&str> = status
        .imported_elsewhere
        .keys()
        .map(String::as_str)
        .filter(|name| !status.outputs.contains_key(*name))
        .collect();
    // a changed or gone output is told with its own ways on, as sync leaves it whole
    let made: Vec<(&str, &str)> = ready::lacking_outputs(status)
        .into_iter()
        .map(|(name, shown)| (name.as_str(), shown.as_str()))
        .collect();
    if !made.is_empty() {
        let refused = crate::source::local::out_of_reach(&made);
        output.hint(&ready::line(&refused));
    }
    let refused = match names.as_slice() {
        [] => return,
        [one] => crate::source::local::imported_elsewhere(one, &plan::folder(manifest, one), false),
        many => crate::source::local::several_imported_elsewhere(many, false),
    };
    output.hint(&ready::line(&refused));
}

/// `fetchloom` alone inside a project: the line `status` ends with, without its lists.
pub(super) fn brief(context: &Context, project: &Project) -> Result<Status, Error> {
    let mirrored = !context.mirrors.mirrors.list.is_empty();
    let (mut status, manifest, lists) =
        check(project, context.threads, &context.stop, None, mirrored)?;
    if let Some(refused) = status.refused.take() {
        return Err(refused);
    }
    let output = &context.output;
    warn_git(output, project, lists.as_deref());
    if !sum_up(output, &status) {
        return Ok(status);
    }
    let status_command = crate::suggested::command("status");
    if status.sync_repairs_all() {
        output.hint(&format!(
            "`{}` puts the pinned files in {}/; `{status_command}` lists them",
            crate::suggested::command("sync"),
            manifest.data_dir
        ));
    } else {
        output.hint(&format!("`{status_command}` lists what differs"));
    }
    Ok(status)
}

/// warns of the files a commit would leave out that a clone needs, the `lists` data.lock names,
/// and of lists data.lock no longer names, which a commit should not take.
fn warn_git(output: &Output, project: &Project, lists: Option<&[String]>) {
    if let Some(lists) = lists {
        warn_untracked(output, project, lists);
    }
    warn_unnamed(output, project, lists);
}

/// the lists data.lock's `text` names, as [`crate::project::lock::parts`] finds them, with no
/// parse of a lock of inline files alone, which a key spelled with an escape could not be either.
fn named_lists(text: &str) -> Vec<String> {
    if !text.contains("files_in") && !text.contains('\\') {
        return Vec::new();
    }
    crate::project::lock::parts(text)
}

/// the most lists a warning about lists nothing reads names in its command; `-v` names each.
const NAMED_LISTS: usize = 5;

/// warns of the lists in data.lock.d that data.lock no longer names, as after `git checkout` of an
/// older data.lock, which `git add data.lock.d` would commit. the help names the command that
/// removes them, since status deletes nothing and only data.lock's next write sweeps them.
fn warn_unnamed(output: &Output, project: &Project, named: Option<&[String]>) {
    use crate::project::lock::lists;
    let Some(named) = named else {
        return;
    };
    let Some(entries) = lists::folder(&project.root)
        .ok()
        .and_then(|folder| std::fs::read_dir(folder).ok())
    else {
        return;
    };
    let named: HashSet<&str> = named.iter().map(String::as_str).collect();
    let mut unnamed: Vec<String> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|file| lists::is_part(file))
        .map(|file| format!("{}/{file}", lists::FOLDER))
        .filter(|part| !named.contains(part.as_str()))
        .collect();
    if unnamed.is_empty() {
        return;
    }
    unnamed.sort();
    let tracked = crate::project::git::tracked(&project.root, lists::FOLDER).unwrap_or_default();
    let (in_git, loose): (Vec<String>, Vec<String>) =
        unnamed.into_iter().partition(|part| tracked.contains(part));
    for (parts, is_tracked) in [(in_git, true), (loose, false)] {
        let Some(first) = parts.first() else {
            continue;
        };
        let words = |parts: &[String]| {
            parts
                .iter()
                .map(|part| crate::suggested::shell_word(part).into_owned())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let (said, them) = match parts.len() {
            1 => (format!("data.lock no longer names {first}"), "it"),
            count => (
                format!(
                    "data.lock no longer names {} lists in data.lock.d, such as {first}",
                    units::grouped(count as u64)
                ),
                "them",
            ),
        };
        let rm = |words: &str| crate::suggested::git(&project.root, &format!("rm {words}"));
        let help = match (is_tracked, parts.len() <= NAMED_LISTS) {
            (true, true) => format!("run `{}`, then commit", rm(&words(&parts))),
            (true, false) => format!(
                "run `git rm` with their paths, as `{}`, then commit",
                rm(&crate::suggested::shell_word(first))
            ),
            (false, true) => format!("delete {}", parts.join(", ")),
            (false, false) => format!(
                "delete {them}; `{}` names each",
                crate::suggested::command("status -v")
            ),
        };
        output.warn_detailed(
            Warning::LockStalePart,
            &format!("{said}, so nothing reads {them}"),
            Some(&help),
            &parts,
        );
        if parts.len() > 1 {
            for part in &parts {
                output.detail(part);
            }
        }
    }
}

/// warns of the `parts` of lists data.lock names that git does not have, so a clone could not
/// read data.lock; `-v` names each. without git or a repository, nothing is said.
fn warn_untracked(output: &Output, project: &Project, parts: &[String]) {
    let missing = super::project::untracked(&project.root, parts.iter().map(String::as_str));
    let said = match missing.as_slice() {
        [] => return,
        [one] => format!("data.lock names {one}, which git does not have"),
        [first, ..] => format!(
            "data.lock names {} lists git does not have, such as {first}",
            units::grouped(missing.len() as u64)
        ),
    };
    let them = if missing.len() == 1 { "it" } else { "them" };
    output.warn_detailed(
        Warning::GitLockPartUntracked,
        &said,
        Some(&format!(
            "run `{}`, then commit {them} with data.lock, since a clone without {them} cannot read data.lock",
            crate::suggested::git(&project.root, "add data.lock.d")
        )),
        &missing,
    );
    if missing.len() > 1 {
        for part in &missing {
            output.detail(part);
        }
    }
}

/// the datasets data.lock no longer pins as data.toml asks: those data.toml fetches that the lock
/// lacks or pins for another spec or extract, and those the lock pins that data.toml dropped.
pub(super) fn out_of_date(manifest: &Manifest, lock: &Lock) -> (Vec<String>, Vec<String>) {
    let unlocked = manifest
        .datasets
        .iter()
        .filter(|(name, entry)| {
            lock.get(name)
                .or(lock.stated(name).map(|stated| &stated.pin))
                .is_none_or(|locked| locked.drift(entry).is_some())
        })
        .map(|(name, _)| name.clone())
        .collect();
    let names = lock.datasets.iter().map(|dataset| &dataset.name);
    // one waiting for its list goes from data.lock too once data.toml no longer has it
    let removed = names
        .chain(lock.stated.iter().map(|stated| &stated.pin.name))
        .chain(lock.still_waiting().map(|waiting| &waiting.name))
        .filter(|name| !manifest.datasets.contains_key(*name))
        .cloned()
        .collect();
    (unlocked, removed)
}

/// the datasets of data.toml that data.lock pins by their sources' digests alone, but those
/// `unlocked`, with what pins each.
fn not_downloaded(
    manifest: &Manifest,
    lock: &Lock,
    unlocked: &[String],
) -> (Vec<String>, HashMap<String, &'static str>) {
    let pinned: Vec<&crate::project::lock::Stated> = lock
        .stated
        .iter()
        .filter(|stated| {
            manifest.datasets.contains_key(stated.name())
                && !unlocked.iter().any(|name| name == stated.name())
        })
        .collect();
    let names = pinned
        .iter()
        .map(|stated| stated.name().to_owned())
        .collect();
    let by = pinned
        .iter()
        .map(|stated| (stated.name().to_owned(), stated.digests()))
        .collect();
    (names, by)
}

/// the imports among `unlocked` that no sync pins, since no source lists their files, each with
/// whether `lock` pins it. it also says whether a plain sync is refused for them, as it is for any
/// import of a project with no data.lock, which `lockless` says. a dataset of `apart`, waiting for
/// its file list or renamed, is reported as such. a sync pins an import whose folder or unpacking
/// alone changed, since the files it pins stay.
fn imports(
    manifest: &Manifest,
    (lock, lockless): (&Lock, bool),
    unlocked: &[String],
    apart: (&BTreeMap<String, Waiting>, &BTreeMap<String, String>),
) -> (BTreeMap<String, bool>, bool) {
    let imports: BTreeMap<String, bool> = unlocked
        .iter()
        .filter(|name| !lockless && !apart.0.contains_key(*name) && !apart.1.contains_key(*name))
        .filter(|name| {
            manifest.datasets.get(*name).is_some_and(|entry| {
                entry.is_import()
                    && lock.get(name).is_none_or(|locked| {
                        !matches!(locked.drift(entry), Some(Drift::At | Drift::Unpack { .. }))
                    })
            })
        })
        .map(|name| (name.clone(), lock.get(name).is_some()))
        .collect();
    let refused = !imports.is_empty()
        || (lockless && manifest.datasets.values().any(manifest::Entry::is_import));
    (imports, refused)
}

/// the outputs among `unlocked` whose `at` alone changed in `manifest` since `lock` pinned them,
/// each with the folder the pin is at and the one data.toml names now.
fn moved(
    manifest: &Manifest,
    lock: &Lock,
    unlocked: &[String],
) -> BTreeMap<String, (String, String)> {
    unlocked
        .iter()
        .filter_map(|name| {
            let entry = manifest.datasets.get(name)?;
            let locked = lock.get(name)?;
            (locked.drift(entry) == Some(Drift::At))
                .then(|| Some((name.clone(), (locked.at.clone()?, entry.at.clone()?))))?
        })
        .collect()
}

/// the plan for `lock`, with each archive the cache knows nothing of whose files sit in place
/// standing for them, as a sync would take it, though nothing is recorded. the archives it still
/// knows nothing of go in `status`, with why the files in place of any cannot stand for it.
fn planned<'l>(
    status: &mut Status,
    project: &Project,
    (manifest, lock): (&Manifest, &'l Lock),
    (cache, survey): (&Cache, &Survey),
    (threads, stop): (Threads, &Stop),
) -> Result<plan::Plan<'l>, Error> {
    let mut planned = plan::from_cache(manifest, lock, cache)?;
    if !planned.unknown.is_empty() {
        let unknown: Vec<(String, &LockedFile)> = planned
            .unknown
            .iter()
            .map(|(dataset, file)| ((*dataset).to_owned(), *file))
            .collect();
        let unknown = archives::of(lock, unknown);
        let found =
            PlacedArchives::find(project, (manifest, lock), survey, &unknown, (threads, stop))?;
        status.unproven = found.unproven();
        if !found.is_empty() {
            planned = found.plan(manifest, lock, cache)?;
        }
    }
    status.not_unpacked = planned
        .unknown
        .iter()
        .map(|(dataset, file)| format!("{}/{}", plan::folder(manifest, dataset), file.path))
        .collect();
    Ok(planned)
}

/// the dataset of each file and archive of `not_unpacked` that `planned` places.
fn datasets_of(planned: &plan::Plan<'_>, not_unpacked: &[String]) -> HashMap<String, String> {
    let archives = planned
        .unknown
        .iter()
        .map(|(dataset, _)| (*dataset).to_owned());
    planned
        .targets
        .iter()
        .map(|target| (target.path.clone(), target.dataset.to_owned()))
        .chain(not_unpacked.iter().cloned().zip(archives))
        .collect()
}

fn waiting(lock: &Lock, manifest: &Manifest) -> BTreeMap<String, Waiting> {
    lock.still_waiting()
        .filter(|waiting| manifest.datasets.contains_key(&waiting.name))
        .map(|waiting| (waiting.name.clone(), waiting.clone()))
        .collect()
}

/// compares the data folder with data.lock by what the disk says, or with `verify` by hashing every
/// placed file under its bar. a settled project is answered as sync finds it, without a plan. it
/// hands back the lists data.lock names, found in the text it read, so the warnings read neither
/// file again. `mirrored` says a mirror is set, which may hold the files a changed output's ways
/// on put back.
fn check(
    project: &Project,
    threads: Threads,
    stop: &Stop,
    verify: Option<&Output>,
    mirrored: bool,
) -> Result<(Status, Manifest, Option<Vec<String>>), Error> {
    let (manifest, read_manifest) = hashed(project.manifest()?);
    let (read, mut lock_text, whole) = lock_first(project, (&manifest, read_manifest))?;
    let seen = seen(read_manifest, lock_text.as_deref());
    let mut named = lists_once(&mut lock_text, whole.is_some());
    let lockless = read.is_none();
    // a sync carries a pin over to the name data.toml gives it now, so status reads data.lock
    // as that sync would leave it, and names what it renames
    let (mut lock, carried) = super::sync::rename::forecast(&manifest, read.unwrap_or_default());
    let renamed: BTreeMap<String, String> = carried
        .into_iter()
        .map(|rename| (rename.new, rename.old))
        .collect();
    let (mut unlocked, removed) = out_of_date(&manifest, &lock);
    let waiting = waiting(&lock, &manifest);
    unlocked.extend(waiting.keys().cloned());
    unlocked.extend(renamed.keys().cloned());
    unlocked.sort();
    unlocked.dedup();
    let (not_downloaded, pinned_by) = not_downloaded(&manifest, &lock, &unlocked);
    let (imports, sync_refused) = imports(
        &manifest,
        (&lock, lockless),
        &unlocked,
        (&waiting, &renamed),
    );
    let moved = moved(&manifest, &lock, &unlocked);
    let mut status = Status {
        project: project.root.clone(),
        verified: verify.is_some(),
        sync_refused,
        lockless,
        moved,
        unlocked,
        removed,
        not_downloaded,
        pinned_by,
        renamed,
        waiting,
        imports,
        outputs: output_folders(project, &manifest),
        pins_lockless: if lockless {
            super::project::unpinned(&manifest)
        } else {
            String::new()
        },
        ..Status::default()
    };
    let cache = super::peek_cache()?;
    let mut survey = Survey::read(project, &Folders::of(&manifest), threads, stop)?;
    let manifest = dropped_here(&mut status, manifest, &survey);
    status.unfinished = survey.leftovers().count();
    // status writes no state, so files hashing found unchanged ask for nothing
    survey.needs_writing = false;
    survey.check_doubted(&project.root, &cache)?;
    if let Some(output) = verify {
        status.hashed_only = survey.verify(&project.root, &Scope::All, Some(output))?;
    }
    if arrange::untouched(project, &manifest, &survey, &seen, false, &Scope::All)?.is_some() {
        settled_extra(&mut status, &survey, &manifest);
        return Ok((
            status,
            manifest,
            named.or_else(|| lists_once(&mut lock_text, false)),
        ));
    }
    lock_whole(project, &mut lock, whole.as_ref(), lock_text.as_deref())?;
    named = named.or_else(|| lists_once(&mut lock_text, false));
    let planned = planned(
        &mut status,
        project,
        (&manifest, &lock),
        (&cache, &survey),
        (threads, stop),
    )?;
    if status.sync_refused {
        status.dataset_of = datasets_of(&planned, &status.not_unpacked);
    }
    survey.retarget(&project.root, &planned.targets);
    let actions = compare(&mut status, (project, &manifest), (&survey, &planned))?;
    note_unsupplied(
        &mut status,
        (&lock, &planned, &actions),
        (&cache, mirrored, &survey),
    );
    // a dataset dropped here whose files a drop cut short left is told in one line
    let dropped: HashSet<&str> = status.dropped.iter().map(String::as_str).collect();
    for path in &status.unneeded {
        if let Some(placed) = survey.state.files.get(path)
            && dropped.contains(placed.dataset.as_str())
        {
            let folder = || plan::folder(&manifest, &placed.dataset);
            let (_, paths) = status
                .retiring
                .entry(placed.dataset.clone())
                .or_insert_with(|| (folder(), Vec::new()));
            paths.push(path.clone());
        }
    }
    note_repairs(&mut status, &planned, (&cache, &project.root), stop)?;
    status.gone = gone(&status.missing, &manifest, &survey, &planned);
    let listed: HashSet<&String> = status.damaged.iter().collect();
    status.hashed_only.retain(|path| listed.contains(path));
    drop(planned);
    Ok((status, manifest, named))
}

/// data.toml's manifest with the SHA-256 of its `text`, which status holds no longer.
fn hashed((text, manifest): (String, Manifest)) -> (Manifest, Sha256) {
    (manifest, digest::sha256(text.as_bytes()))
}

/// data.toml, by its SHA-256 `manifest`, and data.lock's `lock` text as status read them.
fn seen(manifest: Sha256, lock: Option<&str>) -> arrange::Seen {
    arrange::Seen {
        manifest,
        lock: lock.map(|text| digest::sha256(text.as_bytes())),
    }
}

/// the lists data.lock's `text` names, for status's warnings, taking the text once no `whole`
/// read of it may come; none, the text left, otherwise.
fn lists_once(text: &mut Option<String>, whole: bool) -> Option<Vec<String>> {
    if whole {
        return None;
    }
    text.take().map(|text| named_lists(&text))
}

/// what [`lock_first`] reads: data.lock, its text and a copy of data.toml for a whole read later.
type LockFirst = (Option<Lock>, Option<String>, Option<Manifest>);

/// data.lock and its text as status reads them first. when its lists were left unread, it also
/// holds a copy of data.toml's `manifest` for the plan, should they be wanted after all. the
/// lists are left unread when the state records a complete sync of `manifest`, by its SHA-256, and
/// of this data.lock, in this fetchloom's format, with every list it names whole. the datasets are
/// then read without the files of their lists, which a settled status needs none of. otherwise, or
/// when that read fails, the whole text is read.
fn lock_first(
    project: &Project,
    (manifest, read): (&Manifest, digest::Sha256),
) -> Result<LockFirst, Error> {
    let Some(text) = project.lock_text()? else {
        return Ok((None, None, None));
    };
    // a lock of inline files alone has no list to leave unread
    if text.contains("files_in")
        && project.synced().is_some_and(|synced| {
            synced.complete
                && synced.manifest == read
                && synced.lock == digest::sha256(text.as_bytes())
        })
        && crate::project::lock::opens_this_format(&text)
        && crate::project::lock::lists_whole(&text, &project.root)
        && let Ok(lock) = Lock::read_unlisted(&text, &project.root)
    {
        tracing::debug!(
            "data.lock is read without its lists' rows, which the last complete sync read"
        );
        let copy = manifest.clone();
        // the copy is held beside the manifest, which a container's room counts again
        if crate::project::lock::limited() {
            crate::project::lock::hold(manifest::held("", &copy));
        }
        return Ok((Some(lock), Some(text), Some(copy)));
    }
    let (lock, text) = project.lock_from(text)?;
    Ok((Some(lock), Some(text), None))
}

/// makes `lock` data.lock read whole from its `text`, when [`lock_first`] read it without its
/// lists' rows and kept data.toml's `manifest` for it, as a sync would take it under the names
/// `manifest` gives: the same datasets with their files, for a project not settled after all.
fn lock_whole(
    project: &Project,
    lock: &mut Lock,
    manifest: Option<&Manifest>,
    text: Option<&str>,
) -> Result<(), Error> {
    if let (Some(manifest), Some(text)) = (manifest, text) {
        let (whole, _) = project.lock_from(text.to_owned())?;
        *lock = super::sync::rename::forecast(manifest, whole).0;
    }
    Ok(())
}

/// the files of `untracked` in outputs' folders that git tracks: one git run for each such folder,
/// and none without such a file, a repository or git.
fn committed(root: &std::path::Path, manifest: &Manifest, untracked: &[String]) -> HashSet<String> {
    let outputs: Vec<&str> = manifest
        .datasets
        .values()
        .filter_map(|entry| entry.at.as_deref())
        .collect();
    let paths: Vec<&str> = untracked.iter().map(String::as_str).collect();
    git::tracked_among(root, &outputs, &paths)
}

/// the folder of each output of `manifest`, by name, as a command run here names it.
fn output_folders(project: &Project, manifest: &Manifest) -> BTreeMap<String, String> {
    manifest
        .datasets
        .iter()
        .filter(|(_, entry)| entry.is_output())
        .map(|(name, _)| {
            let at = plan::folder(manifest, name);
            (name.clone(), super::folder_from_here(&project.root, &at))
        })
        .collect()
}

/// `manifest` as a plain sync places it, without the datasets dropped here, which `status` names.
/// a dataset dropped here is no difference, since a plain sync leaves it out. they are left out of
/// `manifest` itself, so status holds one manifest, not a copy beside it.
fn dropped_here(status: &mut Status, manifest: Manifest, survey: &Survey) -> Manifest {
    status.dropped = manifest
        .datasets
        .keys()
        .filter(|name| survey.state.dropped.contains(*name))
        .cloned()
        .collect();
    status.dropped_owned = status
        .dropped
        .iter()
        .filter(|name| manifest.datasets[*name].is_import())
        .cloned()
        .collect();
    status.dropped_unfreed = status
        .dropped
        .iter()
        .filter(|name| survey.state.freeing.contains(*name))
        .cloned()
        .collect();
    super::drop::placed_owned(manifest, &Scope::All, &survey.state.dropped)
}

/// whether the file at `file` is the cache's `object` itself, or a link to it, compared by
/// identity. unix reads that without opening either file, so a fifo put in the file's place since
/// the survey never holds status.
fn is_cache_copy(file: &std::path::Path, object: &std::path::Path) -> bool {
    match (Identity::of(file), Identity::of(object)) {
        (Ok(file), Ok(object)) => file == object,
        _ => false,
    }
}

/// notes in `status` what putting its files back takes: the downloads, and which damaged files
/// linked to the cache's changed copy below `root` are still that copy, with the other projects
/// on `cache` that place any of their files, which changed with them.
fn note_repairs(
    status: &mut Status,
    planned: &plan::Plan<'_>,
    (cache, root): (&Cache, &std::path::Path),
    stop: &Stop,
) -> Result<(), Error> {
    (status.cached_copy, status.shared_with) = linked_copies(status, planned, (cache, root), stop)?;
    status.downloads = downloads(status, planned, cache);
    Ok(())
}

/// which of the damaged files `status` finds linked to the cache's changed copy below `root` are
/// still that copy, and the other projects on `cache` that place any of their files. none without
/// such a file, so no project is read then.
fn linked_copies(
    status: &Status,
    planned: &plan::Plan<'_>,
    (cache, root): (&Cache, &std::path::Path),
    stop: &Stop,
) -> Result<(HashSet<String>, Vec<PathBuf>), Error> {
    if status.linked.is_empty() {
        return Ok((HashSet::new(), Vec::new()));
    }
    let linked: Vec<&plan::Target<'_>> = planned
        .targets
        .iter()
        .filter(|target| status.linked.contains(&target.path))
        .collect();
    let cached = linked
        .iter()
        .filter(|target| {
            is_cache_copy(
                &native(root, &target.path),
                &cache.object_path(&target.sha256),
            )
        })
        .map(|target| target.path.clone())
        .collect();
    let objects = linked.iter().map(|target| target.sha256).collect();
    // the other projects only word a hint, so one that cannot be read leaves it out, but a stop
    // ends status as anywhere else
    // a project a sync already set right no longer shares a file here that holds the changed bytes
    let holding: Vec<PathBuf> = linked
        .iter()
        .map(|target| native(root, &target.path))
        .collect();
    let set_right = |file: &std::path::Path, _: &Sha256| {
        !holding
            .iter()
            .any(|here| crate::volume::is_same_file(file, here))
    };
    let shared = match super::cache::needing(cache, (root, None), &objects, stop) {
        Ok(needing) => super::cache::still_linked(needing.others, &objects, &set_right),
        Err(error) if error.kind == crate::error::Kind::Interrupted => return Err(error),
        Err(error) => {
            tracing::debug!(%error, "could not tell which projects share a changed copy");
            Vec::new()
        }
    };
    Ok((cached, shared))
}

/// the files a sync of `status` would download, once each, by the link it starts at: one neither
/// the cache nor the data folder holds, or the archive holding it when the cache lacks that too,
/// and each archive never unpacked here that the cache lacks, which a sync downloads first.
fn downloads(
    status: &Status,
    planned: &plan::Plan<'_>,
    cache: &Cache,
) -> Vec<(url::Url, Option<u64>)> {
    let placing: HashSet<&str> = status
        .missing
        .iter()
        .chain(&status.outdated)
        .chain(&status.damaged)
        .map(String::as_str)
        .collect();
    // a changed link that is still the cache's copy changed that copy too, though it looks sealed
    let changed: HashSet<&Sha256> = planned
        .targets
        .iter()
        .filter(|target| status.cached_copy.contains(&target.path))
        .map(|target| &target.sha256)
        .collect();
    let mut seen = HashSet::new();
    let lacks = |sha256: &Sha256, size: u64| {
        !status.holding.contains(sha256)
            && (changed.contains(sha256) || cache.find(sha256, Some(size)).is_none())
    };
    planned
        .targets
        .iter()
        .filter(|target| placing.contains(target.path.as_str()))
        .filter(|target| lacks(&target.sha256, target.size))
        .map(|target| target.file)
        .chain(planned.unknown.iter().map(|(_, archive)| *archive))
        .filter(|file| !file.url.is_empty() && seen.insert(file.sha256))
        .filter(|file| lacks(&file.sha256, file.size))
        .filter_map(|file| Some((url::Url::parse(&file.url).ok()?, Some(file.size))))
        .collect()
}

/// notes in `status` what nothing here can supply, as sync finds it among the writes `actions`
/// decide for the targets `planned` lists from `lock`. those are the writes a plain sync makes, by
/// import and output, and those `--force` makes in a changed output's folder, which mark the
/// output out of reach. a mirror set, as `mirrored` says, may supply an output's, unless a sync
/// here asked it for the files `lock` pins and found some lacking, as the state `survey` read
/// records. sync records that for outputs alone, so an import's files count only where the cache
/// holds them, and its line says what a mirror holding them would do.
fn note_unsupplied(
    status: &mut Status,
    (lock, planned, actions): (&Lock, &plan::Plan<'_>, &[Action]),
    (cache, mirrored, survey): (&Cache, bool, &Survey),
) {
    let targets = &planned.targets;
    let plain = targets
        .iter()
        .zip(actions)
        .filter(|(_, action)| arrange::needs_bytes(action))
        .map(|(target, _)| target);
    let mirrors = arrange::mirror_reach(mirrored, &survey.state.told, |name| {
        arrange::pinned_files(lock, name)
    });
    let outputs = &status.outputs;
    let held = |name: &str| {
        if outputs.contains_key(name) {
            mirrors(name)
        } else {
            Reach::Lost
        }
    };
    status.imported_elsewhere = arrange::unsupplied(plain, (cache, held))
        .into_iter()
        .map(|(name, (_, files))| {
            let paths = files.iter().map(|target| target.path.clone()).collect();
            (name.to_owned(), paths)
        })
        .collect();
    let forced = arrange::forced_writes(targets, actions, &status.changed_outputs);
    let forced = forced.iter().map(|at| &targets[*at]);
    arrange::note_lost(&mut status.changed_outputs, forced, (cache, &mirrors));
}

/// the files of `missing` in a folder that holds no file now, as one deleted whole, each with
/// that folder, no higher than its dataset's own.
fn gone(
    missing: &[String],
    manifest: &Manifest,
    survey: &Survey,
    planned: &plan::Plan<'_>,
) -> HashMap<String, String> {
    let holding = arrange::holding(
        survey
            .disk
            .keys()
            .filter(|path| !survey.made_by_system(path)),
    );
    let missing: HashSet<&str> = missing.iter().map(String::as_str).collect();
    planned
        .targets
        .iter()
        .filter(|target| missing.contains(target.path.as_str()))
        .filter_map(|target| {
            let floor = plan::folder(manifest, target.dataset);
            let folder = arrange::emptied(&holding, &target.path, &floor)?;
            Some((target.path.clone(), format!("{folder}/")))
        })
        .collect()
}

/// notes why `target`, an outdated file placed as `record` says, needs a sync when its bytes are
/// the pinned ones: a link to the cache's copy someone made writable, or the cache's copy where
/// `copy = true` now asks for a writable copy of its own.
fn why_outdated(
    status: &mut Status,
    target: &plan::Target<'_>,
    record: Option<&crate::project::state::Placed>,
) {
    let Some(record) = record.filter(|record| record.sha256 == target.sha256) else {
        return;
    };
    if !target.copy && record.method == crate::place::Method::Hardlink {
        status.unsealed.insert(target.path.clone());
    }
    if target.copy && record.method != crate::place::Method::Copy {
        status.to_copy.insert(target.path.clone());
    }
}

/// files each target of `planned` into the list of what differs, by how `survey` saw it, and
/// lists as extra every other file in the data folder. it hands back what a sync would do with
/// each target.
fn compare(
    status: &mut Status,
    (project, manifest): (&Project, &Manifest),
    (survey, planned): (&Survey, &plan::Plan<'_>),
) -> Result<Vec<Action>, Error> {
    let targets = &planned.targets;
    let going = OnceCell::new();
    let going_now = || {
        going.get_or_init(|| {
            arrange::going(
                survey,
                targets,
                (&planned.unknown, &planned.waiting),
                (&arrange::Outputs::of(manifest), &project.root),
            )
        })
    };
    let freeing = OnceCell::new();
    let mut listed = HashSet::new();
    let mut actions = Vec::with_capacity(targets.len());
    for target in targets {
        let file = native(&project.root, &target.path);
        // sync's own decision for the file, without --force, listed by what a sync does with it
        let mut action = arrange::decide(target, survey, false, &file)?;
        // asked of the few files a list needs it for, as each lookup walks the records again
        let record = || survey.state.files.get(&target.path);
        let list = match &action {
            Action::Place => Some(&mut status.missing),
            // what sync removes before it places anything stands in no file's way
            Action::Blocked(blocker) | Action::Unblock(blocker) | Action::Freed(blocker) => {
                if freeing
                    .get_or_init(|| survey.freeing(going_now()))
                    .frees(blocker)
                {
                    action = Action::Freed(blocker.clone());
                    Some(&mut status.missing)
                } else {
                    if listed.insert(blocker.path.clone()) {
                        status.blocked.push(blocker.clone());
                    }
                    None
                }
            }
            Action::Keep | Action::Vouch(_) => {
                status.holding.insert(target.sha256);
                None
            }
            Action::Adopt(_) => {
                status.holding.insert(target.sha256);
                record().is_none().then_some(&mut status.adoptable)
            }
            Action::Replace(Stale::Damaged { linked }) => {
                if *linked {
                    status.linked.insert(target.path.clone());
                }
                Some(&mut status.damaged)
            }
            Action::Replace(Stale::Outdated) => {
                why_outdated(status, target, record());
                Some(&mut status.outdated)
            }
            Action::Leave(Reason::Foreign) | Action::Overwrite(Reason::Foreign) => {
                Some(&mut status.untracked)
            }
            Action::Leave(reason) | Action::Overwrite(reason) => {
                if *reason == Reason::Shared {
                    status.shared.insert(target.path.clone());
                }
                Some(&mut status.edited)
            }
            Action::Unreadable(_) => Some(&mut status.unreadable),
            Action::Unselected => None,
        };
        if let Some(list) = list {
            list.push(target.path.clone());
        }
        actions.push(action);
    }
    let mut wanted: HashSet<&str> = targets.iter().map(|target| target.path.as_str()).collect();
    // a file in the way is listed as blocking, not also as extra
    let blocked: Vec<String> = status.blocked.iter().map(|b| b.path.clone()).collect();
    wanted.extend(blocked.iter().map(String::as_str));
    let going = going_now();
    // what fetchloom placed of a dataset whose archive's list this machine lacks may be that
    // archive's files, which only the list tells. the same goes for what it placed of a dataset
    // waiting for its file list. so it is neither extra nor going. nor is what it placed of a
    // dataset data.lock does not pin, which a sync pins before it places
    let mut unsure = arrange::unsure((&planned.unknown, &planned.waiting));
    unsure.extend(status.unlocked.iter().map(String::as_str));
    let unrecorded = unrecorded_folders(manifest, survey, &planned.unknown);
    (status.unneeded, status.extra) = extra(survey, &wanted, manifest)
        .into_iter()
        .filter(|path| match survey.state.files.get(path) {
            Some(placed) => !unsure.contains(placed.dataset.as_str()),
            None => !unrecorded
                .iter()
                .any(|folder| path.starts_with(folder.as_str())),
        })
        .partition(|path| going.contains(path));
    sort_unplaced(status, survey, manifest, &wanted);
    let root = (project.root.as_path(), manifest);
    (status.changed_outputs, _) =
        arrange::changed_outputs(root, targets, &actions, survey, &Scope::All);
    status.committed = committed(&project.root, manifest, &status.untracked);
    status.refused =
        arrange::refuse_first_follows(project, manifest, (targets, &actions), survey).err();
    Ok(actions)
}

/// sorts `extra` of `status`, the files no dataset places, `wanted` naming those placed: a changed
/// copy sync kept and a file kept aside stay, an output's folder keeps its own files, and a
/// dataset's folder the person's, as [`sort_extra`] says.
fn sort_unplaced(
    status: &mut Status,
    survey: &Survey,
    manifest: &Manifest,
    wanted: &HashSet<&str>,
) {
    outputs_own(&mut status.extra, survey, manifest, &|path| {
        wanted.contains(path)
    });
    status.kept_copies = kept_copies(&status.extra, wanted);
    status.set_aside = set_aside(&status.extra, survey);
    let marked = |folder: &str| {
        matches!(survey.marks.get(folder), Some(disk::Mark::Made(_)))
            || survey.unrecorded_marker(folder)
    };
    let owned = plan::Owned::of(manifest).with_left(&survey.state.left);
    sort_extra(status, &owned, &marked);
    let plain: Vec<&str> = status
        .extra
        .iter()
        .map(String::as_str)
        .filter(|path| {
            !status.kept_copies.contains_key(*path) && !status.set_aside.contains_key(*path)
        })
        .collect();
    // a large data folder with nothing extra in it is walked no more
    if plain.is_empty() {
        return;
    }
    let disk = survey
        .disk
        .keys()
        .map(String::as_str)
        .filter(|path| !survey.made_by_system(path));
    status.extra_in = extra_folders(&plain, disk);
}

/// of `extra`, the paths in a folder every one of the `disk` files below which is in `extra`,
/// each with the highest such folder, ending in `/`.
fn extra_folders<'a>(
    extra: &[&'a str],
    disk: impl Iterator<Item = &'a str>,
) -> HashMap<String, String> {
    // the folders of `path`, from the highest down, without the file
    let folders = |path: &'a str| path.match_indices('/').map(move |(at, _)| &path[..at]);
    let mut held: HashMap<&str, usize> = HashMap::new();
    for path in disk {
        for folder in folders(path) {
            *held.entry(folder).or_default() += 1;
        }
    }
    let mut extras: HashMap<&str, usize> = HashMap::new();
    for path in extra {
        for folder in folders(path) {
            *extras.entry(folder).or_default() += 1;
        }
    }
    extra
        .iter()
        .filter_map(|path| {
            let folder = folders(path).find(|folder| held.get(folder) == extras.get(folder))?;
            Some(((*path).to_owned(), format!("{folder}/")))
        })
        .collect()
}

/// sorts into `status` the files a settled project's data folder holds that no record claims, as
/// sync finds them.
fn settled_extra(status: &mut Status, survey: &Survey, manifest: &Manifest) {
    // every record is listed as recorded, so a listing of as many files holds no other one,
    // and with nothing extra, sorting it changes nothing
    if survey.disk.len() == survey.state.files.len() {
        return;
    }
    let recorded: HashSet<&str> = survey.state.files.keys().map(String::as_str).collect();
    status.extra = extra(survey, &recorded, manifest);
    sort_unplaced(status, survey, manifest, &recorded);
}

/// leaves in `extra` the files fetchloom did not place that count as differences. these are a
/// changed copy that sync kept and a file moved aside, wherever they are, any file in an output's
/// folder, and a person's file in a fetched dataset's own folder, whose .gitignore hides all it
/// holds from git. it notes in `hidden` each such folder that `marked` says fetchloom's marker
/// stands in. a person's file that git sees, outside every dataset's folder or in one shared with
/// the person, is none of fetchloom's business.
fn sort_extra(status: &mut Status, owned: &plan::Owned, marked: &dyn Fn(&str) -> bool) {
    for path in std::mem::take(&mut status.extra) {
        if status.kept_copies.contains_key(&path) || status.set_aside.contains_key(&path) {
            status.extra.push(path);
            continue;
        }
        match owned.holding(&path) {
            Some((_, owned)) if owned.extras_count => status.extra.push(path),
            Some((folder, owned)) if !owned.shared => {
                if marked(folder) {
                    status.hidden.insert(folder.to_owned());
                }
                status.extra.push(path);
            }
            _ => {}
        }
    }
}

/// the folders, each ending in `/`, where an archive of `unknown` unpacks for a dataset of which
/// `survey` records no placed file, as in a copy, whose state is not used: any file there may be
/// one of the archive's.
fn unrecorded_folders(
    manifest: &Manifest,
    survey: &Survey,
    unknown: &[(&str, &LockedFile)],
) -> Vec<String> {
    if unknown.is_empty() {
        return Vec::new();
    }
    let recorded: HashSet<&str> = survey
        .state
        .files
        .values()
        .map(|placed| placed.dataset.as_str())
        .collect();
    unknown
        .iter()
        .filter(|(dataset, _)| !recorded.contains(dataset))
        .map(|(dataset, archive)| {
            format!(
                "{}/",
                plan::unpacked_folder(manifest, dataset, &archive.path)
            )
        })
        .collect()
}

/// the files of `extra` the state records as a person's file `sync --force` moved out of the way,
/// each with the path it had and whether nothing stands there, so a sync gives it back.
fn set_aside(extra: &[String], survey: &Survey) -> HashMap<String, (String, bool)> {
    extra
        .iter()
        .filter_map(|path| {
            let file = survey.state.aside.get(path)?;
            Some((path.clone(), (file.clone(), survey.is_free(file))))
        })
        .collect()
}

/// the line for `path`, the hidden name `sync --force` kept a person's file `file` under: one a run
/// cut off at once left, which sync moves back while `free`, or one that could not go back.
fn set_aside_row(path: &str, (file, free): &(String, bool), sync: &str) -> String {
    if *free {
        format!(
            "{path} · {file}, which a `sync --force` cut off before its end moved out of the way: {sync} moves it back"
        )
    } else {
        format!(
            "{path} · {file}, which `sync --force` moved out of the way and could not put back: move it or give it another name to keep it"
        )
    }
}

/// the files of `extra` named as sync names the changed copy it keeps of a file of `wanted` it put
/// back, `<file>.changed` or `<file>.changed.2` and on, each with that file.
fn kept_copies(extra: &[String], wanted: &HashSet<&str>) -> HashMap<String, String> {
    extra
        .iter()
        .filter_map(|path| {
            let at = path.rfind(".changed")?;
            let number = &path[at + ".changed".len()..];
            let numbered = number
                .strip_prefix('.')
                .and_then(|number| number.parse::<u32>().ok())
                .is_some_and(|number| number >= 2);
            let file = &path[..at];
            ((number.is_empty() || numbered) && wanted.contains(file))
                .then(|| (path.clone(), file.to_owned()))
        })
        .collect()
}

/// the files in the data folder that no dataset places, sorted. the list leaves out the staging
/// leftovers of an interrupted placement, which the next sync deletes, the files an operating
/// system made, the files an output's patterns leave out of its folder, and the markers of dataset
/// folders that name this project though their record was lost, which are fetchloom's still.
fn extra(survey: &Survey, wanted: &HashSet<&str>, manifest: &Manifest) -> Vec<String> {
    let leftovers: HashSet<&String> = survey.leftovers().collect();
    let lost: HashSet<String> = manifest
        .datasets
        .keys()
        .map(|name| plan::folder(manifest, name))
        .filter(|folder| survey.unrecorded_marker(folder))
        .map(|folder| disk::marker(&folder))
        .collect();
    let mut extra: Vec<String> = survey
        .disk
        .keys()
        .filter(|path| !wanted.contains(path.as_str()) && !leftovers.contains(path))
        .filter(|path| !survey.made_by_system(path) && !lost.contains(path.as_str()))
        .filter(|path| !arrange::passed_over(manifest, survey, path))
        .cloned()
        .collect();
    extra.sort_by(|a, b| units::natural(a, b));
    extra
}

/// keeps in `extra`, of the files in an output's folder, those that are the output's: its extra
/// files, as the survey decides them, a person's file kept aside, which its own row names, and a
/// file the output's own record names that sync keeps. another dataset's file kept there is no
/// change to the output. `wanted` tells the files a pin places.
fn outputs_own(
    extra: &mut Vec<String>,
    survey: &Survey,
    manifest: &Manifest,
    wanted: &dyn Fn(&str) -> bool,
) {
    let extras: HashSet<&str> = survey
        .output_extras(manifest, wanted)
        .map(|(path, _)| path)
        .collect();
    extra.retain(|path| match manifest.output_holding(path) {
        Some((name, _)) => {
            extras.contains(path.as_str())
                || survey.state.aside.contains_key(path)
                || survey
                    .state
                    .files
                    .get(path)
                    .is_some_and(|placed| placed.dataset == name)
        }
        None => true,
    });
}

fn blocker_paths<S: serde::Serializer>(
    blocked: &[Blocker],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(blocked.iter().map(|blocker| &blocker.path))
}

/// what stands in a file's way, in a few words.
fn in_the_way(blocker: &Blocker) -> &'static str {
    match (blocker.found, blocker.folder) {
        (Entry::File, _) => "a file is where a folder belongs",
        (Entry::Link, true) => "a link is where a folder belongs",
        (Entry::Special, true) => "a special file is where a folder belongs",
        (Entry::Link, false) => "a link is where a file belongs",
        (Entry::Special, false) => "a special file is where a file belongs",
        (Entry::Folder, _) if blocker.clearable => "an empty folder is where a file belongs",
        (Entry::Folder, _) => "a folder with files in it is where a file belongs",
    }
}

impl Status {
    /// each kind of file difference with its verb and what follows each path, if anything.
    fn lists(&self) -> [(&'static str, Vec<&String>, Option<String>); 9] {
        let (committed, untracked): (Vec<&String>, _) = self
            .untracked
            .iter()
            .partition(|path| self.committed.contains(*path));
        // git's copy that holds the pinned bytes but for the line ends git converted
        let converted: HashSet<&str> = self
            .changed_outputs
            .iter()
            .filter_map(|output| output.line_ends.as_ref())
            .flat_map(crate::source::local::LineEnds::files)
            .collect();
        let (converted, committed) = committed
            .into_iter()
            .partition(|path| converted.contains(path.as_str()));
        [
            ("Missing", self.missing.iter().collect(), None),
            ("Edited", self.edited.iter().collect(), None),
            (
                "Untracked",
                untracked,
                Some("holds other bytes than data.lock pins".to_owned()),
            ),
            (
                "Committed",
                committed,
                Some(format!(
                    "git's copy holds other bytes than data.lock pins, and it stays, as {}",
                    crate::source::local::FORCE_KEEPS_GIT
                )),
            ),
            (
                "Committed",
                converted,
                Some(format!(
                    "git's copy differs from the pinned bytes only in its line ends, and it stays, as {}",
                    crate::source::local::FORCE_KEEPS_GIT
                )),
            ),
            (
                "Unreadable",
                self.unreadable.iter().collect(),
                Some("this account cannot read it, so what it holds is unknown".to_owned()),
            ),
            ("Outdated", self.outdated.iter().collect(), None),
            ("Extra", self.extra.iter().collect(), None),
            (
                "Extra",
                self.unneeded.iter().collect(),
                Some(format!(
                    "fetchloom placed it and no dataset needs it now, so {} removes it",
                    self.a_sync()
                )),
            ),
        ]
    }

    /// a plain sync as a row names it: its command, or just "a sync" while one is refused, as the
    /// hints then say what comes first.
    fn a_sync(&self) -> String {
        if self.sync_refused {
            "a sync".to_owned()
        } else {
            format!("`{}`", crate::suggested::command("sync"))
        }
    }

    /// the dataset `line` of `--check` names, whose own sync sets it right while a plain sync is
    /// refused; none where a plain sync runs.
    fn only_sync_of(&self, line: &ready::Unready) -> Option<String> {
        if !self.sync_refused {
            return None;
        }
        if let ready::Unready::Unpinned(name) = line {
            return Some(name.clone());
        }
        let path = line.path()?;
        // a blocker may stand where a folder on a file's way belongs
        self.dataset_of.get(path).cloned().or_else(|| {
            let folder = format!("{path}/");
            self.dataset_of
                .iter()
                .find(|(placed, _)| placed.starts_with(&folder))
                .map(|(_, dataset)| dataset.clone())
        })
    }

    fn needs_sync(&self) -> bool {
        !self.unneeded.is_empty() || self.places()
    }

    /// whether a plain `sync` sets every difference right, so nothing needs a person's look first,
    /// as in a fresh clone.
    fn sync_repairs_all(&self) -> bool {
        self.needs_sync()
            && !self.lockless
            && self.imports.is_empty()
            && self.unreadable.is_empty()
            && self.edited.is_empty()
            && self.untracked.is_empty()
            && self.extra.is_empty()
            && self.blocked.is_empty()
            && self
                .damaged
                .iter()
                .all(|path| !self.hashed_only.contains(path))
    }

    /// whether a file of `paths` is one a plain sync can bring, as no import this cache lacks is,
    /// nor a damaged one only hashing found.
    fn fetchable(&self, paths: &[String]) -> bool {
        let elsewhere: HashSet<&String> = self.imported_elsewhere.values().flatten().collect();
        paths.iter().any(|path| {
            !elsewhere.contains(path) && !self.hashed_only.contains(path) && !self.left_whole(path)
        })
    }

    /// whether `path` is in the folder of an output a sync leaves whole, as it changed since it
    /// was pinned.
    fn left_whole(&self, path: &str) -> bool {
        self.changed_outputs
            .iter()
            .any(|changed| disk::is_inside(path, &changed.at))
    }

    /// whether a sync has more to do than remove what no dataset needs: pin, place or put back.
    /// an output it leaves whole, as its folder changed or is gone, it pins anew at most, placing
    /// nothing, and a file fetchloom did not place it keeps, placing nothing there either.
    fn places(&self) -> bool {
        let left = |name: &String| {
            self.changed_outputs
                .iter()
                .any(|changed| changed.name == *name)
        };
        !self.removed.is_empty()
            || !self.not_downloaded.is_empty()
            || self.unlocked.iter().any(|name| {
                !self.waiting.contains_key(name) && !self.imports.contains_key(name) && !left(name)
            })
            || self.fetchable(&self.missing)
            || !self.not_unpacked.is_empty()
            || self.fetchable(&self.outdated)
            || self.fetchable(&self.damaged)
    }
}

/// a faint line on stderr for each dataset dropped on this machine.
fn tell_dropped(output: &Output, status: &Status) {
    for name in &status.dropped {
        if let Some((folder, paths)) = status.retiring.get(name) {
            let left = match paths.len() {
                1 => "its file".to_owned(),
                count => format!("{} of its files", units::grouped(count as u64)),
            };
            output.report(
                "Dropped",
                &format!(
                    "{name} · a drop cut short left {left} in {folder}; `{}` finishes it",
                    crate::suggested::command(&format!("drop {name}"))
                ),
            );
            continue;
        }
        if status.dropped_unfreed.contains(name) {
            output.faint_step(
                "Dropped",
                &format!(
                    "{name} · a drop cut short before it freed the cache; `{}` frees what the cache still holds of it",
                    crate::suggested::command(&format!("drop {name}"))
                ),
            );
            continue;
        }
        // no source gives back an import's files, so only the folder mirror drop found them on can
        let back = if status.dropped_owned.contains(name) {
            format!(
                "`{}` brings it back from a folder mirror that holds it",
                crate::suggested::command(&format!("sync {name} --mirror <folder>"))
            )
        } else {
            format!(
                "`{}` brings it back",
                crate::suggested::command(&format!("sync {name}"))
            )
        };
        output.faint_step(
            "Dropped",
            &format!("{name} · freed on this machine; {back}"),
        );
    }
}

/// a faint line on stderr counting the files that hold the pinned bytes though fetchloom did not
/// place them, which are no difference.
fn tell_adoptable(output: &Output, status: &Status) {
    let (hold, them) = match status.adoptable.len() {
        0 => return,
        1 => ("holds", "it"),
        _ => ("hold", "them"),
    };
    output.faint_step(
        "In place",
        &format!(
            "{} already {hold} the pinned bytes; {} records {them} as placed",
            units::count(status.adoptable.len() as u64, "file", "files"),
            status.a_sync()
        ),
    );
}

/// a row for each dataset only its source's digests pin, saying which sync downloads it.
fn tell_not_downloaded(output: &Output, status: &Status) {
    for name in &status.not_downloaded {
        let by = status.pinned_by.get(name).copied().unwrap_or("digests");
        // MD5 alone checks the first download, which then records the SHA-256 the pin lacks
        let does = match by {
            "MD5" => "downloads it, checks its MD5 and records its SHA-256",
            "SHA-256" => "downloads and checks it",
            _ => {
                "downloads and checks it, and records the SHA-256 of each file pinned by MD5 alone"
            }
        };
        output.report(
            "To download",
            &format!(
                "{name} · pinned by its source's {by}, not downloaded yet; `{}` {does}",
                crate::suggested::command(&format!("sync {name}"))
            ),
        );
    }
}

/// a row per dataset data.lock does not pin as data.toml has it now.
fn tell_unlocked(output: &Output, status: &Status) {
    let unpinned = if status.lockless {
        "data.lock does not exist"
    } else {
        "data.toml changed since data.lock was written"
    };
    for name in &status.unlocked {
        if let Some(waiting) = status.waiting.get(name) {
            output.report(
                "Waiting",
                &format!("{name} · its file list {} is not there", waiting.part),
            );
            continue;
        }
        let reason = match (status.renamed.get(name), status.imports.get(name)) {
            (Some(old), _) => format!(
                "data.lock pins it as {old}, which data.toml does not have, and {} keeps that pin under this name without asking the source",
                status.a_sync()
            ),
            (None, Some(true)) if status.outputs.contains_key(name) => {
                "an output, so a change to its entry in data.toml takes a new pin of its folder"
                    .to_owned()
            }
            (None, Some(false)) if status.outputs.contains_key(name) => {
                "an output, and data.lock holds no pin of it".to_owned()
            }
            (None, Some(true)) => {
                "imported from files, so a change to its entry in data.toml cannot pin other files"
                    .to_owned()
            }
            (None, Some(false)) => {
                "imported from files, and data.lock holds no pin of them".to_owned()
            }
            (None, None) => match status.moved.get(name) {
                Some((from, to)) => format!(
                    "data.lock pins it at {from}, and {} moves that pin to {to}",
                    status.a_sync()
                ),
                None => unpinned.to_owned(),
            },
        };
        output.report("Unlocked", &format!("{name} · {reason}"));
    }
}

/// a row on stdout per difference, so a pipe or file gets rows and stderr the story; a script gets
/// every file, a terminal one row per folder gone whole and at most `SHOWN` per kind.
fn list(output: &Output, status: &Status) {
    let shown = output.answer_width().map(|_| SHOWN);
    tell_dropped(output, status);
    tell_adoptable(output, status);
    tell_unlocked(output, status);
    for name in &status.removed {
        output.report(
            "Removed",
            &format!(
                "{name} · not in data.toml, so {} takes it out of data.lock",
                status.a_sync()
            ),
        );
    }
    tell_not_downloaded(output, status);
    let retiring: HashSet<&String> = status
        .retiring
        .values()
        .flat_map(|(_, paths)| paths)
        .collect();
    for (verb, paths, said) in status.lists() {
        let mut rows: Vec<(String, u64)> = Vec::new();
        let mut folders: HashMap<&str, usize> = HashMap::new();
        for path in paths.into_iter().filter(|path| !retiring.contains(path)) {
            let whole = status.gone.get(path).or_else(|| status.extra_in.get(path));
            if let Some(folder) = whole.filter(|_| shown.is_some()) {
                // a folder that held one file is named by that file
                let at = *folders.entry(folder).or_insert_with(|| {
                    rows.push(((*path).clone(), 0));
                    rows.len() - 1
                });
                rows[at].1 += 1;
                if rows[at].1 > 1 {
                    rows[at].0 =
                        format!("{folder} · {}", units::count(rows[at].1, "file", "files"));
                }
            } else if let Some(said) = &said {
                rows.push((format!("{path} · {said}"), 1));
            } else if let Some(file) = status.set_aside.get(path) {
                rows.push((set_aside_row(path, file, &status.a_sync()), 1));
            } else if let Some(file) = status.kept_copies.get(path) {
                rows.push((
                    format!(
                        "{path} · a changed copy sync kept of {file}: compare the two, keep what you need, then delete it"
                    ),
                    1,
                ));
            } else if status.shared.contains(path) {
                rows.push((
                    format!("{path} · changed through a hardlink other projects may share"),
                    1,
                ));
            } else if status.unsealed.contains(path) {
                rows.push((
                    format!(
                        "{path} · a link to the cache's copy made writable, so an edit would change it for every project"
                    ),
                    1,
                ));
            } else if status.to_copy.contains(path) {
                rows.push((
                    format!("{path} · needs a writable copy, as copy = true asks"),
                    1,
                ));
            } else {
                rows.push((path.clone(), 1));
            }
        }
        report_rows(output, verb, rows, shown);
    }
    for archive in &status.not_unpacked {
        let said = match status.unproven.get(archive) {
            Some(why) => format!("{archive} · {why}, so a sync downloads it"),
            None => format!(
                "{archive} · this machine has no list of the files it holds, so they are not checked"
            ),
        };
        output.report("Unchecked", &said);
    }
    let blocked = status
        .blocked
        .iter()
        .map(|blocker| (format!("{} · {}", blocker.path, in_the_way(blocker)), 1));
    report_rows(output, "Blocked", blocked.collect(), shown);
    let damaged = status.damaged.iter().map(|path| {
        let cause = if status.cached_copy.contains(path) {
            "linked to the cache's copy, which was changed"
        } else if status.linked.contains(path) {
            "was linked to the cache's copy, which was changed"
        } else {
            "its bytes changed though its size and time did not"
        };
        (format!("{path} · {cause}"), 1)
    });
    report_rows(output, "Damaged", damaged.collect(), shown);
}

/// says where a person's files lie that git never sees: a fetched dataset's own folder, whose
/// .gitignore hides all it holds, so `git status` lists none of them.
fn tell_hidden(output: &Output, status: &Status) {
    let folders: Vec<&str> = status.hidden.iter().map(String::as_str).collect();
    if folders.is_empty() {
        return;
    }
    let named = if folders.len() > 3 {
        format!(
            "{}, {} and {} more dataset folders",
            folders[0],
            folders[1],
            units::grouped(folders.len() as u64 - 2)
        )
    } else {
        units::listed(&folders, "and")
    };
    let (hides, them) = if folders.len() == 1 {
        ("its .gitignore hides the folder", "it")
    } else {
        ("each one's .gitignore hides its folder", "them")
    };
    output.hint(&format!(
        "git sees none of the files you put in {named}, since {hides}: keep files of your own in a folder outside {them}"
    ));
}

/// at most `shown` of `rows` under `verb`, each a row's text and the files it stands for, then
/// how many files the rest stand for and how to see them. none of `shown` prints every row.
fn report_rows(output: &Output, verb: &str, rows: Vec<(String, u64)>, shown: Option<usize>) {
    let most = shown.unwrap_or(usize::MAX);
    let hidden: u64 = rows.iter().skip(most).map(|(_, files)| files).sum();
    output.report_all(verb, rows.into_iter().take(most).map(|(text, _)| text));
    report_more(output, hidden, false);
}

/// the row after those a terminal shows, saying how many more there are and that a pager gets
/// them all, as a script reading stdout does.
fn report_more(output: &Output, hidden: u64, detail: bool) {
    if hidden == 0 {
        return;
    }
    let text = format!(
        "and {} more · `{} | less` shows all",
        units::grouped(hidden),
        crate::suggested::command("status")
    );
    if detail {
        report_detail(output, &text);
    } else {
        output.report("", &text);
    }
}

/// a `-v` row under the row before it, on stdout with it.
fn report_detail(output: &Output, text: &str) {
    if output.shows_details() {
        output.report("", text);
    }
}

/// the closing line, and whether anything differs.
fn sum_up(output: &Output, status: &Status) -> bool {
    let differences = status.removed.len()
        + status.unlocked.len()
        + status.not_downloaded.len()
        + status.not_unpacked.len()
        + status.blocked.len()
        + status.damaged.len()
        + status
            .lists()
            .iter()
            .map(|(_, paths, _)| paths.len())
            .sum::<usize>();
    if differences == 0 {
        output.done(
            "Ok",
            if status.verified {
                "everything matches data.lock, checked byte for byte"
            } else {
                "everything matches data.lock by size and time"
            },
        );
        return false;
    }
    output.mark(
        "Found",
        &format!(
            "{} from data.lock",
            units::count(differences as u64, "difference", "differences")
        ),
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::Level;

    /// files of a person's own roll up to the highest folder only they fill, as a derivatives
    /// folder in a dataset's does. a file beside pinned files, or in a folder that also holds one,
    /// keeps a row of its own.
    #[test]
    fn extra_files_roll_up_to_the_highest_folder_they_fill_alone() {
        let derived = [
            "data/iris/derivatives/sub-01/a.txt",
            "data/iris/derivatives/sub-02/b.txt",
        ];
        let extra = [
            derived[0],
            derived[1],
            "data/iris/notes.txt",
            "data/iris/raw/x.txt",
        ];
        let disk = extra.into_iter().chain([
            "data/iris/.gitignore",
            "data/iris/iris.csv",
            "data/iris/raw/pinned.csv",
        ]);
        let rolled = extra_folders(&extra, disk);
        for path in derived {
            assert_eq!(
                rolled.get(path).map(String::as_str),
                Some("data/iris/derivatives/"),
                "{rolled:?}"
            );
        }
        assert_eq!(rolled.len(), 2, "{rolled:?}");
    }

    /// a link is the cache's copy, a fifo put in its place is not and is never opened, and a file
    /// of its own is not either.
    #[cfg(unix)]
    #[test]
    fn only_a_link_to_the_object_is_the_cache_copy() {
        let dir = tempfile::tempdir().unwrap();
        let object = dir.path().join("object");
        std::fs::write(&object, b"pinned").unwrap();
        let own = dir.path().join("own");
        std::fs::write(&own, b"pinned").unwrap();
        assert!(!is_cache_copy(&own, &object));
        let link = dir.path().join("link");
        if std::fs::hard_link(&object, &link).is_err() {
            return crate::test_skips::skip("hardlinks", "this disk makes no hardlinks");
        }
        assert!(is_cache_copy(&link, &object));
        let fifo = dir.path().join("fifo");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if !made.is_ok_and(|made| made.success()) {
            return crate::test_skips::skip("fifos", "this disk or system makes no fifo");
        }
        assert!(!is_cache_copy(&fifo, &object));
    }

    #[test]
    fn sync_is_suggested_for_repairable_differences_but_not_for_personal_edits() {
        let output = crate::test_support::plain_output(Level::Quiet);
        let clean = Status::default();
        assert!(!clean.needs_sync());
        assert!(!sum_up(&output, &clean));
        for category in 0..9 {
            let mut status = Status::default();
            let paths = match category {
                0 => &mut status.removed,
                1 => &mut status.unlocked,
                2 => &mut status.missing,
                3 => &mut status.not_unpacked,
                4 => &mut status.outdated,
                5 => &mut status.untracked,
                6 => &mut status.unneeded,
                7 => &mut status.edited,
                _ => &mut status.extra,
            };
            paths.push("data/set/file.csv".to_owned());
            // an untracked file is a person's own until they say otherwise, so a sync keeps it
            // and places nothing
            let placed = category < 7 && category != 5;
            assert_eq!(status.needs_sync(), placed, "category {category}");
            assert_eq!(status.sync_repairs_all(), placed, "category {category}");
            assert!(sum_up(&output, &status), "category {category}");
        }
        // a file that holds the pinned bytes is no difference, though sync records it
        let adoptable = Status {
            adoptable: vec!["data/set/file.csv".to_owned()],
            ..Status::default()
        };
        assert!(!adoptable.needs_sync());
        assert!(!sum_up(&output, &adoptable));
        let mut damaged = Status::default();
        damaged.damaged.push("data/set/file.csv".to_owned());
        assert!(damaged.needs_sync() && damaged.sync_repairs_all());
        damaged.hashed_only.insert("data/set/file.csv".to_owned());
        assert!(!damaged.needs_sync(), "only sync --verify finds it");
        assert!(!damaged.sync_repairs_all());
        assert!(sum_up(&output, &damaged));
        // a file of an import this cache lacks is none a sync can bring, while one beside it is
        let mut missing = Status {
            missing: vec!["data/raw/a.csv".to_owned(), "data/set/file.csv".to_owned()],
            ..Status::default()
        };
        missing
            .imported_elsewhere
            .insert("raw".to_owned(), vec!["data/raw/a.csv".to_owned()]);
        assert!(missing.needs_sync());
        missing.missing.pop();
        assert!(!missing.needs_sync());
        let mut unlocked = Status {
            unlocked: vec!["set".to_owned()],
            ..Status::default()
        };
        assert!(unlocked.sync_repairs_all());
        unlocked.lockless = true;
        assert!(!unlocked.sync_repairs_all(), "a sync would pin new bytes");
    }

    /// a file fetchloom did not place is a difference in a fetched dataset's own folder, the
    /// innermost folder deciding, and is named as hidden from git where fetchloom's marker stands.
    /// so are a changed copy that sync kept, a file moved aside and a file in an output's folder.
    /// a person's file that git sees, outside every dataset's folder or in one shared with the
    /// person, is dropped.
    #[test]
    fn only_owned_folders_judge_the_files_fetchloom_did_not_place() {
        let owned = plan::Owned::from_folders(&[
            ("data/iris", false, false),
            ("data/iris/inner", true, false),
            ("data/out", true, false),
            ("data/shared", false, true),
            ("data/wine", false, false),
        ]);
        let paths = |paths: &[&str]| paths.iter().map(|path| (*path).to_owned()).collect();
        let mut status = Status {
            extra: paths(&[
                "data/iris/notes.txt",
                "data/iris/iris.csv.changed",
                "data/iris/inner/made.csv",
                "data/iris/innermost.csv",
                "data/iris2/notes.txt",
                "data/out/new.csv",
                "data/processed/clean.csv",
                "data/processed/.clean.csv.aside",
                "data/shared/mine.csv",
                "data/wine/.gitignore",
                "notes.txt",
            ]),
            ..Status::default()
        };
        status.kept_copies.insert(
            "data/iris/iris.csv.changed".to_owned(),
            "data/iris/iris.csv".to_owned(),
        );
        status.set_aside.insert(
            "data/processed/.clean.csv.aside".to_owned(),
            ("data/processed/clean.csv".to_owned(), true),
        );
        sort_extra(&mut status, &owned, &|folder| folder != "data/wine");
        assert_eq!(
            status.extra,
            paths(&[
                "data/iris/notes.txt",
                "data/iris/iris.csv.changed",
                "data/iris/inner/made.csv",
                "data/iris/innermost.csv",
                "data/out/new.csv",
                "data/processed/.clean.csv.aside",
                "data/wine/.gitignore",
            ]) as Vec<String>
        );
        assert_eq!(
            status.hidden,
            BTreeSet::from(["data/iris".to_owned()]),
            "git sees the files of an output's folder, a shared one and one fetchloom left unmarked"
        );
    }

    #[test]
    fn json_status_keeps_every_path_including_link_edits_and_unknown_archives() {
        let status = Status {
            damaged: (0..25)
                .map(|index| format!("data/set/{index}.csv"))
                .collect(),
            not_unpacked: vec!["data/set/archive.zip".to_owned()],
            removed: vec!["old".to_owned()],
            ..Status::default()
        };
        let value = serde_json::to_value(&status).unwrap();
        assert_eq!(value["damaged"].as_array().unwrap().len(), 25);
        assert_eq!(value["damaged"][24], "data/set/24.csv");
        assert!(value.get("edited_elsewhere").is_none());
        assert_eq!(
            value["not_unpacked"],
            serde_json::json!(["data/set/archive.zip"])
        );
        assert_eq!(value["removed"], serde_json::json!(["old"]));
        assert_eq!(value["edited"], serde_json::json!([]));
    }

    /// status reads data.toml once: the warnings after its check use what the check read.
    #[test]
    fn status_reads_data_toml_once() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("data.toml"),
            "[datasets.iris]\nref = \"zenodo:1\"\n",
        )
        .unwrap();
        let project = Project::at(dir.path().to_path_buf());
        let context = crate::cli::project::tests::offline_context();
        let before = crate::project::manifest::tests::reads();
        brief(&context, &project).unwrap();
        assert_eq!(crate::project::manifest::tests::reads() - before, 1);
    }

    #[test]
    fn a_copy_an_interrupted_sync_left_behind_is_not_extra() {
        let dir = tempfile::tempdir().unwrap();
        let project = Project::at(dir.path().to_path_buf());
        let folder = project.root.join("data").join("weather");
        std::fs::create_dir_all(&folder).unwrap();
        for name in [
            "table.csv",
            ".fetchloom-0123456789abcdef.copy",
            ".fetchloom-notes.copy",
        ] {
            std::fs::write(folder.join(name), name).unwrap();
        }
        let survey = Survey::read(
            &project,
            &Folders::data("data"),
            Threads::default(),
            &Stop::default(),
        )
        .unwrap();

        assert_eq!(
            extra(&survey, &HashSet::new(), &Manifest::parse("").unwrap()),
            [
                "data/weather/.fetchloom-notes.copy",
                "data/weather/table.csv"
            ]
        );
    }
}
