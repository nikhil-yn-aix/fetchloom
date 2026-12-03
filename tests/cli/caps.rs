//! resource caps and the other settings, read from the environment and the settings file.

use std::path::PathBuf;

use crate::support::{
    Part, Result, Routes, Sandbox, Server, file, json, kinds, reply, sha256_hex, text, warning,
};

/// where fetchloom looks for its settings file in `sandbox`, which gives it `home` as the home
/// and application data folder.
fn settings_file(sandbox: &Sandbox) -> Result<PathBuf> {
    let home = sandbox.folder("home")?;
    let folder = if cfg!(windows) {
        home.join("fetchloom")
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support/fetchloom")
    } else {
        home.join(".config/fetchloom")
    };
    std::fs::create_dir_all(&folder)?;
    Ok(folder.join("settings.toml"))
}

/// the entry `fetchloom settings --json` reports for `name`.
pub(crate) fn shown<'a>(document: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    document["result"]["settings"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|setting| setting["name"] == name)
        .unwrap_or(&serde_json::Value::Null)
}

#[test]
fn settings_show_each_value_and_where_it_came_from() -> Result {
    let sandbox = Sandbox::new()?;
    let path = settings_file(&sandbox)?;
    std::fs::write(
        &path,
        "host_jobs = 6\ntimeout = 90\ncache = \"shared-cache\"\n",
    )?;
    let document = json(
        &sandbox
            .command(&["--json", "settings"])
            .env_remove("FETCHLOOM_CACHE")
            .env("FETCHLOOM_JOBS", "12")
            .output()?,
    )?;
    assert_eq!(document["status"], "ok");
    let cache = path.with_file_name("shared-cache");
    for (name, value, origin) in [
        ("jobs", serde_json::json!(12), "environment"),
        ("host_jobs", serde_json::json!(6), "file"),
        ("timeout", serde_json::json!(90), "file"),
        ("retries", serde_json::json!(4), "default"),
        ("ask_above", serde_json::json!(10_u64 << 30), "default"),
        (
            "cache",
            serde_json::json!(cache.display().to_string()),
            "file",
        ),
    ] {
        let setting = shown(&document, name);
        assert_eq!(setting["value"], value, "{name}");
        assert_eq!(setting["origins"], serde_json::json!([origin]), "{name}");
    }
    assert_eq!(
        shown(&document, "host_jobs")["variable"],
        "FETCHLOOM_HOST_JOBS"
    );
    assert_eq!(
        document["result"]["file"]["path"],
        path.display().to_string()
    );
    assert_eq!(document["result"]["file"]["found"], true);
    // the cache the file names is the one every command uses
    std::fs::create_dir_all(&cache)?;
    let info = json(
        &sandbox
            .command(&["--json", "cache"])
            .env_remove("FETCHLOOM_CACHE")
            .output()?,
    )?;
    assert_eq!(info["result"]["path"], cache.display().to_string());
    let table = sandbox.run(&["settings"])?;
    assert!(table.status.success());
    let stdout = text(&table.stdout)?;
    let row = stdout
        .lines()
        .find(|line| line.starts_with("host_jobs"))
        .ok_or("no host_jobs row")?;
    assert!(
        row.contains(" 6 ")
            && row.contains("settings file")
            && row.ends_with("FETCHLOOM_HOST_JOBS"),
        "{row}"
    );
    // the screen a person opens to change a setting says how
    assert!(
        text(&table.stderr)?.contains("`fetchloom settings set <key> <value>` saves a setting"),
        "{}",
        text(&table.stderr)?
    );
    Ok(())
}

