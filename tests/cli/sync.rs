//! `sync`: what it places, keeps and refuses, and what a stop, a budget or a missing list leaves.

use std::fs;

use crate::project::{Change, clone_without_big};
#[cfg(windows)]
use crate::support::deep_clone;
use crate::support::{
    IRIS, PATH, Result, Sandbox, Server, added, clone, delete, delete_folder, file, json,
    listing_in, ok, sha256_hex, text, ways_left_out,
};
#[cfg(target_os = "linux")]
use crate::support::{Routes, add_ok};
#[cfg(unix)]
use crate::support::{
    Running, partial_bytes, told_a_stop, told_a_stop_kept_or_not, tree_writable, wait_until,
};

#[test]
fn a_second_sync_does_nothing_at_all() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let lock = fs::read(sandbox.work().join("data.lock"))?;
    let output = sandbox.run(&["sync"])?;
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        text(&output.stderr)?,
        "         Ok all pinned files are in place by size and time, nothing to do\n"
    );
    let quiet = json(&sandbox.run(&["--json", "sync"])?)?;
    assert_eq!(quiet["work"]["requests"], 0);
    assert_eq!(quiet["result"]["lock_changed"], false);
    assert_eq!(
        fs::read(sandbox.work().join("data.lock"))?,
        lock,
        "data.lock is not rewritten"
    );
    Ok(())
}

/// adopting files that hold the pinned bytes is work, so it never ends with all files in place and
/// nothing to do.
#[test]
fn a_sync_that_adopts_says_so() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    // a copy of the pinned bytes nothing records as placed, as one downloaded by hand
    let placed = sandbox.work().join("data").join("iris").join("iris.csv");
    delete(&placed)?;
    fs::write(&placed, IRIS)?;
    delete(&sandbox.work().join(".fetchloom").join("state"))?;
    let adopted = text(&sandbox.run(&["sync"])?.stderr)?;
    assert!(
        adopted.contains("    Adopted data/iris · 1 file "),
        "{adopted}"
    );
    assert!(
        adopted.ends_with("     Synced 1 dataset into data\n"),
        "{adopted}"
    );
    Ok(())
}

#[test]
fn hand_edits_survive_sync_until_forced() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let placed = sandbox.work().join("data").join("iris").join("iris.csv");
    // editors save by writing a new file in place of the old one
    delete(&placed)?;
    fs::write(&placed, "my own notes\n")?;
    let status = sandbox.run(&["status"])?;
    assert!(
        text(&status.stdout)?.contains("Edited data/iris/iris.csv"),
        "{}",
        text(&status.stdout)?
    );
    let kept = sandbox.run(&["sync"])?;
    assert_eq!(kept.status.code(), Some(0));
    assert!(
        text(&kept.stderr)?.contains("data/iris/iris.csv has changed, so it stays"),
        "{}",
        text(&kept.stderr)?
    );
    assert_eq!(fs::read_to_string(&placed)?, "my own notes\n");
    let forced = sandbox.run(&["sync", "--force"])?;
    assert_eq!(forced.status.code(), Some(0), "{}", text(&forced.stderr)?);
    assert_eq!(fs::read(&placed)?, IRIS);
    assert_eq!(
        server.requests().len(),
        1,
        "the cache still had the locked bytes"
    );
    Ok(())
}

/// only a person may choose the new bytes, so JSON gives no fix a script would run.
#[test]
fn changed_bytes_upstream_stop_sync_with_both_ways_on() -> Result {
    let sandbox = Sandbox::new()?;
    let changed = || file(b"species\nsetosa\n", "\"v2\"");
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), changed(), changed()])?;
    added(&sandbox, &server)?;
    let cold = clone(&sandbox, "cold")?;
    let other_cache = sandbox.folder("other-cache")?;
    let output = sandbox
        .command_in(&cold, &["sync"])
        .env("FETCHLOOM_CACHE", &other_cache)
        .output()?;
    assert_eq!(output.status.code(), Some(30));
    assert!(
        !cold.join("data").join("iris").join("iris.csv").exists(),
        "nothing unverified is placed"
    );
    let stderr = text(&output.stderr)?;
    sandbox.filters().bind(|| insta::assert_snapshot!(stderr));

    let output = sandbox
        .command_in(&cold, &["--json", "sync", "--locked"])
        .env("FETCHLOOM_CACHE", &other_cache)
        .output()?;
    assert_eq!(output.status.code(), Some(30));
    let error = &json(&output)?["errors"][0];
    assert_eq!(error["kind"], "integrity.mismatch");
    assert_eq!(error["fix"], serde_json::Value::Null, "{error}");
    let help = error["help"].as_str().unwrap_or_default();
    for way in [
        "`fetchloom push --to <folder>`",
        "`--mirror <folder>`",
        "`fetchloom lock --upgrade iris`",
    ] {
        assert!(help.contains(way), "{help}");
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn a_project_whose_metadata_passes_260_characters_syncs_and_answers_path() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    // as deep as the folder in the report, which windows can still work in
    let deep = deep_clone(&sandbox, 240)?;
    let output = sandbox.command_in(&deep, &["--json", "sync"]).output()?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
    assert!(deep.join(".fetchloom").join("state").is_file());
    let placed = deep.join("data").join("iris").join("iris.csv");
    assert_eq!(fs::read(&placed)?, IRIS);
    delete(&placed)?;
    let output = sandbox
        .command_in(&deep, &["path", "iris/iris.csv"])
        .output()?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    assert_eq!(fs::read(text(&output.stdout)?.trim())?, IRIS);
    let status = sandbox.command_in(&deep, &["--json", "status"]).output()?;
    assert_eq!(json(&status)?["status"], "ok");
    Ok(())
}

#[test]
fn sync_reuses_its_validated_plan() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let project = clone(&sandbox, "plan-once")?;
    let trace = sandbox.work().join("sync.trace.json");
    let output = sandbox
        .command_in(&project, &["--json", "--offline", "sync"])
        .env("FETCHLOOM_TRACE", &trace)
        .output()?;
    assert!(output.status.success(), "{}", text(&output.stdout)?);
    let events: Vec<serde_json::Value> = serde_json::from_slice(&fs::read(&trace)?)?;
    let plans = events
        .iter()
        .filter(|event| event["ph"] == "B" && event["name"] == "plan")
        .count();
    assert_eq!(plans, 1);
    assert_eq!(fs::read(project.join("data/iris/iris.csv"))?, IRIS);
    assert_eq!(json(&output)?["work"]["requests"], 0);
    Ok(())
}

