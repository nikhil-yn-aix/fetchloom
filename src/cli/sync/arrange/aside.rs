//! files `--force` moves out of the way while placing: their hidden names, and whether each is
//! deleted once its replacement is in place or moved back.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use super::held::{local, now_writable};
use super::{ChangedCopy, Placement, now};
use crate::cli::sync::disk::Survey;
use crate::digest::Sha256;
use crate::error::Error;
use crate::place::{self, Method, Placer};
use crate::plan::Target;
use crate::project::state::State;
use crate::project::{Project, native};

/// a file `--force` moved aside, deleted once its replacement is in place, else moved back.
#[derive(Debug)]
pub(super) struct SetAside {
    pub(super) path: String,
    /// the hidden name beside it that it was moved to.
    pub(super) aside: std::path::PathBuf,
    /// the files placed in its stead, by path and the bytes data.lock pins there: the one at its
    /// path, or those under it for a file where a folder belongs.
    pub(super) stead: Vec<(String, Sha256)>,
}

/// an index of [`Placement::set_aside`] by path, to the first set aside from each, as a search from
/// the start finds it, so a run that sets thousands aside needs no search for each.
#[derive(Default)]
pub(super) struct AsideAt {
    pub(super) by_path: HashMap<String, usize>,
    /// how many of the files set aside are indexed.
    pub(super) indexed: usize,
}

impl AsideAt {
    /// the first file set aside from `path`, indexing those set aside since the last call.
    pub(super) fn find(&mut self, set_aside: &[SetAside], path: &str) -> Option<usize> {
        for (at, set) in set_aside.iter().enumerate().skip(self.indexed) {
            self.by_path.entry(set.path.clone()).or_insert(at);
        }
        self.indexed = set_aside.len();
        self.by_path.get(path).copied()
    }
}

/// deletes each file `--force` moved aside once `in_place` says every file in its stead is in
/// place. otherwise it moves the file back, so a failed or stopped replacement leaves it. it
/// returns each file that cannot go back, as when a folder took its path, by its hidden name's
/// path in the project, with the path it had. a stop does not stop this.
pub(super) fn settle_aside(
    project: &Project,
    root: &Path,
    threads: crate::threads::Threads,
    placement: &Placement,
    in_place: impl Fn(&(String, Sha256)) -> bool,
) -> Vec<(String, String)> {
    let mut stays = Vec::new();
    if placement.set_aside.is_empty() {
        return stays;
    }
    let mut placer = Placer::new(root).with_threads(threads);
    for set in &placement.set_aside {
        let back = !set.stead.iter().all(&in_place);
        let done = if back {
            placer.move_back(&set.aside, &native(&project.root, &set.path))
        } else {
            remove_set_aside(&mut placer, &set.aside)
        };
        if let Err(err) = done {
            tracing::debug!(path = %set.path, %err, "a file --force moved aside stays where it was moved");
            let name = set.aside.file_name().unwrap_or_default().to_string_lossy();
            if back {
                let hidden = match set.path.rsplit_once('/') {
                    Some((folder, _)) => format!("{folder}/{name}"),
                    None => name.into_owned(),
                };
                stays.push((hidden, set.path.clone()));
            }
        }
    }
    stays
}

/// removes the person's file `--force` set aside at `aside` once what replaces it is in place.
/// windows refuses to remove a read-only file, so its flag is cleared first, unless the file has
/// another name, whose flag that would clear too.
pub(super) fn remove_set_aside(placer: &mut Placer, aside: &Path) -> std::io::Result<()> {
    let refused = match placer.remove(aside, false, None) {
        Err(refused) if cfg!(windows) && refused.kind() == std::io::ErrorKind::PermissionDenied => {
            refused
        }
        removed => return removed,
    };
    let Ok(found) = fs::symlink_metadata(aside) else {
        return Err(refused);
    };
    let mut permissions = found.permissions();
    if !found.is_file() || !permissions.readonly() || place::has_other_names(aside) {
        return Err(refused);
    }
    #[expect(
        clippy::permissions_set_readonly_false,
        reason = "windows keeps a read-only file from being removed"
    )]
    permissions.set_readonly(false);
    fs::set_permissions(aside, permissions)?;
    placer.remove(aside, false, None)
}

