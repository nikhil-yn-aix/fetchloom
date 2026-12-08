//! errors whose help names the fix that works for how the command was given.

use std::fs;

use serde_json::Value;

use crate::support::{Result, Sandbox, Server, file, json, reply, text};

/// windows holds a file another program opened without sharing it, as Excel does, so reading it
/// fails, and replacing it fails while that program keeps it open even for reading.
#[cfg(windows)]
#[test]
fn a_file_another_program_holds_says_to_close_it() -> Result {
    use std::os::windows::fs::OpenOptionsExt;
    const SHARE_READ: u32 = 1;
    let sandbox = Sandbox::new()?;
    let manifest = sandbox.work().join("data.toml");
    fs::write(
        &manifest,
        "[datasets.iris]\nref = \"https://example.org/iris.csv\"\n",
    )?;
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&manifest)?;
    let output = sandbox.run(&["status"])?;
    drop(held);
    assert_eq!(output.status.code(), Some(50));
    let stderr = text(&output.stderr)?;
    assert!(stderr.contains("being used by another process"), "{stderr}");
    assert!(
        stderr.ends_with(
            "help: close the program using the file, then run `fetchloom status` again\n"
        ),
        "{stderr}"
    );
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ)
        .open(&manifest)?;
    let output = sandbox.run(&["remove", "iris"])?;
    drop(held);
    assert_eq!(output.status.code(), Some(50));
    let stderr = text(&output.stderr)?;
    assert!(stderr.contains("permission was denied"), "{stderr}");
    assert!(
        stderr.ends_with("help: close any program that has it open and check its permissions, then run `fetchloom remove iris` again\n"),
        "{stderr}"
    );
    Ok(())
}

/// patterns that leave nothing are a usage error, and the help says to loosen them where they
/// were given.
#[test]
fn patterns_are_loosened_where_they_were_given() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start("/iris.csv", Vec::new())?;
    for command in ["add", "get"] {
        let output = sandbox.run(&[command, &server.url, "--exclude", "*"])?;
        assert_eq!(
            output.status.code(),
            Some(2),
            "{command}: the command line was wrong"
        );
        let stderr = text(&output.stderr)?;
        assert!(
            stderr.ends_with("help: loosen the patterns given to --select and --exclude\n"),
            "{command}: {stderr}"
        );
    }
    let manifest = format!(
        "[datasets.iris]\nref = \"{}\"\nexclude = \"*\"\n",
        server.url
    );
    fs::write(sandbox.work().join("data.toml"), manifest)?;
    let output = sandbox.run(&["sync"])?;
    assert_eq!(output.status.code(), Some(50));
    let stderr = text(&output.stderr)?;
    assert!(stderr.contains("data.toml:3   exclude = \"*\""), "{stderr}");
    assert!(
        stderr.ends_with("help: loosen the patterns in data.toml\n"),
        "{stderr}"
    );
    Ok(())
}