/// a cache as fetchloom lays one out, in the sandbox's old-cache folder: 13 bytes a project's
/// data/ links to, and 11 no other name holds.
fn old_cache(sandbox: &Sandbox) -> Result<PathBuf> {
    let old = sandbox.folder("old-cache")?;
    for (bytes, linked) in [(&b"kept in data/"[..], true), (&b"only cached"[..], false)] {
        let hex = sha256_hex(bytes);
        let object = old.join("objects").join(&hex[..2]).join(&hex[2..]);
        std::fs::create_dir_all(object.parent().ok_or("no fan folder")?)?;
        std::fs::write(&object, bytes)?;
        if linked {
            std::fs::hard_link(&object, sandbox.work().join("linked.csv"))?;
        }
    }
    std::fs::create_dir_all(old.join("partial"))?;
    std::fs::write(
        old.join("CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55\n# a cache made by fetchloom. backup tools can skip this folder.\n",
    )?;
    Ok(old)
}

/// `settings set cache <folder>` with the settings file at `path` holding `before` as its cache:
/// its stderr, once it saved.
fn moved(sandbox: &Sandbox, path: &std::path::Path, before: &str, folder: &str) -> Result<String> {
    std::fs::write(path, format!("cache = '{before}'\n"))?;
    let moved = sandbox
        .command(&["settings", "set", "cache", folder])
        .env_remove("FETCHLOOM_CACHE")
        .output()?;
    let stderr = text(&moved.stderr)?;
    assert_eq!(moved.status.code(), Some(0), "{stderr}");
    Ok(stderr)
}

/// moving the cache says the one before keeps what it cached and what deleting it frees, which a
/// project's link to a cached file keeps; a folder of a person's own files, which the setting
/// named by mistake, was never a cache and gets no such word.
#[test]
fn a_moved_cache_says_what_deleting_the_old_one_frees() -> Result {
    let sandbox = Sandbox::new()?;
    let path = settings_file(&sandbox)?;
    let old = old_cache(&sandbox)?;
    let documents = sandbox.folder("documents")?;
    std::fs::write(documents.join("thesis.tex"), b"mine\n")?;
    let new = sandbox.folder("place")?.join("new-cache");
    for (before, told) in [
        (
            &old,
            Some(format!(
                "hint: {} keeps the 24 B it cached, since fetchloom moves no cache; 13 B of it is linked outside the cache too, so deleting it frees up to 11 B, and the data/ folders placed from it keep working without it\n",
                old.display()
            )),
        ),
        (&documents, None),
    ] {
        let stderr = moved(
            &sandbox,
            &path,
            &before.display().to_string(),
            &new.display().to_string(),
        )?;
        match told {
            Some(told) => assert!(stderr.contains(&told), "{stderr}"),
            None => assert!(!stderr.contains("keeps"), "{stderr}"),
        }
    }
    Ok(())
}

/// another spelling of the cache in use, through `x/..`, a link to it or, on windows, other
/// letter case, moves nothing, so deleting it is never offered; a cache holding the only copy of
/// bytes imported from files says deleting it would lose them, as gc and remove ask first.
#[test]
fn a_cache_in_use_or_holding_imports_is_never_called_free_to_delete() -> Result {
    let sandbox = Sandbox::new()?;
    let path = settings_file(&sandbox)?;
    let old = old_cache(&sandbox)?;
    std::fs::create_dir(old.join("x"))?;
    let shown = old.display().to_string();
    let mut spellings = vec![old.join("x").join("..").display().to_string()];
    #[cfg(unix)]
    {
        let link = sandbox.folder("place")?.join("link");
        std::os::unix::fs::symlink(&old, &link)?;
        spellings.push(link.display().to_string());
    }
    #[cfg(windows)]
    spellings.push(shown.to_uppercase());
    for spelled in spellings {
        let stderr = moved(&sandbox, &path, &shown, &spelled)?;
        assert!(!stderr.contains("keeps"), "{spelled}: {stderr}");
    }
    // the 11 bytes no other name holds were imported from files
    let list = format!("{}\n", sha256_hex(b"only cached"));
    std::fs::create_dir_all(old.join("imported"))?;
    std::fs::write(old.join("imported").join(sha256_hex(list.as_bytes())), list)?;
    let new = sandbox.folder("place")?.join("new-cache");
    let stderr = moved(&sandbox, &path, &shown, &new.display().to_string())?;
    assert!(
        stderr.contains(&format!(
            "hint: {shown} keeps the 24 B it cached, since fetchloom moves no cache; 11 B of it was imported from files, which no source gives back, so deleting it would lose those bytes unless a data/ folder holds a copy: move it to {} instead, before a run makes a new cache there\n",
            new.display()
        )),
        "{stderr}"
    );
    Ok(())
}

/// a relative cache folder in a settings file reached through a link, as from a folder of
/// dotfiles, is taken from the link's folder, as every run takes it, so the cache runs used is
/// the one told about.
#[cfg(unix)]
#[test]
fn a_relative_cache_in_a_linked_settings_file_is_the_one_runs_used() -> Result {
    let sandbox = Sandbox::new()?;
    let path = settings_file(&sandbox)?;
    let dotfiles = sandbox.folder("dotfiles")?;
    std::fs::write(dotfiles.join("settings.toml"), "")?;
    std::os::unix::fs::symlink(dotfiles.join("settings.toml"), &path)?;
    let folder = path.parent().ok_or("no settings folder")?;
    let old = old_cache(&sandbox)?;
    std::fs::rename(&old, folder.join("cache"))?;
    let new = sandbox.folder("place")?.join("new-cache");
    let stderr = moved(&sandbox, &path, "cache", &new.display().to_string())?;
    // shown from the home folder, as ~/.config/fetchloom/cache on linux
    assert!(
        stderr.contains("fetchloom/cache keeps the 24 B it cached"),
        "{stderr}"
    );
    Ok(())
}

/// `settings set cache` refuses a folder every run would refuse, as a home of a person's own
/// files or a folder under a file, and saves nothing; an empty folder is taken.
#[test]
fn a_cache_folder_runs_refuse_is_not_saved() -> Result {
    let sandbox = Sandbox::new()?;
    let path = settings_file(&sandbox)?;
    let documents = sandbox.folder("documents")?;
    std::fs::write(documents.join("thesis.tex"), b"mine\n")?;
    let blocker = sandbox.folder("place")?.join("blocker");
    std::fs::write(&blocker, b"a file\n")?;
    let other = "it holds other files and is not a fetchloom cache";
    let inside = "choose an empty folder or a new one, as in `fetchloom settings set cache ";
    for (given, why, help) in [
        ("~".to_owned(), other.to_owned(), inside),
        (documents.display().to_string(), other.to_owned(), inside),
        (
            blocker.join("cache").display().to_string(),
            format!("{} is a file, not a folder", blocker.display()),
            "choose an empty folder or a new one with `fetchloom settings set cache <folder>`\n",
        ),
    ] {
        let set = sandbox
            .command(&["settings", "set", "cache", &given])
            .env_remove("FETCHLOOM_CACHE")
            .output()?;
        let stderr = text(&set.stderr)?;
        assert_eq!(set.status.code(), Some(2), "{stderr}");
        assert!(
            stderr.contains(&why) && stderr.contains("nothing was saved") && stderr.contains(help),
            "{stderr}"
        );
        assert_eq!(
            help == inside,
            stderr.contains("fetchloom-cache"),
            "{stderr}"
        );
        assert!(!path.exists(), "{stderr}");
    }
    // a cache whose tag a cleaner took is still plainly a cache, which the setting may name
    let tagless = sandbox.folder("tagless")?;
    sandbox.make_cache(&tagless)?;
    std::fs::remove_file(tagless.join("CACHEDIR.TAG"))?;
    let set = sandbox
        .command(&["settings", "set", "cache", &tagless.display().to_string()])
        .env_remove("FETCHLOOM_CACHE")
        .output()?;
    assert_eq!(set.status.code(), Some(0), "{}", text(&set.stderr)?);
    let empty = sandbox.folder("empty")?;
    let set = sandbox
        .command(&["settings", "set", "cache", &empty.display().to_string()])
        .env_remove("FETCHLOOM_CACHE")
        .output()?;
    assert_eq!(set.status.code(), Some(0), "{}", text(&set.stderr)?);
    Ok(())
}

/// a debug build takes the machine from `FETCHLOOM_TEST_PROCESSORS`, `FETCHLOOM_TEST_ROOM` and
/// `FETCHLOOM_TEST_OPEN_FILES`, so a docs example prints the same anywhere: `settings`, the
/// settings sized from the machine, and what `-v` says a run spends.
#[test]
fn settings_show_the_machine_a_debug_build_is_given() -> Result {
    let sandbox = Sandbox::new()?;
    std::fs::write(sandbox.work().join("data.toml"), "")?;
    let given = |args: &[&str]| -> Result<std::process::Output> {
        Ok(sandbox
            .command(args)
            .env("FETCHLOOM_TEST_PROCESSORS", "3")
            .env("FETCHLOOM_TEST_ROOM", (8_u64 << 30).to_string())
            .env("FETCHLOOM_TEST_OPEN_FILES", "1048576")
            .output()?)
    };
    let table = given(&["settings"])?;
    assert!(table.status.success());
    let told = text(&table.stderr)?;
    assert!(
        told.contains(
            "    Machine 3 processors \u{b7} 8.0 GiB of memory available \u{b7} 1,048,576 open files at most\n"
        ),
        "{told}"
    );
    let document = json(&given(&["--json", "settings"])?)?;
    assert_eq!(
        document["result"]["machine"],
        serde_json::json!({"processors": 3, "memory": 8_u64 << 30, "open_files": 1_048_576})
    );
    assert_eq!(shown(&document, "memory")["value"], 2_u64 << 30);
    let synced = given(&["-v", "sync"])?;
    let spent = text(&synced.stderr)?;
    assert!(
        spent.contains("3 local workers, 2.0 GiB for buffers, 2 hash lanes\n")
            && !spent.contains("this run may use"),
        "{spent}"
    );
    Ok(())
}

/// a run whose open-file limit lets fewer downloads run at once than its `jobs`, hosts and files
/// would says once why it takes longer, in `--json` as `download.open_files`; a run whose limit
/// lets them all run, or whose `host_jobs` holds them back anyway, says nothing of it.
#[cfg(debug_assertions)]
#[test]
fn a_low_open_file_limit_says_once_why_downloads_take_longer() -> Result {
    let said = "the limit of 20 open files lets 1 download run at a time rather than 4, so downloading takes longer";
    let help = if cfg!(target_os = "macos") {
        "the hard limit on open files (`ulimit -Hn`) is 20; raise it in the system's settings, such as `launchctl limit maxfiles`"
    } else {
        "the hard limit on open files (`ulimit -Hn`) is 20; raise it in the system's settings, such as limits.conf or systemd's LimitNOFILE"
    };
    let routes = Routes::start(
        (0..4)
            .map(|index| {
                let body = format!("{index}\n");
                (
                    format!("/f/{index}.csv"),
                    file(body.as_bytes(), &format!("\"{index}\"")),
                )
            })
            .collect(),
    )?;
    let added = |open: &str, host_jobs: &str, args: &[&str]| -> Result<std::process::Output> {
        let sandbox = Sandbox::new()?;
        sandbox.allow(&routes.url);
        let links: Vec<String> = (0..4)
            .map(|index| format!("{}/f/{index}.csv", routes.url))
            .collect();
        std::fs::write(sandbox.work().join("files.txt"), links.join("\n"))?;
        let output = sandbox
            .command(args)
            .env("FETCHLOOM_JOBS", "8")
            .env("FETCHLOOM_HOST_JOBS", host_jobs)
            .env("FETCHLOOM_TEST_OPEN_FILES", open)
            .output()?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
        Ok(output)
    };
    let add = ["add", "list:files.txt"];
    let told = text(&added("20", "4", &add)?.stderr)?;
    assert_eq!(told.matches(said).count(), 1, "{told}");
    assert!(told.contains(help), "{told}");
    let document = json(&added("20", "4", &["--json", "add", "list:files.txt"])?)?;
    let slowed = kinds(&document)
        .into_iter()
        .filter(|kind| *kind == "download.open_files")
        .count();
    assert_eq!(slowed, 1, "{document}");
    let warned = warning(&document, "download.open_files");
    assert_eq!(warned["message"], said);
    assert_eq!(warned["help"], help);
    let roomy = json(&added(
        "1048576",
        "4",
        &["--json", "add", "list:files.txt"],
    )?)?;
    assert!(!kinds(&roomy).contains(&"download.open_files"), "{roomy}");
    // one transfer at a time from the one host runs the same under any limit
    let single = json(&added("20", "1", &["--json", "add", "list:files.txt"])?)?;
    assert!(!kinds(&single).contains(&"download.open_files"), "{single}");
    Ok(())
}

/// a real limit on open files, set for the child alone, only slows a get of twelve links whose
/// bytes the cache holds, as the warning says; the cache's own files, which the run keeps open,
/// were what ran it out at 32. under the least limit a run is refused at once, before any request
/// and with the limit's help, where 6 once stopped it on a panic.
#[cfg(target_os = "linux")]
#[test]
fn a_low_open_file_limit_only_slows_a_warm_get_and_a_lower_one_is_refused_at_once() -> Result {
    let routes = Routes::start(
        (0..12)
            .map(|index| {
                let body = format!("{index}\n");
                (
                    format!("/f/{index}.csv"),
                    file(body.as_bytes(), &format!("\"{index}\"")),
                )
            })
            .collect(),
    )?;
    let sandbox = Sandbox::new()?;
    sandbox.allow(&routes.url);
    let links: Vec<String> = (0..12)
        .map(|index| format!("{}/f/{index}.csv", routes.url))
        .collect();
    let get = |folder: &'static str| -> Vec<&str> {
        let mut args = vec!["get"];
        args.extend(links.iter().map(String::as_str));
        args.extend(["--dir", folder]);
        args
    };
    let warm = sandbox.run(&get("warm"))?;
    assert_eq!(warm.status.code(), Some(0), "{}", text(&warm.stderr)?);
    let slow = sandbox
        .command(&get("out"))
        .env("FETCHLOOM_JOBS", "8")
        .env("FETCHLOOM_HOST_JOBS", "4")
        .with_open_files(24)
        .output()?;
    let stderr = text(&slow.stderr)?;
    assert_eq!(slow.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains("lets 2 downloads run at a time rather than 4"),
        "{stderr}"
    );
    for index in 0..12 {
        let placed = sandbox.work().join(format!("out/{index}/{index}.csv"));
        assert_eq!(std::fs::read_to_string(placed)?, format!("{index}\n"));
    }
    let before = routes.requests().len();
    for limit in [6, 12, 19] {
        let refused = sandbox
            .command(&get("refused"))
            .with_open_files(limit)
            .output()?;
        let stderr = text(&refused.stderr)?;
        assert_eq!(refused.status.code(), Some(50), "{limit}: {stderr}");
        assert!(
            stderr.contains(&format!(
                "error: fetchloom needs 20 open files and this shell allows {limit}"
            )),
            "{stderr}"
        );
        assert!(
            stderr.contains("the hard limit on open files (`ulimit -Hn`) is too low"),
            "{stderr}"
        );
    }
    assert_eq!(
        routes.requests().len(),
        before,
        "a refused run asks nothing"
    );
    assert!(!sandbox.work().join("refused").exists());
    Ok(())
}

