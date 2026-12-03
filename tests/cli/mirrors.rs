//! mirrors: folders and web servers that hold pinned files by their SHA-256, asked before the
//! sources data.lock names.

use std::fs;
use std::path::{Path, PathBuf};

use crate::caps::shown;
use crate::support::{
    Result, Routes, Sandbox, delete, edit, file, json, ok, reply, sha256_hex, text, warning,
};

pub(crate) const IRIS: &[u8] = b"sepal_length,sepal_width,species\n5.1,3.5,setosa\n";

/// every file tests/fixtures/archives/python.zip holds, by its path under the zip's top folder.
pub(crate) const MEMBERS: [(&str, &[u8]); 5] = [
    ("README.md", b"# sample dataset\n"),
    ("data/caf\u{e9}.csv", b"a,b\n"),
    ("data/empty.txt", b""),
    ("data/train.csv", b"x,y\n1,2\n3,4\n"),
    (
        "long/a-file-name-longer-than-one-hundred-bytes-so-old-tar-headers-cannot-hold-it-and-pax-or-gnu-records-must.txt",
        b"long path\n",
    ),
];

/// a source serving one csv file and one zip, and a project in the sandbox's work folder that
/// pins both, synced once there so the sandbox's cache holds them.
pub(crate) fn project(sandbox: &Sandbox) -> Result<Routes> {
    let zip = fs::read(crate::support::workspace().join("tests/fixtures/archives/python.zip"))?;
    let source = Routes::start(vec![
        ("/files/iris.csv".to_owned(), file(IRIS, "\"i1\"")),
        ("/files/dataset.zip".to_owned(), file(&zip, "\"z1\"")),
    ])?;
    sandbox.allow(&source.url);
    for path in ["/files/iris.csv", "/files/dataset.zip"] {
        ok(&sandbox.run(&["add", &format!("{}{path}", source.url)])?)?;
    }
    Ok(source)
}

/// a folder mirror at `root` holding every object the sandbox's cache holds and the tree of every
/// archive it unpacked, as pushing fills one.
pub(crate) fn mirror_of(sandbox: &Sandbox, root: &Path) -> Result {
    fs::create_dir_all(root)?;
    fs::write(root.join("fetchloom-mirror"), "fetchloom mirror 1\n")?;
    for fan in fs::read_dir(sandbox.cache().join("objects"))? {
        let fan = fan?;
        for object in fs::read_dir(fan.path())? {
            let object = object?;
            let to = root.join("objects").join(fan.file_name());
            fs::create_dir_all(&to)?;
            fs::copy(object.path(), to.join(object.file_name()))?;
        }
    }
    // a cache that unpacked no archive has no records of any
    for record in fs::read_dir(sandbox.cache().join("unpacked"))
        .into_iter()
        .flatten()
    {
        let bytes = fs::read(record?.path())?;
        let hex = sha256_hex(&bytes);
        let to = root.join("trees").join(&hex[..2]);
        fs::create_dir_all(&to)?;
        fs::write(to.join(&hex[2..]), bytes)?;
    }
    Ok(())
}

/// a web mirror under `/m` holding what [`mirror_of`] puts in a folder mirror.
pub(crate) fn web_mirror_of(sandbox: &Sandbox) -> Result<Routes> {
    let root = sandbox.folder("web-mirror")?;
    mirror_of(sandbox, &root)?;
    let mut routes = Vec::new();
    let mut folders = vec![root.clone()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let below = path
                .strip_prefix(&root)?
                .to_string_lossy()
                .replace('\\', "/");
            routes.push((format!("/m/{below}"), file(&fs::read(&path)?, "\"m\"")));
        }
    }
    Routes::start(routes)
}

/// a fresh clone of the project in the sandbox's work folder, with a cache of its own.
pub(crate) fn cold(sandbox: &Sandbox, name: &str) -> Result<(PathBuf, PathBuf)> {
    let folder = sandbox.folder(name)?;
    for file in ["data.toml", "data.lock"] {
        fs::copy(sandbox.work().join(file), folder.join(file))?;
    }
    Ok((folder, sandbox.folder(&format!("{name}-cache"))?))
}

/// the clone at `folder` holds the csv file and every file of the zip.
pub(crate) fn holds_the_project(folder: &Path) -> Result {
    assert_eq!(fs::read(folder.join("data/iris/iris.csv"))?, IRIS);
    for (path, bytes) in MEMBERS {
        assert_eq!(
            fs::read(folder.join("data/dataset").join(path))?,
            bytes,
            "{path}"
        );
    }
    Ok(())
}

#[test]
fn the_settings_list_each_mirror_and_refuse_what_is_no_mirror() -> Result {
    let sandbox = Sandbox::new()?;
    let settings = sandbox.work().join("settings.toml");
    std::fs::write(
        &settings,
        "mirrors = [\"lab, shared\", \"https://data.lab.example/fetchloom\"]\nmirrors_only = true\n",
    )?;
    let document = json(
        &sandbox
            .command(&["--json", "settings"])
            .env("FETCHLOOM_SETTINGS", &settings)
            .output()?,
    )?;
    let mirrors = shown(&document, "mirrors");
    // a relative folder is taken from the settings file's folder, comma and all
    let folder = sandbox.work().join("lab, shared").display().to_string();
    assert_eq!(
        mirrors["value"],
        serde_json::json!([folder, "https://data.lab.example/fetchloom"])
    );
    assert_eq!(mirrors["origins"], serde_json::json!(["file"]));
    assert_eq!(mirrors["variable"], "FETCHLOOM_MIRRORS");
    assert_eq!(shown(&document, "mirrors_only")["value"], true);
    let output = sandbox
        .command(&["--json", "settings"])
        .env("FETCHLOOM_MIRRORS", "ftp://lab.example/fetchloom")
        .output()?;
    assert_eq!(output.status.code(), Some(2));
    let document = json(&output)?;
    assert_eq!(document["errors"][0]["kind"], "usage");
    assert_eq!(
        document["errors"][0]["message"],
        "FETCHLOOM_MIRRORS holds \"ftp://lab.example/fetchloom\", which is no mirror: a mirror is a folder, an http or https address or an S3 bucket, not ftp"
    );
    Ok(())
}

/// the origin names where each part came from, in the same order.
#[test]
fn settings_show_the_mirrors_a_run_asks_with_the_command_lines_first() -> Result {
    let sandbox = Sandbox::new()?;
    let output = sandbox
        .command(&[
            "--json",
            "settings",
            "--mirror",
            "https://usb.lab.example/fetchloom",
        ])
        .env("FETCHLOOM_MIRRORS", "https://data.lab.example/fetchloom")
        .output()?;
    ok(&output)?;
    let document = json(&output)?;
    let mirrors = shown(&document, "mirrors");
    assert_eq!(
        mirrors["value"],
        serde_json::json!([
            "https://usb.lab.example/fetchloom",
            "https://data.lab.example/fetchloom"
        ])
    );
    assert_eq!(
        mirrors["origins"],
        serde_json::json!(["flag", "environment"])
    );
    Ok(())
}

