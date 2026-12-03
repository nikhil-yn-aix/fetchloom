//! a project's commands together: where a project is found, what `-C` names, git, the cache a
//! project shares and datasets that wait for a list. `sync.rs`, `lock.rs` and `status.rs` hold the
//! scenarios of those commands.

use std::fs;

use crate::support::{
    Result, Routes, Sandbox, Server, add_ok, delete, edit, file, json, reply, sha256_hex, text,
    zip_of,
};
#[cfg(unix)]
use crate::support::{Running, wait_until};

pub(crate) const IRIS: &[u8] = b"sepal_length,species\n5.1,setosa\n";
pub(crate) const PATH: &str = "/files/iris.csv";

/// a project with iris added from `server`, whose first response serves it. later commands may
/// reach the server through data.toml and data.lock.
pub(crate) fn added(sandbox: &Sandbox, server: &Server) -> Result {
    add_ok(sandbox, &server.url)
}

/// copies data.toml and data.lock into a new folder, as a fresh clone of the project would.
pub(crate) fn clone(sandbox: &Sandbox, name: &str) -> Result<std::path::PathBuf> {
    let folder = sandbox.folder(name)?;
    for file in ["data.toml", "data.lock"] {
        fs::copy(sandbox.work().join(file), folder.join(file))?;
    }
    Ok(folder)
}

/// list tells apart two links that differ in a harmless query value, and hides a token.
#[test]
fn list_shows_a_harmless_query_and_hides_a_token() -> Result {
    let sandbox = Sandbox::new()?;
    fs::write(
        sandbox.work().join("data.toml"),
        "[datasets.one]\nref = \"https://lab.example/x.csv?n=1\"\n\n[datasets.two]\nref = \"https://lab.example/x.csv?n=2\"\n\n[datasets.private]\nref = \"https://lab.example/y.csv?n=3&access_token=canary\"\n",
    )?;
    let output = sandbox.run(&["--json", "list"])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
    let document = json(&output)?;
    let refs: Vec<&str> = document["result"]["datasets"]
        .as_array()
        .ok_or("no datasets")?
        .iter()
        .filter_map(|dataset| dataset["ref"].as_str())
        .collect();
    assert_eq!(
        refs,
        [
            "https://lab.example/x.csv?n=1",
            "https://lab.example/y.csv?n=3&access_token=***",
            "https://lab.example/x.csv?n=2"
        ]
    );
    assert!(!text(&sandbox.run(&["list"])?.stdout)?.contains("canary"));
    Ok(())
}

#[test]
fn list_shows_each_dataset_with_its_source_and_size() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let listed = sandbox.run(&["list"])?;
    assert_eq!(listed.status.code(), Some(0));
    let stdout = text(&listed.stdout)?;
    assert!(stdout.starts_with("iris  "), "{stdout}");
    assert!(stdout.contains("1 file · 32 B  data/iris"), "{stdout}");
    let document = json(&sandbox.run(&["--json", "list"])?)?;
    let dataset = &document["result"]["datasets"][0];
    assert_eq!(dataset["name"], "iris");
    assert_eq!(dataset["ref"], server.url.as_str());
    assert_eq!(dataset["files"], 1);
    assert_eq!(dataset["bytes"], IRIS.len());
    assert_eq!(dataset["folder"], "data/iris");
    assert_eq!(dataset["locked_files"][0]["path"], "iris.csv");
    assert_eq!(dataset["locked_files"][0]["size"], IRIS.len());
    assert_eq!(dataset["locked_files"][0]["sha256"], sha256_hex(IRIS));
    assert_eq!(dataset["locked_files"][0]["url"], server.url.as_str());
    assert!(dataset.get("title").is_some(), "{dataset}");
    assert_eq!(
        dataset["access"], "unknown",
        "a plain link says nothing of it"
    );
    let lock = sandbox.work().join("data.lock");
    let pinned = fs::read_to_string(&lock)?;
    fs::write(
        &lock,
        pinned.replace("\nlocked = ", "\naccess = \"terms\"\nlocked = "),
    )?;
    let document = json(&sandbox.run(&["--json", "list"])?)?;
    assert_eq!(document["result"]["datasets"][0]["access"], "terms");
    fs::write(&lock, pinned)?;
    let one = sandbox.run(&["list", "iris"])?;
    assert_eq!(one.status.code(), Some(0), "{}", text(&one.stderr)?);
    assert_eq!(text(&one.stdout)?, "iris.csv  32 B\n");
    let document = json(&sandbox.run(&["--json", "list", "iris"])?)?;
    assert_eq!(
        document["result"]["datasets"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(document["result"]["datasets"][0]["name"], "iris");
    let unknown = sandbox.run(&["list", "irs"])?;
    assert_eq!(unknown.status.code(), Some(2));
    assert!(
        text(&unknown.stderr)?.contains("fetchloom list iris"),
        "{}",
        text(&unknown.stderr)?
    );
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn get_offers_to_pin_a_download_in_the_project_it_ran_in() -> Result {
    let sandbox = Sandbox::new()?;
    let responses = vec![
        file(IRIS, "\"v1\""),
        file(IRIS, "\"v1\""),
        file(IRIS, "\"v1\""),
    ];
    let server = Server::start(PATH, responses)?;
    let Some(outside) = sandbox.on_a_terminal(&["get", &server.url])? else {
        return Ok(());
    };
    assert!(
        outside.contains("next: to pin this dataset in a project, run `fetchloom add "),
        "{outside}"
    );
    assert!(sandbox.run(&["add", &server.url])?.status.success());

    let inside = sandbox
        .on_a_terminal(&["get", &server.url, "--dir", "again"])?
        .unwrap_or_default();

    assert!(
        inside.contains("next: to pin it in this project instead, run `fetchloom add "),
        "{inside}"
    );
    Ok(())
}

/// a pipe, `-q` and `--json` never get a `next:` line, so what scripts read stays the same.
#[test]
fn the_next_step_is_told_only_at_a_terminal() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    for args in [
        &["add", server.url.as_str()][..],
        &["lock"],
        &["sync"],
        &["remove", "iris"],
        &["get", server.url.as_str()],
    ] {
        let output = sandbox.run(args)?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(0), "{args:?}: {stderr}");
        assert!(!stderr.contains("next:"), "{args:?}: {stderr}");
    }
    #[cfg(target_os = "linux")]
    {
        let sandbox = Sandbox::new()?;
        let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
        if let Some(screen) = sandbox.on_a_terminal(&["add", &server.url])? {
            // the server is on this machine, so anyone who clones lists it in their settings
            let origin = server.url.trim_end_matches(PATH);
            assert!(
                screen.contains(&format!(
                    "\n  next: commit data.toml and data.lock; anyone who clones runs `fetchloom settings set allowed_origins {origin}`, plus any origins they already allow, then `fetchloom sync`\n"
                )),
                "{screen}"
            );
            for args in [
                &["-q", "remove", "iris"][..],
                &["--json", "add", &server.url],
            ] {
                let screen = sandbox.on_a_terminal(args)?.unwrap_or_default();
                assert!(!screen.contains("next:"), "{args:?}: {screen}");
            }
        }
    }
    Ok(())
}

#[test]
fn a_fresh_clone_gets_the_same_bytes_without_downloading_them_again() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let warm = clone(&sandbox, "warm")?;
    let document = json(&sandbox.command_in(&warm, &["--json", "sync"]).output()?)?;
    assert_eq!(document["status"], "ok");
    assert_eq!(
        document["work"]["requests"], 0,
        "the cache already holds iris"
    );
    let links = sandbox.links()?;
    assert_eq!(
        document["work"]["copies"],
        u64::from(!links.reflink && !links.hardlink),
        "a link costs no disk where the drive makes one"
    );
    assert_eq!(
        fs::read(warm.join("data").join("iris").join("iris.csv"))?,
        IRIS
    );
    let cold = clone(&sandbox, "cold")?;
    let output = sandbox
        .command_in(&cold, &["--json", "sync"])
        .env("FETCHLOOM_CACHE", sandbox.folder("other-cache")?)
        .output()?;
    assert_eq!(json(&output)?["work"]["requests"], 1);
    assert_eq!(
        fs::read(cold.join("data").join("iris").join("iris.csv"))?,
        IRIS
    );
    Ok(())
}

/// the folder a suggested `fetchloom -C <folder> ...` names, unquoted, from the help `told`
/// gives before `then`.
pub(crate) fn named_folder(told: &str, then: &str) -> Option<std::path::PathBuf> {
    let (_, after) = told.split_once("`fetchloom -C ")?;
    let (quoted, _) = after.split_once(then)?;
    let unquoted = quoted
        .strip_prefix(['"', '\''])
        .and_then(|inner| inner.strip_suffix(['"', '\'']))
        .unwrap_or(quoted);
    Some(std::path::PathBuf::from(unquoted))
}

/// a plain `sync --force` pasted where fetchloom ran could force another project's files.
#[test]
fn a_force_after_a_run_with_c_names_its_project() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let placed = sandbox.work().join("data").join("iris").join("iris.csv");
    // editors save by writing a new file in place of the old one
    delete(&placed)?;
    fs::write(&placed, "my own notes\n")?;
    let elsewhere = sandbox.folder("elsewhere")?;
    let work = sandbox.work();
    let project = fs::canonicalize(&work)?;
    let typed = work.to_string_lossy();
    for (args, then) in [
        (["-C", &typed, "sync"], " sync --force` discards your edit"),
        (["-C", &typed, "status"], " sync --force` to replace"),
    ] {
        let output = sandbox.command_in(&elsewhere, &args).output()?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
        let told = text(&output.stderr)?;
        let named = named_folder(&told, then).ok_or_else(|| format!("no -C in {told}"))?;
        assert_eq!(fs::canonicalize(named)?, project, "{told}");
    }
    // an edit is told of once, so the sync inside tells of a new one
    delete(&placed)?;
    fs::write(&placed, "my own notes, again\n")?;
    let inside = text(&sandbox.run(&["sync"])?.stderr)?;
    assert!(
        inside.contains("`fetchloom sync --force` discards your edit"),
        "{inside}"
    );
    assert_eq!(fs::read_to_string(&placed)?, "my own notes, again\n");
    Ok(())
}

/// two datasets imported from folders of this machine, birds and cows, each one file.
#[cfg(target_os = "linux")]
fn birds_and_cows(sandbox: &Sandbox) -> Result {
    for name in ["birds", "cows"] {
        let folder = sandbox.folder(name)?;
        fs::write(folder.join(format!("{name}.csv")), format!("{name}\n"))?;
        let output = sandbox.run(&["add", &format!("../{name}")])?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    }
    Ok(())
}

/// a hint must work as typed in the folder the person ran fetchloom from.
#[cfg(target_os = "linux")]
#[test]
fn hints_after_a_run_with_c_name_the_project_and_the_dataset_placed() -> Result {
    let sandbox = Sandbox::new()?;
    birds_and_cows(&sandbox)?;
    let work = sandbox.work();
    let typed = work.to_string_lossy();
    let cows = work.join("data").join("cows").join("cows.csv");
    delete(&cows)?;
    let elsewhere = sandbox.folder("elsewhere")?;
    let on_a_terminal =
        |args: &[&str]| sandbox.on_a_terminal_running(&sandbox.command_in(&elsewhere, args));
    let Some(status) = on_a_terminal(&["-C", &typed, "status"])? else {
        return Ok(());
    };
    assert!(
        status.contains(&format!("hint: `fetchloom -C {typed} sync` places missing")),
        "{status}"
    );
    let alone = on_a_terminal(&["-C", &typed])?.unwrap_or_default();
    assert!(
        alone.contains(&format!(
            "hint: `fetchloom -C {typed} sync` puts the pinned files in data/; `fetchloom -C {typed} status` lists them"
        )),
        "{alone}"
    );
    let synced = on_a_terminal(&["-C", &typed, "sync"])?.unwrap_or_default();
    assert!(
        synced.contains(&format!(
            "next: `fetchloom -C {typed} path cows` tells your scripts where cows is"
        )),
        "{synced}"
    );
    Ok(())
}

/// after `-C`, a help names fetchloom's commands with the project's folder and another program's
/// paths whole, so each runs as written from the folder the person ran fetchloom in.
#[cfg(target_os = "linux")]
#[test]
fn helps_after_a_run_with_c_reach_the_project_from_where_it_ran() -> Result {
    let sandbox = Sandbox::new()?;
    let work = sandbox.work();
    let typed = work.to_string_lossy().into_owned();
    let elsewhere = sandbox.folder("elsewhere")?;
    let told = |args: &[&str]| -> Result<String> {
        let output = sandbox.command_in(&elsewhere, args).output()?;
        text(&output.stderr)
    };
    fs::write(work.join("data.toml"), "[datasets]\n")?;
    fs::write(work.join("data.lock"), "version = [\n")?;
    let broken = told(&["-C", &typed, "sync"])?;
    assert!(
        broken.contains(&format!("delete it and run `fetchloom -C {typed} lock`")),
        "{broken}"
    );
    fs::remove_file(work.join("data.lock"))?;
    let ours = told(&["-C", &typed, "lock", "--ours", "iris"])?;
    assert!(
        ours.contains(&format!("run `fetchloom -C {typed} lock` without them")),
        "{ours}"
    );
    // a bare word naming a folder may be search words too, so it is refused with the path
    let visits = work.join("visits");
    fs::create_dir_all(&visits)?;
    fs::write(visits.join("a.csv"), "a\n")?;
    let inside = told(&["-C", &typed, "add", "visits"])?;
    assert!(
        inside.contains(&format!(
            "run `fetchloom -C {typed} add ./visits` to pin it"
        )),
        "{inside}"
    );
    Ok(())
}

/// after `-C`, a git command a warning gives names the project's folder, so pasted as printed in
/// the folder the person ran fetchloom in it reaches the project's repository.
#[cfg(target_os = "linux")]
#[test]
fn git_commands_after_a_run_with_c_reach_the_project() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    sandbox.allow(&server.url);
    if crate::merge::ok(&sandbox, &["init", "-q"])?.is_none() {
        return Ok(());
    }
    let work = sandbox.work();
    let typed = work.to_string_lossy().into_owned();
    let elsewhere = sandbox.folder("elsewhere")?;
    let run = |args: &[&str]| -> Result<Vec<String>> {
        let mut command = sandbox.command_in(
            &elsewhere,
            &[&["-C", typed.as_str(), "--json"][..], args].concat(),
        );
        command.env("FETCHLOOM_TEST_INLINE", "0");
        for name in crate::merge::git_variables() {
            command.env_remove(name);
        }
        let output = command.output()?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
        Ok(crate::support::warned(&json(&output)?))
    };
    // the one warning that says to run `command`, which then runs as printed where fetchloom ran
    let paste = |warnings: &[String], command: &str| -> Result {
        let giving: Vec<&String> = warnings
            .iter()
            .filter(|warning| warning.contains(&format!("run `{command}`")))
            .collect();
        assert_eq!(giving.len(), 1, "{command} in {warnings:?}");
        let words: Vec<&str> = command.split(' ').skip(1).collect();
        let output = crate::merge::git(&sandbox, &elsewhere, &words)?.ok_or("no git")?;
        assert!(
            output.status.success(),
            "{command}: {}",
            text(&output.stderr)?
        );
        Ok(())
    };
    let added = run(&["add", &server.url])?;
    paste(&added, &format!("git -C {typed} add data.lock.d"))?;
    assert_eq!(
        git_warnings(&json(&sandbox.run(&["--json", "status"])?)?),
        Vec::<String>::new()
    );
    crate::merge::ok(&sandbox, &["commit", "-qam", "added"])?;
    let stale = "data.lock.d/iris.0123456789ab.tsv.zst";
    fs::write(work.join(stale), b"a list of another data.lock")?;
    crate::merge::ok(&sandbox, &["add", stale])?;
    crate::merge::ok(&sandbox, &["commit", "-qm", "stale"])?;
    paste(&run(&["status"])?, &format!("git -C {typed} rm {stale}"))?;
    assert!(!work.join(stale).exists(), "git rm deletes it");
    fs::write(work.join("tracked.csv"), b"length\n1.4\n")?;
    crate::merge::ok(&sandbox, &["add", "tracked.csv"])?;
    paste(
        &run(&["add", "./tracked.csv"])?,
        &format!("git -C {typed} rm -r --cached tracked.csv"),
    )?;
    let listed =
        crate::merge::git(&sandbox, &work, &["ls-files", "tracked.csv"])?.ok_or("no git")?;
    assert_eq!(text(&listed.stdout)?, "", "git no longer tracks it");
    Ok(())
}

/// the folder the last `fetchloom -C <folder> ...` before `then` in `told` names, unquoted.
fn folder_before(told: &str, then: &str) -> Option<std::path::PathBuf> {
    let (before, _) = told.split_once(then)?;
    let (_, quoted) = before.rsplit_once("`fetchloom -C ")?;
    let unquoted = quoted
        .strip_prefix(['"', '\''])
        .and_then(|inner| inner.strip_suffix(['"', '\'']))
        .unwrap_or(quoted);
    Some(std::path::PathBuf::from(unquoted))
}

/// a run of [`every_command_a_run_with_c_suggests_names_the_project`]: text to add to the end of
/// a project file first, the command line after `-C <folder>`, and what follows the folder in
/// the command it suggests.
type WithC<'a> = (Option<(&'a str, &'a str)>, Vec<&'a str>, &'a str);