/// each knob lean sets shows `resources` as its origin, but `most_files` is not sized from lean's
/// memory, and a knob set by name keeps its own value.
#[test]
fn settings_show_what_a_resources_level_derives() -> Result {
    let sandbox = Sandbox::new()?;
    let settings = |pairs: &[(&str, &str)]| -> Result<serde_json::Value> {
        let mut command = sandbox.command(&["--json", "settings"]);
        command.envs(pairs.iter().copied());
        let document = json(&command.output()?)?;
        assert_eq!(document["status"], "ok", "{document}");
        Ok(document)
    };
    let lean = settings(&[("FETCHLOOM_RESOURCES", "lean")])?;
    let resources = shown(&lean, "resources");
    assert_eq!(resources["value"], "lean");
    assert_eq!(resources["origins"], serde_json::json!(["environment"]));
    assert_eq!(resources["variable"], "FETCHLOOM_RESOURCES");
    let processors = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    for (name, value) in [
        ("jobs", serde_json::json!(2)),
        ("host_jobs", serde_json::json!(2)),
        ("memory", serde_json::json!(128_u64 << 20)),
        ("threads", serde_json::json!(processors.min(2))),
    ] {
        assert_eq!(shown(&lean, name)["value"], value, "{name}");
        assert_eq!(
            shown(&lean, name)["origins"],
            serde_json::json!(["resources"]),
            "{name}"
        );
    }
    let default = settings(&[])?;
    assert_eq!(shown(&default, "resources")["value"], "default");
    // each run sizes most_files from the memory free at that moment, so two runs can differ;
    // sized from lean's 128 MiB it would be the floor of 100,000
    let most_files = shown(&lean, "most_files");
    assert_eq!(
        most_files["origins"],
        shown(&default, "most_files")["origins"]
    );
    assert_ne!(most_files["value"], 100_000, "{most_files}");
    let named = settings(&[("FETCHLOOM_RESOURCES", "lean"), ("FETCHLOOM_JOBS", "5")])?;
    assert_eq!(shown(&named, "jobs")["value"], 5);
    assert_eq!(
        shown(&named, "jobs")["origins"],
        serde_json::json!(["environment"])
    );
    Ok(())
}

/// each amount not at fetchloom's own default names what set it; without `-v` the line stays out.
#[test]
fn a_verbose_run_says_what_it_spends_and_why() -> Result {
    let sandbox = Sandbox::new()?;
    std::fs::write(sandbox.work().join("data.toml"), "")?;
    let named = [
        ("FETCHLOOM_JOBS", "3"),
        ("FETCHLOOM_HOST_JOBS", "5"),
        ("FETCHLOOM_THREADS", "1"),
        ("FETCHLOOM_MEMORY", "64M"),
    ];
    let output = sandbox.command(&["-v", "sync"]).envs(named).output()?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    // one worker is what FETCHLOOM_THREADS holds it to on a machine of more processors
    let processors = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let held = if processors > 1 {
        [
            "local workers: FETCHLOOM_THREADS\n",
            "hash lanes: FETCHLOOM_THREADS\n",
        ]
    } else {
        ["", "hash lanes: one processor\n"]
    };
    for line in [
        "Resources default: 3 downloads at once, 3 to one host, 1 local worker, 64.0 MiB for buffers, 1 hash lane\n",
        "downloads: FETCHLOOM_JOBS\n",
        "to one host: no more than the downloads at once\n",
        "buffers: FETCHLOOM_MEMORY\n",
    ]
    .into_iter()
    .chain(held)
    {
        assert!(stderr.contains(line), "{line}{stderr}");
    }
    let quiet = sandbox.command(&["sync"]).envs(named).output()?;
    assert!(!text(&quiet.stderr)?.contains("Resources"));
    Ok(())
}

/// the kernel would otherwise end the run partway, with no word of why.
#[test]
fn a_project_too_big_for_its_container_is_refused_before_it_is_read() -> Result {
    let sandbox = Sandbox::new()?;
    let folder = sandbox.folder("parts")?;
    for name in ["a.csv", "b.csv", "c.csv"] {
        std::fs::write(folder.join(name), name)?;
    }
    let added = sandbox.run(&["add", "../parts"])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let small = sandbox
        .command(&["--json", "status"])
        .env("FETCHLOOM_TEST_ROOM", (1_u64 << 20).to_string())
        .output()?;
    let document = json(&small)?;
    assert_eq!(small.status.code(), Some(50), "{document}");
    let error = &document["errors"][0];
    assert_eq!(error["kind"], "local.io", "{document}");
    let message = error["message"].as_str().unwrap_or_default();
    assert!(message.contains("3 files"), "{message}");
    assert!(
        message.contains("1.0 MiB this container leaves"),
        "{message}"
    );
    assert!(
        error["help"]
            .as_str()
            .unwrap_or_default()
            .contains("memory limit"),
        "{document}"
    );
    let roomy = sandbox
        .command(&["--json", "status"])
        .env("FETCHLOOM_TEST_ROOM", (1_u64 << 30).to_string())
        .output()?;
    assert_eq!(roomy.status.code(), Some(0), "{}", text(&roomy.stdout)?);
    Ok(())
}

