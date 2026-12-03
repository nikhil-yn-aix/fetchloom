//! the .gitignore that fetchloom keeps in each dataset folder it places files in, so git ignores
//! what it placed and leaves everything beside it to the person. in a folder that only datasets
//! fill, it holds `*`. in a folder the person shares, which is the data folder itself or one
//! holding another dataset's folder, it holds the datasets' own entries, each anchored, as
//! `/train.csv` and `/images/`. one writer makes and rewrites them all. one record in the state,
//! the SHA-256 of what fetchloom last wrote in each, says which are fetchloom's. a marker is made
//! only where nothing stands, recorded before it is made, and rewritten or deleted only while it
//! holds what the record says. one that only looks like a marker is never taken.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{self, Read as _, Write as _};
use std::path::Path;

use super::super::disk::{self, Mark, Survey};
use super::{Action, Elsewhere, Placement, Scope, Unsure};
use crate::digest;
use crate::output::{Output, Warning};
use crate::place::{self, Placer};
use crate::plan::{self, Target};
use crate::project::manifest::Manifest;
use crate::project::state::{Once, State, Told};
use crate::project::{Project, gitignore_escaped, native};

/// what a marker of a folder only datasets fill holds: git ignores every entry, the marker too.
const TEXT: &[u8] = b"*\n";

/// the first line of a marker that names the datasets' entries.
const NAMES: &str = "# fetchloom keeps the dataset files placed here out of git, and rewrites this list as they change\n";

/// how the last line of a marker starts. it names the project the marker is of. a marker is this
/// project's only while it names this project's id, so another project's, a copy's or a moved
/// root's, which name another, are never taken for its own.
const PROJECT: &str = "# fetchloom project ";

/// the most entries a marker names one by one: git matches every line against every path it
/// looks at, so a folder the person shares with more gets no marker.
const MOST_NAMED: usize = 1000;

/// the most of a marker read to tell whether it holds what fetchloom wrote, far past what it
/// writes.
const READ_MOST: u64 = 1 << 20;

/// what the marker of a dataset folder holds, as [`contents`] decides it.
#[derive(Debug)]
pub(super) enum Content {
    /// the marker's text.
    Text(Vec<u8>),
    /// no marker: the person shares the folder, and its datasets put this many entries at its
    /// top, more than a marker names one by one, while `*` would hide the person's files too.
    Unnamed(usize),
    /// no marker: git keeps the folder, an output's, as [`kept_in_git`] finds.
    Tracked,
}

/// what each dataset folder of `targets` should have for a marker. it is `*`. for a folder the
/// person shares, the data folder itself or one holding another dataset's folder, it is the top
/// entries of the datasets placed there, anchored, and the marker itself. it is none past
/// [`MOST_NAMED`] of them, and none in an output's folder that git keeps. the files the survey's
/// state records for a dataset of `unsure` count too, since they stay while nothing tells which it
/// needs.
pub(super) fn contents(
    manifest: &Manifest,
    targets: &[Target],
    (survey, unsure): (&Survey, Unsure<'_>),
) -> BTreeMap<String, Content> {
    let state = &survey.state;
    let id = state.id.as_deref();
    let unsure = super::unsure(unsure);
    // the plan lists each dataset's targets together, so each run of them is looked at once
    let runs: Vec<&[Target]> = targets
        .chunk_by(|one, next| one.dataset == next.dataset)
        .collect();
    let folder_of: HashMap<&str, String> = runs
        .iter()
        .map(|run| run[0].dataset)
        .chain(unsure.iter().copied())
        .map(|dataset| (dataset, plan::folder(manifest, dataset)))
        .collect();
    let placing: BTreeSet<&str> = runs
        .iter()
        .map(|run| folder_of[run[0].dataset].as_str())
        .collect();
    let folders = DatasetFolders::of(manifest);
    let mut named: HashMap<&str, Entries> = placing
        .iter()
        .filter(|folder| folders.shared(folder))
        .map(|folder| (*folder, Entries::default()))
        .collect();
    if !named.is_empty() {
        for run in &runs {
            let folder = folder_of[run[0].dataset].as_str();
            if let Some(entries) = named.get_mut(folder) {
                for target in *run {
                    entries.add(folder, &target.path);
                }
            }
        }
        // a dataset whose files are not all known keeps those placed, which targets may name too
        let staying = state
            .files
            .iter()
            .filter(|(_, placed)| unsure.contains(placed.dataset.as_str()));
        if !unsure.is_empty() {
            for (path, placed) in staying {
                let folder = folder_of[placed.dataset.as_str()].as_str();
                if let Some(entries) = named.get_mut(folder) {
                    entries.add(folder, path);
                    entries.again = true;
                }
            }
        }
    }
    placing
        .into_iter()
        .map(|folder| {
            let content = match named.remove(folder) {
                _ if kept_in_git(manifest, survey, folder) => Content::Tracked,
                None => Content::Text(named_for(TEXT.to_vec(), id)),
                Some(entries) => entries.content(id),
            };
            (folder.to_owned(), content)
        })
        .collect()
}

/// the names at the top of a folder the person shares that its datasets place: files, which
/// targets name once each, and folders, which many files share.
#[derive(Default)]
struct Entries<'a> {
    files: Vec<&'a str>,
    folders: HashSet<&'a str>,
    /// whether a name may have come twice, as from both a target and a record.
    again: bool,
}

impl<'a> Entries<'a> {
    /// notes the top name of `path`, a path in `folder`.
    fn add(&mut self, folder: &str, path: &'a str) {
        let Some(inside) = path
            .strip_prefix(folder)
            .and_then(|rest| rest.strip_prefix('/'))
        else {
            return;
        };
        match inside.split_once('/') {
            Some((top, _)) => {
                self.folders.insert(top);
            }
            None => self.files.push(inside),
        }
    }

    /// the marker naming each entry, of the project `id`, or none past [`MOST_NAMED`] of them.
    fn content(mut self, id: Option<&str>) -> Content {
        if self.again {
            self.files.sort_unstable();
            self.files.dedup();
        }
        let count = self.files.len() + self.folders.len();
        if count > MOST_NAMED {
            return Content::Unnamed(count);
        }
        let entries: BTreeSet<(&str, bool)> = self
            .files
            .iter()
            .map(|file| (*file, false))
            .chain(self.folders.iter().map(|folder| (*folder, true)))
            .collect();
        Content::Text(named_for(names(&entries), id))
    }
}

/// `text`, a marker's, with its last line naming the project `id`.
fn named_for(mut text: Vec<u8>, id: Option<&str>) -> Vec<u8> {
    if let Some(id) = id {
        text.extend_from_slice(format!("{PROJECT}{id}\n").as_bytes());
    }
    text
}

/// the project id `text`, a marker's, names on its last line: none in a marker written before
/// markers named one.
fn project_of(text: &[u8]) -> Option<&str> {
    let line = std::str::from_utf8(text)
        .ok()?
        .strip_suffix('\n')?
        .rsplit('\n')
        .next()?;
    let id = line.strip_prefix(PROJECT)?;
    (!id.is_empty() && id.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(id)
}

/// whether `text`, a marker's, names the datasets' entries rather than hiding all of its folder.
fn is_named(text: &[u8]) -> bool {
    text.starts_with(NAMES.as_bytes())
}

/// the folders of `wanted` that `contents` gives no marker, as too full to name, each with how
/// many entries its datasets put at its top.
pub(super) fn unnamed(
    wanted: &BTreeSet<String>,
    contents: &BTreeMap<String, Content>,
) -> Vec<(String, usize)> {
    wanted
        .iter()
        .filter_map(|folder| match contents.get(folder) {
            Some(Content::Unnamed(entries)) => Some((folder.clone(), *entries)),
            _ => None,
        })
        .collect()
}

/// whether git keeps `folder`, an output's, tracking the person's files there: as git said this
/// run, or else as the state records it said before. a marker would hide their next file there
/// from git.
fn kept_in_git(manifest: &Manifest, survey: &Survey, folder: &str) -> bool {
    let kept = match survey.git_keeps.get(folder) {
        Some(kept) => *kept,
        None => survey.state.told.has(Once::Tracked, folder),
    };
    kept && manifest
        .datasets
        .values()
        .any(|entry| entry.at.as_deref() == Some(folder))
}

/// asks git, as a pin does, of each output folder of `wanted` that is to get its first marker, or
/// one again after it went, which neither git this run nor the state's record decides: one git
/// run for each, and none without a repository or git.
pub(super) fn ask_git(
    root: &Path,
    manifest: &Manifest,
    survey: &mut Survey,
    wanted: &BTreeSet<String>,
) {
    let outputs = output_folders(manifest);
    for folder in wanted {
        let output = outputs.contains(folder.as_str());
        let first = match survey.marks.get(folder) {
            Some(Mark::Gone) => true,
            Some(Mark::Made(_) | Mark::Taken) => false,
            None => bare(survey, folder),
        };
        if output
            && first
            && !survey.git_keeps.contains_key(folder)
            && !survey.state.told.has(Once::Tracked, folder)
        {
            let kept = crate::project::git::keeps(root, folder);
            survey.git_keeps.insert(folder.clone(), kept);
        }
    }
}

/// the folder of each output of `manifest`, its `at` as data.toml gives it.
fn output_folders(manifest: &Manifest) -> HashSet<&str> {
    manifest
        .datasets
        .values()
        .filter_map(|entry| entry.at.as_deref())
        .collect()
}

/// whether nothing stands where the marker of `folder` goes, as the listing saw it.
fn bare(survey: &Survey, folder: &str) -> bool {
    let path = disk::marker(folder);
    !survey.disk.contains_key(&path) && !survey.entries.contains_key(&path)
}

/// every dataset's folder in [`disk::folder_order`], which puts the folders inside one right after
/// it, so whether a folder holds another dataset's folder is one search.
struct DatasetFolders<'m> {
    data_dir: &'m str,
    sorted: Vec<String>,
}