/// a help or an error names the project after -C as a hint does, whichever command gave it.
#[test]
fn every_command_a_run_with_c_suggests_names_the_project() -> Result {
    let sandbox = Sandbox::new()?;
    let server = crate::support::Routes::start(vec![
        (PATH.to_owned(), file(IRIS, "\"v1\"")),
        (
            "/files/wine.csv".to_owned(),
            file(b"alcohol\n14.2\n", "\"w1\""),
        ),
    ])?;
    let iris = format!("{}{PATH}", server.url);
    let wine = format!("{}/files/wine.csv", server.url);
    let new = format!("{}/files/new.csv", server.url);
    let zeros = "0".repeat(64);
    let work = sandbox.work();
    let project = fs::canonicalize(&work)?;
    let elsewhere = sandbox.folder("elsewhere")?;
    let more = format!("\n[datasets.wine]\nref = \"{wine}\"\n");
    let cases: [WithC<'_>; 8] = [
        (None, vec!["add", &iris], " path iris`"),
        (
            None,
            vec!["add", &wine, "--as", "iris"],
            " remove iris` first",
        ),
        (None, vec!["exclude", "data/iris/iris.csv"], " remove iris`"),
        (None, vec!["path", "/iris"], " path iris` or"),
        (
            None,
            vec!["get", &iris, &wine, "--sha256", &zeros],
            " get --sha256` for each",
        ),
        (
            None,
            vec!["--offline", "add", &new],
            " get <link> --offline` reuses",
        ),
        (
            Some(("data.toml", &more)),
            vec!["export"],
            " lock` and commit data.lock, then export again",
        ),
        (
            Some(("data.lock", "<<<<<<< ours\n=======\n>>>>>>> theirs\n")),
            vec!["status"],
            " lock`, which merges both sides",
        ),
    ];
    let typed = work.to_string_lossy();
    for (appended, args, then) in cases {
        if let Some((name, text)) = appended {
            let mut written = fs::OpenOptions::new().append(true).open(work.join(name))?;
            std::io::Write::write_all(&mut written, text.as_bytes())?;
        }
        let line = [vec!["-C", &typed], args.clone()].concat();
        let told = text(&sandbox.command_in(&elsewhere, &line).output()?.stderr)?;
        let named = folder_before(&told, then).ok_or_else(|| format!("{args:?}: {told}"))?;
        assert_eq!(fs::canonicalize(named)?, project, "{args:?}: {told}");
    }
    Ok(())
}

/// a hardlink is the cache's own copy, shared by every project placing the file, so an edit
/// through it damages that copy. a reflink or a copy is the project's own, and its edit stays.
#[test]
fn an_edit_in_place_through_a_shared_link_is_put_back_and_kept_beside_it() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    sandbox.allow(&server.url);
    let added = json(&sandbox.run(&["--json", "add", &server.url])?)?;
    let placed = sandbox.work().join("data").join("iris").join("iris.csv");
    edit(&placed, b"changed in place\n")?;
    let status = text(&sandbox.run(&["status"])?.stdout)?;
    let preview = text(&sandbox.run(&["sync", "--dry-run"])?.stderr)?;
    let synced = json(&sandbox.run(&["--json", "sync"])?)?;
    let placement = &synced["result"]["placement"];
    if added["work"]["hardlinks"] == 1 {
        assert!(
            status.contains(
                "Damaged data/iris/iris.csv · linked to the cache's copy, which was changed"
            ),
            "{status}"
        );
        assert!(
            preview.contains(
                "data/iris/iris.csv would be put back as pinned: it is linked to the cache's copy, \
                 which was changed. the changed copy would be kept as data/iris/iris.csv.changed"
            ),
            "{preview}"
        );
        assert_eq!(
            placement["restored"],
            serde_json::json!(["data/iris/iris.csv"])
        );
        assert_eq!(
            placement["changed_copies"],
            serde_json::json!([
                {"path": "data/iris/iris.csv", "kept_as": "data/iris/iris.csv.changed"}
            ])
        );
        assert_eq!(fs::read(&placed)?, IRIS);
        assert_eq!(
            fs::read(placed.with_file_name("iris.csv.changed"))?,
            b"changed in place\n",
            "the edit is kept, not dropped"
        );
        assert_eq!(
            server.requests().len(),
            2,
            "the changed copy is downloaded again"
        );
    } else {
        assert_eq!(
            placement["kept"][0]["reason"], "changed",
            "a reflink or a copy is this project's own"
        );
        assert_eq!(fs::read(&placed)?, b"changed in place\n");
    }
    Ok(())
}

#[test]
fn a_kept_changed_copy_never_replaces_a_file_already_there() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    sandbox.allow(&server.url);
    let added = json(&sandbox.run(&["--json", "add", &server.url])?)?;
    if added["work"]["hardlinks"] != 1 {
        return crate::support::skipped(
            "placed-hardlinks",
            "this disk places no read-only file as a hardlink",
        );
    }
    let placed = sandbox.work().join("data").join("iris").join("iris.csv");
    fs::write(placed.with_file_name("iris.csv.changed"), "my notes\n")?;
    edit(&placed, b"changed in place\n")?;
    let synced = sandbox.run(&["sync"])?;
    let stderr = text(&synced.stderr)?;
    assert_eq!(synced.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains("the changed copy is kept as data/iris/iris.csv.changed.2\n  help: if no one meant to change the file, delete data/iris/iris.csv.changed.2; to edit a dataset's files, set copy = true for it in data.toml\n"),
        "{stderr}"
    );
    assert_eq!(
        fs::read_to_string(placed.with_file_name("iris.csv.changed"))?,
        "my notes\n"
    );
    assert_eq!(
        fs::read(placed.with_file_name("iris.csv.changed.2"))?,
        b"changed in place\n"
    );
    assert_eq!(fs::read(&placed)?, IRIS);
    Ok(())
}

#[test]
fn an_edit_to_a_placed_file_never_spreads_to_other_projects() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let placed = sandbox.work().join("data").join("iris").join("iris.csv");
    let mut edited = IRIS.to_vec();
    edited[0] = b'S';
    edit(&placed, &edited)?;
    let output = sandbox.run(&["sync", "--force"])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    assert_eq!(fs::read(&placed)?, IRIS, "the locked bytes are back");
    // only a hardlink is the cached object itself, so only an edit through one damages the
    // object, which the next sync then downloads again
    let links = sandbox.links()?;
    let hardlinked = links.hardlinks_read_only();
    assert_eq!(server.requests().len(), if hardlinked { 2 } else { 1 });
    let other = clone(&sandbox, "other")?;
    sandbox.command_in(&other, &["sync"]).output()?;
    assert_eq!(
        fs::read(other.join("data").join("iris").join("iris.csv"))?,
        IRIS
    );
    Ok(())
}

#[test]
fn changed_bytes_from_a_source_that_states_md5_get_the_same_fix() -> Result {
    let sandbox = Sandbox::new()?;
    let same_size = b"sepal_length,species\n4.9,setosa\n";
    assert_eq!(same_size.len(), IRIS.len());
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(same_size, "\"v2\"")])?;
    added(&sandbox, &server)?;
    // zenodo, figshare and dataverse state an MD5, which data.lock keeps beside the SHA-256
    let lock = sandbox.work().join("data.lock");
    let text_before = fs::read_to_string(&lock)?;
    fs::write(
        &lock,
        text_before.replace(
            ", url = ",
            ", md5 = \"0773746ec982652e1c31c2c7bbaacc9c\", url = ",
        ),
    )?;
    let cold = clone(&sandbox, "cold")?;
    let output = sandbox
        .command_in(&cold, &["sync"])
        .env("FETCHLOOM_CACHE", sandbox.folder("other-cache")?)
        .output()?;
    assert_eq!(output.status.code(), Some(30));
    let stderr = text(&output.stderr)?;
    assert!(
        stderr.contains("is not the file data.lock records"),
        "{stderr}"
    );
    assert!(stderr.contains("fetchloom lock --upgrade iris"), "{stderr}");
    Ok(())
}

#[test]
fn offline_uses_the_cache_or_says_what_is_missing() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let warm = clone(&sandbox, "warm")?;
    let output = sandbox.command_in(&warm, &["--offline", "sync"]).output()?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    let cold = clone(&sandbox, "cold")?;
    let output = sandbox
        .command_in(&cold, &["--offline", "sync"])
        .env("FETCHLOOM_CACHE", sandbox.folder("other-cache")?)
        .output()?;
    assert_eq!(output.status.code(), Some(20));
    assert_eq!(
        server.requests().len(),
        1,
        "offline never touches the network"
    );
    let stderr = text(&output.stderr)?;
    sandbox.filters().bind(|| insta::assert_snapshot!(stderr));
    Ok(())
}

/// sync and status must not call data.toml changed when the owner never committed data.lock.
#[test]
fn a_clone_without_data_lock_says_nothing_pins_its_files() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let clone = sandbox.folder("clone")?;
    fs::copy(sandbox.work().join("data.toml"), clone.join("data.toml"))?;

    let locked = sandbox.command_in(&clone, &["sync", "--locked"]).output()?;
    assert_eq!(locked.status.code(), Some(1));
    let status = sandbox.command_in(&clone, &["status"]).output()?;
    assert_eq!(status.status.code(), Some(0));
    let streams = format!(
        "{}status stdout:\n{}status stderr:\n{}",
        text(&locked.stderr)?,
        text(&status.stdout)?,
        text(&status.stderr)?
    );
    sandbox.filters().bind(|| insta::assert_snapshot!(streams));
    assert!(
        !clone.join("data.lock").exists(),
        "neither writes data.lock"
    );
    Ok(())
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
    crate::support::warned(value)
        .into_iter()
        .filter(|warning| warning.contains("git does not have"))
        .collect()
}

/// a script is told by a warning and a person at a terminal by the `next:` line.
#[test]
fn a_new_list_git_does_not_have_is_named_at_the_end() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, (0..3).map(|_| file(IRIS, "\"v1\"")).collect())?;
    sandbox.allow(&server.url);
    let listed = |args: &[&str]| {
        let mut command = sandbox.command(args);
        command.env("FETCHLOOM_TEST_INLINE", "0");
        command
    };
    let ran = |args: &[&str]| -> Result<serde_json::Value> {
        let output = listed(args).output()?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
        json(&output)
    };
    let outside = ran(&["--json", "add", &server.url, "--as", "first"])?;
    assert_eq!(
        git_warnings(&outside),
        Vec::<String>::new(),
        "no repository"
    );
    if crate::merge::ok(&sandbox, &["init", "-q"])?.is_none() {
        return Ok(());
    }
    crate::merge::ok(&sandbox, &["add", "."])?;
    crate::merge::ok(&sandbox, &["commit", "-qm", "first"])?;
    let before = parts(&sandbox)?;

    let second = ran(&["--json", "add", &server.url, "--as", "second"])?;
    let part = parts(&sandbox)?
        .into_iter()
        .find(|part| !before.contains(part))
        .ok_or("no new list")?;
    assert_eq!(
        git_warnings(&second),
        [format!(
            "git does not have {part}, which data.lock names now; run `git add data.lock.d` before you commit, since `git commit -a` leaves new files out"
        )]
    );
    let again = ran(&["--json", "sync"])?;
    assert_eq!(
        git_warnings(&again),
        Vec::<String>::new(),
        "nothing new written"
    );
    #[cfg(target_os = "linux")]
    {
        crate::merge::ok(&sandbox, &["add", "."])?;
        crate::merge::ok(&sandbox, &["commit", "-qm", "second"])?;
        let Some(told) =
            sandbox.on_a_terminal_running(&listed(&["add", &server.url, "--as", "third"]))?
        else {
            return Ok(());
        };
        let next = told.lines().last().unwrap_or_default();
        assert!(
            next.starts_with("  next: run `git add data.lock.d` before you commit: git does not have data.lock.d/third."),
            "{told}"
        );
    }
    Ok(())
}

/// a removal that deletes the last list git has names data.lock.d among the files to commit,
/// since a commit of data.toml and data.lock alone leaves the deleted list in the repository.
#[cfg(target_os = "linux")]
#[test]
fn a_removal_that_deletes_a_list_git_has_says_to_commit_data_lock_d() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    sandbox.allow(&server.url);
    if crate::merge::ok(&sandbox, &["init", "-q"])?.is_none() {
        return Ok(());
    }
    let added = sandbox
        .command(&["add", &server.url, "--as", "first"])
        .env("FETCHLOOM_TEST_INLINE", "0")
        .output()?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    crate::merge::ok(&sandbox, &["add", "."])?;
    crate::merge::ok(&sandbox, &["commit", "-qm", "first"])?;
    let Some(told) = sandbox.on_a_terminal_running(&sandbox.command(&["remove", "first"]))? else {
        return Ok(());
    };
    assert!(!sandbox.work().join("data.lock.d").exists(), "{told}");
    let next = told.lines().last().unwrap_or_default();
    assert!(
        next.starts_with("  next: commit data.toml, data.lock and data.lock.d;"),
        "{told}"
    );
    Ok(())
}

/// the source serves other bytes now, which a relock that asked it would pin. a sync of the new
/// name alone moves the pin as a sync of all does, so the data.lock it asks to commit passes
/// `lock --check`.
#[test]
fn a_renamed_dataset_keeps_its_pin_without_asking_the_source() -> Result {
    let sandbox = Sandbox::new()?;
    let changed = || file(b"species\nsetosa\n", "\"v2\"");
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), changed(), changed()])?;
    added(&sandbox, &server)?;
    let manifest = sandbox.work().join("data.toml");
    let rename = |from: &str, to: &str| -> Result {
        let text = fs::read_to_string(&manifest)?;
        let table = format!("[datasets.{from}]\n");
        assert!(text.contains(&table), "{text}");
        fs::write(
            &manifest,
            text.replace(&table, &format!("[datasets.{to}]\n")),
        )?;
        Ok(())
    };
    let pinned = |name: &str| -> Result<bool> {
        let lock = fs::read_to_string(sandbox.work().join("data.lock"))?;
        Ok(lock.contains(&format!("name = \"{name}\"")) && lock.contains(&sha256_hex(IRIS)))
    };

    rename("iris", "flowers")?;
    let synced = sandbox.run(&["sync"])?;
    let stderr = text(&synced.stderr)?;
    assert_eq!(synced.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains("Renamed iris to flowers in data.lock · its pin stays\n"),
        "{stderr}"
    );
    assert!(pinned("flowers")? && !pinned("iris")?);
    assert_eq!(
        fs::read(sandbox.work().join("data/flowers/iris.csv"))?,
        IRIS
    );
    assert_eq!(sandbox.run(&["lock", "--check"])?.status.code(), Some(0));

    rename("flowers", "petals")?;
    let named = sandbox.run(&["sync", "petals"])?;
    let stderr = text(&named.stderr)?;
    assert_eq!(named.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains("Renamed flowers to petals in data.lock · its pin stays\n"),
        "{stderr}"
    );
    assert!(pinned("petals")? && !pinned("flowers")?);
    assert_eq!(sandbox.run(&["lock", "--check"])?.status.code(), Some(0));
    // the named sync leaves the old name's files, which a plain sync then removes
    let old = sandbox.work().join("data/flowers/iris.csv");
    assert!(old.exists());
    let synced = sandbox.run(&["sync", "--locked"])?;
    assert_eq!(synced.status.code(), Some(0), "{}", text(&synced.stderr)?);
    assert!(!old.exists());
    assert_eq!(fs::read(sandbox.work().join("data/petals/iris.csv"))?, IRIS);
    assert_eq!(server.requests().len(), 1, "only the add asked the source");
    Ok(())
}

/// a script running the `fix` would undo `--locked`, so only the help names the ways on.
#[test]
fn a_locked_run_never_offers_a_fix_that_changes_data_lock() -> Result {
    let sandbox = Sandbox::new()?;
    let changed = || file(b"species\nsetosa\n", "\"v2\"");
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), changed()])?;
    added(&sandbox, &server)?;
    let work = sandbox.work();
    let (manifest, pins) = (work.join("data.toml"), work.join("data.lock"));
    let (asked, pinned) = (fs::read_to_string(&manifest)?, fs::read_to_string(&pins)?);
    let stops = |args: &[&str], kind: &str| -> Result {
        let output = sandbox.run(args)?;
        let error = &json(&output)?["errors"][0];
        assert_eq!(error["kind"], kind, "{args:?}: {error}");
        assert_eq!(error["fix"], serde_json::Value::Null, "{args:?}: {error}");
        assert!(error["help"].is_string(), "{args:?}: {error}");
        Ok(())
    };

    fs::write(
        &manifest,
        asked.replacen(
            "[datasets.iris]\n",
            "[datasets.iris]\nselect = \"*.csv\"\n",
            1,
        ),
    )?;
    for args in [
        &["--json", "sync", "--locked"][..],
        &["--json", "path", "--locked", "iris"],
    ] {
        stops(args, "lock.outdated")?;
    }
    fs::write(
        &manifest,
        format!("<<<<<<< HEAD\n{asked}=======\n{asked}>>>>>>> theirs\n"),
    )?;
    stops(&["--json", "sync", "--locked"], "project.invalid")?;
    fs::write(&manifest, &asked)?;
    delete(&pins)?;
    stops(&["--json", "sync", "--locked"], "lock.outdated")?;
    stops(&["--json", "path", "--locked", "iris"], "lock.outdated")?;
    fs::write(&pins, &pinned)?;
    let cold = clone(&sandbox, "cold")?;
    let output = sandbox
        .command_in(&cold, &["--json", "sync", "--locked", "iris"])
        .env("FETCHLOOM_CACHE", sandbox.folder("other-cache")?)
        .output()?;
    let error = &json(&output)?["errors"][0];
    assert_eq!(error["kind"], "integrity.mismatch", "{error}");
    assert_eq!(error["fix"], serde_json::Value::Null, "{error}");
    Ok(())
}

/// a record in .fetchloom/owner that no fetchloom writes, as a clone can carry, keeps nobody out:
/// the command removes it, says so once, and goes on.
#[test]
fn an_owner_record_no_fetchloom_writes_is_removed_with_a_warning() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let owner = sandbox.work().join(".fetchloom").join("owner");
    fs::write(&owner, "{\"os\": \"plan9\"}")?;
    let output = sandbox.run(&["--json", "sync"])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
    let document = json(&output)?;
    assert_eq!(
        crate::support::warned(&document),
        [format!(
            "removed {}, which no fetchloom wrote for this folder, as a cloned or copied project can hold, and went on",
            owner.display()
        )],
        "{document}"
    );
    assert_eq!(crate::support::kinds(&document), ["project.owner_removed"]);
    assert!(!owner.exists());
    Ok(())
}

/// a record another system wrote, as a project copied from windows to a linux disk carries, for a
/// folder this system cannot match with its own, holds the project for no process this machine
/// runs or can check, so a command stops at once rather than wait for ever, says what to do, and
/// leaves the record for a person to judge.
#[test]
fn another_systems_owner_record_for_an_unmatched_folder_stops_at_once() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let owner = sandbox.work().join(".fetchloom").join("owner");
    let (os, folder) = if cfg!(windows) {
        ("linux", "/home/ada/cc")
    } else {
        ("windows", r"C:\Users\ada\cc")
    };
    let record = serde_json::json!({
        "os": os,
        "pid": 4242,
        "started": "2026-11-19T02:00:00Z",
        "command": "sync",
        "folder": { "inode": 1, "os": os, "path": folder },
    })
    .to_string();
    fs::write(&owner, &record)?;
    let output = sandbox.run(&["--json", "sync"])?;
    let document = json(&output)?;
    assert_eq!(output.status.code(), Some(50), "{document}");
    let error = &document["errors"][0];
    assert_eq!(error["kind"], "project.invalid", "{document}");
    assert_eq!(
        error["message"],
        format!(
            "`fetchloom sync` ({os}, pid 4242, started 2026-11-19T02:00:00Z) may be working in this project from another system, which this machine cannot check, so this command did not wait for it"
        )
    );
    assert_eq!(
        error["help"],
        format!(
            "if no fetchloom runs in this project there, as when the project was copied from that system, delete {}, then run `fetchloom --json sync` again",
            owner.display()
        )
    );
    assert_eq!(fs::read_to_string(&owner)?, record);
    Ok(())
}

