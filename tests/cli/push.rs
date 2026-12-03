//! `fetchloom push`: pinned files copied from this machine's cache into a folder mirror, laid out
//! as mirrors are read.

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::caps::shown;
use crate::mirrors::{IRIS, MEMBERS, cold, holds_the_project, project};
use crate::support::{Result, Routes, Sandbox, edit, file, json, ok, reply, sha256_hex, text};

/// the names of the files below `folder` of the mirror at `root`, each checked to hash to its
/// name, as a reader checks it.
fn named(root: &Path, folder: &str) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for fan in fs::read_dir(root.join(folder))? {
        let fan = fan?;
        for file in fs::read_dir(fan.path())? {
            let file = file?;
            let name = format!(
                "{}{}",
                fan.file_name().to_string_lossy(),
                file.file_name().to_string_lossy()
            );
            assert_eq!(sha256_hex(&fs::read(file.path())?), name, "{name}");
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// the SHA-256 of every file the project in [`project`] places, which a push copies.
fn pinned() -> Vec<String> {
    let mut hashes: Vec<String> = std::iter::once(IRIS)
        .chain(MEMBERS.iter().map(|(_, bytes)| *bytes))
        .map(sha256_hex)
        .collect();
    hashes.sort();
    hashes
}

fn bytes() -> usize {
    IRIS.len() + MEMBERS.iter().map(|(_, bytes)| bytes.len()).sum::<usize>()
}

/// sets each given dataset's `access` in the work folder's data.lock, as its source would say.
fn access(sandbox: &Sandbox, given: &[(&str, &str)]) -> Result {
    let path = sandbox.work().join("data.lock");
    let mut lock = fs::read_to_string(&path)?;
    for (dataset, access) in given {
        let name = format!("name = \"{dataset}\"\n");
        assert!(lock.contains(&name), "{lock}");
        lock = lock.replace(&name, &format!("{name}access = \"{access}\"\n"));
    }
    fs::write(path, lock)?;
    Ok(())
}

/// a relative folder is taken from the settings file's folder, as mirrors are.
#[test]
fn push_to_is_shown_with_where_it_came_from() -> Result {
    let sandbox = Sandbox::new()?;
    let settings = sandbox.work().join("settings.toml");
    fs::write(&settings, "push_to = \"lab, shared\"\n")?;
    let document = json(
        &sandbox
            .command(&["--json", "settings"])
            .env("FETCHLOOM_SETTINGS", &settings)
            .output()?,
    )?;
    let push_to = shown(&document, "push_to");
    assert_eq!(
        push_to["value"],
        sandbox.work().join("lab, shared").display().to_string()
    );
    assert_eq!(push_to["origins"], serde_json::json!(["file"]));
    assert_eq!(push_to["variable"], "FETCHLOOM_PUSH_TO");
    let document = json(&sandbox.run(&["--json", "settings"])?)?;
    assert_eq!(shown(&document, "push_to")["value"], Value::Null);
    assert_eq!(
        shown(&document, "push_to")["origins"],
        serde_json::json!(["default"])
    );
    Ok(())
}

/// the closing `next:` line gives teammates the command that names the mirror in their settings.
#[cfg(target_os = "linux")]
#[test]
fn a_push_says_how_teammates_name_the_mirror() -> Result {
    let sandbox = Sandbox::new()?;
    project(&sandbox)?;
    let root = sandbox.folder("lab")?.join("mirror");
    let push = sandbox.command(&["--yes", "push", "--to", &root.to_string_lossy()]);
    let Some(screen) = sandbox.on_a_terminal_running(&push)? else {
        return Ok(());
    };
    assert!(
        screen.contains(&format!(
            "next: teammates run `fetchloom settings set mirrors {}`, plus any mirrors they already use\n",
            root.display()
        )),
        "{screen}"
    );
    Ok(())
}

/// files and the archive's list of them go under their SHA-256, never the archive, with no
/// request; the next push looks once at each and replaces a copy someone damaged.
#[test]
fn a_push_writes_each_file_once_and_skips_it_next_time() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let asked = source.requests().len();
    let root = sandbox.folder("lab")?.join("mirror");
    let output = sandbox
        .command(&["--yes", "push", "--to"])
        .arg(&root)
        .output()?;
    ok(&output)?;
    let stderr = text(&output.stderr)?;
    sandbox.filters().bind(|| insta::assert_snapshot!(stderr));
    assert_eq!(
        fs::read_to_string(root.join("fetchloom-mirror"))?,
        "fetchloom mirror 1\n"
    );
    assert_eq!(named(&root, "objects")?, pinned());
    assert_eq!(named(&root, "trees")?.len(), 1);
    assert_eq!(fs::read_dir(root.join("tmp"))?.count(), 0);
    assert_eq!(source.requests().len(), asked, "no server is asked");
    let hex = sha256_hex(IRIS);
    edit(
        &root.join("objects").join(&hex[..2]).join(&hex[2..]),
        b"damaged",
    )?;
    let again = sandbox
        .command(&["--json", "--yes", "push", "--to"])
        .arg(&root)
        .output()?;
    ok(&again)?;
    let document = json(&again)?;
    let result = &document["result"];
    assert_eq!(result["target"], root.display().to_string());
    assert_eq!(result["started"], false);
    assert_eq!(result["datasets"], serde_json::json!(["dataset", "iris"]));
    assert_eq!(result["objects"], 6);
    assert_eq!(result["bytes"], bytes());
    assert_eq!(result["copied"], 1);
    assert_eq!(result["copied_bytes"], IRIS.len());
    assert_eq!(result["replaced"], 1);
    assert_eq!(result["present"], 5);
    assert_eq!(result["present_bytes"], bytes() - IRIS.len());
    assert_eq!(result["trees"], 0);
    assert_eq!(document["work"]["requests"], 0);
    assert_eq!(named(&root, "objects")?, pinned());
    Ok(())
}

/// the mark comes once every file has its name, so a ctrl-c during a slow disk's flush lets the
/// push finish. held there, the push still has the flush to do, which a moved mirror fails.
#[cfg(unix)]
#[test]
fn a_push_marks_its_work_as_finishing_before_its_flush() -> Result {
    let sandbox = Sandbox::new()?;
    let _source = project(&sandbox)?;
    let root = sandbox.folder("lab")?.join("mirror");
    let mut push = sandbox.command(&["--yes", "push", "--to"]);
    push.arg(&root);
    let (running, release) = crate::support::held_at_its_mark(&sandbox, &mut push)?;
    fs::rename(&root, root.with_file_name("moved"))?;
    fs::write(&release, b"")?;
    let output = running.finish()?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(50), "{stderr}");
    assert!(
        stderr.contains("but could not make sure the files stay after a power cut"),
        "{stderr}"
    );
    Ok(())
}