/// in a container, data.toml's read is weighed before it begins, beside what a run holds before
/// it reads a project. one whose read would overrun the room is refused by its size before it is
/// parsed. what the manifest holds once read counts against data.lock's read beside it, so a
/// lock that fits the room alone is refused once the manifest takes its part. it is weighed read
/// line by line, as `add` writes it, and by the parser, which a ref in single quotes takes.
#[test]
fn a_data_toml_too_big_for_its_container_is_refused_before_it_is_read() -> Result {
    let sandbox = Sandbox::new()?;
    let folder = sandbox.folder("parts")?;
    for at in 0..6_000 {
        std::fs::write(folder.join(format!("p{at:04}.csv")), at.to_string())?;
    }
    // importing 6,000 files has taken a windows runner past the two minutes a command gets
    let added = sandbox
        .command(&["add", "../parts"])
        .deadline(std::time::Duration::from_secs(360))
        .output()?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let toml = sandbox.work().join("data.toml");
    let imported = std::fs::read_to_string(&toml)?;
    let with = |count: usize, quote: char| {
        use std::fmt::Write as _;
        let mut text = imported.clone();
        for at in 0..count {
            let _ = write!(
                text,
                "\n[datasets.d{at:05}]\nref = {quote}https://example.org/d{at:05}.csv{quote}\n"
            );
        }
        std::fs::write(&toml, text)
    };
    let base: u64 = if cfg!(target_env = "musl") {
        28 << 20
    } else {
        16 << 20
    };
    let list = |room: u64| {
        sandbox
            .command(&["--json", "list"])
            .env("FETCHLOOM_TEST_ROOM", room.to_string())
            .output()
    };
    let answered = |output: &std::process::Output, case: &str| -> Result {
        assert_eq!(
            output.status.code(),
            Some(0),
            "{case}: {}",
            text(&output.stderr)?
        );
        Ok(())
    };
    let refused = |output: &std::process::Output, says: &str| -> Result {
        let document = json(output)?;
        assert_eq!(output.status.code(), Some(50), "{document}");
        assert_eq!(document["errors"][0]["kind"], "local.io", "{document}");
        assert!(document.to_string().contains(says), "{says}: {document}");
        Ok(())
    };
    // the lock's 6,000 files take 3.9 MB past the base, which these rooms leave it
    for quote in ['"', '\''] {
        // 10,000 datasets take more than 6 MB to read
        with(10_000, quote)?;
        refused(
            &list(base + 6_000_000)?,
            "reading this project's data.toml, which is",
        )?;
        // 1,000 datasets take less than 4.4 MB to read, but hold more than 0.5 MB after
        with(1_000, quote)?;
        let room = base + 4_400_000;
        refused(&list(room)?, "data.toml takes about")?;
        answered(&list(room + (4 << 20))?, "roomy")?;
    }
    Ok(())
}

/// in a room too small for the base alone, data.toml's read is still weighed by itself: a project
/// pinning nothing, whose data.lock has no files to refuse it later, answers with a small data.toml
/// and is refused before it reads one the parser would take more than that room to read.
#[test]
fn a_data_toml_too_big_for_a_room_below_the_base_is_refused() -> Result {
    let sandbox = Sandbox::new()?;
    let toml = sandbox.work().join("data.toml");
    let with = |count: usize| {
        use std::fmt::Write as _;
        let text = (0..count).fold(String::new(), |mut text, at| {
            let _ = write!(
                text,
                "[datasets.d{at:05}]\nref = 'https://example.org/d{at:05}.csv'\n"
            );
            text
        });
        std::fs::write(&toml, text)
    };
    let list = || {
        sandbox
            .command(&["--json", "list"])
            .env("FETCHLOOM_TEST_ROOM", (1_u64 << 20).to_string())
            .output()
    };
    with(10)?;
    let small = list()?;
    assert_eq!(small.status.code(), Some(0), "{}", text(&small.stderr)?);
    with(10_000)?;
    let big = list()?;
    let document = json(&big)?;
    assert_eq!(big.status.code(), Some(50), "{document}");
    assert_eq!(document["errors"][0]["kind"], "local.io", "{document}");
    let message = document["errors"][0]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(
        message.starts_with("reading this project's data.toml, which is "),
        "{message}"
    );
    Ok(())
}

/// `FETCHLOOM_NO_CONFIG` works as `--no-config` does, `settings` says the file was bypassed, and
/// data.toml is still read.
#[test]
fn no_config_bypasses_the_settings_file_for_one_run() -> Result {
    let sandbox = Sandbox::new()?;
    let path = settings_file(&sandbox)?;
    std::fs::write(&path, "jbos = 4\n")?;
    let refused = sandbox.run(&["--json", "settings"])?;
    assert_eq!(refused.status.code(), Some(2), "{}", text(&refused.stdout)?);
    let told = sandbox.run(&["--no-config", "settings"])?;
    let stderr = text(&told.stderr)?;
    assert_eq!(told.status.code(), Some(0), "{stderr}");
    assert!(stderr.contains(" (bypassed by --no-config)\n"), "{stderr}");
    let document = json(
        &sandbox
            .command(&["--json", "settings"])
            .env("FETCHLOOM_NO_CONFIG", "1")
            .output()?,
    )?;
    assert_eq!(document["status"], "ok", "{document}");
    assert_eq!(
        document["result"]["file"]["path"],
        path.display().to_string()
    );
    assert_eq!(document["result"]["file"]["bypassed"], true);
    assert_eq!(
        shown(&document, "jobs")["origins"],
        serde_json::json!(["default"])
    );
    std::fs::write(
        sandbox.work().join("data.toml"),
        "[datasets.iris]\nref = \"zenodo:1\"\nselectt = \"*.csv\"\n",
    )?;
    let project = json(&sandbox.run(&["--json", "--no-config", "status"])?)?;
    assert_eq!(project["errors"][0]["kind"], "project.invalid", "{project}");
    let unread = json(
        &sandbox
            .command(&["--json", "settings"])
            .env("FETCHLOOM_NO_CONFIG", "maybe")
            .output()?,
    )?;
    assert_eq!(
        unread["errors"][0]["message"],
        "FETCHLOOM_NO_CONFIG is \"maybe\", which is not true or false"
    );
    Ok(())
}

/// a settings file `FETCHLOOM_SETTINGS` names, as a lab's for every account, is read in place of
/// the usual one, and `settings` says the usual one is not read, so its values going quiet is no
/// surprise; with no usual file, or when the variable names it, nothing is said.
#[test]
fn settings_says_the_usual_file_is_unread_under_a_named_one() -> Result {
    let sandbox = Sandbox::new()?;
    let usual = settings_file(&sandbox)?;
    let lab = sandbox.folder("lab")?.join("settings.toml");
    std::fs::write(&lab, "jobs = 4\n")?;
    let shown_with = |named: &std::path::Path| -> Result<(String, serde_json::Value)> {
        let told = sandbox
            .command(&["settings"])
            .env("FETCHLOOM_SETTINGS", named)
            .output()?;
        assert_eq!(told.status.code(), Some(0), "{}", text(&told.stderr)?);
        let document = json(
            &sandbox
                .command(&["--json", "settings"])
                .env("FETCHLOOM_SETTINGS", named)
                .output()?,
        )?;
        Ok((text(&told.stderr)?, document))
    };
    let (stderr, document) = shown_with(&lab)?;
    assert!(!stderr.contains("is not read"), "{stderr}");
    assert_eq!(
        document["result"]["file"]["passed_over"],
        serde_json::Value::Null
    );
    std::fs::write(&usual, "timeout = \"2min\"\n")?;
    let (stderr, document) = shown_with(&lab)?;
    assert!(
        stderr.contains(", which FETCHLOOM_SETTINGS names, so ")
            && stderr.contains(" is not read\n"),
        "{stderr}"
    );
    assert_eq!(
        document["result"]["file"]["passed_over"],
        usual.display().to_string()
    );
    assert_eq!(
        shown(&document, "timeout")["origins"],
        serde_json::json!(["default"])
    );
    let (stderr, document) = shown_with(&usual)?;
    assert!(!stderr.contains("is not read"), "{stderr}");
    assert_eq!(
        document["result"]["file"]["passed_over"],
        serde_json::Value::Null
    );
    Ok(())
}