/// a folder this test cannot write stands in for a full disk.
#[cfg(unix)]
#[test]
fn a_sync_that_cannot_save_what_it_placed_names_the_file() -> Result {
    use std::os::unix::fs::PermissionsExt;
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    delete(&sandbox.work().join("data/iris/iris.csv"))?;
    let own = sandbox.work().join(".fetchloom");
    fs::set_permissions(&own, fs::Permissions::from_mode(0o555))?;
    // a user who may write anywhere, such as root, cannot show this
    if fs::write(own.join("probe"), b"").is_ok() {
        fs::remove_file(own.join("probe"))?;
        fs::set_permissions(&own, fs::Permissions::from_mode(0o755))?;
        return crate::support::skipped("unprivileged", "root ignores file permissions");
    }
    let output = sandbox.run(&["sync"]);
    fs::set_permissions(&own, fs::Permissions::from_mode(0o755))?;
    let output = output?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(50), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "error: could not save the list of placed files in {}: permission was denied",
            own.join("state").display()
        )),
        "{stderr}"
    );
    Ok(())
}

/// the owner record only tells a waiting command who holds the project, and the state here would
/// only note files hashed as unchanged. an unwritable folder stands in for a full disk.
#[cfg(unix)]
#[test]
fn a_sync_that_cannot_write_the_owner_record_still_works() -> Result {
    use std::os::unix::fs::PermissionsExt;
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let own = sandbox.work().join(".fetchloom");
    // the state as new as the file it records, as a coarse clock leaves them, so sync hashes the
    // file and would settle it
    let placed = fs::metadata(sandbox.work().join("data/iris/iris.csv"))?.modified()?;
    fs::File::options()
        .write(true)
        .open(own.join("state"))?
        .set_times(fs::FileTimes::new().set_modified(placed))?;
    fs::set_permissions(&own, fs::Permissions::from_mode(0o555))?;
    // a user who may write anywhere, such as root, cannot show this
    if fs::write(own.join("probe"), b"").is_ok() {
        fs::remove_file(own.join("probe"))?;
        fs::set_permissions(&own, fs::Permissions::from_mode(0o755))?;
        return crate::support::skipped("unprivileged", "root ignores file permissions");
    }
    let output = sandbox.run(&["sync"]);
    let blocked = sandbox.run(&["--json", "sync"]);
    fs::set_permissions(&own, fs::Permissions::from_mode(0o755))?;
    let (output, blocked) = (output?, blocked?);
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert!(stderr.contains("nothing to do"), "{stderr}");
    assert_eq!(blocked.status.code(), Some(0), "{}", text(&blocked.stdout)?);
    let left: Vec<String> = fs::read_dir(&own)?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
        .collect::<std::io::Result<_>>()?;
    assert!(
        !left.iter().any(|name| name.starts_with("owner")),
        "{left:?}"
    );
    Ok(())
}

/// naming what was pinned makes a typo in data.toml that pins an unrelated record stand out.
#[test]
fn a_first_pin_by_lock_or_sync_gets_a_line_of_its_own() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let manifest = sandbox.work().join("data.toml");
    for (command, name) in [("lock", "cows"), ("sync", "hens")] {
        let other = Server::start(
            &format!("/files/{name}.csv"),
            vec![file(b"cow\nbess\n", "\"c1\"")],
        )?;
        sandbox.allow(&other.url);
        let updated = format!(
            "{}\n[datasets.{name}]\nref = \"{}\"\n",
            fs::read_to_string(&manifest)?,
            other.url
        );
        fs::write(&manifest, updated)?;
        let output = sandbox.run(&[command])?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let line = format!(
            "     Pinned {name}, new in data.lock: {} · 1 file · 9 B\n",
            other.url
        );
        assert!(stderr.contains(&line), "{command}: {stderr}");
        assert!(
            !stderr.contains(&format!("Locked {name}")),
            "{command}: {stderr}"
        );
    }
    Ok(())
}

/// the sync here writes neither data.lock nor data/ until every file is in.
#[cfg(unix)]
#[test]
fn a_stopped_sync_says_so_in_a_plain_line() -> Result {
    let sandbox = Sandbox::new()?;
    let slow = Server::held_file("/files/cows.csv")?;
    sandbox.allow(&slow.url);
    fs::write(
        sandbox.work().join("data.toml"),
        format!("[datasets.cows]\nref = \"{}\"\n", slow.url),
    )?;
    let running = Running::start(&mut sandbox.command(&["sync"]))?;
    wait_until(
        "bytes to arrive",
        || Ok(partial_bytes(&sandbox.cache()) > 0),
    )?;
    running.interrupt()?;
    let output = running.finish()?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(130), "{stderr}");
    let kept = told_a_stop(
        &stderr,
        "    Stopped while talking to 127.0.0.1, so nothing changed",
    )?;
    assert!(kept.starts_with("            the "), "{stderr}");
    assert!(!sandbox.work().join("data.lock").exists(), "{stderr}");
    Ok(())
}

/// a scheduler sends a SIGTERM to a job it ends, and `--json` still gets its one document.
#[cfg(unix)]
#[test]
fn a_sigterm_stops_a_sync_as_a_first_ctrl_c_does() -> Result {
    for args in [&["sync"][..], &["--json", "sync"]] {
        let sandbox = Sandbox::new()?;
        let slow = Server::held_file("/files/cows.csv")?;
        sandbox.allow(&slow.url);
        fs::write(
            sandbox.work().join("data.toml"),
            format!("[datasets.cows]\nref = \"{}\"\n", slow.url),
        )?;
        let running = Running::start(&mut sandbox.command(args))?;
        wait_until(
            "bytes to arrive",
            || Ok(partial_bytes(&sandbox.cache()) > 0),
        )?;
        running.signal("-TERM")?;
        let output = running.finish()?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(130), "{args:?}: {stderr}");
        if args[0] == "--json" {
            let document = json(&output)?;
            assert_eq!(document["errors"][0]["kind"], "interrupted", "{document}");
            assert_eq!(
                document["errors"][0]["message"],
                "stopped by a SIGTERM while talking to 127.0.0.1, so nothing changed",
                "{document}"
            );
        } else {
            let told: Vec<&str> = stderr.lines().collect();
            for line in [
                "   Stopping (a second SIGTERM quits at once)",
                "    Stopped by a SIGTERM while talking to 127.0.0.1, so nothing changed",
            ] {
                assert!(told.contains(&line), "{line:?} in\n{stderr}");
            }
            assert!(!stderr.contains("error:"), "{stderr}");
        }
        assert!(!sandbox.work().join("data.lock").exists(), "{args:?}");
    }
    Ok(())
}