/// no clone places such a member, and a push needing it would fail once gc freed its bytes.
#[test]
fn a_member_left_out_of_a_dataset_is_not_pushed() -> Result {
    let sandbox = Sandbox::new()?;
    project(&sandbox)?;
    ok(&sandbox.run(&["exclude", "data/dataset/data/train.csv"])?)?;
    ok(&sandbox.run(&["cache", "gc", "--now"])?)?;
    let root = sandbox.folder("lab")?.join("mirror");
    let output = sandbox
        .command(&["--yes", "push", "--to"])
        .arg(&root)
        .output()?;
    ok(&output)?;
    let excluded = sha256_hex(b"x,y\n1,2\n3,4\n");
    let mut kept = pinned();
    kept.retain(|hash| *hash != excluded);
    assert_eq!(named(&root, "objects")?, kept);
    Ok(())
}

/// the list of the archive's files goes with them, never its parts, and a clone with an empty
/// cache places it from the mirror.
#[test]
fn a_split_archive_is_pushed_as_its_files() -> Result {
    let sandbox = Sandbox::new()?;
    let zip = fs::read(crate::support::workspace().join("tests/fixtures/archives/python.zip"))?;
    let scans = sandbox.folder("scans")?;
    let (first, second) = zip.split_at(zip.len() / 2);
    fs::write(scans.join("dataset.zip.001"), first)?;
    fs::write(scans.join("dataset.zip.002"), second)?;
    ok(&sandbox.run(&["add", "../scans", "--as", "dataset"])?)?;
    let root = sandbox.folder("lab")?.join("mirror");
    ok(&sandbox
        .command(&["--yes", "push", "--to"])
        .arg(&root)
        .output()?)?;
    let mut members: Vec<String> = MEMBERS.iter().map(|(_, bytes)| sha256_hex(bytes)).collect();
    members.sort();
    assert_eq!(named(&root, "objects")?, members);
    assert_eq!(named(&root, "trees")?.len(), 1);
    let (folder, cache) = cold(&sandbox, "cold")?;
    ok(&sandbox
        .command_in(&folder, &["sync", "--mirror"])
        .arg(&root)
        .env("FETCHLOOM_CACHE", &cache)
        .env("FETCHLOOM_MIRRORS_ONLY", "1")
        .output()?)?;
    for (path, bytes) in MEMBERS {
        assert_eq!(
            fs::read(folder.join("data/dataset").join(path))?,
            bytes,
            "{path}"
        );
    }
    Ok(())
}

/// an archive whose list of files is longer than a mirror's reader takes, past 600,000 files,
/// goes as itself, and push says so: a clone with an empty cache and the source gone places its
/// files from the mirror alone. a debug build's lower limit stands in for that many files.
#[cfg(debug_assertions)]
#[test]
fn an_archive_whose_list_no_reader_takes_is_pushed_whole() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let root = sandbox.folder("lab")?.join("mirror");
    let output = sandbox
        .command(&["--yes", "push", "--to"])
        .arg(&root)
        .env("FETCHLOOM_TEST_LARGEST_TREE", "10")
        .output()?;
    ok(&output)?;
    let stderr = text(&output.stderr)?;
    assert!(
        stderr.contains("dataset/dataset.zip went whole, since the list of files it holds is longer than a mirror's reader takes"),
        "{stderr}"
    );
    let zip = fs::read(crate::support::workspace().join("tests/fixtures/archives/python.zip"))?;
    assert!(named(&root, "objects")?.contains(&sha256_hex(&zip)));
    drop(source);
    let (folder, cache) = cold(&sandbox, "cold")?;
    ok(&sandbox
        .command_in(&folder, &["sync", "--mirror"])
        .arg(&root)
        .env("FETCHLOOM_CACHE", &cache)
        .env("FETCHLOOM_MIRRORS_ONLY", "1")
        .env("FETCHLOOM_TEST_LARGEST_TREE", "10")
        .output()?)?;
    holds_the_project(&folder)
}

