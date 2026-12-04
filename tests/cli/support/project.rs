//! the project most tests start from: iris added from a scripted server, and a clone of it, with
//! the helpers that read and bend a project's files.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use super::partial_files;
use super::{Result, Sandbox, Server, add_ok, warned};

pub(crate) const IRIS: &[u8] = b"sepal_length,species\n5.1,setosa\n";
pub(crate) const PATH: &str = "/files/iris.csv";

/// a project with iris added from `server`, whose first response serves it. later commands may
/// reach the server through data.toml and data.lock.
pub(crate) fn added(sandbox: &Sandbox, server: &Server) -> Result {
    add_ok(sandbox, &server.url)
}

/// copies data.toml and data.lock into a new folder, as a fresh clone of the project would.
pub(crate) fn clone(sandbox: &Sandbox, name: &str) -> Result<PathBuf> {
    let folder = sandbox.folder(name)?;
    for file in ["data.toml", "data.lock"] {
        fs::copy(sandbox.work().join(file), folder.join(file))?;
    }
    Ok(folder)
}

/// copies every file below `from` into `to`, keeping each file's modification time and
/// read-only flag.
pub(crate) fn copy_tree(from: &Path, to: &Path) -> Result {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
            continue;
        }
        let found = fs::metadata(entry.path())?;
        fs::File::create(&target)?.write_all(&fs::read(entry.path())?)?;
        fs::File::options()
            .write(true)
            .open(&target)?
            .set_modified(found.modified()?)?;
        fs::set_permissions(&target, found.permissions())?;
    }
    Ok(())
}

/// makes the sandbox's cache one a group shares, as the clusters guide makes a lab's: a setgid
/// folder its group may write. false where the disk keeps no setgid folder.
#[cfg(unix)]
pub(crate) fn shared_cache(sandbox: &Sandbox) -> Result<bool> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let cache = sandbox.cache();
    fs::create_dir_all(&cache)?;
    fs::set_permissions(&cache, fs::Permissions::from_mode(0o2770))?;
    Ok(fs::metadata(&cache)?.mode() & 0o7777 == 0o2770)
}

/// a clone of the project in a folder whose path is `length` characters long.
#[cfg(windows)]
pub(crate) fn deep_clone(sandbox: &Sandbox, length: usize) -> Result<PathBuf> {
    let mut deep = sandbox.folder("deep")?;
    while length - deep.as_os_str().len() > 40 {
        deep.push("a_project_folder_name");
    }
    let rest = length - deep.as_os_str().len() - 1;
    deep.push("p".repeat(rest));
    fs::create_dir_all(&deep)?;
    for file in ["data.toml", "data.lock"] {
        fs::copy(sandbox.work().join(file), deep.join(file))?;
    }
    Ok(deep)
}

/// fetchloom with `args` in `folder`, writing every source's list beside data.lock.
pub(crate) fn listing_in(
    sandbox: &Sandbox,
    folder: &Path,
    args: &[&str],
) -> Result<std::process::Output> {
    Ok(sandbox
        .command_in(folder, args)
        .env("FETCHLOOM_TEST_INLINE", "0")
        .output()?)
}

/// the parts of the lists in the work folder's data.lock.d, by path from the work folder.
pub(crate) fn parts(sandbox: &Sandbox) -> Result<Vec<String>> {
    let mut parts: Vec<String> = fs::read_dir(sandbox.work().join("data.lock.d"))?
        .map(|entry| {
            Ok(format!(
                "data.lock.d/{}",
                entry?.file_name().to_string_lossy()
            ))
        })
        .collect::<Result<_>>()?;
    parts.sort();
    Ok(parts)
}

/// the warnings of the json document `value` about lists git does not have, without those a
/// disk adds, such as fat's copies.
pub(crate) fn git_warnings(value: &serde_json::Value) -> Vec<String> {
    warned(value)
        .into_iter()
        .filter(|warning| warning.contains("git does not have"))
        .collect()
}