/// a sync places files only once all are in the cache, so a fresh clone's stop changes nothing.
#[cfg(unix)]
#[test]
fn a_sync_stopped_while_it_downloads_pinned_files_says_nothing_changed() -> Result {
    let sandbox = Sandbox::new()?;
    let body: Vec<u8> = (0..1u32 << 20).map(|n| (n % 251) as u8).collect();
    let site = crate::support::Ranged::start("/files/cows.csv", body, 0)?;
    sandbox.allow(&site.url);
    let work = sandbox.work();
    fs::write(
        work.join("data.toml"),
        format!("[datasets.cows]\nref = \"{}\"\n", site.url),
    )?;
    let locked = sandbox.run(&["lock"])?;
    assert!(locked.status.success(), "{}", text(&locked.stderr)?);
    let lock = fs::read_to_string(work.join("data.lock"))?;
    site.pace(64 * 1024);
    let asked = site.requests().len();
    // a cache without the file, as on another machine
    let cache = sandbox.folder("another cache")?;
    let mut sync = sandbox.command(&["sync"]);
    sync.env("FETCHLOOM_CACHE", &cache);
    let running = Running::start(&mut sync)?;
    // the paced answer takes 16 s, so a stop once the sync asks for it lands mid-download; its
    // first bytes reach the disk only with a whole write batch, seconds in
    wait_until("the sync to ask for the file", || {
        Ok(site.requests().len() > asked)
    })?;
    running.interrupt()?;
    let output = running.finish()?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(130), "{stderr}");
    told_a_stop_kept_or_not(
        &stderr,
        "    Stopped while talking to 127.0.0.1, so nothing changed",
    )?;
    assert_eq!(fs::read_to_string(work.join("data.lock"))?, lock);
    assert!(!work.join("data/cows").exists(), "{stderr}");
    Ok(())
}

/// the sync asks only after it brings data.lock in line with data.toml, which may write it.
#[cfg(target_os = "linux")]
#[test]
fn a_cancelled_download_of_a_sync_says_nothing_changed_only_when_so() -> Result {
    let sandbox = Sandbox::new()?;
    let work = sandbox.work();
    let large = Server::start("/files/huge.bin", vec![file(b"eleven byte", "\"h\"")])?;
    let cows = Server::start("/files/cows.csv", vec![file(b"cow\n", "\"c\"")])?;
    for (server, name) in [(&large, "huge"), (&cows, "cows")] {
        sandbox.allow(&server.url);
        let output = sandbox.run(&["add", &server.url, "--as", name])?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    }
    // data.lock now pins 2 GiB of other bytes for the file, which the cache does not hold, so
    // placing it again asks first
    let pinned = fs::read_to_string(work.join("data.lock"))?;
    let grown = pinned
        .replace("size = 11,", "size = 2147483648,")
        .replace(&sha256_hex(b"eleven byte"), &sha256_hex(b"two gibibytes"));
    assert_eq!(grown.matches("2147483648").count(), 1, "{grown}");
    assert!(grown.contains(&sha256_hex(b"two gibibytes")), "{grown}");
    fs::write(work.join("data.lock"), &grown)?;
    delete(&work.join("data/huge/huge.bin"))?;
    let mut sync = sandbox.command(&["sync"]);
    sync.env("FETCHLOOM_ASK_ABOVE", "1G");
    let question = "download 1 file (2.0 GiB)?";
    let Some((exit, screen)) = crate::support::typed(&work, &sync, "", question, "n\r")? else {
        return Ok(());
    };
    assert_eq!(exit, Some(1), "{screen}");
    assert!(
        screen.contains("  Cancelled the download of 1 file (2.0 GiB), so nothing changed\n"),
        "{screen}"
    );
    assert_eq!(fs::read_to_string(work.join("data.lock"))?, grown);
    // with cows gone from data.toml, the sync writes data.lock before it asks
    let manifest = fs::read_to_string(work.join("data.toml"))?;
    let kept: Vec<&str> = manifest
        .split("\n\n")
        .filter(|table| !table.starts_with("[datasets.cows]"))
        .collect();
    fs::write(work.join("data.toml"), kept.join("\n\n"))?;
    let Some((exit, screen)) = crate::support::typed(&work, &sync, "", question, "n\r")? else {
        return Ok(());
    };
    assert_eq!(exit, Some(1), "{screen}");
    assert!(
        screen.contains("  Cancelled the download of 1 file (2.0 GiB)\n"),
        "{screen}"
    );
    assert!(!screen.contains("nothing changed"), "{screen}");
    assert!(
        !fs::read_to_string(work.join("data.lock"))?.contains("cows"),
        "{screen}"
    );
    Ok(())
}

/// a job often syncs before it reads, on a checkout it may not write.
#[cfg(unix)]
#[test]
fn a_read_only_project_with_nothing_to_do_syncs() -> Result {
    if rustix::process::geteuid().is_root() {
        return crate::support::skipped("unprivileged", "root ignores file permissions");
    }
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    // a sync right after placing, as a fast machine or an image build runs it, finds file times
    // no older than its state's, so it hashes them before trusting them
    fs::File::options()
        .write(true)
        .open(sandbox.work().join(".fetchloom/state"))?
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_hours(24))?;
    let fresh = clone(&sandbox, "fresh")?;
    tree_writable(&sandbox.work(), false)?;
    tree_writable(&fresh, false)?;
    let settled = sandbox.run(&["--json", "sync"]);
    let locked = sandbox.run(&["sync", "--locked"]);
    let unsynced = sandbox.command_in(&fresh, &["--json", "sync"]).output();
    // a container's image may hold the cache read-only as well
    tree_writable(&sandbox.cache(), false)?;
    let sealed = sandbox.run(&["sync"]);
    tree_writable(&sandbox.cache(), true)?;
    tree_writable(&sandbox.work(), true)?;
    tree_writable(&fresh, true)?;
    let settled = settled?;
    assert_eq!(settled.status.code(), Some(0), "{}", text(&settled.stderr)?);
    let sealed = sealed?;
    assert_eq!(sealed.status.code(), Some(0), "{}", text(&sealed.stderr)?);
    let document = json(&settled)?;
    assert_eq!(document["result"]["lock_changed"], false);
    assert_eq!(document["result"]["placement"]["unchanged"], 1);
    let locked = locked?;
    assert_eq!(locked.status.code(), Some(0), "{}", text(&locked.stderr)?);
    assert!(
        text(&locked.stderr)?.contains("all pinned files are in place"),
        "{}",
        text(&locked.stderr)?
    );
    // a clone never synced would place files, so it needs the hold it cannot take
    let unsynced = unsynced?;
    assert_eq!(
        unsynced.status.code(),
        Some(50),
        "{}",
        text(&unsynced.stderr)?
    );
    assert_eq!(
        json(&unsynced)?["errors"][0]["message"],
        format!(
            "could not create {}: the project folder {} is read-only",
            fresh.join(".fetchloom").display(),
            fresh.display()
        )
    );
    Ok(())
}