/// a project begun outside git, by an add or by a sync of a hand-written data.toml, keeps each
/// dataset's folder out of git from its start, so a `git init` and `git add -A` right after it
/// commit no data file, and no .gitignore beside data.toml is written. the line that says so
/// waits for `-v` outside git.
#[test]
fn a_project_started_outside_git_keeps_its_data_out_of_a_later_commit() -> Result {
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    for (command, data_dir) in [("add", "data"), ("sync", "inputs")] {
        let sandbox = Sandbox::new()?;
        sandbox.allow(&server.url);
        let work = sandbox.work();
        let output = if command == "sync" {
            fs::write(
                work.join("data.toml"),
                format!(
                    "[project]\ndata_dir = \"{data_dir}\"\n\n[datasets.iris]\nref = \"{}\"\n",
                    server.url
                ),
            )?;
            sandbox.run(&["sync"])?
        } else {
            sandbox.run(&["add", &server.url])?
        };
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(0), "{command}: {stderr}");
        assert!(!stderr.contains("Ignored"), "{command}: {stderr}");
        assert!(!work.join(".gitignore").exists(), "{command}");
        assert_eq!(
            crate::support::marker(&work.join(data_dir).join("iris").join(".gitignore"))?,
            b"*\n",
            "{command}"
        );
        if crate::merge::ok(&sandbox, &["init", "-q"])?.is_some() {
            crate::merge::ok(&sandbox, &["add", "-A"])?;
            let staged = crate::merge::git(&sandbox, &work, &["diff", "--cached", "--name-only"])?
                .ok_or("git went away")?;
            assert_eq!(text(&staged.stdout)?, "data.lock\ndata.toml\n", "{command}");
        }
    }
    Ok(())
}

/// a .gitignore that is a link, as a cloned repository may hold one to a file of keys, is never
/// read or edited while fetchloom looks for a line hiding the data folder: the link and the file
/// it names stay as they were, and nothing is said of either.
#[cfg(unix)]
#[test]
fn a_linked_gitignore_is_never_read_or_edited() -> Result {
    let sandbox = Sandbox::new()?;
    let work = sandbox.work();
    fs::create_dir(work.join(".git"))?;
    let secret = sandbox.folder("outside")?.join("tokens");
    fs::write(&secret, "/data/\n")?;
    std::os::unix::fs::symlink(&secret, work.join(".gitignore"))?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    sandbox.allow(&server.url);
    let output = sandbox.run(&["--json", "add", &server.url])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
    assert_eq!(fs::read_to_string(&secret)?, "/data/\n");
    let link = fs::symlink_metadata(work.join(".gitignore"))?;
    assert!(link.is_symlink(), "the link was replaced");
    assert_eq!(fs::read_link(work.join(".gitignore"))?, secret);
    let document = json(&output)?;
    assert_eq!(
        crate::support::kinds(&document),
        Vec::<&str>::new(),
        "{document}"
    );
    assert_eq!(
        crate::support::marker(&work.join("data/iris/.gitignore"))?,
        b"*\n"
    );
    Ok(())
}

/// data.toml or data.lock as a link, as a cloned repository may hold one to a file of keys that
/// reads as TOML, is refused before a byte of what it names is read, by every command that reads
/// the project and in `--json` too: a refused line of data.toml, which an error shows, never
/// shows that file's text. `lock`, which reads both files before it merges, stops at once.
#[cfg(unix)]
#[test]
fn a_linked_data_toml_or_data_lock_is_refused_unread() -> Result {
    const SECRET: &str = "SEKRIT_A1";
    let sandbox = Sandbox::new()?;
    let work = sandbox.work();
    let keys = sandbox.folder("outside")?.join("secrets.toml");
    fs::write(&keys, format!("token = \"{SECRET}\"\n"))?;
    let elsewhere = sandbox.folder("elsewhere")?;
    fs::write(elsewhere.join("a.csv"), "a\n")?;
    let mirror = sandbox.folder("mirror")?;
    let commands: [&[&str]; 13] = [
        &["status"],
        &["sync"],
        &["lock"],
        &["lock", "--check"],
        &["list"],
        &["path", "x"],
        &["export"],
        &["audit"],
        &["remove", "x"],
        &["drop", "x"],
        &["exclude", "data/x/a.csv"],
        &["push", "--to", &mirror.to_string_lossy()],
        &["add", &elsewhere.to_string_lossy(), "--as", "y"],
    ];
    for name in ["data.toml", "data.lock"] {
        fs::write(
            work.join("data.toml"),
            "[datasets.x]\nref = \"https://example.org/x.csv\"\n",
        )?;
        let link = work.join(name);
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(&keys, &link)?;
        let refused = format!(
            "{} is a link, and fetchloom does not follow it",
            link.display()
        );
        for command in commands {
            for scripted in [false, true] {
                let mut args = command.to_vec();
                if scripted {
                    args.insert(0, "--json");
                }
                let output = sandbox.run(&args)?;
                let said = format!("{}{}", text(&output.stdout)?, text(&output.stderr)?);
                assert!(!said.contains(SECRET), "{name}, {args:?}: {said}");
                assert_eq!(output.status.code(), Some(50), "{name}, {args:?}: {said}");
                if scripted {
                    let document = json(&output)?;
                    assert_eq!(
                        document["errors"][0]["message"],
                        refused.as_str(),
                        "{document}"
                    );
                    assert_eq!(document["errors"][0]["kind"], "project.invalid");
                } else {
                    assert!(said.contains(&refused), "{name}, {args:?}: {said}");
                    assert!(
                        said.contains(&format!(
                            "help: check where {name} points: delete the link if it came with a clone, and put a real {name} in its place only if the link was yours"
                        )),
                        "{said}"
                    );
                }
            }
        }
        assert_eq!(fs::read_link(&link)?, keys, "{name} stays the link it was");
        assert!(!work.join("data").exists(), "{name}");
        fs::remove_file(&link)?;
    }
    assert_eq!(
        fs::read_to_string(&keys)?,
        format!("token = \"{SECRET}\"\n")
    );
    Ok(())
}

/// each command that places files makes the .gitignore of a dataset folder that lost it, and
/// says so inside git: `add` of a dataset data.toml has, `sync`, whose dry run says so first, and
/// `path`, which places the files it answers with first.
#[test]
fn every_command_that_places_files_keeps_the_dataset_folder_out_of_git() -> Result {
    for (command, data_dir) in [("add", "data"), ("sync", "data"), ("path", "inputs/raw")] {
        let sandbox = Sandbox::new()?;
        let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
        let work = sandbox.work();
        if data_dir != "data" {
            fs::write(
                work.join("data.toml"),
                format!("[project]\ndata_dir = \"{data_dir}\"\n"),
            )?;
        }
        added(&sandbox, &server)?;
        let folder = data_dir
            .split('/')
            .fold(work.clone(), |folder, part| folder.join(part))
            .join("iris");
        fs::remove_file(folder.join(".gitignore"))?;
        fs::create_dir(work.join(".git"))?;
        let line = format!(
            "Ignored {data_dir}/iris in git with {data_dir}/iris/.gitignore, which also hides files you put there\n"
        );
        let args = match command {
            "add" => vec!["add", server.url.as_str()],
            "sync" => {
                let previewed = text(&sandbox.run(&["sync", "--dry-run"])?.stderr)?;
                assert!(
                    previewed.contains(&format!("Would ignore {data_dir}/iris")),
                    "{previewed}"
                );
                assert!(!folder.join(".gitignore").exists());
                vec!["sync"]
            }
            _ => {
                delete(&folder.join("iris.csv"))?;
                vec!["path", "iris"]
            }
        };
        let output = sandbox.run(&args)?;
        let stderr = text(&output.stderr)?;
        assert!(output.status.success(), "{command}: {stderr}");
        assert!(stderr.contains(&line), "{command}: {stderr}");
        assert_eq!(
            crate::support::marker(&folder.join(".gitignore"))?,
            b"*\n",
            "{command}"
        );
        assert!(!work.join(".gitignore").exists(), "{command}");
        match command {
            "add" => assert!(stderr.contains("iris is already in data.toml"), "{stderr}"),
            "path" => assert_eq!(text(&output.stdout)?, format!("{}\n", folder.display())),
            _ => {}
        }
    }
    Ok(())
}

#[test]
fn project_commands_outside_a_project_say_how_to_start_one() -> Result {
    let output = Sandbox::new()?.run(&["--json", "sync"])?;
    assert_eq!(output.status.code(), Some(50));
    let error = &json(&output)?["errors"][0];
    assert_eq!(error["kind"], "project.not_found");
    assert_eq!(
        error["message"],
        "there is no data.toml in this folder or any folder above it"
    );
    assert_eq!(
        error["help"],
        "go into your project's folder first, or run `fetchloom -C <folder> <command>`; to start a project here, run `fetchloom add <link>`"
    );
    Ok(())
}

/// at a terminal 40 or 80 columns wide, the help for a command outside a project leaves no word
/// alone on its line.
#[cfg(target_os = "linux")]
#[test]
fn the_help_outside_a_project_leaves_no_word_alone() -> Result {
    let sandbox = Sandbox::new()?;
    let status = sandbox.command(&["status"]);
    for size in ["rows 30 cols 40", "rows 30 cols 80"] {
        let Some((code, screen)) = crate::support::typed(&sandbox.work(), &status, size, "", "")?
        else {
            return Ok(());
        };
        assert_eq!(code, Some(50), "{screen}");
        let screen = screen.replace('\r', "");
        assert!(
            screen
                .lines()
                .all(|line| line.contains('`') || line.split_whitespace().count() != 1),
            "{size}\n{screen}"
        );
    }
    Ok(())
}

/// one folder above a project, as after one `cd ..` too many, the help names the project below,
/// and an add asks before it starts a second project around it, refusing with nobody to ask.
#[test]
fn a_project_right_below_is_named_and_never_wrapped_unasked() -> Result {
    let sandbox = Sandbox::new()?;
    let above = sandbox.folder("above")?;
    let inner = above.join("myproj");
    fs::create_dir(&inner)?;
    fs::write(inner.join("data.toml"), "")?;
    let refused = sandbox.command_in(&above, &["--json", "status"]).output()?;
    assert_eq!(refused.status.code(), Some(50));
    assert_eq!(
        json(&refused)?["errors"][0]["help"],
        "there is one in myproj/: run `fetchloom -C myproj --json status`"
    );
    let folder = sandbox.folder("measurements")?;
    fs::write(folder.join("heights.csv"), b"cm\n170\n")?;
    let unasked = sandbox
        .command_in(&above, &["--json", "add", "../measurements"])
        .output()?;
    assert_eq!(unasked.status.code(), Some(1), "{}", text(&unasked.stdout)?);
    let error = &json(&unasked)?["errors"][0];
    assert_eq!(error["kind"], "unconfirmed");
    assert_eq!(
        error["help"],
        "to add to the project in myproj/, go into its folder with `cd myproj`, then run `fetchloom --json add ../../measurements` again, or add --yes to start the project there anyway"
    );
    assert!(!above.join("data.toml").exists());
    assert!(!above.join(".fetchloom").exists());
    let wrapped = sandbox
        .command_in(&above, &["add", "../measurements", "--yes"])
        .output()?;
    assert_eq!(wrapped.status.code(), Some(0), "{}", text(&wrapped.stderr)?);
    assert!(above.join("data.toml").is_file());
    Ok(())
}

/// at the root of a disk, where a project below is as likely another user's as the person's own,
/// no help names one: status says to go into the project's folder, and so does the add that asks
/// before starting a project there.
#[cfg(unix)]
#[test]
fn at_the_root_of_a_disk_no_help_names_a_project_below() -> Result {
    let sandbox = Sandbox::new()?;
    let root = std::path::Path::new("/");
    let status = sandbox.command_in(root, &["--json", "status"]).output()?;
    let document = json(&status)?;
    let help = document["errors"][0]["help"].as_str().unwrap_or_default();
    assert!(
        help.starts_with("/ is the root of a disk: go into your project's folder first"),
        "{document}"
    );
    let add = sandbox
        .command_in(root, &["--json", "add", "https://example.org/x.csv"])
        .output()?;
    let document = json(&add)?;
    assert_eq!(add.status.code(), Some(1), "{document}");
    let help = document["errors"][0]["help"].as_str().unwrap_or_default();
    assert!(
        help.starts_with("go into your project's folder"),
        "{document}"
    );
    for said in [&status.stderr, &add.stderr] {
        let said = text(said)?;
        assert!(!said.contains("there is one in"), "{said}");
    }
    Ok(())
}

/// a removal says what it took out of data.toml and data.lock before the files it removed from
/// the data folder, the order it does them in.
#[test]
fn a_removal_tells_the_dataset_before_its_files() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let removed = sandbox.run(&["remove", "iris"])?;
    let stderr = text(&removed.stderr)?;
    assert_eq!(removed.status.code(), Some(0), "{stderr}");
    let dataset = stderr.find("Removed iris from data.toml and data.lock\n");
    let files = stderr.find("Removed 1 file from data/ that no remaining dataset needs\n");
    assert!(
        dataset
            .zip(files)
            .is_some_and(|(dataset, files)| dataset < files),
        "{stderr}"
    );
    Ok(())
}

/// a dry run of an add that would start a project says so, around the project below when there
/// is one, with the question the add would ask before it; nothing is written.
#[test]
fn a_dry_run_says_it_would_start_a_project_and_what_it_asks() -> Result {
    let sandbox = Sandbox::new()?;
    let measurements = sandbox.folder("measurements")?;
    fs::write(measurements.join("heights.csv"), b"cm\n170\n")?;
    let above = sandbox.folder("above")?;
    fs::create_dir(above.join("myproj"))?;
    fs::write(above.join("myproj").join("data.toml"), "")?;
    let empty = sandbox.folder("empty")?;
    let wraps = "without --dry-run, the add asks first: myproj/ below this folder holds a project already. start another project here, around it? [y/N]";
    for (folder, around, asked) in [
        (&above, ", around the project in myproj/", Some(wraps)),
        (&empty, "", None),
    ] {
        let output = sandbox
            .command_in(folder, &["add", "../measurements", "--dry-run"])
            .output()?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        assert!(
            stderr.contains(&format!(
                "Would start a project in {}{around}\n",
                folder.display()
            )),
            "{stderr}"
        );
        assert_eq!(stderr.contains("asks first"), asked.is_some(), "{stderr}");
        assert!(asked.is_none_or(|asked| stderr.contains(asked)), "{stderr}");
        assert!(!folder.join("data.toml").exists());
    }
    Ok(())
}

/// data.toml belongs to the repository that commits it, so the outer data.toml is left alone.
#[test]
fn a_git_repository_inside_a_project_starts_its_own() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let outer = fs::read(sandbox.work().join("data.toml"))?;
    let inner = sandbox.work().join("experiment");
    fs::create_dir_all(inner.join(".git"))?;
    let output = sandbox.command_in(&inner, &["add", &server.url]).output()?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains(&format!("Started a project in {}", inner.display())),
        "{stderr}"
    );
    assert!(!stderr.contains("using the project in"), "{stderr}");
    assert_eq!(
        fs::read(inner.join("data").join("iris").join("iris.csv"))?,
        IRIS
    );
    assert!(inner.join("data.toml").is_file());
    assert_eq!(fs::read(sandbox.work().join("data.toml"))?, outer);
    Ok(())
}

/// at the root of a repository whose project is in a folder below, the help names that folder
/// and the command to run there, rather than starting a second project.
#[test]
fn a_project_below_the_repository_root_is_named() -> Result {
    let sandbox = Sandbox::new()?;
    let root = sandbox.work().join("mono");
    fs::create_dir_all(root.join(".git"))?;
    fs::create_dir_all(root.join("analysis"))?;
    fs::write(root.join("analysis").join("data.toml"), "")?;
    fs::create_dir_all(root.join(".hidden"))?;
    fs::write(root.join(".hidden").join("data.toml"), "")?;
    let refused = sandbox.command_in(&root, &["--json", "status"]).output()?;
    assert_eq!(refused.status.code(), Some(50));
    assert_eq!(
        json(&refused)?["errors"][0]["help"],
        "there is one in analysis/: run `fetchloom -C analysis --json status`"
    );
    fs::create_dir_all(root.join("paper").join("draft"))?;
    fs::write(root.join("paper").join("data.toml"), "")?;
    let refused = sandbox.command_in(&root, &["--json", "status"]).output()?;
    assert_eq!(
        json(&refused)?["errors"][0]["help"],
        "there is one in each of analysis/ and paper/: give -C its folder, as in `fetchloom -C analysis --json status`"
    );
    Ok(())
}

/// a project in a folder whose name a shell needs quoted still keeps an add from wrapping it
/// unasked, and the help quotes the folder; one whose name no help can quote, as one with a
/// backtick, keeps the add from it too, unnamed.
#[test]
fn a_project_below_with_any_name_is_never_wrapped_unasked() -> Result {
    let sandbox = Sandbox::new()?;
    let folder = sandbox.folder("measurements")?;
    fs::write(folder.join("heights.csv"), b"cm\n170\n")?;
    for (name, help) in [
        (
            "my project",
            "to add to the project in my project/, go into its folder with `cd \"my project\"`, then run `fetchloom --json add ../../measurements` again, or add --yes to start the project there anyway".to_owned(),
        ),
        (
            "x`fetchloom remove y`",
            "to add to the project below, go into its folder and add from there, or add --yes to start the project there anyway".to_owned(),
        ),
    ] {
        let above = sandbox.folder("above")?;
        let inner = above.join(name);
        fs::create_dir_all(&inner)?;
        fs::write(inner.join("data.toml"), "")?;
        let unasked = sandbox
            .command_in(&above, &["--json", "add", "../measurements"])
            .output()?;
        assert_eq!(unasked.status.code(), Some(1), "{name}: {}", text(&unasked.stdout)?);
        let error = &json(&unasked)?["errors"][0];
        assert_eq!(error["kind"], "unconfirmed", "{name}");
        assert_eq!(error["help"], help.as_str(), "{name}");
        assert_eq!(error["fix"], serde_json::Value::Null, "{name}");
        assert!(!above.join("data.toml").exists(), "{name}");
        crate::support::delete_folder(&above)?;
    }
    Ok(())
}

