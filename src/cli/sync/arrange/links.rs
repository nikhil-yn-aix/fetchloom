//! turning copies fetchloom made into links to the cache's copy of the same bytes.

use std::path::Path;

use super::Scope;
use super::{Action, Linked, Placement};
use crate::cache::Cache;
use crate::cli::sync::disk::{Survey, hash_plain};
use crate::digest::Block;
use crate::place::{self, Method, Placer};
use crate::plan::Target;
use crate::project::manifest::Manifest;
use crate::project::state::{Look, Placed, State, Uncached};
use crate::project::{Project, native};
use crate::work::Work;

/// a file sync may link to the cache's copy of its bytes once placing is done.
pub(super) struct ToLink<'t, 'a> {
    pub(super) target: &'t Target<'a>,
    /// how the scan saw it, as it must still look when the link takes its name.
    pub(super) seen: Look,
    /// whether this run read it and found the pinned bytes, so it is not read again.
    pub(super) proven: bool,
    /// whether the scan found it with no other name, which makes a hardlink's record a copy.
    pub(super) alone: bool,
}

/// the files of `targets` that may be copies of their own sync can link to the cache, as
/// `actions` leave them: kept files the state records as copies or as hardlinks that lost their
/// other name, and files this run read and took as placed.
pub(super) fn copies_to_link<'t, 'a>(
    targets: &'t [Target<'a>],
    actions: &[Action],
    survey: &Survey,
) -> Vec<ToLink<'t, 'a>> {
    targets
        .iter()
        .zip(actions)
        .filter_map(|(target, action)| match action {
            Action::Keep => {
                let placed = survey.state.files.get(&target.path)?;
                let alone = placed.method == Method::Hardlink && survey.is_alone(&target.path);
                is_copy(placed, alone).then(|| ToLink {
                    target,
                    seen: placed.look,
                    proven: placed.racy_intact.get().is_some(),
                    alone,
                })
            }
            // a file taken as placed has a record of its own now, which says how it stands
            Action::Adopt(seen) => Some(ToLink {
                target,
                seen: *seen,
                proven: true,
                alone: false,
            }),
            Action::Vouch(seen) if survey.is_alone(&target.path) => Some(ToLink {
                target,
                seen: *seen,
                proven: true,
                alone: true,
            }),
            _ => None,
        })
        .collect()
}

/// whether the file `placed` records is a copy of its own of its cached object that sync may
/// link: placed read-only as a copy, or as a hardlink that is now `alone`, with no other name,
/// and never found to hold other bytes or refused a link. a clone shares its blocks with the
/// cache's copy already, and no look tells it from a copy, so it stays as it is. a dataset that
/// asks for copies has each of its copies recorded writable, placed so or taken as placed while
/// writable, so none is ever linked.
pub(super) fn is_copy(placed: &Placed, alone: bool) -> bool {
    !placed.writable
        && !placed.unlinkable
        && match placed.method {
            Method::Copy => true,
            Method::Hardlink => alone,
            Method::Reflink => false,
        }
}

/// whether files in the data folder at `folder` can be links to the cache at `cache`, as far as a
/// look at the two tells, before any file is read: both on one disk, which is not FAT or exFAT,
/// and the cache not mounted read-only.
pub(super) fn links_possible(folder: &Path, cache: &Path) -> bool {
    crate::space::same_disk(folder, cache) == Some(true)
        && !crate::space::Filesystem::of(folder).serializes()
        && !crate::volume::read_only(cache)
}

/// whether a sync of `scope` with nothing else to do would link a file to the cache: a copy of its
/// own, as [`is_copy`] tells, looking as recorded, whose object the cache holds out of doubt,
/// where [`links_possible`]. the state and the survey tell which files may be such copies. a
/// project with none pays nothing, and one that cannot link pays a look at two folders. a cache
/// found holding none of their objects is noted in the state when `remember`, so later syncs look
/// at the folders those objects would sit in rather than at every object, until the cache takes
/// one. a folder changed in the last two seconds may change again within its clock's tick, so it
/// is not noted.
pub(crate) fn links_copies(
    project: &Project,
    manifest: &Manifest,
    survey: &mut Survey,
    cache: &Cache,
    scope: &Scope,
    remember: bool,
) -> bool {
    let found = &*survey;
    let mut copies = found
        .state
        .files
        .iter()
        .filter(|(path, placed)| {
            scope.includes(&placed.dataset)
                && is_copy(
                    placed,
                    placed.method == Method::Hardlink && found.is_alone(path),
                )
                && found.disk.get(*path) == Some(&placed.look)
        })
        .map(|(_, placed)| placed)
        .peekable();
    // one copy says the two folders are worth a look, which can then spare a look at every copy
    if copies.peek().is_none() {
        return false;
    }
    let Ok(folder) = project.planned_data_dir(manifest) else {
        return false;
    };
    if !links_possible(&folder, cache.root()) {
        return false;
    }
    let copies: Vec<&Placed> = copies.collect();
    let uncached = Uncached {
        cache: cache.root().to_string_lossy().into_owned(),
        copies: summed(&copies),
        newest: cache.newest_folder(copies.iter().map(|placed| &placed.sha256)),
    };
    if found.state.uncached.as_ref() == Some(&uncached) {
        return false;
    }
    let Ok(marks) = cache.doubts() else {
        return false;
    };
    let _span = tracing::debug_span!("cached_copies", copies = copies.len()).entered();
    if copies
        .iter()
        .any(|placed| cache.holds_trusted(&placed.sha256, placed.look.size, &marks))
    {
        return true;
    }
    let settled = crate::units::nanos(std::time::SystemTime::now()).saturating_sub(uncached.newest)
        >= SETTLED_FOLDER;
    if remember && settled {
        survey.state.uncached = Some(uncached);
        survey.needs_writing = true;
    }
    false
}