/// `-C` naming a folder that is not there, or a data.toml that does not parse, says what to do
/// about it.
#[test]
fn a_folder_that_is_not_there_or_a_data_toml_that_does_not_parse_says_what_to_do() -> Result {
    let sandbox = Sandbox::new()?;
    let elsewhere = sandbox.run(&["-C", "no-such-folder", "status"])?;
    assert_eq!(elsewhere.status.code(), Some(2));
    let stderr = text(&elsewhere.stderr)?;
    assert!(
        stderr.ends_with("help: give -C a folder that exists and that you may open\n"),
        "{stderr}"
    );
    let manifest = sandbox.work().join("data.toml");
    fs::write(&manifest, "[datasets.iris\nref = \"zenodo:3608990\"\n")?;
    let broken = sandbox.run(&["status"])?;
    assert_eq!(broken.status.code(), Some(50));
    let stderr = text(&broken.stderr)?;
    // the broken line is a table's, so it shows; the ref below it, which can hold a key, does not
    assert!(
        stderr.contains("data.toml:1   [datasets.iris\n"),
        "{stderr}"
    );
    assert!(!stderr.contains("zenodo:3608990"), "{stderr}");
    assert!(
        stderr.ends_with("help: fix that line, then run `fetchloom status` again\n"),
        "{stderr}"
    );
    // notepad's "unicode" is UTF-16, which no TOML reader takes
    let wide: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain("[datasets]\n".encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    fs::write(&manifest, wide)?;
    let wide = sandbox.run(&["status"])?;
    assert_eq!(wide.status.code(), Some(50));
    let stderr = text(&wide.stderr)?;
    assert_eq!(
        stderr,
        "error: data.toml is UTF-16 text, as powershell 5.1's `>` and `Out-File` write it\n  help: save it as UTF-8, for example with `Set-Content -Encoding utf8`, then run `fetchloom status` again\n"
    );
    Ok(())
}

/// windows calls a folder name holding a character it refuses invalid, as it calls a path too
/// long, so -C names the character, and the `"` a backslash before a closing quote leaves, with
/// the words after it, gets the line meant. add reads the same slip in its path as one, exit 2.
#[cfg(windows)]
#[test]
fn a_folder_name_windows_refuses_is_named_for_its_character() -> Result {
    let sandbox = Sandbox::new()?;
    let folder = sandbox.folder("renamed proj")?;
    // what cmd and powershell pass for -C "<folder>\" status
    let slipped = format!("{}\" status", folder.display());
    let starred = folder.join("a*b").display().to_string();
    for (given, refused, meant) in [
        (
            slipped.as_str(),
            "\"",
            Some(format!(
                "did you mean `fetchloom -C \"{}\" status`?",
                folder.display()
            )),
        ),
        (starred.as_str(), "*", None),
    ] {
        let output = sandbox.run(&["-C", given])?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(
            stderr.contains(&format!("windows takes no {refused} in a folder's name"))
                && !stderr.contains("too long"),
            "{stderr}"
        );
        if let Some(meant) = meant {
            assert!(stderr.contains(&meant), "{stderr}");
        }
    }
    // add takes the same slip in the path it reads, as exit 2, never a fault of the disk
    let data = sandbox.folder("my data")?;
    let output = sandbox.run(&["add", &format!("{}\" --dry-run", data.display())])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("windows takes no \" in a name")
            && stderr.contains(&format!(
                "did you mean `fetchloom add \"{}\" --dry-run`?",
                data.display()
            )),
        "{stderr}"
    );
    Ok(())
}

/// a name add cannot use, such as one data.toml already has, is refused before any request.
#[test]
fn a_name_add_cannot_use_is_refused_before_any_request() -> Result {
    let sandbox = Sandbox::new()?;
    let manifest = "[datasets.flowers]\nref = \"zenodo:1\"\n";
    fs::write(sandbox.work().join("data.toml"), manifest)?;
    for (name, message) in [
        (
            "flowers",
            "error: data.toml already has a dataset called flowers\n",
        ),
        (
            "Flowers",
            "error: \"Flowers\" is not a valid dataset name\n",
        ),
    ] {
        // offline, resolving the link first would fail with exit 20 instead
        let output = sandbox.run(&["--offline", "add", "zenodo:3608990", "--as", name])?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(stderr.starts_with(message), "{stderr}");
    }
    assert_eq!(
        fs::read_to_string(sandbox.work().join("data.toml"))?,
        manifest
    );
    Ok(())
}