/// a synced checkout that must place a file again, on a mount it may not write, names the folder
/// it cannot write, as one never synced does.
#[cfg(unix)]
#[test]
fn a_read_only_synced_project_that_must_write_names_its_folder() -> Result {
    if rustix::process::geteuid().is_root() {
        return crate::support::skipped("unprivileged", "root ignores file permissions");
    }
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let work = sandbox.work();
    delete(&work.join("data").join("iris").join("iris.csv"))?;
    tree_writable(&work, false)?;
    let output = sandbox.run(&["--json", "sync"]);
    tree_writable(&work, true)?;
    let output = output?;
    assert_eq!(output.status.code(), Some(50), "{}", text(&output.stderr)?);
    let error = &json(&output)?["errors"][0];
    assert_eq!(
        error["message"],
        format!(
            "could not lock the project with {}: the project folder {} is read-only",
            work.join(".fetchloom").join("lock").display(),
            work.display()
        ),
        "{error}"
    );
    assert_eq!(
        error["help"],
        "make that folder writable for you, then run `fetchloom --json sync` again"
    );
    Ok(())
}

/// each download fits on its own, so only their sum shows the shortfall.
#[test]
fn a_sync_the_cache_disk_cannot_hold_asks_once_before_downloading() -> Result {
    let sandbox = Sandbox::new()?;
    // two different files, as the cache keeps identical ones once
    let (one, two) = (vec![b'x'; 1024], vec![b'y'; 1024]);
    let first = Server::start("/one.bin", vec![file(&one, "\"a\""), file(&one, "\"a\"")])?;
    let second = Server::start("/two.bin", vec![file(&two, "\"b\""), file(&two, "\"b\"")])?;
    for server in [&first, &second] {
        let output = sandbox.run(&["add", &server.url])?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    }
    let fresh = clone(&sandbox, "fresh")?;
    let empty = sandbox.folder("empty-cache")?;
    let output = sandbox
        .command_in(&fresh, &["--json", "sync"])
        .env("FETCHLOOM_CACHE", &empty)
        .env("FETCHLOOM_TEST_FREE", "1500")
        .output()?;
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr)?);
    let document = json(&output)?;
    assert_eq!(document["errors"][0]["kind"], "unconfirmed");
    assert_eq!(
        document["errors"][0]["message"],
        format!(
            "this sync needs at least 2.0 KiB on the disk holding the cache at {}, which has 1.5 KiB free",
            empty.display()
        )
    );
    assert_eq!(document["work"]["bytes_down"], 0);
    assert!(!fresh.join("data").join("one").exists());
    Ok(())
}

/// `--yes` still checks the room, and says so when it may run short, but goes on: free space is
/// only an estimate on network disks and under quotas.
#[test]
fn a_sync_told_yes_warns_of_too_little_room_and_goes_on() -> Result {
    let sandbox = Sandbox::new()?;
    let (one, two) = (vec![b'x'; 1024], vec![b'y'; 1024]);
    let first = Server::start("/one.bin", vec![file(&one, "\"a\""), file(&one, "\"a\"")])?;
    let second = Server::start("/two.bin", vec![file(&two, "\"b\""), file(&two, "\"b\"")])?;
    for server in [&first, &second] {
        sandbox.allow(&server.url);
        let output = sandbox.run(&["add", &server.url])?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    }
    let fresh = clone(&sandbox, "fresh")?;
    let empty = sandbox.folder("empty-cache")?;
    let output = sandbox
        .command_in(&fresh, &["--json", "sync", "--yes"])
        .env("FETCHLOOM_CACHE", &empty)
        .env("FETCHLOOM_TEST_FREE", "1500")
        .output()?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    let document = json(&output)?;
    assert_eq!(
        crate::support::warning(&document, "space.short")["message"],
        format!(
            "this sync needs at least 2.0 KiB on the disk holding the cache at {}, which has 1.5 KiB free",
            empty.display()
        ),
        "{document}"
    );
    assert!(fresh.join("data").join("one").exists());
    Ok(())
}

/// a sync whose downloads take the cache past `cache_budget` is stopped like one short of room
/// when no one can answer, saying what frees room, and goes on with a warning under `--yes`.
/// `fetchloom cache` holds the cache's files against the budget.
#[test]
fn a_sync_past_the_cache_budget_stops_without_yes_and_warns_with_it() -> Result {
    let sandbox = Sandbox::new()?;
    let (one, two) = (vec![b'x'; 1024], vec![b'y'; 1024]);
    let first = Server::start("/one.bin", vec![file(&one, "\"a\""), file(&one, "\"a\"")])?;
    let second = Server::start("/two.bin", vec![file(&two, "\"b\""), file(&two, "\"b\"")])?;
    for server in [&first, &second] {
        sandbox.allow(&server.url);
        let output = sandbox.run(&["add", &server.url])?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    }
    let fresh = clone(&sandbox, "fresh")?;
    let cache = sandbox.folder("budget-cache")?;
    let run = |args: &[&str]| {
        sandbox
            .command_in(&fresh, args)
            .env("FETCHLOOM_CACHE", &cache)
            .env("FETCHLOOM_CACHE_BUDGET", "1.5K")
            .output()
    };
    let output = run(&["sync", "one"])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);

    let output = run(&["--json", "sync"])?;
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr)?);
    let document = json(&output)?;
    let error = &document["errors"][0];
    assert_eq!(error["kind"], "unconfirmed", "{document}");
    // the cache holds one as its disk stores it, in whole blocks, and two adds its bytes
    let message = error["message"].as_str().unwrap_or_default();
    assert!(
        message.starts_with("this sync would bring the cache to ")
            && message.ends_with(", past the 1.5 KiB cache_budget"),
        "{document}"
    );
    assert_eq!(
        error["details"],
        serde_json::json!([
            "`fetchloom cache gc` would free nothing now",
            "this project's largest datasets are one (1.0 KiB) and two (1.0 KiB)"
        ])
    );
    assert_eq!(document["work"]["bytes_down"], 0);
    assert!(!fresh.join("data").join("two").exists());
    // the variable wins over the settings file, so a budget it sets is raised there
    let help = error["help"].as_str().unwrap_or_default();
    assert!(
        help.contains(", or raise FETCHLOOM_CACHE_BUDGET, then "),
        "{help}"
    );
    let set = sandbox.run(&["settings", "set", "cache_budget", "1.5K"])?;
    assert_eq!(set.status.code(), Some(0), "{}", text(&set.stderr)?);
    let output = sandbox
        .command_in(&fresh, &["--json", "sync"])
        .env("FETCHLOOM_CACHE", &cache)
        .output()?;
    let document = json(&output)?;
    let help = document["errors"][0]["help"].as_str().unwrap_or_default();
    assert!(
        help.contains(", or raise the budget with `fetchloom settings set cache_budget <size>`"),
        "{document}"
    );

    let output = run(&["--json", "sync", "--yes"])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    let document = json(&output)?;
    let warned = crate::support::warning(&document, "cache.over_budget")["message"].to_string();
    assert!(
        warned.contains("this sync brings the cache to ")
            && warned.contains(", past the 1.5 KiB cache_budget"),
        "{document}"
    );
    assert!(fresh.join("data").join("two").exists());

    let info = json(&run(&["--json", "cache"])?)?;
    assert_eq!(info["result"]["budget"], 1536, "{info}");
    assert_eq!(info["result"]["bytes"], 2048, "{info}");
    // a disk stores each file in whole blocks, so the files take at least their bytes there
    if cfg!(unix) {
        assert!(info["result"]["on_disk"].as_u64() >= Some(2048), "{info}");
    }
    let told = text(&run(&["cache"])?.stderr)?;
    assert!(
        told.contains(" of 1.5 KiB used \u{b7} ")
            && told.contains(" past it, so a sync that downloads more asks first\n"),
        "{told}"
    );
    Ok(())
}