/// how long a folder of objects must have stood unchanged before a sync notes its time: a change
/// within the tick of a coarse clock, as two seconds on fat or a few milliseconds on ext4, can
/// leave its time as it was.
pub(super) const SETTLED_FOLDER: u64 = 2_000_000_000;

/// the copies `copies` summed up from their SHA-256 in their order, so the copies of another
/// sync, as a data folder put back from a backup adds, sum up otherwise.
pub(super) fn summed(copies: &[&Placed]) -> u64 {
    copies.iter().fold(0xcbf2_9ce4_8422_2325, |sum, placed| {
        let mut head = [0; 8];
        head.copy_from_slice(&placed.sha256.bytes()[..8]);
        (sum ^ u64::from_le_bytes(head)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// links each file of `found` that the state still records as a copy of its own to the cache's
/// copy of its bytes, as placing links a new file, where [`links_possible`]. the file is read
/// first unless this run already read it. a file whose bytes prove other than the pinned ones, or
/// that the disk refuses a link for, is marked so no later sync tries it again. a file with
/// another name stays, since a link frees nothing, as does one the cache cannot vouch for. a file
/// changed meanwhile or held open, as windows holds one, stays as it is for the next sync. it
/// says whether the state changed.
#[expect(
    clippy::too_many_arguments,
    reason = "each is a part of the placing whose copies are linked"
)]
pub(super) fn link_copies(
    project: &Project,
    placer: &Placer,
    cache: &Cache,
    work: &Work,
    found: &[ToLink],
    state: &mut State,
    checked: u64,
    placement: &mut Placement,
) -> bool {
    let found: Vec<&ToLink> = found
        .iter()
        .filter(|item| {
            state
                .files
                .get(&item.target.path)
                .is_some_and(|placed| is_copy(placed, item.alone))
        })
        .collect();
    if found.is_empty() || !links_possible(placer.root(), cache.root()) {
        return false;
    }
    let Ok(marks) = cache.doubts() else {
        return false;
    };
    let mut changed = false;
    let mut chosen: Vec<(&ToLink, std::path::PathBuf, std::path::PathBuf)> = Vec::new();
    for item in found {
        let destination = native(&project.root, &item.target.path);
        let Some(record) = state.files.get_mut(&item.target.path) else {
            continue;
        };
        if record.method == Method::Copy && place::has_other_names(&destination) {
            record.unlinkable = true;
            changed = true;
            continue;
        }
        if let Ok(Some(object)) = cache.trusted(&item.target.sha256, Some(item.target.size), &marks)
        {
            chosen.push((item, object, destination));
        }
    }
    if chosen.is_empty() {
        return changed;
    }
    let _span = tracing::debug_span!("link_copies", files = chosen.len()).entered();
    // so a CLI test can change a copy between what proved its bytes and its link
    #[cfg(debug_assertions)]
    crate::stop::hold("FETCHLOOM_TEST_HOLD_LINK");
    let relinked = placer.relink_all(
        chosen.len(),
        |index| place::Relink {
            object: chosen[index].1.clone(),
            destination: chosen[index].2.clone(),
        },
        |index| {
            let (item, _, destination) = &chosen[index];
            if item.proven {
                return Some(true);
            }
            let block = Block::sized(item.target.size.saturating_add(1));
            match hash_plain(destination, block) {
                Ok(digest) => Some(digest == item.target.sha256),
                // a file this user may not read is no copy sync can vouch for
                Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => Some(false),
                Err(_) => None,
            }
        },
        |index, now| Look::of(now) == chosen[index].0.seen,
    );
    for ((item, _, _), relinked) in chosen.iter().zip(relinked) {
        let Some(record) = state.files.get_mut(&item.target.path) else {
            continue;
        };
        match relinked {
            place::Relinked::Linked(method, linked) => {
                record.method = method;
                record.look = Look::of(&linked);
                record.writable = false;
                record.checked = checked;
                Work::add(
                    if method == Method::Reflink {
                        &work.reflinks
                    } else {
                        &work.hardlinks
                    },
                    1,
                );
                placement.relinked.insert(
                    item.target.path.clone(),
                    Linked {
                        dataset: item.target.dataset.to_owned(),
                        method,
                        size: item.target.size,
                    },
                );
                changed = true;
            }
            place::Relinked::Refused | place::Relinked::Other => {
                tracing::debug!(path = %item.target.path, "a copy that stays a file of its own");
                record.unlinkable = true;
                changed = true;
            }
            place::Relinked::Kept => {}
        }
    }
    changed
}
