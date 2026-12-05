//! what a run that cannot go on says and leaves: a data.lock fetchloom cannot use, a stopped copy,
//! an import missing offline, and that the advice each error gives works.

use std::fmt::Write as _;
use std::fs;
use std::process::Output;

use serde_json::Value;

use crate::support::{Result, Sandbox, Server, file, sha256_hex, text};

/// the advice for a lock from a newer fetchloom, after `fetchloom --json <command>`.
fn newer(command: &str) -> String {
    format!(
        "update fetchloom, as https://nikhil-yn-aix.github.io/fetchloom/user/start/install/ shows, then run `fetchloom --json {command}` again"
    )
}
const BROKEN: &str = "restore data.lock from git, or delete it and run `fetchloom lock`, which resolves every dataset again and may pin newer data";

/// the help of the error a `--json` run ended with.
fn help(output: &Output) -> Result<String> {
    let document: Value = serde_json::from_slice(&output.stdout)?;
    let help = document["errors"][0]["help"].as_str().ok_or("no help")?;
    Ok(help.to_owned())
}

/// each way out of a lock fetchloom cannot read starts with a step for a person, a newer
/// fetchloom, a restore from git or a delete, so `--json` offers no fix, least of all the command
/// that just failed, which an agent would run again and again.
#[test]
fn a_lock_from_a_newer_fetchloom_or_a_broken_one_gets_advice_that_works() -> Result {
    let sandbox = Sandbox::new()?;
    fs::write(sandbox.work().join("data.toml"), "[datasets]\n")?;
    let path = sandbox.work().join("data.lock");
    for (contents, advice) in [
        (&b"version = 2\n"[..], None),
        (b"version = [", Some(BROKEN)),
        (b"version = 1\n\xff\xfe\n", Some(BROKEN)),
    ] {
        fs::write(&path, contents)?;
        for command in ["sync", "lock", "status", "lock --check"] {
            let words: Vec<&str> = command.split(' ').collect();
            let output = sandbox.run(&[&["--json"][..], &words].concat())?;
            assert_eq!(output.status.code(), Some(50), "{command}");
            let advice = advice.map_or_else(|| newer(command), str::to_owned);
            assert_eq!(help(&output)?, advice, "{command}");
            let document: Value = serde_json::from_slice(&output.stdout)?;
            assert_eq!(document["errors"][0]["fix"], Value::Null, "{command}");
        }
    }
    fs::remove_file(path)?;
    let pinned = sandbox.run(&["lock"])?;
    assert_eq!(pinned.status.code(), Some(0), "{}", text(&pinned.stderr)?);
    Ok(())
}

#[test]
fn gc_says_where_another_projects_lock_is_fixed() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start("/iris.csv", vec![file(b"iris", "\"v1\"")])?;
    assert_eq!(sandbox.run(&["add", &server.url])?.status.code(), Some(0));
    let elsewhere = sandbox.folder("elsewhere")?;
    let project = sandbox.work().display().to_string();
    // gc runs elsewhere, so the lock that fixes the project names it after -C
    let named = BROKEN.replace("`fetchloom lock`", "`fetchloom -C <project> lock`");
    for (contents, advice) in [
        ("version = 2\n", newer("cache gc")),
        ("version = [", format!("in that project, {named}")),
    ] {
        fs::write(sandbox.work().join("data.lock"), contents)?;
        let output = sandbox
            .command_in(&elsewhere, &["--json", "cache", "gc"])
            .output()?;
        assert_eq!(output.status.code(), Some(50));
        let document: Value = serde_json::from_slice(&output.stdout)?;
        let message = document["errors"][0]["message"]
            .as_str()
            .ok_or("no message")?;
        assert!(message.contains(&project), "{message}");
        let told = help(&output)?
            .replace(&format!("\"{project}\""), "<project>")
            .replace(&project, "<project>");
        assert_eq!(told, advice);
    }
    Ok(())
}