/// a sync that cannot get one dataset's files still places the datasets whose files are all on
/// this machine, of all or of those named, and its error names the one that waits; `--json` gives
/// both in its result too.
#[test]
fn a_sync_that_lacks_some_files_places_the_datasets_it_has_whole() -> Result {
    let sandbox = Sandbox::new()?;
    let (one, two) = (vec![b'x'; 1024], vec![b'y'; 1024]);
    let first = Server::start("/one.bin", vec![file(&one, "\"a\"")])?;
    let second = Server::start("/two.bin", vec![file(&two, "\"b\"")])?;
    for server in [&first, &second] {
        sandbox.allow(&server.url);
        let output = sandbox.run(&["add", &server.url])?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    }
    let hex = sha256_hex(&two);
    delete(
        &sandbox
            .cache()
            .join("objects")
            .join(&hex[..2])
            .join(&hex[2..]),
    )?;
    for (name, args) in [
        ("fresh", &["--json", "sync", "--offline"][..]),
        ("named", &["--json", "sync", "one", "two", "--offline"]),
    ] {
        let fresh = clone(&sandbox, name)?;
        let output = sandbox.command_in(&fresh, args).output()?;
        let document = json(&output)?;
        assert_eq!(output.status.code(), Some(20), "{document}");
        assert_eq!(
            document["errors"][0]["kind"], "offline.missing",
            "{document}"
        );
        assert_eq!(fs::read(fresh.join("data/one/one.bin"))?, one, "{document}");
        assert!(!fresh.join("data/two").exists(), "{document}");
        let details = document["errors"][0]["details"].to_string();
        assert!(
            details.contains("placed one, whose files are all on this machine")
                && details.contains("two waits for files this run could not get"),
            "{document}"
        );
        let result = &document["result"];
        assert_eq!(result["datasets"], serde_json::json!(["one"]), "{document}");
        assert_eq!(result["waiting"], serde_json::json!(["two"]), "{document}");
        assert_eq!(result["placement"]["placed"], 1, "{document}");
    }
    Ok(())
}

/// a partial sync whose placing of the datasets the cache holds whole fails too says so beside the
/// error that stopped the run, so the second failure is not a surprise of the next run.
#[cfg(unix)]
#[test]
fn a_partial_sync_names_a_dataset_it_could_not_place_whole() -> Result {
    use std::os::unix::fs::PermissionsExt;
    if rustix::process::geteuid().is_root() {
        return crate::support::skipped("unprivileged", "root ignores folder permissions");
    }
    let sandbox = Sandbox::new()?;
    let (one, two) = (vec![b'x'; 1024], vec![b'y'; 1024]);
    let first = Server::start("/one.bin", vec![file(&one, "\"a\"")])?;
    let second = Server::start("/two.bin", vec![file(&two, "\"b\"")])?;
    for server in [&first, &second] {
        sandbox.allow(&server.url);
        let output = sandbox.run(&["add", &server.url])?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    }
    let hex = sha256_hex(&two);
    delete(
        &sandbox
            .cache()
            .join("objects")
            .join(&hex[..2])
            .join(&hex[2..]),
    )?;
    let fresh = clone(&sandbox, "fresh")?;
    let refusing = fresh.join("data").join("one");
    fs::create_dir_all(&refusing)?;
    fs::set_permissions(&refusing, fs::Permissions::from_mode(0o555))?;
    let output = sandbox
        .command_in(&fresh, &["--json", "sync", "--offline"])
        .output();
    fs::set_permissions(&refusing, fs::Permissions::from_mode(0o755))?;
    let document = json(&output?)?;
    assert_eq!(
        document["errors"][0]["kind"], "offline.missing",
        "{document}"
    );
    let details = document["errors"][0]["details"].to_string();
    assert!(
        details.contains("could not place the datasets this machine has whole either")
            && details.contains("one.bin"),
        "{document}"
    );
    Ok(())
}

/// the datasets a partial sync places whole come from the data folder as `--verify` checked it,
/// so a copy whose bytes changed under the same size and time is put back there too.
#[test]
fn a_partial_sync_puts_back_what_verify_found_changed() -> Result {
    let sandbox = Sandbox::new()?;
    let one = Server::start("/one.csv", vec![file(b"one\n", "\"o\"")])?;
    let two = Server::start("/two.csv", vec![file(b"two\n", "\"t\"")])?;
    for server in [&one, &two] {
        sandbox.allow(&server.url);
    }
    fs::write(
        sandbox.work().join("data.toml"),
        format!(
            "[datasets.one]\nref = \"{}\"\ncopy = true\n\n[datasets.two]\nref = \"{}\"\ncopy = true\n",
            one.url, two.url
        ),
    )?;
    let synced = sandbox.run(&["sync"])?;
    assert_eq!(synced.status.code(), Some(0), "{}", text(&synced.stderr)?);
    let state = sandbox.work().join(".fetchloom").join("state");
    let placed = sandbox.work().join("data/one/one.csv");
    let time = fs::metadata(&placed)?.modified()?;
    // fat and exfat can give the state the time of the files written just before it. a sync then
    // hashes them, and calls a change it finds an edit, which stays; a sync a tick later settles
    // them, writing the state again, after which only --verify reads them
    fs::File::options()
        .write(true)
        .open(&state)?
        .set_modified(time)?;
    sandbox.wait_for_a_later_time(time)?;
    let settled = sandbox.run(&["sync"])?;
    assert_eq!(settled.status.code(), Some(0), "{}", text(&settled.stderr)?);
    fs::write(&placed, b"ONE\n")?;
    fs::File::options()
        .write(true)
        .open(&placed)?
        .set_modified(time)?;
    // two waits: neither its file nor its bytes are on this machine
    delete(&sandbox.work().join("data/two/two.csv"))?;
    let hex = sha256_hex(b"two\n");
    delete(
        &sandbox
            .cache()
            .join("objects")
            .join(&hex[..2])
            .join(&hex[2..]),
    )?;

    let output = sandbox.run(&["--json", "sync", "--verify", "--offline"])?;
    let document = json(&output)?;
    assert_eq!(output.status.code(), Some(20), "{document}");
    assert_eq!(
        document["result"]["waiting"],
        serde_json::json!(["two"]),
        "{document}"
    );
    assert_eq!(fs::read(&placed)?, b"one\n", "{document}");
    assert_eq!(
        document["result"]["placement"]["restored"],
        serde_json::json!(["data/one/one.csv"]),
        "{document}"
    );
    Ok(())
}