impl<'m> DatasetFolders<'m> {
    fn of(manifest: &'m Manifest) -> Self {
        let mut sorted: Vec<String> = manifest
            .datasets
            .keys()
            .map(|name| plan::folder(manifest, name))
            .collect();
        sorted.sort_unstable_by(|left, right| disk::folder_order(left, right));
        DatasetFolders {
            data_dir: &manifest.data_dir,
            sorted,
        }
    }

    /// whether the person shares `folder`, a dataset's, with its datasets: the data folder itself,
    /// or one holding another dataset's folder, where `*` would hide the person's files too.
    fn shared(&self, folder: &str) -> bool {
        if folder == self.data_dir {
            return true;
        }
        let after = self
            .sorted
            .partition_point(|other| disk::folder_order(other, folder).is_le());
        self.sorted
            .get(after)
            .is_some_and(|other| disk::is_inside(other, folder))
    }
}

/// a marker naming `entries`, each a name at the top of its folder and whether it is a folder,
/// anchored there, after the marker itself.
fn names(entries: &BTreeSet<(&str, bool)>) -> Vec<u8> {
    let mut text = String::from(NAMES);
    text.push_str("/.gitignore\n");
    for (name, folder) in entries {
        text.push('/');
        text.push_str(&gitignore_escaped(name));
        if *folder {
            text.push('/');
        }
        text.push('\n');
    }
    text.into_bytes()
}

/// records that the marker of `folder` holds `text`.
fn note(state: &mut State, folder: &str, text: &[u8]) {
    state
        .markers
        .insert(folder.to_owned(), digest::sha256(text).hex());
}

/// forgets the marker of `folder`, which is the person's now, or gone.
fn forget(state: &mut State, folder: &str) -> bool {
    state.markers.remove(folder).is_some()
}

/// the dataset folders of the targets `chosen` picks that a marker can keep out of git: none
/// whose marker's path is a target's, a .gitignore the dataset places itself.
fn folders_of(
    manifest: &Manifest,
    targets: &[Target],
    chosen: impl Fn(usize) -> bool,
) -> BTreeSet<String> {
    let mut datasets = BTreeSet::new();
    let mut ignores = HashSet::new();
    for (index, target) in targets.iter().enumerate() {
        if target.path.ends_with("/.gitignore") {
            ignores.insert(target.path.as_str());
        }
        if chosen(index) {
            datasets.insert(target.dataset);
        }
    }
    datasets
        .into_iter()
        .map(|dataset| plan::folder(manifest, dataset))
        .filter(|folder| !ignores.contains(disk::marker(folder).as_str()))
        .collect()
}

/// the dataset folders of the run's datasets, as `actions` select them, whose markers it makes,
/// and those of the outputs it leaves out as made `elsewhere`, which a pipeline run here writes
/// into, as a placed output's folder is made.
pub(super) fn wanted(
    manifest: &Manifest,
    targets: &[Target],
    actions: &[Action],
    elsewhere: &[Elsewhere],
) -> BTreeSet<String> {
    let waiting: HashSet<&str> = elsewhere.iter().map(|left| left.name.as_str()).collect();
    folders_of(manifest, targets, |index| {
        !matches!(actions[index], Action::Unselected) || waiting.contains(targets[index].dataset)
    })
}

/// the dataset folders of every dataset `targets` places, of those whose files are not known yet,
/// as `unsure` names them, and of every output, whose markers stay: a dropped output's folder
/// still holds the files data.lock pins.
fn needed(manifest: &Manifest, targets: &[Target], unsure: Unsure<'_>) -> BTreeSet<String> {
    let (unknown, waiting) = unsure;
    let mut needed = folders_of(manifest, targets, |_| true);
    let unknown = unknown.iter().map(|(dataset, _)| *dataset);
    let outputs = manifest
        .datasets
        .iter()
        .filter(|(_, entry)| entry.is_output())
        .map(|(name, _)| name.as_str());
    needed.extend(
        unknown
            .chain(waiting.iter().copied())
            .chain(outputs)
            .map(|dataset| plan::folder(manifest, dataset)),
    );
    needed
}

/// the folders of `kept` and of the datasets `manifest` leaves unplaced, as dropped here, that
/// hold a file of the person's, whose markers stay so git goes on ignoring what it ignored.
fn kept_for_files(root: &Path, manifest: &Manifest, kept: &[String]) -> BTreeSet<String> {
    let dropped = manifest
        .datasets
        .iter()
        .filter(|(_, entry)| !entry.place)
        .map(|(name, _)| plan::folder(manifest, name));
    kept.iter()
        .cloned()
        .chain(dropped)
        .filter(|folder| holds_files(&native(root, folder), true))
        .collect()
}

/// whether `folder` holds a file or a link, at any depth, besides its marker at the `top`.
fn holds_files(folder: &Path, top: bool) -> bool {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    entries.flatten().any(|entry| match entry.file_type() {
        Ok(kind) if kind.is_dir() => holds_files(&entry.path(), false),
        _ => !(top && entry.file_name() == ".gitignore"),
    })
}

/// whether the state records a file fetchloom placed in `folder` or below it.
fn holds_placed(state: &State, folder: &str) -> bool {
    let below = format!("{folder}/");
    state
        .files
        .range(below.clone()..)
        .next()
        .is_some_and(|(path, _)| path.starts_with(&below))
}

/// forgets the marker of each folder the state records that meets three conditions. no dataset of
/// `targets` or `unsure` places files in it, it holds no file fetchloom placed, and it is none of
/// `kept` or a dropped dataset's folder that still holds a file. this is the case after a
/// dataset's removal or move. it deletes the marker while it holds what fetchloom wrote, with the
/// folders it leaves empty. a marker a person changed stays theirs, and so does one outside the
/// folders the run lists, where a sync deletes nothing. it says whether the state changed.
pub(super) fn retire(
    root: &Path,
    manifest: &Manifest,
    placer: &mut Placer,
    survey: &mut Survey,
    (targets, unsure): (&[Target], Unsure<'_>),
    kept: &[String],
) -> bool {
    let mut needed = needed(manifest, targets, unsure);
    // a folder an output's move left keeps its marker while it holds a file, and is no longer
    // left once it empties or a dataset of data.toml lives there again
    survey.state.left.retain(|folder| {
        !needed.contains(folder)
            && survey.state.markers.contains_key(folder)
            && holds_files(&native(root, folder), true)
    });
    needed.extend(kept_for_files(root, manifest, kept));
    needed.extend(survey.state.left.iter().cloned());
    let going: Vec<String> = survey
        .state
        .markers
        .keys()
        .filter(|folder| !needed.contains(*folder) && !holds_placed(&survey.state, folder))
        .cloned()
        .collect();
    for folder in &going {
        let wrote = survey.state.markers.remove(folder);
        if let (Some(wrote), Some(Mark::Made(_))) = (wrote, survey.marks.remove(folder)) {
            delete(root, placer, folder, &wrote);
        }
    }
    !going.is_empty()
}

/// forgets the marker of each of `folders`, outputs' folders a removal took out of data.toml that
/// lie outside every folder the run lists, once none holds a file fetchloom placed, and deletes it
/// as [`retire`] does, through a placer rooted at the folder, which no link leads to and which is
/// apart from the cache. says whether the state changed.
pub(super) fn retire_removed(project: &Project, state: &mut State, folders: &[String]) -> bool {
    let mut changed = false;
    for folder in folders {
        if holds_placed(state, folder) {
            continue;
        }
        let Some(wrote) = state.markers.remove(folder) else {
            continue;
        };
        changed = true;
        let apart = crate::cli::cache_folder()
            .is_none_or(|cache| project.refuse_cache_overlap(folder, &cache, true).is_ok());
        if apart && project.refuse_linked_data_dir(folder).is_ok() {
            let mut placer = Placer::new(&native(&project.root, folder));
            delete(&project.root, &mut placer, folder, &wrote);
        }
    }
    changed
}

/// whether the marker of `folder` is a plain file holding what fetchloom wrote, `wrote` its
/// SHA-256, in the form fetchloom writes, so a record that came with a copied state takes no
/// other .gitignore.
fn holds(root: &Path, placer: &Placer, folder: &str, wrote: &str) -> bool {
    held(root, placer, folder)
        .is_some_and(|held| in_marker_form(&held) && digest::sha256(&held).hex() == wrote)
}

/// what the marker of `folder` holds, read no further than a marker goes, none when it cannot be
/// read as a plain file.
fn held(root: &Path, placer: &Placer, folder: &str) -> Option<Vec<u8>> {
    let file = native(root, &disk::marker(folder));
    let mut held = Vec::new();
    let opened = placer.open_read(&file).ok()?;
    opened.take(READ_MOST + 1).read_to_end(&mut held).ok()?;
    Some(held)
}

/// whether `text`, a .gitignore's, is in the form fetchloom writes a marker in: `*`, or the
/// datasets' entries under its first line, either with the line naming its project or, as
/// written before markers named one, without, no longer than a marker is read.
fn in_marker_form(text: &[u8]) -> bool {
    // `*` alone, or with the one line naming its project after it
    let star = text.strip_prefix(TEXT).is_some_and(|rest| {
        rest.is_empty()
            || project_of(rest).is_some()
                && rest.iter().position(|byte| *byte == b'\n') == Some(rest.len() - 1)
    });
    text.len() as u64 <= READ_MOST && (star || is_named(text))
}

/// whether `file`, a .gitignore, holds a marker in the form fetchloom writes, whatever the state
/// records of it, as one a folder took along when it was renamed: fetchloom's own, so never part
/// of an output, nor a change to one. a link is not followed.
pub(crate) fn is_marker_form(file: &Path) -> bool {
    marker_of(file).is_some()
}

/// whose a marker in the form fetchloom writes is, by the project id its last line names.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Whose {
    /// the project of this id.
    Project(String),
    /// none named, as in a marker written before markers named one.
    Unnamed,
}