/// the folder a suggested `fetchloom -C <folder> ...` names, unquoted, from the help `told`
/// gives before `then`.
pub(crate) fn named_folder(told: &str, then: &str) -> Option<PathBuf> {
    let (_, after) = told.split_once("`fetchloom -C ")?;
    let (quoted, _) = after.split_once(then)?;
    let unquoted = quoted
        .strip_prefix(['"', '\''])
        .and_then(|inner| inner.strip_suffix(['"', '\'']))
        .unwrap_or(quoted);
    Some(PathBuf::from(unquoted))
}

/// sends ctrl-break to the process group of `pid`, as a person at the console does. the group is
/// one `in_new_process_group` made, and python's `os.kill` is the safe way to send the event.
#[cfg(windows)]
pub(crate) fn send_ctrl_break(pid: u32) -> Result {
    let script = "import os, signal, sys; os.kill(int(sys.argv[1]), signal.CTRL_BREAK_EVENT)";
    for (program, first) in [("python", None), ("py", Some("-3"))] {
        let mut command = std::process::Command::new(program);
        command.args(first).args(["-c", script, &pid.to_string()]);
        match command.status() {
            Ok(status) if status.success() => return Ok(()),
            Ok(status) => {
                return Err(format!("{program} could not send ctrl-break: {status}").into());
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
    }
    Err("no python to send ctrl-break with".into())
}

/// how many bytes the partial downloads in `cache` hold.
#[cfg(unix)]
pub(crate) fn partial_bytes(cache: &Path) -> u64 {
    partial_files(cache)
        .iter()
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "part")
        })
        .filter_map(|path| fs::metadata(path).ok())
        .map(|metadata| metadata.len())
        .sum()
}

/// the line under `stopped` in `stderr`, which says what a stopped download kept, once stderr
/// shows a stop as a person asked for it: a note that a second ctrl-c quits at once, then
/// `stopped` and that line last, and no `error:`.
#[cfg(unix)]
pub(crate) fn told_a_stop<'s>(stderr: &'s str, stopped: &str) -> Result<&'s str> {
    told_a_stop_kept_or_not(stderr, stopped)?
        .ok_or_else(|| format!("stderr says nothing was kept: {stderr}").into())
}

/// [`told_a_stop`] for a stop that may land before a download's first write reaches the disk,
/// when there is nothing kept to tell, so `stopped` may be the last line.
#[cfg(unix)]
pub(crate) fn told_a_stop_kept_or_not<'s>(
    stderr: &'s str,
    stopped: &str,
) -> Result<Option<&'s str>> {
    let told: Vec<&str> = stderr.lines().collect();
    assert!(
        told.contains(&"   Stopping (press ctrl-c again to quit at once)"),
        "{stderr}"
    );
    assert!(!stderr.contains("error:"), "{stderr}");
    match told.as_slice() {
        [.., last] if *last == stopped => Ok(None),
        [.., last, kept] if *last == stopped => {
            assert!(
                kept.ends_with(" downloaded so far is kept, and the next run continues from there"),
                "{stderr}"
            );
            Ok(Some(*kept))
        }
        _ => Err(format!("stderr does not end with the stop's lines: {stderr}").into()),
    }
}

/// sets every folder and file under `root` read-only, or writable again, as a checkout on a
/// read-only mount or owned by another user is.
#[cfg(unix)]
pub(crate) fn tree_writable(root: &Path, yes: bool) -> Result {
    use std::os::unix::fs::PermissionsExt;
    let mut paths = vec![root.to_path_buf()];
    let mut at = 0;
    while at < paths.len() {
        if paths[at].is_dir() {
            for entry in fs::read_dir(&paths[at])? {
                paths.push(entry?.path());
            }
        }
        at += 1;
    }
    for path in &paths {
        let mode = match (path.is_dir(), yes) {
            (true, true) => 0o755,
            (true, false) => 0o555,
            (false, true) => 0o644,
            (false, false) => 0o444,
        };
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    Ok(())
}
