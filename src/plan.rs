//! where every locked file lands in the project, checked for clashes before anything is written,
//! with names compared as a disk that ignores case does, so a lock placing here places on windows.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::archive;
use crate::cache::{Cache, Member};
use crate::digest::Sha256;
use crate::error::{Error, Kind};
use crate::glob::{self, Glob};
use crate::name;
use crate::project::lock::archives::{self, Archive, Pinned};
use crate::project::lock::{Lock, Locked, LockedFile};
use crate::project::manifest::{self, Manifest, MemberFilter, Members, Source};

/// one file a lock places.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target<'a> {
    pub(crate) dataset: &'a str,
    /// the path in the project, with `/` between folders.
    pub(crate) path: String,
    pub(crate) sha256: Sha256,
    pub(crate) size: u64,
    /// a writable copy, for tools that write into their inputs.
    pub(crate) copy: bool,
    /// the file a source lists whose download holds the target's bytes: the file itself, or the
    /// archive it unpacks from.
    pub(crate) file: &'a LockedFile,
}

impl<'a> Target<'a> {
    fn unpacked(&self) -> bool {
        self.file.unpacks_to.is_some()
    }

    /// the path in its dataset of the archive the target unpacks from, if it is in one.
    fn archive(&self) -> Option<&'a str> {
        self.unpacked().then_some(self.file.path.as_str())
    }

    /// the link data.lock downloads the target's bytes from on their own: none for a file an
    /// archive holds, or one no link fetches.
    pub(crate) fn link(&self) -> Option<&'a str> {
        (!self.unpacked() && !self.file.url.is_empty()).then_some(self.file.url.as_str())
    }
}

/// every file a lock places, and the archives whose files this machine does not know yet.
#[derive(Debug, Default)]
pub(crate) struct Plan<'a> {
    pub(crate) targets: Vec<Target<'a>>,
    /// archives never unpacked on this machine, with their dataset, so the files they hold
    /// cannot be planned until they are.
    pub(crate) unknown: Vec<(&'a str, &'a LockedFile)>,
    /// the datasets that wait for their file list, none of whose files is known.
    pub(crate) waiting: Vec<&'a str>,
}

/// the folder a dataset lands in, relative to the project: the data folder itself for
/// `path = "."`, and an output's own folder for an output.
pub(crate) fn folder(manifest: &Manifest, name: &str) -> String {
    if let Some(at) = manifest
        .datasets
        .get(name)
        .and_then(|entry| entry.at.as_deref())
    {
        return at.to_owned();
    }
    match subfolder(manifest, name) {
        None => manifest.data_dir.clone(),
        Some(inner) => format!("{}/{inner}", manifest.data_dir),
    }
}

/// the folder a dataset lands in below the data folder: none for `path = "."`, which lands in the
/// data folder itself, or for an output, which lands at its own folder.
pub(crate) fn subfolder<'a>(manifest: &'a Manifest, name: &'a str) -> Option<&'a str> {
    let entry = manifest.datasets.get(name);
    if entry.is_some_and(manifest::Entry::is_output) {
        return None;
    }
    match entry.and_then(|entry| entry.path.as_deref()) {
        Some(manifest::DATA_FOLDER_ITSELF) => None,
        inner => Some(inner.unwrap_or(name)),
    }
}

/// the folders fetchloom owns in a project: each dataset's, and nothing beside them. a file
/// fetchloom did not place outside all of them is a person's own, which git sees and fetchloom
/// leaves alone. one in a dataset's folder is the person's too, kept, and a difference from
/// data.lock where the folder's .gitignore keeps it out of git.
#[derive(Debug, Default)]
pub(crate) struct Owned {
    /// by the folder's path in the project.
    folders: HashMap<String, OwnedFolder>,
}

/// a folder fetchloom owns, and what a file it did not place there is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OwnedFolder {
    /// whether a file fetchloom did not place there is one sync acts on, as in an output's
    /// folder, whose files are all its own; in a fetched dataset's it is a person's, kept.
    pub(crate) extras_count: bool,
    /// whether the person shares the folder with its datasets, as the data folder itself or one
    /// holding another dataset's folder, whose .gitignore names the datasets' entries, so git
    /// still sees a person's files there. a fetched dataset's other folders git keeps none of.
    pub(crate) shared: bool,
}

impl Owned {
    /// the folder of each dataset `manifest` names.
    pub(crate) fn of(manifest: &Manifest) -> Owned {
        let named: Vec<(String, bool)> = manifest
            .datasets
            .iter()
            .map(|(name, entry)| (self::folder(manifest, name), entry.is_output()))
            .collect();
        let all: HashSet<&str> = named.iter().map(|(folder, _)| folder.as_str()).collect();
        let mut holding = HashSet::new();
        for (folder, _) in &named {
            let mut at = folder.as_str();
            while let Some((up, _)) = at.rsplit_once('/') {
                if all.contains(up) {
                    holding.insert(up);
                }
                at = up;
            }
        }
        let folders = named
            .iter()
            .map(|(folder, output)| {
                let owned = OwnedFolder {
                    extras_count: *output,
                    shared: *folder == manifest.data_dir || holding.contains(folder.as_str()),
                };
                (folder.clone(), owned)
            })
            .collect();
        Owned { folders }
    }