#[test]
fn a_broken_link_in_the_lock_is_pinned_again_by_an_upgrade() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(
        "/iris.csv",
        vec![file(b"iris", "\"v1\""), file(b"iris", "\"v1\"")],
    )?;
    sandbox.allow(&server.url);
    assert_eq!(sandbox.run(&["add", &server.url])?.status.code(), Some(0));
    let clone = sandbox.folder("clone")?;
    fs::copy(sandbox.work().join("data.toml"), clone.join("data.toml"))?;
    let lock = fs::read_to_string(sandbox.work().join("data.lock"))?;
    let broken = lock.replace(&format!("url = \"{}\"", server.url), "url = \"not a link\"");
    fs::write(clone.join("data.lock"), broken)?;
    let cache = sandbox.folder("cold-cache")?;
    let run = |args: &[&str]| {
        sandbox
            .command_in(&clone, args)
            .env("FETCHLOOM_CACHE", &cache)
            .output()
    };
    let failed = run(&["--json", "sync"])?;
    assert_eq!(failed.status.code(), Some(50));
    assert_eq!(
        help(&failed)?,
        "restore data.lock from git, or run `fetchloom lock --upgrade iris`, which resolves it again and may pin newer data"
    );
    let upgraded = run(&["lock", "--upgrade", "iris"])?;
    assert_eq!(
        upgraded.status.code(),
        Some(0),
        "{}",
        text(&upgraded.stderr)?
    );
    let synced = run(&["sync"])?;
    assert_eq!(synced.status.code(), Some(0), "{}", text(&synced.stderr)?);
    assert_eq!(
        fs::read(clone.join("data").join("iris").join("iris.csv"))?,
        b"iris"
    );
    Ok(())
}

/// the cut leaves the new, locked bytes recorded as the old file; a file of the locked size is
/// hashed, so status and sync take it as placed, not as an edit only `--force` would clear.
#[test]
fn a_replacement_cut_off_before_the_state_was_written_is_taken_as_placed() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(
        "/iris.csv",
        vec![file(b"iris\n", "\"v1\""), file(b"iris, again\n", "\"v2\"")],
    )?;
    sandbox.allow(&server.url);
    let added = sandbox.run(&["add", &server.url])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let state = sandbox.work().join(".fetchloom").join("state");
    let before = fs::read(&state)?;
    let upgraded = sandbox.run(&["lock", "--upgrade"])?;
    assert_eq!(
        upgraded.status.code(),
        Some(0),
        "{}",
        text(&upgraded.stderr)?
    );
    let replaced = sandbox.run(&["sync"])?;
    assert_eq!(
        replaced.status.code(),
        Some(0),
        "{}",
        text(&replaced.stderr)?
    );
    // what a kill after placing and before the state write leaves behind
    fs::write(&state, before)?;

    let status = sandbox.run(&["status"])?;
    assert_eq!(
        text(&status.stderr)?,
        "         Ok everything matches data.lock by size and time\n"
    );
    let synced = sandbox.run(&["--json", "sync"])?;
    assert_eq!(synced.status.code(), Some(0), "{}", text(&synced.stderr)?);
    let report: Value = serde_json::from_slice(&synced.stdout)?;
    assert_eq!(report["result"]["placement"]["kept"], serde_json::json!([]));
    assert_eq!(
        fs::read(sandbox.work().join("data").join("iris").join("iris.csv"))?,
        b"iris, again\n"
    );
    let after = sandbox.run(&["status"])?;
    assert_eq!(
        text(&after.stderr)?,
        "         Ok everything matches data.lock by size and time\n"
    );
    Ok(())
}

/// a copy a killed sync left under its hidden name is no file of the data, so status says only
/// that the next sync removes it.
#[test]
fn status_names_the_unfinished_copies_a_stopped_sync_left() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start("/iris.csv", vec![file(b"iris\n", "\"v1\"")])?;
    sandbox.allow(&server.url);
    let added = sandbox.run(&["add", &server.url])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let left = sandbox
        .work()
        .join("data")
        .join("iris")
        .join(".fetchloom-0123456789abcdef.copy");
    fs::write(&left, b"ir")?;

    let status = sandbox.run(&["status"])?;
    assert_eq!(
        text(&status.stderr)?,
        "         Ok everything matches data.lock by size and time\n  hint: the data folder holds 1 unfinished copy from a stopped run; `fetchloom sync` removes it\n"
    );
    let synced = sandbox.run(&["sync"])?;
    assert_eq!(synced.status.code(), Some(0), "{}", text(&synced.stderr)?);
    assert!(!left.exists());
    Ok(())
}