/// the search for data.toml stops at the root of the git repository and says so.
#[test]
fn a_project_outside_the_git_repository_needs_its_folder_named() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let inner = sandbox.work().join("experiment");
    fs::create_dir_all(inner.join(".git"))?;
    fs::create_dir_all(inner.join("notebooks"))?;
    let refused = sandbox
        .command_in(&inner.join("notebooks"), &["--json", "path", "iris"])
        .output()?;
    assert_eq!(refused.status.code(), Some(50));
    let error = &json(&refused)?["errors"][0];
    assert_eq!(error["kind"], "project.not_found");
    assert_eq!(
        error["message"],
        format!(
            "there is no data.toml in this folder or any folder above it inside the git repository at {}",
            inner.display()
        )
    );
    assert_eq!(
        error["help"],
        "run `fetchloom add <link>` to start a project here, or give -C the folder of a project outside this repository, as in `fetchloom -C <folder> <command>`"
    );
    assert_eq!(error["fix"], serde_json::Value::Null);
    let used = sandbox
        .command_in(&inner, &["-C", "..", "path", "iris"])
        .output()?;
    assert_eq!(used.status.code(), Some(0), "{}", text(&used.stderr)?);
    assert_eq!(
        text(&used.stdout)?,
        format!("{}\n", sandbox.work().join("data").join("iris").display())
    );
    Ok(())
}

/// the fix, `fetchloom lock`, merges both sides and never picks one for a person.
#[test]
fn an_unfinished_merge_says_how_to_finish_it() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    for name in ["data.toml", "data.lock"] {
        let path = sandbox.work().join(name);
        let merged = fs::read_to_string(&path)?;
        fs::write(
            &path,
            format!("<<<<<<< HEAD\n{merged}=======\n{merged}>>>>>>> theirs\n"),
        )?;
        let output = sandbox.run(&["--json", "sync"])?;
        assert_eq!(output.status.code(), Some(50), "{name}");
        let report = json(&output)?;
        let error = &report["errors"][0];
        assert_eq!(error["kind"], "project.invalid");
        assert_eq!(
            error["message"],
            format!("{name} has an unfinished git merge conflict")
        );
        assert_eq!(error["details"], serde_json::json!([format!("{name}:1")]));
        assert!(
            error["help"]
                .as_str()
                .is_some_and(|help| help.contains("`fetchloom lock`")),
            "{name}: {error}"
        );
        // a lock may download a file to pin it, so it is advice, no fix
        assert_eq!(error["fix"], serde_json::Value::Null, "{name}");
        assert_eq!(report["work"]["requests"], 0);
        fs::write(&path, merged)?;
    }
    assert_eq!(server.requests().len(), 1);
    Ok(())
}

#[test]
fn a_script_never_gets_the_cache_reminder_and_nothing_is_freed() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let removed = sandbox.run(&["remove", "iris"])?;
    assert_eq!(removed.status.code(), Some(0), "{}", text(&removed.stderr)?);
    // the reminder only runs for a person at a terminal, and it never deletes
    assert!(!sandbox.cache().join("reminded").exists());
    let info = json(&sandbox.run(&["--json", "cache"])?)?;
    assert_eq!(info["result"]["objects"], 1);
    Ok(())
}

#[test]
fn the_cache_knows_its_projects_and_checks_its_files() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let info = json(&sandbox.run(&["--json", "cache"])?)?;
    assert_eq!(info["result"]["objects"], 1);
    assert_eq!(info["result"]["needed"], IRIS.len());
    assert_eq!(
        info["result"]["projects"][0],
        sandbox.work().display().to_string()
    );
    let gc = sandbox.run(&["cache", "gc"])?;
    assert_eq!(text(&gc.stderr)?, "         Ok nothing to free\n");
    let verify = sandbox.run(&["cache", "verify"])?;
    assert_eq!(verify.status.code(), Some(0));
    assert_eq!(
        text(&verify.stderr)?,
        "   Verified 1 file · 32 B, every one is intact\n"
    );
    fs::remove_file(sandbox.work().join("data.toml"))?;
    let forgotten = json(&sandbox.run(&["--json", "cache"])?)?;
    assert_eq!(
        forgotten["result"]["projects"].as_array().map(Vec::len),
        Some(0),
        "a project without data.toml is forgotten"
    );
    let young = sandbox.run(&["cache", "gc"])?;
    assert_eq!(
        text(&young.stderr)?,
        format!(
            "     Forgot {} · it has no data.toml anymore\n         Ok nothing to free yet\n  hint: 32 B no project needs is kept for a day in case you want it back; `fetchloom cache gc --now` frees it now\n  hint: if a project moved, run `fetchloom sync` in its new folder, so gc keeps its files\n",
            sandbox.work().display()
        )
    );
    let document = json(&sandbox.run(&["--json", "cache", "gc"])?)?;
    assert_eq!(document["result"]["kept_objects"], 1);
    assert_eq!(document["result"]["kept_bytes"], IRIS.len());
    let now = json(&sandbox.run(&["--json", "cache", "gc", "--now"])?)?;
    assert_eq!(now["result"]["removed_objects"], 1);
    assert_eq!(now["result"]["kept_objects"], 0);
    Ok(())
}

#[test]
fn a_changed_object_fails_verify_and_waits_for_replacement() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let objects = sandbox.cache().join("objects");
    let fan = fs::read_dir(&objects)?
        .next()
        .ok_or("no fan-out folder")??;
    let object = fs::read_dir(fan.path())?.next().ok_or("no object")??.path();
    edit(&object, b"damaged on disk")?;
    let verify = sandbox.run(&["cache", "verify"])?;
    assert_eq!(verify.status.code(), Some(30));
    let stderr = text(&verify.stderr)?;
    assert!(
        stderr.contains(&format!(
            "warning: {} has changed, so fetchloom downloads it again the next time it is needed",
            object.display()
        )),
        "{stderr}"
    );
    assert_eq!(fs::read(&object)?, b"damaged on disk");
    // a reflink or copy in the project still holds the locked bytes, so only a placement that
    // needs the object again brings the replacement
    let placed = sandbox.work().join("data").join("iris").join("iris.csv");
    if fs::read(&placed)? == IRIS {
        delete(&placed)?;
    }
    let synced = sandbox.run(&["sync", "--force"])?;
    assert_eq!(synced.status.code(), Some(0), "{}", text(&synced.stderr)?);
    assert_eq!(fs::read(&object)?, IRIS);
    assert_eq!(fs::read(&placed)?, IRIS);
    Ok(())
}

/// a clone of the project in a folder whose path is `length` characters long.
#[cfg(windows)]
pub(crate) fn deep_clone(sandbox: &Sandbox, length: usize) -> Result<std::path::PathBuf> {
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

#[cfg(windows)]
#[test]
fn a_folder_too_long_to_work_in_is_named_with_its_length_before_anything_is_written() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let deep = deep_clone(&sandbox, 300)?;
    let named = deep.display().to_string();
    let output = sandbox.command(&["-C", &named, "sync"]).output()?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains(&named) && stderr.contains("300 characters"),
        "{stderr}"
    );
    assert!(
        stderr.contains(
            "move the project to a folder with a shorter path, then run `fetchloom sync` there"
        ),
        "{stderr}"
    );
    for (arguments, expected) in [
        (
            vec![format!("-C{named}"), "sync".to_owned()],
            "fetchloom sync",
        ),
        (
            vec![format!("-C={named}"), "sync".to_owned()],
            "fetchloom sync",
        ),
        (
            vec![
                format!("-vC{named}"),
                "sync".to_owned(),
                "--offline".to_owned(),
            ],
            "fetchloom -v sync --offline",
        ),
    ] {
        let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
        let output = sandbox.run(&arguments)?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(
            stderr.contains(&format!("then run `{expected}` there")),
            "{stderr}"
        );
    }
    assert!(!deep.join(".fetchloom").exists());
    assert!(!deep.join("data").exists());
    Ok(())
}

#[test]
fn manifest_citations_do_not_echo_reference_secrets() -> Result {
    let sandbox = Sandbox::new()?;
    for manifest in [
        r#"datasets = { sample = { ref = "https://example.org/a?token=EM_CANARY", extract = "yes" } }"#,
        r#"datasets = { sample = { ref = "https://user:EM_CANARY@example.org/a", extract = "yes" } }"#,
        r#"datasets = { sample = { "r\u0065f" = "ht\u0074ps://example.org/a?token=EM_CANARY", extract = "yes" } }"#,
        r#"datasets = { sample = { ref = "https://example.org/a?token=EM_CANARY", extract = } }"#,
    ] {
        fs::write(sandbox.work().join("data.toml"), manifest)?;
        for args in [&["status"][..], &["status", "--json"]] {
            let output = sandbox.run(args)?;
            assert_eq!(output.status.code(), Some(50));
            let shown = format!("{}{}", text(&output.stdout)?, text(&output.stderr)?);
            assert!(shown.contains("data.toml:1"), "{shown}");
            assert!(!shown.contains("EM_CANARY"), "{shown}");
        }
    }
    Ok(())
}

#[test]
fn equal_untracked_read_only_files_get_the_requested_writable_copy() -> Result {
    let sandbox = Sandbox::new()?;
    if !sandbox.links()?.hardlink {
        return crate::support::skipped("hardlinks", "this disk makes no hardlinks");
    }
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    sandbox.allow(&server.url);
    fs::write(
        sandbox.work().join("data.toml"),
        format!("[datasets.iris]\nref = {:?}\ncopy = true\n", server.url),
    )?;
    let locked = sandbox.run(&["lock"])?;
    assert!(locked.status.success(), "{}", text(&locked.stderr)?);
    let target = sandbox.work().join("data/iris/iris.csv");
    fs::create_dir_all(target.parent().ok_or("target has no parent")?)?;
    let foreign = sandbox.work().join("original.csv");
    fs::write(&foreign, IRIS)?;
    let mut permissions = fs::metadata(&foreign)?.permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&foreign, permissions)?;
    fs::hard_link(&foreign, &target)?;

    let synced = sandbox.run(&["--json", "--offline", "sync"])?;
    assert!(synced.status.success(), "{}", text(&synced.stdout)?);
    assert_eq!(fs::read(&target)?, IRIS);
    assert!(!fs::metadata(&target)?.permissions().readonly());
    assert!(!same_file::is_same_file(&target, &foreign)?);
    assert_eq!(fs::read(&foreign)?, IRIS);
    assert!(fs::metadata(&foreign)?.permissions().readonly());
    let status = sandbox.run(&["--json", "status"])?;
    assert!(status.status.success(), "{}", text(&status.stdout)?);
    assert_eq!(json(&status)?["result"]["outdated"], serde_json::json!([]));
    assert_eq!(server.requests().len(), 1);
    Ok(())
}

#[test]
fn prepared_downloads_keep_pins_and_shared_object_claims() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let project = clone(&sandbox, "prepared")?;
    let path = project.join("data.lock");
    let lock = fs::read_to_string(&path)?;
    let row = lock
        .lines()
        .find(|line| line.starts_with("  { path = "))
        .ok_or("no locked file")?;
    let second = row.replacen("iris.csv", "z.csv", 1);
    fs::write(&path, lock.replace(row, &format!("{row}\n{second}")))?;
    let parsed: toml::Value = toml::from_str(&lock)?;
    let digest = parsed["dataset"][0]["files"][0]["sha256"]
        .as_str()
        .ok_or("no digest")?;
    delete(
        &sandbox
            .cache()
            .join("objects")
            .join(&digest[..2])
            .join(&digest[2..]),
    )?;
    let output = sandbox.command_in(&project, &["--json", "sync"]).output()?;
    assert!(output.status.success(), "{}", text(&output.stdout)?);
    let document = json(&output)?;
    assert_eq!(document["work"]["requests"], 1);
    assert_eq!(document["work"]["bytes_down"], IRIS.len());
    assert_eq!(document["result"]["placement"]["placed"], 2);
    for file in ["iris.csv", "z.csv"] {
        assert_eq!(fs::read(project.join("data/iris").join(file))?, IRIS);
    }
    assert_eq!(server.requests().len(), 2);
    Ok(())
}

#[test]
fn prepared_downloads_validate_late_links_before_any_transfer() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let project = clone(&sandbox, "invalid-prepared")?;
    let path = project.join("data.lock");
    let lock = fs::read_to_string(&path)?;
    let row = lock
        .lines()
        .find(|line| line.starts_with("  { path = "))
        .ok_or("no locked file")?;
    let parsed: toml::Value = toml::from_str(&lock)?;
    let digest = parsed["dataset"][0]["files"][0]["sha256"]
        .as_str()
        .ok_or("no digest")?;
    let invalid = row
        .replacen("iris.csv", "z.csv", 1)
        .replace(&server.url, "not a URL")
        .replace(digest, &"0".repeat(64));
    fs::write(&path, lock.replace(row, &format!("{row}\n{invalid}")))?;
    delete(
        &sandbox
            .cache()
            .join("objects")
            .join(&digest[..2])
            .join(&digest[2..]),
    )?;
    let output = sandbox.command_in(&project, &["--json", "sync"]).output()?;
    assert_eq!(output.status.code(), Some(50), "{}", text(&output.stdout)?);
    assert_eq!(json(&output)?["errors"][0]["kind"], "project.invalid");
    assert_eq!(json(&output)?["work"]["requests"], 0);
    assert!(!project.join("data").exists());
    assert_eq!(server.requests().len(), 1);
    Ok(())
}

/// `data_dir` cannot lead out of the project, so the help never suggests setting it: a link
/// to a folder no `data_links` entry holds gets the command that lists the folder.
#[cfg(unix)]
#[test]
fn a_linked_data_folder_is_refused_with_advice_that_works() -> Result {
    let sandbox = Sandbox::new()?;
    let elsewhere = sandbox.folder("elsewhere")?;
    std::os::unix::fs::symlink(&elsewhere, sandbox.work().join("data"))?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let output = sandbox.run(&["--json", "add", &server.url])?;
    assert_eq!(output.status.code(), Some(50), "{}", text(&output.stdout)?);
    let document = json(&output)?;
    let help = document["errors"][0]["help"].as_str().unwrap_or_default();
    assert!(!help.contains("set data_dir"), "{help}");
    assert!(
        help.ends_with(&format!(
            "list that folder with `fetchloom settings set data_links {}`",
            elsewhere.display()
        )),
        "{help}"
    );
    assert_eq!(fs::read_dir(&elsewhere)?.count(), 0);
    Ok(())
}

/// a state written for another folder, as a copy or a clone brings it along, is not used, so its
/// records cannot make sync, remove or exclude delete a file of this folder's own with the bytes
/// they name; in its own folder the same state still lets remove delete the files it placed.
#[test]
fn a_state_from_another_folder_cannot_make_a_command_delete_a_file() -> Result {
    let sandbox = Sandbox::new()?;
    let source = sandbox.folder("shared")?;
    for name in ["a.csv", "b.csv"] {
        fs::write(source.join(name), name)?;
    }
    let added = sandbox.run(&["add", "../shared"])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let state = fs::read(sandbox.work().join(".fetchloom").join("state"))?;
    for (name, args) in [
        ("synced", &["--offline", "sync"][..]),
        ("removed", &["--offline", "--yes", "remove", "shared"]),
        ("excluded", &["--offline", "exclude", "data/shared/a.csv"]),
    ] {
        let folder = clone(&sandbox, name)?;
        if name == "synced" {
            fs::write(folder.join("data.toml"), "")?;
        }
        fs::create_dir_all(folder.join(".fetchloom"))?;
        fs::write(folder.join(".fetchloom").join("state"), &state)?;
        let own = folder.join("data").join("shared");
        fs::create_dir_all(&own)?;
        for file in ["a.csv", "b.csv"] {
            fs::write(own.join(file), file)?;
        }
        let output = sandbox.command_in(&folder, args).output()?;
        let stderr = text(&output.stderr)?;
        for file in ["a.csv", "b.csv"] {
            assert_eq!(
                fs::read(own.join(file))?,
                file.as_bytes(),
                "{name}: {stderr}"
            );
        }
    }
    let removed = sandbox.run(&["--offline", "--yes", "remove", "shared"])?;
    assert_eq!(removed.status.code(), Some(0), "{}", text(&removed.stderr)?);
    assert!(!sandbox.work().join("data/shared/a.csv").exists());
    Ok(())
}

/// a copy not yet synced has no state of its own, so remove cannot tell which files of the
/// dataset's folder it placed: it deletes none and says so in one line, as its dry run does. the
/// project the copy came from deletes them and says nothing of the kind.
#[test]
fn remove_in_a_copy_says_what_it_keeps_and_why() -> Result {
    let sandbox = Sandbox::new()?;
    let source = sandbox.folder("shared")?;
    for name in ["a.csv", "b.csv"] {
        fs::write(source.join(name), name)?;
    }
    let added = sandbox.run(&["add", "../shared"])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let copy = clone(&sandbox, "copy")?;
    fs::create_dir_all(copy.join(".fetchloom"))?;
    let state = sandbox.work().join(".fetchloom").join("state");
    fs::copy(state, copy.join(".fetchloom").join("state"))?;
    let own = copy.join("data").join("shared");
    fs::create_dir_all(&own)?;
    for name in ["a.csv", "b.csv"] {
        fs::write(own.join(name), name)?;
    }
    let why =
        "its 2 files, since fetchloom cannot tell which files it placed in this project folder";
    let dry = sandbox
        .command_in(&copy, &["remove", "--dry-run", "shared"])
        .output()?;
    let stderr = text(&dry.stderr)?;
    assert!(
        stderr.contains(&format!("warning: data/shared would keep {why}\n")),
        "{stderr}"
    );
    let removed = sandbox
        .command_in(&copy, &["--yes", "remove", "shared"])
        .output()?;
    let stderr = text(&removed.stderr)?;
    assert_eq!(removed.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains(&format!("warning: data/shared keeps {why}\n")),
        "{stderr}"
    );
    assert_eq!(fs::read(own.join("a.csv"))?, b"a.csv");
    let here = sandbox.run(&["--yes", "remove", "shared"])?;
    let stderr = text(&here.stderr)?;
    assert!(!stderr.contains("cannot tell"), "{stderr}");
    assert!(!sandbox.work().join("data/shared/a.csv").exists());
    Ok(())
}

