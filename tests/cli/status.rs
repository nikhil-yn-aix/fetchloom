//! `status`: what differs from data.lock, as rows, as json and in each place a project may stand,
//! with the changed copies a sync keeps beside a dataset's files and none for the files an
//! operating system makes there.

use std::fs;
use std::io::Write as _;

use crate::support::{
    IRIS, MIRROR_IRIS, PATH, Result, Routes, Sandbox, Server, added, clone, delete, file,
    git_warnings, json, named_folder, ok, parts, sha256_hex, text, writable,
};

/// status rows that name a sync, as its hints do, name the project after a run given `-C`.
#[test]
fn status_rows_after_c_name_its_project() -> Result {
    let sandbox = Sandbox::new()?;
    let mut servers = Vec::new();
    for path in ["/a.csv", "/b.csv", "/c.csv"] {
        let server = Server::start(path, vec![file(path.as_bytes(), "\"v\"")])?;
        added(&sandbox, &server)?;
        servers.push(server);
    }
    let work = sandbox.work();
    // b leaves data.toml, so its row and its file's row each name a sync
    fs::write(
        work.join("data.toml"),
        format!(
            "[datasets.a]\nref = \"{}\"\n\n[datasets.c]\nref = \"{}\"\n",
            servers[0].url, servers[2].url
        ),
    )?;
    let elsewhere = sandbox.folder("elsewhere")?;
    let project = fs::canonicalize(&work)?;
    let typed = work.to_string_lossy();
    let output = sandbox
        .command_in(&elsewhere, &["-C", &typed, "status"])
        .output()?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    let rows = text(&output.stdout)?;
    assert_eq!(rows.lines().count(), 2, "{rows}");
    for row in rows.lines() {
        let named = named_folder(row, " sync`").ok_or_else(|| format!("no -C in {row}"))?;
        assert_eq!(fs::canonicalize(named)?, project, "{row}");
    }
    Ok(())
}

/// committing data.toml and data.lock alone, as `git commit -a` would, leaves the new list out.
#[test]
fn status_names_lists_git_does_not_have() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    sandbox.allow(&server.url);
    if crate::support::git_ok(&sandbox, &["init", "-q"])?.is_none() {
        return Ok(());
    }
    let listed = |args: &[&str]| {
        sandbox
            .command(args)
            .env("FETCHLOOM_TEST_INLINE", "0")
            .output()
    };
    let added = listed(&["add", &server.url])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    crate::support::git_ok(&sandbox, &["add", "data.toml", "data.lock"])?;
    crate::support::git_ok(&sandbox, &["commit", "-qm", "iris"])?;
    let [part] = parts(&sandbox)?.try_into().map_err(|_| "one list")?;

    let status = json(&sandbox.run(&["--json", "status"])?)?;
    assert_eq!(
        git_warnings(&status),
        [format!(
            "data.lock names {part}, which git does not have; run `git add data.lock.d`, then commit it with data.lock, since a clone without it cannot read data.lock"
        )]
    );
    crate::support::git_ok(&sandbox, &["add", "data.lock.d"])?;
    let status = json(&sandbox.run(&["--json", "status"])?)?;
    assert_eq!(git_warnings(&status), Vec::<String>::new());
    Ok(())
}

/// each row goes to stdout, where a pipe gets it, and the closing line and hints to stderr, so
/// `fetchloom status | grep Missing` finds what is missing. a file of the person's own in a
/// dataset's folder, which git never sees, is extra, a row and a difference like any other, and
/// a hint says why.
#[test]
fn status_lists_what_differs() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let folder = sandbox.work().join("data").join("iris");
    let clean = sandbox.run(&["status"])?;
    assert_eq!(
        text(&clean.stderr)?,
        "         Ok everything matches data.lock by size and time\n"
    );
    assert!(clean.stdout.is_empty(), "{}", text(&clean.stdout)?);
    // editors save by writing a new file in place of the old one
    delete(&folder.join("iris.csv"))?;
    fs::write(folder.join("iris.csv"), "mine")?;
    fs::write(folder.join("notes.txt"), "mine")?;
    let edited = sandbox.run(&["status"])?;
    assert_eq!(
        text(&edited.stdout)?,
        "     Edited data/iris/iris.csv\n      Extra data/iris/notes.txt\n"
    );
    let stderr = text(&edited.stderr)?;
    assert!(
        stderr.starts_with("      Found 2 differences from data.lock\n  hint: "),
        "{stderr}"
    );
    assert!(!stderr.contains("data/iris/iris.csv"), "{stderr}");
    delete(&folder.join("iris.csv"))?;
    let output = sandbox.run(&["status"])?;
    assert_eq!(output.status.code(), Some(0));
    let streams = format!(
        "stdout:\n{}stderr:\n{}",
        text(&output.stdout)?,
        text(&output.stderr)?
    );
    sandbox.filters().bind(|| insta::assert_snapshot!(streams));
    // the rows are the answer -q keeps; the closing line and hints are what it drops
    let quiet = sandbox.run(&["-q", "status"])?;
    assert_eq!(quiet.status.code(), Some(0));
    assert_eq!(
        text(&quiet.stdout)?,
        "    Missing data/iris/iris.csv\n      Extra data/iris/notes.txt\n"
    );
    assert_eq!(
        crate::support::without_copy_warning(&text(&quiet.stderr)?),
        ""
    );
    let document = json(&sandbox.run(&["--json", "status"])?)?;
    assert_eq!(document["result"]["missing"][0], "data/iris/iris.csv");
    assert_eq!(document["result"]["extra"][0], "data/iris/notes.txt");
    Ok(())
}

#[test]
fn status_creates_no_cache() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let unmade = sandbox.work().join("unmade-cache");
    let output = sandbox
        .command(&["status"])
        .env("FETCHLOOM_CACHE", &unmade)
        .output()?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    assert!(!unmade.exists());
    Ok(())
}

#[test]
fn fetchloom_alone_in_a_project_sums_up_its_status() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let inner = sandbox.work().join("data").join("iris");
    let calm = sandbox.command_in(&inner, &[]).output()?;
    assert_eq!(calm.status.code(), Some(0));
    assert!(calm.stdout.is_empty(), "{}", text(&calm.stdout)?);
    assert_eq!(
        text(&calm.stderr)?,
        "         Ok everything matches data.lock by size and time\n"
    );
    delete(&inner.join("iris.csv"))?;
    let missing = sandbox.run(&[])?;
    assert_eq!(
        text(&missing.stderr)?,
        "      Found 1 difference from data.lock\n  hint: `fetchloom sync` puts the pinned files in data/; `fetchloom status` lists them\n"
    );
    let document = json(&sandbox.run(&["--json"])?)?;
    assert_eq!(document["command"], "status");
    assert_eq!(document["result"]["missing"][0], "data/iris/iris.csv");
    Ok(())
}