    /// these folders and each of `left`, an old folder of an output whose move left files there
    /// under its .gitignore, that no dataset's folder is now: fetchloom owns it as a fetched
    /// dataset's own while those files stay.
    #[must_use]
    pub(crate) fn with_left<'l>(mut self, left: impl IntoIterator<Item = &'l String>) -> Owned {
        for folder in left {
            self.folders.entry(folder.clone()).or_insert(OwnedFolder {
                extras_count: false,
                shared: false,
            });
        }
        self
    }

    /// the folders of `folders`, each with whether its extras count and whether it is shared.
    #[cfg(test)]
    pub(crate) fn from_folders(folders: &[(&str, bool, bool)]) -> Owned {
        let folders = folders
            .iter()
            .map(|(folder, extras_count, shared)| {
                let owned = OwnedFolder {
                    extras_count: *extras_count,
                    shared: *shared,
                };
                ((*folder).to_owned(), owned)
            })
            .collect();
        Owned { folders }
    }

    /// the owned folder `path`, a path in the project, is in, the innermost where folders nest,
    /// with its path; none outside every one.
    pub(crate) fn holding<'p>(&self, path: &'p str) -> Option<(&'p str, &OwnedFolder)> {
        let mut at = path;
        while let Some((folder, _)) = at.rsplit_once('/') {
            if let Some(owned) = self.folders.get(folder) {
                return Some((folder, owned));
            }
            at = folder;
        }
        None
    }
}

/// the plan for `lock`, with each archive standing for the files the cache records it unpacked
/// to.
pub(crate) fn from_cache<'a>(
    manifest: &Manifest,
    lock: &'a Lock,
    cache: &Cache,
) -> Result<Plan<'a>, Error> {
    plan(manifest, lock, &|archive| archive.recorded(cache))
}

/// [`from_cache`] for an add of `added`, whose patterns came from its command line: a clash names
/// those options, since a failed add leaves data.toml without them.
pub(crate) fn from_cache_adding<'a>(
    manifest: &Manifest,
    lock: &'a Lock,
    cache: &Cache,
    added: &[String],
) -> Result<Plan<'a>, Error> {
    let patterns = adding(added.iter().map(String::as_str).collect());
    let mut plan = planned(
        manifest,
        &lock.datasets,
        &|archive| archive.recorded(cache),
        &patterns,
    )?;
    plan.waiting = waiting(lock);
    Ok(plan)
}

/// the datasets of `lock` that wait for their file list, by name.
fn waiting(lock: &Lock) -> Vec<&str> {
    lock.still_waiting()
        .map(|waiting| waiting.name.as_str())
        .collect()
}

/// refuses, before anything downloads, a clash among the files of `datasets` the cache's records
/// already place. an archive with no record is checked once it is unpacked, before any placing.
/// a clash in a dataset of `added`, whose patterns came from an add's command line, names its
/// options, as [`from_cache_adding`] does.
pub(crate) fn foresee<'a>(
    manifest: &Manifest,
    datasets: impl IntoIterator<Item = &'a Locked>,
    cache: &Cache,
    added: &BTreeSet<String>,
) -> Result<(), Error> {
    // in data.lock's order, so a clash names its datasets as the later check does
    let mut datasets: Vec<&Locked> = datasets.into_iter().collect();
    datasets.sort_by(|a, b| a.name.cmp(&b.name));
    let members = |archive: &Archive<'_>| archive.recorded(cache);
    let patterns = adding(added.iter().map(String::as_str).collect());
    planned(manifest, datasets, &members, &patterns).map(drop)
}

/// where each dataset's patterns were written, in a run that adds `added` from its command line.
fn adding(added: HashSet<&str>) -> impl Fn(&str) -> Patterns + '_ {
    move |dataset| {
        if added.contains(dataset) {
            Patterns::OnCommandLine
        } else {
            Patterns::InDataToml
        }
    }
}

/// every file the lock places for data.toml's datasets, with archives as `members` recorded them,
/// or the first clash. datasets may share a folder, never a path. a dataset `fetchloom drop` left
/// out here places nothing.
pub(crate) fn plan<'a>(
    manifest: &Manifest,
    lock: &'a Lock,
    members: &dyn Fn(&Archive<'_>) -> Option<Vec<Member>>,
) -> Result<Plan<'a>, Error> {
    let patterns = |_: &str| Patterns::InDataToml;
    let mut plan = planned(manifest, &lock.datasets, members, &patterns)?;
    plan.waiting = waiting(lock);
    Ok(plan)
}