/// the warning names the variable it is near but never its value, even from a `status` that then
/// fails; a name near no variable is left alone, as a wrapper or another version may read it.
#[test]
fn a_misspelled_variable_is_warned_about_once_by_every_command() -> Result {
    let sandbox = Sandbox::new()?;
    let run = |arguments: &[&str]| {
        sandbox
            .command(arguments)
            .env("FETCHLOOM_MIRROR", "/mnt/lab-share")
            .env("FETCHLOOM_ELSEWHERE", "1")
            .output()
    };
    let output = run(&["--json", "settings"])?;
    ok(&output)?;
    assert_eq!(
        shown(&json(&output)?, "mirrors")["value"],
        serde_json::json!([])
    );
    // a script picks the typo out by its kind and its variable, whatever the words say
    for command in ["settings", "status"] {
        assert_eq!(
            json(&run(&["--json", command])?)?["warnings"],
            serde_json::json!([{
                "kind": "settings.unknown_variable",
                "message": "FETCHLOOM_MIRROR is set, but fetchloom reads no such variable, so it changes nothing",
                "details": ["FETCHLOOM_MIRROR"],
                "help": "did you mean FETCHLOOM_MIRRORS?"
            }]),
            "{command}"
        );
        let output = run(&[command])?;
        let stderr = text(&output.stderr)?;
        assert_eq!(
            stderr
                .matches("warning: FETCHLOOM_MIRROR is set, but fetchloom reads no such variable")
                .count(),
            1,
            "{stderr}"
        );
        assert!(
            stderr.contains("help: did you mean FETCHLOOM_MIRRORS?"),
            "{stderr}"
        );
        for said in [&output.stdout, &output.stderr] {
            assert!(!text(said)?.contains("lab-share"));
            assert!(!text(said)?.contains("ELSEWHERE"));
        }
    }
    Ok(())
}

/// an empty variable lets a check meant to reach the sources skip the file's mirror, and keeps
/// push out of the file's folder.
#[test]
fn empty_variables_clear_the_mirrors_and_push_folder_the_file_names() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let lab = sandbox.folder("lab")?;
    mirror_of(&sandbox, &lab.join("mirror"))?;
    let settings = lab.join("settings.toml");
    fs::write(
        &settings,
        "mirrors = [\"mirror\"]\nmirrors_only = true\npush_to = \"pushed\"\n",
    )?;
    let asked = source.requests().len();
    let (folder, cache) = cold(&sandbox, "cold")?;
    let cleared = |arguments: &[&str]| {
        sandbox
            .command_in(&folder, arguments)
            .env("FETCHLOOM_CACHE", &cache)
            .env("FETCHLOOM_SETTINGS", &settings)
            .env("FETCHLOOM_MIRRORS", "")
            .env("FETCHLOOM_MIRRORS_ONLY", "")
            .env("FETCHLOOM_PUSH_TO", "")
            .output()
    };
    let output = cleared(&["--json", "sync", "--locked"])?;
    ok(&output)?;
    holds_the_project(&folder)?;
    assert_eq!(json(&output)?["work"]["mirror_objects"], 0);
    assert_eq!(source.requests().len(), asked + 2);
    let output = cleared(&["--json", "push"])?;
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr)?);
    assert_eq!(
        json(&output)?["errors"][0]["message"],
        "push needs a folder or an S3 bucket to copy the files into"
    );
    assert!(!lab.join("pushed").exists());
    Ok(())
}

/// with the origins cleared, a sync is refused the project's private address before any request.
#[test]
fn an_empty_allowed_origins_variable_clears_the_origins_the_file_allows() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let lab = sandbox.folder("lab")?;
    let settings = lab.join("settings.toml");
    fs::write(
        &settings,
        format!("allowed_origins = [\"{}\"]\n", source.url),
    )?;
    let asked = source.requests().len();
    let (folder, cache) = cold(&sandbox, "cold")?;
    let sync = || {
        let mut command = sandbox.command_in(&folder, &["--json", "sync", "--locked"]);
        command
            .env("FETCHLOOM_CACHE", &cache)
            .env("FETCHLOOM_SETTINGS", &settings);
        command
    };
    let output = sync().env("FETCHLOOM_ALLOWED_ORIGINS", "").output()?;
    assert_eq!(output.status.code(), Some(10), "{}", text(&output.stderr)?);
    let document = json(&output)?;
    assert_eq!(document["errors"][0]["kind"], "network.refused");
    assert_eq!(document["work"]["requests"], 0);
    assert_eq!(source.requests().len(), asked);
    // the file alone allows the origin
    ok(&sync().env_remove("FETCHLOOM_ALLOWED_ORIGINS").output()?)?;
    holds_the_project(&folder)?;
    Ok(())
}

#[test]
fn a_cold_clone_syncs_from_a_folder_mirror_without_asking_the_source() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let root = sandbox.folder("mirror")?;
    mirror_of(&sandbox, &root)?;
    let asked = source.requests().len();
    let (folder, cache) = cold(&sandbox, "cold")?;
    let output = sandbox
        .command_in(&folder, &["--json", "sync", "--locked", "--mirror"])
        .arg(&root)
        .env("FETCHLOOM_CACHE", &cache)
        .output()?;
    ok(&output)?;
    holds_the_project(&folder)?;
    assert_eq!(source.requests().len(), asked, "the source is never asked");
    let document = json(&output)?;
    assert_eq!(document["work"]["requests"], 0);
    // the csv file and the zip's five files, one by one: the zip itself is on no mirror
    assert_eq!(document["work"]["mirror_objects"], 6);
    assert_eq!(
        document["work"]["mirror_bytes"],
        IRIS.len() + MEMBERS.iter().map(|(_, bytes)| bytes.len()).sum::<usize>()
    );
    Ok(())
}

#[test]
fn offline_sync_reads_a_folder_mirror_from_the_settings() -> Result {
    let sandbox = Sandbox::new()?;
    project(&sandbox)?;
    let root = sandbox.folder("mirror")?;
    mirror_of(&sandbox, &root)?;
    let (folder, cache) = cold(&sandbox, "cold")?;
    let output = sandbox
        .command_in(&folder, &["--offline", "sync"])
        .env("FETCHLOOM_CACHE", &cache)
        .env("FETCHLOOM_MIRRORS", &root)
        .output()?;
    ok(&output)?;
    holds_the_project(&folder)?;
    let stderr = text(&output.stderr)?;
    sandbox
        .placed_filters(&stderr)?
        .bind(|| insta::assert_snapshot!(stderr));
    Ok(())
}