/// a cache or mirror folder `settings set` saves in a git work tree, its top too, as a relative
/// folder given in a project lands, is warned of, since `git add .` there would take what
/// fetchloom writes in it for every project. one an ignore rule keeps out of git, or one outside
/// any repository, is not.
#[test]
fn a_folder_saved_in_a_git_work_tree_is_warned_of() -> Result {
    let sandbox = Sandbox::new()?;
    settings_file(&sandbox)?;
    if crate::merge::ok(&sandbox, &["init", "-q"])?.is_none() {
        return crate::support::skipped("git", "git is not installed");
    }
    std::fs::write(sandbox.work().join(".gitignore"), "/kept/\n")?;
    let outside = sandbox.folder("elsewhere")?;
    let warned = |key: &str, folder: &str| -> Result<Vec<String>> {
        let output = sandbox.run(&["--json", "settings", "set", key, folder])?;
        let document = json(&output)?;
        assert_eq!(output.status.code(), Some(0), "{document}");
        Ok(document["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|warning| warning["kind"] == "git.folder_in_tree")
            .map(|warning| warning["message"].as_str().unwrap_or_default().to_owned())
            .collect())
    };
    let cache = warned("cache", "relative/path")?;
    let [message] = cache.as_slice() else {
        return Err(format!("one warning for the cache, not {cache:?}").into());
    };
    assert!(
        message.starts_with("the cache folder ")
            && message.contains("relative")
            && message.contains(" is in the git repository at "),
        "{message}"
    );
    assert_eq!(warned("push_to", "mirror")?.len(), 1);
    assert_eq!(warned("mirrors", ".")?.len(), 1, "the repository's own top");
    assert_eq!(warned("cache", "kept/cache")?, Vec::<String>::new());
    let elsewhere = outside.join("cache").display().to_string();
    assert_eq!(warned("cache", &elsewhere)?, Vec::<String>::new());
    Ok(())
}

#[test]
fn a_bad_settings_file_stops_commands_but_not_help_or_version() -> Result {
    let sandbox = Sandbox::new()?;
    let path = settings_file(&sandbox)?;
    sandbox.make_cache(&sandbox.cache())?;
    std::fs::write(&path, "job = 3\n")?;
    let output = sandbox.run(&["--json", "cache"])?;
    assert_eq!(output.status.code(), Some(2));
    let document = json(&output)?;
    assert_eq!(document["errors"][0]["kind"], "usage");
    assert_eq!(
        document["errors"][0]["message"],
        format!(
            "the settings file {} has \"job\", which is not a setting",
            path.display()
        )
    );
    assert_eq!(
        document["errors"][0]["help"],
        "did you mean `jobs`? --no-config runs without the settings file"
    );
    for arguments in [
        &["--version"][..],
        &["-v", "--version"],
        &["help"],
        &["--help"],
        &["completions", "bash"],
    ] {
        let output = sandbox.run(arguments)?;
        assert!(output.status.success(), "{arguments:?}");
    }
    std::fs::write(&path, "jobs = 0\n")?;
    let document = json(&sandbox.run(&["--json", "cache"])?)?;
    assert_eq!(
        document["errors"][0]["message"],
        format!(
            "jobs in the settings file {} is \"0\", which is not a number from 1 to 256",
            path.display()
        )
    );
    assert_eq!(
        document["errors"][0]["help"],
        "run `fetchloom settings unset jobs` to use the default of 8, or set it to a number from 1 to 256; --no-config runs without the settings file"
    );
    // the variable wins over the file, so it also works around a bad value there
    let output = sandbox
        .command(&["--json", "cache"])
        .env("FETCHLOOM_JOBS", "2")
        .output()?;
    assert!(output.status.success());
    Ok(())
}

#[test]
fn a_settings_file_named_by_the_variable_must_exist() -> Result {
    let sandbox = Sandbox::new()?;
    let missing = sandbox.work().join("nowhere.toml");
    let output = sandbox
        .command(&["--json", "cache"])
        .env("FETCHLOOM_SETTINGS", &missing)
        .output()?;
    assert_eq!(output.status.code(), Some(2));
    let document = json(&output)?;
    assert_eq!(document["errors"][0]["kind"], "usage");
    assert_eq!(
        document["errors"][0]["message"],
        format!(
            "FETCHLOOM_SETTINGS names {}, which does not exist",
            missing.display()
        )
    );
    let named = sandbox.work().join("fast.toml");
    std::fs::write(&named, "jobs = 32\nhost_jobs = 16\n")?;
    let document = json(
        &sandbox
            .command(&["--json", "settings"])
            .env("FETCHLOOM_SETTINGS", &named)
            .output()?,
    )?;
    assert_eq!(shown(&document, "jobs")["value"], 32);
    assert_eq!(
        shown(&document, "host_jobs")["origins"],
        serde_json::json!(["file"])
    );
    Ok(())
}

/// a bad value in a variable stops the run as a usage error. `settings::tests` holds the words
/// for what the settings read; the rest are read where they act, so their words are held here.
#[test]
fn bad_settings_in_the_environment_are_usage_errors() -> Result {
    let sandbox = Sandbox::new()?;
    let refused = |name: &str, value: &str| -> Result<serde_json::Value> {
        let output = sandbox
            .command(&["--json", "cache"])
            .env(name, value)
            .output()?;
        assert_eq!(output.status.code(), Some(2), "{name}");
        let document = json(&output)?;
        assert_eq!(document["errors"][0]["kind"], "usage", "{name}");
        Ok(document["errors"][0].clone())
    };
    let error = refused("FETCHLOOM_HOST_JOBS", "0")?;
    assert!(
        error["message"]
            .as_str()
            .is_some_and(|said| said.starts_with("FETCHLOOM_HOST_JOBS is \"0\"")),
        "{error}"
    );
    for (name, value, said, help) in [
        (
            "FETCHLOOM_RATE",
            "fast",
            "FETCHLOOM_RATE is \"fast\", which is not a size such as 512M or 4G",
            "unset FETCHLOOM_RATE for no cap, or set it to bytes a second such as 500K or 2.5M",
        ),
        (
            "FETCHLOOM_THREADS",
            "257",
            "FETCHLOOM_THREADS is \"257\", which is not a number from 1 to 256",
            "unset FETCHLOOM_THREADS to use the default worker counts, or set it to a number from 1 to 256",
        ),
        (
            "FETCHLOOM_SPLIT",
            "yes",
            "FETCHLOOM_SPLIT is \"yes\", which is not true or false",
            "set FETCHLOOM_SPLIT to true to split large downloads from the start or false to never split them, or unset it to split one once it proves slow",
        ),
        (
            "FETCHLOOM_KEYRING",
            "no",
            "FETCHLOOM_KEYRING is \"no\", which is not true or false",
            "set FETCHLOOM_KEYRING to false to keep keys out of the system's credential store, or unset it",
        ),
    ] {
        let error = refused(name, value)?;
        assert_eq!(error["message"], said, "{name}");
        assert_eq!(error["help"], help, "{name}");
    }
    Ok(())
}

/// spaces around `true` or `false` are allowed, as are `1` and `0`.
#[test]
fn on_off_variables_take_true_and_false_in_any_case() -> Result {
    let sandbox = Sandbox::new()?;
    let document = json(
        &sandbox
            .command(&["--json", "settings"])
            .env("FETCHLOOM_SPLIT", " False ")
            .env("FETCHLOOM_ACCESSIBLE", "TRUE")
            .output()?,
    )?;
    assert_eq!(document["status"], "ok", "{document}");
    assert_eq!(document["warnings"], serde_json::json!([]), "{document}");
    assert_eq!(shown(&document, "split")["value"], "never");
    let accessible = shown(&document, "accessible");
    assert_eq!(accessible["value"], true, "{document}");
    assert_eq!(accessible["origins"], serde_json::json!(["environment"]));
    assert_eq!(accessible["variable"], "FETCHLOOM_ACCESSIBLE");
    let told = sandbox
        .command(&["settings"])
        .env("FETCHLOOM_NO_HINTS", "true")
        .output()?;
    let stderr = text(&told.stderr)?;
    assert_eq!(told.status.code(), Some(0), "{stderr}");
    assert!(!stderr.contains("hint:"), "{stderr}");
    Ok(())
}

/// `FETCHLOOM_ACCESSIBLE` and `FETCHLOOM_NO_HINTS` change only what a person sees, so a bad value
/// never stops the run.
#[test]
fn a_display_variable_it_cannot_read_stays_off_with_a_warning() -> Result {
    let sandbox = Sandbox::new()?;
    let output = sandbox
        .command(&["--json", "settings"])
        .env("FETCHLOOM_ACCESSIBLE", "yes")
        .env("FETCHLOOM_NO_HINTS", "on")
        .output()?;
    let document = json(&output)?;
    assert_eq!(output.status.code(), Some(0), "{document}");
    assert_eq!(shown(&document, "accessible")["value"], false);
    assert_eq!(
        crate::support::kinds(&document),
        ["settings.switch_unread"; 2],
        "{document}"
    );
    assert_eq!(
        crate::support::warned(&document),
        [
            "FETCHLOOM_ACCESSIBLE is \"yes\", which is not true or false, so it stays off; set it to true for plain lines a screen reader reads well, or unset it",
            "FETCHLOOM_NO_HINTS is \"on\", which is not true or false, so it stays off; set it to true to drop the hint: and next: lines, or unset it",
        ]
    );
    let told = sandbox
        .command(&["settings"])
        .env("FETCHLOOM_NO_HINTS", "on")
        .output()?;
    let stderr = text(&told.stderr)?;
    assert_eq!(told.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.starts_with(
            "warning: FETCHLOOM_NO_HINTS is \"on\", which is not true or false, so it stays off\n"
        ),
        "{stderr}"
    );
    assert!(stderr.contains("hint:"), "{stderr}");
    Ok(())
}

#[test]
fn ask_above_sets_the_size_that_needs_a_yes() -> Result {
    let sandbox = Sandbox::new()?;
    let body = vec![b'x'; 2048];
    let server = Server::start(
        "/two.bin",
        vec![file(&body, "\"v1\""), file(&body, "\"v1\"")],
    )?;
    let output = sandbox
        .command(&["--json", "get", &server.url])
        .env("FETCHLOOM_ASK_ABOVE", "1K")
        .output()?;
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(json(&output)?["errors"][0]["kind"], "unconfirmed");
    let output = sandbox
        .command(&["--json", "get", &server.url])
        .env("FETCHLOOM_ASK_ABOVE", "4K")
        .output()?;
    assert!(output.status.success(), "{}", text(&output.stderr)?);
    Ok(())
}

#[test]
fn the_timeout_setting_ends_a_stalled_download() -> Result {
    let sandbox = Sandbox::new()?;
    let (release, held) = std::sync::mpsc::channel();
    let mut stalled = reply("200 OK", &[("Content-Length", "4096")], b"");
    stalled.push(Part::Wait(held));
    stalled.push(Part::Bytes(vec![b'x'; 4096]));
    let server = Server::start("/stalled.bin", vec![stalled])?;
    let output = sandbox
        .command(&["--json", "get", &server.url])
        .env("FETCHLOOM_TIMEOUT", "1")
        .env("FETCHLOOM_RETRIES", "0")
        .output()?;
    drop(release);
    assert_eq!(output.status.code(), Some(20), "{}", text(&output.stdout)?);
    let document = json(&output)?;
    assert_eq!(document["errors"][0]["kind"], "network.unreachable");
    let message = document["errors"][0]["message"].to_string();
    assert!(message.contains("sent nothing for 1 s"), "{message}");
    Ok(())
}

#[test]
fn a_rate_capped_download_keeps_every_byte() -> Result {
    let sandbox = Sandbox::new()?;
    let body = vec![b'x'; 2 * 1024 * 1024];
    let server = Server::start("/capped.bin", vec![file(&body, "\"v1\"")])?;
    let output = sandbox
        .command(&["--json", "get", &server.url])
        .env("FETCHLOOM_RATE", "1M")
        .output()?;
    assert!(output.status.success(), "{}", text(&output.stdout)?);
    assert_eq!(json(&output)?["work"]["bytes_down"], body.len());
    assert_eq!(
        std::fs::read(sandbox.work().join("capped").join("capped.bin"))?,
        body
    );
    Ok(())
}

#[test]
fn one_thread_unpacks_places_and_verifies_a_project() -> Result {
    let sandbox = Sandbox::new()?;
    let zip = std::fs::read(
        crate::support::workspace()
            .join("tests")
            .join("fixtures")
            .join("archives")
            .join("python.zip"),
    )?;
    let server = Server::start("/dataset.zip", vec![file(&zip, "\"v1\"")])?;
    for args in [
        vec!["--json", "add", &server.url],
        vec!["--json", "sync"],
        vec!["--json", "status"],
        vec!["--json", "cache", "verify"],
    ] {
        let output = sandbox
            .command(&args)
            .env("FETCHLOOM_THREADS", "1")
            .output()?;
        assert!(output.status.success(), "{}", text(&output.stdout)?);
    }
    assert_eq!(
        std::fs::read(
            sandbox
                .work()
                .join("data")
                .join("dataset")
                .join("README.md")
        )?,
        b"# sample dataset\n"
    );
    assert_eq!(server.requests().len(), 1);
    Ok(())
}

/// other roots never overrule `SSL_CERT_FILE`. macos and windows ask their own verifier, which
/// does not read it.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn certificates_named_but_unreadable_are_a_usage_error() -> Result {
    let sandbox = Sandbox::new()?;
    let empty = sandbox.work().join("none.pem");
    std::fs::write(&empty, "")?;
    let output = sandbox
        .command(&["--json", "get", "http://127.0.0.1:9/table.csv"])
        .env("SSL_CERT_FILE", &empty)
        .output()?;
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr)?);
    let document = json(&output)?;
    assert_eq!(document["errors"][0]["kind"], "usage");
    let message = document["errors"][0]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(
        message.starts_with(&format!(
            "SSL_CERT_FILE names {}, which holds no certificates fetchloom can read",
            empty.display()
        )),
        "{message}"
    );
    assert_eq!(
        document["errors"][0]["help"],
        "unset SSL_CERT_FILE to use the system's certificates, or set it to a file of PEM certificates"
    );
    Ok(())
}