/// [`plan`] for `datasets`, telling a clash in each dataset as `patterns` says where its patterns
/// were written.
fn planned<'a>(
    manifest: &Manifest,
    datasets: impl IntoIterator<Item = &'a Locked>,
    members: &dyn Fn(&Archive<'_>) -> Option<Vec<Member>>,
    patterns: &dyn Fn(&str) -> Patterns,
) -> Result<Plan<'a>, Error> {
    let span = tracing::debug_span!("plan", files = tracing::field::Empty).entered();
    let mut plan = Plan::default();
    for dataset in datasets {
        // a dataset drop left out here has no files in the data folder at all
        let Some(entry) = manifest
            .datasets
            .get(&dataset.name)
            .filter(|entry| entry.place)
        else {
            continue;
        };
        let source = &entry.source;
        let folder = folder(manifest, &dataset.name);
        // a pin data.toml has moved past is planned as it stands until sync pins again, so its
        // member filters may not fit it yet
        let current = dataset.drift(entry).is_none();
        if current {
            archives_named(&dataset.name, source, dataset)?;
        }
        let (targets, unknown) = (plan.targets.len(), plan.unknown.len());
        // a pipeline writes its output again, so its files are never links to the cache's copy
        let copy = entry.copy || entry.is_output();
        let expanded = expand(
            &mut plan,
            &dataset.name,
            &folder,
            copy,
            &dataset.files,
            &source.members,
            members,
        );
        if let Err(error) = expanded {
            if current {
                return Err(error);
            }
            plan.targets.truncate(targets);
            plan.unknown.truncate(unknown);
            let unfiltered = Members::new();
            expand(
                &mut plan,
                &dataset.name,
                &folder,
                copy,
                &dataset.files,
                &unfiltered,
                members,
            )?;
        }
    }
    check_by(&plan.targets, patterns)?;
    check_outputs(manifest, &plan.targets)?;
    span.record("files", plan.targets.len());
    Ok(plan)
}

/// refuses a members table whose key names or, as a glob, matches no archive the dataset's pin
/// unpacks, as when an upgrade renamed it: the files it left out would come back without a word.
fn archives_named(name: &str, source: &Source, locked: &Locked) -> Result<(), Error> {
    let archives: Vec<&str> = locked
        .files
        .iter()
        .filter(|file| file.unpacks_to.is_some())
        .map(|file| file.path.as_str())
        .collect();
    let Some((archive, filter)) = source.members.unmatched(&archives).next() else {
        return Ok(());
    };
    let error = Error::new(
        Kind::ProjectInvalid,
        format!("members.\"{archive}\" in datasets.{name} names no archive data.lock pins for it"),
    );
    let error = match filter.lines.get("members") {
        Some(line) => error.detail(line.clone()),
        None => error,
    };
    Err(error.help(match archives.first() {
        Some(first) => format!("name an archive by its path in data.lock, such as \"{first}\""),
        None => format!(
            "datasets.{name} has no archive fetchloom unpacks, so remove its members tables"
        ),
    }))
}

/// adds where one dataset's files land in `folder`, an archive standing for the files `members`
/// says it unpacked to that its table in `filters` keeps. each kept file lands where the whole
/// archive puts it, so a filter never moves a file. a split archive stands at its first part.
/// `project.invalid` refuses an archive two glob keys match, and an own table whose select
/// matches none of its files or that keeps none. once this machine knows every archive, it also
/// refuses a glob key's select that matches no file of any archive it covers.
pub(crate) fn expand<'a>(
    plan: &mut Plan<'a>,
    dataset: &'a str,
    folder: &str,
    copy: bool,
    files: &'a [LockedFile],
    filters: &Members,
    members: &dyn Fn(&Archive<'_>) -> Option<Vec<Member>>,
) -> Result<(), Error> {
    let pinned = archives::pinned(files);
    let alone = pinned.len() == 1;
    let mut covered: Vec<Covered<'_, 'a>> = Vec::new();
    for each in pinned {
        let archive = match each {
            Pinned::File(file) => {
                plan.targets.push(Target {
                    dataset,
                    path: name::joined(folder, &file.path),
                    sha256: file.sha256,
                    size: file.size,
                    copy,
                    file,
                });
                continue;
            }
            Pinned::Archive(archive) => archive,
        };
        let file = archive.file;
        let target = |path: &str, sha256, size| Target {
            dataset,
            path: name::joined(folder, path),
            sha256,
            size,
            copy,
            file,
        };
        // before the archive's files are known, so two globs stop a run before it downloads
        let filter = filters.of(dataset, &file.path)?;
        let glob = filter
            .filter(|(key, _)| *key != file.path)
            .map(|(key, filter)| Covered::find(&mut covered, key, filter));
        let Some(members) = members(&archive) else {
            if let Some(glob) = glob {
                covered[glob].archives += 1;
                covered[glob].unknown = true;
            }
            plan.unknown.push((dataset, file));
            continue;
        };
        if let (Some((key, filter)), None) = (filter, glob) {
            selected(dataset, key, &file.path, filter, &members)?;
        }
        let before = plan.targets.len();
        for (member, path) in members
            .iter()
            .zip(unpacked_paths(archive.path(), alone, &members))
        {
            if filter.is_none_or(|(_, filter)| filter.keeps(&member.path)) {
                plan.targets.push(target(&path, member.sha256, member.size));
            }
        }
        let kept = plan.targets.len() > before;
        if let Some(glob) = glob {
            covered[glob].add(&file.path, members, kept);
            continue;
        }
        if let Some((key, filter)) = filter
            && !kept
            && !members.is_empty()
        {
            return Err(left_nothing(
                dataset,
                (key, filter),
                archive_name(&file.path),
                &format!(
                    "loosen the patterns, or exclude \"{}\" in datasets.{dataset} to leave the whole archive out",
                    crate::glob::escape(&file.path)
                ),
            ));
        }
    }
    for glob in covered {
        glob.refuse(dataset)?;
    }
    Ok(())
}