/// the folder the import came from is never needed.
#[test]
fn a_clone_gets_the_bytes_of_an_import_from_a_mirror() -> Result {
    let sandbox = Sandbox::new()?;
    let flowers = sandbox.folder("flowers")?;
    fs::write(flowers.join("sepals.csv"), b"length,width\n5.1,3.5\n")?;
    ok(&sandbox.run(&["add", "../flowers"])?)?;
    let root = sandbox.folder("mirror")?;
    mirror_of(&sandbox, &root)?;
    let (folder, cache) = cold(&sandbox, "cold")?;
    let output = sandbox
        .command_in(&folder, &["--json", "sync"])
        .env("FETCHLOOM_CACHE", &cache)
        .env("FETCHLOOM_MIRRORS", &root)
        .output()?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
    assert_eq!(json(&output)?["work"]["requests"], 0);
    assert_eq!(
        fs::read(folder.join("data/flowers/sepals.csv"))?,
        b"length,width\n5.1,3.5\n"
    );
    Ok(())
}

/// a damaged copy fails the same way, and no fix is offered, since no link fetches an import.
#[test]
fn an_import_file_a_mirror_lacks_is_named_as_a_download_is() -> Result {
    let sandbox = Sandbox::new()?;
    let flowers = sandbox.folder("flowers")?;
    let sepals = b"length,width\n5.1,3.5\n";
    fs::write(flowers.join("petals.csv"), b"length\n1.4\n")?;
    fs::write(flowers.join("sepals.csv"), sepals)?;
    ok(&sandbox.run(&["add", "../flowers"])?)?;
    let root = sandbox.folder("mirror")?;
    mirror_of(&sandbox, &root)?;
    let hex = sha256_hex(sepals);
    let object = root.join("objects").join(&hex[..2]).join(&hex[2..]);
    delete(&object)?;
    let (folder, cache) = cold(&sandbox, "cold")?;
    let lacked = format!("flowers/sepals.csv: not there on {}", root.display());
    for (mode, kind, code, detail) in [
        (
            "FETCHLOOM_MIRRORS_ONLY",
            "network.refused",
            10,
            lacked.as_str(),
        ),
        (
            "--offline",
            "reference.unresolved",
            10,
            "flowers/sepals.csv",
        ),
        ("", "reference.unresolved", 10, lacked.as_str()),
    ] {
        let mut arguments = vec!["--json", "sync", "--locked"];
        if mode.starts_with("--") {
            arguments.push(mode);
        }
        let mut command = sandbox.command_in(&folder, &arguments);
        command
            .env("FETCHLOOM_CACHE", &cache)
            .env("FETCHLOOM_MIRRORS", &root);
        if mode.starts_with("FETCHLOOM_") {
            command.env(mode, "1");
        }
        let output = command.output()?;
        assert_eq!(
            output.status.code(),
            Some(code),
            "{mode}: {}",
            text(&output.stdout)?
        );
        let error = &json(&output)?["errors"][0];
        assert_eq!(error["kind"], kind, "{mode}");
        assert_eq!(error["details"], serde_json::json!([detail]), "{mode}");
        assert_eq!(error["fix"], serde_json::Value::Null, "{mode}");
    }
    fs::write(&object, b"other bytes\n")?;
    let output = sandbox
        .command_in(&folder, &["--json", "sync", "--locked"])
        .env("FETCHLOOM_CACHE", &cache)
        .env("FETCHLOOM_MIRRORS", &root)
        .env("FETCHLOOM_MIRRORS_ONLY", "1")
        .output()?;
    let error = &json(&output)?["errors"][0];
    assert_eq!(error["kind"], "network.refused");
    assert_eq!(
        error["details"],
        serde_json::json!([format!(
            "flowers/sepals.csv: a damaged copy on {}",
            root.display()
        )])
    );
    assert!(!folder.join("data").exists());
    Ok(())
}

/// a folder mirror's copy that changes once drop checked it frees nothing: the cache keeps the
/// import's bytes, and drop says why, so no file is left with no copy at all.
#[cfg(unix)]
#[test]
fn a_copy_that_changes_on_the_mirror_while_drop_runs_keeps_the_cache_copy() -> Result {
    let sandbox = Sandbox::new()?;
    let flowers = sandbox.folder("flowers")?;
    let sepals = b"length,width\n5.1,3.5\n";
    fs::write(flowers.join("sepals.csv"), sepals)?;
    ok(&sandbox.run(&["add", "../flowers"])?)?;
    let root = sandbox.folder("mirror")?;
    mirror_of(&sandbox, &root)?;
    let hex = sha256_hex(sepals);
    let copy = root.join("objects").join(&hex[..2]).join(&hex[2..]);
    let cached = sandbox
        .cache()
        .join("objects")
        .join(&hex[..2])
        .join(&hex[2..]);
    let mut command = sandbox.command(&["drop", "flowers", "--mirror"]);
    command.arg(&root);
    let (running, release) = crate::support::held_at_its_mark(&sandbox, &mut command)?;
    delete(&copy)?;
    fs::write(&release, b"")?;
    let output = running.finish()?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert!(cached.exists(), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "warning: kept flowers/sepals.csv in the cache, since its copy on {} changed after it was checked",
            root.display()
        )),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn a_damaged_mirror_copy_is_told_and_the_source_gives_the_file() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let root = sandbox.folder("mirror")?;
    mirror_of(&sandbox, &root)?;
    let hex = sha256_hex(IRIS);
    let copy = root.join("objects").join(&hex[..2]).join(&hex[2..]);
    edit(&copy, &IRIS.to_ascii_uppercase())?;
    let asked = source.requests().len();
    let (folder, cache) = cold(&sandbox, "cold")?;
    let output = sandbox
        .command_in(&folder, &["sync", "--mirror"])
        .arg(&root)
        .env("FETCHLOOM_CACHE", &cache)
        .output()?;
    ok(&output)?;
    holds_the_project(&folder)?;
    let stderr = text(&output.stderr)?;
    assert!(
        stderr.contains(&format!(
            "warning: the mirror {} holds a damaged copy of data/iris/iris.csv, so it was not used",
            root.display()
        )),
        "{stderr}"
    );
    assert_eq!(
        source.targets()[asked..],
        ["/files/iris.csv"],
        "only the damaged file comes from its source"
    );
    Ok(())
}