/// offline, the hint for a listing that needs the network differs from the one for a download
/// the cache holds.
#[test]
fn offline_hints_distinguish_listings_from_cached_downloads() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start("/iris.csv", vec![crate::support::file(b"iris", "\"v1\"")])?;
    let added = sandbox.run(&["add", &server.url])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let locked = sandbox.folder("locked")?;
    for name in ["data.toml", "data.lock"] {
        fs::copy(sandbox.work().join(name), locked.join(name))?;
    }
    let unresolved = sandbox.folder("unresolved")?;
    fs::write(
        unresolved.join("data.toml"),
        "[datasets.iris]\nref = \"zenodo:1\"\n",
    )?;
    let cache = sandbox.folder("empty-cache")?;
    let cases = [
        (
            &["get", "zenodo:1"][..],
            sandbox.work(),
            "looking up zenodo:1 needs the internet",
        ),
        (
            &["get", server.url.as_str()],
            sandbox.work(),
            "a new link must be downloaded once to learn its SHA-256",
        ),
        (&["sync"], unresolved, "needs a new entry in data.lock"),
        (&["sync"], locked, "data.lock names is not in the cache"),
    ];
    for (flag, environment, expected) in [
        (
            false,
            Some("1"),
            "unset FETCHLOOM_OFFLINE, then run `fetchloom ",
        ),
        (true, None, "run it again without --offline"),
        (
            true,
            Some("1"),
            "unset FETCHLOOM_OFFLINE, then run it again without --offline",
        ),
        (true, Some("0"), "run it again without --offline"),
    ] {
        for (args, folder, message) in &cases {
            let mut command = sandbox.command_in(folder, args);
            command.arg("--json").env("FETCHLOOM_CACHE", &cache);
            if flag {
                command.arg("--offline");
            }
            if let Some(value) = environment {
                command.env("FETCHLOOM_OFFLINE", value);
            }
            let output = command.output()?;
            assert_eq!(
                output.status.code(),
                Some(20),
                "{args:?}: {}",
                text(&output.stderr)?
            );
            let document: serde_json::Value = serde_json::from_slice(&output.stdout)?;
            let error = &document["errors"][0];
            assert_eq!(error["kind"], "offline.missing");
            assert!(
                error["message"]
                    .as_str()
                    .ok_or("missing message")?
                    .contains(*message)
            );
            let help = error["help"].as_str().ok_or("missing help")?;
            assert!(
                help.starts_with(expected),
                "{args:?}, flag={flag}, environment={environment:?}: {help}"
            );
            assert_eq!(document["work"]["requests"], 0);
        }
    }
    assert_eq!(server.requests().len(), 1);
    Ok(())
}

/// a mistyped account name that holds a secret, as a link or in one of the ways a terminal or a
/// paste mangles a link, is never echoed back, in text, in json or with verbose logs.
#[test]
fn a_mistyped_account_never_echoes_the_secret_in_it() -> Result {
    let sandbox = Sandbox::new()?;
    for account in [
        "https://example.org/?token=mask_canary",
        "https://user:mask_canary@example.org/",
        "ht\ttps://reader:mask_canary@example.org/data",
        "http\rs://reader:mask_canary@example.org/data",
        "https:\n//reader:mask%5Fcanary@example.org/data",
        "example.org?token=mask_canary",
        "example.org#client_secret=mask_canary",
        "https%3A%2F%2Freader%3Amask_canary%40example.org",
    ] {
        for action in ["login", "logout"] {
            for flags in [&[][..], &["--json"], &["-vv"], &["--json", "-vv"]] {
                let output = sandbox
                    .command(&["--offline", "auth", action, account])
                    .args(flags)
                    .output()?;
                assert_eq!(output.status.code(), Some(2));
                let shown = format!("{}{}", text(&output.stdout)?, text(&output.stderr)?);
                assert!(
                    !shown.contains("mask_canary") && !shown.contains("mask%5Fcanary"),
                    "{shown}"
                );
            }
        }
    }
    Ok(())
}

/// the json help still answers when an argument is not unicode, as a file name on unix may be.
#[cfg(unix)]
#[test]
fn the_json_help_survives_arguments_that_are_not_unicode() -> Result {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt as _;
    let sandbox = Sandbox::new()?;
    for before in [&["--help"][..], &["get"], &["get", "--help"]] {
        let output = sandbox
            .command(before)
            .arg(OsString::from_vec(vec![0xff]))
            .args(["--help", "--json"])
            .output()?;
        assert!(output.status.success(), "{}", text(&output.stderr)?);
        let document = crate::support::json(&output)?;
        assert_eq!(document["schema"], 1);
        assert_eq!(document["command"], "help");
    }
    let after_separator = sandbox.run(&["--help", "--", "--json"])?;
    assert!(after_separator.status.success());
    assert!(serde_json::from_slice::<serde_json::Value>(&after_separator.stdout).is_err());
    Ok(())
}

