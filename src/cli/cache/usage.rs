//! where a cache's space goes, which `fetchloom cache` reports and the weekly reminder reads, so
//! the two cannot disagree.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Serialize;

use crate::cache::{GRACE, Needed, Scan};
use crate::digest::Sha256;
use crate::error::Error;
use crate::place::Method;
use crate::project::state::{Look, Placed};
use crate::project::{Project, native};
use crate::stop::Stop;
use crate::threads::Threads;

/// where a cache's space goes, in payload bytes as gc counts them. they estimate what the disk
/// holds: the rest of a file's last block and a folder's own space are not counted.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Usage {
    pub(crate) objects: u64,
    pub(crate) bytes: u64,
    /// what the objects take on the disk in whole blocks, which small files make far more than
    /// `bytes`; none where the system does not say, as on windows.
    pub(crate) on_disk: Option<u64>,
    /// what the registered projects need.
    pub(crate) needed: u64,
    /// of `needed`, what has another name outside the cache too, as a project's hardlink gives
    /// it, so deleting it from the cache would free nothing.
    pub(crate) linked: u64,
    /// what no registered project needs.
    pub(crate) unneeded: u64,
    /// of `unneeded`, what `cache gc` frees now: a day old, with no other name.
    pub(crate) freeable: u64,
    /// of `unneeded`, what gc frees once it is a day old.
    #[serde(skip)]
    pub(crate) young: u64,
    /// how many objects no registered project needs, which may all be empty files.
    #[serde(skip)]
    pub(crate) unneeded_objects: u64,
    /// files in registered projects that are copies of cached files, each a file of its own:
    /// placed as a copy or a clone, or placed as a hardlink that has lost its other name.
    pub(crate) copies: u64,
    /// of `copies`, the files placed as hardlinks, whose link a copy of the project broke.
    pub(crate) unlinked_copies: u64,
    /// of `copies`, the clones, which share their blocks with the cache's copy until either
    /// changes, so `copies - cloned` is what takes room twice.
    pub(crate) cloned: u64,
    /// how many projects add to `copies`.
    #[serde(skip)]
    pub(crate) copied_projects: u64,
    /// of `copies`, the read-only copies of cached files another user owns on the same drive,
    /// which linux's `fs.protected_hardlinks` kept their placer from linking.
    #[serde(skip)]
    pub(crate) others_files: u64,
}

impl Usage {
    /// what the cache's files take, as `cache_budget` holds them: on the disk, where the system
    /// says, else their bytes.
    pub(crate) fn held(&self) -> u64 {
        self.on_disk.unwrap_or(self.bytes)
    }

    /// what `scan`'s objects hold against what `needed` keeps, as gc counts them at `now`, and the
    /// copies of them placed in `projects`, on `threads`. windows opens each object to count names.
    pub(crate) fn measure(
        scan: &Scan,
        needed: &Needed,
        projects: &[PathBuf],
        now: SystemTime,
        threads: Threads,
        stop: &Stop,
    ) -> Result<Usage, Error> {
        let mut usage = Usage {
            on_disk: Some(0),
            ..Usage::default()
        };
        for object in &scan.objects {
            usage.objects += 1;
            usage.bytes += object.size;
            usage.on_disk = usage
                .on_disk
                .zip(object.disk)
                .map(|(sum, disk)| sum.saturating_add(disk));
            let linked = object.has_other_names();
            if needed.objects.contains(&object.digest) {
                usage.needed += object.size;
                if linked {
                    usage.linked += object.size;
                }
                continue;
            }
            usage.unneeded += object.size;
            usage.unneeded_objects += 1;
            if linked {
                continue;
            }
            // as gc ages it: a time ahead of the clock, as FAT's rounding gives, is young
            if now
                .duration_since(object.changed)
                .is_ok_and(|age| age >= GRACE)
            {
                usage.freeable += object.size;
            } else {
                usage.young += object.size;
            }
        }
        let held: HashMap<Sha256, &Path> = scan
            .objects
            .iter()
            .map(|object| (object.digest, object.path.as_path()))
            .collect();
        for root in projects {
            let before = usage.copies;
            usage.count_copies(root, &held, threads, stop)?;
            if usage.copies > before {
                usage.copied_projects += 1;
            }
        }
        Ok(usage)
    }