/// once the source has nothing at the link either, the error under that warning sends whoever
/// has the bytes to `push --verify` on that mirror, since a plain push leaves a copy of the
/// pinned size as it is.
#[test]
fn a_damaged_copy_and_a_gone_source_ask_for_a_push_that_verifies() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let root = sandbox.folder("mirror")?;
    mirror_of(&sandbox, &root)?;
    let hex = sha256_hex(IRIS);
    let copy = root.join("objects").join(&hex[..2]).join(&hex[2..]);
    edit(&copy, &IRIS.to_ascii_uppercase())?;
    source.change(vec![(
        "/files/iris.csv".to_owned(),
        reply("404 Not Found", &[("Content-Length", "0")], b""),
    )]);
    let (folder, cache) = cold(&sandbox, "cold")?;
    let output = sandbox
        .command_in(&folder, &["--json", "sync", "--mirror"])
        .arg(&root)
        .env("FETCHLOOM_CACHE", &cache)
        .output()?;
    assert_eq!(output.status.code(), Some(10), "{}", text(&output.stdout)?);
    let error = &json(&output)?["errors"][0];
    let mirror = if cfg!(windows) {
        format!("\"{}\"", root.display())
    } else {
        root.display().to_string()
    };
    assert_eq!(
        error["help"],
        format!(
            "to keep the pinned bytes, someone who has them runs `fetchloom push --verify --to {mirror}`, which replaces the damaged copy there, then you run this command again. if the file moved, put its new link as ref in data.toml"
        ),
        "{error}"
    );
    Ok(())
}

#[test]
fn a_mirror_that_is_not_there_is_skipped_with_one_warning() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let asked = source.requests().len();
    let (folder, cache) = cold(&sandbox, "cold")?;
    let gone = sandbox.work().join("unmounted");
    let output = sandbox
        .command_in(&folder, &["sync", "--mirror"])
        .arg(&gone)
        .env("FETCHLOOM_CACHE", &cache)
        .output()?;
    ok(&output)?;
    holds_the_project(&folder)?;
    let stderr = text(&output.stderr)?;
    let warning = format!(
        "warning: the mirror {} is not there, so this run skips it",
        gone.display()
    );
    assert_eq!(stderr.matches(&warning).count(), 1, "{stderr}");
    assert_eq!(source.requests().len(), asked + 2);
    Ok(())
}

#[test]
fn mirror_only_mode_needs_a_mirror() -> Result {
    let sandbox = Sandbox::new()?;
    let output = sandbox
        .command(&["--json", "settings"])
        .env("FETCHLOOM_MIRRORS_ONLY", "1")
        .output()?;
    assert_eq!(output.status.code(), Some(2));
    let document = json(&output)?;
    assert_eq!(
        document["errors"][0]["message"],
        "FETCHLOOM_MIRRORS_ONLY asks for mirrors alone, but no mirror is set"
    );
    assert_eq!(
        document["errors"][0]["help"],
        "name one with `fetchloom settings set mirrors <folder>` or FETCHLOOM_MIRRORS, give --mirror, or unset FETCHLOOM_MIRRORS_ONLY"
    );
    let settings = sandbox.work().join("only.toml");
    std::fs::write(&settings, "mirrors_only = true\n")?;
    let filed = json(
        &sandbox
            .command(&["--json", "settings"])
            .env("FETCHLOOM_SETTINGS", &settings)
            .output()?,
    )?;
    assert_eq!(
        filed["errors"][0]["help"],
        "name one with `fetchloom settings set mirrors <folder>` or FETCHLOOM_MIRRORS, give --mirror, or turn it off with `fetchloom settings unset mirrors_only`"
    );
    let output = sandbox
        .command(&["settings", "--mirror", "elsewhere"])
        .env("FETCHLOOM_MIRRORS_ONLY", "1")
        .output()?;
    ok(&output)
}

#[test]
fn a_reviewer_restores_from_a_web_mirror_when_the_source_is_gone() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let mirror = web_mirror_of(&sandbox)?;
    drop(source);
    let base = format!("{}/m", mirror.url);
    let (folder, cache) = cold(&sandbox, "cold")?;
    // offline asks no web mirror
    let offline = sandbox
        .command_in(&folder, &["--offline", "sync", "--mirror", &base])
        .env("FETCHLOOM_CACHE", &cache)
        .output()?;
    assert_eq!(
        offline.status.code(),
        Some(20),
        "{}",
        text(&offline.stderr)?
    );
    assert_eq!(mirror.targets(), Vec::<String>::new());
    let output = sandbox
        .command_in(&folder, &["--json", "sync", "--locked", "--mirror", &base])
        .env("FETCHLOOM_CACHE", &cache)
        .output()?;
    ok(&output)?;
    holds_the_project(&folder)?;
    let document = json(&output)?;
    assert_eq!(document["work"]["mirror_objects"], 6);
    let targets = mirror.targets();
    // one look at the marker, the zip's tree, then each file once
    assert_eq!(targets[0], "/m/fetchloom-mirror");
    assert_eq!(targets.len(), 8, "{targets:?}");
    assert_eq!(
        targets
            .iter()
            .filter(|target| target.starts_with("/m/trees/"))
            .count(),
        1
    );
    Ok(())
}

/// a mirror's links end in a hash, so a retry line names the file as the mirror's other warnings
/// do.
#[test]
fn a_retry_from_a_web_mirror_names_the_file() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let mirror = web_mirror_of(&sandbox)?;
    drop(source);
    let hex = sha256_hex(IRIS);
    mirror.turns(
        &format!("/m/objects/{}/{}", &hex[..2], &hex[2..]),
        vec![reply(
            "503 Service Unavailable",
            &[("Content-Length", "0"), ("Retry-After", "0")],
            b"",
        )],
    );
    let base = format!("{}/m", mirror.url);
    let (folder, cache) = cold(&sandbox, "cold")?;
    let output = sandbox
        .command_in(&folder, &["sync", "--mirror", &base])
        .env("FETCHLOOM_CACHE", &cache)
        .output()?;
    ok(&output)?;
    holds_the_project(&folder)?;
    let stderr = text(&output.stderr)?;
    assert!(
        stderr.contains("warning: 127.0.0.1 answered 503. trying data/iris/iris.csv again in "),
        "{stderr}"
    );
    assert!(!stderr.contains(&hex[2..]), "{stderr}");
    Ok(())
}

/// a web mirror on this machine, named in the settings, is reached as a typed link is.
#[test]
fn a_dead_web_mirror_is_asked_once_then_skipped() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let asked = source.requests().len();
    let mirror = Routes::start(vec![(
        "/m/fetchloom-mirror".to_owned(),
        reply("503 Service Unavailable", &[("Content-Length", "0")], b""),
    )])?;
    let (folder, cache) = cold(&sandbox, "cold")?;
    let output = sandbox
        .command_in(&folder, &["sync"])
        .env("FETCHLOOM_CACHE", &cache)
        .env("FETCHLOOM_MIRRORS", format!("{}/m", mirror.url))
        .env("FETCHLOOM_RETRIES", "0")
        .output()?;
    ok(&output)?;
    holds_the_project(&folder)?;
    assert_eq!(mirror.targets(), ["/m/fetchloom-mirror"]);
    let stderr = text(&output.stderr)?;
    assert_eq!(
        stderr.matches("so this run skips it").count(),
        1,
        "{stderr}"
    );
    assert_eq!(source.requests().len(), asked + 2);
    Ok(())
}