/// iris placed in `sandbox`, its state then recording the folder as a move on fat or exfat leaves
/// it: another folder number but the folder's own creation time, or on windows, which takes no
/// number there, the time alone. false on a disk that keeps no creation time, or keeps it to the
/// whole second, as hfs+ does, where fetchloom records none.
fn moved_on_a_disk_without_lasting_numbers(sandbox: &Sandbox, server: &Server) -> Result<bool> {
    let Ok(created) = fs::metadata(sandbox.work())?.created() else {
        return Ok(false);
    };
    let created = created.duration_since(std::time::UNIX_EPOCH)?;
    if created.subsec_nanos() == 0 {
        return Ok(false);
    }
    added(sandbox, server)?;
    let path = sandbox.work().join(".fetchloom").join("state");
    let mut state: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    let inode = state["folder"]["inode"].as_u64().unwrap_or_default();
    let created = u64::try_from(created.as_nanos())?;
    let folder = state["folder"]
        .as_object_mut()
        .ok_or("the state names its folder")?;
    folder.insert("created".to_owned(), created.into());
    if cfg!(windows) {
        folder.remove("inode");
    } else {
        folder.insert("inode".to_owned(), inode.wrapping_add(1).into());
    }
    fs::write(&path, serde_json::to_vec(&state)?)?;
    Ok(true)
}

/// fat and exfat keep no lasting file numbers, so a move gives the folder another while its
/// creation time stays: a state that records that time is still the folder's, and remove deletes
/// the file fetchloom placed.
#[test]
fn a_state_whose_folder_kept_its_creation_time_is_still_used() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    if !moved_on_a_disk_without_lasting_numbers(&sandbox, &server)? {
        return crate::support::skipped("creation-time", "this disk keeps no fine creation time");
    }
    let mut remove = sandbox.command(&["--offline", "remove", "iris"]);
    // windows takes a folder's number everywhere but on fat or exfat, which this disk then must be
    if cfg!(windows) {
        remove.env("FETCHLOOM_TEST_FILESYSTEM", "exfat");
    }
    let removed = remove.output()?;
    assert_eq!(removed.status.code(), Some(0), "{}", text(&removed.stderr)?);
    assert!(!sandbox.work().join("data/iris/iris.csv").exists());
    Ok(())
}

/// hfs+ keeps creation times to the whole second, which a copy made in the same second shares, so
/// there a matching time vouches for no folder: the state is not used, and remove leaves the file
/// it cannot tell fetchloom placed.
#[test]
fn a_creation_time_on_hfs_vouches_for_no_folder() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    if !moved_on_a_disk_without_lasting_numbers(&sandbox, &server)? {
        return crate::support::skipped("creation-time", "this disk keeps no fine creation time");
    }
    let removed = sandbox
        .command(&["--offline", "remove", "iris"])
        .env("FETCHLOOM_TEST_FILESYSTEM", "hfs")
        .output()?;
    assert_eq!(removed.status.code(), Some(0), "{}", text(&removed.stderr)?);
    assert!(sandbox.work().join("data/iris/iris.csv").exists());
    Ok(())
}

/// a renamed folder is the same folder, so its state is still used: remove deletes the file
/// fetchloom placed, with no sync first, which would write the state again.
#[test]
fn a_renamed_project_folder_keeps_its_state() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let renamed = sandbox.folder("moved")?.join("work");
    fs::rename(sandbox.work(), &renamed)?;
    let removed = sandbox
        .command_in(&renamed, &["--offline", "remove", "iris"])
        .output()?;
    assert_eq!(removed.status.code(), Some(0), "{}", text(&removed.stderr)?);
    assert!(!renamed.join("data/iris/iris.csv").exists());
    Ok(())
}

/// each machine numbers a network disk its own way, so a state that records another device for
/// the same folder is still this folder's: remove deletes the file fetchloom placed.
#[cfg(unix)]
#[test]
fn a_state_that_records_another_device_is_still_used() -> Result {
    use std::os::unix::fs::MetadataExt as _;
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let path = sandbox.work().join(".fetchloom").join("state");
    let mut state: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    let device = fs::metadata(sandbox.work())?.dev();
    state["folder"]["device"] = serde_json::json!(device.wrapping_add(1));
    fs::write(&path, serde_json::to_vec(&state)?)?;
    let removed = sandbox.run(&["--offline", "remove", "iris"])?;
    assert_eq!(removed.status.code(), Some(0), "{}", text(&removed.stderr)?);
    assert!(!sandbox.work().join("data/iris/iris.csv").exists());
    Ok(())
}

/// an owner file far larger than any fetchloom writes, as a cloned project can hold, is removed
/// with a warning in plain words, and the command goes on.
#[test]
fn an_owner_record_too_large_to_be_one_is_removed_and_told_plainly() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let owner = sandbox.work().join(".fetchloom").join("owner");
    fs::write(&owner, vec![b' '; 1 << 20])?;
    delete(&sandbox.work().join("data/iris/iris.csv"))?;
    let output = sandbox.run(&["sync"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.starts_with(&format!(
            "warning: removed {}, which no fetchloom wrote for this folder, as a cloned or copied project can hold, and went on\n",
            owner.display()
        )),
        "{stderr}"
    );
    for internal in ["claim", "record"] {
        assert!(!stderr.contains(internal), "{internal}: {stderr}");
    }
    assert!(!owner.exists());
    Ok(())
}

/// a pin counts as changed when it is new, pins other data or is gone.
#[test]
fn json_names_the_datasets_whose_pins_changed() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let manifest = sandbox.work().join("data.toml");
    let first = fs::read_to_string(&manifest)?;
    let cows = Server::start("/files/cows.csv", vec![file(b"cow\n", "\"c\"")])?;
    sandbox.allow(&cows.url);
    let hens = Server::start("/files/hens.csv", vec![file(b"hen\n", "\"h\"")])?;
    sandbox.allow(&hens.url);
    let both = format!(
        "{first}\n[datasets.cows]\nref = \"{}\"\n\n[datasets.hens]\nref = \"{}\"\n",
        cows.url, hens.url
    );
    fs::write(&manifest, &both)?;
    let previewed = json(&sandbox.run(&["--json", "sync", "--dry-run"])?)?;
    assert_eq!(
        previewed["result"]["datasets"],
        serde_json::json!(["cows", "hens"])
    );
    let synced = json(&sandbox.run(&["--json", "sync"])?)?;
    assert_eq!(synced["result"]["lock_changed"], true, "{synced}");
    assert_eq!(
        synced["result"]["datasets"],
        serde_json::json!(["cows", "hens"])
    );
    fs::write(
        &manifest,
        both.replace("[datasets.iris]", "[datasets.iris-renamed]"),
    )?;
    let locked = json(&sandbox.run(&["--json", "lock"])?)?;
    assert_eq!(
        locked["result"]["datasets"],
        serde_json::json!(["iris", "iris-renamed"]),
        "{locked}"
    );
    let unchanged = json(&sandbox.run(&["--json", "sync"])?)?;
    assert_eq!(unchanged["result"]["datasets"], serde_json::json!([]));
    Ok(())
}

/// how many bytes the partial downloads in `cache` hold.
#[cfg(unix)]
pub(crate) fn partial_bytes(cache: &std::path::Path) -> u64 {
    crate::support::partial_files(cache)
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

/// the next sync goes on from all of them, so the stop names their total.
#[cfg(unix)]
#[test]
fn a_stopped_download_of_several_files_says_what_they_all_keep() -> Result {
    let sandbox = Sandbox::new()?;
    let cows = Server::held_file("/files/cows.csv")?;
    sandbox.allow(&cows.url);
    let pigs = Server::held_file("/files/pigs.csv")?;
    sandbox.allow(&pigs.url);
    fs::write(
        sandbox.work().join("data.toml"),
        format!(
            "[datasets.cows]\nref = \"{}\"\n\n[datasets.pigs]\nref = \"{}\"\n",
            cows.url, pigs.url
        ),
    )?;
    let running = Running::start(&mut sandbox.command(&["sync"]))?;
    wait_until("bytes of both files to arrive", || {
        let started = crate::support::partial_files(&sandbox.cache())
            .iter()
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "part")
            })
            .filter(|path| fs::metadata(path).is_ok_and(|metadata| metadata.len() > 0))
            .count();
        Ok(started == 2)
    })?;
    running.interrupt()?;
    let output = running.finish()?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(130), "{stderr}");
    let kept = told_a_stop(
        &stderr,
        "    Stopped while talking to 127.0.0.1, so nothing changed",
    )?;
    let kept = kept
        .trim_start()
        .strip_prefix("the ")
        .and_then(|rest| rest.split_once(" downloaded so far"))
        .map(|(size, _)| size)
        .ok_or_else(|| format!("no size in {kept}"))?;
    let rerun = sandbox.run(&["sync"])?;
    let told = text(&rerun.stderr)?;
    assert!(rerun.status.success(), "{told}");
    let earlier = told
        .lines()
        .find_map(|line| {
            line.strip_suffix(" from an earlier run")?
                .rsplit(" \u{b7} ")
                .next()
        })
        .ok_or_else(|| format!("the second sync continued nothing: {told}"))?;
    assert_eq!(kept, earlier, "{stderr}\n{told}");
    Ok(())
}

/// ctrl-c at the question stops downloads already running rather than waiting for them.
#[cfg(target_os = "linux")]
#[test]
fn a_cancel_at_a_question_stops_the_other_downloads() -> Result {
    let sandbox = Sandbox::new()?;
    let huge = || reply("200 OK", &[("Content-Length", "2147483648")], b"");
    let large = Server::start("/huge.bin", vec![huge(), huge()])?;
    sandbox.allow(&large.url);
    let slow = Server::held_file("/files/slow.csv")?;
    sandbox.allow(&slow.url);
    fs::write(
        sandbox.work().join("data.toml"),
        format!(
            "[datasets.huge]\nref = \"{}\"\n\n[datasets.slow]\nref = \"{}\"\n",
            large.url, slow.url
        ),
    )?;
    let mut sync = sandbox.command(&["sync"]);
    sync.env("FETCHLOOM_ASK_ABOVE", "1G");
    // the large file's own question, or the batch's when the other server answers first, which
    // counts the large file's stated size with its own
    let asked = "GiB)? [y/N]";
    // -isig lets ctrl-c reach the question as the key it reads
    let Some((exit, screen)) =
        crate::support::typed(&sandbox.work(), &sync, "-isig", asked, "\u{3}")?
    else {
        return Ok(());
    };
    assert_eq!(exit, Some(130), "{screen}");
    assert!(!screen.contains("error:"), "{screen}");
    let held = u64::try_from(crate::support::held_body().len())?;
    let mut folders = vec![sandbox.cache().join("objects")];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let found = entry.metadata()?;
            assert!(found.is_dir() || found.len() != held, "{screen}");
            if found.is_dir() {
                folders.push(entry.path());
            }
        }
    }
    Ok(())
}

/// sets every folder and file under `root` read-only, or writable again, as a checkout on a
/// read-only mount or owned by another user is.
#[cfg(unix)]
pub(crate) fn writable(root: &std::path::Path, yes: bool) -> Result {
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

/// a folder where fetchloom keeps a file of its own, the cache's lock or the project's list of
/// placed files, is named with what to do about it.
#[test]
fn a_folder_in_place_of_a_file_fetchloom_keeps_is_named_with_the_fix() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let lock = sandbox.cache().join("gc.lock");
    delete(&lock)?;
    fs::create_dir(&lock)?;
    let output = sandbox.run(&["sync"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(50), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "{} is a folder where fetchloom keeps its lock file: remove that folder",
            lock.display()
        )),
        "{stderr}"
    );
    // moving the cache elsewhere is no fix for a folder in it
    assert!(!stderr.contains("FETCHLOOM_CACHE"), "{stderr}");
    fs::remove_dir(&lock)?;
    let state = sandbox.work().join(".fetchloom").join("state");
    delete(&state)?;
    fs::create_dir(&state)?;
    let output = sandbox.run(&["sync"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(50), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "help: remove the folder {}, where fetchloom keeps that list",
            state.display()
        )),
        "{stderr}"
    );
    Ok(())
}

/// an add places what it adds alone, and a project settled before it stays settled, so a sync
/// on a checkout it may not write has nothing to do.
#[cfg(unix)]
#[test]
fn an_add_leaves_a_settled_project_settled() -> Result {
    if rustix::process::geteuid().is_root() {
        return crate::support::skipped("unprivileged", "root ignores file permissions");
    }
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let tips = Server::start("/files/tips.csv", vec![file(b"tip\n1\n", "\"t1\"")])?;
    sandbox.allow(&tips.url);
    let output = sandbox.run(&["add", &tips.url])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    writable(&sandbox.work(), false)?;
    let settled = sandbox.run(&["sync"]);
    writable(&sandbox.work(), true)?;
    let settled = settled?;
    assert_eq!(settled.status.code(), Some(0), "{}", text(&settled.stderr)?);
    Ok(())
}

/// an add of one link whose size only its server states is held to `cache_budget` before the
/// download writes a byte: with no one to answer it stops and changes nothing, and --yes goes on
/// with a warning.
#[test]
fn an_add_of_one_link_is_held_to_the_cache_budget() -> Result {
    let sandbox = Sandbox::new()?;
    let big = vec![b'z'; 3000];
    let server = Server::start(
        "/files/big.bin",
        vec![file(&big, "\"z\""), file(&big, "\"z\"")],
    )?;
    sandbox.allow(&server.url);
    let add = |yes: &str| {
        let args: Vec<&str> = [yes, "--json", "add", &server.url]
            .into_iter()
            .filter(|arg| !arg.is_empty())
            .collect();
        sandbox
            .command_in(&sandbox.work(), &args)
            .env("FETCHLOOM_CACHE_BUDGET", "1K")
            .output()
    };
    let refused = add("")?;
    let document = json(&refused)?;
    assert_eq!(refused.status.code(), Some(1), "{document}");
    let error = &document["errors"][0];
    assert_eq!(error["kind"], "unconfirmed", "{document}");
    assert_eq!(
        error["message"],
        "downloading big.bin would bring the cache to 2.9 KiB, past the 1.0 KiB cache_budget",
        "{document}"
    );
    assert!(!sandbox.work().join("data.toml").exists());
    let added = add("--yes")?;
    let document = json(&added)?;
    assert_eq!(added.status.code(), Some(0), "{document}");
    let warned = crate::support::warning(&document, "cache.over_budget")["message"].to_string();
    assert!(
        warned.contains(
            "downloading big.bin brings the cache to 2.9 KiB, past the 1.0 KiB cache_budget"
        ),
        "{document}"
    );
    Ok(())
}

/// the budget holds the cache's files as the disk stores them, as `fetchloom cache` counts them,
/// so a link whose size only its answer states finds no room under a budget the cache fills on
/// disk, though its files' bytes alone would leave room.
#[test]
fn a_link_is_held_to_the_budget_as_the_disk_stores_the_cache() -> Result {
    let sandbox = Sandbox::new()?;
    let first = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &first)?;
    let report = json(&sandbox.run(&["--json", "cache"])?)?;
    let on_disk = report["result"]["on_disk"].as_u64().unwrap_or_default();
    if on_disk < IRIS.len() as u64 + 100 {
        return crate::support::skipped(
            "disk-blocks",
            "this disk keeps a small file in no block of its own",
        );
    }
    let second = Server::start("/files/small.bin", vec![file(&[b'z'; 100], "\"z\"")])?;
    sandbox.allow(&second.url);
    let output = sandbox
        .command_in(&sandbox.work(), &["--json", "add", &second.url])
        .env("FETCHLOOM_CACHE_BUDGET", format!("{on_disk}B"))
        .output()?;
    let document = json(&output)?;
    assert_eq!(output.status.code(), Some(1), "{document}");
    assert_eq!(document["errors"][0]["kind"], "unconfirmed", "{document}");
    Ok(())
}

/// the budget's question names the command that would pass it. an add touches only what it adds,
/// so in a fresh clone it is the pinned two, of a size data.lock knows, that passes the budget.
#[test]
fn an_add_past_the_cache_budget_is_named_as_an_add() -> Result {
    let sandbox = Sandbox::new()?;
    let (one, two) = (vec![b'x'; 1024], vec![b'y'; 1024]);
    let first = Server::start("/one.bin", vec![file(&one, "\"a\"")])?;
    let second = Server::start("/two.bin", vec![file(&two, "\"b\"")])?;
    for server in [&first, &second] {
        sandbox.allow(&server.url);
        let output = sandbox.run(&["add", &server.url])?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    }
    let fresh = clone(&sandbox, "fresh")?;
    let empty = sandbox.folder("empty-cache")?;
    let output = sandbox
        .command_in(&fresh, &["--json", "add", &second.url])
        .env("FETCHLOOM_CACHE", &empty)
        .env("FETCHLOOM_CACHE_BUDGET", "512B")
        .output()?;
    let document = json(&output)?;
    assert_eq!(output.status.code(), Some(1), "{document}");
    let message = document["errors"][0]["message"]
        .as_str()
        .unwrap_or_default();
    assert_eq!(
        message, "this add would bring the cache to 1.0 KiB, past the 512 B cache_budget",
        "{document}"
    );
    // two is what the add brings, so only one is offered for removal
    assert_eq!(
        document["errors"][0]["details"][1], "this project's largest dataset is one (1.0 KiB)",
        "{document}"
    );
    Ok(())
}

/// a sync that must ask first says what it would download in the question alone: no line says
/// the files are downloading before anyone said yes, and the line after a yes counts the same.
#[test]
fn a_download_that_needs_a_yes_is_told_only_once_it_starts() -> Result {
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
    let sync = |args: &[&str]| {
        sandbox
            .command_in(&fresh, args)
            .env("FETCHLOOM_CACHE", &empty)
            .env("FETCHLOOM_ASK_ABOVE", "1K")
            .output()
    };
    let refused = sync(&["sync"])?;
    let stderr = text(&refused.stderr)?;
    assert_eq!(refused.status.code(), Some(1), "{stderr}");
    assert!(!stderr.contains("Downloading"), "{stderr}");
    assert!(
        stderr.contains("downloading 2 files needs 2.0 KiB, and fetchloom cannot ask you here"),
        "{stderr}"
    );
    let agreed = sync(&["sync", "--yes"])?;
    let stderr = text(&agreed.stderr)?;
    assert_eq!(agreed.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains("Downloading 2 files \u{b7} 2.0 KiB"),
        "{stderr}"
    );
    Ok(())
}

