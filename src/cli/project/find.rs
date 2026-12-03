//! finding the project around the current folder, and refusing a path inside a project that a
//! command must not write. those paths are the project's own files and what a sync made in its
//! data folders.

use std::path::{Path, PathBuf};

use super::data_links;
use crate::cli::Context;
use crate::error::{Error, Kind};
use crate::name;
use crate::plan;
use crate::project::Project;
use crate::project::lock;
use crate::project::manifest;
use crate::units;

/// refuses `path`, the one file `-o` names, whether or not `--force` is given, when writing it
/// would break the project or git without any command noticing. these are a project's own
/// data.toml or data.lock, and anything in its data.lock.d, in a `.git` or a `.fetchloom` folder.
/// they also include what a sync made in a data folder, meaning a file it placed or the
/// .gitignore it keeps there. names are compared as [`name::fold`] keys, so a spelling that a
/// disk ignoring case or unicode composition takes for one of these counts.
pub(in crate::cli) fn refuse_own_file(path: &Path) -> Result<(), Error> {
    let Ok(target) = std::path::absolute(path) else {
        return Ok(());
    };
    let (Some(lexical), Some(name)) = (target.parent(), target.file_name()) else {
        return Ok(());
    };
    let folder = listed(resolved(lexical));
    // windows and FAT also answer to a file's 8.3 short name, such as DATA~1.LOC for data.lock,
    // and drop a name's trailing dots. so a file that exists is judged by the names its folder
    // lists for it too
    let long = long_names(&target, &folder);
    for name in std::iter::once(name).chain(long.iter().map(std::ffi::OsString::as_os_str)) {
        refuse_named(path, &target, (&folder, lexical), name)?;
    }
    Ok(())
}

/// [`refuse_own_file`] for the file `name` in `folder`, which is the folder `-o` names resolved,
/// or in `lexical`, the same folder as typed.
fn refuse_named(
    path: &Path,
    target: &Path,
    (folder, lexical): (&Path, &Path),
    name: &std::ffi::OsStr,
) -> Result<(), Error> {
    // FAT and windows drop a name's trailing dots and spaces, so `data.lock.` is data.lock there
    let is = |name: &std::ffi::OsStr, own: &str| {
        name.to_str()
            .is_some_and(|name| name::fold(name.trim_end_matches(['.', ' '])) == name::fold(own))
    };
    refuse_pins(path, folder, name, &is)?;
    let inside = folder
        .join(name)
        .components()
        .chain(target.components())
        .find_map(|part| {
            let std::path::Component::Normal(part) = part else {
                return None;
            };
            let part = part.to_str()?;
            name::metadata(part).map(|reason| (part.to_owned(), reason))
        });
    if let Some((part, reason)) = inside {
        let keeper = if reason == name::OWN_FOLDER {
            "fetchloom"
        } else {
            "the repository"
        };
        return Err(Error::new(
            Kind::Usage,
            format!(
                "-o names {}, inside {part}, which {keeper} keeps for itself, so -o never writes there",
                path.display()
            ),
        )
        .help(format!("give -o a file outside {part}")));
    }
    let made = [folder, lexical]
        .into_iter()
        .find_map(|folder| made_by_sync(folder, name));
    match made {
        None => Ok(()),
        Some(Made::Placed(dataset, recorded)) => {
            let placed = if typed_as(target, &recorded) {
                String::new()
            } else {
                format!(" which some disks take for {},", name::spelled(&recorded))
            };
            Err(Error::new(
                Kind::Usage,
                format!(
                    "-o names {},{placed} a file sync placed for {dataset}, and -o never writes over a file sync placed",
                    name::spelled(&path.to_string_lossy())
                ),
            )
            .help("give -o another file name: data.lock pins this one"))
        }
        Some(Made::Marker(at)) => Err(Error::new(
            Kind::Usage,
            format!(
                "-o names {}, the .gitignore that keeps the dataset's files in {at} out of git, and -o never writes over it",
                path.display()
            ),
        )
        .help("give -o another file name")),
    }
}

/// the other names the disk keeps for the file `target` names, such as its 8.3 short name or the
/// name with trailing dots or spaces, as data.lock for DATA~1.LOC. it is empty for a file that
/// does not exist, through a link on windows, or where the name typed is already that name.
fn long_names(target: &Path, folder: &Path) -> Vec<std::ffi::OsString> {
    let Some(typed) = target.file_name() else {
        return Vec::new();
    };
    if !cfg!(windows) {
        return listed_names(folder, typed);
    }
    let Ok(long) = std::fs::canonicalize(target) else {
        return Vec::new();
    };
    long.file_name()
        .filter(|name| long.parent() == Some(folder) && *name != typed)
        .map(std::ffi::OsStr::to_owned)
        .into_iter()
        .collect()
}