impl Whose {
    /// whether the marker names the project of `id`.
    pub(crate) fn names(&self, id: &str) -> bool {
        matches!(self, Whose::Project(named) if named == id)
    }
}

/// whose marker `file`, a .gitignore, is, never following a link: none when it holds no marker in
/// the form fetchloom writes.
pub(crate) fn marker_of(file: &Path) -> Option<Whose> {
    let held = read_marker(file)?;
    in_marker_form(&held)
        .then(|| project_of(&held).map_or(Whose::Unnamed, |id| Whose::Project(id.to_owned())))
}

/// what the .gitignore at `file` holds, read no further than a marker goes, never through a link.
fn read_marker(file: &Path) -> Option<Vec<u8>> {
    let mut held = Vec::new();
    let opened = crate::volume::read_unfollowed(file).ok()?;
    opened.take(READ_MOST + 1).read_to_end(&mut held).ok()?;
    Some(held)
}

/// deletes the marker of `folder` while it holds what fetchloom wrote, `wrote` its SHA-256, and
/// the folders it leaves empty.
fn delete(root: &Path, placer: &mut Placer, folder: &str, wrote: &str) {
    if !holds(root, placer, folder, wrote) {
        return;
    }
    let file = native(root, &disk::marker(folder));
    if let Err(err) = placer.remove(&file, true, None) {
        tracing::debug!(%folder, %err, "could not delete the .gitignore fetchloom made");
    }
}

/// what a run does about the markers of `wanted`, and of every folder `contents` decides on. it
/// writes the marker of the folders of `wanted` with nothing at the marker's path or whose
/// recorded marker is gone, and of those whose marker of fetchloom's should hold another text now,
/// as after a dataset there came or went, or should hold none. it also forgets the records of
/// `wanted` whose path a link, a folder or a special file took, or whose folder gets no marker
/// now.
pub(super) fn planned(
    survey: &Survey,
    wanted: &BTreeSet<String>,
    contents: &BTreeMap<String, Content>,
) -> Planned {
    let mut planned = Planned::default();
    for folder in contents.keys() {
        let text = text_of(contents, folder);
        let wrote = survey.state.markers.get(folder);
        if let Some(Mark::Made(_)) = survey.marks.get(folder)
            && text.is_none_or(|text| wrote != Some(&digest::sha256(text).hex()))
        {
            planned.write.push((folder.clone(), true));
        }
    }
    for folder in wanted {
        let none = text_of(contents, folder).is_none();
        match survey.marks.get(folder) {
            Some(Mark::Made(_)) => {}
            Some(Mark::Gone) if none => planned.forget.push(folder.clone()),
            Some(Mark::Gone) => planned.write.push((folder.clone(), false)),
            Some(Mark::Taken) => planned.forget.push(folder.clone()),
            None if none => {}
            // this project's own whose record a run forgot, recorded again while it holds the text
            None if survey.unrecorded_marker(folder) => planned.write.push((folder.clone(), true)),
            None => {
                if bare(survey, folder) {
                    planned.write.push((folder.clone(), false));
                }
            }
        }
    }
    planned
}

/// what a run does about the markers of the folders it places files in: the folders whose
/// marker it writes, each with whether fetchloom's own stands there to rewrite, or to delete when
/// the folder gets none now, and the records it forgets.
#[derive(Debug, Default)]
pub(super) struct Planned {
    pub(super) write: Vec<(String, bool)>,
    pub(super) forget: Vec<String>,
}

/// plans the markers of `wanted` and of the folders `contents` gives texts for. it records each new
/// marker with its text before the marker is made, so the state written ahead of placing names it
/// before it exists, and it forgets the records that something else took. it returns the plan and
/// whether the state changed.
pub(super) fn to_write(
    survey: &mut Survey,
    wanted: &BTreeSet<String>,
    contents: &BTreeMap<String, Content>,
) -> (Planned, bool) {
    let planned = planned(survey, wanted, contents);
    let root = survey.root().to_path_buf();
    let state = &mut survey.state;
    let mut changed = false;
    for folder in &planned.forget {
        changed |= forget(state, folder);
    }
    // a lost marker taken as this project's is noted as found, so it is written again naming it
    for (folder, _) in planned.write.iter().filter(|(_, there)| *there) {
        if !state.markers.contains_key(folder)
            && let Some(held) = read_marker(&native(&root, &disk::marker(folder)))
        {
            note(state, folder, &held);
            changed = true;
        }
    }
    for (folder, _) in planned.write.iter().filter(|(_, there)| !there) {
        if let Some(text) = text_of(contents, folder) {
            note(state, folder, text);
            changed = true;
        }
    }
    (planned, changed)
}

/// the folders of a plan a run would make a marker in, each with whether its marker names the
/// datasets' entries.
pub(super) fn would_make(
    planned: &Planned,
    contents: &BTreeMap<String, Content>,
) -> Vec<(String, bool)> {
    planned
        .write
        .iter()
        .filter(|(_, there)| !there)
        .filter_map(|(folder, _)| Some((folder.clone(), is_named(text_of(contents, folder)?))))
        .collect()
}

/// those of `made`, folders whose marker a run made or changed, whose line no run said to a
/// person in git yet in that kind, as `state` records. each comes with whether its marker names
/// the datasets' entries. so a folder a pipeline writes again is told of once.
pub(super) fn untold(state: &State, made: &[(String, bool)]) -> Vec<(String, bool)> {
    made.iter()
        .filter(|(folder, named)| !state.told.has(said_as(*named), folder))
        .cloned()
        .collect()
}

/// records that a person in git heard the lines of `said`, each a folder with whether its marker
/// names the datasets' entries, and forgets the other kind's there, so a change back is told
/// again. says whether the record changed.
pub(super) fn note_said(told: &mut Told, said: &[(String, bool)]) -> bool {
    let mut changed = false;
    for (folder, named) in said {
        changed |= told.note(said_as(*named), folder);
        changed |= told.retain(said_as(!named), |other| other != folder);
    }
    changed
}

/// forgets the lines said of folders no dataset of `manifest` has now, so a dataset that lands
/// there later is told of its marker again. says whether the record changed.
pub(super) fn forget_left(told: &mut Told, manifest: &Manifest) -> bool {
    let folders: HashSet<String> = manifest
        .datasets
        .keys()
        .map(|name| plan::folder(manifest, name))
        .collect();
    let mut changed = false;
    for said in [Once::Hidden, Once::Named] {
        changed |= told.retain(said, |folder| folders.contains(folder));
    }
    changed
}

/// the kind a marker's line is said once as.
fn said_as(named: bool) -> Once {
    if named { Once::Named } else { Once::Hidden }
}

/// the text `contents` gives the marker of `folder`, none when it gets no marker.
fn text_of<'c>(contents: &'c BTreeMap<String, Content>, folder: &str) -> Option<&'c [u8]> {
    match contents.get(folder)? {
        Content::Text(text) => Some(text),
        Content::Unnamed(_) | Content::Tracked => None,
    }
}