/// in the home folder with no project below it, status never says to start a project there,
/// where add would ask first and take no for an answer: it says to make a folder for one.
#[test]
fn status_in_the_home_folder_starts_a_project_in_a_folder_of_its_own() -> Result {
    let sandbox = Sandbox::new()?;
    let home = sandbox.folder("home")?;
    let status = sandbox.command_in(&home, &["--json", "status"]).output()?;
    let document = json(&status)?;
    let help = document["errors"][0]["help"].as_str().unwrap_or_default();
    assert!(!help.contains("start a project here"), "{document}");
    assert!(help.contains("make a folder for it"), "{document}");
    Ok(())
}

#[test]
fn status_and_sync_explain_untracked_conflicts() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    fs::remove_file(sandbox.work().join(".fetchloom").join("state"))?;
    let placed = sandbox.work().join("data").join("iris").join("iris.csv");
    delete(&placed)?;
    fs::write(&placed, b"my work")?;
    let status = sandbox.run(&["status"])?;
    let stderr = text(&status.stderr)?;
    assert!(stderr.contains("fetchloom sync --force"), "{stderr}");
    let synced = sandbox.run(&["sync"])?;
    let stderr = text(&synced.stderr)?;
    assert!(stderr.contains("1 file left unchanged"), "{stderr}");
    assert!(
        !stderr.contains("all pinned files are in place"),
        "{stderr}"
    );
    assert_eq!(fs::read(placed)?, b"my work");
    Ok(())
}

#[test]
fn status_reports_datasets_removed_from_the_manifest() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let clone = clone(&sandbox, "removed")?;
    fs::write(clone.join("data.toml"), "[datasets]\n")?;
    let before = fs::read(clone.join("data.lock"))?;
    let output = sandbox.command_in(&clone, &["status"]).output()?;
    assert!(output.status.success());
    let stdout = text(&output.stdout)?;
    assert!(
        stdout.contains(
            "    Removed iris · not in data.toml, so `fetchloom sync` takes it out of data.lock\n"
        ),
        "{stdout}"
    );
    let stderr = text(&output.stderr)?;
    assert!(!stderr.contains("everything matches"), "{stderr}");
    let output = sandbox.command_in(&clone, &["--json", "status"]).output()?;
    let report = json(&output)?;
    assert_eq!(report["result"]["removed"], serde_json::json!(["iris"]));
    assert_eq!(report["result"]["unlocked"], serde_json::json!([]));
    assert_eq!(report["work"]["requests"], 0);
    let brief = sandbox.command_in(&clone, &[]).output()?;
    assert!(!text(&brief.stderr)?.contains("everything matches"));
    assert_eq!(fs::read(clone.join("data.lock"))?, before);
    Ok(())
}

/// a project whose data.lock pins 25 files in data/set/a, one each in data/set/b and c and 25 in
/// data/set/d, with only b's in place and a person's own files at d's paths, for status to list.
fn many_differences(sandbox: &Sandbox) -> Result {
    use std::fmt::Write as _;

    let mut lock = String::from(
        "version = 1\n\n[[dataset]]\nname = 'set'\nref = 'zenodo:2'\nspec = ''\nresolved = 'zenodo:2'\nlocked = '2026-01-01T00:00:00Z'\n",
    );
    for (path, sha256) in (0..25)
        .map(|index| (format!("a/file{index:02}.csv"), "0".repeat(64)))
        .chain(std::iter::once((
            "b/kept.csv".to_owned(),
            sha256_hex(b"kept"),
        )))
        .chain(std::iter::once(("c/only.csv".to_owned(), "1".repeat(64))))
        .chain((0..25).map(|index| (format!("d/other{index:02}.csv"), "2".repeat(64))))
    {
        writeln!(
            lock,
            "\n[[dataset.files]]\npath = '{path}'\nsize = 4\nsha256 = '{sha256}'\nurl = 'https://example.org/{path}'"
        )?;
    }
    fs::write(
        sandbox.work().join("data.toml"),
        "[datasets.set]\nref = 'zenodo:2'\n",
    )?;
    fs::write(sandbox.work().join("data.lock"), lock)?;
    let data = sandbox.work().join("data");
    fs::create_dir_all(data.join("set").join("b"))?;
    fs::write(data.join("set").join("b").join("kept.csv"), b"kept")?;
    fs::create_dir_all(data.join("set").join("d"))?;
    for index in 0..25 {
        fs::write(
            data.join("set")
                .join("d")
                .join(format!("other{index:02}.csv")),
            b"keep",
        )?;
    }
    Ok(())
}