/// `folder`, an absolute path, with each folder below the outermost project around it written as
/// its parent lists it. windows' canonical paths already do this. FAT, as linux mounts it,
/// answers a folder by its short name or with a trailing dot without saying so.
fn listed(folder: PathBuf) -> PathBuf {
    if cfg!(windows) {
        return folder;
    }
    let top = folder
        .ancestors()
        .filter(|root| root.join(manifest::FILE).exists())
        .last();
    let Some(top) = top else {
        return folder;
    };
    let mut listed = top.to_path_buf();
    for part in folder
        .strip_prefix(top)
        .unwrap_or(Path::new(""))
        .components()
    {
        let kept = listed_names(&listed, part.as_os_str()).into_iter().next();
        listed.push(kept.as_deref().unwrap_or(part.as_os_str()));
    }
    listed
}

/// the names `folder` lists for the file it finds at `name`, when it does not list `name` itself.
/// they are the names of the same file, by device and inode, as FAT lists data.lock for
/// DATA~1.LOC.
#[cfg(unix)]
fn listed_names(folder: &Path, name: &std::ffi::OsStr) -> Vec<std::ffi::OsString> {
    use std::os::unix::fs::MetadataExt as _;
    let path = folder.join(name);
    let Ok(kind) = std::fs::symlink_metadata(&path).map(|found| found.file_type()) else {
        return Vec::new();
    };
    // FAT numbers a file only while it keeps it in memory, and an open file stays in memory
    let open = (kind.is_file() || kind.is_dir())
        .then(|| std::fs::File::open(&path).ok())
        .flatten();
    let found = open
        .as_ref()
        .map_or_else(|| std::fs::symlink_metadata(&path), std::fs::File::metadata);
    let Ok(found) = found else {
        return Vec::new();
    };
    let entries = || std::fs::read_dir(folder).into_iter().flatten().flatten();
    if entries().any(|entry| entry.file_name() == name) {
        return Vec::new();
    }
    entries()
        .filter(|entry| {
            entry
                .metadata()
                .is_ok_and(|other| (other.dev(), other.ino()) == (found.dev(), found.ino()))
        })
        .map(|entry| entry.file_name())
        .collect()
}

/// [`listed_names`] where windows' canonical paths give the names instead.
#[cfg(not(unix))]
fn listed_names(_folder: &Path, _name: &std::ffi::OsStr) -> Vec<std::ffi::OsString> {
    Vec::new()
}

/// refuses `path`, the file `-o` names, when this machine's disks cannot store its name. windows
/// cannot keep a trailing dot, for example, so the file written would be another one.
pub(in crate::cli) fn refuse_unstorable(path: &Path) -> Result<(), Error> {
    let Some(reason) = path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(name::unstorable)
    else {
        return Ok(());
    };
    Err(Error::new(
        Kind::Usage,
        format!("-o cannot write {}: {reason}", path.display()),
    )
    .help("choose another name for -o"))
}

/// what a sync made in a project's data folder, as the project's state records it.
enum Made {
    /// a file it placed, by the dataset it placed it for and the path the state records.
    Placed(String, String),
    /// the .gitignore it keeps in a dataset's folder, by that folder's path in the project.
    Marker(String),
}

/// what a sync made at `name` in `folder`, as the state of any project around it records it. it
/// is none when there is no such record: a data.toml in a dataset's folder hides no record of
/// the project that placed it there, and a folder named through `..` holds nothing a sync made.
fn made_by_sync(folder: &Path, name: &std::ffi::OsStr) -> Option<Made> {
    let name = name.to_str()?;
    folder
        .ancestors()
        .filter(|root| root.join(manifest::FILE).exists())
        .find_map(|root| made_in(&Project::at(root.to_path_buf()), folder, name))
}