/// a sync while big waits leaves the project unsettled, so once big's list is back with data.lock
/// as it was, as pulling the commit that adds data.lock.d brings it, status finds big missing and
/// the next sync places it.
#[test]
fn a_list_that_comes_back_is_placed_by_the_next_sync() -> Result {
    let sandbox = Sandbox::new()?;
    let (clone, part) = clone_without_big(&sandbox)?;
    let synced = listing_in(&sandbox, &clone, &["sync"])?;
    assert_eq!(synced.status.code(), Some(0), "{}", text(&synced.stderr)?);
    let lock = fs::read(clone.join("data.lock"))?;
    fs::copy(sandbox.work().join(&part), clone.join(&part))?;
    let checked = listing_in(&sandbox, &clone, &["status", "--check"])?;
    assert_eq!(checked.status.code(), Some(1), "{}", text(&checked.stdout)?);
    let synced = listing_in(&sandbox, &clone, &["sync"])?;
    let stderr = text(&synced.stderr)?;
    assert_eq!(synced.status.code(), Some(0), "{stderr}");
    assert_eq!(
        fs::read(clone.join("data/big/a.csv"))?,
        b"a.csv",
        "{stderr}"
    );
    assert_eq!(fs::read(clone.join("data.lock"))?, lock);
    let checked = listing_in(&sandbox, &clone, &["status", "--check"])?;
    assert_eq!(checked.status.code(), Some(0), "{}", text(&checked.stdout)?);
    Ok(())
}

/// a sync that cannot get one dataset's files while big waits for its list places small alone:
/// its error never counts big as placed, and it warns that big waits for its list.
#[test]
fn a_partial_sync_never_counts_a_waiting_dataset_as_placed() -> Result {
    let sandbox = Sandbox::new()?;
    let two = vec![b'y'; 1024];
    let server = Server::start("/two.bin", vec![file(&two, "\"b\"")])?;
    sandbox.allow(&server.url);
    let added = listing_in(&sandbox, &sandbox.work(), &["add", &server.url])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let (clone, _) = clone_without_big(&sandbox)?;
    delete(&crate::support::object(&sandbox.cache(), &two))?;
    let output = listing_in(&sandbox, &clone, &["--json", "sync", "--offline"])?;
    let document = json(&output)?;
    assert_eq!(output.status.code(), Some(20), "{document}");
    let details = document["errors"][0]["details"].to_string();
    assert!(
        details.contains("placed small, whose files are all on this machine")
            && details.contains("two waits for files this run could not get"),
        "{document}"
    );
    let result = &document["result"];
    assert_eq!(
        result["datasets"],
        serde_json::json!(["small"]),
        "{document}"
    );
    assert_eq!(result["waiting"], serde_json::json!(["two"]), "{document}");
    assert!(
        crate::support::warned(&document)
            .iter()
            .any(|warning| warning
                .contains("the file list of big, which is not there, so big waits for it")),
        "{document}"
    );
    assert_eq!(fs::read(clone.join("data/small/c.csv"))?, b"c.csv");
    assert!(!clone.join("data/big").exists());
    Ok(())
}

/// a sync's closing line counts only the datasets it placed and names big, which waits for its
/// file list, and the next sync never calls every pinned file in place.
#[test]
fn a_sync_names_the_dataset_that_waits_in_its_closing_line() -> Result {
    let sandbox = Sandbox::new()?;
    let (clone, _) = clone_without_big(&sandbox)?;
    let first = listing_in(&sandbox, &clone, &["sync"])?;
    let stderr = text(&first.stderr)?;
    assert_eq!(first.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains("Synced 1 dataset into data · big waits for its file list\n"),
        "{stderr}"
    );
    let again = listing_in(&sandbox, &clone, &["sync"])?;
    let stderr = text(&again.stderr)?;
    assert_eq!(again.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains(
            "Ok all pinned files but big's are in place by size and time, nothing to do\n"
        ),
        "{stderr}"
    );
    Ok(())
}

/// big, waiting for its list, taken out of data.toml by hand: status says the next sync takes it
/// out of data.lock, as for any dataset data.toml no longer has, and that sync does, so no later
/// run warns that it waits.
#[test]
fn a_waiting_dataset_taken_out_of_data_toml_goes_at_the_next_sync() -> Result {
    let sandbox = Sandbox::new()?;
    let (clone, _) = clone_without_big(&sandbox)?;
    let synced = listing_in(&sandbox, &clone, &["sync"])?;
    assert_eq!(synced.status.code(), Some(0), "{}", text(&synced.stderr)?);
    let manifest = clone.join("data.toml");
    let kept: String = fs::read_to_string(&manifest)?
        .split_inclusive("\n\n")
        .filter(|table| !table.contains("[datasets.big]"))
        .collect();
    assert!(kept.contains("[datasets.small]"), "{kept}");
    fs::write(&manifest, kept)?;
    let status = listing_in(&sandbox, &clone, &["--json", "status"])?;
    let document = json(&status)?;
    assert_eq!(
        document["result"]["removed"],
        serde_json::json!(["big"]),
        "{document}"
    );
    let status = listing_in(&sandbox, &clone, &["status"])?;
    let shown = text(&status.stdout)?;
    assert!(
        shown.contains(
            "Removed big · not in data.toml, so `fetchloom sync` takes it out of data.lock"
        ),
        "{shown}"
    );
    let synced = listing_in(&sandbox, &clone, &["sync"])?;
    let stderr = text(&synced.stderr)?;
    assert_eq!(synced.status.code(), Some(0), "{stderr}");
    assert!(stderr.contains("Removed big from data.lock"), "{stderr}");
    assert!(!fs::read_to_string(clone.join("data.lock"))?.contains("name = \"big\""));
    let again = listing_in(&sandbox, &clone, &["sync"])?;
    let stderr = text(&again.stderr)?;
    assert!(!stderr.contains("waits"), "{stderr}");
    let checked = listing_in(&sandbox, &clone, &["status", "--check"])?;
    assert_eq!(checked.status.code(), Some(0), "{}", text(&checked.stdout)?);
    Ok(())
}

/// the one part of data.lock's file list in the project at `work`.
fn list_part(work: &std::path::Path) -> Result<std::path::PathBuf> {
    let parts: Vec<std::path::PathBuf> = fs::read_dir(work.join("data.lock.d"))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<_>>()?;
    assert_eq!(parts.len(), 1, "{parts:?}");
    Ok(parts[0].clone())
}