/// the refusal of `table`, a key and its table, whose select and exclude leave no file of
/// `what`, with `help`.
fn left_nothing(
    dataset: &str,
    (key, filter): (&str, &MemberFilter),
    what: &str,
    help: &str,
) -> Error {
    let error = Error::new(
        Kind::ProjectInvalid,
        format!(
            "select and exclude in members.\"{key}\" of datasets.{dataset} leave no file of {what}"
        ),
    );
    let line = ["exclude", "select", "members"]
        .iter()
        .find_map(|key| filter.lines.get(key));
    match line {
        Some(line) => error.detail(line.clone()),
        None => error,
    }
    .help(help.to_owned())
}

/// the archives a glob key's table covers in one dataset, which select patterns their files match
/// and whether it keeps a file. shards differ, so a pattern needs a match in one of them, and only
/// a table that keeps no file of any is a mistake.
struct Covered<'m, 'a> {
    key: &'m str,
    filter: &'m MemberFilter,
    archives: u64,
    /// whether an archive it covers is not unpacked on this machine yet, which may hold a match.
    unknown: bool,
    /// for each select pattern, whether a file of an archive matches it.
    matched: Vec<bool>,
    /// whether the table keeps a file of an archive it covers, and whether they hold any.
    kept: bool,
    held: bool,
    /// the first archive it covers whose files are known, with them, for the refusal's help.
    first: Option<(&'a str, Vec<Member>)>,
}

impl<'m, 'a> Covered<'m, 'a> {
    /// the place in `covered` of the glob key `key` with its table `filter`, added when new.
    fn find(covered: &mut Vec<Covered<'m, 'a>>, key: &'m str, filter: &'m MemberFilter) -> usize {
        if let Some(at) = covered.iter().position(|glob| glob.key == key) {
            return at;
        }
        covered.push(Covered {
            key,
            filter,
            archives: 0,
            unknown: false,
            matched: vec![false; filter.select.globs().len()],
            kept: false,
            held: false,
            first: None,
        });
        covered.len() - 1
    }

    /// counts the archive at `archive`, which holds `members`, the patterns they match, and
    /// whether the table `kept` a file of it.
    fn add(&mut self, archive: &'a str, members: Vec<Member>, kept: bool) {
        self.archives += 1;
        self.kept |= kept;
        self.held |= !members.is_empty();
        let paths: HashSet<&str> = members.iter().map(|member| member.path.as_str()).collect();
        for (glob, matched) in self.filter.select.globs().iter().zip(&mut self.matched) {
            *matched = *matched || holds(&members, &paths, glob);
        }
        if self.first.is_none() {
            self.first = Some((archive, members));
        }
    }

    /// refuses, once every archive it covers is known, the first select pattern none of them
    /// matched, or the table when it keeps no file of any of them.
    fn refuse(self, dataset: &str) -> Result<(), Error> {
        let Some((archive, members)) = self.first.filter(|_| !self.unknown) else {
            return Ok(());
        };
        let inside = format!(
            "the {} it covers",
            crate::units::count(self.archives, "archive", "archives")
        );
        if let Some(at) = self.matched.iter().position(|matched| !matched) {
            let unmatched = &self.filter.select.globs()[at];
            return Err(unmatched_select(
                dataset,
                (self.key, self.filter),
                &inside,
                unmatched,
                (archive, &members),
            ));
        }
        if self.held && !self.kept {
            return Err(left_nothing(
                dataset,
                (self.key, self.filter),
                &inside,
                &format!(
                    "loosen the patterns, or exclude \"{}\" in datasets.{dataset} to leave every archive it covers out",
                    self.key
                ),
            ));
        }
        Ok(())
    }
}

/// whether a file among `members`, whose paths are `paths`, matches `glob`: looked up when it
/// names one path, as exclude writes one.
fn holds(members: &[Member], paths: &HashSet<&str>, glob: &Glob) -> bool {
    match glob.literal() {
        Some(path) => paths.contains(path.as_str()),
        None => members.iter().any(|member| glob.matches(&member.path)),
    }
}

/// refuses a select pattern of `filter`, the table under `key` of the archive at `archive`, that
/// matches no file the archive holds.
fn selected(
    dataset: &str,
    key: &str,
    archive: &str,
    filter: &MemberFilter,
    members: &[Member],
) -> Result<(), Error> {
    let paths: HashSet<&str> = members.iter().map(|member| member.path.as_str()).collect();
    match filter
        .select
        .globs()
        .iter()
        .find(|glob| !holds(members, &paths, glob))
    {
        Some(unmatched) => Err(unmatched_select(
            dataset,
            (key, filter),
            archive_name(archive),
            unmatched,
            (archive, members),
        )),
        None => Ok(()),
    }
}

/// the refusal of `unmatched`, a select pattern of `table` matching no file `inside` says where,
/// showing a file of `example` or the pattern that would match below the archive's top folder.
fn unmatched_select(
    dataset: &str,
    (key, filter): (&str, &MemberFilter),
    inside: &str,
    unmatched: &Glob,
    (archive, members): (&str, &[Member]),
) -> Error {
    let error = Error::new(
        Kind::ProjectInvalid,
        format!(
            "the select pattern \"{}\" in members.\"{key}\" of datasets.{dataset} matches no file inside {inside}",
            unmatched.as_str()
        ),
    );
    let error = match filter.lines.get("select") {
        Some(line) => error.detail(line.clone()),
        None => error,
    };
    let name = archive_name(archive);
    let topped = common_top(members)
        .map(|top| format!("{top}/{}", unmatched.as_str().trim_start_matches('/')))
        .filter(|topped| {
            Glob::new(topped)
                .is_ok_and(|glob| members.iter().any(|member| glob.matches(&member.path)))
        });
    error.help(match (topped, members.first()) {
        (Some(topped), _) => {
            format!("try \"{topped}\": paths inside an archive start with its top folder")
        }
        (None, Some(example)) => format!("paths inside {name} look like \"{}\"", example.path),
        (None, None) => format!("{name} holds no files"),
    })
}

fn archive_name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

/// a dataset exclude pattern matching files inside an archive, which it leaves where they are,
/// since it chooses among the files the source lists, though its writer likely meant them out.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Unreached {
    pub(crate) dataset: String,
    pub(crate) pattern: String,
    /// the archives the files are inside, by their paths in data.lock, each once.
    pub(crate) archives: Vec<String>,
    /// the files, by their paths in the project.
    pub(crate) paths: Vec<String>,
}