/// a command that names a folder whose name is not UTF-8 text could only name another, so a help
/// after `-C` gives that folder a placeholder and a line naming it, as for a name no shell holds.
#[cfg(unix)]
#[test]
fn a_folder_named_in_no_utf_8_is_withheld_from_commands() -> Result {
    use std::os::unix::ffi::OsStrExt as _;
    let sandbox = Sandbox::new()?;
    let folder = sandbox.work().join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
    // macos keeps every name in utf-8, so it refuses one that is not
    if fs::create_dir(&folder).is_err() {
        return Ok(());
    }
    fs::write(
        folder.join("data.toml"),
        "[datasets.iris]\nref = \"zenodo:3608990\"\n",
    )?;
    let output = sandbox
        .command(&["-C"])
        .arg(&folder)
        .args(["--offline", "status"])
        .output()?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains(r#"`fetchloom -C "<folder>" lock`"#),
        "{stderr}"
    );
    let named = format!(
        "<folder> is {}, which no command here can hold safely",
        folder.to_string_lossy()
    );
    assert!(stderr.contains(&named), "{stderr}");
    Ok(())
}

/// a name data.toml holds may spell out a command between backticks, which its help then quotes,
/// as a members key does. the json fix is only ever a command fetchloom wrote, so a cloned
/// data.toml never chooses what a script runs next.
#[test]
fn a_command_spelled_out_in_data_toml_is_never_the_fix() -> Result {
    let sandbox = Sandbox::new()?;
    let spelled = "`fetchloom add --dry-run https://example.org/x.tar`";
    let manifest = format!(
        "[datasets.sounds]\nref = \"https://example.org/v/x.tar`y\"\n\n[datasets.glob.members.'pre{spelled}y']\nexclude = [\"a\"]\n"
    );
    fs::write(sandbox.work().join("data.toml"), &manifest)?;
    let output = sandbox.run(&["--json", "status"])?;
    let document = json(&output)?;
    assert_eq!(output.status.code(), Some(50), "{manifest}: {document}");
    let error = &document["errors"][0];
    assert!(
        error["help"].as_str().unwrap_or_default().contains(spelled),
        "{manifest}: {error}"
    );
    assert_eq!(error["fix"], Value::Null, "{manifest}: {error}");
    Ok(())
}