/// a `--json` sync of a fresh clone of the work folder's project, with an empty cache of its own.
fn synced_fresh(sandbox: &Sandbox) -> Result<(std::path::PathBuf, std::process::Output)> {
    let fresh = clone(sandbox, "fresh")?;
    let output = sandbox
        .command_in(&fresh, &["--json", "sync"])
        .env("FETCHLOOM_CACHE", sandbox.folder("empty-cache")?)
        .env("FETCHLOOM_RETRIES", "0")
        .output()?;
    Ok((fresh, output))
}

/// an archive no source serves now fails before the other files download, and they still do.
#[test]
fn an_archive_that_cannot_be_got_stops_no_other_download() -> Result {
    let sandbox = Sandbox::new()?;
    let zipped = zip_of(&[("a.csv", b"a\n"), ("b.csv", b"b\n")])?;
    let one = Server::start(
        "/one.csv",
        vec![file(b"one\n", "\"o\""), file(b"one\n", "\"o\"")],
    )?;
    let gone = reply("404 Not Found", &[("Content-Length", "0")], b"");
    let archive = Server::start("/arch.zip", vec![file(&zipped, "\"z\""), gone])?;
    for server in [&one, &archive] {
        sandbox.allow(&server.url);
        let output = sandbox.run(&["add", &server.url])?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    }

    let (fresh, output) = synced_fresh(&sandbox)?;
    let document = json(&output)?;
    assert_eq!(output.status.code(), Some(10), "{document}");
    let placed = fresh.join("data/one/one.csv");
    assert!(placed.exists(), "{document}");
    assert_eq!(fs::read(placed)?, b"one\n", "{document}");
    let result = &document["result"];
    assert_eq!(result["datasets"], serde_json::json!(["one"]), "{document}");
    assert_eq!(result["waiting"], serde_json::json!(["arch"]), "{document}");
    Ok(())
}

/// one archive that cannot be got keeps no other archive of the same run packed: the one that
/// came is unpacked and its dataset placed, and only the missing one's dataset waits.
#[test]
fn an_archive_that_cannot_be_got_keeps_no_other_archive_packed() -> Result {
    let sandbox = Sandbox::new()?;
    let kept = zip_of(&[("a.csv", b"a\n"), ("b.csv", b"b\n")])?;
    let lost = zip_of(&[("c.csv", b"c\n"), ("d.csv", b"d\n")])?;
    let gone = reply("404 Not Found", &[("Content-Length", "0")], b"");
    let first = Server::start(
        "/first.zip",
        vec![file(&kept, "\"k\""), file(&kept, "\"k\"")],
    )?;
    let second = Server::start("/second.zip", vec![file(&lost, "\"l\""), gone])?;
    for server in [&first, &second] {
        sandbox.allow(&server.url);
        let output = sandbox.run(&["add", &server.url])?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    }

    let (fresh, output) = synced_fresh(&sandbox)?;
    let document = json(&output)?;
    assert_eq!(output.status.code(), Some(10), "{document}");
    assert_eq!(
        fs::read(fresh.join("data/first/a.csv"))?,
        b"a\n",
        "{document}"
    );
    let result = &document["result"];
    assert_eq!(
        result["datasets"],
        serde_json::json!(["first"]),
        "{document}"
    );
    assert_eq!(
        result["waiting"],
        serde_json::json!(["second"]),
        "{document}"
    );
    Ok(())
}

/// an import this machine lacks waits with its own error, and the other files still download.
#[test]
fn an_import_the_cache_lacks_stops_no_other_download() -> Result {
    let sandbox = Sandbox::new()?;
    let one = Server::start(
        "/one.csv",
        vec![file(b"one\n", "\"o\""), file(b"one\n", "\"o\"")],
    )?;
    sandbox.allow(&one.url);
    let flowers = sandbox.folder("flowers")?;
    fs::write(flowers.join("petals.csv"), b"length\n1.4\n")?;
    for reference in [one.url.as_str(), "../flowers"] {
        let output = sandbox.run(&["add", reference])?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    }

    let (fresh, output) = synced_fresh(&sandbox)?;
    let document = json(&output)?;
    assert_eq!(output.status.code(), Some(10), "{document}");
    let placed = fresh.join("data/one/one.csv");
    assert!(placed.exists(), "{document}");
    assert_eq!(fs::read(placed)?, b"one\n", "{document}");
    let error = &document["errors"][0];
    assert_eq!(
        error["message"],
        "flowers was imported from files, and this machine's cache does not hold them",
        "{document}"
    );
    assert!(
        !error["help"].to_string().contains("sync one"),
        "{document}"
    );
    let result = &document["result"];
    assert_eq!(result["datasets"], serde_json::json!(["one"]), "{document}");
    assert_eq!(
        result["waiting"],
        serde_json::json!(["flowers"]),
        "{document}"
    );
    Ok(())
}

/// freeing space cannot help, so the refusal comes before the question about room.
#[test]
fn a_pinned_file_fat32_cannot_hold_is_refused_before_anything_downloads() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let fresh = clone(&sandbox, "fresh")?;
    let lock = fresh.join("data.lock");
    let text = fs::read_to_string(&lock)?;
    let pinned = format!("size = {}", IRIS.len());
    assert!(text.contains(&pinned), "{text}");
    let largest: u64 = (1 << 32) - 1;
    for (size, filesystem, kind) in [
        (largest + 1, "fat32", "local.io"),
        (largest, "fat32", "unconfirmed"),
        (largest + 1, "exfat", "unconfirmed"),
    ] {
        fs::write(&lock, text.replace(&pinned, &format!("size = {size}")))?;
        let cache = sandbox.folder(&format!("cache-{size}-{filesystem}"))?;
        let output = sandbox
            .command_in(&fresh, &["--json", "sync"])
            .env("FETCHLOOM_CACHE", &cache)
            .env("FETCHLOOM_TEST_FILESYSTEM", filesystem)
            .env("FETCHLOOM_TEST_FREE", "1024")
            .output()?;
        let document = json(&output)?;
        let error = &document["errors"][0];
        assert_eq!(error["kind"], kind, "{size} on {filesystem}: {error}");
        assert_eq!(document["work"]["requests"], 0, "{size} on {filesystem}");
        if kind == "local.io" {
            assert_eq!(
                error["message"],
                format!(
                    "the cache at {} is on a FAT32 disk, which holds no file of 4 GiB or more, and iris/iris.csv is 4.0 GiB",
                    cache.display()
                )
            );
        }
    }
    assert_eq!(server.requests().len(), 1, "the add alone downloaded");
    Ok(())
}

/// kaggle serves `train.csv` beside `train.csv.zip`, a zip of it. excluding data/kag/train.csv
/// would leave out the zip's copy, the wanted file, so no run may offer one.
#[cfg(debug_assertions)]
#[test]
fn an_exclude_that_left_out_a_listed_file_is_never_called_one_that_missed() -> Result {
    use crate::buckets::{s3_listing, s3_page};
    use crate::support::Routes;
    use crate::support::md5_hex;

    let sandbox = Sandbox::new()?;
    let zipped = zip_of(&[("train.csv", b"id,y\n1,0\n")])?;
    let objects: [(&str, &[u8]); 3] = [
        ("kag/test.csv", b"id\n3\n"),
        ("kag/train.csv", b"id,y\n9,9\n"),
        ("kag/train.csv.zip", &zipped),
    ];
    let base = "/kag-bucket.s3.amazonaws.com/";
    let mut routes = vec![(s3_listing(base, "kag/", None), s3_page(&objects, None))];
    for (key, body) in objects {
        let etag = format!("\"{}\"", md5_hex(body));
        routes.push((format!("{base}{key}"), file(body, &etag)));
    }
    let routes = Routes::start(routes)?;
    let run = |args: &[&str]| -> Result<(Option<i32>, String)> {
        let output = sandbox
            .command(args)
            .env("FETCHLOOM_TEST_HOSTS", &routes.url)
            .output()?;
        let said = format!("{}{}", text(&output.stdout)?, text(&output.stderr)?);
        Ok((output.status.code(), said))
    };
    let (code, said) = run(&["add", "s3://kag-bucket/kag/"])?;
    assert_eq!(code, Some(50), "{said}");
    assert!(said.contains("--exclude \"train.csv\""), "{said}");
    let train = sandbox.work().join("data/kag/train.csv");
    let test = sandbox.work().join("data/kag/test.csv");
    let (code, said) = run(&["add", "s3://kag-bucket/kag/", "--exclude", "train.csv"])?;
    assert_eq!(code, Some(0), "{said}");
    assert!(!said.contains("does not reach"), "{said}");
    assert_eq!(fs::read(&train)?, b"id,y\n1,0\n", "the zip's train.csv");
    // a missing file makes status and sync plan, rather than find the project settled
    delete(&test)?;
    for args in [&["status"][..], &["sync"], &["status"]] {
        let (code, said) = run(args)?;
        assert_eq!(code, Some(0), "{args:?}: {said}");
        assert!(
            !said.contains("does not reach") && !said.contains("exclude data/kag/train.csv"),
            "{args:?}: {said}"
        );
    }
    assert_eq!(fs::read(&train)?, b"id,y\n1,0\n");
    assert_eq!(fs::read(&test)?, b"id\n3\n", "sync put it back");
    Ok(())
}

/// the edited size and the old SHA-256 fit no bytes a source or mirror could send, so data.lock
/// itself is wrong rather than the files in place.
#[test]
fn a_size_the_pinned_bytes_do_not_have_stops_until_data_lock_is_restored() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let lock = sandbox.work().join("data.lock");
    let pinned = fs::read_to_string(&lock)?;
    let size = format!("size = {}", IRIS.len());
    assert!(pinned.contains(&size), "{pinned}");
    fs::write(
        &lock,
        pinned.replace(&size, &format!("size = {}", IRIS.len() + 1)),
    )?;
    let said = format!(
        "data.lock pins iris/iris.csv at {} bytes, but its SHA-256 is that of {} bytes on this machine",
        IRIS.len() + 1,
        IRIS.len()
    );
    for args in [
        &["--json", "status"][..],
        &["--json", "lock", "--check"],
        &["--json", "sync"],
        &["--json", "sync", "--force"],
    ] {
        let output = sandbox.run(args)?;
        let document = json(&output)?;
        let error = &document["errors"][0];
        assert_eq!(output.status.code(), Some(50), "{args:?}: {document}");
        assert_eq!(error["kind"], "project.invalid", "{args:?}");
        assert_eq!(error["message"], said.as_str(), "{args:?}");
        assert!(error["fix"].is_null(), "{args:?}: {error}");
    }
    assert_eq!(fs::read(sandbox.work().join("data/iris/iris.csv"))?, IRIS);
    fs::write(&lock, &pinned)?;
    let synced = sandbox.run(&["sync"])?;
    let stderr = text(&synced.stderr)?;
    assert_eq!(synced.status.code(), Some(0), "{stderr}");
    assert!(stderr.contains("nothing to do"), "{stderr}");
    assert_eq!(server.requests().len(), 1, "only the add downloaded");
    Ok(())
}

/// a folder named data.toml still marks its project, so no command there suggests starting one.
#[test]
fn a_folder_named_data_toml_is_told_as_such() -> Result {
    let sandbox = Sandbox::new()?;
    let work = sandbox.work();
    fs::create_dir_all(work.join("data.toml"))?;
    let sub = work.join("sub");
    fs::create_dir_all(&sub)?;
    for folder in [&work, &sub] {
        let output = sandbox.command_in(folder, &["status"]).output()?;
        assert_eq!(output.status.code(), Some(50), "{}", text(&output.stderr)?);
        let stderr = text(&output.stderr)?;
        assert!(
            stderr.contains("data.toml is a folder, not a file"),
            "{stderr}"
        );
        assert!(!stderr.contains("fetchloom add"), "{stderr}");
    }
    let mut left: Vec<String> = fs::read_dir(&work)?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
        .collect::<Result<_>>()?;
    left.sort();
    assert_eq!(left, ["data.toml", "sub"]);
    Ok(())
}

/// committing what the suggestion names leaves nothing untracked: each dataset's folder keeps
/// itself out of git, so no .gitignore beside data.toml is named or written.
#[cfg(target_os = "linux")]
#[test]
fn the_commit_a_git_project_is_told_leaves_nothing_untracked() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    if crate::merge::ok(&sandbox, &["init", "-q"])?.is_none() {
        return Ok(());
    }
    sandbox.allow(&server.url);
    let Some(screen) = sandbox.on_a_terminal(&["add", &server.url])? else {
        return Ok(());
    };
    let origin = server.url.trim_end_matches(PATH);
    assert!(
        screen.contains(&format!(
            "\n  next: commit data.toml and data.lock; anyone who clones runs `fetchloom settings set allowed_origins {origin}`, plus any origins they already allow, then `fetchloom sync`\n"
        )),
        "{screen}"
    );
    crate::merge::ok(&sandbox, &["add", "data.toml", "data.lock"])?;
    let left = crate::merge::git(&sandbox, &sandbox.work(), &["status", "--porcelain"])?
        .ok_or("no git")?;
    assert_eq!(text(&left.stdout)?, "A  data.lock\nA  data.toml\n");
    Ok(())
}

/// data.lock keeps a dataset's title as its source wrote it, control characters and all: an
/// unrelated add writes data.lock again with the same bytes for it, and what fetchloom prints
/// shows them escaped, never raw.
#[test]
fn a_title_stays_as_written_when_data_lock_is_written_again() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let lock = sandbox.work().join("data.lock");
    let pinned = fs::read_to_string(&lock)?;
    let resolved = pinned
        .lines()
        .find(|line| line.starts_with("resolved = "))
        .ok_or("no resolved line")?;
    let title = "title = \"Iris\\u001B]0;x\\u0007\"";
    fs::write(
        &lock,
        pinned.replace(resolved, &format!("{resolved}\n{title}")),
    )?;
    fs::write(sandbox.folder("other")?.join("o.csv"), "o")?;
    let other = sandbox.run(&["add", "../other", "--as", "other"])?;
    assert_eq!(other.status.code(), Some(0), "{}", text(&other.stderr)?);
    let written = fs::read_to_string(&lock)?;
    assert!(written.contains(&format!("{title}\n")), "{written}");

    let listed = sandbox.run(&["--json", "list"])?;
    assert!(!listed.stdout.contains(&0x1b), "json keeps it escaped");
    let document = json(&listed)?;
    let iris = document["result"]["datasets"]
        .as_array()
        .and_then(|datasets| datasets.iter().find(|dataset| dataset["name"] == "iris"))
        .ok_or("no iris")?;
    assert_eq!(iris["title"], "Iris\u{1b}]0;x\u{7}");
    for args in [&["list"][..], &["list", "iris"]] {
        let shown = sandbox.run(args)?;
        for stream in [&shown.stdout, &shown.stderr] {
            assert!(
                !stream.contains(&0x1b) && !stream.contains(&0x07),
                "{args:?}"
            );
        }
    }
    Ok(())
}

/// fetchloom with `args` in `folder`, writing every source's list beside data.lock.
pub(crate) fn listing_in(
    sandbox: &Sandbox,
    folder: &std::path::Path,
    args: &[&str],
) -> Result<std::process::Output> {
    Ok(sandbox
        .command_in(folder, args)
        .env("FETCHLOOM_TEST_INLINE", "0")
        .output()?)
}

/// [`clone`] with every list of data.lock.d but `left_out`'s, as `git commit -a` leaves a new list
/// out. gives the clone's folder and the part it lacks.
fn clone_without(sandbox: &Sandbox, left_out: &str) -> Result<(std::path::PathBuf, String)> {
    let folder = clone(sandbox, "clone")?;
    fs::create_dir(folder.join("data.lock.d"))?;
    let mut missing = None;
    for part in parts(sandbox)? {
        if part.starts_with(&format!("data.lock.d/{left_out}.")) {
            missing = Some(part);
        } else {
            fs::copy(sandbox.work().join(&part), folder.join(&part))?;
        }
    }
    Ok((folder, missing.ok_or("no list to leave out")?))
}

/// `lock --check` in `folder` says the list `part` of `name` is not there.
fn checked_missing(sandbox: &Sandbox, folder: &std::path::Path, name: &str, part: &str) -> Result {
    let output = listing_in(sandbox, folder, &["--json", "lock", "--check"])?;
    assert_eq!(output.status.code(), Some(50), "{}", text(&output.stderr)?);
    let error = &json(&output)?["errors"][0];
    assert_eq!(error["kind"], "project.invalid");
    assert_eq!(
        error["message"],
        format!("data.lock names {part}, the file list of {name}, which is not there")
    );
    Ok(())
}

/// a clone that lacks the list of big, imported from files: big waits alone, so every command
/// that pins or places the rest works and writes data.lock as it was.
#[test]
fn a_clone_missing_an_import_list_waits_for_it_alone() -> Result {
    let sandbox = Sandbox::new()?;
    for (name, files) in [("big", &["a.csv", "b.csv"][..]), ("small", &["c.csv"])] {
        let folder = sandbox.folder(name)?;
        for each in files {
            fs::write(folder.join(each), each)?;
        }
        let added = listing_in(
            &sandbox,
            &sandbox.work(),
            &["add", &folder.to_string_lossy(), "--as", name],
        )?;
        assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    }
    let (clone, part) = clone_without(&sandbox, "big")?;
    let lock = fs::read(clone.join("data.lock"))?;
    for args in [
        &["sync"][..],
        &["sync", "--dry-run"],
        &["lock"],
        &["lock", "--dry-run"],
    ] {
        let output = listing_in(&sandbox, &clone, args)?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(0), "{args:?}: {stderr}");
        assert_eq!(fs::read(clone.join("data.lock"))?, lock, "{args:?}");
    }
    let synced = listing_in(&sandbox, &clone, &["sync"])?;
    let stderr = text(&synced.stderr)?;
    assert!(
        stderr.contains("the file list of big, which is not there, so big waits for it"),
        "{stderr}"
    );
    assert_eq!(fs::read(clone.join("data/small/c.csv"))?, b"c.csv");
    assert!(!clone.join("data/big").exists());
    checked_missing(&sandbox, &clone, "big", &part)
}