/// a mirror's folder a group shares, setgid and its group may write as a lab makes it, gets from a
/// push under the usual `umask 022` folders every member may push into and files each may read,
/// as a cache a group shares does, and nothing every user may write. a folder there the group
/// cannot write, as another tool or an older push left, stops a member's push naming it, its
/// owner and the `chmod` that owner runs. a debug build told it runs as another user stands for
/// that member, and a folder its owner may not write either for one they may not.
#[cfg(all(unix, debug_assertions))]
#[test]
fn a_push_into_a_folder_a_group_shares_lets_the_group_push_there() -> Result {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    if rustix::process::geteuid().is_root() {
        return crate::support::skipped("unprivileged", "root ignores file permissions");
    }
    let sandbox = Sandbox::new()?;
    let _source = project(&sandbox)?;
    let root = sandbox.folder("lab")?.join("mirror");
    fs::create_dir(&root)?;
    fs::set_permissions(&root, fs::Permissions::from_mode(0o2770))?;
    if fs::metadata(&root)?.mode() & 0o7777 != 0o2770 {
        return crate::support::skipped("permissions", "this disk keeps no setgid folder");
    }
    let push = |euid: Option<&str>| {
        let mut command = sandbox.command(&["--json", "--yes", "push", "--to"]);
        command.arg(&root);
        if let Some(euid) = euid {
            command.env("FETCHLOOM_TEST_EUID", euid);
        }
        command.with_umask("022").output()
    };
    ok(&push(None)?)?;
    let mut wrong = Vec::new();
    let mut folders = vec![root.clone()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder)? {
            let path = entry?.path();
            let found = fs::symlink_metadata(&path)?;
            let shown = format!("{:o} {}", found.mode() & 0o7777, path.display());
            if found.mode() & 0o002 != 0 {
                wrong.push(format!("every user may write {shown}"));
            }
            if found.is_dir() {
                if found.mode() & 0o070 != 0o070 {
                    wrong.push(format!("the group cannot push into {shown}"));
                }
                folders.push(path);
            } else if found.mode() & 0o040 == 0 {
                wrong.push(format!("the group cannot read {shown}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    let tmp = root.join("tmp");
    let gone = fs::read_dir(root.join("objects"))?
        .next()
        .ok_or("no folder in objects")??
        .path();
    for entry in fs::read_dir(&gone)? {
        fs::remove_file(entry?.path())?;
    }
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o2550))?;
    let member = push(Some("3999999999"));
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o2770))?;
    let member = member?;
    let document = json(&member)?;
    assert_eq!(member.status.code(), Some(50), "{document}");
    let error = &document["errors"][0];
    let shown = tmp.display().to_string();
    assert!(
        error["message"]
            .as_str()
            .is_some_and(|message| message.contains(&format!(
                "permission was denied in {shown}, which belongs to "
            ))),
        "{error}"
    );
    assert_eq!(
        error["help"],
        format!(
            "a group shares the mirror, but only the folder's owner may write to it: they give the group its write with `chmod g+rwx {shown}`"
        ),
        "{error}"
    );
    Ok(())
}

/// a push into a folder of its own project, which git would take, says so, and names no folder
/// of this machine's for teammates to read; a push to a folder outside the project still does,
/// until that folder is a repository's own top.
#[test]
fn a_push_into_its_own_project_is_warned_of_and_tells_teammates_nothing() -> Result {
    let sandbox = Sandbox::new()?;
    if crate::merge::ok(&sandbox, &["init", "-q"])?.is_none() {
        return crate::support::skipped("git", "git is not installed");
    }
    let _source = project(&sandbox)?;
    let inside = sandbox.run(&["--yes", "push", "--to", "mirror"])?;
    let stderr = text(&inside.stderr)?;
    assert_eq!(inside.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains("warning: the mirror folder ")
            && stderr.contains(" is in the git repository at "),
        "{stderr}"
    );
    // the closing line shows only at a terminal
    #[cfg(target_os = "linux")]
    {
        let outside = sandbox.folder("lab")?.join("mirror");
        for (to, told) in [
            (Path::new("mirror"), false),
            (outside.as_path(), true),
            (outside.as_path(), false),
        ] {
            if !told && to == outside {
                crate::merge::git(&sandbox, &outside, &["init", "-q"])?;
            }
            let push = sandbox.command(&["--yes", "push", "--to", &to.to_string_lossy()]);
            let Some(screen) = sandbox.on_a_terminal_running(&push)? else {
                return Ok(());
            };
            assert_eq!(screen.contains("teammates run"), told, "{to:?}: {screen}");
            assert_eq!(screen.contains("git repository"), !told, "{to:?}: {screen}");
        }
    }
    Ok(())
}