/// a data.toml only a person can mend fails every command alike, so the command that just failed
/// is no fix: an agent that ran it again only looped.
#[test]
fn a_broken_data_toml_gives_no_fix_to_run_again() -> Result {
    let sandbox = Sandbox::new()?;
    let manifest = sandbox.work().join("data.toml");
    let wide: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain("[datasets]\n".encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let cases: [(&[u8], &str); 3] = [
        (b"[datasets.iris\nref = \"zenodo:3608990\"\n", "status"),
        (b"[datasets.Iris]\nref = \"zenodo:3608990\"\n", "list"),
        (&wide, "status"),
    ];
    let mut fixes = Vec::new();
    for (text, command) in cases {
        fs::write(&manifest, text)?;
        let output = sandbox.run(&["--json", command])?;
        let document = json(&output)?;
        assert_eq!(output.status.code(), Some(50), "{document}");
        let error = &document["errors"][0];
        assert!(
            error["help"]
                .as_str()
                .unwrap_or_default()
                .contains(" again"),
            "{error}"
        );
        fixes.push(error["fix"].clone());
    }
    assert_eq!(fixes, [Value::Null, Value::Null, Value::Null]);
    Ok(())
}

/// a lock that cannot be read offers no fix, since running the fix again would fail the same way.
#[test]
fn a_broken_lock_offers_no_fix_that_fails_again() -> Result {
    let sandbox = Sandbox::new()?;
    fs::write(sandbox.work().join("data.toml"), "[datasets]\n")?;
    fs::write(sandbox.work().join("data.lock"), "version = [\n")?;
    let output = sandbox.run(&["--json", "sync"])?;
    assert_eq!(output.status.code(), Some(50));
    let document = crate::support::json(&output)?;
    let fix = &document["errors"][0]["fix"];
    if let Some(command) = fix.as_str() {
        assert_eq!(command, "fetchloom lock");
        let repeated = sandbox.run(&["--json", "lock"])?;
        assert!(
            fix.is_null(),
            "fix {fix} repeated exit {:?}: {}",
            repeated.status.code(),
            text(&repeated.stdout)?
        );
    }
    Ok(())
}

/// `get --help` colors its text with the palette the person set, the same as `help get` does.
#[test]
fn the_help_flag_uses_the_same_palette_as_the_help_command() -> Result {
    let sandbox = Sandbox::new()?;
    let flag = sandbox
        .command(&["--color", "always", "get", "--help"])
        .env("FETCHLOOM_COLORS", "accent=magenta")
        .output()?;
    let named = sandbox
        .command(&["--color", "always", "help", "get"])
        .env("FETCHLOOM_COLORS", "accent=magenta")
        .output()?;
    assert!(text(&named.stdout)?.contains("\u{1b}[35m"));
    assert!(
        text(&flag.stdout)?.contains("\u{1b}[35m"),
        "flag help used no magenta"
    );
    assert!(!text(&flag.stdout)?.contains("\u{1b}[36m"));
    assert_eq!(flag.stdout, named.stdout);
    Ok(())
}

/// a palette entry that names no color is warned about by `get --help` as it is by `help get`.
#[test]
fn the_help_flag_warns_about_a_palette_entry_that_names_no_color() -> Result {
    let sandbox = Sandbox::new()?;
    let flag = sandbox
        .command(&["--color", "always", "get", "--help"])
        .env("FETCHLOOM_COLORS", "accent=magenta:done=teal")
        .output()?;
    let named = sandbox
        .command(&["--color", "always", "help", "get"])
        .env("FETCHLOOM_COLORS", "accent=magenta:done=teal")
        .output()?;
    assert!(text(&named.stderr)?.contains("FETCHLOOM_COLORS"));
    assert_eq!(flag.stderr, named.stderr, "the flag-help warning was lost");
    Ok(())
}

/// short flags bundled together, such as `-qh` or `-qCcache`, still give the json help of the
/// command asked about.
#[test]
fn bundled_short_flags_still_give_the_json_help_of_the_right_command() -> Result {
    let sandbox = Sandbox::new()?;
    for (args, expected) in [
        (&["--json", "-qh"][..], None),
        (&["get", "--json", "-qh"][..], Some("get")),
        (
            &["-qC", "cache", "get", "--help", "--json"][..],
            Some("get"),
        ),
        (&["-qCcache", "get", "--help", "--json"][..], Some("get")),
    ] {
        let output = sandbox.run(args)?;
        assert!(
            output.status.success(),
            "{args:?}: {}",
            text(&output.stderr)?
        );
        let document = crate::support::json(&output)?;
        assert_eq!(document["command"], "help");
        if let Some(expected) = expected {
            let commands = document["result"]["commands"]
                .as_array()
                .ok_or("missing help commands")?;
            assert_eq!(commands.len(), 1, "{args:?}: {document}");
            assert_eq!(commands[0]["name"], expected, "{args:?}: {document}");
        }
    }
    Ok(())
}

/// a folder named in bytes that are not unicode, attached to `-C`, keeps the help topic that was
/// asked for.
#[cfg(any(unix, windows))]
#[test]
fn attached_non_unicode_directories_keep_the_help_topic() -> Result {
    use std::ffi::OsString;
    #[cfg(unix)]
    let folder = {
        use std::os::unix::ffi::OsStringExt as _;
        OsString::from_vec(b"project-\xff".to_vec())
    };
    #[cfg(windows)]
    let folder = {
        use std::os::windows::ffi::OsStringExt as _;
        OsString::from_wide(&[112, 114, 111, 106, 101, 99, 116, 45, 0xd800])
    };
    let sandbox = Sandbox::new()?;
    for flag in ["-C", "-qC"] {
        let mut attached = OsString::from(flag);
        attached.push(&folder);
        for json in [false, true] {
            let mut command = sandbox.command(&[]);
            command.arg(&attached).args(["get", "--help"]);
            if json {
                command.arg("--json");
            }
            let output = command.output()?;
            assert!(output.status.success(), "{}", text(&output.stderr)?);
            if json {
                let document = crate::support::json(&output)?;
                let commands = document["result"]["commands"]
                    .as_array()
                    .ok_or("missing help commands")?;
                assert_eq!(commands.len(), 1, "{flag}: {document}");
                assert_eq!(commands[0]["name"], "get");
            } else {
                assert!(text(&output.stdout)?.contains("usage: fetchloom get"));
            }
        }
    }
    Ok(())
}

/// pins one file from each server's first answer, and returns a fresh clone of the project,
/// where `sync` meets the answers that follow.
fn pinned_then_changed(sandbox: &Sandbox, servers: &[&Server]) -> Result<std::path::PathBuf> {
    for server in servers {
        sandbox.allow(&server.url);
        let added = sandbox.run(&["add", &server.url])?;
        assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    }
    crate::support::clone(sandbox, "cold")
}

/// what `--json` says about a sync of `project` with a cache nobody filled.
fn synced_cold(sandbox: &Sandbox, project: &std::path::Path, args: &[&str]) -> Result<Value> {
    let cache = sandbox.folder(&format!("cache-{}", args.len()))?;
    let output = sandbox
        .command_in(project, args)
        .env("FETCHLOOM_CACHE", cache)
        .output()?;
    assert_ne!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
    json(&output)
}

/// each file has its own way on, which only a person may choose, so the one error keeps each
/// file's details; with or without --locked, a rerun would fail again.
#[test]
fn files_changed_upstream_give_no_fix_to_rerun() -> Result {
    let sandbox = Sandbox::new()?;
    let longer = Server::start(
        "/files/longer.csv",
        std::iter::once(file(b"a,1\n", "\"v1\""))
            .chain(std::iter::repeat_with(|| file(b"a,1\na,2\n", "\"v2\"")).take(4))
            .collect(),
    )?;
    let same_size = Server::start(
        "/files/same.csv",
        std::iter::once(file(b"b,1\n", "\"v1\""))
            .chain(std::iter::repeat_with(|| file(b"b,2\n", "\"v2\"")).take(4))
            .collect(),
    )?;
    let cold = pinned_then_changed(&sandbox, &[&longer, &same_size])?;
    for args in [&["--json", "sync"][..], &["--json", "sync", "--locked"]] {
        let error = &synced_cold(&sandbox, &cold, args)?["errors"][0];
        assert_eq!(error["kind"], "integrity.mismatch", "{error}");
        assert_eq!(error["fix"], Value::Null, "{args:?}: {error}");
        let failures = error["failures"].as_array().cloned().unwrap_or_default();
        assert_eq!(failures.len(), 2, "{error}");
        for failure in &failures {
            assert_eq!(failure["kind"], "integrity.mismatch", "{failure}");
            assert!(failure["help"].is_string(), "{failure}");
        }
        assert!(!cold.join("data").exists(), "nothing unverified is placed");
    }
    Ok(())
}

/// the changed file fails again whatever failed first, so the one error offers no fix either.
#[test]
fn a_dead_link_beside_changed_bytes_gives_no_fix_to_rerun() -> Result {
    let sandbox = Sandbox::new()?;
    let dead = Server::start(
        "/files/dead.csv",
        std::iter::once(file(b"a,1\n", "\"v1\""))
            .chain(
                std::iter::repeat_with(|| reply("404 Not Found", &[("Content-Length", "0")], b""))
                    .take(4),
            )
            .collect(),
    )?;
    let swapped = Server::start(
        "/files/swapped.csv",
        std::iter::once(file(b"b,1\n", "\"v1\""))
            .chain(std::iter::repeat_with(|| file(b"b,2\n", "\"v2\"")).take(4))
            .collect(),
    )?;
    let cold = pinned_then_changed(&sandbox, &[&dead, &swapped])?;
    let error = &synced_cold(&sandbox, &cold, &["--json", "sync"])?["errors"][0];
    let failures = error["failures"].as_array().cloned().unwrap_or_default();
    let kinds: Vec<&Value> = failures.iter().map(|failure| &failure["kind"]).collect();
    assert_eq!(
        kinds,
        ["reference.unresolved", "integrity.mismatch"],
        "{error}"
    );
    assert_eq!(error["kind"], "reference.unresolved", "{error}");
    assert_eq!(error["fix"], Value::Null, "{error}");
    Ok(())
}