/// a clone that lacks iris's list never asks iris's source, which serves other bytes now: iris
/// waits, and the rest syncs and locks with data.lock as it was.
#[test]
fn a_clone_missing_a_fetched_list_never_asks_its_source() -> Result {
    let sandbox = Sandbox::new()?;
    let routes = crate::support::Routes::start(vec![
        (PATH.to_owned(), file(IRIS, "\"v1\"")),
        ("/files/b.csv".to_owned(), file(b"b\n", "\"b1\"")),
    ])?;
    sandbox.allow(&routes.url);
    for (name, path) in [("iris", PATH), ("b", "/files/b.csv")] {
        let link = format!("{}{path}", routes.url);
        let added = listing_in(&sandbox, &sandbox.work(), &["add", &link, "--as", name])?;
        assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    }
    routes.change(vec![(
        PATH.to_owned(),
        file(b"sepal_length\n9.9\n", "\"v2\""),
    )]);
    let (clone, part) = clone_without(&sandbox, "iris")?;
    let lock = fs::read(clone.join("data.lock"))?;
    let asked = routes.requests().len();
    for args in [
        &["sync"][..],
        &["sync", "--dry-run"],
        &["lock"],
        &["lock", "--dry-run"],
    ] {
        let output = listing_in(&sandbox, &clone, args)?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(0), "{args:?}: {stderr}");
        assert_eq!(fs::read(clone.join("data.lock"))?, lock, "{args:?}");
    }
    assert_eq!(routes.requests().len(), asked, "{:?}", routes.requests());
    assert_eq!(fs::read(clone.join("data/b/b.csv"))?, b"b\n");
    assert!(!clone.join("data/iris").exists());
    // an audit asks about b's file alone, and one of iris stops with the warning's words
    let audited = listing_in(&sandbox, &clone, &["--json", "audit"])?;
    assert_eq!(audited.status.code(), Some(0), "{}", text(&audited.stderr)?);
    assert_eq!(json(&audited)?["result"]["files"], 1);
    assert_eq!(
        routes.requests().len(),
        asked + 1,
        "{:?}",
        routes.requests()
    );
    let audited = listing_in(&sandbox, &clone, &["audit"])?;
    let stderr = text(&audited.stderr)?;
    assert!(
        stderr.contains("Ok the file in data.lock is still served at its pinned size, and its source lists it as data.lock pins it, but iris waits for its file list and was not asked"),
        "{stderr}"
    );
    let audited = listing_in(&sandbox, &clone, &["--json", "audit", "iris"])?;
    assert_eq!(
        audited.status.code(),
        Some(50),
        "{}",
        text(&audited.stderr)?
    );
    assert_eq!(
        json(&audited)?["errors"][0]["message"],
        format!("data.lock names {part}, the file list of iris, which is not there")
    );
    // a ci check of every dataset fails at the list it could not audit, after auditing the rest
    let checked = listing_in(&sandbox, &clone, &["--json", "audit", "--check"])?;
    let document = json(&checked)?;
    assert_eq!(checked.status.code(), Some(50), "{document}");
    assert_eq!(
        document["errors"][0]["message"],
        format!("data.lock names {part}, the file list of iris, which is not there")
    );
    assert_eq!(document["result"]["files"], 1, "{document}");
    checked_missing(&sandbox, &clone, "iris", &part)
}

/// a data.lock field this fetchloom does not know, as a newer fetchloom may write, stops each
/// reader with words that ask for that fetchloom, never with advice to delete data.lock and pin
/// anew, which would throw its pins away.
#[test]
fn a_lock_a_newer_fetchloom_wrote_asks_for_that_fetchloom() -> Result {
    let sandbox = Sandbox::new()?;
    let folder = sandbox.folder("flowers")?;
    fs::write(folder.join("sepals.csv"), b"length\n5.1\n")?;
    let added = sandbox.run(&["add", "../flowers"])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let path = sandbox.work().join("data.lock");
    let lock = fs::read_to_string(&path)?.replacen("locked = ", "citation = \"x\"\nlocked = ", 1);
    fs::write(&path, &lock)?;
    let line = lock[..lock.find("citation").unwrap_or_default()]
        .matches('\n')
        .count()
        + 1;
    for command in [&["lock", "--check"][..], &["status"], &["export"]] {
        let output = sandbox.run(&[&["--json"][..], command].concat())?;
        assert_eq!(output.status.code(), Some(50), "{command:?}");
        let error = &json(&output)?["errors"][0];
        assert_eq!(error["kind"], "project.invalid", "{command:?}");
        assert_eq!(
            error["message"],
            format!(
                "data.lock holds citation on line {line}, a field this fetchloom does not know, so a newer fetchloom likely wrote it"
            ),
            "{command:?}"
        );
        assert_eq!(
            error["help"],
            "install a newer fetchloom to read it; if someone edited data.lock by hand, restore it from git",
            "{command:?}"
        );
        assert_eq!(error["fix"], serde_json::Value::Null, "{command:?}");
    }
    Ok(())
}

/// a project whose data.toml asks for a newer fetchloom in `required_version` stops every
/// command that reads it with both versions and how to update, before any other key is read and
/// with nothing written; a version in its range works as before.
#[test]
fn a_project_needing_a_newer_fetchloom_stops_every_command() -> Result {
    let sandbox = Sandbox::new()?;
    let folder = sandbox.folder("flowers")?;
    fs::write(folder.join("sepals.csv"), b"length\n5.1\n")?;
    let added = sandbox.run(&["add", "../flowers"])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let path = sandbox.work().join("data.toml");
    let manifest = fs::read_to_string(&path)?;
    let running = env!("CARGO_PKG_VERSION");
    fs::write(
        &path,
        format!("required_version = \">={running}\"\n{manifest}"),
    )?;
    for command in [&["status", "--check"][..], &["sync"], &["lock", "--check"]] {
        let output = sandbox.run(command)?;
        assert_eq!(
            output.status.code(),
            Some(0),
            "{command:?}: {}",
            text(&output.stderr)?
        );
    }
    let needing = format!(
        "required_version = \">=999.0\"\n{manifest}citation = \"a key a newer fetchloom reads\"\n"
    );
    fs::write(&path, &needing)?;
    let lock = fs::read(sandbox.work().join("data.lock"))?;
    let mirror = sandbox.folder("mirror")?;
    let mirror = mirror.to_string_lossy();
    for command in [
        &["status"][..],
        &["sync"],
        &["lock"],
        &["list"],
        &["path", "flowers"],
        &["add", "../flowers", "--as", "petals"],
        &["remove", "flowers"],
        &["exclude", "data/flowers/sepals.csv"],
        &["drop", "flowers"],
        &["export"],
        &["push", "--to", &mirror],
    ] {
        let output = sandbox.run(&[&["--json"][..], command].concat())?;
        assert_eq!(output.status.code(), Some(50), "{command:?}");
        let error = &json(&output)?["errors"][0];
        assert_eq!(error["kind"], "project.invalid", "{command:?}");
        assert_eq!(
            error["message"],
            format!("this project needs fetchloom >=999.0, and this one is {running}"),
            "{command:?}"
        );
        let help = error["help"].as_str().unwrap_or_default();
        assert!(
            help.starts_with(
                "update fetchloom to a version that matches >=999.0, as https://nikhil-yn-aix.github.io/fetchloom/user/start/install/ shows, then run `fetchloom --json "
            ),
            "{command:?}: {help}"
        );
        assert_eq!(fs::read_to_string(&path)?, needing, "{command:?}");
        assert_eq!(
            fs::read(sandbox.work().join("data.lock"))?,
            lock,
            "{command:?}"
        );
    }
    let output = sandbox.run(&["status"])?;
    assert_eq!(
        text(&output.stderr)?,
        format!(
            "error: this project needs fetchloom >=999.0, and this one is {running}\n  data.toml:1   required_version = \">=999.0\"\n  help: update fetchloom to a version that matches >=999.0, as https://nikhil-yn-aix.github.io/fetchloom/user/start/install/ shows, then run `fetchloom status` again\n"
        )
    );
    Ok(())
}

/// big, imported from files, and small, each with its list in data.lock.d, then a clone that
/// lacks big's list: gives the clone's folder and the part it lacks.
pub(crate) fn clone_without_big(sandbox: &Sandbox) -> Result<(std::path::PathBuf, String)> {
    for (name, files) in [("big", &["a.csv", "b.csv"][..]), ("small", &["c.csv"])] {
        let folder = sandbox.folder(name)?;
        for each in files {
            fs::write(folder.join(each), each)?;
        }
        let added = listing_in(
            sandbox,
            &sandbox.work(),
            &["add", &folder.to_string_lossy(), "--as", name],
        )?;
        assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    }
    clone_without(sandbox, "big")
}

/// the git command that brings back a list deleted in this clone, told to a run given -C from
/// another folder, names the clone, as every command a help names does after -C.
#[test]
fn a_missing_list_names_the_clone_in_its_git_command() -> Result {
    let sandbox = Sandbox::new()?;
    let (clone, _) = clone_without_big(&sandbox)?;
    let clone_folder = clone.display().to_string();
    let checked = listing_in(
        &sandbox,
        &sandbox.work(),
        &["--json", "-C", &clone_folder, "lock", "--check"],
    )?;
    let document = json(&checked)?;
    assert_eq!(checked.status.code(), Some(50), "{document}");
    let help = document["errors"][0]["help"].as_str().unwrap_or_default();
    assert!(
        help.contains("`git -C ") && help.ends_with(" checkout -- data.lock.d`"),
        "{help}"
    );
    Ok(())
}

/// in a project whose list of big is gone, plain `export`, and `remove` or `exclude` of another
/// dataset work, export telling that big waits; `export big` and an exclude inside big's folder
/// say that its list is not there.
#[test]
fn commands_of_other_datasets_go_on_while_a_list_is_missing() -> Result {
    let sandbox = Sandbox::new()?;
    let (_, part) = clone_without_big(&sandbox)?;
    let pair = sandbox.folder("pair")?;
    for name in ["d.csv", "e.csv"] {
        fs::write(pair.join(name), name)?;
    }
    let pair = pair.to_string_lossy();
    let added = listing_in(&sandbox, &sandbox.work(), &["add", &pair, "--as", "pair"])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    fs::remove_file(sandbox.work().join(&part))?;
    let exported = listing_in(&sandbox, &sandbox.work(), &["export"])?;
    let stderr = text(&exported.stderr)?;
    assert_eq!(exported.status.code(), Some(0), "{stderr}");
    assert!(stderr.contains("so big waits for it"), "{stderr}");
    let stdout = text(&exported.stdout)?;
    assert!(
        stdout.contains("data/small/c.csv") && !stdout.contains("data/big/"),
        "{stdout}"
    );
    for args in [
        &["remove", "small", "--dry-run"][..],
        &["exclude", "data/pair/d.csv", "--dry-run"],
    ] {
        let output = listing_in(&sandbox, &sandbox.work(), args)?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(0), "{args:?}: {stderr}");
    }
    let said = format!("data.lock names {part}, the file list of big, which is not there");
    for args in [
        &["--json", "export", "big"][..],
        &["--json", "exclude", "data/big/a.csv", "--dry-run"],
    ] {
        let output = listing_in(&sandbox, &sandbox.work(), args)?;
        assert_eq!(output.status.code(), Some(50), "{args:?}");
        assert_eq!(json(&output)?["errors"][0]["message"], said, "{args:?}");
    }
    Ok(())
}

/// a waiting dataset whose table data.toml no longer has, deleted, renamed or changed, is no pin
/// data.toml asks for: `lock` takes its entry out and says so, pins a new or changed table from
/// its source, and `lock --check` passes after it, rather than `lock` saying all is up to date
/// while `--check` fails.
#[test]
fn a_waiting_dataset_data_toml_no_longer_asks_for_goes() -> Result {
    let sandbox = Sandbox::new()?;
    let routes = crate::support::Routes::start(vec![
        (PATH.to_owned(), file(IRIS, "\"v1\"")),
        ("/files/b.csv".to_owned(), file(b"b\n", "\"b1\"")),
    ])?;
    sandbox.allow(&routes.url);
    for (name, path) in [("iris", PATH), ("b", "/files/b.csv")] {
        let link = format!("{}{path}", routes.url);
        let added = listing_in(&sandbox, &sandbox.work(), &["add", &link, "--as", name])?;
        assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    }
    let (clone, _) = clone_without(&sandbox, "iris")?;
    // what iris serves now gives its list another name than the one the clone lacks
    routes.change(vec![
        (PATH.to_owned(), file(b"sepal_length\n9.9\n", "\"v2\"")),
        ("/files/b.csv".to_owned(), file(b"b\n", "\"b1\"")),
    ]);
    let manifest = clone.join("data.toml");
    let text_of = fs::read_to_string(&manifest)?;
    let table = format!("[datasets.iris]\nref = \"{}{PATH}\"\n", routes.url);
    assert!(text_of.contains(&table), "{text_of}");
    let lock = fs::read(clone.join("data.lock"))?;
    let selected = text_of.replace(&table, &format!("{table}select = \"*.csv\"\n"));
    for (edited, would, said, pinned) in [
        (
            text_of.replace(&table, ""),
            "Would remove iris from data.lock",
            "Removed iris from data.lock",
            None,
        ),
        (
            text_of.replace("[datasets.iris]", "[datasets.flowers]"),
            "Would remove iris from data.lock",
            "Removed iris from data.lock",
            Some("flowers"),
        ),
        (selected, "Would pin iris", "Pinned iris", Some("iris")),
    ] {
        fs::write(clone.join("data.lock"), &lock)?;
        fs::write(&manifest, &edited)?;
        let dry = listing_in(&sandbox, &clone, &["lock", "--dry-run"])?;
        let stderr = text(&dry.stderr)?;
        assert_eq!(dry.status.code(), Some(0), "{stderr}");
        assert!(stderr.contains(would), "{stderr}");
        let locked = listing_in(&sandbox, &clone, &["lock"])?;
        let stderr = text(&locked.stderr)?;
        assert_eq!(locked.status.code(), Some(0), "{stderr}");
        assert!(stderr.contains(said), "{stderr}");
        let written = fs::read_to_string(clone.join("data.lock"))?;
        match pinned {
            Some(name) => assert!(written.contains(&format!("name = \"{name}\"")), "{written}"),
            None => assert!(!written.contains("name = \"iris\""), "{written}"),
        }
        let checked = listing_in(&sandbox, &clone, &["lock", "--check"])?;
        assert_eq!(checked.status.code(), Some(0), "{}", text(&checked.stderr)?);
    }
    Ok(())
}

/// `list big` while big waits for its list says so, as status does, and never that data.lock has
/// no pin of it or that a sync would lock it; `--json` names the part it waits for.
#[test]
fn list_of_a_waiting_dataset_says_it_waits() -> Result {
    let sandbox = Sandbox::new()?;
    let (clone, part) = clone_without_big(&sandbox)?;
    let listed = listing_in(&sandbox, &clone, &["list", "big"])?;
    let shown = format!("{}{}", text(&listed.stdout)?, text(&listed.stderr)?);
    assert_eq!(listed.status.code(), Some(0), "{shown}");
    assert!(
        shown.contains(&format!("Waiting big · its file list {part} is not there")),
        "{shown}"
    );
    assert!(
        !shown.contains("Unlocked") && !shown.contains("to lock it"),
        "{shown}"
    );
    let listed = listing_in(&sandbox, &clone, &["--json", "list", "big"])?;
    let document = json(&listed)?;
    assert_eq!(
        document["result"]["datasets"][0]["waiting"],
        part.as_str(),
        "{document}"
    );
    let listed = listing_in(&sandbox, &clone, &["--json", "list", "small"])?;
    let document = json(&listed)?;
    assert!(
        document["result"]["datasets"][0].get("waiting").is_none(),
        "{document}"
    );
    Ok(())
}

/// `add <folder>` of the files of big, an import that waits for its list, supplies big as `add
/// <folder> --as big` does: its own files pin it again to the same list, which comes back, and
/// other files are refused with the list it waits for, never told that big pins other files with
/// help to remove it.
#[test]
fn adding_the_folder_of_a_waiting_import_supplies_it() -> Result {
    let sandbox = Sandbox::new()?;
    let (clone, part) = clone_without_big(&sandbox)?;
    let lock = fs::read_to_string(clone.join("data.lock"))?;
    let other = sandbox.folder("elsewhere")?.join("big");
    fs::create_dir(&other)?;
    fs::write(other.join("a.csv"), "other bytes")?;
    let own = sandbox.folder("big")?;
    for (folder, code) in [(&other, 50), (&own, 0)] {
        let folder = folder.to_string_lossy();
        for args in [
            &["--json", "add", &*folder][..],
            &["--json", "add", &*folder, "--as", "big"],
        ] {
            delete(&clone.join(&part)).ok();
            let added = listing_in(&sandbox, &clone, args)?;
            let document = json(&added)?;
            assert_eq!(added.status.code(), Some(code), "{args:?}: {document}");
            // a pin made again takes the time it was made
            let pins = |lock: &str| -> String {
                lock.lines()
                    .filter(|line| !line.starts_with("locked = "))
                    .collect()
            };
            let written = fs::read_to_string(clone.join("data.lock"))?;
            assert_eq!(pins(&written), pins(&lock), "{args:?}");
            if code == 0 {
                assert!(clone.join(&part).is_file(), "{args:?}: {document}");
                continue;
            }
            assert_eq!(written, lock, "{args:?}");
            let error = &document["errors"][0];
            assert_eq!(error["kind"], "project.invalid", "{args:?}: {document}");
            assert_eq!(
                error["message"],
                format!("data.lock names {part}, the file list of big, which is not there"),
                "{args:?}"
            );
        }
    }
    Ok(())
}

/// `add <link>` of iris, which data.toml has and which waits for its list, stops as `sync iris`
/// does, naming the list it waits for, never saying its archives hold no files.
#[test]
fn adding_the_link_of_a_waiting_dataset_says_it_waits() -> Result {
    let sandbox = Sandbox::new()?;
    let routes = crate::support::Routes::start(vec![
        (PATH.to_owned(), file(IRIS, "\"v1\"")),
        ("/files/b.csv".to_owned(), file(b"b\n", "\"b1\"")),
    ])?;
    sandbox.allow(&routes.url);
    let link = format!("{}{PATH}", routes.url);
    for (name, link) in [
        ("iris", link.clone()),
        ("b", format!("{}/files/b.csv", routes.url)),
    ] {
        let added = listing_in(&sandbox, &sandbox.work(), &["add", &link, "--as", name])?;
        assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    }
    let (clone, part) = clone_without(&sandbox, "iris")?;
    let lock = fs::read(clone.join("data.lock"))?;
    for args in [
        &["--json", "add", &*link][..],
        &["--json", "add", &*link, "--as", "iris"],
    ] {
        let added = listing_in(&sandbox, &clone, args)?;
        let document = json(&added)?;
        assert_eq!(added.status.code(), Some(50), "{args:?}: {document}");
        assert_eq!(
            document["errors"][0]["message"],
            format!("data.lock names {part}, the file list of iris, which is not there"),
            "{args:?}"
        );
        assert_eq!(fs::read(clone.join("data.lock"))?, lock, "{args:?}");
    }
    Ok(())
}