#[test]
fn batch_errors_list_every_failure_in_json_but_only_ten_for_people() -> Result {
    let sandbox = Sandbox::new()?;
    let original = Server::start("/iris.csv", vec![file(b"iris", "\"v1\"")])?;
    sandbox.allow(&original.url);
    assert!(sandbox.run(&["add", &original.url])?.status.success());
    let locked = fs::read_to_string(sandbox.work().join("data.lock"))?;
    let (_, dataset) = locked.split_once("[[dataset]]").ok_or("missing dataset")?;
    let parsed: toml::Value = toml::from_str(&locked)?;
    let digest = parsed["dataset"][0]["files"][0]["sha256"]
        .as_str()
        .ok_or("missing file hash")?;
    let clone = sandbox.folder("batch")?;
    let cache = sandbox.folder("batch-cache")?;
    let mut manifest = String::new();
    let mut lock = "version = 1\n".to_owned();
    let mut servers = Vec::new();
    for index in 0..12 {
        let response = || {
            if index % 2 == 0 {
                crate::support::reply("403 Forbidden", &[], b"denied")
            } else {
                file(b"wrong", "\"bad\"")
            }
        };
        let server = Server::start("/iris.csv", vec![response(), response()])?;
        sandbox.allow(&server.url);
        let name = format!("d{index:02}");
        write!(manifest, "[datasets.{name}]\nref = \"{}\"\n", original.url)?;
        let entry = dataset
            .replace("name = \"iris\"", &format!("name = \"{name}\""))
            .replace(
                &format!("sha256 = \"{digest}\""),
                &format!("sha256 = \"{index:064x}\""),
            )
            .replace(
                &format!("url = \"{}\"", original.url),
                &format!("url = \"{}\"", server.url),
            );
        write!(lock, "\n[[dataset]]{entry}")?;
        servers.push(server);
    }
    fs::write(clone.join("data.toml"), manifest)?;
    fs::write(clone.join("data.lock"), lock)?;
    let run = |args: &[&str]| {
        sandbox
            .command_in(&clone, args)
            .env("FETCHLOOM_CACHE", &cache)
            .output()
    };
    let output = run(&["--json", "sync"])?;
    assert_eq!(output.status.code(), Some(40));
    let report = crate::support::json(&output)?;
    assert_eq!(report["errors"][0]["kind"], "auth.required");
    let failures = report["errors"][0]["failures"]
        .as_array()
        .ok_or("missing failed files")?;
    assert_eq!(failures.len(), 12);
    for (index, failure) in failures.iter().enumerate() {
        assert_eq!(failure["file"], format!("d{index:02}/iris.csv"));
        let kind = if index % 2 == 0 {
            "auth.required"
        } else {
            "integrity.mismatch"
        };
        assert_eq!(failure["kind"], kind);
        assert_ne!(failure["message"].as_str().ok_or("missing message")?, "");
    }
    let output = run(&["sync"])?;
    let stderr = text(&output.stderr)?;
    assert!(stderr.contains("d09/iris.csv"), "{stderr}");
    assert!(!stderr.contains("d10/iris.csv"), "{stderr}");
    assert!(!stderr.contains("d11/iris.csv"), "{stderr}");
    assert!(stderr.contains("and 2 more"), "{stderr}");
    assert!(servers.iter().all(|server| server.requests().len() == 2));
    Ok(())
}

/// a list in data.lock.d whose bytes changed is refused with advice that works.
#[test]
fn a_damaged_list_is_refused() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start("/iris.csv", vec![file(b"iris", "\"v1\"")])?;
    sandbox.allow(&server.url);
    let added = sandbox
        .command(&["add", &server.url])
        .env("FETCHLOOM_TEST_INLINE", "0")
        .output()?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let part = fs::read_dir(sandbox.work().join("data.lock.d"))?
        .next()
        .ok_or("no list beside data.lock")??
        .path();
    let listed = String::from_utf8(zstd::decode_all(fs::read(&part)?.as_slice())?)?;
    let (iris, other) = (sha256_hex(b"iris"), sha256_hex(b"irix"));
    assert!(listed.contains(&iris), "{listed}");
    fs::write(
        &part,
        zstd::encode_all(listed.replace(&iris, &other).as_bytes(), 9)?,
    )?;
    let damaged = sandbox.run(&["--json", "status"])?;
    assert_eq!(damaged.status.code(), Some(50));
    assert_eq!(
        help(&damaged)?,
        "restore data.lock and data.lock.d from git, or delete data.lock and run `fetchloom lock`, which resolves every dataset again and may pin newer data"
    );
    Ok(())
}