/// the dry run also lists what the push would ask about.
#[test]
fn a_dry_run_counts_what_it_would_write_and_writes_nothing() -> Result {
    let sandbox = Sandbox::new()?;
    project(&sandbox)?;
    let root = sandbox.work().join("mirror");
    let output = sandbox
        .command(&["--json", "push", "--dry-run", "--to"])
        .arg(&root)
        .output()?;
    ok(&output)?;
    let result = &json(&output)?["result"];
    assert_eq!(result["dry_run"], true);
    assert_eq!(result["started"], true);
    assert_eq!(result["planned"], 6);
    assert_eq!(result["copied"], 6);
    assert_eq!(result["copied_bytes"], bytes());
    assert_eq!(result["present"], 0);
    assert_eq!(result["trees"], 1);
    let mut copy: Vec<String> = result["changes"]["copy"]
        .as_array()
        .ok_or("no changes.copy")?
        .iter()
        .map(|file| file["sha256"].as_str().unwrap_or_default().to_owned())
        .collect();
    copy.sort();
    assert_eq!(copy, pinned());
    assert_eq!(
        result["asks"],
        serde_json::json!([
            {"dataset": "dataset", "access": "unknown"},
            {"dataset": "iris", "access": "unknown"}
        ])
    );
    assert!(!root.exists());
    Ok(())
}

/// a folder holding files but no marker may be anything, such as where a network disk mounts.
#[test]
fn a_folder_that_is_not_a_mirror_is_refused() -> Result {
    let sandbox = Sandbox::new()?;
    project(&sandbox)?;
    let thesis = sandbox.folder("thesis")?;
    fs::write(thesis.join("draft.tex"), "chapter one")?;
    let output = sandbox
        .command(&["--json", "--yes", "push", "--to"])
        .arg(&thesis)
        .output()?;
    assert_eq!(output.status.code(), Some(50), "{}", text(&output.stderr)?);
    let error = &json(&output)?["errors"][0];
    assert_eq!(error["kind"], "local.not_empty");
    let names: Vec<_> = fs::read_dir(&thesis)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<std::io::Result<_>>()?;
    assert_eq!(names, ["draft.tex"]);
    Ok(())
}

/// a `--to` with `..` in it is named by the folder it leads to, in the lines and in `--json`.
#[test]
fn a_target_is_named_without_dots() -> Result {
    let sandbox = Sandbox::new()?;
    project(&sandbox)?;
    let root = sandbox.folder("lab")?.join("mirror");
    let output = sandbox.run(&["--json", "push", "--to", "../lab/./mirror", "--dry-run"])?;
    ok(&output)?;
    assert_eq!(
        json(&output)?["result"]["target"],
        root.display().to_string()
    );
    let output = sandbox.run(&["push", "--to", "../lab/../lab/mirror", "--dry-run"])?;
    ok(&output)?;
    let stderr = text(&output.stderr)?;
    assert!(
        stderr.contains(&format!("Would start a mirror in {}\n", root.display())),
        "{stderr}"
    );
    assert!(!stderr.contains(".."), "{stderr}");
    Ok(())
}

/// a clone that never synced fills the mirror from the sources and places nothing.
#[test]
fn push_downloads_what_the_cache_lacks() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let asked = source.requests().len();
    let (folder, cache) = cold(&sandbox, "cold")?;
    let root = sandbox.work().join("mirror");
    let output = sandbox
        .command_in(&folder, &["--json", "--yes", "push", "--to"])
        .arg(&root)
        .env("FETCHLOOM_CACHE", &cache)
        .output()?;
    let document = json(&output)?;
    assert_eq!(output.status.code(), Some(0), "{document}");
    assert_eq!(document["work"]["requests"], 2, "iris and the zip");
    assert_eq!(source.requests().len(), asked + 2);
    assert_eq!(named(&root, "objects")?, pinned());
    assert!(!folder.join("data").exists(), "push places nothing");
    Ok(())
}

/// once pushed, data behind an account or terms, or of unknown access, reaches anyone who can
/// read the mirror; a script gets `unconfirmed` with no fix, since only a person may agree.
#[test]
fn gated_data_asks_first() -> Result {
    let sandbox = Sandbox::new()?;
    project(&sandbox)?;
    access(&sandbox, &[("iris", "terms"), ("dataset", "public")])?;
    let root = sandbox.work().join("mirror");
    let output = sandbox
        .command(&["--json", "push", "--to"])
        .arg(&root)
        .output()?;
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr)?);
    let document = json(&output)?;
    let error = &document["errors"][0];
    assert_eq!(error["kind"], "unconfirmed");
    assert_eq!(document["result"]["copied"], 0);
    assert_eq!(document["result"]["copied_bytes"], 0);
    assert_eq!(document["result"]["planned"], 6);
    assert_eq!(document["result"]["planned_bytes"], bytes());
    assert_eq!(
        document["result"]["asks"],
        serde_json::json!([{"dataset": "iris", "access": "terms"}])
    );
    assert!(
        error["message"]
            .as_str()
            .unwrap_or_default()
            .contains("iris"),
        "{error}"
    );
    assert_eq!(error["fix"], Value::Null);
    assert!(!root.exists());
    // public data alone asks nothing
    let public = sandbox
        .command(&["--json", "push", "dataset", "--to"])
        .arg(&root)
        .output()?;
    ok(&public)?;
    let result = &json(&public)?["result"];
    assert_eq!(result["datasets"], serde_json::json!(["dataset"]));
    assert_eq!(result["objects"], 5);
    let yes = sandbox
        .command(&["--json", "--yes", "push", "--to"])
        .arg(&root)
        .output()?;
    ok(&yes)?;
    assert_eq!(json(&yes)?["result"]["copied"], 1);
    Ok(())
}