/// records in `state` the files of `stays` that `--force` kept aside, and forgets each kept aside
/// that is no longer under `root`, as once a person moved it. says whether it recorded any, and
/// whether it forgot any.
pub(super) fn track_aside(
    root: &Path,
    state: &mut State,
    stays: Vec<(String, String)>,
) -> (bool, bool) {
    let recorded = !stays.is_empty();
    state.aside.extend(stays);
    let before = state.aside.len();
    state
        .aside
        .retain(|hidden, _| now(&native(root, hidden)).is_some());
    (recorded, state.aside.len() != before)
}

/// gives each file `--force` moved aside its name back where a run cut off at once left it
/// hidden and nothing took the name since, in any dataset, and returns those names. with `dry`,
/// only the survey sees them back. a record whose hidden file is gone is forgotten, and one whose
/// name is taken stays, for sync and status to say where the file is.
pub(crate) fn restore_aside(
    project: &Project,
    data_dir: &str,
    survey: &mut Survey,
    dry: bool,
) -> Vec<String> {
    if survey.state.aside.is_empty() {
        return Vec::new();
    }
    let placer = Placer::new(&native(&project.root, data_dir));
    let aside: Vec<(String, String)> = survey
        .state
        .aside
        .iter()
        .map(|(hidden, path)| (hidden.clone(), path.clone()))
        .collect();
    let mut restored = Vec::new();
    for (hidden, path) in aside {
        if !survey.disk.contains_key(&hidden) {
            survey.state.aside.remove(&hidden);
            survey.needs_writing = true;
            continue;
        }
        if !survey.is_free(&path) {
            continue;
        }
        if !dry {
            let back = placer.move_back(
                &native(&project.root, &hidden),
                &native(&project.root, &path),
            );
            if let Err(err) = back {
                tracing::debug!(%path, %err, "could not give a file --force moved aside its name back");
                continue;
            }
            survey.state.aside.remove(&hidden);
            survey.needs_writing = true;
        }
        survey.renamed(&hidden, &path);
        restored.push(path);
    }
    restored
}

/// the hidden name written down for the file at `path`, which `--force` moves out of the way,
/// before settling began. a file with none is never moved.
pub(super) fn planned_aside(
    project: &Project,
    placement: &Placement,
    path: &str,
) -> std::io::Result<std::path::PathBuf> {
    placement
        .aside_names
        .get(path)
        .map(|hidden| native(&project.root, hidden))
        .ok_or_else(|| std::io::Error::other("no hidden name was written down for it first"))
}

/// the most names [`keep_aside`] tries beside one file.
pub(super) const MOST_KEPT: u32 = 100;

/// takes the file at `target`'s place away for its pinned copy, keeping a changed cache link beside
/// it so the edit survives, and a `forced` file aside until the pinned one is in place.
pub(super) fn make_way(
    project: &Project,
    placer: &mut Placer,
    survey: &Survey,
    taken: &HashSet<&str>,
    target: &Target,
    forced: bool,
    placement: &mut Placement,
) -> Result<(), Error> {
    let path = target.path.as_str();
    let method = survey.state.files.get(path).map(|placed| placed.method);
    if survey.elsewhere.contains(path) {
        let kept_as = keep_aside(project, placer, taken, path, method)?;
        placement.changed_copies.push(ChangedCopy {
            path: path.to_owned(),
            kept_as,
        });
        // so a CLI test can stop the run with a changed copy kept beside its file
        #[cfg(debug_assertions)]
        crate::stop::hold("FETCHLOOM_TEST_HOLD_KEPT");
        return Ok(());
    }
    // what changed under its size and time may be someone's edit, so it moves aside, kept
    if survey.damaged.contains(path) {
        let kept_as = keep_moved(project, placer, taken, path)?;
        placement.changed_copies.push(ChangedCopy {
            path: path.to_owned(),
            kept_as,
        });
        return Ok(());
    }
    let destination = native(&project.root, path);
    if forced {
        let aside = planned_aside(project, placement, path)
            .and_then(|aside| placer.move_aside_to(&destination, &aside).map(|()| aside))
            .map_err(|err| local(&destination, &err))?;
        placement.set_aside.push(SetAside {
            path: path.to_owned(),
            aside,
            stead: vec![(path.to_owned(), target.sha256)],
        });
        // so a CLI test can cut the run off with a person's file under its hidden name
        #[cfg(debug_assertions)]
        crate::stop::hold("FETCHLOOM_TEST_HOLD_ASIDE");
        return Ok(());
    }
    placer
        .remove(&destination, false, method)
        .map_err(|err| local(&destination, &err))?;
    // so a CLI test can cut the run off with a replaced file gone and its stead not placed yet
    #[cfg(debug_assertions)]
    crate::stop::hold("FETCHLOOM_TEST_HOLD_REPLACE");
    Ok(())
}