/// `lock --upgrade` while iris waits for its list never says every pin is up to date: iris was
/// not asked, and its closing line says so.
#[test]
fn an_upgrade_names_a_waiting_dataset_it_did_not_ask() -> Result {
    let sandbox = Sandbox::new()?;
    let routes = crate::support::Routes::start(vec![
        (PATH.to_owned(), file(IRIS, "\"v1\"")),
        ("/files/b.csv".to_owned(), file(b"b\n", "\"b1\"")),
    ])?;
    sandbox.allow(&routes.url);
    for (name, path) in [("iris", PATH), ("b", "/files/b.csv")] {
        let link = format!("{}{path}", routes.url);
        let added = listing_in(&sandbox, &sandbox.work(), &["add", &link, "--as", name])?;
        assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    }
    let (clone, _) = clone_without(&sandbox, "iris")?;
    let lock = fs::read(clone.join("data.lock"))?;
    let upgraded = listing_in(&sandbox, &clone, &["lock", "--upgrade"])?;
    let stderr = text(&upgraded.stderr)?;
    assert_eq!(upgraded.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains(
            "Ok data.lock is already up to date, but iris waits for its file list and was not asked"
        ),
        "{stderr}"
    );
    assert!(!stderr.contains("nothing to do"), "{stderr}");
    assert_eq!(fs::read(clone.join("data.lock"))?, lock);
    Ok(())
}

/// `push` of every dataset while big waits for its list pushes the rest and warns that big waits,
/// as sync places the rest; `push big` stops at its missing list.
#[test]
fn a_push_of_every_dataset_leaves_a_waiting_one_out() -> Result {
    let sandbox = Sandbox::new()?;
    let (clone, part) = clone_without_big(&sandbox)?;
    let folder = sandbox.folder("mirror")?;
    let mirror = folder.to_string_lossy();
    for args in [
        &["--json", "push", "--to", &*mirror, "--dry-run"][..],
        &["--json", "push", "--to", &*mirror, "--yes"],
    ] {
        let pushed = listing_in(&sandbox, &clone, args)?;
        let document = json(&pushed)?;
        assert_eq!(pushed.status.code(), Some(0), "{args:?}: {document}");
        assert!(
            crate::support::warned(&document)
                .iter()
                .any(|warning| warning.contains("so big waits for it;")),
            "{args:?}: {document}"
        );
    }
    let object = crate::support::object(&folder, b"c.csv");
    assert!(object.is_file(), "small's file is on the mirror");
    let named = listing_in(
        &sandbox,
        &clone,
        &["--json", "push", "big", "--to", &*mirror],
    )?;
    let document = json(&named)?;
    assert_eq!(named.status.code(), Some(50), "{document}");
    assert_eq!(
        document["errors"][0]["message"],
        format!("data.lock names {part}, the file list of big, which is not there")
    );
    Ok(())
}

/// `add <ref> --as <name>`, with or without `--no-sync`, while that dataset waits for its list
/// stops at that list before asking its source, here zenodo for zen, rather than resolving it and
/// meeting the check every data.lock write makes; without --as the link is resolved first, to
/// find which dataset it is, and stops there too.
#[test]
fn adding_as_a_waiting_dataset_asks_no_source() -> Result {
    let sandbox = Sandbox::new()?;
    let routes = crate::support::Routes::start(vec![
        (PATH.to_owned(), file(IRIS, "\"v1\"")),
        (
            "/zenodo.org/api/records/101".to_owned(),
            crate::audit::record(101, "cc-by-4.0")?,
        ),
        (
            "/zenodo.org/api/records/101/files/iris.csv/content".to_owned(),
            file(crate::mirrors::IRIS, "\"z1\""),
        ),
    ])?;
    sandbox.allow(&routes.url);
    let run_in = |folder: &std::path::Path, args: &[&str]| {
        sandbox
            .command_in(folder, args)
            .env("FETCHLOOM_TEST_INLINE", "0")
            .env("FETCHLOOM_TEST_HOSTS", &routes.url)
            .output()
    };
    let link = format!("{}{PATH}", routes.url);
    for (reference, name) in [(link.as_str(), "iris"), ("zenodo:101", "zen")] {
        let added = run_in(&sandbox.work(), &["add", reference, "--as", name])?;
        assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    }
    let (clone, iris) = clone_without(&sandbox, "iris")?;
    let zen = parts(&sandbox)?
        .into_iter()
        .find(|part| part.starts_with("data.lock.d/zen."))
        .ok_or("no list of zen")?;
    delete(&clone.join(&zen))?;
    let asked = routes.requests().len();
    for (args, name, part) in [
        (
            &["--json", "add", &*link, "--as", "iris", "--no-sync"][..],
            "iris",
            &iris,
        ),
        (&["--json", "add", &*link, "--as", "iris"], "iris", &iris),
        (
            &["--json", "add", "zenodo:101", "--as", "zen", "--no-sync"],
            "zen",
            &zen,
        ),
        (&["--json", "add", "zenodo:101", "--as", "zen"], "zen", &zen),
    ] {
        let added = run_in(&clone, args)?;
        let document = json(&added)?;
        assert_eq!(added.status.code(), Some(50), "{args:?}: {document}");
        assert_eq!(
            document["errors"][0]["message"],
            format!("data.lock names {part}, the file list of {name}, which is not there"),
            "{args:?}"
        );
        assert_eq!(
            routes.requests().len(),
            asked,
            "{args:?}: {:?}",
            routes.requests()
        );
    }
    // without --as the link is resolved first, to find which dataset it is
    let added = run_in(&clone, &["--json", "add", &link, "--no-sync"])?;
    let document = json(&added)?;
    assert_eq!(added.status.code(), Some(50), "{document}");
    assert_eq!(
        document["errors"][0]["message"],
        format!("data.lock names {iris}, the file list of iris, which is not there")
    );
    Ok(())
}

/// `lock --check`, which holds nothing, reading data.lock just before a writer replaces it and
/// sweeps the list it named, looks for that list again under the new data.lock rather than
/// calling iris waiting for a list that was there a moment ago.
#[cfg(debug_assertions)]
#[test]
fn a_reader_racing_a_writer_never_sees_a_false_wait() -> Result {
    use crate::support::{Running, wait_until};
    let sandbox = Sandbox::new()?;
    let routes = crate::support::Routes::start(vec![(PATH.to_owned(), file(IRIS, "\"v1\""))])?;
    sandbox.allow(&routes.url);
    let link = format!("{}{PATH}", routes.url);
    let added = listing_in(&sandbox, &sandbox.work(), &["add", &link])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let before = parts(&sandbox)?;
    routes.change(vec![(
        PATH.to_owned(),
        file(b"sepal_length\n9.9\n", "\"v2\""),
    )]);
    let release = sandbox.folder("hold")?.join("release");
    let mut command = sandbox.command(&["lock", "--check"]);
    command
        .env("FETCHLOOM_TEST_INLINE", "0")
        .env("FETCHLOOM_TEST_HOLD_LOCK_READ", &release);
    let reader = Running::start(&mut command)?;
    let mut held = release.as_os_str().to_owned();
    held.push(".held");
    wait_until("the check to hold once it read data.lock", || {
        Ok(std::path::Path::new(&held).exists())
    })?;
    let upgraded = listing_in(&sandbox, &sandbox.work(), &["lock", "--upgrade"])?;
    assert_eq!(
        upgraded.status.code(),
        Some(0),
        "{}",
        text(&upgraded.stderr)?
    );
    let after = parts(&sandbox)?;
    assert!(
        before.iter().all(|part| !after.contains(part)),
        "{before:?} {after:?}"
    );
    fs::write(&release, b"")?;
    let checked = reader.finish()?;
    let stderr = text(&checked.stderr)?;
    assert_eq!(checked.status.code(), Some(0), "{stderr}");
    assert!(stderr.contains("data.lock matches data.toml"), "{stderr}");
    Ok(())
}

/// the cache report, once only a clone where iris waits for its list could need iris's file,
/// counts that file as unneeded, as gc does, and says why, naming iris and the clone, so
/// "unneeded" does not read as "no project will ask for it".
#[test]
fn the_cache_report_names_a_waiting_dataset_it_cannot_count() -> Result {
    let sandbox = Sandbox::new()?;
    let routes = crate::support::Routes::start(vec![
        (PATH.to_owned(), file(IRIS, "\"v1\"")),
        ("/files/b.csv".to_owned(), file(b"b\n", "\"b1\"")),
    ])?;
    sandbox.allow(&routes.url);
    for (name, path) in [("iris", PATH), ("b", "/files/b.csv")] {
        let link = format!("{}{path}", routes.url);
        let added = listing_in(&sandbox, &sandbox.work(), &["add", &link, "--as", name])?;
        assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    }
    let (clone, _) = clone_without(&sandbox, "iris")?;
    let synced = listing_in(&sandbox, &clone, &["sync"])?;
    assert_eq!(synced.status.code(), Some(0), "{}", text(&synced.stderr)?);
    let removed = listing_in(&sandbox, &sandbox.work(), &["remove", "iris"])?;
    assert_eq!(removed.status.code(), Some(0), "{}", text(&removed.stderr)?);
    let report = listing_in(&sandbox, &clone, &["cache"])?;
    let stderr = text(&report.stderr)?;
    assert_eq!(report.status.code(), Some(0), "{stderr}");
    assert!(stderr.contains("Unneeded"), "{stderr}");
    assert!(
        stderr.contains("waits for its file list, so the cache counts none of its files as needed and gc may free them, which a sync there downloads again once the list is back"),
        "{stderr}"
    );
    let report = listing_in(&sandbox, &clone, &["--json", "cache"])?;
    let document = json(&report)?;
    let result = &document["result"];
    let waiting = &result["waiting"];
    assert_eq!(waiting.as_array().map(Vec::len), Some(1), "{document}");
    assert_eq!(waiting[0]["dataset"], "iris", "{document}");
    let projects = result["projects"].as_array().ok_or("no projects")?;
    assert!(projects.contains(&waiting[0]["project"]), "{document}");
    Ok(())
}

/// a server that sends iris.csv at [`PATH`] as often as it is asked, added to `sandbox`'s project.
fn served(sandbox: &Sandbox) -> Result<Routes> {
    let server = Routes::start(vec![(PATH.to_owned(), file(IRIS, "\"v1\""))])?;
    sandbox.allow(&server.url);
    let link = format!("{}{PATH}", server.url);
    let output = sandbox.run(&["add", &link])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    Ok(server)
}

/// a clone of `sandbox`'s project in `name` whose data.toml sets `data_dir`, kept as written.
fn clone_with_data_dir(
    sandbox: &Sandbox,
    name: &str,
    data_dir: &str,
) -> Result<std::path::PathBuf> {
    let folder = clone(sandbox, name)?;
    let toml = fs::read_to_string(folder.join("data.toml"))?;
    fs::write(
        folder.join("data.toml"),
        format!("[project]\ndata_dir = \"{data_dir}\"\n\n{toml}"),
    )?;
    Ok(folder)
}

/// runs `args` in `folder` with the cache at `cache`, refused as an overlap of the data folder
/// and the cache before anything is placed: the json error, and no file of iris in `placed`.
fn refused_for_the_cache(
    sandbox: &Sandbox,
    folder: &std::path::Path,
    cache: &std::path::Path,
    args: &[&str],
    placed: &std::path::Path,
) -> Result<serde_json::Value> {
    let output = sandbox
        .command_in(folder, &[&["--json"][..], args].concat())
        .env("FETCHLOOM_CACHE", cache)
        .output()?;
    let document = json(&output)?;
    assert_eq!(output.status.code(), Some(50), "{args:?}: {document}");
    assert_eq!(
        document["errors"][0]["kind"], "project.invalid",
        "{document}"
    );
    assert!(
        document["errors"][0]["message"]
            .as_str()
            .is_some_and(|message| message.contains("cache folder")),
        "{document}"
    );
    assert!(
        !placed.join("iris").exists(),
        "{args:?} placed {}",
        placed.display()
    );
    Ok(document)
}

/// a clone's data.toml whose `data_dir` lies in the cache kept in the project, as the ci guide
/// keeps it, is refused by sync, status and add before any of them writes: a dataset's files there would
/// pass for the cache's own records, as an unpacked archive's. the names are compared as a disk
/// that ignores case compares them.
#[test]
fn a_data_folder_inside_the_cache_is_refused_before_anything_is_written() -> Result {
    let sandbox = Sandbox::new()?;
    let server = served(&sandbox)?;
    for (name, data_dir) in [
        ("unpacked", ".fetchloom-cache/unpacked"),
        ("itself", ".fetchloom-cache"),
        ("folded", ".FETCHLOOM-CACHE/unpacked"),
    ] {
        let folder = clone_with_data_dir(&sandbox, name, data_dir)?;
        let cache = folder.join(".fetchloom-cache");
        let toml = fs::read_to_string(folder.join("data.toml"))?;
        let placed = folder.join(data_dir);
        let link = format!("{}{PATH}", server.url);
        for args in [&["sync"][..], &["status"], &["add", &link, "--as", "other"]] {
            refused_for_the_cache(&sandbox, &folder, &cache, args, &placed)?;
        }
        assert_eq!(
            fs::read_to_string(folder.join("data.toml"))?,
            toml,
            "{name}"
        );
    }
    Ok(())
}

/// a cache kept in the data folder is refused too, so no dataset's folder can land in it or take
/// its place, as a dataset whose path names the cache's folder would.
#[test]
fn a_cache_inside_the_data_folder_is_refused() -> Result {
    let sandbox = Sandbox::new()?;
    let _server = served(&sandbox)?;
    let folder = clone(&sandbox, "held")?;
    let data = folder.join("data");
    let document = refused_for_the_cache(&sandbox, &folder, &data.join("cache"), &["sync"], &data)?;
    let help = document["errors"][0]["help"].as_str().unwrap_or_default();
    assert!(help.contains("FETCHLOOM_CACHE"), "{help}");
    let toml = fs::read_to_string(folder.join("data.toml"))?;
    fs::write(
        folder.join("data.toml"),
        toml.replace(
            "[datasets.iris]\n",
            "[datasets.iris]\npath = \"cache/unpacked\"\n",
        ),
    )?;
    refused_for_the_cache(&sandbox, &folder, &data.join("cache"), &["sync"], &data)?;
    Ok(())
}

/// the cache named through a link in a folder above it is the same cache: a data folder inside
/// the folder the link leads to is refused as one named without the link.
#[cfg(unix)]
#[test]
fn a_cache_named_through_a_linked_folder_is_the_same_cache() -> Result {
    let sandbox = Sandbox::new()?;
    let _server = served(&sandbox)?;
    let folder = clone_with_data_dir(&sandbox, "linked", ".fetchloom-cache/unpacked")?;
    fs::create_dir(folder.join(".fetchloom-cache"))?;
    let via = sandbox.folder("elsewhere")?.join("via");
    std::os::unix::fs::symlink(&folder, &via)?;
    let placed = folder.join(".fetchloom-cache").join("unpacked");
    refused_for_the_cache(
        &sandbox,
        &folder,
        &via.join(".fetchloom-cache"),
        &["sync"],
        &placed,
    )?;
    Ok(())
}

/// a change a test makes to the project in a folder.
pub(crate) type Change = fn(&std::path::Path) -> Result;

/// `file` in the project at `work` rewritten by `edit`, and the state's record of the last
/// complete sync made to match it, as a newer fetchloom that synced the project leaves them.
fn rewritten_as_synced(
    work: &std::path::Path,
    file: &str,
    edit: impl Fn(&str) -> String,
) -> Result {
    let path = work.join(file);
    let before = fs::read_to_string(&path)?;
    let after = edit(&before);
    assert_ne!(after, before, "{file}");
    fs::write(&path, &after)?;
    let state = work.join(".fetchloom").join("state");
    let recorded = fs::read_to_string(&state)?;
    let (was, is) = (sha256_hex(before.as_bytes()), sha256_hex(after.as_bytes()));
    assert_eq!(recorded.matches(&was).count(), 1, "{recorded}");
    Ok(fs::write(&state, recorded.replace(&was, &is))?)
}

/// a project a newer fetchloom left settled, its data.lock in a newer format or its data.toml
/// asking for a newer fetchloom, is refused though the settled shortcut is tried before data.lock
/// is parsed: files listed in data.lock itself or in data.lock.d.
#[test]
fn a_newer_fetchloom_s_settled_project_is_refused() -> Result {
    let running = env!("CARGO_PKG_VERSION");
    let newer_lock = "error: data.lock is in format 2, which a newer fetchloom wrote, and this one reads format 1\n";
    let newer_toml =
        format!("error: this project needs fetchloom >=999.0, and this one is {running}\n");
    let cases = [
        ("data.lock", "", newer_lock.to_owned()),
        ("data.lock", "1", newer_lock.to_owned()),
        ("data.toml", "", newer_toml),
    ];
    for (file, inline, refusal) in cases {
        let sandbox = Sandbox::new()?;
        let folder = sandbox.folder("flowers")?;
        fs::write(folder.join("sepals.csv"), b"length,width\n5.1,3.5\n")?;
        fs::write(folder.join("petals.csv"), b"length\n1.4\n")?;
        let mut add = sandbox.command(&["add", "../flowers"]);
        if !inline.is_empty() {
            add.env("FETCHLOOM_TEST_INLINE", inline);
        }
        let added = add.output()?;
        assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
        let settled = sandbox.run(&["sync"])?;
        assert_eq!(settled.status.code(), Some(0), "{}", text(&settled.stderr)?);
        let work = sandbox.work();
        assert_eq!(work.join("data.lock.d").exists(), !inline.is_empty());
        rewritten_as_synced(&work, file, |text| match file {
            "data.lock" => text.replacen("version = 1\n", "version = 2\n", 1),
            _ => format!("required_version = \">=999.0\"\n{text}"),
        })?;
        let output = sandbox.run(&["sync"])?;
        let told = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(50), "{file} {inline}: {told}");
        assert!(told.starts_with(&refusal), "{file} {inline}: {told}");
    }
    Ok(())
}