/// writes the marker of each folder `planned` names, with the text `contents` gives it. a new
/// marker, which the state records already, is never written over anything. fetchloom's own
/// marker is rewritten while it holds what the state records, or the new text already, as a run
/// cut short after writing it leaves it. one the person changed is theirs, and its record goes,
/// as does that of a new one that cannot be made, so a later run tries again. fetchloom's own in a
/// folder that gets none now is deleted. it returns whether the state changed, and the folders a
/// person hears of, each with whether its marker names the datasets' entries. those are the
/// folders made, and those whose marker went from `*` to naming them or back.
pub(super) fn write(
    root: &Path,
    placer: &mut Placer,
    state: &mut State,
    planned: &[(String, bool)],
    contents: &BTreeMap<String, Content>,
) -> (bool, Vec<(String, bool)>) {
    // on linux new markers are written first and flushed together, each before its name
    let together = cfg!(target_os = "linux");
    let mut changed = false;
    let mut told = Vec::new();
    let mut begun = Vec::new();
    for (folder, there) in planned {
        let before = state.markers.get(folder).cloned();
        let Some(text) = text_of(contents, folder) else {
            if let Some(wrote) = &before {
                delete(root, placer, folder, wrote);
            }
            changed |= forget(state, folder);
            continue;
        };
        // a rewrite checks the marker is still fetchloom's just before its own flush and name, so
        // a person's edit meanwhile stays: the new markers waiting are named first
        if *there && !begun.is_empty() {
            changed |= name_flushed(placer, state, std::mem::take(&mut begun), &mut told);
        }
        let named = is_named(text);
        let was_named = *there && held(root, placer, folder).is_some_and(|held| is_named(&held));
        let mut step = begin(root, placer, state, folder, text, *there);
        let marker = Marker {
            folder,
            there: *there,
            text,
            named,
            was_named,
            before,
        };
        if together && !*there {
            begun.push((marker, step));
            if begun.len() == TOGETHER {
                changed |= name_flushed(placer, state, std::mem::take(&mut begun), &mut told);
            }
            continue;
        }
        if let Ok(Begun::Unflushed(written)) = &step
            && let Err(err) = placer.flush_new(&written.file)
        {
            step = Err(written.unwritten(placer, err));
        }
        let put = finish(placer, step);
        changed |= marker.settle(state, put, &mut told);
    }
    if !begun.is_empty() {
        changed |= name_flushed(placer, state, begun, &mut told);
    }
    (changed, told)
}

/// the most new markers [`write()`] holds open at once on linux, written and waiting for their
/// flush. a rewrite of fetchloom's own never waits among them.
const TOGETHER: usize = 64;

/// flushes the new markers `begun` wrote at once, then names each flushed one in order and settles
/// it as [`write()`] does. says whether the state's record of any changed.
fn name_flushed(
    placer: &Placer,
    state: &mut State,
    begun: Vec<(Marker<'_>, io::Result<Begun>)>,
    told: &mut Vec<(String, bool)>,
) -> bool {
    // each new marker's bytes are on disk before it takes its name, as when they flush one by one
    let files: Vec<Option<&std::fs::File>> = begun
        .iter()
        .map(|(_, step)| match step {
            Ok(Begun::Unflushed(written)) => Some(&written.file),
            _ => None,
        })
        .collect();
    let flushed = place::run_flushing(&files, placer.threads(), |file| {
        file.map_or(Ok(()), |file| placer.flush_new(file))
    });
    let mut changed = false;
    for ((marker, step), flushed) in begun.into_iter().zip(flushed) {
        let step = match (step, flushed) {
            (Ok(Begun::Unflushed(written)), Err(err)) => Err(written.unwritten(placer, err)),
            (step, _) => step,
        };
        let put = finish(placer, step);
        changed |= marker.settle(state, put, told);
    }
    changed
}

/// a marker [`write()`] is to write, with what it knew of it before.
struct Marker<'p> {
    folder: &'p String,
    there: bool,
    text: &'p [u8],
    named: bool,
    was_named: bool,
    before: Option<String>,
}

impl Marker<'_> {
    /// records in `state` what writing the marker did, and in `told` whether a person hears of it.
    /// says whether the state's record of it changed.
    fn settle(
        self,
        state: &mut State,
        put: io::Result<Put>,
        told: &mut Vec<(String, bool)>,
    ) -> bool {
        let folder = self.folder;
        match put {
            Ok(Put::Written) => {
                if !self.there || self.named != self.was_named {
                    told.push((folder.clone(), self.named));
                }
                note(state, folder, self.text);
            }
            Ok(Put::Held) => note(state, folder, self.text),
            Ok(Put::Theirs) => {
                forget(state, folder);
            }
            Err(err) => {
                tracing::debug!(%folder, %err, "could not write the folder's .gitignore");
                // a marker that could not be rewritten stays fetchloom's, as it was
                if !self.there {
                    forget(state, folder);
                }
            }
        }
        state.markers.get(folder) != self.before.as_ref()
    }
}

/// what [`finish`] found at a marker's path.
enum Put {
    /// the new text took the marker's name.
    Written,
    /// fetchloom's marker held the new text already.
    Held,
    /// the person's file stands there, or changed fetchloom's.
    Theirs,
}

/// how far [`begin`] took a marker: no further, or to its new text written under a hidden name.
enum Begun {
    Done(Put),
    Unflushed(Written),
}

/// a marker's new text written under a hidden name beside it, not flushed yet.
struct Written {
    hidden: std::path::PathBuf,
    file: std::fs::File,
    marker: std::path::PathBuf,
    there: bool,
}

impl Written {
    /// deletes the hidden file, which never takes the marker's name, and gives back `err`.
    fn unwritten(&self, placer: &Placer, err: io::Error) -> io::Error {
        if let Err(err) = placer.delete_file(&self.hidden) {
            tracing::debug!(%err, "could not delete an unfinished .gitignore");
        }
        err
    }
}

/// writes `text` under a hidden name beside the marker of `folder`, to be flushed before it takes
/// the marker's name. it writes over nothing when fetchloom's own does not stand `there`, so a
/// file someone made meanwhile stays. otherwise it writes over fetchloom's own while it holds what
/// the state records.
fn begin(
    root: &Path,
    placer: &mut Placer,
    state: &State,
    folder: &str,
    text: &[u8],
    there: bool,
) -> io::Result<Begun> {
    let marker = native(root, &disk::marker(folder));
    if there {
        if holds(root, placer, folder, &digest::sha256(text).hex()) {
            return Ok(Begun::Done(Put::Held));
        }
        let ours = state
            .markers
            .get(folder)
            .is_some_and(|wrote| holds(root, placer, folder, wrote));
        if !ours {
            return Ok(Begun::Done(Put::Theirs));
        }
    } else {
        placer.check_folders(&marker, true)?;
    }
    let (hidden, file) = written_beside(placer, &marker, text)?;
    Ok(Begun::Unflushed(Written {
        hidden,
        file,
        marker,
        there,
    }))
}

/// gives a marker [`begin`] wrote, flushed since, its name.
fn finish(placer: &Placer, begun: io::Result<Begun>) -> io::Result<Put> {
    let written = match begun? {
        Begun::Done(put) => return Ok(put),
        Begun::Unflushed(written) => written,
    };
    let Written {
        hidden,
        file,
        marker,
        there,
    } = written;
    drop(file);
    let named = if there {
        placer.rename_file(&hidden, &marker)
    } else {
        placer.move_aside_to(&hidden, &marker)
    };
    if named.is_err()
        && let Err(err) = placer.delete_file(&hidden)
    {
        tracing::debug!(%err, "could not delete an unnamed .gitignore");
    }
    named.map(|()| Put::Written)
}

/// `text` written in a new file under a hidden name beside `marker`, readable as the person's own
/// files are, so git under another account reads it too; the file is flushed by its caller.
fn written_beside(
    placer: &Placer,
    marker: &Path,
    text: &[u8],
) -> io::Result<(std::path::PathBuf, std::fs::File)> {
    let hidden = marker.with_file_name(place::copy_temporary_name());
    let filled = placer.create_shared_file(&hidden).and_then(|mut file| {
        file.write_all(text)?;
        Ok(file)
    });
    match filled {
        Ok(file) => Ok((hidden, file)),
        Err(err) => {
            if let Err(err) = placer.delete_file(&hidden) {
                tracing::debug!(%err, "could not delete an unfinished .gitignore");
            }
            Err(err)
        }
    }
}

/// takes back the markers of `made` that a rolled back add leaves in folders holding no file
/// fetchloom placed. says whether the state changed.
pub(super) fn take_back(
    root: &Path,
    placer: &mut Placer,
    state: &mut State,
    made: &[(String, bool)],
) -> bool {
    let mut changed = false;
    for (folder, _) in made {
        if !holds_placed(state, folder)
            && let Some(wrote) = state.markers.remove(folder)
        {
            delete(root, placer, folder, &wrote);
            changed = true;
        }
    }
    changed
}