/// a pipe or a file gets every row, as `git status` gives them, so grep finds each path.
#[test]
fn status_lists_every_row_for_a_script() -> Result {
    let sandbox = Sandbox::new()?;
    many_differences(&sandbox)?;
    let output = sandbox.run(&["--offline", "status"])?;
    let stdout = text(&output.stdout)?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    assert_eq!(stdout.matches("    Missing data/set/a/file").count(), 25);
    assert_eq!(stdout.matches("  Untracked data/set/d/other").count(), 25);
    assert!(!stdout.contains(" more"), "{stdout}");
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn status_at_a_terminal_names_a_gone_folder_once_and_caps_each_kind() -> Result {
    let sandbox = Sandbox::new()?;
    many_differences(&sandbox)?;
    let Some(screen) = sandbox.on_a_terminal(&["--offline", "status"])? else {
        return Ok(());
    };
    assert!(
        screen.contains("    Missing data/set/a/ · 25 files\n"),
        "{screen}"
    );
    assert!(!screen.contains("file00.csv"), "{screen}");
    // a folder that held one file is named by that file
    assert!(
        screen.contains("    Missing data/set/c/only.csv\n"),
        "{screen}"
    );
    assert!(
        screen.contains(
            "  Untracked data/set/d/other19.csv · holds other bytes than data.lock pins\n"
        ),
        "{screen}"
    );
    assert!(!screen.contains("other20.csv"), "{screen}");
    assert!(
        screen.contains("            and 5 more · `fetchloom status | less` shows all\n"),
        "{screen}"
    );
    // b/kept.csv holds the pinned bytes, which is no difference
    assert!(
        screen.contains(
            "   In place 1 file already holds the pinned bytes; `fetchloom sync` records it as placed\n"
        ),
        "{screen}"
    );
    assert!(screen.contains("Found 52 differences"), "{screen}");
    Ok(())
}

#[test]
fn status_keeps_all_differences_in_json() -> Result {
    use std::fmt::Write as _;

    let sandbox = Sandbox::new()?;
    let manifest = "[datasets.new]\nref = 'zenodo:1'\n[datasets.set]\nref = 'zenodo:2'\n";
    fs::write(sandbox.work().join("data.toml"), manifest)?;
    let mut lock = String::from("version = 1\n");
    for (name, reference) in [("old", "zenodo:1"), ("set", "zenodo:2")] {
        writeln!(
            lock,
            "\n[[dataset]]\nname = '{name}'\nref = '{reference}'\nspec = ''\nresolved = '{reference}'\nlocked = '2026-01-01T00:00:00Z'"
        )?;
        if name == "set" {
            for index in 0..25 {
                writeln!(
                    lock,
                    "\n[[dataset.files]]\npath = 'file{index:02}.csv'\nsize = 1\nsha256 = '{}'\nurl = 'https://example.org/{index}.csv'",
                    "0".repeat(64)
                )?;
                writeln!(
                    lock,
                    "\n[[dataset.files]]\npath = 'other{index:02}.csv'\nsize = 4\nsha256 = '{}'\nurl = 'https://example.org/other{index}.csv'",
                    "2".repeat(64)
                )?;
            }
        } else {
            writeln!(lock, "files = []")?;
        }
    }
    fs::write(sandbox.work().join("data.lock"), &lock)?;
    let set = sandbox.work().join("data").join("set");
    fs::create_dir_all(&set)?;
    for index in 0..25 {
        fs::write(set.join(format!("other{index:02}.csv")), b"keep")?;
    }
    let output = sandbox.run(&["--offline", "status"])?;
    let stdout = text(&output.stdout)?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert!(stdout.contains("Unlocked new"), "{stdout}");
    assert!(
        stdout.contains("Removed old · not in data.toml"),
        "{stdout}"
    );
    assert!(stdout.contains("Missing data/set/file24.csv"), "{stdout}");
    assert!(stderr.contains("53 differences from data.lock"), "{stderr}");
    let output = sandbox.run(&["--offline", "--json", "status"])?;
    assert_eq!(output.status.code(), Some(0));
    let document = json(&output)?;
    assert_eq!(
        document["result"]["missing"]
            .as_array()
            .ok_or("missing is not an array")?
            .len(),
        25
    );
    assert_eq!(document["result"]["missing"][24], "data/set/file24.csv");
    assert_eq!(
        document["result"]["untracked"]
            .as_array()
            .ok_or("untracked is not an array")?
            .len(),
        25
    );
    assert_eq!(document["result"]["removed"], serde_json::json!(["old"]));
    assert_eq!(document["work"]["requests"], 0);
    assert_eq!(
        fs::read_to_string(sandbox.work().join("data.toml"))?,
        manifest
    );
    assert_eq!(fs::read_to_string(sandbox.work().join("data.lock"))?, lock);
    assert!(!sandbox.work().join(".fetchloom").exists());
    assert_eq!(fs::read(set.join("other24.csv"))?, b"keep");
    Ok(())
}

#[test]
fn path_and_status_refuse_case_collisions_before_reporting_locations() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let project = clone(&sandbox, "case-clash")?;
    let path = project.join("data.lock");
    let lock = fs::read_to_string(&path)?;
    let row = lock
        .lines()
        .find(|line| line.starts_with("  { path = "))
        .ok_or("no locked file")?;
    let other = row.replacen("iris.csv", "IRIS.csv", 1);
    fs::write(&path, lock.replace(row, &format!("{other}\n{row}")))?;
    for args in [
        &["status"][..],
        &["path", "iris"],
        &["path", "iris/iris.csv"],
    ] {
        let output = sandbox
            .command_in(&project, &["--json", "--offline"])
            .args(args)
            .output()?;
        assert_eq!(output.status.code(), Some(50), "{}", text(&output.stdout)?);
        let document = json(&output)?;
        assert_eq!(document["errors"][0]["kind"], "project.invalid");
        assert_eq!(document["work"]["requests"], 0);
        assert!(!project.join("data").exists());
        assert!(!project.join(".fetchloom").exists());
    }
    assert_eq!(server.requests().len(), 1);
    Ok(())
}

/// the survey of a data folder reached through a link stops before it reads anything there, so
/// status names no file of the folder the link leads to.
#[cfg(unix)]
#[test]
fn status_reads_nothing_through_a_linked_data_folder() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let data = sandbox.work().join("data");
    crate::support::delete_folder(&data)?;
    let elsewhere = sandbox.folder("elsewhere")?;
    fs::create_dir_all(elsewhere.join("iris"))?;
    fs::write(elsewhere.join("iris").join("secret.txt"), "not yours\n")?;
    std::os::unix::fs::symlink(&elsewhere, &data)?;
    let output = sandbox.run(&["--json", "status"])?;
    let document = json(&output)?;
    assert_eq!(output.status.code(), Some(50), "{document}");
    assert_eq!(
        document["errors"][0]["kind"], "project.invalid",
        "{document}"
    );
    assert!(!document.to_string().contains("secret.txt"), "{document}");
    Ok(())
}

/// sync carries the pin over to the name data.toml has and keeps the files, so status tells no
/// name as removed from data.toml and no kept file as one sync removes.
#[test]
fn status_forecasts_a_rename_as_sync_carries_it() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let lock = sandbox.work().join("data.lock");
    let pinned = fs::read_to_string(&lock)?;
    fs::write(
        &lock,
        pinned.replacen("name = \"iris\"", "name = \"irisx\"", 1),
    )?;
    let document = json(&sandbox.run(&["--json", "status"])?)?;
    let result = &document["result"];
    assert_eq!(result["unlocked"], serde_json::json!(["iris"]), "{result}");
    assert_eq!(result["removed"], serde_json::json!([]), "{result}");
    assert_eq!(
        (&result["extra"], &result["unneeded"]),
        (&serde_json::json!([]), &serde_json::json!([])),
        "{result}"
    );
    let told = text(&sandbox.run(&["status"])?.stdout)?;
    assert_eq!(
        told,
        "   Unlocked iris · data.lock pins it as irisx, which data.toml does not have, and `fetchloom sync` keeps that pin under this name without asking the source\n"
    );
    let placed = sandbox.work().join("data").join("iris").join("iris.csv");
    #[cfg(unix)]
    let inode = {
        use std::os::unix::fs::MetadataExt as _;
        fs::metadata(&placed)?.ino()
    };
    let synced = sandbox.run(&["sync"])?;
    assert_eq!(synced.status.code(), Some(0), "{}", text(&synced.stderr)?);
    assert_eq!(fs::read_to_string(&lock)?, pinned);
    assert_eq!(fs::read(&placed)?, IRIS);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        assert_eq!(fs::metadata(&placed)?.ino(), inode, "sync keeps the file");
    }
    Ok(())
}