/// a mirror that answered was reached, so the warning that skips it says what it answered and
/// never "could not reach": a server error of its marker or of an archive's list of files points
/// at whoever keeps the mirror, and a refused list names the sign-in by host and port, as a
/// refused file does.
#[test]
fn a_mirror_that_answered_is_told_by_its_answer() -> Result {
    let sandbox = Sandbox::new()?;
    let _source = project(&sandbox)?;
    let record = fs::read_dir(sandbox.cache().join("unpacked"))?
        .next()
        .ok_or("no archive unpacked")??;
    let hex = sha256_hex(&fs::read(record.path())?);
    let tree = format!("/m/trees/{}/{}", &hex[..2], &hex[2..]);
    let keeper = "ask whoever keeps the mirror, or try again later";
    let mirror = web_mirror_of(&sandbox)?;
    let base = format!("{}/m", mirror.url);
    for (target, answer, case) in [
        (tree.as_str(), "503 Service Unavailable", "tree"),
        (tree.as_str(), "401 Unauthorized", "refused tree"),
        ("/m/fetchloom-mirror", "503 Service Unavailable", "marker"),
    ] {
        mirror.change(vec![(
            target.to_owned(),
            reply(answer, &[("Content-Length", "0")], b""),
        )]);
        let (folder, cache) = cold(&sandbox, &case.replace(' ', "-"))?;
        let output = sandbox
            .command_in(&folder, &["--json", "sync", "--mirror", &base])
            .env("FETCHLOOM_CACHE", &cache)
            .env("FETCHLOOM_RETRIES", "0")
            .output()?;
        ok(&output)?;
        let document = json(&output)?;
        let skipped = warning(&document, "mirror.skipped");
        let said = skipped["message"].as_str().unwrap_or_default();
        let help = skipped["help"].as_str().unwrap_or_default();
        let status = &answer[..3];
        assert!(
            !said.contains("could not reach") && said.contains(status),
            "{case}: {document}"
        );
        if status == "401" {
            let host = mirror.url.trim_start_matches("http://");
            assert_eq!(
                help,
                format!("if it needs a login, sign in with `fetchloom auth login {host}`"),
                "{case}"
            );
        } else {
            assert!(
                said.starts_with(&format!("the mirror {base} failed: ")),
                "{case}: {said}"
            );
            assert_eq!(help, keeper, "{case}");
        }
    }
    Ok(())
}

/// a run that may ask no source, offline or mirror-only, names every file it lacks in one refusal,
/// as its dry run counts them: the archive whose list no mirror gave and the csv file alike, not
/// only those of the first step that needed one.
#[test]
fn a_run_that_may_ask_no_source_names_every_file_it_lacks() -> Result {
    let sandbox = Sandbox::new()?;
    let _source = project(&sandbox)?;
    let empty = sandbox.folder("lab")?.join("empty");
    fs::create_dir_all(&empty)?;
    fs::write(empty.join("fetchloom-mirror"), "fetchloom mirror 1\n")?;
    let empty = empty.display().to_string();
    for (case, args, said) in [
        (
            "offline",
            ["--json", "--offline", "sync"].as_slice(),
            "offline, and 2 files data.lock names are not in the cache",
        ),
        (
            "mirrors-only",
            ["--json", "sync", "--mirror", &empty].as_slice(),
            "2 files data.lock names are on no mirror, and mirrors_only lets fetchloom ask its mirrors alone",
        ),
    ] {
        let (folder, cache) = cold(&sandbox, case)?;
        let output = sandbox
            .command_in(&folder, args)
            .env("FETCHLOOM_CACHE", &cache)
            .env(
                "FETCHLOOM_MIRRORS_ONLY",
                (case == "mirrors-only").to_string(),
            )
            .output()?;
        let document = json(&output)?;
        let error = &document["errors"][0];
        assert_eq!(error["message"], said, "{case}: {document}");
        let details = error["details"].to_string();
        for file in ["dataset/dataset.zip", "iris/iris.csv"] {
            assert!(details.contains(file), "{case}: {file} in {details}");
        }
    }
    Ok(())
}

/// a dry run that may ask no source says what the run would: the same refusal, with the same
/// message, details and exit code, when the mirrors lack files, and none when a folder mirror
/// holds them, offline or mirror-only alike.
#[test]
fn a_dry_run_that_may_ask_no_source_refuses_as_the_run_does() -> Result {
    let sandbox = Sandbox::new()?;
    let _source = project(&sandbox)?;
    let lab = sandbox.folder("lab")?;
    let empty = lab.join("empty");
    fs::create_dir_all(&empty)?;
    fs::write(empty.join("fetchloom-mirror"), "fetchloom mirror 1\n")?;
    let full = lab.join("full");
    mirror_of(&sandbox, &full)?;
    for (case, mirror, offline, refused) in [
        ("offline-empty", &empty, true, Some(20)),
        ("offline-full", &full, true, None),
        ("only-empty", &empty, false, Some(10)),
        ("only-full", &full, false, None),
    ] {
        let (folder, cache) = cold(&sandbox, case)?;
        let mirror = mirror.display().to_string();
        let run = |dry: bool| -> Result<(Option<i32>, serde_json::Value)> {
            let mut args = vec!["--json"];
            if offline {
                args.push("--offline");
            }
            args.extend(["sync", "--mirror", &mirror]);
            if dry {
                args.push("--dry-run");
            }
            let output = sandbox
                .command_in(&folder, &args)
                .env("FETCHLOOM_CACHE", &cache)
                .env("FETCHLOOM_MIRRORS_ONLY", (!offline).to_string())
                .output()?;
            Ok((output.status.code(), json(&output)?))
        };
        let (dry_code, dry) = run(true)?;
        let (code, real) = run(false)?;
        assert_eq!(code, Some(refused.unwrap_or(0)), "{case}: {real}");
        assert_eq!(dry_code, code, "{case}: the dry run said {dry}");
        for field in ["kind", "message", "details"] {
            assert_eq!(
                dry["errors"][0][field], real["errors"][0][field],
                "{case}: {field}"
            );
        }
    }
    Ok(())
}