/// a settled project's sync tries the settled shortcut with data.lock's text before it parses
/// data.lock. it finds every change and ends as a sync that parsed data.lock first ends, with the
/// same exit code, what it tells and the files it leaves. the cases are nothing changed, a placed
/// file replaced by the person's own or deleted, data.lock edited, its file list gone or changed,
/// and fewer files allowed than the list holds.
#[test]
fn a_settled_sync_finds_every_change_before_reading_data_lock() -> Result {
    const SEPALS: &[u8] = b"length,width\n5.1,3.5\n";
    const RED: &[u8] = b"length\n1.4\n";
    const BLUE: &[u8] = b"length\n1.9\n";
    const NOTHING: &str =
        "         Ok all pinned files are in place by size and time, nothing to do\n";
    let cases: [(&str, Change, &str, Option<i32>, &str); 7] = [
        ("nothing", |_| Ok(()), "", Some(0), NOTHING),
        (
            "an edit",
            |work| {
                let sepals = work.join("data/flowers/sepals.csv");
                delete(&sepals)?;
                Ok(fs::write(sepals, b"mine\n")?)
            },
            "",
            Some(0),
            "warning: data/flowers/sepals.csv has changed, so it stays\n  help: keep your version as a file or dataset of your own, or set copy = true for flowers in data.toml to edit its files in place; `fetchloom sync --force` discards your edit\n     Synced 1 dataset into data, 1 file left unchanged; see the warnings above\n",
        ),
        (
            "a deletion",
            |work| delete(&work.join("data/flowers/petals/red.csv")),
            "",
            Some(0),
            "    Placing 1 file\n     Placed data/flowers · 1 file\n   Put back data/flowers/petals/red.csv, which was deleted or moved, since data.lock pins it\n  hint: to leave a file out for good, run `fetchloom exclude data/flowers/petals/red.csv`\n     Synced 1 dataset into data\n",
        ),
        (
            "data.lock",
            |work| {
                let lock = fs::read_to_string(work.join("data.lock"))?;
                let edited = lock.replacen("locked = \"20", "locked = \"19", 1);
                Ok(fs::write(work.join("data.lock"), edited)?)
            },
            "",
            Some(0),
            NOTHING,
        ),
        (
            "a list gone",
            |work| delete(&list_part(work)?),
            "",
            Some(0),
            "warning: data.lock names data.lock.d/flowers.69f00dbc65e5.tsv.zst, the file list of flowers, which is not there, so flowers waits for it\n  help: where flowers was pinned, run `git add data.lock.d` and commit, then pull that commit here. a part deleted here comes back with `git checkout -- data.lock.d`\n         Ok all pinned files but flowers's are in place by size and time, nothing to do\n",
        ),
        (
            "a list changed",
            |work| {
                let part = list_part(work)?;
                delete(&part)?;
                let text = "path\tsize\tsha256\tmd5\turl\tunpacks_to\n";
                Ok(fs::write(part, zstd::encode_all(text.as_bytes(), 3)?)?)
            },
            "",
            Some(50),
            "error: the file list of flowers in data.lock.d is not the one data.lock records\n  help: restore data.lock and data.lock.d from git, or delete data.lock and run `fetchloom lock`, which resolves every dataset again and may pin newer data\n",
        ),
        (
            "fewer files allowed",
            |_| Ok(()),
            "2",
            Some(50),
            "error: data.lock lists 3 files in flowers, more than the 2 this run lists for one dataset\n  help: raise the limit with `fetchloom settings set most_files <count>` or FETCHLOOM_MOST_FILES; each listed file takes about 2 KiB of memory\n",
        ),
    ];
    for (case, change, most, code, told) in cases {
        let sandbox = Sandbox::new()?;
        let folder = sandbox.folder("flowers")?;
        fs::create_dir_all(folder.join("petals"))?;
        fs::write(folder.join("sepals.csv"), SEPALS)?;
        fs::write(folder.join("petals/red.csv"), RED)?;
        fs::write(folder.join("petals/blue.csv"), BLUE)?;
        let added = sandbox
            .command(&["add", "../flowers"])
            .env("FETCHLOOM_TEST_INLINE", "1")
            .output()?;
        assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
        let settled = sandbox.run(&["sync"])?;
        assert_eq!(settled.status.code(), Some(0), "{}", text(&settled.stderr)?);
        let work = sandbox.work();
        change(&work)?;
        let mut command = sandbox.command(&["sync"]);
        if !most.is_empty() {
            command.env("FETCHLOOM_MOST_FILES", most);
        }
        let output = command.output()?;
        let said =
            ways_left_out(&text(&output.stderr)?).replace(&work.display().to_string(), "<work>");
        assert_eq!(output.status.code(), code, "{case}: {said}");
        assert_eq!(said, told, "{case}");
        let placed: Vec<Vec<u8>> = ["sepals.csv", "petals/red.csv", "petals/blue.csv"]
            .iter()
            .map(|file| fs::read(work.join("data/flowers").join(file)).unwrap_or_default())
            .collect();
        let sepals: &[u8] = if case == "an edit" { b"mine\n" } else { SEPALS };
        assert_eq!(placed, [sepals, RED, BLUE], "{case}");
    }
    Ok(())
}

/// a settled project's sync with nothing changed builds none of its pins, so it answers in a
/// container whose memory would not hold them, as a status there would not, though it holds the
/// state it reads; once a file changed, the sync reads its pins and the container refuses it
/// before it reads them, as before: files listed in data.lock itself and in data.lock.d.
#[test]
fn a_settled_sync_answers_in_a_container_too_small_for_its_pins() -> Result {
    for inline in ["", "1"] {
        let sandbox = Sandbox::new()?;
        let folder = sandbox.folder("parts")?;
        for name in ["a.csv", "b.csv", "c.csv"] {
            fs::write(folder.join(name), name)?;
        }
        let mut add = sandbox.command(&["add", "../parts"]);
        if !inline.is_empty() {
            add.env("FETCHLOOM_TEST_INLINE", inline);
        }
        let added = add.output()?;
        assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
        let settled = sandbox.run(&["sync"])?;
        assert_eq!(settled.status.code(), Some(0), "{}", text(&settled.stderr)?);
        let work = sandbox.work();
        assert_eq!(work.join("data.lock.d").exists(), !inline.is_empty());
        // past the 12 MiB a state's read takes beside its records, short of the base the pins need
        let small = |args: &[&str]| {
            sandbox
                .command(args)
                .env("FETCHLOOM_TEST_ROOM", (14_u64 << 20).to_string())
                .output()
        };
        let answered = small(&["sync"])?;
        let told = text(&answered.stderr)?;
        assert_eq!(answered.status.code(), Some(0), "{inline}: {told}");
        assert!(told.contains("nothing to do"), "{inline}: {told}");
        delete(&work.join("data/parts/b.csv"))?;
        let refused = small(&["--json", "sync"])?;
        let document = json(&refused)?;
        assert_eq!(refused.status.code(), Some(50), "{inline}: {document}");
        let error = &document["errors"][0];
        assert_eq!(error["kind"], "local.io", "{inline}: {document}");
        let message = error["message"].as_str().unwrap_or_default();
        assert!(
            message.contains("3 files") && message.contains("14.0 MiB this container leaves"),
            "{inline}: {message}"
        );
        assert!(!work.join("data/parts/b.csv").exists(), "{inline}");
    }
    Ok(())
}