/// a build before a `git checkout` of an older data.lock can leave a list nothing reads.
#[test]
fn status_names_a_list_data_lock_no_longer_names() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    sandbox.allow(&server.url);
    let in_git = crate::support::git_ok(&sandbox, &["init", "-q"])?.is_some();
    let added = sandbox
        .command(&["add", &server.url])
        .env("FETCHLOOM_TEST_INLINE", "0")
        .output()?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let stale = "data.lock.d/iris.0123456789ab.tsv.zst";
    fs::write(sandbox.work().join(stale), b"a list of another data.lock")?;
    let unnamed = || -> Result<Vec<String>> {
        let document = json(&sandbox.run(&["--json", "status"])?)?;
        Ok(crate::support::warned(&document)
            .into_iter()
            .filter(|warning| warning.contains("no longer names"))
            .collect())
    };
    assert_eq!(
        unnamed()?,
        [format!(
            "data.lock no longer names {stale}, so nothing reads it; delete {stale}"
        )]
    );
    if in_git {
        crate::support::git_ok(&sandbox, &["add", "data.lock.d"])?;
        assert_eq!(
            unnamed()?,
            [format!(
                "data.lock no longer names {stale}, so nothing reads it; run `git rm {stale}`, then commit"
            )]
        );
    }
    assert!(
        sandbox.work().join(stale).is_file(),
        "status deletes nothing"
    );
    Ok(())
}

/// windows looks through each placed hardlink with one information call, as `-vv` tells, and
/// `status` reports a file edited through the cache's name for it.
#[cfg(windows)]
#[test]
fn status_reports_a_hardlink_edited_through_the_caches_name() -> Result {
    use crate::support::{edit, object, skipped};

    let sandbox = Sandbox::new()?;
    if !sandbox.links()?.hardlinks_read_only() {
        return skipped(
            "hardlinks",
            "this disk places no read-only file as a hardlink",
        );
    }
    let source = Routes::start(vec![
        ("/files/iris.csv".to_owned(), file(MIRROR_IRIS, "\"i\"")),
        ("/files/notes.txt".to_owned(), file(b"notes\n", "\"n\"")),
    ])?;
    sandbox.allow(&source.url);
    for name in ["iris.csv", "notes.txt"] {
        ok(&sandbox.run(&["add", &format!("{}/files/{name}", source.url)])?)?;
    }
    edit(
        &object(&sandbox.cache(), b"notes\n"),
        b"notes, edited through the cache's name\n",
    )?;
    let output = sandbox.command(&["-vv", "status"]).output()?;
    let stderr = text(&output.stderr)?;
    assert!(
        stderr.contains("looks through the hardlinks, one information call each"),
        "{stderr}"
    );
    let stdout = text(&output.stdout)?;
    assert!(stdout.contains("data/notes/notes.txt"), "{stdout}");
    assert!(!stdout.contains("data/iris/iris.csv"), "{stdout}");
    Ok(())
}

/// a file named as sync names the changed copy it keeps of a file it put back gets a row saying
/// what it is and what to do with it; any other file of a person's in the folder is extra too, on
/// a row with no such words.
#[test]
fn a_changed_copy_sync_kept_says_what_to_do_with_it() -> Result {
    let sandbox = Sandbox::new()?;
    let source = Routes::start(vec![(
        "/files/iris.csv".to_owned(),
        file(MIRROR_IRIS, "\"i\""),
    )])?;
    sandbox.allow(&source.url);
    ok(&sandbox.run(&["add", &format!("{}/files/iris.csv", source.url)])?)?;
    let folder = sandbox.work().join("data/iris");
    for name in ["iris.csv.changed", "iris.csv.changed.2", "notes.changed"] {
        fs::write(folder.join(name), "an edit\n")?;
    }
    let output = sandbox.run(&["status"])?;
    ok(&output)?;
    let kept = "a changed copy sync kept of data/iris/iris.csv: compare the two, keep what you need, then delete it";
    assert_eq!(
        text(&output.stdout)?,
        format!(
            "      Extra data/iris/iris.csv.changed · {kept}\n      Extra data/iris/iris.csv.changed.2 · {kept}\n      Extra data/iris/notes.changed\n"
        )
    );
    let stderr = text(&output.stderr)?;
    assert!(!stderr.contains("notes.changed"), "{stderr}");
    // with the pinned file edited too, status surveys the whole folder and says the same
    delete(&folder.join("iris.csv"))?;
    fs::write(folder.join("iris.csv"), "mine\n")?;
    let output = sandbox.run(&["status"])?;
    ok(&output)?;
    let rows = text(&output.stdout)?;
    assert!(
        rows.starts_with(&format!(
            "     Edited data/iris/iris.csv\n      Extra data/iris/iris.csv.changed · {kept}\n"
        )),
        "{rows}"
    );
    Ok(())
}

/// status writes a list's rows together, each as it wrote them one at a time: the rows, their
/// verbs, what it tells on stderr and its exit code, plain and with -v, and --json, which writes
/// no row, names the same files.
#[test]
fn status_writes_a_lists_rows_together() -> Result {
    let sandbox = Sandbox::new()?;
    let names = ["a", "b", "c", "d"];
    let source = Routes::start(
        names
            .iter()
            .map(|name| (format!("/files/{name}.csv"), file(name.as_bytes(), "\"v\"")))
            .collect(),
    )?;
    sandbox.allow(&source.url);
    for name in names {
        ok(&sandbox.run(&["add", &format!("{}/files/{name}.csv", source.url)])?)?;
    }
    let data = sandbox.work().join("data");
    delete(&data.join("a/a.csv"))?;
    delete(&data.join("b/b.csv"))?;
    delete(&data.join("c/c.csv"))?;
    fs::write(data.join("c/c.csv"), "mine\n")?;
    fs::write(data.join("d/notes.txt"), "mine\n")?;
    fs::write(data.join("d/more.txt"), "mine\n")?;
    let rows = "    Missing data/a/a.csv\n    Missing data/b/b.csv\n     Edited data/c/c.csv\n      Extra data/d/more.txt\n      Extra data/d/notes.txt\n";
    let plain = sandbox.run(&["status"])?;
    assert_eq!(plain.status.code(), Some(0));
    assert_eq!(text(&plain.stdout)?, rows);
    assert_eq!(
        text(&plain.stderr)?,
        "      Found 5 differences from data.lock\n  hint: `fetchloom sync` places missing or updated files and reports any conflicts it keeps\n  hint: save any changes you need, then use `fetchloom sync --force` to replace edited or conflicting files at paths in data.lock\n  hint: git sees none of the files you put in data/d, since its .gitignore hides the folder: keep files of your own in a folder outside it\n"
    );
    // -v's stderr names the resources it took, which follow the memory free at the moment
    let verbose = sandbox.run(&["status", "-v"])?;
    assert_eq!(verbose.status.code(), Some(0));
    assert_eq!(text(&verbose.stdout)?, rows);
    let document = json(&sandbox.run(&["--json", "status"])?)?;
    let result = &document["result"];
    assert_eq!(
        (&result["missing"], &result["edited"], &result["extra"]),
        (
            &serde_json::json!(["data/a/a.csv", "data/b/b.csv"]),
            &serde_json::json!(["data/c/c.csv"]),
            &serde_json::json!(["data/d/more.txt", "data/d/notes.txt"])
        ),
        "{document}"
    );
    Ok(())
}

/// a run's exit code, what it showed and what it said on stderr.
type Shown = (Option<i32>, String, String);