/// the exclude patterns of each dataset a run listed again that match no file its source
/// listed. data.lock keeps no file an exclude left out, so only a listing tells this.
pub(crate) type Unlisted = HashMap<String, Vec<String>>;

/// each exclude of a dataset that matches a planned file inside an archive by its path below the
/// dataset's folder, unless it left out a listed file, as `unlisted` tells, and so did its job. a
/// dataset `unlisted` lacks has none.
pub(crate) fn unreached(
    manifest: &Manifest,
    targets: &[Target],
    unlisted: &Unlisted,
) -> Vec<Unreached> {
    let mut found: Vec<Unreached> = Vec::new();
    let mut by_dataset: HashMap<&str, Option<(String, glob::Set)>> = HashMap::new();
    let inside_archives = targets
        .iter()
        .filter(|target| target.unpacked())
        .map(|target| (target, target.file));
    for (target, archive) in inside_archives {
        let Some((inside, excluded)) = by_dataset
            .entry(target.dataset)
            .or_insert_with(|| {
                let source = &manifest.datasets.get(target.dataset)?.source;
                let missed = unlisted.get(target.dataset)?;
                let excluded: Vec<Glob> = source
                    .exclude
                    .iter()
                    .filter(|glob| missed.iter().any(|pattern| pattern == glob.as_str()))
                    .cloned()
                    .collect();
                let inside = format!("{}/", folder(manifest, target.dataset));
                (!excluded.is_empty()).then(|| (inside, glob::Set::new(excluded)))
            })
            .as_ref()
        else {
            continue;
        };
        let Some(glob) = target
            .path
            .strip_prefix(inside.as_str())
            .and_then(|path| excluded.matching(path))
        else {
            continue;
        };
        let at = found
            .iter()
            .position(|seen| seen.dataset == target.dataset && seen.pattern == glob.as_str())
            .unwrap_or_else(|| {
                found.push(Unreached {
                    dataset: target.dataset.to_owned(),
                    pattern: glob.as_str().to_owned(),
                    archives: Vec::new(),
                    paths: Vec::new(),
                });
                found.len() - 1
            });
        let unreached = &mut found[at];
        if !unreached.archives.contains(&archive.path) {
            unreached.archives.push(archive.path.clone());
        }
        unreached.paths.push(target.path.clone());
    }
    found
}

/// where the patterns that decide a dataset's files are set, so a clash says where to change
/// them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Patterns {
    InDataToml,
    OnCommandLine,
}

/// where an archive's files land in its dataset's folder, in `members`' order: a dataset that is
/// one archive gets them without their shared top folder, as nix's fetchzip does; one beside other
/// files keeps a lone top folder or file as `unzip` would, else a folder named after the archive.
pub(crate) fn unpacked_paths(archive: &str, alone: bool, members: &[Member]) -> Vec<String> {
    let (beside, name) = archive.rsplit_once('/').unwrap_or(("", archive));
    let top = common_top(members);
    if alone {
        return match top {
            Some(top) => place_under(beside, members, |path| &path[top.len() + 1..]),
            None => place_under(beside, members, |path| path),
        };
    }
    let lone = top.is_some() || matches!(members, [only] if !only.path.contains('/'));
    let inside = if lone {
        beside.to_owned()
    } else {
        name::joined(beside, archive::stem(name))
    };
    place_under(&inside, members, |path| path)
}

