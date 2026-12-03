//! `status`: what differs from data.lock, as rows, as json and in each place a project may stand.

use std::fs;

use crate::project::{IRIS, PATH, added, clone, git_warnings, named_folder, parts};
use crate::support::{Result, Sandbox, Server, delete, file, json, sha256_hex, text};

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
    if crate::merge::ok(&sandbox, &["init", "-q"])?.is_none() {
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
    crate::merge::ok(&sandbox, &["add", "data.toml", "data.lock"])?;
    crate::merge::ok(&sandbox, &["commit", "-qm", "iris"])?;
    let [part] = parts(&sandbox)?.try_into().map_err(|_| "one list")?;

    let status = json(&sandbox.run(&["--json", "status"])?)?;
    assert_eq!(
        git_warnings(&status),
        [format!(
            "data.lock names {part}, which git does not have; run `git add data.lock.d`, then commit it with data.lock, since a clone without it cannot read data.lock"
        )]
    );
    crate::merge::ok(&sandbox, &["add", "data.lock.d"])?;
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
    let in_git = crate::merge::ok(&sandbox, &["init", "-q"])?.is_some();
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
        crate::merge::ok(&sandbox, &["add", "data.lock.d"])?;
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