/// a settled status whose data folder lists no more files than it records, which it answers
/// without looking for others, answers as when the folder also holds a file the system made,
/// which is no difference and has it look: with nothing else, with a person's file in a dataset's
/// folder, with a changed copy sync kept, and with a file missing beside one extra. a person's
/// file and a changed copy are still found.
#[test]
fn a_settled_status_answers_alike_with_only_its_recorded_files() -> Result {
    let sandbox = Sandbox::new()?;
    let source = Routes::start(vec![
        ("/files/iris.csv".to_owned(), file(MIRROR_IRIS, "\"i\"")),
        ("/files/b.csv".to_owned(), file(b"b\n", "\"b\"")),
    ])?;
    sandbox.allow(&source.url);
    ok(&sandbox.run(&["add", &format!("{}/files/iris.csv", source.url)])?)?;
    ok(&sandbox.run(&["add", &format!("{}/files/b.csv", source.url)])?)?;
    let work = sandbox.work();
    let system = work.join("data/iris/.DS_Store");
    let answers = || -> Result<Vec<Shown>> {
        let mut runs = Vec::new();
        for args in [&["status"][..], &["--json", "status"]] {
            let output = sandbox.run(args)?;
            let shown = if args.contains(&"--json") {
                let mut document = json(&output)?;
                document["work"]["elapsed_ms"] = serde_json::Value::Null;
                document.to_string()
            } else {
                text(&output.stdout)?
            };
            runs.push((output.status.code(), shown, text(&output.stderr)?));
        }
        Ok(runs)
    };
    let alike = |case: &str| -> Result<Vec<Shown>> {
        let only = answers()?;
        fs::write(&system, "made by the system\n")?;
        let beside = answers()?;
        fs::remove_file(&system)?;
        assert_eq!(only, beside, "{case}");
        Ok(only)
    };
    let found = |runs: &[Shown], kind: &str| -> Result<serde_json::Value> {
        let document: serde_json::Value = serde_json::from_str(&runs[1].1)?;
        Ok(document["result"][kind].clone())
    };
    let settled = alike("nothing extra")?;
    assert_eq!(settled[0].0, Some(0));
    assert_eq!(settled[0].1, "");
    fs::write(work.join("data/b/notes.txt"), "mine\n")?;
    let theirs = alike("a person's file")?;
    assert_eq!(
        found(&theirs, "extra")?,
        serde_json::json!(["data/b/notes.txt"])
    );
    fs::write(work.join("data/b/b.csv.changed"), "theirs\n")?;
    let kept = alike("a changed copy")?;
    assert_eq!(
        found(&kept, "extra")?,
        serde_json::json!(["data/b/b.csv.changed", "data/b/notes.txt"])
    );
    assert!(
        kept[0].1.contains("Extra data/b/b.csv.changed"),
        "{}",
        kept[0].1
    );
    fs::remove_file(work.join("data/b/notes.txt"))?;
    fs::remove_file(work.join("data/b/b.csv.changed"))?;
    assert_eq!(alike("nothing extra again")?, settled);
    delete(&work.join("data/b/b.csv"))?;
    fs::write(work.join("data/b/notes.txt"), "mine\n")?;
    let missing = alike("one missing beside one extra")?;
    assert_eq!(
        found(&missing, "missing")?,
        serde_json::json!(["data/b/b.csv"])
    );
    Ok(())
}

/// a settled status reads data.lock without its lists' rows, which the state's record of the last
/// complete sync of the same data.toml and data.lock vouches for, and answers as when data.lock
/// ends with a blank line no sync recorded, which has it read them: settled, with a file gone, a
/// list changed or gone, data.toml changed, a dataset dropped, a placed file changed through its
/// link to the cache, and data.lock of another format.
#[test]
fn a_settled_status_answers_as_a_whole_read_without_reading_the_lists() -> Result {
    let sandbox = Sandbox::new()?;
    for name in ["a", "b"] {
        let folder = sandbox.folder(name)?;
        for row in 1..=3 {
            fs::write(
                folder.join(format!("f{row}.csv")),
                format!("{name} {row}\n"),
            )?;
        }
    }
    let run = |args: &[&str]| listed(&sandbox, args);
    for name in ["a", "b"] {
        ok(&run(&["add", &format!("../{name}")])?)?;
    }
    ok(&run(&["sync"])?)?;
    let work = sandbox.work();
    let parts: Vec<std::path::PathBuf> = fs::read_dir(work.join("data.lock.d"))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<_>>()?;
    assert!(parts.len() >= 2, "{parts:?}");
    let both = |case: &str, unlisted: bool| as_a_whole_read(&sandbox, case, unlisted);
    both("settled", true)?;
    delete(&work.join("data/a/f1.csv"))?;
    both("a file gone", true)?;
    ok(&run(&["sync"])?)?;
    both("settled again", true)?;
    let part = fs::read(&parts[0])?;
    let mut changed = part.clone();
    let last = changed.len() - 1;
    changed[last] ^= 1;
    fs::write(&parts[0], &changed)?;
    both("a list changed", false)?;
    delete(&parts[0])?;
    both("a list gone", false)?;
    fs::write(&parts[0], &part)?;
    both("the list back", true)?;
    let toml = fs::read_to_string(work.join("data.toml"))?;
    fs::write(
        work.join("data.toml"),
        toml.replace("[datasets.b]", "[datasets.c]"),
    )?;
    both("a dataset renamed in data.toml", false)?;
    fs::write(work.join("data.toml"), &toml)?;
    both("data.toml back", true)?;
    let mirror = sandbox.folder("mirror")?.to_string_lossy().into_owned();
    ok(&run(&["--yes", "push", "--to", &mirror])?)?;
    ok(&run(&["--mirror", &mirror, "drop", "b"])?)?;
    both("a dataset dropped", false)?;
    ok(&run(&["--mirror", &mirror, "sync", "b"])?)?;
    both("the dataset back by a sync of it alone", false)?;
    ok(&run(&["sync"])?)?;
    both("settled by a whole sync", true)?;
    let lock = fs::read_to_string(work.join("data.lock"))?;
    fs::write(
        work.join("data.lock"),
        lock.replacen("version = 1", "version = 99", 1),
    )?;
    both("data.lock of another format", false)?;
    fs::write(work.join("data.lock"), &lock)?;
    both("data.lock back", true)?;
    let placed = work.join("data/a/f2.csv");
    writable(&placed)?;
    fs::OpenOptions::new()
        .append(true)
        .open(&placed)?
        .write_all(b"more\n")?;
    both("a placed file changed through its link", true)?;
    Ok(())
}