/// a mirror that asks to wait an hour answered, so it is called busy, not unreachable, and the run
/// goes to the sources at once.
#[test]
fn a_mirror_that_asks_to_wait_is_skipped_as_busy() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let asked = source.requests().len();
    let mirror = Routes::start(vec![(
        "/m/fetchloom-mirror".to_owned(),
        reply(
            "429 Too Many Requests",
            &[("Content-Length", "0"), ("Retry-After", "3600")],
            b"",
        ),
    )])?;
    let base = format!("{}/m", mirror.url);
    let (folder, cache) = cold(&sandbox, "cold")?;
    let output = sandbox
        .command_in(&folder, &["--json", "sync", "--mirror", &base])
        .env("FETCHLOOM_CACHE", &cache)
        .output()?;
    ok(&output)?;
    holds_the_project(&folder)?;
    let document = json(&output)?;
    let skipped = crate::support::warning(&document, "mirror.skipped");
    assert_eq!(
        skipped["message"],
        format!(
            "the mirror {base} is busy: 127.0.0.1 asked to wait 1 h before the next request, so this run skips it"
        ),
        "{document}"
    );
    assert_eq!(
        skipped["help"],
        "try again later, or ask whoever keeps the mirror"
    );
    assert_eq!(mirror.targets(), ["/m/fetchloom-mirror"]);
    assert_eq!(source.requests().len(), asked + 2);
    Ok(())
}

/// a web mirror on another port that answers 401 is signed in to with its port, as `auth login`
/// keeps a login for its host and port; once a saved login went and was refused, it says so
/// instead of offering a first sign-in.
#[test]
fn a_refusing_web_mirror_names_its_port_and_a_refused_login() -> Result {
    let sandbox = Sandbox::new()?;
    let _source = project(&sandbox)?;
    let mirror = Routes::start(vec![(
        "/m/fetchloom-mirror".to_owned(),
        reply("401 Unauthorized", &[("Content-Length", "0")], b""),
    )])?;
    let host = mirror.url.trim_start_matches("http://").to_owned();
    let skipped = |clone: &str| -> Result<(String, String)> {
        let (folder, cache) = cold(&sandbox, clone)?;
        let output = sandbox
            .command_in(&folder, &["--json", "sync"])
            .env("FETCHLOOM_CACHE", &cache)
            .env("FETCHLOOM_MIRRORS", format!("{}/m", mirror.url))
            .env("FETCHLOOM_RETRIES", "0")
            .output()?;
        ok(&output)?;
        let document = json(&output)?;
        let help = warning(&document, "mirror.skipped")["help"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        Ok((help, document.to_string()))
    };
    assert_eq!(
        skipped("cold")?.0,
        format!("if it needs a login, sign in with `fetchloom auth login {host}`")
    );
    let login = sandbox.command(&["auth", "login", &host, "--token", "--with-token"]);
    ok(&crate::auth::with_stdin(login, "lab-token\n")?)?;
    let (refused, document) = skipped("signed")?;
    assert_eq!(
        refused,
        format!(
            "it refused the token saved for {host}, which may have expired: save a current one with `fetchloom auth login {host} --token`"
        ),
        "{document}"
    );
    Ok(())
}

/// a file no mirror holds fails naming what each mirror said, and resolving, searching, checking
/// keys and one-off downloads are refused, each naming the setting.
#[test]
fn mirror_only_mode_makes_no_request_to_a_source() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let root = sandbox.folder("mirror")?;
    mirror_of(&sandbox, &root)?;
    let hex = sha256_hex(IRIS);
    delete(&root.join("objects").join(&hex[..2]).join(&hex[2..]))?;
    let asked = source.requests().len();
    let catalogs = Routes::start(Vec::new())?;
    let (folder, cache) = cold(&sandbox, "cold")?;
    let run = |arguments: &[&str]| {
        sandbox
            .command_in(&folder, arguments)
            .env("FETCHLOOM_CACHE", &cache)
            .env("FETCHLOOM_MIRRORS", &root)
            .env("FETCHLOOM_MIRRORS_ONLY", "1")
            .env("FETCHLOOM_TEST_HF_API", &catalogs.url)
            .env("FETCHLOOM_TEST_KAGGLE_API", &catalogs.url)
            .env("FETCHLOOM_TEST_ZENODO_API", &catalogs.url)
            .env("FETCHLOOM_TEST_ENA_API", &catalogs.url)
            .env("FETCHLOOM_TEST_GEO_API", &catalogs.url)
            .env("FETCHLOOM_TEST_DANDI_API", &catalogs.url)
            .env("FETCHLOOM_TEST_OPENNEURO_API", &catalogs.url)
            .env("HF_TOKEN", "hf_unchecked")
            .output()
    };
    let output = run(&["--json", "sync", "--locked"])?;
    assert_eq!(output.status.code(), Some(10), "{}", text(&output.stderr)?);
    let error = &json(&output)?["errors"][0];
    assert_eq!(error["kind"], "network.refused");
    assert_eq!(
        error["message"],
        "1 file data.lock names is on no mirror, and mirrors_only lets fetchloom ask its mirrors alone"
    );
    assert_eq!(
        error["details"][0],
        format!("iris/iris.csv: not there on {}", root.display())
    );
    let new = format!("{}/files/new.csv", source.url);
    for (arguments, said) in [
        (
            &["--json", "add", new.as_str()][..],
            "fetchloom will not ask 127.0.0.1, since mirrors_only lets it ask its mirrors alone",
        ),
        (
            &["--json", "add", "zenodo:3608990"],
            "fetchloom will not ask 127.0.0.1, since mirrors_only lets it ask its mirrors alone",
        ),
        (
            &["--json", "get", new.as_str(), "--dir", "one-off"],
            "get fetches each link from its source, and mirrors_only lets fetchloom ask its mirrors alone",
        ),
        (
            &["--json", "search", "iris"],
            "searching for \"iris\" asks sites such as hugging face, and mirrors_only lets fetchloom ask its mirrors alone",
        ),
    ] {
        let output = run(arguments)?;
        assert_eq!(output.status.code(), Some(10), "{arguments:?}");
        let document = json(&output)?;
        let error = &document["errors"][0];
        assert_eq!(error["kind"], "network.refused", "{arguments:?}");
        assert_eq!(error["message"], said, "{arguments:?}");
        assert_eq!(document["work"]["requests"], 0, "{arguments:?}");
    }
    // without the zip's tree on the mirror or its files in place, a fresh cache wants the zip
    // itself, which no mirror holds
    fs::remove_dir_all(root.join("trees"))?;
    crate::support::delete_folder(&folder.join("data").join("dataset"))?;
    let output = sandbox
        .command_in(&folder, &["--json", "sync", "--locked"])
        .env("FETCHLOOM_CACHE", sandbox.folder("fresh-cache")?)
        .env("FETCHLOOM_MIRRORS", &root)
        .env("FETCHLOOM_MIRRORS_ONLY", "1")
        .output()?;
    assert_eq!(output.status.code(), Some(10), "{}", text(&output.stderr)?);
    let error = &json(&output)?["errors"][0];
    assert_eq!(
        error["details"][0],
        format!("dataset/dataset.zip: not there on {}", root.display())
    );
    let output = run(&["--json", "auth"])?;
    ok(&output)?;
    assert_eq!(json(&output)?["work"]["requests"], 0, "no key was checked");
    assert_eq!(source.requests().len(), asked, "no source was asked");
    assert_eq!(
        catalogs.requests(),
        Vec::<String>::new(),
        "no site was asked"
    );
    Ok(())
}