/// fetchloom carries the mozilla roots, for a container built without a certificate store.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_system_without_certificates_still_downloads() -> Result {
    let sandbox = Sandbox::new()?;
    let body = b"a,b\n1,2\n";
    let server = Server::start("/table.csv", vec![file(body, "\"v1\"")])?;
    // an empty variable has the system's store read as empty
    let output = sandbox
        .command(&["--json", "get", &server.url])
        .env("SSL_CERT_FILE", "")
        .output()?;
    assert!(output.status.success(), "{}", text(&output.stderr)?);
    Ok(())
}

/// a rate cap shows in `settings`, in bytes a second for scripts and readable for a person. the
/// settings file keeps one for every run, and the variable wins over it.
#[test]
fn settings_show_the_rate_cap() -> Result {
    let sandbox = Sandbox::new()?;
    let run = |json_wanted: bool| {
        let mut args = vec!["settings"];
        if json_wanted {
            args.insert(0, "--json");
        }
        sandbox.command(&args).env("FETCHLOOM_RATE", "2M").output()
    };
    let document = json(&run(true)?)?;
    let rate = shown(&document, "rate");
    assert_eq!(rate["value"], 2_097_152, "{document}");
    assert_eq!(rate["variable"], "FETCHLOOM_RATE");
    let table = text(&run(false)?.stdout)?;
    let row = table
        .lines()
        .find(|line| line.starts_with("rate "))
        .ok_or("no rate row")?;
    assert!(row.contains(" 2.0 MiB/s "), "{row}");
    let path = settings_file(&sandbox)?;
    let set = sandbox.run(&["settings", "set", "rate", "500K"])?;
    assert_eq!(set.status.code(), Some(0), "{}", text(&set.stderr)?);
    assert_eq!(std::fs::read_to_string(&path)?, "rate = \"500K\"\n");
    let document = json(&sandbox.run(&["--json", "settings"])?)?;
    assert_eq!(shown(&document, "rate")["value"], 512_000, "{document}");
    assert_eq!(
        shown(&document, "rate")["origins"],
        serde_json::json!(["file"]),
        "{document}"
    );
    let document = json(&run(true)?)?;
    assert_eq!(shown(&document, "rate")["value"], 2_097_152, "{document}");
    assert_eq!(
        shown(&document, "rate")["origins"],
        serde_json::json!(["environment"])
    );
    Ok(())
}

/// `settings set` saves a value the next run reads, says what it was and where, and does nothing
/// for a value that is there already; `settings unset` takes it out, so the default holds again.
#[test]
fn settings_set_and_unset_change_the_file_the_next_run_reads() -> Result {
    let sandbox = Sandbox::new()?;
    let path = settings_file(&sandbox)?;
    std::fs::write(&path, "# the lab's\ntimeout = 90\n")?;
    let set = sandbox.run(&["settings", "set", "jobs", "16"])?;
    let told = text(&set.stderr)?;
    assert_eq!(set.status.code(), Some(0), "{told}");
    assert!(
        told.contains("      Saved jobs · not set → 16 · "),
        "{told}"
    );
    let document = json(&sandbox.run(&["--json", "settings"])?)?;
    assert_eq!(shown(&document, "jobs")["value"], 16, "{document}");
    assert_eq!(
        shown(&document, "jobs")["origins"],
        serde_json::json!(["file"])
    );
    assert_eq!(shown(&document, "timeout")["value"], 90);
    let again = json(&sandbox.run(&["--json", "settings", "set", "jobs", "16"])?)?;
    assert_eq!(again["result"]["changed"], false, "{again}");
    let unset = sandbox.run(&["--json", "settings", "unset", "jobs"])?;
    assert_eq!(unset.status.code(), Some(0), "{}", text(&unset.stdout)?);
    let document = json(&unset)?;
    assert_eq!(document["result"]["before"], 16, "{document}");
    assert_eq!(document["result"]["after"], serde_json::Value::Null);
    assert_eq!(document["result"]["file"], path.display().to_string());
    assert_eq!(
        std::fs::read_to_string(&path)?,
        "# the lab's\ntimeout = 90\n"
    );
    let document = json(&sandbox.run(&["--json", "settings"])?)?;
    assert_eq!(
        shown(&document, "jobs")["origins"],
        serde_json::json!(["default"])
    );
    // a cron job's locale shows only ascii, so the arrow is ascii too, as the dots are
    let ascii = sandbox
        .command(&["settings", "set", "retries", "5"])
        .in_ascii()
        .output()?;
    let told = text(&ascii.stderr)?;
    assert_eq!(ascii.status.code(), Some(0), "{told}");
    assert!(
        told.contains("      Saved retries - not set -> 5 - "),
        "{told}"
    );
    Ok(())
}