/// the names a changed copy of `path` may be kept under, in the order tried: `<path>.changed`,
/// then `<path>.changed.2` and on, skipping any name another locked file takes. a name that would
/// pass the 255 bytes a disk allows loses the end of what comes before the ending.
pub(super) fn aside_names<'n>(
    path: &'n str,
    taken: &'n HashSet<&str>,
) -> impl Iterator<Item = String> + 'n {
    const LONGEST_NAME: usize = 255;
    let file_at = path.rfind('/').map_or(0, |slash| slash + 1);
    (1..=MOST_KEPT)
        .map(move |number| {
            let ending = if number == 1 {
                ".changed".to_owned()
            } else {
                format!(".changed.{number}")
            };
            let mut end = path.len().min(file_at + LONGEST_NAME - ending.len());
            while !path.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}{ending}", &path[..end])
        })
        .filter(move |name| !taken.contains(name.as_str()))
}

/// the paths of `targets` when a file of the survey was changed through another of its links or
/// under its size and time, which [`aside_names`] passes over, and none otherwise.
pub(super) fn taken_paths<'t>(survey: &Survey, targets: &'t [Target<'_>]) -> HashSet<&'t str> {
    if survey.elsewhere.is_empty() && survey.damaged.is_empty() {
        return HashSet::new();
    }
    targets.iter().map(|target| target.path.as_str()).collect()
}

/// keeps the changed copy linked at `path` under the first free name of [`aside_names`], as a
/// second link, or a copy while other names share it, then removes `path`. returns that name.
pub(super) fn keep_aside(
    project: &Project,
    placer: &mut Placer,
    taken: &HashSet<&str>,
    path: &str,
    method: Option<Method>,
) -> Result<String, Error> {
    let from = native(&project.root, path);
    let shared = place::has_other_names(&from);
    let writable = now_writable(&from);
    for name in aside_names(path, taken) {
        let aside = native(&project.root, &name);
        let kept = if shared {
            placer.copy_file(&from, &aside, writable).map(drop)
        } else {
            placer.link_file(&from, &aside)
        };
        match kept {
            Ok(()) => {
                placer
                    .remove(&from, false, method)
                    .map_err(|err| local(&from, &err))?;
                return Ok(name);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(local(&aside, &err)),
        }
    }
    let full = std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("{MOST_KEPT} changed copies are already kept beside it"),
    );
    Err(local(&from, &full))
}

/// moves the changed file at `path`, which has no other name, to the first free name of
/// [`aside_names`], never replacing one, and returns that name.
pub(super) fn keep_moved(
    project: &Project,
    placer: &mut Placer,
    taken: &HashSet<&str>,
    path: &str,
) -> Result<String, Error> {
    let from = native(&project.root, path);
    for name in aside_names(path, taken) {
        match placer.move_aside_to(&from, &native(&project.root, &name)) {
            Ok(()) => return Ok(name),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(local(&from, &err)),
        }
    }
    let full = std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("{MOST_KEPT} changed copies are already kept beside it"),
    );
    Err(local(&from, &full))
}