/// the push is stopped while it downloads what the cache lacks, before writing anything.
#[cfg(unix)]
#[test]
fn a_stopped_push_says_it_copied_nothing_of_its_plan() -> Result {
    use crate::support::{Part, Server, file, reply};
    let sandbox = Sandbox::new()?;
    let body = vec![b'x'; 1 << 20];
    let (release, wait) = std::sync::mpsc::channel();
    let mut held = reply(
        "200 OK",
        &[
            ("Content-Length", &body.len().to_string()),
            ("ETag", "\"v1\""),
        ],
        &body[..1 << 16],
    );
    held.push(Part::Wait(wait));
    let server = Server::start("/files/big.bin", vec![file(&body, "\"v1\""), held])?;
    sandbox.allow(&server.url);
    ok(&sandbox.run(&["add", &server.url])?)?;
    let (folder, cache) = cold(&sandbox, "cold")?;
    let root = sandbox.work().join("mirror");
    let child = sandbox
        .command_in(&folder, &["--json", "--yes", "push", "--to"])
        .arg(&root)
        .env("FETCHLOOM_CACHE", &cache)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    server.wait_for_requests(2)?;
    let sent = std::process::Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()?;
    assert!(sent.success());
    let output = child.wait_with_output()?;
    drop(release);
    assert_eq!(output.status.code(), Some(130), "{}", text(&output.stderr)?);
    let result = &json(&output)?["result"];
    assert_eq!(result["copied"], 0, "{result}");
    assert_eq!(result["planned"], 1);
    assert_eq!(result["planned_bytes"], body.len());
    assert!(!root.exists());
    Ok(())
}

/// the question at a terminal names the data and who can read the mirror: a no pushes nothing,
/// and a yes or --yes pushes.
#[cfg(target_os = "linux")]
#[test]
fn a_push_that_asks_goes_only_on_a_yes() -> Result {
    let sandbox = Sandbox::new()?;
    project(&sandbox)?;
    access(&sandbox, &[("iris", "terms"), ("dataset", "public")])?;
    let root = sandbox.work().join("mirror");
    let mut command = sandbox.command(&["push", "--to"]);
    command.arg(&root);
    let Some((code, screen)) =
        crate::support::typed(&sandbox.work(), &command, "", "push it anyway?", "n\r")?
    else {
        return Ok(());
    };
    assert_eq!(code, Some(1), "{screen}");
    assert!(screen.contains("iris needs accepted terms"), "{screen}");
    assert!(screen.contains("Cancelled"), "{screen}");
    assert!(!root.exists());
    let Some((code, screen)) =
        crate::support::typed(&sandbox.work(), &command, "", "push it anyway?", "y\r")?
    else {
        return Ok(());
    };
    assert_eq!(code, Some(0), "{screen}");
    assert!(root.exists(), "{screen}");
    let again = sandbox.work().join("again");
    let mut told = sandbox.command(&["push", "--yes", "--to"]);
    told.arg(&again);
    let Some((code, screen)) = crate::support::typed(&sandbox.work(), &told, "", "", "")? else {
        return Ok(());
    };
    assert_eq!(code, Some(0), "{screen}");
    assert!(!screen.contains("push it anyway?"), "{screen}");
    assert!(again.exists(), "{screen}");
    Ok(())
}

#[test]
fn two_pushes_at_once_leave_one_good_copy() -> Result {
    let sandbox = Sandbox::new()?;
    project(&sandbox)?;
    let root = sandbox.work().join("mirror");
    let push = || {
        sandbox
            .command(&["--yes", "push", "--to"])
            .arg(&root)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
    };
    let (first, second) = (push()?, push()?);
    for child in [first, second] {
        ok(&child.wait_with_output()?)?;
    }
    assert_eq!(named(&root, "objects")?, pinned());
    assert_eq!(named(&root, "trees")?.len(), 1);
    assert_eq!(fs::read_dir(root.join("tmp"))?.count(), 0);
    Ok(())
}

/// a server or a bucket gets a folder mirror through a copying tool, which the help names.
#[test]
fn a_push_needs_a_folder_and_never_a_web_address() -> Result {
    let sandbox = Sandbox::new()?;
    project(&sandbox)?;
    let output = sandbox.run(&["--json", "--yes", "push"])?;
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr)?);
    let error = &json(&output)?["errors"][0];
    assert_eq!(error["kind"], "usage");
    let help = error["help"].as_str().unwrap_or_default();
    assert!(help.contains("--to") && help.contains("push_to"), "{help}");
    let output = sandbox.run(&[
        "--json",
        "--yes",
        "push",
        "--to",
        "https://data.lab.example/fetchloom",
    ])?;
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr)?);
    let error = &json(&output)?["errors"][0];
    assert_eq!(error["kind"], "usage");
    assert_eq!(
        error["message"],
        "--to https://data.lab.example/fetchloom is a web address, and push writes to folders and S3 buckets"
    );
    // another scheme gets the targets push writes, never a web address it would refuse next
    let output = sandbox.run(&["--json", "--yes", "push", "--to", "gs://lab-data/fetchloom"])?;
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr)?);
    let error = &json(&output)?["errors"][0];
    assert_eq!(
        error["help"], "give --to a folder, or a bucket such as s3://lab-data/fetchloom",
        "{error}"
    );
    // a web address holding a login is a web address all the same, its login never shown
    let output = sandbox.run(&[
        "--json",
        "--yes",
        "push",
        "--to",
        "https://ada:hunter2@data.lab.example/fetchloom",
    ])?;
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr)?);
    let error = &json(&output)?["errors"][0];
    let message = error["message"].as_str().unwrap_or_default();
    assert!(
        message.ends_with(" is a web address, and push writes to folders and S3 buckets")
            && !message.contains("hunter2"),
        "{error}"
    );
    Ok(())
}