/// whether every dataset folder of `scope` holding files fetchloom placed is settled. it has its
/// marker, or an entry of someone else's stands where the marker would go, or it gets none because
/// it is too full to name or git keeps it. no record may wait to be forgotten. this is how a run
/// that changes nothing leaves the markers.
pub(crate) fn settled(manifest: &Manifest, survey: &Survey, scope: &Scope) -> bool {
    let state = &survey.state;
    let folders = std::cell::OnceCell::new();
    let placed: BTreeSet<String> = manifest
        .datasets
        .iter()
        .filter(|(_, entry)| entry.place || entry.is_output())
        .map(|(name, _)| plan::folder(manifest, name))
        .collect();
    let marked = manifest
        .datasets
        .iter()
        .filter(|(name, entry)| entry.place && scope.includes(name))
        .map(|(name, _)| plan::folder(manifest, name))
        .filter(|folder| holds_placed(state, folder))
        .all(|folder| match survey.marks.get(&folder) {
            Some(Mark::Made(_)) => true,
            Some(Mark::Gone | Mark::Taken) => false,
            None => {
                let path = disk::marker(&folder);
                // this project's own marker that no record names takes a run to record it again
                (survey.disk.contains_key(&path) && !survey.unrecorded_marker(&folder))
                    || survey.entries.contains_key(&path)
                    || too_full(
                        manifest,
                        state,
                        &folder,
                        folders.get_or_init(|| DatasetFolders::of(manifest)),
                    )
                    || kept_in_git(manifest, survey, &folder)
            }
        });
    let left: Vec<String> = state.left.iter().cloned().collect();
    let kept = kept_for_files(survey.root(), manifest, &left);
    marked
        && survey.marks.keys().all(|folder| {
            placed.contains(folder) || holds_placed(state, folder) || kept.contains(folder)
        })
}

/// whether the files `state` records in `folder`, one the person shares, put more entries at its
/// top than a marker names, as [`contents`] counts them, so it gets none.
fn too_full(manifest: &Manifest, state: &State, folder: &str, folders: &DatasetFolders) -> bool {
    if !folders.shared(folder) {
        return false;
    }
    let below = format!("{folder}/");
    let mut here: HashMap<&str, bool> = HashMap::new();
    let mut entries = HashSet::new();
    for (path, placed) in state
        .files
        .range(below.clone()..)
        .take_while(|(path, _)| path.starts_with(&below))
    {
        let theirs = *here
            .entry(placed.dataset.as_str())
            .or_insert_with(|| plan::folder(manifest, &placed.dataset) == folder);
        let inside = &path[below.len()..];
        if theirs
            && entries.insert(inside.split('/').next().unwrap_or(inside))
            && entries.len() > MOST_NAMED
        {
            return true;
        }
    }
    false
}

/// the dataset folders whose own .gitignore, at the top, `actions` place, so no marker keeps
/// them out of git, and that no line of the .gitignore of the project at `root` hides.
pub(super) fn unmarkable(
    root: &Path,
    manifest: &Manifest,
    targets: &[Target],
    actions: &[Action],
) -> BTreeSet<String> {
    targets
        .iter()
        .zip(actions)
        .filter(|(_, action)| {
            matches!(
                action,
                Action::Place
                    | Action::Replace(_)
                    | Action::Freed(_)
                    | Action::Unblock(_)
                    | Action::Overwrite(_)
            )
        })
        .map(|(target, _)| (target, plan::folder(manifest, target.dataset)))
        .filter(|(target, folder)| target.path == disk::marker(folder))
        .map(|(_, folder)| folder)
        .filter(|folder| hiding_line(root, folder, false).is_none())
        .collect()
}

/// a line of the project's .gitignore at `root` that hides `folder` from git whole: the folder,
/// one holding it, or all that one holds, as `/data/`, `data` or `/data/*`. its number from 1 and
/// its text. none when the file cannot be read, holds no such line, or, with `deliberate`,
/// takes any path below the top of `folder` back with `!`, as a person who means it writes.
fn hiding_line(root: &Path, folder: &str, deliberate: bool) -> Option<(usize, String)> {
    let text = crate::project::read_gitignore(&root.join(".gitignore")).ok()?;
    let top = folder.split('/').next().unwrap_or(folder);
    let taken_back = |line: &str| {
        line.strip_prefix('!').is_some_and(|rule| {
            rule.trim_start_matches('/')
                .starts_with(&format!("{}/", gitignore_escaped(top)))
        })
    };
    if deliberate && text.lines().any(taken_back) {
        return None;
    }
    let mut rules = Vec::new();
    let mut at = Some(folder);
    while let Some(current) = at {
        let literal = gitignore_escaped(current);
        for form in [
            "/{}/", "{}/", "/{}", "{}", "/{}/*", "{}/*", "/{}/**", "{}/**",
        ] {
            rules.push(form.replace("{}", &literal));
        }
        at = current.rsplit_once('/').map(|(parent, _)| parent);
    }
    text.lines().enumerate().find_map(|(index, line)| {
        // git drops spaces that end a line, and a file saved on windows ends each with \r
        let rule = line.trim_end();
        rules
            .iter()
            .any(|form| form == rule)
            .then(|| (index + 1, rule.to_owned()))
    })
}

/// once markers keep dataset folders out of git, says once to a person at a terminal about a line
/// of the project's .gitignore that still hides the whole data folder, the person's own files
/// there too. fetchloom never edits that line. it is theirs to keep, or to take out for git to see
/// those files. it says whether the state changed.
pub(super) fn tell_hiding_line(
    output: &Output,
    root: &Path,
    data_dir: &str,
    state: &mut State,
) -> bool {
    // a choice for a person at a terminal: a script, or a fresh clone in CI, has none to make
    if !output.watched_story() || output.json() {
        return false;
    }
    let Some((number, rule)) = hiding_line(root, data_dir, true) else {
        return false;
    };
    if !state.told.note(Once::Rule, &rule) {
        return false;
    }
    output.warn_with(
        Warning::GitDataFolderIgnored,
        &format!(
            "line {number} of .gitignore, {rule}, keeps all of {data_dir}/ out of git, your own files there too"
        ),
        &format!(
            "each dataset's folder keeps itself out of git, so the line now only hides your own files in {data_dir}/: keep it if that is what you want, or take it out for git to see them. fetchloom never edits .gitignore"
        ),
    );
    true
}

/// says once of the .gitignore line that keeps the data folder link at `link`, its path in the
/// project, out of git, when no line of the project's .gitignore hides the link itself. git keeps
/// a link as a file, which a line ending in `/`, as cookiecutter's `/data/`, never hides, so a
/// commit takes it and each clone then refuses it. a notebook runs fetchloom with no terminal, so
/// it is said whatever the terminal. no line untracks a link git has already, and telling which
/// it is would take a run of git, so the hint names the command that does too. fetchloom never
/// edits .gitignore or git's index. it says whether the state changed.
pub(super) fn tell_link_line(output: &Output, root: &Path, link: &str, state: &mut State) -> bool {
    let rule = format!("/{}", gitignore_escaped(link));
    if link_hidden(root, link) || !state.told.note(Once::Link, &rule) {
        return false;
    }
    output.warn_with(
        Warning::GitDataLinkUnignored,
        &format!(
            "git sees {link}, the link fetchloom follows to the data folder, so a commit takes it and each clone of this project then refuses it"
        ),
        &format!(
            "add the line {rule} to the project's .gitignore: a line ending in /, as {rule}/, hides folders alone, never a link. if git tracks it already, `{}` takes it out of git and leaves it where it is. fetchloom never edits .gitignore",
            crate::suggested::git(
                root,
                &format!("rm --cached -- {}", crate::suggested::shell_word(link))
            )
        ),
    );
    true
}

/// whether a line of the project's .gitignore at `root` hides the link at `link` itself: its own
/// path, with or without a leading `/`, or a folder holding it, as [`hiding_line`] finds one.
fn link_hidden(root: &Path, link: &str) -> bool {
    let Ok(text) = crate::project::read_gitignore(&root.join(".gitignore")) else {
        return false;
    };
    let literal = gitignore_escaped(link);
    let own = [format!("/{literal}"), literal];
    text.lines()
        .any(|line| own.iter().any(|form| form == line.trim_end()))
        || link
            .rsplit_once('/')
            .is_some_and(|(folder, _)| hiding_line(root, folder, false).is_some())
}

/// warns of the dataset folders `placement` leaves with no marker of fetchloom's, whose files git
/// sees.
pub(super) fn warn_unmarked(output: &Output, manifest: &Manifest, placement: &Placement) {
    warn_unmarkable(output, &placement.unmarkable);
    warn_unnamed(output, manifest, &placement.unnamed);
}

/// warns of each of `folders`, as [`unnamed`] finds them, with how many entries its datasets put
/// there: git sees them, and hiding the whole folder is the person's choice, never fetchloom's.
fn warn_unnamed(output: &Output, manifest: &Manifest, folders: &[(String, usize)]) {
    for (folder, entries) in folders {
        let datasets: Vec<&str> = manifest
            .datasets
            .iter()
            .filter(|(name, entry)| entry.place && plan::folder(manifest, name) == *folder)
            .map(|(name, _)| name.as_str())
            .collect();
        let own = match datasets.as_slice() {
            [] => continue,
            _ if *folder != manifest.data_dir => {
                format!("keep the folders of other datasets out of {folder}")
            }
            [one] => format!("give {one} a folder of its own, as path = \"{one}\" in data.toml"),
            [first, ..] => format!(
                "give each a folder of its own, as path = \"{first}\" for {first} in data.toml"
            ),
        };
        output.warn_with(
            Warning::GitDatasetUnignored,
            &format!(
                "git sees the {} entries {} placed in {folder}/, more than a .gitignore names one by one, and `*` would hide your own files there too",
                crate::units::grouped(*entries as u64),
                crate::units::listed(&datasets, "and")
            ),
            &format!(
                "to keep them out of git, {own}, where fetchloom's .gitignore needs no list; or add the line /{}/ to the project's .gitignore, which hides your own files in {folder}/ too",
                gitignore_escaped(folder)
            ),
        );
    }
}