/// a settled status leaves data.lock's list rows unread, so it is not charged for them and
/// answers in a container whose room a read of those rows overruns, though not in one too small
/// for the files data.lock counts; a project that is not settled reads the rows and is refused.
#[test]
fn a_settled_status_answers_in_a_room_its_unread_rows_would_overrun() -> Result {
    let sandbox = Sandbox::new()?;
    // rows of 748-byte paths, past the 650 bytes a pinned file is counted at, each takes twice
    // its excess more; each name stays short enough for any disk, and the whole path for macos
    let deep = ["a", "b", "c"].map(|part| part.repeat(200)).join("/");
    let name = |row: u32| format!("{}{row}.csv", "d".repeat(140));
    let folder = sandbox.folder(&format!("long/{deep}"))?;
    for row in 1..=3 {
        fs::write(folder.join(name(row)), format!("{row}\n"))?;
    }
    let run = |args: &[&str], room: Option<u64>| {
        let mut command = sandbox.command(args);
        command.env("FETCHLOOM_TEST_INLINE", "0");
        if let Some(room) = room {
            command.env("FETCHLOOM_TEST_ROOM", room.to_string());
        }
        command.output()
    };
    ok(&run(&["add", "../long"], None)?)?;
    ok(&run(&["sync"], None)?)?;
    let base: u64 = if cfg!(target_env = "musl") {
        28 << 20
    } else {
        16 << 20
    };
    // the three files' count fits beside data.toml's manifest, its text and 1,000 bytes a dataset,
    // and the first row's excess, but not the first two rows'
    let held = fs::metadata(sandbox.work().join("data.toml"))?.len() + 1_000;
    let room = base + 3 * 650 + 300 + held;
    let refused = |output: &std::process::Output| -> Result {
        let document = json(output)?;
        assert_eq!(output.status.code(), Some(50), "{document}");
        assert_eq!(document["errors"][0]["kind"], "local.io", "{document}");
        Ok(())
    };
    let settled = run(&["--json", "status"], Some(room))?;
    assert_eq!(settled.status.code(), Some(0), "{}", text(&settled.stdout)?);
    let answered = json(&settled)?;
    assert_eq!(answered["status"], "ok", "{answered}");
    assert_eq!(
        answered["result"]["missing"],
        serde_json::json!([]),
        "{answered}"
    );
    refused(&run(&["--json", "status"], Some(base + 3 * 650 - 1))?)?;
    delete(&sandbox.work().join(format!("data/long/{deep}/{}", name(1))))?;
    refused(&run(&["--json", "status"], Some(room))?)?;
    Ok(())
}

/// `args` run in `sandbox` with every dataset's files in a list.
fn listed(sandbox: &Sandbox, args: &[&str]) -> std::io::Result<std::process::Output> {
    sandbox
        .command(args)
        .env("FETCHLOOM_TEST_INLINE", "0")
        .output()
}

/// status finds the lists data.lock names once, from the text it parsed, for its warnings of the
/// lists git does not have and of those data.lock no longer names: a list's, alike when the key of
/// the list is spelled with an escape, which only parsing finds, and none for files inline.
#[test]
fn status_warns_of_lists_it_found_once() -> Result {
    let sandbox = Sandbox::new()?;
    let in_git = crate::support::git_ok(&sandbox, &["init", "-q"])?.is_some();
    let folder = sandbox.folder("parts")?;
    for name in ["a.csv", "b.csv"] {
        fs::write(folder.join(name), name)?;
    }
    let work = sandbox.work();
    let stale = "data.lock.d/parts.0123456789ab.tsv.zst";
    let unnamed = format!("data.lock no longer names {stale}, so nothing reads it");
    let warned = || -> Result<Vec<String>> {
        let output = sandbox.run(&["--json", "status"])?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
        Ok(crate::support::warned(&json(&output)?))
    };
    let stale_only = |warned: &[String]| {
        warned
            .iter()
            .filter(|warning| warning.contains("no longer names"))
            .all(|warning| warning.starts_with(&unnamed))
            && warned.iter().any(|warning| warning.starts_with(&unnamed))
    };
    ok(&listed(&sandbox, &["add", "../parts"])?)?;
    fs::write(work.join(stale), b"a list of another data.lock")?;
    let lists = warned()?;
    let untracked = lists
        .iter()
        .filter(|warning| warning.contains("which git does not have"))
        .count();
    assert_eq!(untracked, usize::from(in_git), "{lists:?}");
    assert!(stale_only(&lists), "{lists:?}");
    let lock = fs::read_to_string(work.join("data.lock"))?;
    let escaped = lock.replace("files_in = [", "\"files\\u005fin\" = [");
    assert!(!escaped.contains("files_in"), "{escaped}");
    fs::write(work.join("data.lock"), escaped)?;
    assert_eq!(warned()?, lists);
    fs::write(work.join("data.lock"), lock)?;
    ok(&sandbox.run(&["--yes", "remove", "parts"])?)?;
    ok(&sandbox.run(&["add", "../parts"])?)?;
    assert!(!fs::read_to_string(work.join("data.lock"))?.contains("files_in"));
    fs::create_dir_all(work.join("data.lock.d"))?;
    fs::write(work.join(stale), b"a list of another data.lock")?;
    let inline = warned()?;
    assert!(
        inline
            .iter()
            .all(|warning| !warning.contains("which git does not have")),
        "{inline:?}"
    );
    assert!(stale_only(&inline), "{inline:?}");
    Ok(())
}

/// asserts that `status` and its json say the same as when data.lock ends with one more blank
/// line, which no sync recorded, so status reads data.lock whole, and that it left the lists'
/// rows unread just when `unlisted`.
fn as_a_whole_read(sandbox: &Sandbox, case: &str, unlisted: bool) -> Result {
    let answers = || -> Result<(Vec<Shown>, bool)> {
        let mut runs = Vec::new();
        for args in [&["status"][..], &["--json", "status"]] {
            let output = listed(sandbox, args)?;
            let shown = if args.contains(&"--json") {
                let mut document = json(&output)?;
                document["work"]["elapsed_ms"] = serde_json::Value::Null;
                document.to_string()
            } else {
                text(&output.stdout)?
            };
            runs.push((output.status.code(), shown, text(&output.stderr)?));
        }
        let traced = text(&listed(sandbox, &["-vv", "status"])?.stderr)?;
        Ok((
            runs,
            traced.contains("data.lock is read without its lists' rows"),
        ))
    };
    let (first, rowless) = answers()?;
    assert_eq!(rowless, unlisted, "{case}");
    let lock = sandbox.work().join("data.lock");
    let bytes = fs::read(&lock)?;
    let mut longer = bytes.clone();
    longer.push(b'\n');
    fs::write(&lock, &longer)?;
    let (whole, rowless) = answers()?;
    fs::write(&lock, &bytes)?;
    assert!(!rowless, "{case}");
    assert_eq!(first, whole, "{case}");
    Ok(())
}