/// the link is refused before any request as having no SHA-256 yet, so no mirror can be asked.
#[test]
fn a_new_link_in_mirror_only_mode_is_not_called_a_pinned_file() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let root = sandbox.folder("mirror")?;
    mirror_of(&sandbox, &root)?;
    let asked = source.requests().len();
    let link = format!("{}/files/iris.csv", source.url);
    let output = sandbox
        .command(&["--json", "add", &link, "--as", "iris2"])
        .env("FETCHLOOM_MIRRORS", &root)
        .env("FETCHLOOM_MIRRORS_ONLY", "1")
        .output()?;
    assert_eq!(output.status.code(), Some(10), "{}", text(&output.stderr)?);
    let document = json(&output)?;
    let error = &document["errors"][0];
    assert_eq!(error["kind"], "network.refused");
    assert_eq!(
        error["message"],
        "1 new file has no SHA-256 yet, so only its source can give it, and mirrors_only lets fetchloom ask its mirrors alone"
    );
    assert_eq!(
        error["details"],
        serde_json::json!(["iris2/iris.csv: new, so no mirror can be asked for it"])
    );
    assert_eq!(
        error["help"],
        "pin it on a machine that may ask its source, then push it to a mirror, or unset FETCHLOOM_MIRRORS_ONLY to ask sources too"
    );
    assert_eq!(document["work"]["requests"], 0);
    assert_eq!(source.requests().len(), asked);
    assert!(!fs::read_to_string(sandbox.work().join("data.toml"))?.contains("iris2"));
    Ok(())
}

/// the mirror's copy is taken before the link is read, so a link no machine can follow, as an
/// import's, does not stop it.
#[test]
fn an_archive_from_a_mirror_needs_no_link_of_its_own() -> Result {
    let sandbox = Sandbox::new()?;
    let source = project(&sandbox)?;
    let root = sandbox.folder("mirror")?;
    mirror_of(&sandbox, &root)?;
    fs::remove_dir_all(root.join("trees"))?;
    let zip = fs::read(crate::support::workspace().join("tests/fixtures/archives/python.zip"))?;
    let hex = sha256_hex(&zip);
    fs::create_dir_all(root.join("objects").join(&hex[..2]))?;
    fs::write(root.join("objects").join(&hex[..2]).join(&hex[2..]), &zip)?;
    let (folder, cache) = cold(&sandbox, "cold")?;
    let lock = fs::read_to_string(folder.join("data.lock"))?;
    let link = format!("{}/files/dataset.zip", source.url);
    assert!(lock.contains(&link), "{lock}");
    fs::write(folder.join("data.lock"), lock.replace(&link, "not a link"))?;
    let asked = source.requests().len();
    let output = sandbox
        .command_in(&folder, &["sync", "--locked", "--mirror"])
        .arg(&root)
        .env("FETCHLOOM_CACHE", &cache)
        .output()?;
    ok(&output)?;
    holds_the_project(&folder)?;
    assert_eq!(source.requests().len(), asked);
    Ok(())
}

/// the tree is kept under the key its parts give, so a clone gets the files one by one, never
/// the parts.
#[test]
fn a_split_archive_comes_from_a_mirror_by_its_tree() -> Result {
    let sandbox = Sandbox::new()?;
    let zip = fs::read(crate::support::workspace().join("tests/fixtures/archives/python.zip"))?;
    let scans = sandbox.folder("scans")?;
    let (first, second) = zip.split_at(zip.len() / 2);
    fs::write(scans.join("dataset.zip.001"), first)?;
    fs::write(scans.join("dataset.zip.002"), second)?;
    ok(&sandbox.run(&["add", "../scans", "--as", "dataset"])?)?;
    let root = sandbox.folder("mirror")?;
    mirror_of(&sandbox, &root)?;
    let (folder, cache) = cold(&sandbox, "cold")?;
    let output = sandbox
        .command_in(&folder, &["--json", "sync", "--mirror"])
        .arg(&root)
        .env("FETCHLOOM_CACHE", &cache)
        .output()?;
    ok(&output)?;
    for (path, bytes) in MEMBERS {
        let placed = folder.join("data/dataset").join(path);
        assert_eq!(fs::read(placed)?, bytes, "{path}");
    }
    let document = json(&output)?;
    assert_eq!(document["work"]["requests"], 0);
    assert_eq!(
        document["work"]["mirror_objects"], 5,
        "the files, not the parts"
    );
    Ok(())
}

/// the commit the hugging face mirror tests pin.
#[cfg(debug_assertions)]
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

/// the hub's answers about the dataset `lab/<name>` and its one file `rows.csv`, at paths below
/// `prefix`, as a mirror of huggingface.co serves them. `gated` makes its terms need accepting,
/// which the hub's auth check then refuses.
#[cfg(debug_assertions)]
fn hub_answers(prefix: &str, name: &str, gated: bool) -> Vec<(String, Vec<crate::support::Part>)> {
    let answer = |status: &str, body: serde_json::Value| {
        reply(
            status,
            &[("Content-Type", "application/json")],
            body.to_string().as_bytes(),
        )
    };
    let mut info = serde_json::json!({"id": format!("lab/{name}"), "sha": COMMIT, "tags": [], "private": false});
    if gated {
        info["gated"] = "auto".into();
    }
    vec![
        (
            format!(
                "{prefix}/api/datasets/lab/{name}/revision/main?expand=sha&expand=gated&expand=private&expand=tags&expand=cardData"
            ),
            answer("200 OK", info),
        ),
        (
            format!("{prefix}/api/datasets/lab/{name}/auth-check"),
            answer(
                "403 Forbidden",
                serde_json::json!({"error": "Access to dataset is restricted."}),
            ),
        ),
        (
            format!("{prefix}/api/datasets/lab/{name}/tree/{COMMIT}?recursive=true"),
            answer(
                "200 OK",
                serde_json::json!([{"type": "file", "oid": "1", "size": IRIS.len(), "path": "rows.csv"}]),
            ),
        ),
        (
            format!("{prefix}/datasets/lab/{name}/resolve/{COMMIT}/rows.csv"),
            file(IRIS, "\"r\""),
        ),
    ]
}