/// no link fetches an import, so going online would not help: the run fails as it does online,
/// its help offers only ways without a network and no rerun, and copying the files from the
/// folder they came from, as it says, lets the sync work offline.
#[test]
fn an_import_missing_offline_is_never_offered_a_download() -> Result {
    let sandbox = Sandbox::new()?;
    let flowers = sandbox.folder("flowers")?;
    fs::write(flowers.join("sepals.csv"), b"length,width\n5.1,3.5\n")?;
    assert!(sandbox.run(&["add", "../flowers"])?.status.success());
    let clone = crate::support::clone(&sandbox, "clone")?;
    let cache = sandbox.folder("clone-cache")?;
    let sync = || {
        sandbox
            .command_in(&clone, &["--json", "sync", "--locked"])
            .env("FETCHLOOM_CACHE", &cache)
            .env("FETCHLOOM_OFFLINE", "1")
            .output()
    };
    let output = sync()?;
    assert_eq!(output.status.code(), Some(10), "{}", text(&output.stdout)?);
    let document = crate::support::json(&output)?;
    let error = &document["errors"][0];
    assert_eq!(error["kind"], "reference.unresolved");
    assert_eq!(
        error["message"],
        "flowers was imported from files, and this machine's cache does not hold them"
    );
    assert_eq!(error["details"], serde_json::json!(["flowers/sepals.csv"]));
    assert_eq!(
        error["help"],
        "no link fetches an import, so going online does not help: copy its files from the folder they came from to data/flowers by hand, then run `fetchloom sync`, or sync with `--mirror <folder>` naming a folder mirror that holds them"
    );
    assert_eq!(error["fix"], Value::Null);
    let placed = clone.join("data").join("flowers");
    fs::create_dir_all(&placed)?;
    fs::copy(flowers.join("sepals.csv"), placed.join("sepals.csv"))?;
    let output = sync()?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
    Ok(())
}

/// offline asks no web mirror, so the error never claims it lacks the files, and a folder mirror
/// a push filled then serves the same run offline.
#[test]
fn offline_says_a_web_mirror_was_not_asked_and_names_a_folder_mirror() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start("/iris.csv", vec![file(b"iris", "\"v1\"")])?;
    sandbox.allow(&server.url);
    assert!(sandbox.run(&["add", &server.url])?.status.success());
    let clone = crate::support::clone(&sandbox, "clone")?;
    let cache = sandbox.folder("clone-cache")?;
    let sync = |mirror: &str| {
        sandbox
            .command_in(
                &clone,
                &[
                    "--json",
                    "--offline",
                    "sync",
                    "--locked",
                    "--mirror",
                    mirror,
                ],
            )
            .env("FETCHLOOM_CACHE", &cache)
            .output()
    };
    // offline, nothing listening there is ever reached
    let output = sync("http://127.0.0.1:9/")?;
    assert_eq!(output.status.code(), Some(20), "{}", text(&output.stdout)?);
    let document = crate::support::json(&output)?;
    assert_eq!(document["errors"][0]["kind"], "offline.missing");
    assert_eq!(
        document["errors"][0]["help"],
        "offline asks no web mirror, so http://127.0.0.1:9 was not asked: run it again without --offline to download it, or set FETCHLOOM_CACHE to a cache folder that already holds it, or name a folder mirror that holds it with `--mirror <folder>`"
    );
    let mirror = sandbox.folder("mirror")?;
    let mirror = mirror.to_string_lossy();
    let pushed = sandbox.run(&["--yes", "push", "--to", &mirror])?;
    assert_eq!(pushed.status.code(), Some(0), "{}", text(&pushed.stderr)?);
    let output = sync(&mirror)?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
    assert_eq!(
        fs::read(clone.join("data").join("iris").join("iris.csv"))?,
        b"iris"
    );
    Ok(())
}