/// the folder, relative to the project, that every file of `archive`, a file of `dataset`, lands
/// below, whatever the archive holds: the one the archive is in, as [`unpacked_paths`] places.
pub(crate) fn unpacked_folder(manifest: &Manifest, dataset: &str, archive: &str) -> String {
    let folder = folder(manifest, dataset);
    match archive.rsplit_once('/') {
        Some((beside, _)) => format!("{folder}/{beside}"),
        None => folder,
    }
}

fn place_under(folder: &str, members: &[Member], rest: impl Fn(&str) -> &str) -> Vec<String> {
    members
        .iter()
        .map(|member| name::joined(folder, rest(&member.path)))
        .collect()
}

/// the one top folder every member sits under, when there is one.
fn common_top(members: &[Member]) -> Option<&str> {
    let (top, _) = members.first()?.path.split_once('/')?;
    members
        .iter()
        .all(|member| {
            member
                .path
                .strip_prefix(top)
                .is_some_and(|rest| rest.starts_with('/'))
        })
        .then_some(top)
}

/// how a disk that ignores case or unicode composition sees a name, as [`name::fold`] keys it.
fn key(path: &str) -> String {
    name::fold(path)
}

/// a warning and its help for each dataset whose `path` is likely not what was meant: one ending in
/// the name of a file placed straight inside it, as `path = "train.csv"` gives
/// data/train.csv/train.csv, or one starting with the data folder's name, as `path = "data/iris"`
/// gives data/data/iris.
pub(crate) fn doubtful_paths(manifest: &Manifest, plan: &Plan) -> Vec<(String, String)> {
    let mut warnings = Vec::new();
    for (dataset, entry) in &manifest.datasets {
        let Some(path) = entry
            .path
            .as_deref()
            .filter(|path| *path != manifest::DATA_FOLDER_ITSELF)
        else {
            continue;
        };
        if let Some(said) = file_shaped(manifest, plan, dataset, path) {
            warnings.push(said);
        }
        if let Some(said) = data_named(manifest, dataset, path) {
            warnings.push(said);
        }
    }
    warnings
}

/// the warning for `path` of `dataset` when it ends in the name of a file placed straight inside
/// it: `path` names a folder.
fn file_shaped(
    manifest: &Manifest,
    plan: &Plan,
    dataset: &str,
    path: &str,
) -> Option<(String, String)> {
    let (parent, name) = path
        .rsplit_once('/')
        .unwrap_or((manifest::DATA_FOLDER_ITSELF, path));
    let inside = format!("{}/", folder(manifest, dataset));
    let named = key(name);
    let file = plan.targets.iter().find_map(|target| {
        let file = target.path.strip_prefix(&inside)?;
        (target.dataset == dataset && !file.contains('/') && key(file) == named).then_some(file)
    })?;
    let meant = match parent {
        manifest::DATA_FOLDER_ITSELF => format!("{}/{file}", manifest.data_dir),
        parent => format!("{}/{parent}/{file}", manifest.data_dir),
    };
    Some((
        format!("path = \"{path}\" makes a folder named {name}, so the file is {inside}{file}"),
        format!(
            "path names a folder; to put the file at {meant}, set path = \"{parent}\" on datasets.{dataset} in data.toml"
        ),
    ))
}

/// the warning for `path` of `dataset` when it starts with the data folder, or the data folder's
/// own name, as a path written from the project's root does.
fn data_named(manifest: &Manifest, dataset: &str, path: &str) -> Option<(String, String)> {
    let parts: Vec<&str> = path.split('/').collect();
    let data: Vec<&str> = manifest.data_dir.split('/').collect();
    let same = |one: &str, other: &str| key(one) == key(other);
    let skipped = if parts.len() >= data.len() && parts.iter().zip(&data).all(|(a, b)| same(a, b)) {
        data.len()
    } else if data.last().is_some_and(|own| same(parts[0], own)) {
        1
    } else {
        return None;
    };
    let rest = parts[skipped..].join("/");
    let (meant, set) = if rest.is_empty() {
        (manifest.data_dir.clone(), manifest::DATA_FOLDER_ITSELF)
    } else {
        (format!("{}/{rest}", manifest.data_dir), rest.as_str())
    };
    Some((
        format!(
            "path = \"{path}\" starts with the data folder's name, so datasets.{dataset} lands in {}",
            folder(manifest, dataset)
        ),
        format!(
            "path starts inside the data folder; to put the dataset in {meant}, set path = \"{set}\" on datasets.{dataset} in data.toml"
        ),
    ))
}