/// the files finder, a mac on another disk and explorer make in a data folder are no difference,
/// a person's own file there is extra, kept, and a folder sync or remove leaves holding only the
/// system's files goes, taking them with it.
#[test]
fn files_the_system_makes_are_no_difference() -> Result {
    let sandbox = Sandbox::new()?;
    let source = Routes::start(vec![
        ("/files/iris.csv".to_owned(), file(MIRROR_IRIS, "\"i\"")),
        ("/files/b.csv".to_owned(), file(b"b\n", "\"b\"")),
    ])?;
    sandbox.allow(&source.url);
    ok(&sandbox.run(&["add", &format!("{}/files/iris.csv", source.url)])?)?;
    ok(&sandbox.run(&["add", &format!("{}/files/b.csv", source.url)])?)?;
    let work = sandbox.work();
    let (iris, b) = (work.join("data/iris"), work.join("data/b"));
    fs::create_dir(iris.join("__MACOSX"))?;
    for path in [
        ".DS_Store",
        "._iris.csv",
        "Thumbs.db",
        "__MACOSX/._iris.csv",
    ] {
        fs::write(iris.join(path), "made by the system\n")?;
    }
    fs::write(b.join(".DS_Store"), "made by the system\n")?;
    fs::write(b.join("notes.txt"), "mine\n")?;
    let output = sandbox.run(&["status"])?;
    ok(&output)?;
    assert_eq!(text(&output.stdout)?, "      Extra data/b/notes.txt\n");
    let document = json(&sandbox.run(&["--json", "status"])?)?;
    assert_eq!(
        document["result"]["extra"],
        serde_json::json!(["data/b/notes.txt"])
    );
    let output = sandbox.run(&["remove", "iris"])?;
    ok(&output)?;
    assert!(!iris.exists(), "{}", text(&output.stderr)?);
    let output = sandbox.run(&["remove", "b"])?;
    ok(&output)?;
    let said = text(&output.stderr)?;
    assert!(
        said.contains("warning: data/b still holds data/b/notes.txt, a file fetchloom did not place, so the folder stays\n"),
        "{said}"
    );
    assert!(b.join(".DS_Store").exists());
    Ok(())
}

/// what a person files under a folder a system names, as a disk's trash holding what they may
/// still restore, is theirs: status lists it as extra, kept, and its folder stays when its
/// dataset goes.
#[test]
fn files_in_a_folder_a_system_names_are_a_persons() -> Result {
    let sandbox = Sandbox::new()?;
    let source = Routes::start(vec![
        ("/files/iris.csv".to_owned(), file(MIRROR_IRIS, "\"i\"")),
        ("/files/b.csv".to_owned(), file(b"b\n", "\"b\"")),
    ])?;
    sandbox.allow(&source.url);
    ok(&sandbox.run(&["add", &format!("{}/files/iris.csv", source.url)])?)?;
    ok(&sandbox.run(&["add", &format!("{}/files/b.csv", source.url)])?)?;
    let work = sandbox.work();
    let b = work.join("data/b");
    let theirs = [
        "data/b/.Trash-1000/files/thesis.docx",
        "data/b/.Trash-1000/info/thesis.docx.trashinfo",
        "data/b/__MACOSX/notes.txt",
    ];
    for path in theirs {
        let path = work.join(path);
        fs::create_dir_all(path.parent().ok_or("a file has a folder")?)?;
        fs::write(path, "mine\n")?;
    }
    fs::write(b.join(".DS_Store"), "made by the system\n")?;
    let document = json(&sandbox.run(&["--json", "status"])?)?;
    assert_eq!(
        document["result"]["extra"],
        serde_json::json!(theirs),
        "{document}"
    );
    let toml = fs::read_to_string(work.join("data.toml"))?;
    let kept = toml
        .split("\n\n")
        .filter(|table| !table.contains("[datasets.b]"))
        .collect::<Vec<_>>()
        .join("\n\n");
    fs::write(work.join("data.toml"), kept)?;
    let output = sandbox.run(&["sync"])?;
    ok(&output)?;
    let said = text(&output.stderr)?;
    for path in theirs {
        assert_eq!(fs::read(work.join(path))?, b"mine\n", "{said}");
    }
    Ok(())
}

/// iris added from a source of its own and synced as a writable copy, `copy = true`, with the
/// state that records it gone, as in a copy of the project: the file fetchloom did not place there.
fn copied_without_a_state(sandbox: &Sandbox) -> Result<(Routes, std::path::PathBuf)> {
    let source = Routes::start(vec![(
        "/files/iris.csv".to_owned(),
        file(MIRROR_IRIS, "\"i\""),
    )])?;
    sandbox.allow(&source.url);
    ok(&sandbox.run(&["add", &format!("{}/files/iris.csv", source.url)])?)?;
    let work = sandbox.work();
    let manifest = work.join("data.toml");
    let written = fs::read_to_string(&manifest)?;
    fs::write(
        &manifest,
        written.replace("[datasets.iris]\n", "[datasets.iris]\ncopy = true\n"),
    )?;
    ok(&sandbox.run(&["sync"])?)?;
    fs::remove_file(work.join(".fetchloom").join("state"))?;
    Ok((source, work.join("data/iris/iris.csv")))
}

/// a read-only file holding the pinned bytes of a dataset that asks for writable copies is no file
/// a sync takes as placed: status calls it outdated, and the sync replaces it with a writable copy.
#[test]
fn a_read_only_copy_nothing_recorded_is_outdated() -> Result {
    let sandbox = Sandbox::new()?;
    let (_source, placed) = copied_without_a_state(&sandbox)?;
    let mut permissions = fs::metadata(&placed)?.permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&placed, permissions)?;
    let document = json(&sandbox.run(&["--json", "status"])?)?;
    let result = &document["result"];
    assert_eq!(
        (&result["outdated"], &result["adoptable"]),
        (
            &serde_json::json!(["data/iris/iris.csv"]),
            &serde_json::json!([])
        ),
        "{document}"
    );
    let output = sandbox.run(&["sync"])?;
    ok(&output)?;
    assert!(
        !fs::metadata(&placed)?.permissions().readonly(),
        "{}",
        text(&output.stderr)?
    );
    ok(&sandbox.run(&["status", "--check"])?)?;
    Ok(())
}

/// a file placed as the cache's copy is outdated once `copy = true` asks for a writable copy,
/// and its row says that is all it needs.
#[test]
fn a_file_copy_true_asks_to_copy_says_so() -> Result {
    let sandbox = Sandbox::new()?;
    let routes = Routes::start(vec![("/iris.csv".to_owned(), file(MIRROR_IRIS, "\"1\""))])?;
    sandbox.allow(&routes.url);
    ok(&sandbox.run(&["add", &format!("{}/iris.csv", routes.url)])?)?;
    if !sandbox.links()?.hardlink && !sandbox.links()?.reflink {
        return crate::support::skipped("links", "this disk places copies already");
    }
    let manifest = sandbox.work().join("data.toml");
    let text_of = fs::read_to_string(&manifest)?;
    fs::write(&manifest, format!("{text_of}copy = true\n"))?;
    let output = sandbox.run(&["status"])?;
    let stdout = text(&output.stdout)?;
    assert_eq!(
        stdout,
        "   Outdated data/iris/iris.csv · needs a writable copy, as copy = true asks\n",
        "{}",
        text(&output.stderr)?
    );
    Ok(())
}