/// an edit in place through a hardlink changed the cache's copy too; offline the edit stays, and
/// online the file is put back with the edit kept beside it.
#[test]
fn a_refetch_of_a_changed_cache_copy_that_fails_says_why() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(
        "/iris.csv",
        vec![file(b"iris", "\"v1\""), file(b"iris", "\"v1\"")],
    )?;
    sandbox.allow(&server.url);
    let added = crate::support::json(&sandbox.run(&["--json", "add", &server.url])?)?;
    if added["work"]["hardlinks"] != 1 {
        return crate::support::skipped(
            "placed-hardlinks",
            "this disk places no read-only file as a hardlink",
        );
    }
    let placed = sandbox.work().join("data").join("iris").join("iris.csv");
    crate::support::edit(&placed, b"changed in place\n")?;
    let output = sandbox.run(&["--json", "--offline", "sync"])?;
    assert_eq!(output.status.code(), Some(20), "{}", text(&output.stdout)?);
    let error = &crate::support::json(&output)?["errors"][0];
    assert_eq!(
        error["details"],
        serde_json::json!([
            "iris/iris.csv",
            "data/iris/iris.csv is linked to the cache's copy, which was changed, so its pinned bytes must be fetched again"
        ])
    );
    assert_eq!(fs::read(&placed)?, b"changed in place\n");
    let synced = sandbox.run(&["sync"])?;
    assert_eq!(synced.status.code(), Some(0), "{}", text(&synced.stderr)?);
    assert_eq!(fs::read(&placed)?, b"iris");
    assert_eq!(
        fs::read(placed.with_file_name("iris.csv.changed"))?,
        b"changed in place\n"
    );
    Ok(())
}

/// whether `folder`'s disk keeps a file of 64 GiB sparse, as no disk this suite runs on has that
/// much free: hfs+ keeps no sparse file, and gives every byte of one its own block.
#[cfg(unix)]
fn holds_sparse_files(folder: &std::path::Path) -> Result<bool> {
    use std::os::unix::fs::MetadataExt as _;
    let probe = folder.join("sparse.probe");
    let file = fs::File::create(&probe)?;
    let sparse = file.set_len(64 << 30).is_ok() && file.metadata()?.blocks() < 1 << 20;
    drop(file);
    fs::remove_file(&probe)?;
    Ok(sparse)
}

/// gc in another folder meets a registered project whose data.lock is far bigger than fetchloom
/// ever writes, as a planted sparse file is: it refuses that data.lock by its size before reading
/// a byte of it, so the run neither fills memory nor reads for long.
#[cfg(unix)]
#[test]
fn gc_refuses_a_huge_data_lock_before_reading_it() -> Result {
    let sandbox = Sandbox::new()?;
    // the project goes to the build's folder where the sandbox's disk keeps no sparse file, and
    // is chosen first, so a data.lock that cannot grow is never left empty for gc to report
    let build = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))?;
    let project = if holds_sparse_files(&sandbox.work())? {
        sandbox.work()
    } else if holds_sparse_files(build.path())? {
        build.path().to_path_buf()
    } else {
        return crate::support::skipped(
            "sparse-files",
            "neither disk holds a sparse file of 64 GiB",
        );
    };
    let server = Server::start("/iris.csv", vec![file(b"iris", "\"v1\"")])?;
    let added = sandbox
        .command_in(&project, &["add", &server.url])
        .output()?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let huge = fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(project.join("data.lock"))?;
    huge.set_len(4 << 30)?;
    drop(huge);
    let elsewhere = sandbox.folder("elsewhere")?;
    let output = sandbox
        .command_in(&elsewhere, &["--json", "cache", "gc"])
        .output()?;
    assert_eq!(output.status.code(), Some(50), "{}", text(&output.stdout)?);
    let document: Value = serde_json::from_slice(&output.stdout)?;
    let error = &document["errors"][0];
    assert_eq!(
        error["details"][0], "data.lock is 4.0 GiB, more than the 1.0 GiB fetchloom reads of one",
        "{document}"
    );
    Ok(())
}