/// push sends what data.lock pins, so it stops before writing anything.
#[test]
fn a_dataset_not_pinned_yet_is_refused() -> Result {
    let sandbox = Sandbox::new()?;
    project(&sandbox)?;
    let manifest = sandbox.work().join("data.toml");
    let text_now = fs::read_to_string(&manifest)?;
    fs::write(
        &manifest,
        format!("{text_now}\n[datasets.extra]\nref = \"https://example.org/extra.csv\"\n"),
    )?;
    let root = sandbox.work().join("mirror");
    let output = sandbox
        .command(&["--json", "--yes", "push", "--to"])
        .arg(&root)
        .output()?;
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr)?);
    assert_eq!(json(&output)?["errors"][0]["kind"], "lock.outdated");
    assert!(!root.exists());
    Ok(())
}

/// a push of every dataset leaves out one only its source's MD5 pins, as `add --no-sync` leaves
/// it, and pushes the rest, as it leaves out one waiting for its list: a warning names it, why,
/// and the sync that makes it pushable. with nothing else to push, the push says no dataset can be
/// pushed yet. `push late` still stops at it.
#[test]
fn a_push_of_every_dataset_leaves_out_one_its_source_alone_pins() -> Result {
    let sandbox = Sandbox::new()?;
    let routes = Routes::start(vec![
        (
            "/zenodo.org/api/records/101".to_owned(),
            crate::audit::record(101, "cc-by-4.0")?,
        ),
        (
            "/zenodo.org/api/records/101/files/iris.csv/content".to_owned(),
            file(IRIS, "\"i\""),
        ),
        (
            "/zenodo.org/api/records/303".to_owned(),
            crate::audit::record(303, "cc-by-4.0")?,
        ),
    ])?;
    let run = |args: &[&str]| {
        sandbox
            .command(args)
            .env("FETCHLOOM_TEST_HOSTS", &routes.url)
            .output()
    };
    let root = sandbox.folder("mirror")?;
    let mirror = root.to_string_lossy().into_owned();
    ok(&run(&["add", "zenodo:303", "--as", "late", "--no-sync"])?)?;
    let alone = run(&["push", "--to", &mirror, "--yes"])?;
    let stderr = text(&alone.stderr)?;
    assert_eq!(alone.status.code(), Some(0), "{stderr}");
    assert!(
        stderr
            .contains("Ok no dataset in data.toml can be pushed yet, so there is nothing to push"),
        "{stderr}"
    );
    ok(&run(&["add", "zenodo:101", "--as", "iris"])?)?;
    for args in [
        &["--json", "push", "--to", &*mirror, "--dry-run"][..],
        &["--json", "push", "--to", &*mirror, "--yes"],
    ] {
        let pushed = run(args)?;
        let document = json(&pushed)?;
        assert_eq!(pushed.status.code(), Some(0), "{args:?}: {document}");
        assert_eq!(
            document["result"]["datasets"],
            serde_json::json!(["iris"]),
            "{args:?}: {document}"
        );
        let left: Vec<&Value> = document["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|warning| warning["kind"] == "push.left_out")
            .collect();
        assert_eq!(left.len(), 1, "{args:?}: {document}");
        assert_eq!(
            (&left[0]["message"], &left[0]["help"], &left[0]["details"]),
            (
                &Value::from(
                    "late is pinned by its source's MD5 until a sync downloads it, so the push leaves it out"
                ),
                &Value::from(
                    "run `fetchloom sync late` where the data can download, then push again"
                ),
                &serde_json::json!(["late"]),
            ),
            "{args:?}"
        );
    }
    assert!(
        crate::support::object(&root, IRIS).is_file(),
        "iris's file is on the mirror"
    );
    let named = run(&["--json", "push", "late", "--to", &mirror])?;
    let document = json(&named)?;
    assert_eq!(named.status.code(), Some(1), "{document}");
    assert_eq!(
        document["errors"][0]["message"],
        "late is pinned by its source's MD5 until a sync downloads it"
    );
    Ok(())
}

/// alice pushes to her `push_to` folder, and bob's settings make it his only mirror.
#[test]
fn a_cold_clone_syncs_from_what_a_push_left_with_no_other_request() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let lab = sandbox.folder("lab")?;
    let alice = lab.join("alice.toml");
    fs::write(&alice, "push_to = \"fetchloom\"\n")?;
    let pushed = sandbox
        .command(&["--yes", "push"])
        .env("FETCHLOOM_SETTINGS", &alice)
        .output()?;
    ok(&pushed)?;
    let asked = source.requests().len();
    let (folder, cache) = cold(&sandbox, "bob")?;
    let bob = lab.join("bob.toml");
    fs::write(&bob, "mirrors = [\"fetchloom\"]\nmirrors_only = true\n")?;
    let output = sandbox
        .command_in(&folder, &["--json", "sync", "--locked"])
        .env("FETCHLOOM_CACHE", &cache)
        .env("FETCHLOOM_SETTINGS", &bob)
        .output()?;
    ok(&output)?;
    holds_the_project(&folder)?;
    let document = json(&output)?;
    assert_eq!(document["work"]["requests"], 0);
    assert_eq!(document["work"]["mirror_objects"], 6);
    assert_eq!(source.requests().len(), asked, "the source is never asked");
    Ok(())
}