/// `status --check` says once how to make an edited file ready, in the error's line for it, and
/// not again in a hint above it.
#[test]
fn check_says_how_to_make_an_edit_ready_once() -> Result {
    let sandbox = Sandbox::new()?;
    let routes = Routes::start(vec![("/iris.csv".to_owned(), file(MIRROR_IRIS, "\"1\""))])?;
    sandbox.allow(&routes.url);
    fs::write(
        sandbox.work().join("data.toml"),
        format!(
            "[datasets.iris]\nref = \"{}/iris.csv\"\ncopy = true\n",
            routes.url
        ),
    )?;
    ok(&sandbox.run(&["sync"])?)?;
    fs::write(sandbox.work().join("data/iris/iris.csv"), b"edited\n")?;
    let output = sandbox.run(&["status", "--check"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert_eq!(stderr.matches("sync --force").count(), 1, "{stderr}");
    let plain = text(&sandbox.run(&["status"])?.stderr)?;
    assert!(plain.contains("sync --force"), "{plain}");
    Ok(())
}

/// a file at a pinned path that this account cannot read may hold any bytes, the pinned ones
/// too: status says it cannot be read, never that it holds other bytes, and offers no
/// `sync --force`, which cannot read it either. once it can be read, a sync takes it in.
#[cfg(unix)]
#[test]
fn a_file_no_one_can_read_is_unreadable_not_untracked() -> Result {
    use std::os::unix::fs::PermissionsExt;
    let sandbox = Sandbox::new()?;
    if !crate::placing::files_refuse_reads(&sandbox)? {
        return crate::support::skipped("permissions", "this disk keeps no file from being read");
    }
    let (_source, placed) = copied_without_a_state(&sandbox)?;
    fs::set_permissions(&placed, fs::Permissions::from_mode(0o000))?;
    let document = json(&sandbox.run(&["--json", "status"])?)?;
    let result = &document["result"];
    assert_eq!(
        (
            &result["unreadable"],
            &result["untracked"],
            &result["adoptable"]
        ),
        (
            &serde_json::json!(["data/iris/iris.csv"]),
            &serde_json::json!([]),
            &serde_json::json!([])
        ),
        "{document}"
    );
    let output = sandbox.run(&["status"])?;
    ok(&output)?;
    assert_eq!(
        text(&output.stdout)?,
        " Unreadable data/iris/iris.csv · this account cannot read it, so what it holds is unknown\n"
    );
    let stderr = text(&output.stderr)?;
    assert!(!stderr.contains("--force"), "{stderr}");
    let steps = "check its permissions, then run `fetchloom sync`";
    assert!(stderr.contains(steps), "{stderr}");
    let check = sandbox.run(&["--json", "status", "--check"])?;
    assert_eq!(check.status.code(), Some(1), "{}", text(&check.stderr)?);
    assert_eq!(
        json(&check)?["errors"][0]["details"],
        serde_json::json!([format!(
            "data/iris/iris.csv cannot be read, so what it holds is unknown: {steps}"
        )])
    );
    let synced = sandbox.run(&["sync"])?;
    let stderr = text(&synced.stderr)?;
    assert_eq!(synced.status.code(), Some(50), "{stderr}");
    assert!(stderr.contains("could not place "), "{stderr}");
    // the steps: fix its permissions, then sync
    fs::set_permissions(&placed, fs::Permissions::from_mode(0o644))?;
    ok(&sandbox.run(&["sync"])?)?;
    ok(&sandbox.run(&["status", "--check"])?)?;
    Ok(())
}

/// offline, a status whose sync must download says that sync waits for a network, so the next
/// step it names is no sync that fails offline.
#[test]
fn an_offline_status_says_its_sync_needs_the_network() -> Result {
    let sandbox = Sandbox::new()?;
    let routes = Routes::start(vec![("/iris.csv".to_owned(), file(MIRROR_IRIS, "\"1\""))])?;
    sandbox.allow(&routes.url);
    ok(&sandbox.run(&["add", &format!("{}/iris.csv", routes.url)])?)?;
    delete(&sandbox.work().join("data/iris/iris.csv"))?;
    let empty = sandbox.folder("empty-cache")?;
    let online = ", once this machine is online to download what the cache lacks";
    for (args, said) in [
        (&["--offline", "status"][..], true),
        (&["status"][..], false),
    ] {
        let output = sandbox
            .command(args)
            .env("FETCHLOOM_CACHE", &empty)
            .output()?;
        let stderr = text(&output.stderr)?;
        assert!(stderr.contains("Found 1 difference"), "{args:?}: {stderr}");
        assert_eq!(stderr.contains(online), said, "{args:?}: {stderr}");
    }
    Ok(())
}

/// `Extra` rows come in the order a person counts, as note2 before note10.
#[test]
fn extra_rows_count_their_numbers_in_order() -> Result {
    let sandbox = Sandbox::new()?;
    let routes = Routes::start(vec![("/iris.csv".to_owned(), file(MIRROR_IRIS, "\"1\""))])?;
    sandbox.allow(&routes.url);
    ok(&sandbox.run(&["add", &format!("{}/iris.csv", routes.url)])?)?;
    for n in [1, 2, 10, 11] {
        fs::write(
            sandbox.work().join(format!("data/iris/note{n}.txt")),
            b"mine",
        )?;
    }
    let output = sandbox.run(&["status"])?;
    let stdout = text(&output.stdout)?;
    let notes: Vec<&str> = stdout
        .lines()
        .filter_map(|line| line.trim().strip_prefix("Extra data/iris/"))
        .collect();
    assert_eq!(
        notes,
        ["note1.txt", "note2.txt", "note10.txt", "note11.txt"],
        "{stdout}"
    );
    Ok(())
}

/// at a terminal, files of a person's own that fill a folder alone, as a derivatives folder in a
/// dataset's, take one row with their count, so the files beside them still show.
#[cfg(target_os = "linux")]
#[test]
fn a_folder_of_extra_files_takes_one_row_at_a_terminal() -> Result {
    let sandbox = Sandbox::new()?;
    let routes = Routes::start(vec![("/iris.csv".to_owned(), file(MIRROR_IRIS, "\"1\""))])?;
    sandbox.allow(&routes.url);
    ok(&sandbox.run(&["add", &format!("{}/iris.csv", routes.url)])?)?;
    let derived = sandbox.folder("work/data/iris/derivatives/sub-01")?;
    for n in 0..30 {
        fs::write(derived.join(format!("f{n}.txt")), b"x")?;
    }
    fs::write(sandbox.work().join("data/iris/notes.txt"), b"mine")?;
    let Some(screen) = sandbox.on_a_terminal(&["status"])? else {
        return Ok(());
    };
    assert!(
        screen.contains("Extra data/iris/derivatives/ · 30 files"),
        "{screen}"
    );
    assert!(screen.contains("Extra data/iris/notes.txt"), "{screen}");
    Ok(())
}