/// a mistake that stops every other command can be taken out with `settings unset`, which reads
/// the file itself, and a bad value is refused with the words the run uses, writing nothing.
#[test]
fn settings_unset_fixes_a_file_that_stops_every_run() -> Result {
    let sandbox = Sandbox::new()?;
    let path = settings_file(&sandbox)?;
    std::fs::write(&path, "jobs = 0\n")?;
    assert_eq!(sandbox.run(&["cache"])?.status.code(), Some(2));
    let refused = json(&sandbox.run(&["--json", "settings", "set", "jobs", "300"])?)?;
    assert_eq!(
        refused["errors"][0]["message"],
        "jobs is \"300\", which is not a number from 1 to 256"
    );
    assert_eq!(std::fs::read_to_string(&path)?, "jobs = 0\n");
    let unset = sandbox.run(&["settings", "unset", "jobs"])?;
    assert_eq!(unset.status.code(), Some(0), "{}", text(&unset.stderr)?);
    sandbox.make_cache(&sandbox.cache())?;
    assert!(sandbox.run(&["cache"])?.status.success());
    Ok(())
}

/// a negative number is a value of `settings set`, so the setting's own range message answers it
/// rather than clap's "unexpected argument"; a value after it, and an option after the values, are
/// read as before.
#[test]
fn settings_set_takes_a_negative_number_as_a_value_for_its_range_message() -> Result {
    let sandbox = Sandbox::new()?;
    let path = settings_file(&sandbox)?;
    std::fs::write(&path, "jobs = 4\n")?;
    let refused = json(&sandbox.run(&["--json", "settings", "set", "timeout", "-5"])?)?;
    let message = refused["errors"][0]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("timeout") && message.contains("\"-5\""),
        "{refused}"
    );
    assert_eq!(std::fs::read_to_string(&path)?, "jobs = 4\n");
    let plain = sandbox.run(&["settings", "set", "timeout", "-5"])?;
    assert!(
        !text(&plain.stderr)?.contains("unexpected argument"),
        "{}",
        text(&plain.stderr)?
    );
    let saved = json(&sandbox.run(&["--json", "settings", "set", "jobs", "8", "--quiet"])?)?;
    assert_eq!(saved["status"], "ok", "{saved}");
    Ok(())
}

/// a change that would leave a file every run stops at, as `mirrors_only` with no mirror to ask, is
/// refused, set or unset, naming the way out: a mirror to keep first when the change sets
/// `mirrors_only`, never unsetting what the person sets. a file a problem stops already still
/// takes a change, with a warning that the problem is there.
#[test]
fn settings_set_refuses_a_file_every_run_would_stop_at() -> Result {
    let sandbox = Sandbox::new()?;
    let path = settings_file(&sandbox)?;
    std::fs::write(&path, "jobs = 4\n")?;
    let refused = json(&sandbox.run(&["--json", "settings", "set", "mirrors_only", "true"])?)?;
    let error = &refused["errors"][0];
    assert_eq!(
        error["message"],
        "mirrors_only in the settings file asks for mirrors alone, but no mirror is set",
        "{refused}"
    );
    let help = error["help"].as_str().unwrap_or_default();
    assert!(
        help.contains("`fetchloom settings set mirrors /mnt/lab/fetchloom`")
            && !help.contains("unset mirrors_only"),
        "{help}"
    );
    assert_eq!(std::fs::read_to_string(&path)?, "jobs = 4\n");
    let both = "mirrors = [\"/mnt/lab\"]\nmirrors_only = true\n";
    std::fs::write(&path, both)?;
    let refused = sandbox.run(&["settings", "unset", "mirrors"])?;
    let told = text(&refused.stderr)?;
    assert_eq!(refused.status.code(), Some(2), "{told}");
    assert!(
        told.contains("`fetchloom settings unset mirrors_only`"),
        "{told}"
    );
    assert_eq!(std::fs::read_to_string(&path)?, both);
    std::fs::write(&path, "jbos = 4\n")?;
    let saved = json(&sandbox.run(&["--json", "settings", "set", "jobs", "8"])?)?;
    assert_eq!(saved["result"]["changed"], true, "{saved}");
    let warned = crate::support::warned(&saved);
    assert!(
        warned.iter().any(|line| line.contains(
            "has \"jbos\", which is not a setting, so every run still stops there; did you mean `jobs`?"
        )),
        "{warned:?}"
    );
    assert_eq!(std::fs::read_to_string(&path)?, "jbos = 4\njobs = 8\n");
    Ok(())
}

/// a cache folder runs refuse, named in the settings file, stops only the runs that open the
/// cache, so a change of another key says so, with the command that moves it. a change that
/// brings a failure of its own is refused, though the file stopped runs for another reason
/// before, in either order of the two.
#[test]
fn settings_set_tells_a_new_stop_from_one_the_file_had() -> Result {
    let sandbox = Sandbox::new()?;
    let path = settings_file(&sandbox)?;
    let documents = sandbox.folder("documents")?;
    std::fs::write(documents.join("thesis.tex"), b"mine\n")?;
    let refused_cache = format!("cache = '{}'\n", documents.display());
    std::fs::write(&path, &refused_cache)?;
    let saved = json(&sandbox.run(&["--json", "settings", "set", "jobs", "4"])?)?;
    assert_eq!(saved["result"]["changed"], true, "{saved}");
    let warning = crate::support::warning(&saved, "settings.broken");
    assert_eq!(
        warning["message"],
        format!(
            "cache cannot take the folder {}: it holds other files and is not a fetchloom cache, and fetchloom makes its cache only in an empty folder or a new one, so every run that opens the cache still stops there",
            documents.display()
        ),
        "{saved}"
    );
    let help = warning["help"].as_str().unwrap_or_default();
    assert!(
        help.starts_with(
            "choose an empty folder or a new one, as in `fetchloom settings set cache "
        ) && help.contains("fetchloom-cache"),
        "{help}"
    );
    for (before, key, value, told) in [
        (
            "mirrors_only = true\n".to_owned(),
            "cache",
            documents.display().to_string(),
            "nothing was saved, since every run that opens the cache would stop at this",
        ),
        (
            refused_cache,
            "mirrors_only",
            "true".to_owned(),
            "mirrors_only in the settings file asks for mirrors alone, but no mirror is set\n  nothing was saved, since every run would stop at this",
        ),
    ] {
        std::fs::write(&path, &before)?;
        let refused = sandbox.run(&["settings", "set", key, &value])?;
        let stderr = text(&refused.stderr)?;
        assert_eq!(refused.status.code(), Some(2), "{key}: {stderr}");
        assert!(stderr.contains(told), "{key}: {stderr}");
        assert_eq!(std::fs::read_to_string(&path)?, before, "{key}");
    }
    Ok(())
}

/// a settings file `FETCHLOOM_SETTINGS` names that is not there yet stops the other commands,
/// since its name may be a typo, with help naming the command that starts one there; `settings
/// set` makes it, with its folder, and the next run reads it.
#[test]
fn settings_set_starts_the_file_fetchloom_settings_names() -> Result {
    let sandbox = Sandbox::new()?;
    let named = sandbox.work().join("lab").join("settings.toml");
    let refused = sandbox
        .command(&["--json", "settings"])
        .env("FETCHLOOM_SETTINGS", &named)
        .output()?;
    assert_eq!(refused.status.code(), Some(2));
    let document = json(&refused)?;
    let help = document["errors"][0]["help"].as_str().unwrap_or_default();
    assert!(
        help.contains("`fetchloom settings set <key> <value>` starts a settings file there"),
        "{document}"
    );
    let set = sandbox
        .command(&["settings", "set", "jobs", "4"])
        .env("FETCHLOOM_SETTINGS", &named)
        .output()?;
    assert_eq!(set.status.code(), Some(0), "{}", text(&set.stderr)?);
    assert_eq!(std::fs::read_to_string(&named)?, "jobs = 4\n");
    let document = json(
        &sandbox
            .command(&["--json", "settings"])
            .env("FETCHLOOM_SETTINGS", &named)
            .output()?,
    )?;
    assert_eq!(
        shown(&document, "jobs")["origins"],
        serde_json::json!(["file"]),
        "{document}"
    );
    Ok(())
}