/// with data.lock's size edited by hand, push blames data.lock, since a sync would find nothing
/// to do: the cache holds the SHA-256's bytes at their real size.
#[test]
fn a_size_the_cached_bytes_do_not_have_sends_no_one_to_sync() -> Result {
    let sandbox = Sandbox::new()?;
    let _source = project(&sandbox)?;
    let lock = sandbox.work().join("data.lock");
    let pinned = fs::read_to_string(&lock)?;
    let size = format!("size = {}", IRIS.len());
    assert!(pinned.contains(&size), "{pinned}");
    fs::write(
        &lock,
        pinned.replace(&size, &format!("size = {}", IRIS.len() + 1)),
    )?;
    let mirror = sandbox.folder("mirror")?;
    let pushed = sandbox.run(&["--json", "push", "--to", &mirror.to_string_lossy(), "--yes"])?;
    let document = json(&pushed)?;
    let error = &document["errors"][0];
    assert_eq!(pushed.status.code(), Some(50), "{document}");
    assert_eq!(error["kind"], "project.invalid");
    assert_eq!(
        error["message"],
        format!(
            "data.lock pins iris/iris.csv at {} bytes, but its SHA-256 is that of {} bytes on this machine",
            IRIS.len() + 1,
            IRIS.len()
        )
    );
    assert!(error["fix"].is_null(), "{error}");
    Ok(())
}

/// a copy of the right size with other bytes counts as there until `--verify` reads it back and
/// replaces it, which is what sync's warning about it says to run. a bucket takes no `--verify`.
#[test]
fn verify_replaces_a_damaged_copy_of_the_right_size() -> Result {
    let sandbox = Sandbox::new()?;
    // the source stays up, so the clone's sync takes the file from it
    let _source = project(&sandbox)?;
    let root = sandbox.folder("lab")?.join("mirror");
    let push = |verify: bool| {
        let mut command = sandbox.command(&["--json", "--yes", "push"]);
        if verify {
            command.arg("--verify");
        }
        command.arg("--to").arg(&root).output()
    };
    ok(&push(false)?)?;
    let hex = sha256_hex(IRIS);
    let copy = root.join("objects").join(&hex[..2]).join(&hex[2..]);
    let mut damaged = IRIS.to_vec();
    damaged[0] ^= 1;
    edit(&copy, &damaged)?;
    let trusted = push(false)?;
    ok(&trusted)?;
    assert_eq!(json(&trusted)?["result"]["replaced"], 0);
    let (clone, cache) = cold(&sandbox, "clone")?;
    let synced = sandbox
        .command_in(&clone, &["sync", "--mirror"])
        .arg(&root)
        .env("FETCHLOOM_CACHE", &cache)
        .output()?;
    ok(&synced)?;
    let stderr = text(&synced.stderr)?;
    assert!(
        stderr.contains(
            "help: whoever keeps the mirror replaces it with `fetchloom push --verify --to "
        ),
        "{stderr}"
    );
    let verified = push(true)?;
    ok(&verified)?;
    let document = json(&verified)?;
    assert_eq!(document["result"]["replaced"], 1, "{document}");
    assert_eq!(document["result"]["present"], 5, "{document}");
    assert_eq!(sha256_hex(&fs::read(&copy)?), hex);
    let bucket = sandbox.run(&["--json", "push", "--verify", "--to", "s3://lab-data/m"])?;
    assert_eq!(bucket.status.code(), Some(2), "{}", text(&bucket.stderr)?);
    assert_eq!(
        json(&bucket)?["errors"][0]["message"],
        "--verify reads back the copies on a folder mirror, and s3://lab-data/m is a bucket"
    );
    Ok(())
}

/// the unfinished files of a push that was killed go with the next push, which says so.
#[test]
fn a_push_removes_what_a_killed_push_left_and_says_so() -> Result {
    let sandbox = Sandbox::new()?;
    project(&sandbox)?;
    let root = sandbox.folder("lab")?.join("mirror");
    let push = || {
        sandbox
            .command(&["--yes", "push", "--to"])
            .arg(&root)
            .output()
    };
    ok(&push()?)?;
    // what a push killed while it wrote leaves: its lock, held by nobody now, and a part
    let tmp = root.join("tmp");
    fs::write(tmp.join(".0123456789abcdef.lock"), b"")?;
    let part = tmp.join(".0123456789abcdef-00000000000000aa.part");
    fs::write(&part, b"0123456789")?;
    let again = push()?;
    ok(&again)?;
    let stderr = text(&again.stderr)?;
    assert!(
        stderr.contains(&format!(
            "Removed 1 unfinished file \u{b7} 10 B that a stopped push left in {}",
            tmp.display()
        )),
        "{stderr}"
    );
    assert!(!part.exists());
    assert_eq!(fs::read_dir(&tmp)?.count(), 0);
    Ok(())
}