/// the sorted paths below the folder of `locked` that windows or a fat disk cannot store, only to
/// be told. [`name::unportable`] finds them among its files and kept archive members, each with
/// whether it comes out of an archive, which windows then cannot unpack.
pub(crate) fn unportable(
    manifest: &Manifest,
    locked: &Locked,
    members: &dyn Fn(&Archive<'_>) -> Option<Vec<Member>>,
) -> Vec<(String, bool)> {
    let Some(source) = manifest
        .datasets
        .get(&locked.name)
        .map(|entry| &entry.source)
    else {
        return Vec::new();
    };
    let folder = folder(manifest, &locked.name);
    let mut plan = Plan::default();
    // a members table that no longer fits is refused where the plan is made
    if expand(
        &mut plan,
        &locked.name,
        &folder,
        false,
        &locked.files,
        &source.members,
        members,
    )
    .is_err()
    {
        return Vec::new();
    }
    let inside = format!("{folder}/");
    let mut paths: Vec<(String, bool)> = plan
        .targets
        .into_iter()
        .filter_map(|target| {
            let path = target.path.strip_prefix(&inside)?;
            name::unportable(path).map(|_| (path.to_owned(), target.unpacked()))
        })
        .collect();
    paths.sort_unstable();
    paths
}

/// refuses a file of one dataset in the folder of an output of another, as a disk that ignores
/// case sees it: every file in an output's folder is the output's, so a capture never takes in
/// another dataset's file and a sync never places one among the output's.
fn check_outputs(manifest: &Manifest, targets: &[Target]) -> Result<(), Error> {
    let outputs: Vec<(&str, &manifest::Entry, String)> = manifest
        .datasets
        .iter()
        .filter_map(|(name, entry)| {
            let at = entry.at.as_deref()?;
            Some((name.as_str(), entry, format!("{}/", key(at))))
        })
        .collect();
    if outputs.is_empty() {
        return Ok(());
    }
    for target in targets {
        let path = key(&target.path);
        let Some((output, entry, _)) = outputs
            .iter()
            .find(|(output, _, inside)| target.dataset != *output && path.starts_with(inside))
        else {
            continue;
        };
        let at = entry.at.as_deref().unwrap_or_default();
        let error = Error::new(
            Kind::ProjectInvalid,
            format!(
                "dataset {} places {} in {at}, the folder of the output {output}, where every file is the output's",
                target.dataset, target.path
            ),
        );
        let error = match entry.lines.get("at") {
            Some(line) => error.detail(line.clone()),
            None => error,
        };
        let other = match manifest.datasets.get(target.dataset) {
            Some(other) if other.is_output() => "at",
            _ => "path",
        };
        return Err(error.help(format!(
            "give datasets.{output} an at no other dataset places files in, or datasets.{} another {other}",
            target.dataset
        )));
    }
    Ok(())
}

/// refuses targets that cannot all be stored: a name this machine cannot store, two files on one
/// path as a disk that ignores case sees it, or a file where a folder must be.
pub(crate) fn check(targets: &[Target], patterns: Patterns) -> Result<(), Error> {
    check_by(targets, &|_| patterns)
}

/// [`check`], with where each dataset's patterns were written as `patterns` says.
fn check_by(targets: &[Target], patterns: &dyn Fn(&str) -> Patterns) -> Result<(), Error> {
    let mut files: HashMap<String, &Target> = HashMap::with_capacity(targets.len());
    let mut folders: HashMap<String, &Target> = HashMap::new();
    for target in targets {
        if let Some(reason) = name::metadata(&target.path) {
            // inside an archive, the name is the source's, as other refused member names are
            let kind = if target.unpacked() {
                Kind::SourceInvalid
            } else {
                Kind::ProjectInvalid
            };
            return Err(
                Error::new(kind, format!("{} is refused because {reason}", target.path))
                    .help(leave_out("it", target, patterns(target.dataset))),
            );
        }
        if let Some(reason) = name::unstorable(&target.path) {
            return Err(Error::new(
                Kind::ProjectInvalid,
                format!("{} cannot be stored on this machine: {reason}", target.path),
            )
            .help(leave_out("it", target, patterns(target.dataset))));
        }
        let path_key = key(&target.path);
        if let Some(other) = files.insert(path_key.clone(), target) {
            return Err(clash(other, target, targets, patterns));
        }
        let mut parent = path_key.as_str();
        while let Some((folder, _)) = parent.rsplit_once('/') {
            // a folder seen before had its own parents recorded with it
            if folders.contains_key(folder) {
                break;
            }
            folders.insert(folder.to_owned(), target);
            parent = folder;
        }
    }
    let first = folders
        .iter()
        .filter(|(folder, _)| files.contains_key(*folder))
        .min_by_key(|(folder, _)| *folder);
    let Some((folder, inside)) = first else {
        return Ok(());
    };
    let file = files[folder];
    let message = if file.dataset == inside.dataset {
        format!(
            "{} is a file, but {} needs a folder there",
            file.path, inside.path
        )
    } else {
        format!(
            "dataset {} places a file at {}, but dataset {} needs a folder there for {}",
            file.dataset, file.path, inside.dataset, inside.path
        )
    };
    let help = fix(file, inside, targets, patterns);
    Err(Error::new(Kind::ProjectInvalid, message).help(help))
}

fn clash(
    first: &Target,
    second: &Target,
    targets: &[Target],
    patterns: &dyn Fn(&str) -> Patterns,
) -> Error {
    let datasets = format!("datasets {} and {}", first.dataset, second.dataset);
    let spellings = first.path != second.path && name::same_composed(&first.path, &second.path);
    let ignored = !spellings && name::same_to_hfs(&first.path, &second.path);
    let (one, other) = (name::spelled(&first.path), name::spelled(&second.path));
    let message = match (first.path == second.path, first.dataset == second.dataset) {
        (true, true) => match (first.archive(), second.archive()) {
            (Some(one), Some(other)) if one != other => format!(
                "two files would land on {}: one from {one} and one from {other}",
                first.path
            ),
            _ => format!("two files would land on {}", first.path),
        },
        (true, false) => format!("{datasets} would both place {}", first.path),
        (false, true) if spellings => format!(
            "{one} and {other} are one name in two unicode spellings, which macos disks take for one file"
        ),
        (false, false) if spellings => format!(
            "{datasets} would place {one} and {other}, one name in two unicode spellings, which macos disks take for one file"
        ),
        (false, true) if ignored => format!("{one} and {other} are one file on {}", name::ON_HFS),
        (false, false) if ignored => format!(
            "{datasets} would place {one} and {other}, one file on {}",
            name::ON_HFS
        ),
        (false, true) => format!(
            "{} and {} would be the same file on a disk that ignores case",
            first.path, second.path
        ),
        (false, false) => format!(
            "{datasets} would place {} and {}, the same file on a disk that ignores case",
            first.path, second.path
        ),
    };
    Error::new(Kind::ProjectInvalid, message).help(fix(first, second, targets, patterns))
}

/// how to resolve a clash of `first` and `second`: a folder of its own for one of two datasets,
/// or within one dataset an archive kept packed or a file left out.
fn fix(
    first: &Target,
    second: &Target,
    targets: &[Target],
    patterns: &dyn Fn(&str) -> Patterns,
) -> String {
    if first.dataset != second.dataset {
        return format!(
            "give datasets.{} or datasets.{} another path in data.toml",
            first.dataset, second.dataset
        );
    }
    let patterns = patterns(first.dataset);
    let unpacked = [first, second].into_iter().find(|target| target.unpacked());
    let listed = [first, second]
        .into_iter()
        .find(|target| !target.unpacked())
        .map(|target| target.file);
    if let (Some(member), Some(listed)) = (unpacked, listed) {
        return beside(member, listed, targets, patterns);
    }
    if unpacked.is_none() && patterns == Patterns::OnCommandLine {
        let others: Vec<&str> = targets
            .iter()
            .filter(|target| target.dataset == second.dataset && target.file != second.file)
            .map(|target| target.file.path.as_str())
            .collect();
        return format!(
            "leave {} out with {}",
            name::spelled(&second.path),
            glob::exclusion_flag_among(&second.file.path, &others)
        );
    }
    let left_out = leave_out("one of them", unpacked.unwrap_or(second), patterns);
    match (first.archive(), second.archive()) {
        (Some(one), Some(other)) if one != other => format!(
            "{left_out}, or give each archive a dataset of its own, whose folder keeps its files apart"
        ),
        _ => left_out,
    }
}

/// how to resolve a clash in one dataset between `member`, inside an archive, and `listed` beside
/// it: leave out either, the member only while its archive keeps another file, or keep it packed.
fn beside(member: &Target, listed: &LockedFile, targets: &[Target], patterns: Patterns) -> String {
    let dataset = member.dataset;
    let archive = member.file.path.as_str();
    let named = format!("the {} beside {archive}", listed.path);
    if patterns == Patterns::OnCommandLine {
        return format!(
            "leave out {named} with {}, or keep {archive} packed with --no-extract",
            glob::exclusion_flag(&listed.path)
        );
    }
    let exclude = toml_edit::Value::from(glob::escape(&listed.path));
    let packed = format!("set extract = false on datasets.{dataset} to keep its archives packed");
    let others = targets
        .iter()
        .any(|target| target.file == member.file && target.path != member.path);
    if others {
        format!(
            "leave out {named} with exclude = [{exclude}] in datasets.{dataset}, or the one inside it with exclude in [datasets.{dataset}.members.\"{archive}\"], or {packed}"
        )
    } else {
        format!("leave out {named} with exclude = [{exclude}] in datasets.{dataset}, or {packed}")
    }
}

fn leave_out(what: &str, target: &Target, patterns: Patterns) -> String {
    let archive = target.archive();
    match (archive, patterns) {
        (Some(archive), Patterns::InDataToml) => format!(
            "leave {what} out with exclude in [datasets.{dataset}.members.\"{archive}\"] in data.toml, or set extract = false on datasets.{dataset} to keep its archives packed",
            dataset = target.dataset,
        ),
        (Some(_), Patterns::OnCommandLine) => {
            "pass --no-extract to keep archives packed".to_owned()
        }
        (None, Patterns::InDataToml) => format!(
            "leave {what} out with an exclude pattern in datasets.{} in data.toml",
            target.dataset
        ),
        (None, Patterns::OnCommandLine) => format!("leave {what} out with --exclude"),
    }
}

#[cfg(test)]
mod tests;