/// a variable set here still wins, which the change says; `--no-config` and `FETCHLOOM_NO_CONFIG`
/// leave the file alone, so they refuse a change; a file `FETCHLOOM_SETTINGS` names is made, with
/// its folder, when missing.
#[test]
fn settings_set_says_a_variable_wins_and_refuses_no_config() -> Result {
    let sandbox = Sandbox::new()?;
    let output = sandbox
        .command(&["--json", "settings", "set", "jobs", "16"])
        .env("FETCHLOOM_JOBS", "4")
        .output()?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
    let document = json(&output)?;
    assert_eq!(document["result"]["overridden_by"], "FETCHLOOM_JOBS");
    let warned = crate::support::warned(&document);
    assert!(
        warned.contains(&"FETCHLOOM_JOBS is set here, and a variable wins over the settings file, so runs where it is set keep its value for jobs; unset FETCHLOOM_JOBS where the saved value should hold".to_owned()),
        "{warned:?}"
    );
    for (refused, by) in [
        (
            sandbox.run(&["--no-config", "settings", "set", "jobs", "8"])?,
            "--no-config",
        ),
        (
            sandbox
                .command(&["settings", "unset", "jobs"])
                .env("FETCHLOOM_NO_CONFIG", "1")
                .output()?,
            "FETCHLOOM_NO_CONFIG",
        ),
    ] {
        assert_eq!(refused.status.code(), Some(2), "{by}");
        let stderr = text(&refused.stderr)?;
        assert!(
            stderr.contains(&format!(
                "changes the settings file, which {by} leaves alone"
            )),
            "{stderr}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(settings_file(&sandbox)?)?,
        "jobs = 16\n"
    );
    let named = sandbox.work().join("lab").join("fetchloom.toml");
    let output = sandbox
        .command(&["--json", "settings", "set", "push_to", "pushed"])
        .env("FETCHLOOM_SETTINGS", &named)
        .output()?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
    assert_eq!(json(&output)?["result"]["created"], true);
    let pushed = sandbox.work().join("pushed").display().to_string();
    let document = json(
        &sandbox
            .command(&["--json", "settings"])
            .env("FETCHLOOM_SETTINGS", &named)
            .output()?,
    )?;
    assert_eq!(shown(&document, "push_to")["value"], pushed, "{document}");
    Ok(())
}

/// a no to the budget question changes nothing and ends with what frees room, as a run no one can
/// answer is told: here a clone's first sync into a cache of its own.
#[cfg(target_os = "linux")]
#[test]
fn a_no_to_the_budget_question_says_what_frees_room() -> Result {
    let sandbox = Sandbox::new()?;
    for (path, body) in [
        ("/iris.csv", &b"sepal,petal\n5.1,1.4\n"[..]),
        ("/wine.csv", &[b'w'; 64]),
    ] {
        let server = Server::start(path, vec![file(body, "\"v1\"")])?;
        sandbox.allow(&server.url);
        let added = sandbox.run(&["add", &server.url])?;
        assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    }
    let clone = sandbox.folder("clone")?;
    for name in ["data.toml", "data.lock"] {
        std::fs::copy(sandbox.work().join(name), clone.join(name))?;
    }
    let mut sync = sandbox.command_in(&clone, &["sync"]);
    sync.env("FETCHLOOM_CACHE", sandbox.folder("clone-cache")?)
        .env("FETCHLOOM_CACHE_BUDGET", "64B");
    let Some((code, screen)) =
        crate::support::typed(&clone, &sync, "cols 300", "go on anyway?", "n\r")?
    else {
        return Ok(());
    };
    assert_ne!(code, Some(0), "{screen}");
    assert!(
        screen.contains("this project's largest datasets are wine (64 B) and iris (20 B). go on anyway? [y/N] n\n"),
        "{screen}"
    );
    assert!(
        screen.contains(", so nothing changed\n  hint: `fetchloom drop <name>` frees a dataset's files here and keeps it pinned, or `fetchloom remove <name>` and then `fetchloom cache gc --now` free them and take it out of the project, or raise FETCHLOOM_CACHE_BUDGET"),
        "{screen}"
    );
    assert!(!clone.join("data").exists(), "{screen}");
    Ok(())
}

/// a yes to one question answers that question alone: a download of no stated size that a person
/// let past `ask_above` still asks once it takes all of the `cache_budget`.
#[cfg(target_os = "linux")]
#[test]
fn a_yes_to_the_size_question_does_not_answer_the_budget_one() -> Result {
    let sandbox = Sandbox::new()?;
    let body = vec![b'x'; 6 << 20];
    let server = Server::start("/huge.bin", vec![reply("200 OK", &[], &body)])?;
    let mut get = sandbox.command(&["get", &server.url, "-o", "huge.bin"]);
    get.env("FETCHLOOM_ASK_ABOVE", "1M")
        .env("FETCHLOOM_CACHE_BUDGET", "3M");
    let Some((code, screen)) = crate::support::typed(
        &sandbox.work(),
        &get,
        "",
        "download huge.bin (more than 1.0 MiB)?",
        "y\rn\r",
    )?
    else {
        return Ok(());
    };
    assert!(
        screen.contains("took all of the 3.0 MiB cache_budget, and its server never said its size. go on anyway?"),
        "{screen}"
    );
    assert_ne!(code, Some(0), "{screen}");
    assert!(!sandbox.work().join("huge.bin").exists(), "{screen}");
    Ok(())
}

/// `path <name>` reads that dataset alone, so when it alone is too big for the room a container
/// leaves, the refusal does not send the person back to `fetchloom path <name>`; a file of it,
/// whose list rows path reads one by one and keeps only the file's, still answers there.
#[test]
fn a_dataset_too_big_for_its_container_is_refused_without_naming_path_again() -> Result {
    let sandbox = Sandbox::new()?;
    let folder = sandbox.folder("parts")?;
    for row in 0..20 {
        std::fs::write(folder.join(format!("{row:02}.csv")), format!("{row}\n"))?;
    }
    let run = |args: &[&str], room: Option<u64>| {
        let mut command = sandbox.command(args);
        command.env("FETCHLOOM_TEST_INLINE", "0");
        if let Some(room) = room {
            command.env("FETCHLOOM_TEST_ROOM", room.to_string());
        }
        command.output()
    };
    let added = run(&["add", "../parts"], None)?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let base: u64 = if cfg!(target_env = "musl") {
        28 << 20
    } else {
        16 << 20
    };
    // room for the pins of ten files, not the twenty the dataset holds
    let room = base + 10 * 650;
    let whole = run(&["--json", "path", "parts"], Some(room))?;
    let document = json(&whole)?;
    assert_eq!(whole.status.code(), Some(50), "{document}");
    let help = document["errors"][0]["help"].as_str().unwrap_or_default();
    assert!(!help.contains("path <name>"), "{document}");
    let one = run(&["--json", "path", "parts/03.csv"], Some(room))?;
    assert_eq!(one.status.code(), Some(0), "{}", text(&one.stdout)?);
    Ok(())
}

/// a settings file this user may not change, as a lab's shared one, is no file `settings set`
/// writes, so `settings` never offers that: it names the variables and `FETCHLOOM_SETTINGS`.
#[cfg(unix)]
#[test]
fn a_read_only_settings_file_is_never_offered_to_settings_set() -> Result {
    use std::os::unix::fs::PermissionsExt as _;
    let sandbox = Sandbox::new()?;
    let shared = sandbox.folder("shared")?.join("settings.toml");
    std::fs::write(&shared, "jobs = 4\n")?;
    let said = |path: &std::path::Path| -> Result<String> {
        let output = sandbox
            .command(&["settings"])
            .env("FETCHLOOM_SETTINGS", path)
            .output()?;
        assert!(output.status.success(), "{}", text(&output.stderr)?);
        text(&output.stderr)
    };
    assert!(said(&shared)?.contains("`fetchloom settings set <key> <value>` saves"));
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o444))?;
    let stderr = said(&shared)?;
    assert!(
        !stderr.contains("`fetchloom settings set <key> <value>` saves"),
        "{stderr}"
    );
    assert!(stderr.contains("is read-only here"), "{stderr}");
    Ok(())
}