/// warns of each of `folders`, as [`unmarkable`] finds them: git sees the dataset's files.
fn warn_unmarkable(output: &Output, folders: &BTreeSet<String>) {
    for folder in folders {
        output.warn_with(
            Warning::GitDatasetUnignored,
            &format!(
                "{folder} holds a .gitignore of the dataset's own, so fetchloom cannot keep {folder} out of git"
            ),
            &format!(
                "to keep it out, add the line /{}/ to .gitignore",
                gitignore_escaped(folder)
            ),
        );
    }
}

/// the lines for the folders a run marked, `made`, each with whether its marker names the
/// datasets' entries: what git ignores now, and whether the person's own files there are hidden
/// too. outside a git repository, `in_git` false, details.
pub(super) fn tell_made(output: &Output, made: &[(String, bool)], in_git: bool, verb: &str) {
    for named in [false, true] {
        let folders: Vec<&str> = made
            .iter()
            .filter(|(_, kind)| *kind == named)
            .map(|(folder, _)| folder.as_str())
            .collect();
        let count = crate::units::grouped(folders.len() as u64);
        let line = match (folders.as_slice(), named) {
            ([], _) => continue,
            ([one], false) => format!(
                "{one} in git with {}, which also hides files you put there",
                disk::marker(one)
            ),
            (_, false) => format!(
                "{count} dataset folders in git, each with a .gitignore in it, which also hides files you put there"
            ),
            ([one], true) => format!(
                "the dataset files in {one} in git with {}, which names them, so files you put there stay in git",
                disk::marker(one)
            ),
            (_, true) => format!(
                "the dataset files in {count} folders in git, each with a .gitignore naming them, so files you put there stay in git"
            ),
        };
        if in_git {
            output.step(verb, &line);
        } else {
            output.detail(&format!("{verb} {line}"));
        }
        if folders.len() > 1 {
            for folder in folders {
                output.detail(&disk::marker(folder));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{
        DatasetFolders, MOST_NAMED, TEXT, ask_git, hiding_line, holds, in_marker_form, named_for,
        names, output_folders, project_of, settled,
    };
    use crate::cli::sync::Scope;
    use crate::cli::sync::disk::{self, Folders, Survey};
    use crate::digest;
    use crate::place::{Method, Placer};
    use crate::plan;
    use crate::project::Project;
    use crate::project::manifest::Manifest;
    use crate::project::state::{Look, Once, Placed, State};

    /// a folder the person shares is the data folder, or one holding another dataset's folder
    /// below it: not one beside it that only starts alike, as data/ab or data/a-b beside data/a,
    /// nor one that only a second dataset shares.
    #[test]
    fn a_folder_is_shared_as_the_data_folder_or_one_holding_another_folder() {
        let manifest = Manifest::parse(concat!(
            "[datasets.a]\nref = \"x\"\npath = \"a\"\n",
            "[datasets.inner]\nref = \"x\"\npath = \"a/inner\"\n",
            "[datasets.ab]\nref = \"x\"\npath = \"ab\"\n",
            "[datasets.dash]\nref = \"x\"\npath = \"a-b\"\n",
            "[datasets.x]\nref = \"x\"\npath = \"x\"\n",
            "[datasets.xy]\nref = \"x\"\npath = \"xy\"\n",
            "[datasets.one]\nref = \"x\"\npath = \"pair\"\n",
            "[datasets.two]\nref = \"x\"\npath = \"pair\"\n",
            "[datasets.run]\nref = \"local\"\nat = \"results/run\"\n",
            "[datasets.part]\nref = \"x\"\npath = \"part\"\n",
            "[datasets.output]\nref = \"local\"\nat = \"data/part/out\"\n",
        ))
        .unwrap();
        let folders = DatasetFolders::of(&manifest);
        for (folder, shared) in [
            ("data", true),
            ("data/a", true),
            ("data/a/inner", false),
            ("data/ab", false),
            ("data/a-b", false),
            ("data/x", false),
            ("data/xy", false),
            ("data/pair", false),
            ("results/run", false),
            ("data/part", true),
            ("data/part/out", false),
        ] {
            assert_eq!(folders.shared(folder), shared, "{folder}");
        }
        let alone = Manifest::parse("[datasets.top]\nref = \"x\"\npath = \".\"\n").unwrap();
        assert!(DatasetFolders::of(&alone).shared("data"));
        let nested = "[project]\ndata_dir = \"data/in\"\n[datasets.a]\nref = \"x\"\n";
        let nested = Manifest::parse(nested).unwrap();
        let folders = DatasetFolders::of(&nested);
        assert!(folders.shared("data/in"));
        assert!(!folders.shared("data/in/a"));
    }

    /// the answer as a walk of every dataset for each folder gave it, the oracle for the search.
    fn walked(manifest: &Manifest, folder: &str) -> bool {
        folder == manifest.data_dir
            || manifest.datasets.keys().any(|name| {
                let other = plan::folder(manifest, name);
                other != folder && disk::is_inside(&other, folder)
            })
    }

    /// 400 data.toml texts of generated dataset folders: nested, beside one another, sharing a
    /// start or a folder, at the data folder, and outputs in results/ and in the data folder.
    fn generated() -> Vec<String> {
        use std::fmt::Write as _;
        const PARTS: [&str; 8] = ["a", "ab", "a-b", "a.b", "b", "A", "a b", "a_b"];
        let mut seed: usize = 0x2545_f491;
        let mut next = |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % below
        };
        (0..400)
            .map(|_| {
                let data_dir = ["data", "data/a", "d"][next(3)];
                let mut text = format!("[project]\ndata_dir = \"{data_dir}\"\n");
                for at in 0..=next(12) {
                    let path = (0..=next(3))
                        .map(|_| PARTS[next(PARTS.len())])
                        .collect::<Vec<_>>()
                        .join("/");
                    let _ = match next(8) {
                        0 => write!(text, "[datasets.d{at}]\nref = \"x\"\npath = \".\"\n"),
                        1 => write!(
                            text,
                            "[datasets.d{at}]\nref = \"local\"\nat = \"results/{path}\"\n"
                        ),
                        2 => write!(
                            text,
                            "[datasets.d{at}]\nref = \"local\"\nat = \"{data_dir}/{path}\"\n"
                        ),
                        _ => write!(text, "[datasets.d{at}]\nref = \"x\"\npath = \"{path}\"\n"),
                    };
                }
                text
            })
            .collect()
    }

    /// the folders to ask of `manifest`: each dataset's, also with a `/` or a `-` added and in
    /// capitals, its parent, the data folder, results and the empty string.
    fn asked(manifest: &Manifest) -> Vec<String> {
        let mut asked = vec![
            String::new(),
            manifest.data_dir.clone(),
            "results".to_owned(),
        ];
        for name in manifest.datasets.keys() {
            let folder = plan::folder(manifest, name);
            let parent = folder.rsplit_once('/').map(|(parent, _)| parent.to_owned());
            asked.extend([
                format!("{folder}/"),
                format!("{folder}-"),
                folder.to_ascii_uppercase(),
                folder,
            ]);
            asked.extend(parent);
        }
        asked
    }

    /// on the generated tables of dataset folders, the search answers every folder as the walk
    /// of every dataset did.
    #[test]
    fn the_sorted_folders_answer_as_a_walk_of_every_dataset() {
        for text in generated() {
            let manifest = Manifest::parse(&text).unwrap();
            let folders = DatasetFolders::of(&manifest);
            for folder in asked(&manifest) {
                assert_eq!(
                    folders.shared(&folder),
                    walked(&manifest, &folder),
                    "{folder:?} in\n{text}"
                );
            }
        }
    }

    /// git is asked of an output's own folder only, the one its `at` names exactly: not a folder
    /// inside it or holding it, one in other capitals, or a dataset's folder that is no output's.
    #[test]
    fn git_is_asked_of_an_outputs_own_folder_only() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("data")).unwrap();
        let project = Project::at(dir.path().to_path_buf());
        let manifest = Manifest::parse(concat!(
            "[datasets.run]\nref = \"local\"\nat = \"results/run\"\n",
            "[datasets.inside]\nref = \"local\"\nat = \"data/part/out\"\n",
            "[datasets.part]\nref = \"x\"\npath = \"part\"\n",
            "[datasets.iris]\nref = \"x\"\n",
        ))
        .unwrap();
        let mut survey = Survey::read(
            &project,
            &Folders::of(&manifest),
            crate::threads::Threads::default(),
            &crate::stop::Stop::default(),
        )
        .unwrap();
        let wanted = [
            "results/run",
            "data/part/out",
            "results",
            "results/run/more",
            "results/runs",
            "Results/run",
            "data/part",
            "data/iris",
            "data",
        ]
        .map(String::from)
        .into();
        ask_git(&project.root, &manifest, &mut survey, &wanted);
        let asked: Vec<&str> = survey.git_keeps.keys().map(String::as_str).collect();
        assert_eq!(asked, ["data/part/out", "results/run"]);
    }

    /// on the generated tables, the set of outputs' folders answers every folder as the walk of
    /// every dataset for one whose `at` names it did.
    #[test]
    fn the_output_folders_answer_as_a_walk_of_every_dataset() {
        for text in generated() {
            let manifest = Manifest::parse(&text).unwrap();
            let outputs = output_folders(&manifest);
            for folder in asked(&manifest) {
                let walked = manifest
                    .datasets
                    .values()
                    .any(|entry| entry.at.as_deref() == Some(folder.as_str()));
                assert_eq!(
                    outputs.contains(folder.as_str()),
                    walked,
                    "{folder:?} in\n{text}"
                );
            }
        }
    }

    /// a folder the person shares, filled past what a marker names, settles with no marker of
    /// fetchloom's, so a sync with nothing to do stays quick; one at the limit needs its marker.
    #[test]
    fn a_shared_folder_too_full_to_name_settles_with_no_marker() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("data")).unwrap();
        let project = Project::at(dir.path().to_path_buf());
        let manifest = Manifest::parse("[datasets.many]\nref = \"x\"\npath = \".\"\n").unwrap();
        for (count, quiet) in [(MOST_NAMED, false), (MOST_NAMED + 1, true)] {
            let mut survey = Survey::read(
                &project,
                &Folders::data("data"),
                crate::threads::Threads::default(),
                &crate::stop::Stop::default(),
            )
            .unwrap();
            for at in 0..count {
                survey
                    .state
                    .files
                    .insert(format!("data/f{at:04}.csv"), placed("many"));
            }
            assert_eq!(settled(&manifest, &survey, &Scope::All), quiet, "{count}");
        }
    }

    /// a file fetchloom placed for `dataset`.
    fn placed(dataset: &str) -> Placed {
        Placed {
            dataset: dataset.to_owned(),
            sha256: digest::sha256(b"1\n"),
            method: Method::Copy,
            look: Look {
                size: 2,
                modified: 1,
            },
            writable: false,
            checked: 0,
            adopted: false,
            output: false,
            unlinkable: false,
            racy_intact: std::sync::OnceLock::new(),
        }
    }

    /// an output's folder git keeps settles with no marker, so a sync with nothing to do stays
    /// quick there, while the same folder needs its marker without the record, or as a dataset's
    /// that is no output.
    #[test]
    fn an_output_git_keeps_settles_with_no_marker() {
        let dir = tempfile::tempdir().unwrap();
        let project = Project::at(dir.path().to_path_buf());
        std::fs::create_dir_all(project.root.join("data/iris")).unwrap();
        let output = "[datasets.iris]\nref = \"local\"\nat = \"data/iris\"\n";
        let output = Manifest::parse(output).unwrap();
        let dataset = Manifest::parse("[datasets.iris]\nref = \"x\"\n").unwrap();
        let mut survey = Survey::read(
            &project,
            &Folders::of(&output),
            crate::threads::Threads::default(),
            &crate::stop::Stop::default(),
        )
        .unwrap();
        let file = "data/iris/iris.csv".to_owned();
        survey.state.files.insert(file, placed("iris"));
        assert!(!settled(&output, &survey, &Scope::All));
        survey.state.told.note(Once::Tracked, "data/iris");
        assert!(settled(&output, &survey, &Scope::All));
        assert!(!settled(&dataset, &survey, &Scope::All));
    }

    /// a marker names the project it is of on its last line, so `*` and the datasets' entries are
    /// fetchloom's form with that line or, as written before markers named one, without; a
    /// person's .gitignore that only starts like one, or names a project oddly, is not.
    #[test]
    fn a_marker_names_its_project_on_its_last_line() {
        let entries = names(&BTreeSet::from([("iris.csv", false)]));
        let star = named_for(TEXT.to_vec(), Some("0a1b"));
        let listed = named_for(entries.clone(), Some("0a1b"));
        for (text, form, project) in [
            (star.as_slice(), true, Some("0a1b")),
            (listed.as_slice(), true, Some("0a1b")),
            (TEXT, true, None),
            (entries.as_slice(), true, None),
            (b"*\n!notes.txt\n".as_slice(), false, None),
            (b"*\n# fetchloom project \n".as_slice(), false, None),
            (
                b"*\n# fetchloom project 0a1b\n# fetchloom project 0a1b\n".as_slice(),
                false,
                Some("0a1b"),
            ),
            (b"*\n# fetchloom project not-hex\n".as_slice(), false, None),
        ] {
            let shown = String::from_utf8_lossy(text);
            assert_eq!(in_marker_form(text), form, "{shown}");
            assert_eq!(project_of(text), project, "{shown}");
        }
    }

    /// a record names fetchloom's marker only while the file holds what the record says, in the
    /// form fetchloom writes, so a record that came with a copied state takes no other .gitignore.
    #[test]
    fn a_record_takes_only_a_gitignore_in_fetchlooms_form() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        std::fs::create_dir_all(data.join("iris")).unwrap();
        let placer = Placer::new(&data);
        let named = names(&BTreeSet::from([("iris.csv", false)]));
        for (text, ours) in [
            (TEXT, true),
            (named.as_slice(), true),
            (b"*.tmp\n".as_slice(), false),
        ] {
            std::fs::write(data.join("iris/.gitignore"), text).unwrap();
            let wrote = digest::sha256(text).hex();
            assert_eq!(
                holds(root.path(), &placer, "data/iris", &wrote),
                ours,
                "{}",
                String::from_utf8_lossy(text)
            );
        }
    }

    /// git, as a marker naming entries reads it, ignores each entry it names, whatever its name
    /// holds, and nothing the person keeps beside them. none of these names exists on windows.
    #[cfg(unix)]
    #[test]
    fn git_ignores_each_entry_a_marker_names_and_nothing_beside() {
        use std::process::Command;
        let root = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            Command::new("git")
                .args(args)
                .current_dir(root.path())
                .output()
                .ok()
                .filter(|output| output.status.success())
        };
        if git(&["init", "-q"]).is_none() {
            return;
        }
        let named = [
            ("[a]", false),
            ("x*", false),
            ("end ", false),
            ("two\nlines", false),
            ("#notes", false),
            ("!keep", false),
            ("sub?", true),
        ];
        let theirs = ["a", "xy", "end", "two", "notes", "keep", "subs/f", "x*y"];
        let entries: BTreeSet<(&str, bool)> = named.into_iter().collect();
        std::fs::write(root.path().join(".gitignore"), names(&entries)).unwrap();
        for (name, folder) in named {
            let file = if folder {
                std::fs::create_dir(root.path().join(name)).unwrap();
                root.path().join(name).join("f")
            } else {
                root.path().join(name)
            };
            std::fs::write(file, "dataset").unwrap();
        }
        for name in theirs {
            let file = root.path().join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "mine").unwrap();
        }
        let seen = git(&["ls-files", "--others", "--exclude-standard", "-z"]).unwrap();
        let mut seen: Vec<String> = String::from_utf8(seen.stdout)
            .unwrap()
            .split_terminator('\0')
            .map(str::to_owned)
            .collect();
        seen.sort();
        let mut expected: Vec<String> = theirs.iter().map(|name| (*name).to_owned()).collect();
        expected.sort();
        assert_eq!(seen, expected);
    }

    /// a dropped output's folder still holds the files data.lock pins, so its marker stays and
    /// leaves the project settled, as a run that changes nothing needs to take its quick way.
    #[test]
    fn a_dropped_outputs_marker_leaves_the_project_settled() {
        let dir = tempfile::tempdir().unwrap();
        let project = Project::at(dir.path().to_path_buf());
        std::fs::create_dir_all(project.root.join("results")).unwrap();
        std::fs::write(project.root.join("results/.gitignore"), TEXT).unwrap();
        let mut state = State::default();
        let wrote = digest::sha256(TEXT).hex();
        state.markers.insert("results".to_owned(), wrote);
        project.write_state(&state).unwrap();
        let text = "[datasets.results]\nref = \"local\"\nat = \"results\"\n";
        let mut manifest = Manifest::parse(text).unwrap();
        manifest.datasets.get_mut("results").unwrap().place = false;
        let survey = Survey::read(
            &project,
            &Folders::of(&manifest),
            crate::threads::Threads::default(),
            &crate::stop::Stop::default(),
        )
        .unwrap();
        assert!(survey.marks.contains_key("results"));
        assert!(settled(&manifest, &survey, &Scope::All));
    }

    /// a dropped dataset's marker stays while a person's file is in its folder, which leaves the
    /// project settled; with nothing else there, a run takes the marker.
    #[test]
    fn a_dropped_folder_settles_while_a_persons_file_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let project = Project::at(dir.path().to_path_buf());
        std::fs::create_dir_all(project.root.join("data/iris")).unwrap();
        std::fs::write(project.root.join("data/iris/.gitignore"), TEXT).unwrap();
        let mut state = State::default();
        let wrote = digest::sha256(TEXT).hex();
        state.markers.insert("data/iris".to_owned(), wrote);
        project.write_state(&state).unwrap();
        let text = "[datasets.iris]\nref = \"https://lab.example/iris.csv\"\n";
        let mut manifest = Manifest::parse(text).unwrap();
        manifest.datasets.get_mut("iris").unwrap().place = false;
        let settles = || {
            let survey = Survey::read(
                &project,
                &Folders::of(&manifest),
                crate::threads::Threads::default(),
                &crate::stop::Stop::default(),
            )
            .unwrap();
            settled(&manifest, &survey, &Scope::All)
        };
        assert!(!settles());
        std::fs::write(project.root.join("data/iris/notes.txt"), "mine\n").unwrap();
        assert!(settles());
    }

    /// a line hides a folder whole as git reads it: the folder or one holding it, with or without
    /// its slashes, or all they hold. spaces that end a line and windows' line ends count for
    /// nothing, spaces before it do, and a line of a folder inside it hides only part of it. a
    /// line taking a path below the folder's top back means the person wrote the rules on
    /// purpose, which `deliberate` respects.
    #[test]
    fn a_line_hides_a_folder_whole_as_git_reads_it() {
        let root = tempfile::tempdir().unwrap();
        let found = |text: &str, folder: &str, deliberate: bool| {
            std::fs::write(root.path().join(".gitignore"), text).unwrap();
            hiding_line(root.path(), folder, deliberate)
        };
        for line in [
            "/data/", "data/", "/data", "data", "/data/*", "data/*", "/data/**", "data/**",
        ] {
            let text = format!("# raw files\n*.tmp\n{line}  \r\n");
            assert_eq!(
                found(&text, "data", true),
                Some((3, line.to_owned())),
                "{line}"
            );
        }
        assert_eq!(
            found("/inputs/\n", "inputs/raw", true),
            Some((1, "/inputs/".to_owned()))
        );
        assert_eq!(
            found("/data\\[1\\]/\n", "data[1]", true),
            Some((1, "/data\\[1\\]/".to_owned()))
        );
        for text in [
            "/data/raw/\n",
            "  data/\n",
            "# /data/\n",
            "/database/\n",
            "",
        ] {
            assert_eq!(found(text, "data", true), None, "{text:?}");
        }
        let taken_back = "/data/*\n!/data/processed/\n";
        assert_eq!(found(taken_back, "data", true), None);
        assert_eq!(
            found(taken_back, "data/iris", false),
            Some((1, "/data/*".to_owned()))
        );
    }

    /// a rewrite of fetchloom's own marker is checked to be fetchloom's just before its own flush
    /// and name, after the new markers waiting are named: a person's edit of the second marker
    /// while the first one flushes stays theirs, and its record goes.
    #[test]
    fn a_marker_edited_while_another_flushes_stays_the_persons() {
        use std::collections::BTreeMap;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        use super::{Content, note, write};
        use crate::threads::Threads;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let folders = ["data/d0".to_owned(), "data/d1".to_owned()];
        let mut state = State::default();
        for folder in &folders {
            std::fs::create_dir_all(root.join(folder)).unwrap();
            std::fs::write(root.join(folder).join(".gitignore"), TEXT).unwrap();
            note(&mut state, folder, TEXT);
        }
        let edited = root.join(&folders[1]).join(".gitignore");
        let editing = edited.clone();
        let flushed = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&flushed);
        let mut placer = Placer::new(&root.join("data"))
            .with_threads(Threads::default().at_most(1))
            .observing_flushes(move |_| {
                if counted.fetch_add(1, Ordering::SeqCst) == 0 {
                    std::fs::write(&editing, b"mine\n").unwrap();
                }
            });
        let newer = named_for(TEXT.to_vec(), Some("0123abcd"));
        let planned: Vec<(String, bool)> = folders
            .iter()
            .map(|folder| (folder.clone(), true))
            .collect();
        let contents: BTreeMap<String, Content> = folders
            .iter()
            .map(|folder| (folder.clone(), Content::Text(newer.clone())))
            .collect();
        let (changed, told) = write(root, &mut placer, &mut state, &planned, &contents);
        assert!(changed);
        assert_eq!(told, Vec::<(String, bool)>::new());
        assert_eq!(
            std::fs::read(root.join(&folders[0]).join(".gitignore")).unwrap(),
            newer
        );
        assert_eq!(std::fs::read(&edited).unwrap(), b"mine\n");
        assert_eq!(flushed.load(Ordering::SeqCst), 1);
        assert_eq!(
            state.markers.get(&folders[0]),
            Some(&digest::sha256(&newer).hex())
        );
        assert!(!state.markers.contains_key(&folders[1]));
        for folder in &folders {
            let names: Vec<_> = std::fs::read_dir(root.join(folder))
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            assert_eq!(names, [".gitignore"], "{folder}");
        }
    }

    /// on linux the new markers of many folders flush on a few threads at once, each while it still
    /// has its hidden name and before any of the up to 64 written with it takes its own: a person's
    /// file where a marker would go is kept, a file in a folder's place refused, the rest named
    /// and recorded, and no hidden file left.
    #[cfg(target_os = "linux")]
    #[test]
    fn new_markers_flush_together_before_their_names() {
        use std::collections::BTreeMap;
        use std::os::fd::AsRawFd;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        use super::{Content, TOGETHER, write};

        for count in [1, 3, 20, 50, 65] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().to_path_buf();
            std::fs::create_dir(root.join("data")).unwrap();
            let folders: Vec<String> = (0..count).map(|at| format!("data/d{at:03}")).collect();
            let markers: Vec<std::path::PathBuf> = folders
                .iter()
                .map(|folder| root.join(folder).join(".gitignore"))
                .collect();
            let flushed = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&flushed);
            let named_then = Arc::new(std::sync::Mutex::new(Vec::new()));
            let seen = Arc::clone(&named_then);
            let watched = markers.clone();
            let mut placer = Placer::new(&root.join("data")).observing_flushes(move |file| {
                let at = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()));
                let at = at.unwrap();
                let name = at.file_name().unwrap().to_str().unwrap();
                assert!(crate::place::is_copy_temporary(name), "{at:?}");
                let named = watched
                    .iter()
                    .filter(|marker| std::fs::read(marker).is_ok_and(|held| held == TEXT))
                    .count();
                seen.lock().unwrap().push(named);
                counted.fetch_add(1, Ordering::SeqCst);
            });
            // the person's own .gitignore where the second marker goes, and a file where the
            // third folder goes: both stay as they are
            if count > 1 {
                std::fs::create_dir(root.join(&folders[1])).unwrap();
                std::fs::write(&markers[1], "build/\n").unwrap();
            }
            if count > 2 {
                std::fs::write(root.join(&folders[2]), "in the way\n").unwrap();
            }
            let planned: Vec<(String, bool)> = folders
                .iter()
                .map(|folder| (folder.clone(), false))
                .collect();
            let contents: BTreeMap<String, Content> = folders
                .iter()
                .map(|folder| (folder.clone(), Content::Text(TEXT.to_vec())))
                .collect();
            let mut state = State::default();
            let (changed, told) = write(&root, &mut placer, &mut state, &planned, &contents);
            assert!(changed);
            // the second marker is written and flushed, then refused its name
            let made = count - usize::from(count > 2);
            assert_eq!(flushed.load(Ordering::SeqCst), made, "{count}");
            // the markers of the first 64 folders all flush before any of them is named
            let first = count.min(TOGETHER) - usize::from(count > 2);
            let named_then = named_then.lock().unwrap();
            assert!(
                named_then[..first].iter().all(|named| *named == 0),
                "{count}: {named_then:?}"
            );
            let written: Vec<&String> = folders
                .iter()
                .enumerate()
                .filter(|(at, _)| *at != 1 && *at != 2)
                .map(|(_, folder)| folder)
                .collect();
            assert_eq!(
                told,
                written
                    .iter()
                    .map(|folder| ((*folder).clone(), false))
                    .collect::<Vec<_>>()
            );
            let recorded: BTreeMap<String, String> = written
                .iter()
                .map(|folder| ((*folder).clone(), digest::sha256(TEXT).hex()))
                .collect();
            assert_eq!(state.markers, recorded);
            for (at, folder) in folders.iter().enumerate() {
                let folder = root.join(folder);
                match at {
                    1 => assert_eq!(std::fs::read(&markers[1]).unwrap(), b"build/\n"),
                    2 => assert_eq!(std::fs::read(&folder).unwrap(), b"in the way\n"),
                    _ => assert_eq!(std::fs::read(&markers[at]).unwrap(), TEXT),
                }
                if folder.is_dir() {
                    let names: Vec<_> = std::fs::read_dir(&folder)
                        .unwrap()
                        .map(|entry| entry.unwrap().file_name())
                        .collect();
                    assert_eq!(names, [".gitignore"], "{}", folder.display());
                }
            }
        }
    }
}