    /// adds the files placed in the project at `root` that copy objects in `held`, one look each,
    /// on a few threads when there are many, since each look waits on the disk.
    fn count_copies(
        &mut self,
        root: &Path,
        held: &HashMap<Sha256, &Path>,
        threads: Threads,
        stop: &Stop,
    ) -> Result<(), Error> {
        let (state, _) = Project::at(root.to_path_buf()).state();
        // a file whose object the cache no longer holds is the only copy of its bytes
        let files: Vec<(&String, &Placed, &Path)> = state
            .files
            .iter()
            .filter_map(|(path, placed)| Some((path, placed, *held.get(&placed.sha256)?)))
            .collect();
        let found = crate::place::run_all(&files, threads, |(path, placed, object)| {
            (!stop.is_asked())
                .then(|| copied(&native(root, path), placed, object))
                .flatten()
        });
        stop.check()?;
        for ((_, placed, _), method) in files.into_iter().zip(found) {
            let size = placed.look.size;
            match method {
                Some((Method::Copy, refused)) => {
                    self.copies += size;
                    if refused {
                        self.others_files += size;
                    }
                }
                Some((Method::Reflink, _)) => {
                    self.copies += size;
                    self.cloned += size;
                }
                Some((Method::Hardlink, _)) => {
                    self.copies += size;
                    self.unlinked_copies += size;
                }
                None => {}
            }
        }
        Ok(())
    }
}

/// how the file at `path` is a copy of its cached object at `object`, if it is: a copy, a clone or
/// a hardlink that lost its other name, still looking as `placed` records, so an edit is never
/// counted. a copy says too whether linux refused to link it, as `refused_link` tells there.
fn copied(path: &Path, placed: &Placed, object: &Path) -> Option<(Method, bool)> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() || Look::of(&metadata) != placed.look {
        return None;
    }
    match placed.method {
        Method::Hardlink if file_has_other_names(path, &metadata) => None,
        Method::Copy => Some((Method::Copy, refused_by_owner(&metadata, object))),
        method => Some((method, false)),
    }
}

/// whether linux kept the copy `metadata` describes from linking the object at `object`.
#[cfg(target_os = "linux")]
fn refused_by_owner(metadata: &fs::Metadata, object: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(object).is_ok_and(|found| {
        refused_link(
            (
                metadata.uid(),
                metadata.dev(),
                metadata.permissions().readonly(),
            ),
            (found.uid(), found.dev()),
        )
    })
}

#[cfg(not(target_os = "linux"))]
fn refused_by_owner(_metadata: &fs::Metadata, _object: &Path) -> bool {
    false
}

/// whether a placed copy, by its owner, drive and whether it is read-only, is one linux's
/// `fs.protected_hardlinks` forced, for an object of its owner and drive: a read-only object
/// links only for its own owner. a writable copy is one a dataset's `copy = true` asked for.
#[cfg(target_os = "linux")]
fn refused_link(
    (user, drive, read_only): (u32, u64, bool),
    (owner, object_drive): (u32, u64),
) -> bool {
    read_only && user != owner && drive == object_drive
}

