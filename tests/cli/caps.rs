//! limits on what a run spends or waits for, and the machine it runs on: open files, a container's
//! memory, the timeout, the rate cap, threads, certificates and the cache budget.

use crate::support::{
    Part, Result, Routes, Sandbox, Server, file, json, kinds, reply, sha256_hex, text, warning,
};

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
    use std::fmt::Write as _;

    let sandbox = Sandbox::new()?;
    // the lock `add ../parts` writes for 6,000 one-line files, which takes a windows runner past
    // the two minutes a command gets to import
    let lock = (0..6_000).fold(
        String::from(
            "version = 1\n\n[[dataset]]\nname = \"parts\"\nref = \"local\"\nspec = \"sha256:b52165b04be5b07b1a5050f8bd2a189fd4dc1acbecb65af3e85c3a2c4157b538\"\nresolved = \"local\"\nlocked = \"2026-01-01T00:00:00Z\"\nfiles = [\n",
        ),
        |mut text, at| {
            let body = at.to_string();
            let _ = writeln!(
                text,
                "  {{ path = \"p{at:04}.csv\", size = {}, sha256 = \"{}\", url = \"\" }},",
                body.len(),
                sha256_hex(body.as_bytes())
            );
            text
        },
    ) + "]\n";
    std::fs::write(sandbox.work().join("data.lock"), lock)?;
    let toml = sandbox.work().join("data.toml");
    let imported = "[datasets.parts]\nref = \"local\"\n";
    std::fs::write(&toml, imported)?;
    let with = |count: usize, quote: char| {
        let mut text = imported.to_owned();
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
    let body: Vec<u8> = (0..256 * 1024_u32).map(|at| (at % 251) as u8).collect();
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