/// what a sync of `project` made at `name` in `folder`, a folder inside it, as its state records.
fn made_in(project: &Project, folder: &Path, name: &str) -> Option<Made> {
    let mut at = String::new();
    for part in folder.strip_prefix(&project.root).ok()?.components() {
        let std::path::Component::Normal(part) = part else {
            return None;
        };
        if !at.is_empty() {
            at.push('/');
        }
        at.push_str(part.to_str()?);
    }
    if at.is_empty() {
        return None;
    }
    let path = format!("{at}/{name}");
    let key = name::fold(&path);
    let folders = spellings(project, &at);
    let (state, _) = project.state_within(&folders, &|placed| {
        name::fold(placed) == key
            && folders.iter().any(|folder| {
                placed
                    .strip_prefix(folder.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
            })
    });
    let marker = name::fold(&at);
    if name::fold(name) == ".gitignore"
        && state
            .markers
            .keys()
            .any(|marked| name::fold(marked) == marker)
    {
        return Some(Made::Marker(at));
    }
    let placed = state.files.iter().map(|(at, placed)| (at, &placed.dataset));
    placed
        .chain(&state.copied.files)
        .next()
        .map(|(placed, dataset)| Made::Placed(dataset.clone(), placed.clone()))
}

/// whether `target`, the path `-o` names as typed, ends in `recorded`, a path in a project, when
/// both are spelled alike. a disk that ignores case finds the typed folder in the recorded
/// spelling.
fn typed_as(target: &Path, recorded: &str) -> bool {
    let parts: Vec<&str> = recorded.split('/').collect();
    let typed: Vec<std::path::Component<'_>> =
        target.components().rev().take(parts.len()).collect();
    typed.len() == parts.len()
        && typed
            .iter()
            .rev()
            .zip(&parts)
            .all(|(typed, part)| typed.as_os_str() == std::ffi::OsStr::new(part))
}

/// the folders whose records could hold what `at`, a folder in `project`, names. these are `at`
/// as written and as composed, plus each dataset folder `at` lies in, compared as a disk that
/// folds names compares them.
fn spellings(project: &Project, at: &str) -> Vec<String> {
    let folded = name::fold(at);
    let mut folders = vec![at.to_owned(), name::composed(at)];
    if let Ok((_, manifest)) = project.manifest() {
        let datasets = manifest.datasets.keys();
        folders.extend(
            datasets
                .map(|dataset| plan::folder(&manifest, dataset))
                .filter(|folder| {
                    let key = name::fold(folder);
                    folded
                        .strip_prefix(&key)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                }),
        );
    }
    folders.sort_unstable();
    folders.dedup();
    folders
}

/// refuses `path` when it is a project's own data.toml or data.lock, or lies in its data.lock.d,
/// because writing it would take the pins.
fn refuse_pins(
    path: &Path,
    folder: &Path,
    name: &std::ffi::OsStr,
    is: &dyn Fn(&std::ffi::OsStr, &str) -> bool,
) -> Result<(), Error> {
    let lists = lock::lists::FOLDER;
    let own = [manifest::FILE, lock::FILE, lists]
        .into_iter()
        .find(|own| is(name, own))
        .filter(|_| folder.join(manifest::FILE).is_file())
        .or_else(|| {
            folder
                .ancestors()
                .any(|above| {
                    above.file_name().is_some_and(|name| is(name, lists))
                        && above
                            .parent()
                            .is_some_and(|root| root.join(manifest::FILE).is_file())
                })
                .then_some(lists)
        });
    let Some(own) = own else {
        return Ok(());
    };
    Err(Error::new(
        Kind::Usage,
        format!(
            "-o names {}, and -o never writes over a project's {own}",
            path.display()
        ),
    )
    .help(
        "give -o another file name: data.toml, data.lock and data.lock.d hold the project's pins",
    ))
}

/// `folder`, an absolute path, with its links and `..` resolved as the system will resolve them
/// once the folders it lacks are made. the part that exists is resolved through the disk and the
/// rest by its names, since a folder made there is no link. `new/..` is the folder `new` would be
/// made in.
fn resolved(folder: &Path) -> PathBuf {
    let mut made = Vec::new();
    let mut there = folder;
    let mut resolved = loop {
        if let Ok(real) = std::fs::canonicalize(there) {
            break real;
        }
        match (there.parent(), there.components().next_back()) {
            (Some(parent), Some(last)) => {
                made.push(last);
                there = parent;
            }
            _ => return folder.to_path_buf(),
        }
    };
    for part in made.into_iter().rev() {
        match part {
            std::path::Component::ParentDir => {
                resolved.pop();
            }
            std::path::Component::CurDir => {}
            part => resolved.push(part),
        }
    }
    resolved
}

/// the project around the current folder.
pub(in crate::cli) fn find(context: &Context) -> Result<Project, Error> {
    let output = &context.output;
    let here =
        std::env::current_dir().map_err(|err| Error::io("cannot read the current folder", &err))?;
    let mut project = Project::find(&here).ok_or_else(|| {
        let repository = Project::repository(&here);
        let error = Error::new(
            Kind::ProjectNotFound,
            match &repository {
                Some(repository) => format!(
                    "there is no data.toml in this folder or any folder above it inside the git repository at {}",
                    repository.display()
                ),
                None => "there is no data.toml in this folder or any folder above it".to_owned(),
            },
        );
        let below = projects_below(&here);
        let Some(first) = below.iter().flatten().next() else {
            return error.help(match repository {
                Some(_) => format!("run `{}` to start a project here, or give -C the folder of a project outside this repository, as in `fetchloom -C <folder> <command>`", crate::suggested::command("add <link>")),
                None if here.parent().is_none() => format!("{} is the root of a disk: go into your project's folder first, or run `fetchloom -C <folder> <command>`", here.display()),
                // add asks before starting a project in the home folder, which would take in
                // every folder below it, so the help starts one in a folder of its own
                None if is_home(&here) => format!("go into your project's folder first, or run `fetchloom -C <folder> <command>`; to start a project, make a folder for it, such as with `mkdir my-project` and `cd my-project`, then run `{}`", crate::suggested::command("add <link>")),
                None => format!("go into your project's folder first, or run `fetchloom -C <folder> <command>`; to start a project here, run `{}`", crate::suggested::command("add <link>")),
            });
        };
        // after -C, the folder below it is named in full, as the run's own folder is
        let run = crate::cli::typed::in_folder(first).map_or_else(
            || {
                let folder = here.join(first);
                format!(
                    "fetchloom -C {} <command>",
                    crate::suggested::shell_folder(&folder.to_string_lossy())
                )
            },
            crate::suggested::written,
        );
        let folders = named_below(&below);
        if let [one] = folders.as_slice() {
            error.help(format!("there is one in {one}: run `{run}`"))
        } else {
            let listed = units::listed(&folders, "and");
            error.help(format!(
                "there is one in each of {listed}: give -C its folder, as in `{run}`"
            ))
        }
    })?;
    tracing::debug!(root = %project.root.display(), "found data.toml");
    if project.root != here {
        output.aside(&format!(
            "using the project in {}",
            units::path(&project.root)
        ));
    }
    project.data_links = data_links(context);
    Ok(project)
}

/// whether `folder` is this user's home folder.
fn is_home(folder: &Path) -> bool {
    std::env::home_dir().is_some_and(|home| same_file::is_same_file(home, folder).unwrap_or(false))
}

/// the folders below `here` that hold a data.toml, as paths from `here` with `/` between folders.
/// only real folders count. it takes those at the nearest depth that has any, up to three folders
/// down, with named ones first. hidden folders and links are skipped, and a large tree is read
/// only in part. a path holding a backtick, a control character or a name that is not text is
/// none. it counts, but no help names it, so no folder's name steers a help or the `fix` taken
/// from it. the result is empty at the root of a disk, where a project found is as likely another
/// user's as the person's own.
pub(in crate::cli) fn projects_below(here: &Path) -> Vec<Option<String>> {
    const DEPTH: usize = 3;
    const MOST_FOLDERS: usize = 2_000;
    if here.parent().is_none() {
        return Vec::new();
    }
    let mut level = vec![(here.to_path_buf(), Some(String::new()))];
    let mut read = 0;
    for _ in 0..DEPTH {
        let mut found = Vec::new();
        let mut next = Vec::new();
        for (folder, shown) in level {
            read += 1;
            if read > MOST_FOLDERS {
                break;
            }
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name.as_encoded_bytes().starts_with(b".")
                    || !entry.file_type().is_ok_and(|kind| kind.is_dir())
                {
                    continue;
                }
                let named = name
                    .to_str()
                    .filter(|name| !name.contains('`') && !name.chars().any(char::is_control));
                let inner = shown.as_deref().zip(named).map(|(shown, name)| {
                    if shown.is_empty() {
                        name.to_owned()
                    } else {
                        format!("{shown}/{name}")
                    }
                });
                if entry.path().join(manifest::FILE).is_file() {
                    found.push(inner);
                } else {
                    next.push((entry.path(), inner));
                }
            }
        }
        if !found.is_empty() || next.is_empty() {
            found.sort_by_key(|path| (path.is_none(), path.clone()));
            return found;
        }
        level = next;
    }
    Vec::new()
}

/// how a line names `below`, the folders below that hold a project, as `projects_below` finds
/// them. each one it may name comes with `/` after it, then a count of how many others hold one.
pub(in crate::cli) fn named_below(below: &[Option<String>]) -> Vec<String> {
    let mut named: Vec<String> = below
        .iter()
        .flatten()
        .map(|folder| format!("{folder}/"))
        .collect();
    let others = below.len() - named.len();
    if others > 0 {
        named.push(match (named.is_empty(), others) {
            (true, 1) => "a folder".to_owned(),
            (false, 1) => "another folder".to_owned(),
            (true, _) => units::count(others as u64, "folder", "folders"),
            (false, _) => units::count(others as u64, "other folder", "other folders"),
        });
    }
    named
}