/// whether the file at `path`, which `metadata` describes, has another name. unix metadata
/// counts names; windows opens the file to count them.
fn file_has_other_names(path: &Path, metadata: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        let _ = path;
        std::os::unix::fs::MetadataExt::nlink(metadata) > 1
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        crate::place::has_other_names(path)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::cache::{Cache, Object};
    use crate::digest;
    use crate::place::Method;
    use crate::project::state::{Look, Placed, State};
    use crate::test_support::store;

    /// an object of `size` bytes, last changed at `changed`, with `names` names.
    fn object(name: &str, size: u64, changed: SystemTime, names: u64) -> Object {
        Object {
            digest: digest::sha256(name.as_bytes()),
            size,
            path: PathBuf::from(name),
            changed,
            names: Some(names),
            disk: Some(size.div_ceil(4096) * 4096),
        }
    }

    #[test]
    fn an_object_with_other_names_frees_nothing() {
        let now = SystemTime::now();
        let old = now - Duration::from_hours(48);
        let young = now - Duration::from_hours(1);
        let scan = Scan {
            objects: vec![
                object("unneeded", 1, old, 1),
                object("unneeded and linked by get", 10, old, 2),
                object("unneeded and young", 100, young, 1),
                object("needed and linked", 1_000, old, 2),
                object("needed", 10_000, young, 1),
            ],
            ..Scan::default()
        };
        let mut needed = Needed::default();
        for name in ["needed and linked", "needed"] {
            needed.objects.insert(digest::sha256(name.as_bytes()));
        }
        assert_eq!(
            Usage::measure(
                &scan,
                &needed,
                &[],
                now,
                Threads::default(),
                &Stop::default()
            )
            .unwrap(),
            Usage {
                objects: 5,
                bytes: 11_111,
                // each file takes whole blocks of 4 KiB: four of one block, one of three
                on_disk: Some(7 * 4096),
                needed: 11_000,
                linked: 1_000,
                unneeded: 111,
                freeable: 1,
                young: 100,
                unneeded_objects: 3,
                ..Usage::default()
            }
        );
    }

    /// the folder of a cache holding `held` and a project whose state records `placed` by path,
    /// method, bytes and whether it links the cache's copy, with what `measure` finds there.
    fn report(
        placed: &[(&str, Method, &[u8], bool)],
        held: &[&[u8]],
    ) -> (tempfile::TempDir, Usage) {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        for bytes in held {
            store(&cache, bytes);
        }
        let root = folder.path().join("project");
        let mut state = State::default();
        for (path, method, bytes, linked) in placed {
            let file = root.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            let digest = digest::sha256(bytes);
            if !(*linked && fs::hard_link(cache.object_path(&digest), &file).is_ok()) {
                fs::write(&file, bytes).unwrap();
            }
            state.files.insert(
                (*path).to_owned(),
                Placed {
                    dataset: "set".to_owned(),
                    sha256: digest,
                    method: *method,
                    look: Look::of(&fs::symlink_metadata(&file).unwrap()),
                    writable: false,
                    checked: 0,
                    adopted: false,
                    output: false,
                    unlinkable: false,
                    racy_intact: std::sync::OnceLock::new(),
                },
            );
        }
        fs::create_dir_all(root.join(".fetchloom")).unwrap();
        Project::at(root.clone()).write_state(&state).unwrap();
        let usage = Usage::measure(
            &cache
                .scan_objects(Threads::default(), &Stop::default())
                .unwrap(),
            &Needed::default(),
            &[root],
            SystemTime::now(),
            Threads::default(),
            &Stop::default(),
        )
        .unwrap();
        (folder, usage)
    }

    #[test]
    fn a_hardlink_record_with_one_name_is_an_unlinked_copy() {
        let (folder, usage) = report(
            &[
                (
                    "data/set/copied.csv",
                    Method::Hardlink,
                    b"rsync -a\n",
                    false,
                ),
                ("data/set/linked.csv", Method::Hardlink, b"linked\n", true),
            ],
            &[b"rsync -a\n", b"linked\n"],
        );
        // a drive without links leaves the second one a file of its own too
        let unlinked = if crate::test_support::hardlinks(folder.path()) {
            9
        } else {
            9 + 7
        };
        assert_eq!(usage.copies, unlinked);
        assert_eq!(usage.unlinked_copies, unlinked);
        assert_eq!(usage.copied_projects, 1);
    }

    #[test]
    fn an_object_gone_from_the_cache_is_no_copy() {
        let (_folder, usage) = report(
            &[
                ("data/set/held.csv", Method::Copy, b"held here\n", false),
                ("data/set/gone.csv", Method::Copy, b"gone\n", false),
            ],
            &[b"held here\n"],
        );
        assert_eq!(usage.copies, 10);
        assert_eq!(usage.unlinked_copies, 0);
    }

    /// a clone shares its blocks with the cache's copy, so json tells it apart from a copy that
    /// takes room twice.
    #[test]
    fn a_clone_counts_in_copies_and_in_cloned() {
        let (_folder, usage) = report(
            &[("data/set/cloned.csv", Method::Reflink, b"cloned\n", false)],
            &[b"cloned\n"],
        );
        let result = serde_json::to_value(&usage).unwrap();
        assert_eq!(result["copies"], 7, "{result}");
        assert_eq!(result["cloned"], 7, "{result}");
    }

    #[test]
    fn a_plain_copy_counts_only_in_copies() {
        let (_folder, usage) = report(
            &[("data/set/copied.csv", Method::Copy, b"copied\n", false)],
            &[b"copied\n"],
        );
        let result = serde_json::to_value(&usage).unwrap();
        assert_eq!(result["copies"], 7, "{result}");
        assert_eq!(result["cloned"], 0, "{result}");
    }

    /// a read-only copy on the cache's drive of an object another user owns is one linux refused
    /// to link. one of the user's own object, on another drive, or writable for `copy = true`, is
    /// not.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_copy_of_another_users_object_on_its_drive_was_refused_a_link() {
        let (bob, alice, drive, usb) = (1001, 1000, 66, 2049);
        for (copy, object, refused) in [
            ((bob, drive, true), (alice, drive), true),
            ((alice, drive, true), (alice, drive), false),
            ((bob, usb, true), (alice, drive), false),
            ((bob, drive, false), (alice, drive), false),
        ] {
            assert_eq!(refused_link(copy, object), refused, "{copy:?} {object:?}");
        }
    }

    #[test]
    fn a_file_changed_since_it_was_placed_is_no_copy() {
        let (folder, before) = report(
            &[("data/set/edited.csv", Method::Copy, b"pinned\n", false)],
            &[b"pinned\n"],
        );
        assert_eq!(before.copies, 7);
        let project = folder.path().join("project");
        fs::write(project.join("data/set/edited.csv"), b"edited by hand\n").unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let after = Usage::measure(
            &cache
                .scan_objects(Threads::default(), &Stop::default())
                .unwrap(),
            &Needed::default(),
            &[project],
            SystemTime::now(),
            Threads::default(),
            &Stop::default(),
        )
        .unwrap();
        assert_eq!(after.copies, 0, "an edit is the person's file, not a copy");
    }
}