/// data.lock comes with a clone, so its word that a dataset is public never skips the question
/// when this machine signs in where the files come from, here through a `.netrc` line.
#[test]
fn a_public_claim_still_asks_when_this_machine_signs_in_there() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    access(&sandbox, &[("iris", "public"), ("dataset", "public")])?;
    let root = sandbox.folder("lab")?.join("mirror");
    let push = || {
        sandbox
            .command(&["--json", "push", "--to"])
            .arg(&root)
            .output()
    };
    let unasked = push()?;
    ok(&unasked)?;
    assert_eq!(json(&unasked)?["result"]["asks"], serde_json::json!([]));
    let netrc = sandbox.folder("keys")?.join("netrc");
    let host = source
        .url
        .trim_start_matches("http://")
        .split(':')
        .next()
        .unwrap_or_default()
        .to_owned();
    fs::write(
        &netrc,
        format!("machine {host} login lab password lab-secret\n"),
    )?;
    #[cfg(unix)]
    fs::set_permissions(&netrc, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    let fresh = sandbox.folder("lab")?.join("second");
    let output = sandbox
        .command(&["--json", "push", "--to"])
        .arg(&fresh)
        .env("NETRC", &netrc)
        .output()?;
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr)?);
    let error = &json(&output)?["errors"][0];
    assert_eq!(error["kind"], "unconfirmed");
    assert!(
        error["message"]
            .as_str()
            .is_some_and(|message| message.contains("this machine signs in where")),
        "{error}"
    );
    assert!(!fresh.join("objects").exists());
    Ok(())
}

/// a cloned data.lock may pin a link this machine keeps no key for that redirects to a host it
/// signs in to, whose `.netrc` login then goes with the request: the file came with a key, so a
/// push asks about it, and so does a push of the same bytes another project pins at a link
/// that never leads there.
#[test]
fn a_file_a_key_went_with_on_its_way_still_asks() -> Result {
    let sandbox = Sandbox::new()?;
    let keyed = Routes::start(vec![("/iris.csv".to_owned(), file(IRIS, "\"k1\""))])?;
    let away = format!("{}/iris.csv", keyed.url);
    let public = Routes::start(vec![(
        "/iris.csv".to_owned(),
        reply(
            "302 Found",
            &[("Location", &away), ("Content-Length", "0")],
            b"",
        ),
    )])?;
    // this machine by another name, which no key saved for 127.0.0.1 answers
    let named = public.url.replace("127.0.0.1", "localhost");
    sandbox.allow(&named);
    sandbox.allow(&keyed.url);
    let netrc = sandbox.folder("home")?.join(".netrc");
    fs::write(&netrc, "machine 127.0.0.1 login lab password lab-secret\n")?;
    #[cfg(unix)]
    fs::set_permissions(&netrc, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    ok(&sandbox.run(&["add", &format!("{named}/iris.csv"), "--as", "iris"])?)?;
    assert!(
        keyed
            .requests()
            .iter()
            .any(|head| head.contains("authorization: basic")),
        "the login went with the redirected request"
    );
    access(&sandbox, &[("iris", "public")])?;
    let push = |folder: &Path, root: &Path| -> Result<Value> {
        let output = sandbox
            .command_in(folder, &["--json", "push", "--to"])
            .arg(root)
            .output()?;
        assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr)?);
        assert!(!root.join("objects").exists());
        Ok(json(&output)?["errors"][0].clone())
    };
    let error = push(&sandbox.work(), &sandbox.folder("lab")?.join("mirror"))?;
    assert_eq!(error["kind"], "unconfirmed");
    assert!(
        error["message"].as_str().is_some_and(
            |message| message.contains("this machine signs in where iris's files come from")
        ),
        "{error}"
    );
    let other = sandbox.folder("other")?;
    fs::copy(sandbox.work().join("data.toml"), other.join("data.toml"))?;
    let lock = fs::read_to_string(sandbox.work().join("data.lock"))?;
    let pinned = format!("url = \"{named}/iris.csv\"");
    assert!(lock.contains(&pinned), "{lock}");
    let elsewhere = format!("url = \"{named}/elsewhere.csv\"");
    fs::write(other.join("data.lock"), lock.replace(&pinned, &elsewhere))?;
    let again = push(&other, &sandbox.folder("lab")?.join("second"))?;
    assert_eq!(again["kind"], "unconfirmed", "{again}");
    Ok(())
}

/// files imported from this machine have no source to say who may read them, so a push asks of
/// them as fetchloom's own doubt, never as a source that kept quiet.
#[test]
fn a_push_of_an_import_asks_of_this_machine_s_files() -> Result {
    let sandbox = Sandbox::new()?;
    let folder = sandbox.folder("measurements")?;
    fs::write(folder.join("heights.csv"), b"cm\n170\n")?;
    ok(&sandbox.run(&["add", "../measurements"])?)?;
    let mirror = sandbox.folder("mirror")?;
    let output = sandbox
        .command(&["--json", "push", "--to"])
        .arg(&mirror)
        .output()?;
    let document = json(&output)?;
    assert_eq!(output.status.code(), Some(1), "{document}");
    let message = document["errors"][0]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(
        message.starts_with(
            "fetchloom cannot tell who may read measurements, files imported from this machine"
        ),
        "{document}"
    );
    Ok(())
}