/// a sync of a settled project whose data folder is gone reads the state before data.lock's files,
/// which the shortcut leaves uncounted, so a container too small for the state refuses it before
/// it reads it, naming the state, rather than being ended partway through the read: a state as
/// written, and one whose header no longer says where its records end, which is read whole.
#[test]
fn a_sync_whose_data_folder_is_gone_weighs_the_state_before_reading_it() -> Result {
    for unset in [false, true] {
        let sandbox = Sandbox::new()?;
        let folder = sandbox.folder("parts")?;
        for row in 0..200 {
            fs::write(folder.join(format!("{row:03}.csv")), format!("{row}\n"))?;
        }
        ok(&sandbox.run(&["add", "../parts"])?)?;
        ok(&sandbox.run(&["sync"])?)?;
        let work = sandbox.work();
        let state = work.join(".fetchloom").join("state");
        let mut bytes = fs::read(&state)?;
        if unset {
            // the 20 bytes after `{"version":3,"at":` say where the records end
            bytes[18..38].copy_from_slice(b"0                   ");
            fs::write(&state, &bytes)?;
        }
        delete_folder(&work.join("data"))?;
        // the 12 MiB a state's read takes beside it and twice the state hold data.toml and
        // data.lock, but not the state's read, and not the base data.lock's files need
        let room = (12 << 20) + 2 * bytes.len();
        let refused = sandbox
            .command(&["--json", "sync"])
            .env("FETCHLOOM_TEST_ROOM", room.to_string())
            .output()?;
        let document = json(&refused)?;
        assert_eq!(refused.status.code(), Some(50), "{unset}: {document}");
        let error = &document["errors"][0];
        assert_eq!(error["kind"], "local.io", "{unset}: {document}");
        let message = error["message"].as_str().unwrap_or_default();
        assert!(
            message.starts_with("reading this project's .fetchloom/state")
                && message.contains("this container leaves fetchloom"),
            "{unset}: {message}"
        );
        let help = error["help"].as_str().unwrap_or_default();
        assert!(
            help.starts_with("raise the container's memory limit by"),
            "{unset}: {help}"
        );
        assert!(!work.join("data").exists(), "{unset}");
    }
    Ok(())
}

/// a sync of named datasets that pinned anew says to commit only once data.lock answers every
/// entry: one it left whose entry changed since its pin is named, with the command that pins it,
/// since a clone of that commit would find data.lock behind data.toml.
#[cfg(target_os = "linux")]
#[test]
fn a_named_sync_names_the_entries_it_left_behind_before_a_commit() -> Result {
    let sandbox = Sandbox::new()?;
    let routes = crate::support::three_files()?;
    for name in ["alpha", "beta"] {
        add_ok(&sandbox, &format!("{}/{name}.csv", routes.url))?;
    }
    let manifest = sandbox.work().join("data.toml");
    let mut text = fs::read_to_string(&manifest)?;
    for name in ["alpha", "beta"] {
        let entry = format!("ref = \"{}/{name}.csv\"\n", routes.url);
        text = text.replace(&entry, &format!("{entry}extract = false\n"));
    }
    fs::write(&manifest, text)?;
    let Some(screen) = sandbox.on_a_terminal(&["sync", "alpha"])? else {
        return Ok(());
    };
    assert!(
        screen.contains(
            "next: run `fetchloom lock`, which pins beta as data.toml asks, then commit data.toml and data.lock, so other clones use these pins"
        ),
        "{screen}"
    );
    let Some(screen) = sandbox.on_a_terminal(&["sync", "beta"])? else {
        return Ok(());
    };
    assert!(
        screen.contains("next: commit data.toml and data.lock, so other clones use these pins"),
        "{screen}"
    );
    Ok(())
}

/// a named sync tells what it left behind from the lock it wrote, never from data.lock read
/// again: a lock grown past what the run may read, its container's room set for a small one,
/// still names the entry left behind, and one data.toml dropped is told as removed.
#[cfg(target_os = "linux")]
#[test]
fn a_named_sync_that_grows_its_lock_names_what_it_left_behind() -> Result {
    use std::fmt::Write as _;
    let sandbox = Sandbox::new()?;
    let mut routes: Vec<(String, Vec<crate::support::Part>)> = ["alpha", "beta", "core"]
        .map(|name| (format!("/{name}.csv"), file(name.as_bytes(), "\"1\"")))
        .into();
    let mut sums = String::new();
    for at in 0..200 {
        let body = format!("{at}\n");
        let _ = writeln!(sums, "{}  part/{at:03}.csv", sha256_hex(body.as_bytes()));
        routes.push((
            format!("/big/part/{at:03}.csv"),
            file(body.as_bytes(), "\"1\""),
        ));
    }
    routes.push(("/big/SHA256SUMS".to_owned(), file(sums.as_bytes(), "\"1\"")));
    let server = Routes::start(routes)?;
    for name in ["alpha", "beta", "core"] {
        add_ok(&sandbox, &format!("{}/{name}.csv", server.url))?;
    }
    let manifest = sandbox.work().join("data.toml");
    let entry = |name: &str| format!("ref = \"{}/{name}.csv\"\n", server.url);
    let text = fs::read_to_string(&manifest)?
        .replace(
            &entry("alpha"),
            &format!("ref = \"list:{}/big/SHA256SUMS\"\n", server.url),
        )
        .replace(
            &entry("beta"),
            &format!("{}extract = false\n", entry("beta")),
        );
    let core = text.find("[datasets.core]").ok_or("no core entry")?;
    let text = format!(
        "{}{}",
        &text[..core],
        text[core..].replacen(&entry("core"), "", 1)
    )
    .replace("[datasets.core]\n", "");
    fs::write(&manifest, text)?;
    // room for the two pins data.lock holds and data.toml beside them, not for 200 more
    let base: u64 = if cfg!(target_env = "musl") {
        28 << 20
    } else {
        16 << 20
    };
    let mut sync = sandbox.command(&["sync", "alpha"]);
    sync.env("FETCHLOOM_TEST_ROOM", (base + (64 << 10)).to_string());
    let Some(screen) = sandbox.on_a_terminal_running(&sync)? else {
        return Ok(());
    };
    assert!(
        screen.contains(
            "next: run `fetchloom lock`, which pins beta and removes core as data.toml asks, then commit data.toml and data.lock, so other clones use these pins"
        ),
        "{screen}"
    );
    Ok(())
}
