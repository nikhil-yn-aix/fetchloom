//! what other commands ask of a placed file and its pin: whether the file holds its
//! target, still fits its record, and what the cache holds under the pin's hash.

use std::fs;
use std::path::Path;

use super::now;
use crate::cache::{Cache, Doubt};
use crate::cli::sync::disk::{Survey, hash_plain};
use crate::digest::{Block, Sha256};
use crate::error::{Error, Kind};
use crate::place::Method;
use crate::plan::Target;
use crate::project::state::{Look, Placed};

/// whether the file at `path`, seen as `look`, holds the target's bytes, or why it could not be
/// read; only a file of the target's size is read.
pub(crate) fn reads_as_target(target: &Target, look: &Look, path: &Path) -> std::io::Result<bool> {
    if look.size != target.size {
        return Ok(false);
    }
    hash_plain(path, Block::sized(look.size.saturating_add(1)))
        .map(|digest| digest == target.sha256)
}

/// whether the file at `path` holds the target's bytes; only a readable file of its size is hashed.
pub(crate) fn holds_target(target: &Target, look: &Look, path: &Path) -> bool {
    reads_as_target(target, look, path).unwrap_or(false)
}

/// what a file fetchloom placed holds once it no longer looks as placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    /// the bytes data.lock pins there.
    Pinned,
    /// the bytes placed there for another pin, as a touch or a restore from a backup leaves them,
    /// so no edit.
    Earlier,
    /// other bytes: an edit.
    Other,
}

/// what the file at `path`, recorded as `placed` and seen as `look`, holds. only a readable file of
/// the target's size or of the placed size is hashed, and once.
pub(crate) fn held(target: &Target, placed: &Placed, look: &Look, path: &Path) -> Held {
    let earlier = placed.sha256 != target.sha256 && look.size == placed.look.size;
    if look.size != target.size && !earlier {
        return Held::Other;
    }
    match hash_plain(path, Block::sized(look.size.saturating_add(1))) {
        Ok(digest) if look.size == target.size && digest == target.sha256 => Held::Pinned,
        Ok(digest) if earlier && digest == placed.sha256 => Held::Earlier,
        _ => Held::Other,
    }
}

pub(crate) fn now_writable(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| !metadata.permissions().readonly())
}

/// whether a file placed as `placed` has its dataset's mode. it is writable for `copy = true`.
/// otherwise it is neither a cache link someone made writable, which opens the copy every project
/// shares to edits, nor a writable copy fetchloom made while the dataset asked for copies. a
/// person's own file stays.
pub(crate) fn fits(target: &Target, placed: &Placed, survey: &Survey) -> bool {
    if target.copy {
        placed.writable
    } else if placed.method == Method::Hardlink {
        !survey.writable.contains(&target.path)
    } else {
        !placed.writable || placed.adopted
    }
}

/// the size of the bytes `sha256` names when the file at `path`, still as `placed` records it,
/// hashes to them at another size than `size`. only such a file is read.
pub(crate) fn placed_other_size(
    path: &Path,
    placed: &Placed,
    sha256: &Sha256,
    size: u64,
) -> Option<u64> {
    (placed.sha256 == *sha256
        && placed.look.size != size
        && now(path) == Some(placed.look)
        && hash_plain(path, Block::sized(placed.look.size.saturating_add(1)))
            .is_ok_and(|digest| digest == *sha256))
    .then_some(placed.look.size)
}

/// the size of the bytes `sha256` names when the cache holds them at another size than `size`,
/// hashed to be sure, since a damaged copy proves nothing.
pub(crate) fn cached_other_size(cache: &Cache, sha256: &Sha256, size: u64) -> Option<u64> {
    match cached_at(cache, sha256, size) {
        Cached::Other(found) => Some(found),
        Cached::Absent | Cached::Here => None,
    }
}

/// what the cache holds of a SHA-256 pinned at `size`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cached {
    Absent,
    /// the object, at `size`, as [`Cache::find`] finds it.
    Here,
    /// the object at another size, hashed to be sure, which no download could fix.
    Other(u64),
}

/// what [`Cache::find`] with `size` and [`cached_other_size`] would say, from one look.
pub(crate) fn cached_at(cache: &Cache, sha256: &Sha256, size: u64) -> Cached {
    let Some(found) = cache
        .find(sha256, None)
        .and_then(|path| Some((fs::symlink_metadata(&path).ok()?.len(), path)))
    else {
        return Cached::Absent;
    };
    match found {
        (found, _) if found == size => Cached::Here,
        (found, path)
            if crate::volume::read_unfollowed(&path)
                .and_then(|file| Sha256::of_reader(file, Block::sized(found.saturating_add(1))))
                .is_ok_and(|digest| digest == *sha256) =>
        {
            Cached::Other(found)
        }
        _ => Cached::Absent,
    }
}

/// the error for `label`, pinned at `size` bytes though its SHA-256 names `actual` bytes: no source
/// can send both, so data.lock is wrong, and only a person can tell what it said before.
pub(crate) fn mispinned(label: &str, size: u64, actual: u64) -> Error {
    Error::new(
        Kind::ProjectInvalid,
        format!(
            "data.lock pins {label} at {size} bytes, but its SHA-256 is that of {actual} bytes on this machine"
        ),
    )
    .help(format!(
        "data.lock was edited by hand or damaged: restore it from git, or set the size of {label} to {actual} in data.lock"
    ))
}

/// the label errors give `target` when data.lock pins it as a file of its own, not one inside
/// an archive: its dataset and its path there.
pub(crate) fn pinned_label(target: &Target) -> Option<String> {
    let file = target.file;
    file.unpacks_to
        .is_none()
        .then(|| format!("{}/{}", target.dataset, file.path))
}

pub(in crate::cli::sync) fn local(path: &Path, err: &std::io::Error) -> Error {
    Error::io(format_args!("could not place {}", path.display()), err)
}

/// what stops a run at an object that could not be checked, sealed or marked for repair.
pub(crate) fn doubtful(doubt: &Doubt) -> Error {
    let object = doubt.object.display();
    if doubt.changed {
        Error::io(
            format_args!("could not note that {object}, a file in the cache, changed"),
            &doubt.error,
        )
    } else {
        Error::io(
            format_args!("could not check {object}, a file in the cache, before placing it"),
            &doubt.error,
        )
    }
}