/// with `HF_ENDPOINT` every request goes to the mirror, hugging face's token stays home, and
/// data.lock holds the huggingface.co links a run without it writes, which a teammate without the
/// variable syncs from huggingface.co.
#[cfg(debug_assertions)]
#[test]
fn a_hugging_face_mirror_gets_every_request_and_the_lock_keeps_hub_links() -> Result {
    let sandbox = Sandbox::new()?;
    let mirror = Routes::start(hub_answers("", "rows", false))?;
    // what huggingface.co itself would get: the api, and the files on hosts of their own
    let hub = Routes::start(hub_answers("", "rows", false))?;
    let hosts = Routes::start(hub_answers("/huggingface.co", "rows", false))?;
    let run = |folder: &Path, args: &[&str], endpoint: Option<&str>| {
        let mut command = sandbox.command_in(folder, args);
        command
            .env("FETCHLOOM_TEST_HF_API", &hub.url)
            .env("FETCHLOOM_TEST_HOSTS", &hosts.url)
            .env("HF_TOKEN", "hf_FAKEfakeFAKEfakeFAKEfake1234");
        if let Some(endpoint) = endpoint {
            command.env("HF_ENDPOINT", endpoint);
        }
        command.output()
    };
    ok(&run(
        &sandbox.work(),
        &["add", "hf:datasets/lab/rows"],
        Some(&mirror.url),
    )?)?;
    assert_eq!(hub.targets(), Vec::<String>::new());
    assert_eq!(hosts.targets(), Vec::<String>::new());
    let asked = mirror.targets();
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert!(
        asked.contains(&format!("/datasets/lab/rows/resolve/{COMMIT}/rows.csv")),
        "{asked:?}"
    );
    let heads = mirror.requests();
    assert!(
        !heads.iter().any(|head| head.contains("authorization")),
        "{heads:?}"
    );
    let lock = fs::read_to_string(sandbox.work().join("data.lock"))?;
    assert!(
        lock.contains(&format!(
            "https://huggingface.co/datasets/lab/rows/resolve/{COMMIT}/rows.csv"
        )),
        "{lock}"
    );
    assert!(!lock.contains("127.0.0.1"), "{lock}");
    let plain = sandbox.folder("plain")?;
    ok(&run(&plain, &["add", "hf:datasets/lab/rows"], None)?)?;
    let pinned = |lock: &str| -> Vec<String> {
        lock.lines()
            .filter(|line| !line.starts_with("locked = "))
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(
        pinned(&fs::read_to_string(plain.join("data.lock"))?),
        pinned(&lock)
    );
    // the teammate: the same lock, a cache of their own and no variable
    let teammate = sandbox.folder("teammate")?;
    for name in ["data.toml", "data.lock"] {
        fs::copy(sandbox.work().join(name), teammate.join(name))?;
    }
    let before = hosts.targets().len();
    let synced = sandbox
        .command_in(&teammate, &["sync"])
        .env("FETCHLOOM_TEST_HOSTS", &hosts.url)
        .env("FETCHLOOM_CACHE", sandbox.folder("teammate-cache")?)
        .output()?;
    ok(&synced)?;
    assert_eq!(fs::read(teammate.join("data/rows/rows.csv"))?, IRIS);
    assert_eq!(
        hosts.targets()[before..],
        [format!(
            "/huggingface.co/datasets/lab/rows/resolve/{COMMIT}/rows.csv"
        )]
    );
    Ok(())
}

/// a gated dataset through a mirror names how the mirror gets a hugging face token, and that
/// saving one for its host gives that host the token; over plain http, that no key goes there.
#[cfg(debug_assertions)]
#[test]
fn a_gated_dataset_through_a_mirror_names_the_mirrors_sign_in() -> Result {
    let sandbox = Sandbox::new()?;
    let local = Routes::start(hub_answers("", "gated", true))?;
    let named = Routes::start(hub_answers("/hf-mirror.example", "gated", true))?;
    for (endpoint, help) in [
        (
            "https://hf-mirror.example",
            "help: accept the terms at https://huggingface.co/datasets/lab/gated while signed in to hugging face. hf-mirror.example, the mirror HF_ENDPOINT names, wants a hugging face token for it, and fetchloom never sends hugging face's own token to a mirror. saving one with `fetchloom auth login hf-mirror.example --token` gives that host the token\n".to_owned(),
        ),
        (
            local.url.as_str(),
            format!(
                "help: accept the terms at https://huggingface.co/datasets/lab/gated while signed in to hugging face. HF_ENDPOINT sends requests to {} over plain http, where no key ever goes: set HF_ENDPOINT to an https mirror, or unset it to ask huggingface.co\n",
                local.url.trim_start_matches("http://")
            ),
        ),
    ] {
        let output = sandbox
            .command(&["add", "hf:datasets/lab/gated"])
            .env("HF_ENDPOINT", endpoint)
            .env("FETCHLOOM_TEST_HOSTS", &named.url)
            .env("HF_TOKEN", "hf_FAKEfakeFAKEfakeFAKEfake1234")
            .output()?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(40), "{stderr}");
        assert!(
            stderr.contains("error: hf:datasets/lab/gated requires permission to download its files\n"),
            "{stderr}"
        );
        assert!(stderr.contains(&help), "{stderr}");
    }
    for heads in [local.requests(), named.requests()] {
        assert_ne!(heads, Vec::<String>::new());
        assert!(
            !heads.iter().any(|head| head.contains("authorization")),
            "{heads:?}"
        );
    }
    Ok(())
}

/// in mirror-only mode the hugging face mirror a person set is one of their mirrors: add and lock
/// go through it, and nothing else is asked.
#[cfg(debug_assertions)]
#[test]
fn mirror_only_mode_asks_the_hugging_face_mirror() -> Result {
    let sandbox = Sandbox::new()?;
    let mirror = Routes::start(hub_answers("", "rows", false))?;
    let elsewhere = Routes::start(Vec::new())?;
    let run = |args: &[&str]| {
        sandbox
            .command(args)
            .env("HF_ENDPOINT", &mirror.url)
            .env("FETCHLOOM_MIRRORS_ONLY", "1")
            .env("FETCHLOOM_TEST_HF_API", &elsewhere.url)
            .env("FETCHLOOM_TEST_HOSTS", &elsewhere.url)
            .output()
    };
    ok(&run(&["add", "hf:datasets/lab/rows"])?)?;
    assert_eq!(fs::read(sandbox.work().join("data/rows/rows.csv"))?, IRIS);
    fs::remove_file(sandbox.work().join("data.lock"))?;
    ok(&run(&["lock"])?)?;
    assert!(fs::read_to_string(sandbox.work().join("data.lock"))?.contains("lab/rows"));
    let refused = run(&["add", "https://data.example.org/rows.csv"])?;
    assert_eq!(
        refused.status.code(),
        Some(10),
        "{}",
        text(&refused.stderr)?
    );
    assert_eq!(elsewhere.targets(), Vec::<String>::new());
    Ok(())
}
