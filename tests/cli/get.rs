//! `fetchloom get`: one link into one folder, or into the one file `-o` names, through the cache.

use std::fs;
use std::process::{Child, Stdio};

use crate::support::{
    Part, Result, Running, Sandbox, Server, delete_folder, file, held_mark, json, link_folder,
    partial_files, reply, text, wait_until, work_names, zip_of,
};

const IRIS: &[u8] =
    b"sepal_length,sepal_width,petal_length,petal_width,species\n5.1,3.5,1.4,0.2,setosa\n";
const PATH: &str = "/records/3608990/files/iris.csv";

/// a get puts the file in a folder named for it, prints that folder on stdout and says so on stderr.
#[test]
fn a_link_lands_in_a_folder_named_after_its_file() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let output = sandbox.run(&["get", &server.url])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    let folder = sandbox.work().join("iris");
    assert_eq!(text(&output.stdout)?, format!("{}\n", folder.display()));
    assert_eq!(fs::read(folder.join("iris.csv"))?, IRIS);
    sandbox
        .placed_filters(&stderr)?
        .bind(|| insta::assert_snapshot!(stderr));
    Ok(())
}

/// the file a get puts in a folder is read-only, which a person at a terminal hears of with how to
/// edit it, since an editor's permission denied says nothing of why.
#[cfg(target_os = "linux")]
#[test]
fn a_get_at_a_terminal_says_its_file_is_read_only() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let Some(screen) = sandbox.on_a_terminal(&["get", &server.url])? else {
        return Ok(());
    };
    // a disk that clones, as btrfs does, gives a file of its own, which protects no cache's copy
    let reason = if screen.contains(" · linked to the cache") {
        ", which protects the cache's copy"
    } else {
        ""
    };
    assert!(
        screen.contains(&format!("\n  hint: the file is read-only{reason}: to edit it, write a file of your own with -o <file>, or copy it and make the copy writable\n")),
        "{screen}"
    );
    Ok(())
}

/// a file a get copied or cloned is read-only as well, but writing to it could not harm the cache,
/// so its hint gives no such reason: only a hard link is the cache's copy itself.
#[cfg(target_os = "linux")]
#[test]
fn a_copied_get_says_its_file_is_read_only_without_the_cache_s_reason() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    // a folder a sync service watches gets a copy or a clone, never a link
    let mut get = sandbox.command(&["get", &server.url]);
    get.env("OneDrive", sandbox.work());
    let Some(screen) = sandbox.on_a_terminal_running(&get)? else {
        return Ok(());
    };
    assert!(
        screen.contains("\n  hint: the file is read-only: to edit it, write a file of your own with -o <file>, or copy it and make the copy writable\n"),
        "{screen}"
    );
    assert!(!screen.contains("protects the cache's copy"), "{screen}");
    Ok(())
}

/// a hugging face dataset, `lab/flowers`, holding a card, `Iris.csv` and `data/train.csv`: its
/// hub, which lists the whole tree or the `data` folder alone, and the server of `Iris.csv`.
#[cfg(debug_assertions)]
pub(crate) fn flowers() -> Result<(crate::support::Routes, crate::support::Routes)> {
    let card = b"# flowers\n".as_slice();
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let answer = |body: serde_json::Value| {
        reply(
            "200 OK",
            &[("Content-Type", "application/json")],
            body.to_string().as_bytes(),
        )
    };
    let hub = crate::support::Routes::start(vec![
        (
            "/api/datasets/lab/flowers/revision/main?expand=sha&expand=gated&expand=private&expand=tags&expand=cardData".to_owned(),
            answer(serde_json::json!({"id": "lab/flowers", "sha": commit, "tags": []})),
        ),
        (
            format!("/api/datasets/lab/flowers/tree/{commit}?recursive=true"),
            answer(serde_json::json!([
                {"type": "file", "oid": "1", "size": card.len(), "path": "README.md"},
                {"type": "file", "oid": "2", "size": IRIS.len(), "path": "Iris.csv"},
                {"type": "file", "oid": "3", "size": IRIS.len(), "path": "data/train.csv"},
            ])),
        ),
        (
            format!("/api/datasets/lab/flowers/tree/{commit}/data?recursive=true"),
            answer(serde_json::json!([
                {"type": "file", "oid": "3", "size": IRIS.len(), "path": "data/train.csv"},
            ])),
        ),
    ])?;
    let files = crate::support::Routes::start(vec![(
        format!("/huggingface.co/datasets/lab/flowers/resolve/{commit}/Iris.csv"),
        file(IRIS, "\"r\""),
    )])?;
    Ok((hub, files))
}

/// `--select` keeping one file of a dataset puts it in a folder named after the dataset, as a get
/// of the whole dataset does. the dry run says the same folder, also when the source listed
/// only the selected file's folder. a link to that one file still names the folder after the
/// file, as any link to one file does.
#[cfg(debug_assertions)]
#[test]
fn a_file_selected_from_a_dataset_lands_in_the_datasets_folder() -> Result {
    let sandbox = Sandbox::new()?;
    let (hub, files) = flowers()?;
    let folder = |args: &[&str]| -> Result<String> {
        let output = sandbox
            .command(args)
            .env("FETCHLOOM_TEST_HF_API", &hub.url)
            .env("FETCHLOOM_TEST_HOSTS", &files.url)
            .output()?;
        let document = json(&output)?;
        assert_eq!(output.status.code(), Some(0), "{args:?}: {document}");
        Ok(document["result"]["folder"]
            .as_str()
            .unwrap_or_default()
            .to_owned())
    };
    let dataset = "hf:datasets/lab/flowers";
    let flowers = sandbox.work().join("flowers");
    for select in ["Iris.csv", "data/train.csv"] {
        let dry = ["--json", "get", dataset, "--select", select, "--dry-run"];
        assert_eq!(folder(&dry)?, flowers.display().to_string(), "{select}");
    }
    let selected = ["--json", "get", dataset, "--select", "Iris.csv"];
    assert_eq!(folder(&selected)?, flowers.display().to_string());
    assert_eq!(fs::read(flowers.join("Iris.csv"))?, IRIS);
    let link = "https://huggingface.co/datasets/lab/flowers/blob/main/Iris.csv";
    let named = sandbox.work().join("Iris");
    assert_eq!(
        folder(&["--json", "get", link])?,
        named.display().to_string()
    );
    assert_eq!(fs::read(named.join("Iris.csv"))?, IRIS);
    Ok(())
}

/// a placed file swapped for other bytes of the same size and time is not taken for the original,
/// so size and time alone never vouch for it.
#[test]
fn a_file_with_the_same_size_and_time_but_other_bytes_is_not_taken_for_it() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    assert_eq!(sandbox.run(&["get", &server.url])?.status.code(), Some(0));
    let placed = sandbox.work().join("iris").join("iris.csv");
    let time = fs::metadata(&placed)?.modified()?;
    let mut permissions = fs::metadata(&placed)?.permissions();
    #[expect(
        clippy::permissions_set_readonly_false,
        reason = "only a writable file can be removed on windows"
    )]
    permissions.set_readonly(false);
    fs::set_permissions(&placed, permissions)?;
    fs::remove_file(&placed)?;
    fs::write(&placed, vec![b'x'; IRIS.len()])?;
    fs::File::options()
        .write(true)
        .open(&placed)?
        .set_modified(time)?;
    let output = sandbox.run(&["--json", "get", &server.url])?;
    assert_eq!(output.status.code(), Some(50), "{}", text(&output.stdout)?);
    assert_eq!(json(&output)?["errors"][0]["kind"], "local.not_empty");
    assert_eq!(
        fs::read(&placed)?,
        vec![b'x'; IRIS.len()],
        "nothing of yours is replaced"
    );
    Ok(())
}

/// `--json` prints one document on one line, with nothing on stderr.
#[test]
fn json_describes_the_run_and_nothing_else() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let output = sandbox.run(&["--json", "get", &server.url])?;
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr)?);
    assert_eq!(
        text(&output.stdout)?.lines().count(),
        1,
        "one document on one line"
    );
    let mut document = json(&output)?;
    // what differs between machines is checked here, so the snapshot holds what never does
    let folder = std::mem::replace(&mut document["result"]["folder"], "[folder]".into());
    assert_eq!(folder, sandbox.work().join("iris").display().to_string());
    let links = sandbox.links()?;
    let (expected, counter) = if links.reflinks_read_only() {
        ("reflink", "reflinks")
    } else if links.hardlink {
        ("hardlink", "hardlinks")
    } else {
        ("copy", "copies")
    };
    let method = std::mem::replace(
        &mut document["result"]["files"][0]["method"],
        "[method]".into(),
    );
    assert_eq!(method, expected);
    let item = &mut document["result"]["items"][0];
    assert_eq!(
        std::mem::replace(&mut item["folder"], "[folder]".into()),
        folder
    );
    assert_eq!(
        std::mem::replace(&mut item["files"][0]["method"], "[method]".into()),
        expected
    );
    let work = &mut document["work"];
    for key in ["reflinks", "hardlinks", "copies"] {
        assert_eq!(work[key], u64::from(key == counter), "{key}");
        work[key] = "[varies]".into();
    }
    work["elapsed_ms"] = "[varies]".into();
    let pretty = serde_json::to_string_pretty(&document)?;
    sandbox.filters().bind(|| insta::assert_snapshot!(pretty));
    Ok(())
}

/// a second get asks the server whether the file changed, by its etag, and moves no bytes when it
/// did not.
#[test]
fn a_second_run_moves_zero_bytes() -> Result {
    let sandbox = Sandbox::new()?;
    let unchanged = reply("304 Not Modified", &[("ETag", "\"v1\"")], b"");
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), unchanged])?;
    let first = json(&sandbox.run(&["--json", "get", &server.url])?)?;
    assert_eq!(first["work"]["requests"], 1);
    assert_eq!(first["work"]["bytes_down"], IRIS.len());
    assert_eq!(first["work"]["objects_written"], 1);

    let output = sandbox.run(&["get", &server.url])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    let asked = &server.requests()[1];
    assert!(asked.contains("if-none-match: \"v1\""), "{asked}");
    sandbox.filters().bind(|| insta::assert_snapshot!(stderr));
    Ok(())
}

/// a file placed from bytes the cache already held is counted as placed from the cache and
/// downloads nothing.
#[test]
fn files_placed_from_bytes_the_cache_held_are_counted() -> Result {
    let sandbox = Sandbox::new()?;
    let unchanged = reply("304 Not Modified", &[("ETag", "\"v1\"")], b"");
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), unchanged])?;
    let first = json(&sandbox.run(&["--json", "get", &server.url])?)?;
    assert_eq!(first["work"]["placed_from_cache"], 0, "{first}");
    let again = json(&sandbox.run(&["--json", "get", &server.url, "--dir", "again"])?)?;
    assert_eq!(again["work"]["bytes_down"], 0, "{again}");
    assert_eq!(again["work"]["placed_from_cache"], 1, "{again}");
    Ok(())
}

/// a download cut off partway goes on with a range request and keeps the bytes it had, even in a
/// debug build told it runs as another user.
#[test]
fn a_dropped_connection_resumes_where_it_stopped() -> Result {
    let body: Vec<u8> = (0..100_000u32).flat_map(u32::to_le_bytes).collect();
    let cut = 150_000;
    let length = body.len().to_string();
    let rest = (body.len() - cut).to_string();
    let range = format!("bytes {cut}-{}/{}", body.len() - 1, body.len());
    // a debug build told it runs as another user still goes on with the bytes it brought itself
    for (options, placed, euid) in [
        (&[][..], "big/big.bin", None),
        (&["-o", "big.bin"], "big.bin", None),
        (&[][..], "big/big.bin", Some("3999999999")),
    ] {
        let sandbox = Sandbox::new()?;
        let server = Server::start(
            "/big.bin",
            vec![
                reply(
                    "200 OK",
                    &[("Content-Length", &length), ("ETag", "\"v1\"")],
                    &body[..cut],
                ),
                reply(
                    "206 Partial Content",
                    &[
                        ("Content-Length", &rest),
                        ("Content-Range", &range),
                        ("ETag", "\"v1\""),
                    ],
                    &body[cut..],
                ),
            ],
        )?;
        let mut command = sandbox.command(&[&["--json", "get", &server.url][..], options].concat());
        if let Some(euid) = euid {
            command.env("FETCHLOOM_TEST_EUID", euid);
        }
        let output = command.output()?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
        let work = &json(&output)?["work"];
        assert_eq!(work["requests"], 2, "{placed}");
        assert_eq!(work["retries"], 1, "{placed}");
        assert_eq!(work["resumes"], 1, "{placed}");
        assert_eq!(
            work["bytes_down"],
            body.len(),
            "{placed}: no byte is downloaded twice"
        );
        assert_eq!(fs::read(sandbox.work().join(placed))?, body, "{placed}");
        let resumed = &server.requests()[1];
        assert!(
            resumed.contains(&format!("range: bytes={cut}-")),
            "{resumed}"
        );
        assert!(resumed.contains("if-range: \"v1\""), "{resumed}");
    }
    Ok(())
}

/// a try that cannot go on from the bytes an earlier try of the run brought starts over, and says
/// why. the cases are a server that sent the whole file again, as a whole answer or as a part
/// from its first byte, whatever its `Accept-Ranges` says. another is a file that changed on the
/// server. a third is what the server sent that names no version a request for the rest may name.
#[test]
fn a_try_that_starts_over_says_why() -> Result {
    let body: Vec<u8> = (0..100_000u32).flat_map(u32::to_le_bytes).collect();
    let changed: Vec<u8> = body.iter().map(|byte| byte ^ 0xff).collect();
    let cut = 150_000;
    let length = body.len().to_string();
    let whole = |version: &str, ranges: &str, bytes: &[u8]| {
        let mut headers = vec![("Content-Length", length.as_str()), ("ETag", version)];
        if !ranges.is_empty() {
            headers.push(("Accept-Ranges", ranges));
        }
        reply("200 OK", &headers, bytes)
    };
    let all = format!("bytes 0-{}/{length}", body.len() - 1);
    let from_the_start = || {
        let headers = [
            ("Content-Length", length.as_str()),
            ("Content-Range", all.as_str()),
            ("ETag", "\"v1\""),
        ];
        reply("206 Partial Content", &headers, &body)
    };
    let again = "since the server sent the whole file again instead of the rest";
    let tagged = [("ETag", "\"v1\"")];
    let weak = [
        ("ETag", "W/\"v1\""),
        ("Last-Modified", "Sun, 01 Nov 2026 10:00:00 GMT"),
        ("Date", "Sun, 01 Nov 2026 11:00:00 GMT"),
    ];
    let fresh = [
        ("Last-Modified", "Sun, 01 Nov 2026 10:00:00 GMT"),
        ("Date", "Sun, 01 Nov 2026 10:00:05 GMT"),
    ];
    let unproven = |what: &str| format!("since nothing shows they are the same file: {what}");
    for (first, answers, expected, why) in [
        (
            &tagged[..],
            vec![whole("\"v1\"", "", &body)],
            &body,
            again.to_owned(),
        ),
        (
            &tagged[..],
            vec![whole("\"v1\"", "bytes", &body)],
            &body,
            again.to_owned(),
        ),
        (
            &tagged[..],
            vec![from_the_start(), whole("\"v1\"", "bytes", &body)],
            &body,
            again.to_owned(),
        ),
        (
            &tagged[..],
            vec![whole("\"v2\"", "", &changed)],
            &changed,
            "since the file changed on the server".to_owned(),
        ),
        (
            &weak[..],
            vec![whole("W/\"v1\"", "", &body)],
            &body,
            unproven("the server's ETag is weak, which cannot vouch for part of a file"),
        ),
        (
            &fresh[..],
            vec![reply("200 OK", &[("Content-Length", &length)], &body)],
            &body,
            unproven(
                "the server's Last-Modified is less than a minute before its Date, too close to tell versions apart",
            ),
        ),
    ] {
        let sandbox = Sandbox::new()?;
        let mut head = vec![("Content-Length", length.as_str())];
        head.extend_from_slice(first);
        let mut responses = vec![reply("200 OK", &head, &body[..cut])];
        responses.extend(answers);
        let server = Server::start("/big.bin", responses)?;
        let output = sandbox.run(&["get", &server.url, "-o", "big.bin"])?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let restarts: Vec<&str> = stderr
            .lines()
            .filter(|line| line.contains("Restarting"))
            .collect();
        assert_eq!(
            restarts,
            [format!(
                " Restarting big.bin · the 146.5 KiB downloaded so far cannot be continued, {why}"
            )],
            "{stderr}"
        );
        assert_eq!(&fs::read(sandbox.work().join("big.bin"))?, expected);
    }
    Ok(())
}

/// a request for the rest answered with no part, as a 416 that states no length, or with a part
/// from another byte, starts over. it says the server did not send what was asked, not that the
/// file changed.
#[test]
fn a_try_answered_with_another_part_than_asked_starts_over_and_says_so() -> Result {
    let body: Vec<u8> = (0..100_000u32).flat_map(u32::to_le_bytes).collect();
    let cut = 150_000;
    let moved = cut + 4096;
    let length = body.len().to_string();
    let rest = (body.len() - moved).to_string();
    let range = format!("bytes {moved}-{}/{length}", body.len() - 1);
    let tagged = [("Content-Length", length.as_str()), ("ETag", "\"v1\"")];
    let ranged = [
        ("Content-Length", length.as_str()),
        ("ETag", "\"v1\""),
        ("Accept-Ranges", "bytes"),
    ];
    let elsewhere = [
        ("Content-Length", rest.as_str()),
        ("Content-Range", range.as_str()),
        ("ETag", "\"v1\""),
    ];
    for answer in [
        reply("416 Range Not Satisfiable", &[("Content-Length", "0")], b""),
        reply("206 Partial Content", &elsewhere, &body[moved..]),
    ] {
        let sandbox = Sandbox::new()?;
        let server = Server::start(
            "/big.bin",
            vec![
                reply("200 OK", &tagged, &body[..cut]),
                answer,
                reply("200 OK", &ranged, &body),
            ],
        )?;
        let output = sandbox.run(&["get", &server.url, "-o", "big.bin"])?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let restarts: Vec<&str> = stderr
            .lines()
            .filter(|line| line.contains("Restarting"))
            .collect();
        assert_eq!(
            restarts,
            [
                " Restarting big.bin · the 146.5 KiB downloaded so far cannot be continued, since the server did not send the rest as asked"
            ],
            "{stderr}"
        );
        assert_eq!(fs::read(sandbox.work().join("big.bin"))?, body);
    }
    Ok(())
}

/// pieces from two answers that do not make the file data.lock pins start over once, and the
/// start over says so, not that the file changed on the server.
#[test]
fn a_file_whose_pieces_miss_its_pin_starts_over_and_says_so() -> Result {
    let body: Vec<u8> = (0..100_000u32).flat_map(u32::to_le_bytes).collect();
    let cut = 150_000;
    let length = body.len().to_string();
    let mut spoiled = body.clone();
    spoiled[cut + 10] ^= 0xff;
    let rest = (body.len() - cut).to_string();
    let range = format!("bytes {cut}-{}/{length}", body.len() - 1);
    let tagged = [("Content-Length", length.as_str()), ("ETag", "\"v1\"")];
    let part = [
        ("Content-Length", rest.as_str()),
        ("Content-Range", range.as_str()),
        ("ETag", "\"v1\""),
    ];
    let server = Server::start(
        "/big.bin",
        vec![
            reply("200 OK", &tagged, &body),
            reply("200 OK", &tagged, &body[..cut]),
            reply("206 Partial Content", &part, &spoiled[cut..]),
            reply("200 OK", &tagged, &body),
        ],
    )?;
    let sandbox = Sandbox::new()?;
    sandbox.allow(&server.url);
    let added = sandbox.run(&["add", &server.url, "--as", "big"])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    delete_folder(&sandbox.cache())?;
    delete_folder(&sandbox.work().join("data"))?;
    let output = sandbox.run(&["sync"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains(" Restarting big/big.bin · the 390.6 KiB downloaded so far cannot be continued, since the pieces it came in did not match its hash"),
        "{stderr}"
    );
    assert_eq!(fs::read(sandbox.work().join("data/big/big.bin"))?, body);
    Ok(())
}

/// pieces from two answers that miss the hash `--sha256` gives start over once, from the first
/// byte, as a pinned file's do, and the file the whole answer brings is kept.
#[test]
fn pieces_that_miss_the_stated_sha256_start_over_once() -> Result {
    let body: Vec<u8> = (0..100_000u32).flat_map(u32::to_le_bytes).collect();
    let cut = 150_000;
    let length = body.len().to_string();
    let mut spoiled = body.clone();
    spoiled[cut + 10] ^= 0xff;
    let rest = (body.len() - cut).to_string();
    let range = format!("bytes {cut}-{}/{length}", body.len() - 1);
    let tagged = [("Content-Length", length.as_str()), ("ETag", "\"v1\"")];
    let part = [
        ("Content-Length", rest.as_str()),
        ("Content-Range", range.as_str()),
        ("ETag", "\"v1\""),
    ];
    let sha256 = crate::support::sha256_hex(&body);
    for (place, placed) in [
        (["-o", "big.bin"], "big.bin"),
        (["-d", "out"], "out/big.bin"),
    ] {
        let sandbox = Sandbox::new()?;
        let server = Server::start(
            "/big.bin",
            vec![
                reply("200 OK", &tagged, &body[..cut]),
                reply("206 Partial Content", &part, &spoiled[cut..]),
                reply("200 OK", &tagged, &body),
            ],
        )?;
        let mut command = vec!["get", server.url.as_str(), "--sha256", sha256.as_str()];
        command.extend_from_slice(&place);
        let output = sandbox.run(&command)?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(0), "{place:?}: {stderr}");
        let restarts: Vec<&str> = stderr
            .lines()
            .filter(|line| line.contains("Restarting"))
            .collect();
        assert_eq!(
            restarts,
            [
                " Restarting big.bin · the 390.6 KiB downloaded so far cannot be continued, since the pieces it came in did not match its hash"
            ],
            "{place:?}: {stderr}"
        );
        let asked = server.requests();
        assert_eq!(asked.len(), 3, "{place:?}: {asked:?}");
        assert!(
            asked[1].contains(&format!("range: bytes={cut}-")) && !asked[2].contains("range:"),
            "{place:?}: {asked:?}"
        );
        assert_eq!(fs::read(sandbox.work().join(placed))?, body, "{place:?}");
    }
    Ok(())
}

/// a try that finds the bytes an earlier try kept are no longer as it left them on this disk starts
/// over, and says that is why, not that the file changed on the server.
#[test]
fn a_try_that_finds_its_bytes_changed_on_this_disk_says_so() -> Result {
    let body: Vec<u8> = (0..100_000u32).flat_map(u32::to_le_bytes).collect();
    let length = body.len().to_string();
    let cut = 150_000;
    let sandbox = Sandbox::new()?;
    let cache = sandbox.cache();
    // after the first try kept its bytes, before the second reads its answer
    let spoil = Part::Action(Box::new(move || {
        for part in partial_files(&cache) {
            if part
                .extension()
                .is_some_and(|extension| extension == "part")
                && let Ok(mut bytes) = fs::read(&part)
                && let Some(first) = bytes.first_mut()
            {
                *first ^= 0xff;
                let _ = fs::write(&part, bytes);
            }
        }
    }));
    let rest = format!("bytes {cut}-{}/{length}", body.len() - 1);
    let rest_length = (body.len() - cut).to_string();
    let mut second = vec![spoil];
    second.extend(reply(
        "206 Partial Content",
        &[
            ("Content-Length", &rest_length),
            ("Content-Range", &rest),
            ("ETag", "\"v1\""),
        ],
        &body[cut..],
    ));
    let whole = [("Content-Length", length.as_str()), ("ETag", "\"v1\"")];
    let server = Server::start(
        "/big.bin",
        vec![
            reply("200 OK", &whole, &body[..cut]),
            second,
            reply("200 OK", &whole, &body),
        ],
    )?;
    let output = sandbox.run(&["get", &server.url, "-o", "big.bin"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    let restarts: Vec<&str> = stderr
        .lines()
        .filter(|line| line.contains("Restarting"))
        .collect();
    assert_eq!(
        restarts,
        [
            " Restarting big.bin · the 146.5 KiB downloaded so far cannot be continued, since they are no longer as the download left them on this disk"
        ],
        "{stderr}"
    );
    assert_eq!(fs::read(sandbox.work().join("big.bin"))?, body);
    Ok(())
}

/// how many files the cache's object store holds.
fn objects(sandbox: &Sandbox) -> usize {
    fs::read_dir(sandbox.cache().join("objects"))
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|fan| fs::read_dir(fan.path()).into_iter().flatten().flatten())
        .count()
}

/// `-o` writes that one file, writable, with no other name for its bytes, and keeps nothing in the
/// cache.
#[test]
fn output_writes_exactly_that_file_writable_and_alone() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let output = sandbox.run(&["get", &server.url, "-o", "data.csv"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    let placed = sandbox.work().join("data.csv");
    assert_eq!(text(&output.stdout)?, format!("{}\n", placed.display()));
    assert_eq!(fs::read(&placed)?, IRIS);
    let metadata = fs::metadata(&placed)?;
    assert!(
        !metadata.permissions().readonly(),
        "the file is yours to edit"
    );
    #[cfg(unix)]
    assert_eq!(
        std::os::unix::fs::MetadataExt::nlink(&metadata),
        1,
        "no other name shares its bytes"
    );
    assert_eq!(work_names(&sandbox)?, ["data.csv"]);
    assert_eq!(objects(&sandbox), 0, "a one-off keeps no copy in the cache");
    sandbox.filters().bind(|| insta::assert_snapshot!(stderr));
    Ok(())
}

/// moving writes the bytes once, however large, also into folders `-o` names that are not there
/// yet. windows copies, since fetchloom cannot count a file's names there.
#[test]
fn output_moves_a_one_off_out_of_the_cache() -> Result {
    for path in ["data.csv", "new/sub/data.csv"] {
        let sandbox = Sandbox::new()?;
        let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
        let output = sandbox.run(&["--json", "get", &server.url, "-o", path])?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
        let document = json(&output)?;
        let method = &document["result"]["files"][0]["method"];
        if cfg!(unix) {
            assert_eq!(method, "move", "{path}");
            for key in ["reflinks", "hardlinks", "copies"] {
                assert_eq!(document["work"][key], 0, "{path}: {key}");
            }
        } else {
            assert_ne!(method, "move");
        }
        assert_eq!(fs::read(sandbox.work().join(path))?, IRIS);
        assert_eq!(objects(&sandbox), 0);
    }
    Ok(())
}

/// the line must not say the cache holds those bytes, which it no longer does.
#[test]
fn a_304_after_a_one_off_left_the_cache_says_what_the_server_serves() -> Result {
    let sandbox = Sandbox::new()?;
    let unchanged = reply("304 Not Modified", &[("ETag", "\"v1\"")], b"");
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), unchanged])?;
    let first = sandbox.run(&["get", &server.url, "-o", "data.csv"])?;
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr)?);
    assert_eq!(objects(&sandbox), 0, "the one-off moved out");
    let output = sandbox.run(&["get", &server.url, "-o", "data.csv"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert!(server.requests()[1].contains("if-none-match: \"v1\""));
    assert!(
        stderr.contains("Checked iris.csv · 127.0.0.1 still serves the bytes downloaded last time"),
        "{stderr}"
    );
    Ok(())
}

/// another run may take the bytes out of the cache while this one asks whether they changed, as
/// a one-off `-o` of another link to the same bytes does: this run downloads them again.
#[test]
fn bytes_another_run_took_from_the_cache_meanwhile_are_downloaded_again() -> Result {
    let sandbox = Sandbox::new()?;
    let taken = crate::support::object(&sandbox.cache(), IRIS);
    let mut unchanged = vec![Part::Action(Box::new(move || {
        let _ = crate::support::delete(&taken);
    }))];
    unchanged.extend(reply("304 Not Modified", &[("ETag", "\"v1\"")], b""));
    let server = Server::start(
        PATH,
        vec![file(IRIS, "\"v1\""), unchanged, file(IRIS, "\"v1\"")],
    )?;
    let first = sandbox.run(&["get", &server.url, "--dir", "kept"])?;
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr)?);
    assert_eq!(
        objects(&sandbox),
        1,
        "a folder's files keep their bytes cached"
    );
    let output = sandbox.run(&["get", &server.url, "-o", "data.csv"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains("Restarting iris.csv · its bytes left the cache before they were saved"),
        "{stderr}"
    );
    let asked = server.requests();
    assert!(asked[1].contains("if-none-match: \"v1\""), "{}", asked[1]);
    assert_eq!(asked.len(), 3, "{stderr}");
    assert_eq!(fs::read(sandbox.work().join("data.csv"))?, IRIS);
    Ok(())
}

/// `-o` copies bytes a project needs out of the cache instead of moving them, so they stay cached.
#[test]
fn output_copies_bytes_a_project_needs_and_keeps_them_cached() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    crate::support::added(&sandbox, &server)?;
    // the project's pin stays while the cache loses the bytes, so get downloads them again
    for shard in fs::read_dir(sandbox.cache().join("objects"))? {
        let shard = shard?.path();
        if shard.is_dir() {
            for object in fs::read_dir(&shard)? {
                crate::support::delete(&object?.path())?;
            }
        }
    }
    let output = sandbox.run(&["--json", "get", &server.url, "-o", "data.csv"])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    assert_ne!(json(&output)?["result"]["files"][0]["method"], "move");
    assert_eq!(fs::read(sandbox.work().join("data.csv"))?, IRIS);
    assert_eq!(objects(&sandbox), 1, "the project's bytes stay cached");
    Ok(())
}

/// a registered project whose data.toml is gone needs nothing, as gc forgets it.
#[test]
fn output_moves_a_one_off_though_a_registered_project_is_gone() -> Result {
    let sandbox = Sandbox::new()?;
    let pinned = Server::start(PATH, vec![file(b"a,b\n", "\"p1\"")])?;
    let gone = sandbox.folder("gone")?;
    let added = sandbox.command_in(&gone, &["add", &pinned.url]).output()?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    fs::remove_file(gone.join("data.toml"))?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let output = sandbox.run(&["--json", "get", &server.url, "-o", "data.csv"])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    let document = json(&output)?;
    if cfg!(unix) {
        assert_eq!(document["result"]["files"][0]["method"], "move");
        assert_eq!(document["work"]["copies"], 0);
    }
    assert_eq!(fs::read(sandbox.work().join("data.csv"))?, IRIS);
    Ok(())
}

/// the error also offers another path, and comes before any request or write.
#[test]
fn output_beneath_a_file_names_the_file_in_the_way() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let data = sandbox.work().join("data");
    fs::create_dir(&data)?;
    fs::write(data.join("py.csv"), b"mine")?;
    let output = sandbox.run(&["--json", "get", &server.url, "-o", "data/py.csv/x.csv"])?;
    assert_eq!(output.status.code(), Some(50), "{}", text(&output.stdout)?);
    let document = json(&output)?;
    let error = &document["errors"][0];
    assert_eq!(error["kind"], "local.io");
    assert_eq!(
        error["message"],
        "cannot write data/py.csv/x.csv: data/py.csv is a file, not a folder"
    );
    // a path with a backslash between folders is quoted for powershell and cmd
    let instead = if cfg!(windows) {
        r#""data\x.csv""#
    } else {
        "data/x.csv"
    };
    assert_eq!(
        error["help"],
        format!(
            "choose another name with -o, such as `-o {instead}`, or rename data/py.csv so a folder can take its name"
        )
    );
    assert!(server.requests().is_empty(), "nothing is downloaded");
    assert_eq!(fs::read(data.join("py.csv"))?, b"mine");
    assert_eq!(work_names(&sandbox)?, ["data"]);
    assert_eq!(objects(&sandbox), 0);
    Ok(())
}

/// `-o` leaves an archive packed, and makes the folders its path names.
#[test]
fn output_keeps_an_archive_packed() -> Result {
    let sandbox = Sandbox::new()?;
    let bytes = zip_of(&[("iris.csv", IRIS)])?;
    let server = Server::start("/iris.zip", vec![file(&bytes, "\"z1\"")])?;
    let output = sandbox.run(&["get", &server.url, "-o", "packed/iris.zip"])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    assert_eq!(
        fs::read(sandbox.work().join("packed").join("iris.zip"))?,
        bytes
    );
    assert_eq!(
        work_names(&sandbox)?,
        ["packed"],
        "-o makes the folders it names"
    );
    Ok(())
}

/// a file holding the named bytes is kept, and one holding other bytes is refused.
#[test]
fn output_with_a_known_sha256_decides_about_a_file_there_before_any_request() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    for (bytes, code) in [(IRIS, 0), (&b"mine"[..], 50)] {
        fs::write(sandbox.work().join("data.csv"), bytes)?;
        let output = sandbox.run(&[
            "--json",
            "get",
            &server.url,
            "-o",
            "data.csv",
            "--sha256",
            IRIS_SHA256,
        ])?;
        assert_eq!(
            output.status.code(),
            Some(code),
            "{}",
            text(&output.stdout)?
        );
        assert_eq!(fs::read(sandbox.work().join("data.csv"))?, bytes);
    }
    assert!(server.requests().is_empty(), "{:?}", server.requests());
    Ok(())
}

/// the help leads with checking the hash rather than with `--force`.
#[test]
fn output_with_another_sha256_than_its_file_says_either_may_be_wrong() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    fs::write(sandbox.work().join("data.csv"), IRIS)?;
    let wrong = "0".repeat(64);
    let output = sandbox.run(&[
        "--json",
        "get",
        &server.url,
        "-o",
        "data.csv",
        "--sha256",
        &wrong,
    ])?;
    assert_eq!(output.status.code(), Some(50), "{}", text(&output.stdout)?);
    let error = &json(&output)?["errors"][0];
    assert_eq!(error["kind"], "local.not_empty");
    assert_eq!(
        error["message"],
        "data.csv already exists, and its bytes are not the ones --sha256 names: the hash or the file may be wrong"
    );
    assert_eq!(
        error["details"][0],
        format!("--sha256 names {wrong}, data.csv holds {IRIS_SHA256}")
    );
    assert!(
        error["help"]
            .as_str()
            .is_some_and(|help| help.starts_with("check the hash")),
        "{error}"
    );
    assert_eq!(fs::read(sandbox.work().join("data.csv"))?, IRIS);
    assert_eq!(server.requests(), Vec::<String>::new());
    Ok(())
}

/// a second `-o` get of a file that already holds the same bytes leaves it as it is, with the same
/// file and time.
#[test]
fn output_leaves_a_file_holding_the_same_bytes_as_it_is() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    let first = sandbox.run(&["get", &server.url, "-o", "data.csv"])?;
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr)?);
    let placed = sandbox.work().join("data.csv");
    let before = fs::metadata(&placed)?;
    let output = sandbox.run(&["get", &server.url, "-o", "data.csv"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains("Ok data.csv already holds what the link serves"),
        "{stderr}"
    );
    let after = fs::metadata(&placed)?;
    assert_eq!(after.modified()?, before.modified()?);
    #[cfg(unix)]
    assert_eq!(
        std::os::unix::fs::MetadataExt::ino(&after),
        std::os::unix::fs::MetadataExt::ino(&before)
    );
    assert_eq!(
        objects(&sandbox),
        0,
        "the bytes it compared leave the cache"
    );
    Ok(())
}

/// the bytes left the cache for the file, yet the rerun still asks the server, and its 304 means
/// no download and no question about the size.
#[test]
fn output_asks_whether_the_bytes_its_file_holds_changed() -> Result {
    let sandbox = Sandbox::new()?;
    let unchanged = reply("304 Not Modified", &[("ETag", "\"v1\"")], b"");
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), unchanged])?;
    // every download of more than a byte asks first
    let get = |extra: &[&str]| {
        sandbox
            .command(&[&["--json", "get", &server.url, "-o", "data.csv"], extra].concat())
            .env("FETCHLOOM_ASK_ABOVE", "1B")
            .output()
    };
    let first = get(&["--yes"])?;
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stdout)?);
    assert_eq!(objects(&sandbox), 0, "the bytes left the cache");
    let output = get(&[])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
    let asked = &server.requests()[1];
    assert!(asked.contains("if-none-match: \"v1\""), "{asked}");
    let document = json(&output)?;
    assert_eq!(document["work"]["bytes_down"], 0, "{document}");
    assert_eq!(document["result"]["files"][0]["origin"], "not_modified");
    assert_eq!(fs::read(sandbox.work().join("data.csv"))?, IRIS);
    Ok(())
}

/// `-o` wrote the file, so its bytes left the cache, yet the folder's rerun still asks.
#[test]
fn a_folder_asks_whether_the_bytes_its_file_holds_changed() -> Result {
    let sandbox = Sandbox::new()?;
    let unchanged = reply("304 Not Modified", &[("ETag", "\"v1\"")], b"");
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), unchanged])?;
    let first = sandbox.run(&["get", &server.url, "-o", "data/iris.csv"])?;
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr)?);
    let output = sandbox.run(&["get", &server.url, "--dir", "data"])?;
    let stderr = text(&output.stderr)?.replace('\\', "/");
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    let asked = &server.requests()[1];
    assert!(asked.contains("if-none-match: \"v1\""), "{asked}");
    assert!(
        stderr.contains("Ok data/iris.csv is already up to date"),
        "{stderr}"
    );
    Ok(())
}

/// a zip saved as `.csv` stays packed, as every `-o` file does, and the warning says how to
/// unpack it; a name that says zip needs none, and one with no type also gets one that says zip.
#[test]
fn an_archive_saved_under_another_kind_of_name_gets_a_warning() -> Result {
    let sandbox = Sandbox::new()?;
    let zipped = b"PK\x03\x04 a zip as the server sent it";
    let server = Server::start(
        "/static/public/53/iris.zip",
        vec![
            file(zipped, "\"z1\""),
            file(zipped, "\"z1\""),
            file(zipped, "\"z1\""),
        ],
    )?;
    let output = sandbox.run(&["--json", "get", &server.url, "-o", "iris_uci.csv"])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
    assert_eq!(fs::read(sandbox.work().join("iris_uci.csv"))?, zipped);
    assert_eq!(
        crate::support::warned(&json(&output)?),
        [
            "iris_uci.csv holds the archive iris.zip, kept packed as it came; use `--dir iris` to unpack it into a folder"
        ]
    );
    let named = sandbox.run(&["get", &server.url, "-o", "iris.zip"])?;
    let stderr = text(&named.stderr)?;
    assert_eq!(named.status.code(), Some(0), "{stderr}");
    assert!(!stderr.contains("warning:"), "{stderr}");
    // a name with no type of its own, as a folder's, also gets the name that says zip
    let bare = sandbox.run(&["--json", "get", &server.url, "-o", "uci"])?;
    assert_eq!(bare.status.code(), Some(0), "{}", text(&bare.stdout)?);
    assert_eq!(fs::read(sandbox.work().join("uci"))?, zipped);
    assert_eq!(
        crate::support::warned(&json(&bare)?),
        [
            "uci holds the archive iris.zip, kept packed as it came; use `--dir iris` to unpack it into a folder, or `-o uci.zip` to save it with the archive's ending"
        ]
    );
    Ok(())
}

/// the server names the archive, and its name may hold what a shell runs: the `--dir` the
/// warning suggests names it by a placeholder, since its backtick would end the command, and a
/// line says which name that stands for, so a pasted line runs only what it shows.
#[test]
fn a_folder_named_by_the_server_is_quoted_in_the_warning() -> Result {
    let sandbox = Sandbox::new()?;
    let zipped = b"PK\x03\x04 a zip as the server sent it";
    let length = zipped.len().to_string();
    let named = "attachment; filename=\"$(touch PWNED)`id`.zip\"";
    let headers = [
        ("Content-Length", length.as_str()),
        ("Content-Disposition", named),
    ];
    let server = Server::start("/download", vec![reply("200 OK", &headers, zipped)])?;
    let output = sandbox.run(&["--json", "get", &server.url, "-o", "out.csv"])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
    let document = json(&output)?;
    let warning = &document["warnings"][0];
    assert_eq!(warning["kind"], "archive.packed", "{document}");
    // no command holds the name safely anywhere, since its backtick would end the command
    assert_eq!(
        warning["help"],
        r#"use `--dir "<folder>"` to unpack it into a folder"#
    );
    assert_eq!(
        warning["details"][0],
        "<folder> is $(touch PWNED)`id`, which no command here can hold safely"
    );
    Ok(())
}

/// the bytes stay as sent with `Content-Encoding: gzip`, which a published hash matches, and one
/// warning says so; a name that says gzip needs none.
#[test]
fn bytes_a_server_compressed_on_their_way_are_kept_with_a_warning() -> Result {
    let sandbox = Sandbox::new()?;
    let sent = b"\x1f\x8b\x08\x00 gzip as the server sent it";
    let compressed = || {
        reply(
            "200 OK",
            &[
                ("Content-Length", &sent.len().to_string()),
                ("Content-Encoding", "gzip"),
            ],
            sent,
        )
    };
    for (path, warned) in [("/iris.csv", true), ("/iris.csv.gz", false)] {
        let server = Server::start(path, vec![compressed()])?;
        let output = sandbox.run(&["get", &server.url, "-o", "kept"])?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        assert_eq!(fs::read(sandbox.work().join("kept"))?, sent, "{path}");
        assert_eq!(
            stderr.matches("warning:").count(),
            usize::from(warned),
            "{stderr}"
        );
        if warned {
            assert!(
                stderr.contains(
                    "warning: iris.csv came compressed with gzip, as the server sent it with Content-Encoding: gzip, and fetchloom keeps the bytes as sent\n  help: decompress it with `gzip -dc`, or read it as gzip, as pandas does with compression=\"gzip\""
                ),
                "{stderr}"
            );
        }
        fs::remove_file(sandbox.work().join("kept"))?;
    }
    Ok(())
}

/// a gzip answer that broke and gave way to a start over without the encoding leaves a file that
/// is not compressed, so no warning says it is.
#[test]
fn a_start_over_without_the_encoding_warns_of_none() -> Result {
    let sandbox = Sandbox::new()?;
    let packed = b"\x1f\x8b\x08\x00 gzip as the server sent it, cut short";
    let plain = b"the same file, sent plainly this time";
    let length = packed.len().to_string();
    let head = [
        ("Content-Length", length.as_str()),
        ("Content-Encoding", "gzip"),
        ("ETag", "\"v1\""),
        ("Accept-Ranges", "bytes"),
    ];
    let server = Server::start(
        "/iris.csv",
        vec![
            reply("200 OK", &head, &packed[..10]),
            reply("416 Range Not Satisfiable", &[("Content-Length", "0")], b""),
            reply(
                "200 OK",
                &[
                    ("Content-Length", &plain.len().to_string()),
                    ("ETag", "\"v2\""),
                ],
                plain,
            ),
        ],
    )?;
    let output = sandbox.run(&["get", &server.url, "-o", "kept"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert_eq!(fs::read(sandbox.work().join("kept"))?, plain);
    assert!(!stderr.contains("came compressed"), "{stderr}");
    Ok(())
}

/// compressed pieces that missed the pin gave way to a start over sent plainly, so the file kept
/// is plain and no warning says it came compressed.
#[test]
fn compressed_pieces_that_missed_the_pin_leave_no_warning() -> Result {
    let body: Vec<u8> = (0..100_000u32).flat_map(u32::to_le_bytes).collect();
    let cut = 150_000;
    let length = body.len().to_string();
    let mut spoiled = body.clone();
    spoiled[cut + 10] ^= 0xff;
    let rest = (body.len() - cut).to_string();
    let range = format!("bytes {cut}-{}/{length}", body.len() - 1);
    let tagged = [("Content-Length", length.as_str()), ("ETag", "\"v1\"")];
    let packed = [
        ("Content-Length", length.as_str()),
        ("ETag", "\"v1\""),
        ("Content-Encoding", "gzip"),
    ];
    let part = [
        ("Content-Length", rest.as_str()),
        ("Content-Range", range.as_str()),
        ("ETag", "\"v1\""),
        ("Content-Encoding", "gzip"),
    ];
    let server = Server::start(
        "/big.bin",
        vec![
            reply("200 OK", &tagged, &body),
            reply("200 OK", &packed, &body[..cut]),
            reply("206 Partial Content", &part, &spoiled[cut..]),
            reply("200 OK", &tagged, &body),
        ],
    )?;
    let sandbox = Sandbox::new()?;
    sandbox.allow(&server.url);
    let added = sandbox.run(&["add", &server.url, "--as", "big"])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    delete_folder(&sandbox.cache())?;
    delete_folder(&sandbox.work().join("data"))?;
    let output = sandbox.run(&["sync"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert!(stderr.contains(" Restarting big/big.bin"), "{stderr}");
    assert!(!stderr.contains("came compressed"), "{stderr}");
    assert_eq!(fs::read(sandbox.work().join("data/big/big.bin"))?, body);
    Ok(())
}

/// a link ending in a number says the server named no file where the file takes that name, and
/// says nothing where `-o` names it.
#[test]
fn only_a_file_that_takes_its_links_number_is_said_to_be_unnamed() -> Result {
    let unnamed = "warning: the server did not name 1234";
    for (args, warned) in [
        (&["-d", "folder"][..], true),
        (&["-o", "kept.bin"][..], false),
    ] {
        let sandbox = Sandbox::new()?;
        let server = Server::start("/files/1234", vec![file(IRIS, "\"v1\"")])?;
        let mut command = vec!["get", server.url.as_str()];
        command.extend_from_slice(args);
        let output = sandbox.run(&command)?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        assert_eq!(stderr.contains(unnamed), warned, "{args:?}: {stderr}");
    }
    Ok(())
}

/// a quoted `~` reaches fetchloom unexpanded, so get writes to a folder named ~ and warns, while
/// `./~` says that folder is meant.
#[test]
fn a_path_starting_with_a_folder_named_tilde_gets_a_warning() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    let output = sandbox.run(&["get", &server.url, "-o", "~/data.csv"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert_eq!(fs::read(sandbox.work().join("~").join("data.csv"))?, IRIS);
    let home = sandbox.folder("home")?.join("data.csv");
    assert!(
        stderr.replace('\\', "/").contains(&format!(
            "warning: ~/data.csv starts with a folder named ~ here, not your home folder, since a shell turns ~ into it only outside quotes\n  help: write {}, or ./~/data.csv to keep a folder named ~",
            home.display().to_string().replace('\\', "/")
        )),
        "{stderr}"
    );
    let meant = sandbox.run(&["get", &server.url, "-o", "./~/other.csv"])?;
    let stderr = text(&meant.stderr)?;
    assert_eq!(meant.status.code(), Some(0), "{stderr}");
    assert!(!stderr.contains("warning:"), "{stderr}");
    Ok(())
}

/// offline, what a link served last time stands for what it serves.
#[test]
fn offline_output_keeps_a_file_holding_what_the_link_served_last() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let first = sandbox.run(&["get", &server.url, "-o", "data.csv"])?;
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr)?);
    let output = sandbox.run(&["--offline", "get", &server.url, "-o", "data.csv"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains("Ok data.csv already holds what the link served last time"),
        "{stderr}"
    );
    assert_eq!(server.requests().len(), 1);
    Ok(())
}

/// the file holds what the link served last, so the error says the source changed, not the file.
#[test]
fn output_refusing_a_file_the_source_changed_says_so() -> Result {
    let sandbox = Sandbox::new()?;
    let newer = b"sepal_length,species\n5.1,setosa\n";
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(newer, "\"v2\"")])?;
    let first = sandbox.run(&["get", &server.url, "-o", "data.csv"])?;
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr)?);
    let output = sandbox.run(&["--json", "get", &server.url, "-o", "data.csv"])?;
    assert_eq!(output.status.code(), Some(50), "{}", text(&output.stdout)?);
    let error = &json(&output)?["errors"][0];
    assert_eq!(error["kind"], "local.not_empty");
    assert_eq!(
        error["message"],
        "data.csv already exists and holds what the link served last time, and its source changed it since"
    );
    assert_eq!(
        error["help"],
        "add --force to replace it with what the link serves now, or choose another name with -o to keep both"
    );
    assert_eq!(fs::read(sandbox.work().join("data.csv"))?, IRIS);
    Ok(())
}

/// fetchloom puts no file where the folder now stands, and leaves the folder as it was made.
#[test]
fn an_output_path_that_becomes_a_folder_while_downloading_is_refused() -> Result {
    let sandbox = Sandbox::new()?;
    let target = sandbox.work().join("data.csv");
    let blocked = target.clone();
    let mut response = vec![Part::Action(Box::new(move || {
        fs::create_dir(&blocked).unwrap();
    }))];
    response.extend(file(IRIS, "\"v1\""));
    let server = Server::start(PATH, vec![response])?;
    let refused = sandbox.run(&["--json", "get", &server.url, "-o", "data.csv"])?;
    assert_eq!(
        refused.status.code(),
        Some(50),
        "{}",
        text(&refused.stdout)?
    );
    let error = &json(&refused)?["errors"][0];
    assert_eq!(error["kind"], "local.not_empty");
    assert_eq!(
        error["message"],
        "data.csv became a folder while downloading"
    );
    assert_eq!(error["help"], "choose another name with -o");
    assert_eq!(fs::read_dir(&target)?.count(), 0, "the folder stays empty");
    Ok(())
}

/// the link stays until `--force` replaces the link itself, never what it names.
#[cfg(unix)]
#[test]
fn output_names_a_link_to_nothing_in_its_way() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    let placed = sandbox.work().join("data.csv");
    std::os::unix::fs::symlink("nowhere.csv", &placed)?;
    let refused = sandbox.run(&["--json", "get", &server.url, "-o", "data.csv"])?;
    assert_eq!(
        refused.status.code(),
        Some(50),
        "{}",
        text(&refused.stdout)?
    );
    let error = &json(&refused)?["errors"][0];
    assert_eq!(error["kind"], "local.not_empty");
    assert_eq!(
        error["message"],
        "data.csv already exists and is a link to nowhere.csv, which does not exist"
    );
    assert_eq!(
        error["help"],
        "add --force to replace the link, or choose another name with -o"
    );
    let forced = sandbox.run(&["get", &server.url, "-o", "data.csv", "--force"])?;
    assert_eq!(forced.status.code(), Some(0), "{}", text(&forced.stderr)?);
    assert_eq!(fs::read(&placed)?, IRIS);
    assert!(
        !sandbox.work().join("nowhere.csv").exists(),
        "the link was replaced, not followed"
    );
    Ok(())
}

/// only the download can tell the file apart, which the run says first, not after a long wait.
#[test]
fn output_says_it_downloads_to_compare_a_file_in_its_way() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    fs::write(sandbox.work().join("data.csv"), "mine")?;
    let refused = sandbox.run(&["get", &server.url, "-o", "data.csv"])?;
    let stderr = text(&refused.stderr)?;
    assert_eq!(refused.status.code(), Some(50), "{stderr}");
    let told = stderr
        .find("   Checking data.csv · already there, so the link downloads first to compare\n");
    let refusal = stderr.find("error: data.csv already exists and holds other bytes");
    assert!(
        told.zip(refusal)
            .is_some_and(|(told, refusal)| told < refusal),
        "{stderr}"
    );
    Ok(())
}

/// `-o` never replaces a file that holds other bytes, until `--force` says so.
#[test]
fn output_refuses_a_file_holding_other_bytes_until_force() -> Result {
    let sandbox = Sandbox::new()?;
    let unchanged = reply("304 Not Modified", &[("ETag", "\"v1\"")], b"");
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), unchanged])?;
    let placed = sandbox.work().join("data.csv");
    fs::write(&placed, "mine")?;
    let refused = sandbox.run(&["--json", "get", &server.url, "-o", "data.csv"])?;
    assert_eq!(
        refused.status.code(),
        Some(50),
        "{}",
        text(&refused.stdout)?
    );
    let error = &json(&refused)?["errors"][0];
    assert_eq!(error["kind"], "local.not_empty");
    assert_eq!(
        error["message"],
        "data.csv already exists and holds other bytes than the link serves now"
    );
    assert_eq!(
        fs::read_to_string(&placed)?,
        "mine",
        "nothing of yours is replaced"
    );

    let forced = sandbox.run(&["--json", "get", &server.url, "-o", "data.csv", "--force"])?;
    assert_eq!(forced.status.code(), Some(0), "{}", text(&forced.stdout)?);
    let document = json(&forced)?;
    let result = &document["result"];
    assert_eq!(result["file"], placed.display().to_string());
    assert_eq!(result["folder"], sandbox.work().display().to_string());
    assert_eq!(result["files"][0]["path"], "data.csv");
    assert_eq!(
        document["work"]["bytes_down"], 0,
        "the bytes the refused run fetched are used"
    );
    assert_eq!(fs::read(&placed)?, IRIS);
    assert!(!fs::metadata(&placed)?.permissions().readonly());
    assert_eq!(
        work_names(&sandbox)?,
        ["data.csv"],
        "nothing is left beside it"
    );
    Ok(())
}

/// the first run trickles for over a second and is killed once its once-a-second save records
/// 1 MiB, so the second run continues with a range from that save. bytes on disk alone can come
/// from a full buffer before any save, which no rerun can go on from.
#[test]
fn a_killed_download_continues_with_a_range_from_its_last_second() -> Result {
    let body: Vec<u8> = (0..1_048_576u32).flat_map(u32::to_le_bytes).collect();
    let sandbox = Sandbox::new()?;
    sandbox.one_stream();
    // the first answer trickles at 640 KiB a second, so the kill lands inside the body
    let server = Server::slow_file("/big.bin", body.clone())?;
    let mut child = sandbox
        .command(&["--json", "get", &server.url])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let saved = download_reaches(&sandbox, &server, &mut child, (1024 * 1024, bytes_saved))?;
    let on_disk = bytes_on_disk(&sandbox);
    child.kill()?;
    child.wait()?;
    assert!(
        saved >= 1024 * 1024 && on_disk >= saved,
        "the first run ended before the kill: {saved} bytes saved, {on_disk} on disk"
    );

    let output = sandbox.run(&["--json", "get", &server.url])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
    let work = &json(&output)?["work"];
    assert_eq!(work["resumes"], 1, "{work}");
    let continued = body.len() as u64 - work["bytes_down"].as_u64().unwrap_or_default();
    assert!(
        continued >= saved && on_disk.saturating_sub(continued) <= 2 * 640 * 1024,
        "{on_disk} bytes were on disk, {saved} saved, and the download continued from {continued}"
    );
    let asked = &server.requests()[1];
    assert!(
        asked.contains(&format!("range: bytes={continued}-")),
        "{asked}"
    );
    assert!(asked.contains("if-range: \"v1\""), "{asked}");
    assert_eq!(fs::read(sandbox.work().join("big").join("big.bin"))?, body);
    Ok(())
}

/// a server that goes quiet in the middle of a file has every byte it sent recorded within a
/// second, though they are fewer than a stream hands its writer at once. a run killed while it
/// waits, as a job a scheduler ends is, loses none of them. the next run asks for the rest alone.
#[test]
fn a_run_killed_while_its_server_is_quiet_keeps_every_byte_it_got() -> Result {
    let body: Vec<u8> = (0..65_536u32).flat_map(u32::to_le_bytes).collect();
    let sent = 96 * 1024;
    let sandbox = Sandbox::new()?;
    let (release, quiet) = std::sync::mpsc::channel();
    let length = body.len().to_string();
    let mut first = reply(
        "200 OK",
        &[
            ("Content-Length", &length),
            ("ETag", "\"v1\""),
            ("Accept-Ranges", "bytes"),
        ],
        &body[..sent],
    );
    first.push(Part::Wait(quiet));
    let rest = (body.len() - sent).to_string();
    let range = format!("bytes {sent}-{}/{}", body.len() - 1, body.len());
    let second = reply(
        "206 Partial Content",
        &[
            ("Content-Length", &rest),
            ("Content-Range", &range),
            ("ETag", "\"v1\""),
        ],
        &body[sent..],
    );
    let server = Server::start("/big.bin", vec![first, second])?;
    // the run would wait ten minutes for the quiet server before it gave up on the answer
    let mut running = Running::start(
        sandbox
            .command(&["get", &server.url])
            .env("FETCHLOOM_TIMEOUT", "600"),
    )?;
    server.wait_for_requests(1)?;
    wait_until("a record of every byte the quiet server sent", || {
        Ok(recorded(&sandbox) == Some(sent as u64))
    })?;
    running.kill()?;
    running.wait()?;
    release.send(())?;

    let output = sandbox.run(&["--json", "get", &server.url])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
    let asked = &server.requests()[1];
    assert!(asked.contains(&format!("range: bytes={sent}-")), "{asked}");
    assert!(asked.contains("if-range: \"v1\""), "{asked}");
    assert_eq!(fs::read(sandbox.work().join("big").join("big.bin"))?, body);
    Ok(())
}

/// how many bytes the record of the one unfinished download in the sandbox's cache says it
/// received, once it has one.
fn recorded(sandbox: &Sandbox) -> Option<u64> {
    partial_files(&sandbox.cache())
        .into_iter()
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .find_map(|path| {
            let record: serde_json::Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
            record["received"].as_u64()
        })
}

/// a stop before a host answered never says fetchloom was talking to it: a server that took the
/// connection and never answered is one fetchloom waited for.
#[cfg(unix)]
#[test]
fn a_stop_before_an_answer_says_it_waited_for_one() -> Result {
    use crate::support::{Running, wait_until};
    use std::sync::atomic::{AtomicBool, Ordering};
    let sandbox = Sandbox::new()?;
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let taken = std::sync::Arc::new(AtomicBool::new(false));
    let took = std::sync::Arc::clone(&taken);
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming().flatten() {
            held.push(stream);
            took.store(true, Ordering::Relaxed);
        }
    });
    let link = format!("http://127.0.0.1:{port}/x.csv");
    let running = Running::start(&mut sandbox.command(&["get", &link]))?;
    wait_until("the server to take the connection", || {
        Ok(taken.load(Ordering::Relaxed))
    })?;
    running.interrupt()?;
    let output = running.finish()?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(130), "{stderr}");
    assert!(
        stderr.contains("    Stopped while waiting for 127.0.0.1 to answer"),
        "{stderr}"
    );
    assert!(!stderr.contains("talking to"), "{stderr}");
    Ok(())
}

/// a stop the person asked for is no error: a note offers a second ctrl-c, then a `Stopped` line
/// says where and a dim line what the download kept, with exit code 130.
#[cfg(unix)]
#[test]
fn a_stopped_get_says_so_in_a_plain_line() -> Result {
    let sandbox = Sandbox::new()?;
    sandbox.one_stream();
    let server = Server::held_file("/big.bin")?;
    let mut child = sandbox
        .command(&["get", &server.url])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let arrived = download_reaches(&sandbox, &server, &mut child, (1, bytes_on_disk))?;
    let sent = std::process::Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()?;
    let output = child.wait_with_output()?;
    let stderr = text(&output.stderr)?;
    assert!(arrived > 0 && sent.success(), "{stderr}");
    assert_eq!(output.status.code(), Some(130), "{stderr}");
    let told: Vec<&str> = stderr.lines().collect();
    assert!(
        told.contains(&"   Stopping (press ctrl-c again to quit at once)"),
        "{stderr}"
    );
    assert!(!stderr.contains("error:"), "{stderr}");
    let [.., stopped, kept] = told.as_slice() else {
        return Err(format!("stderr ends before the stop's lines: {stderr}").into());
    };
    assert_eq!(
        *stopped, "    Stopped while talking to 127.0.0.1",
        "{stderr}"
    );
    assert!(
        kept.starts_with("            the ")
            && kept.ends_with(" downloaded so far is kept, and the next run continues from there"),
        "{stderr}"
    );
    Ok(())
}

/// ctrl-break stops a get as ctrl-c does: the same lines, exit code 130, and the bytes kept. it is
/// sent to a command in a process group of its own, and needs python on the path.
#[cfg(windows)]
#[test]
fn ctrl_break_stops_a_get_as_ctrl_c_does() -> Result {
    let sandbox = Sandbox::new()?;
    sandbox.one_stream();
    let server = Server::held_file("/big.bin")?;
    let mut child = sandbox
        .command(&["get", &server.url])
        .in_new_process_group()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let arrived = download_reaches(&sandbox, &server, &mut child, (1, bytes_on_disk))?;
    crate::support::send_ctrl_break(child.id())?;
    let output = child.wait_with_output()?;
    let stderr = text(&output.stderr)?;
    assert!(arrived > 0, "{stderr}");
    assert_eq!(output.status.code(), Some(130), "{stderr}");
    let told: Vec<&str> = stderr.lines().collect();
    assert!(
        told.contains(&"   Stopping (press ctrl-c again to quit at once)"),
        "{stderr}"
    );
    assert!(!stderr.contains("error:"), "{stderr}");
    let [.., stopped, kept] = told.as_slice() else {
        return Err(format!("stderr ends before the stop's lines: {stderr}").into());
    };
    assert_eq!(
        *stopped, "    Stopped while talking to 127.0.0.1",
        "{stderr}"
    );
    assert!(
        kept.ends_with(" downloaded so far is kept, and the next run continues from there"),
        "{stderr}"
    );
    Ok(())
}

/// a server that names no version, by an `ETag` or a `Last-Modified`, leaves nothing to show that
/// kept bytes are the same file. the rerun starts over and says why once, though a broken
/// connection restarts it.
#[cfg(unix)]
#[test]
fn a_stop_promises_only_what_the_server_allows() -> Result {
    // more than the writer gathers before it writes, so the bytes reach the disk
    let body: Vec<u8> = (0..4u32 << 20).map(|n| (n % 251) as u8).collect();
    let length = body.len().to_string();
    let head = [("Content-Length", length.as_str())];
    let (release, wait) = std::sync::mpsc::channel();
    let mut stopped = reply("200 OK", &head, &body[..2 << 20]);
    stopped.push(Part::Wait(wait));
    let broken = reply("200 OK", &head, &body[..1 << 20]);
    let server = Server::start(
        "/big.bin",
        vec![stopped, broken, reply("200 OK", &head, &body)],
    )?;
    let sandbox = Sandbox::new()?;
    let mut child = sandbox
        .command(&["get", &server.url])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let arrived = download_reaches(&sandbox, &server, &mut child, (1, bytes_on_disk))?;
    let sent = std::process::Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()?;
    let output = child.wait_with_output()?;
    drop(release);
    let stderr = text(&output.stderr)?;
    assert!(arrived > 0 && sent.success(), "{stderr}");
    assert_eq!(output.status.code(), Some(130), "{stderr}");
    let kept = stderr.lines().last().unwrap_or_default();
    assert!(
        kept.starts_with("            the ")
            && kept.ends_with(
                " downloaded so far is deleted, since nothing shows it is the same file: the server sent no ETag or Last-Modified"
            ),
        "{stderr}"
    );
    let rerun = sandbox.run(&["get", &server.url])?;
    let stderr = text(&rerun.stderr)?;
    assert_eq!(rerun.status.code(), Some(0), "{stderr}");
    let restarts: Vec<&str> = stderr
        .lines()
        .filter(|line| line.contains("Restarting"))
        .collect();
    // the stop deleted what it could not go on from, so only this run's own broken try restarts
    assert!(
        matches!(restarts.as_slice(), [line] if line.starts_with(" Restarting big.bin · the ")
            && line.ends_with(" downloaded so far cannot be continued, since nothing shows they are the same file: the server sent no ETag or Last-Modified")),
        "{stderr}"
    );
    assert_eq!(server.requests().len(), 3, "{stderr}");
    assert_eq!(fs::read(sandbox.work().join("big").join("big.bin"))?, body);
    Ok(())
}

/// waits until `server` has the run's request, then until `count` finds `size` bytes of an
/// unfinished download in the cache, or the run ends, and says how many it found. a slow start
/// counts against the first wait only.
fn download_reaches(
    sandbox: &Sandbox,
    server: &Server,
    run: &mut Child,
    (size, count): (u64, fn(&Sandbox) -> u64),
) -> Result<u64> {
    server.wait_for_requests(1)?;
    let mut found = 0;
    wait_until(&format!("{size} bytes of the download"), || {
        found = count(sandbox);
        Ok(found >= size || run.try_wait()?.is_some())
    })?;
    Ok(found)
}

/// the most bytes the file of an unfinished download in the cache holds.
fn bytes_on_disk(sandbox: &Sandbox) -> u64 {
    // the size a folder listing shows lags behind a file another process still writes on
    // windows, so each file is asked directly
    partial_files(&sandbox.cache())
        .into_iter()
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "part")
        })
        .filter_map(|path| fs::metadata(path).ok())
        .map(|metadata| metadata.len())
        .max()
        .unwrap_or_default()
}

/// the most bytes the record of an unfinished download in the cache counts, which only its
/// once-a-second save writes, so a rerun can go on from them.
fn bytes_saved(sandbox: &Sandbox) -> u64 {
    partial_files(&sandbox.cache())
        .into_iter()
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .filter_map(|path| fs::read(path).ok())
        .filter_map(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .filter_map(|record| record["received"].as_u64())
        .max()
        .unwrap_or_default()
}

/// a server that answers 503 and says to retry at once is asked again, and the second answer is
/// placed.
#[test]
fn a_busy_server_is_tried_again() -> Result {
    let sandbox = Sandbox::new()?;
    let busy = reply(
        "503 Service Unavailable",
        &[("Content-Length", "0"), ("Retry-After", "0")],
        b"",
    );
    let server = Server::start(PATH, vec![busy, file(IRIS, "\"v1\"")])?;
    let output = sandbox.run(&["get", &server.url])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    sandbox
        .placed_filters(&stderr)?
        .bind(|| insta::assert_snapshot!(stderr));
    Ok(())
}

/// the file is tried again, and the warning is in plain words, never the http library's.
#[test]
fn a_connection_that_breaks_partway_through_a_file_says_so() -> Result {
    let sandbox = Sandbox::new()?;
    let length = IRIS.len().to_string();
    let cut = reply(
        "200 OK",
        &[("Content-Length", length.as_str())],
        &IRIS[..IRIS.len() / 2],
    );
    let server = Server::start(PATH, vec![cut, file(IRIS, "\"v1\"")])?;
    let output = sandbox.run(&["get", &server.url])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains(
            "warning: the connection to 127.0.0.1 broke partway through the file. trying iris.csv again in "
        ),
        "{stderr}"
    );
    assert!(!stderr.contains("decoding"), "{stderr}");
    Ok(())
}

/// `FETCHLOOM_RETRIES` sets how many times a request is tried again, and the failure counts the
/// tries it made.
#[test]
fn fetchloom_retries_sets_how_often_a_request_is_tried_again() -> Result {
    let sandbox = Sandbox::new()?;
    let busy = || {
        reply(
            "503 Service Unavailable",
            &[("Content-Length", "0"), ("Retry-After", "0")],
            b"",
        )
    };
    let server = Server::start(PATH, vec![busy(), busy(), file(IRIS, "\"v1\"")])?;
    let output = sandbox
        .command(&["get", &server.url])
        .env("FETCHLOOM_RETRIES", "1")
        .output()?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(20), "{stderr}");
    assert!(stderr.contains("after 2 tries"), "{stderr}");
    assert!(stderr.contains("(try 2 of 2)"), "{stderr}");
    assert_eq!(server.requests().len(), 2);

    let output = sandbox
        .command(&["get", &server.url])
        .env("FETCHLOOM_RETRIES", "many")
        .output()?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("FETCHLOOM_RETRIES is \"many\", which is not a number from 0 to 20"),
        "{stderr}"
    );
    assert_eq!(
        server.requests().len(),
        2,
        "a bad setting stops before any request"
    );
    Ok(())
}

/// scripts match the json kind, which says whose side the trouble is on. neither answer says when
/// to come back, so each spends a try.
#[test]
fn giving_up_names_a_busy_or_limiting_server_by_its_kind() -> Result {
    for (status, kind, help) in [
        (
            "503 Service Unavailable",
            "network.status",
            "127.0.0.1 is having trouble",
        ),
        (
            "429 Too Many Requests",
            "network.rate_limited",
            "127.0.0.1 is limiting requests",
        ),
    ] {
        let sandbox = Sandbox::new()?;
        let refused = || reply(status, &[("Content-Length", "0")], b"");
        let server = Server::start(PATH, vec![refused(), refused()])?;
        let output = sandbox
            .command(&["--json", "get", &server.url])
            .env("FETCHLOOM_RETRIES", "1")
            .output()?;
        assert_eq!(output.status.code(), Some(20), "{}", text(&output.stdout)?);
        let error = &json(&output)?["errors"][0];
        assert_eq!(error["kind"], kind);
        assert_eq!(
            error["message"],
            format!(
                "gave up on 127.0.0.1 after 2 tries: 127.0.0.1 answered {}",
                &status[..3]
            )
        );
        assert_eq!(
            error["help"],
            format!(
                "{help}; run `fetchloom --json get {}` again later",
                server.url
            )
        );
        assert_eq!(server.requests().len(), 2);
    }
    Ok(())
}

/// zenodo's answer once its limit is used up: a 429 that says when the limit resets, by the
/// host's clock in `Date`, which is fixed here so the machine's own clock decides nothing.
fn rate_limited(reset: u64, retry_after: u64) -> Vec<Part> {
    reply(
        "429 Too Many Requests",
        &[
            ("Content-Length", "0"),
            ("Date", "Fri, 30 Oct 2026 08:55:06 GMT"),
            ("X-RateLimit-Limit", "133"),
            ("X-RateLimit-Remaining", "0"),
            ("X-RateLimit-Reset", &reset.to_string()),
            ("Retry-After", &retry_after.to_string()),
        ],
        b"",
    )
}

/// more refusals than a request has tries still end in the file. whether a wait gets a line
/// depends on machine load, so `pace::tests` checks that with fixed times.
#[test]
fn a_rate_limit_is_waited_out_without_spending_tries() -> Result {
    let sandbox = Sandbox::new()?;
    // the second of the date above
    let second = 1_793_350_506;
    let mut responses = vec![rate_limited(second + 1, 1)];
    responses.extend((0..5).map(|_| rate_limited(second, 0)));
    responses.push(file(IRIS, "\"v1\""));
    let server = Server::start(PATH, responses)?;
    let output = sandbox.run(&["get", &server.url])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert_eq!(server.requests().len(), 7);
    assert!(!stderr.contains("(try "), "{stderr}");
    assert_eq!(
        fs::read(sandbox.work().join("iris").join("iris.csv"))?,
        IRIS
    );
    Ok(())
}

/// a 404 fails the get with exit code 10 and leaves no folder behind.
#[test]
fn a_missing_file_fails_with_the_reference_code() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(
        PATH,
        vec![reply("404 Not Found", &[("Content-Length", "0")], b"")],
    )?;
    let output = sandbox.run(&["get", &server.url])?;
    assert_eq!(output.status.code(), Some(10));
    assert!(
        !sandbox.work().join("iris").exists(),
        "a failed get leaves no folder behind"
    );
    let stderr = text(&output.stderr)?;
    sandbox.filters().bind(|| insta::assert_snapshot!(stderr));
    Ok(())
}

/// get keeps no project, so its help names neither data.toml nor a pin.
#[test]
fn get_errors_speak_of_no_project() -> Result {
    let sandbox = Sandbox::new()?;
    let gone = Server::start(
        "/gone.csv",
        vec![reply("404 Not Found", &[("Content-Length", "0")], b"")],
    )?;
    let fresh = Server::start(PATH, Vec::new())?;
    fs::create_dir(sandbox.work().join("iris"))?;
    let cases = [
        (
            vec!["get", gone.url.as_str(), "-o", "x.csv"],
            "check the link in a browser. if it moved, run get with the new link",
        ),
        (
            vec!["--offline", "get", fresh.url.as_str(), "-o", "x.csv"],
            "run it again without --offline to download it once. after that, `fetchloom get <link> --offline` reuses it",
        ),
        (
            vec!["get", fresh.url.as_str(), "--select", "*.data"],
            "compare the pattern with the paths above, then fix --select",
        ),
        (vec!["get", "iris"], "run `fetchloom search iris` to search"),
    ];
    for (args, help) in cases {
        let document = json(&sandbox.run(&[&["--json"][..], &args].concat())?)?;
        let error = &document["errors"][0];
        assert_eq!(error["help"], help, "{args:?}: {document}");
        for failure in error["failures"].as_array().into_iter().flatten() {
            assert_eq!(failure["help"], help, "{args:?}: {document}");
        }
    }
    // a catalog on this machine stands in for zenodo, which debug builds alone allow
    #[cfg(debug_assertions)]
    {
        let nobody = Server::start(
            "/",
            vec![reply("404 Not Found", &[("Content-Length", "0")], b"")],
        )?;
        let output = sandbox
            .command(&["--json", "get", "zenodo:1"])
            .env("FETCHLOOM_TEST_ZENODO_API", &nobody.url)
            .output()?;
        assert_eq!(
            json(&output)?["errors"][0]["help"],
            "check the id in a browser, then run get with the right one. a dataset that was removed cannot be fetched"
        );
    }
    assert_eq!(fresh.requests(), Vec::<String>::new());
    Ok(())
}

/// offline, a get fails with exit code 20 and asks nothing while the cache lacks the bytes, and
/// places from the cache once it holds them.
#[test]
fn offline_uses_only_what_the_cache_holds() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let before = sandbox.run(&["--offline", "get", &server.url])?;
    assert_eq!(before.status.code(), Some(20));
    assert!(
        server.requests().is_empty(),
        "offline never touches the network"
    );
    let stderr = text(&before.stderr)?;
    sandbox.filters().bind(|| insta::assert_snapshot!(stderr));

    sandbox.run(&["get", &server.url])?;
    let after = sandbox
        .command(&["--json", "get", &server.url, "--dir", "again"])
        .env("FETCHLOOM_OFFLINE", "1")
        .output()?;
    assert_eq!(after.status.code(), Some(0), "{}", text(&after.stdout)?);
    let document = json(&after)?;
    assert_eq!(document["work"]["requests"], 0);
    assert_eq!(document["result"]["files"][0]["origin"], "cache");
    assert_eq!(
        fs::read(sandbox.work().join("again").join("iris.csv"))?,
        IRIS
    );
    Ok(())
}

/// a folder that already holds other files is refused before anything downloads.
#[test]
fn a_folder_holding_other_files_is_refused_before_downloading() -> Result {
    let sandbox = Sandbox::new()?;
    fs::create_dir(sandbox.work().join("iris"))?;
    fs::write(sandbox.work().join("iris").join("notes.txt"), "mine")?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let output = sandbox.run(&["--json", "get", &server.url])?;
    assert_eq!(output.status.code(), Some(50));
    let document = json(&output)?;
    assert_eq!(document["errors"][0]["kind"], "local.not_empty");
    assert_eq!(document["work"]["bytes_down"], 0);
    Ok(())
}

/// a file the person edited in the target folder is never overwritten.
#[test]
fn a_file_of_your_own_is_never_overwritten() -> Result {
    let sandbox = Sandbox::new()?;
    fs::create_dir(sandbox.work().join("iris"))?;
    fs::write(sandbox.work().join("iris").join("iris.csv"), "my edits")?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let output = sandbox.run(&["get", &server.url])?;
    assert_eq!(output.status.code(), Some(50));
    assert_eq!(
        fs::read_to_string(sandbox.work().join("iris").join("iris.csv"))?,
        "my edits"
    );
    let stderr = text(&output.stderr)?;
    sandbox.filters().bind(|| insta::assert_snapshot!(stderr));
    Ok(())
}

/// a get of a link whose file changed replaces the copy an earlier get placed.
#[test]
fn a_changed_file_replaces_the_copy_fetched_before() -> Result {
    let sandbox = Sandbox::new()?;
    let newer = b"sepal_length,species\n5.1,setosa\n";
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(newer, "\"v2\"")])?;
    sandbox.run(&["get", &server.url])?;
    let output = sandbox.run(&["get", &server.url])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert_eq!(
        fs::read(sandbox.work().join("iris").join("iris.csv"))?,
        newer
    );
    sandbox
        .placed_filters(&stderr)?
        .bind(|| insta::assert_snapshot!(stderr));
    Ok(())
}

/// a redirect to this machine is refused, so a server cannot aim a get at a local service.
#[test]
fn a_redirect_into_this_machine_is_refused() -> Result {
    let sandbox = Sandbox::new()?;
    let inward = reply(
        "302 Found",
        &[
            ("Location", "http://localhost:9/admin"),
            ("Content-Length", "0"),
        ],
        b"",
    );
    let server = Server::start(PATH, vec![inward])?;
    let output = sandbox.run(&["--json", "get", &server.url])?;
    assert_eq!(output.status.code(), Some(10));
    assert_eq!(json(&output)?["errors"][0]["kind"], "network.refused");
    Ok(())
}

/// a download above the size that needs a yes is stopped before its body is read when nobody can
/// answer, leaving nothing downloaded or kept.
#[test]
fn a_large_download_needs_a_yes_when_nobody_can_answer() -> Result {
    let sandbox = Sandbox::new()?;
    let huge = || reply("200 OK", &[("Content-Length", "2147483648")], b"");
    let server = Server::start("/huge.bin", vec![huge(), huge()])?;
    let get = |args: &[&str]| {
        sandbox
            .command(args)
            .env("FETCHLOOM_ASK_ABOVE", "1G")
            .output()
    };
    let output = get(&["get", &server.url])?;
    assert_eq!(output.status.code(), Some(1));
    let stderr = text(&output.stderr)?;
    sandbox.filters().bind(|| insta::assert_snapshot!(stderr));
    // the question comes before the body is read, so nothing was downloaded or kept, not even
    // an empty unfinished download that `fetchloom cache` would count
    let document = json(&get(&["--json", "get", &server.url, "-o", "huge.bin"])?)?;
    assert_eq!(document["errors"][0]["kind"], "unconfirmed");
    assert_eq!(document["work"]["bytes_down"], 0);
    assert_eq!(document["work"]["objects_written"], 0);
    assert!(!sandbox.work().join("huge").exists());
    assert!(!sandbox.work().join("huge.bin").exists());
    assert_eq!(
        partial_files(&sandbox.cache()),
        Vec::<std::path::PathBuf>::new()
    );
    Ok(())
}

/// no or ctrl-c at a terminal's question gets one line saying what was cancelled and that nothing
/// changed, and the exit codes stay 1 and 130.
#[cfg(target_os = "linux")]
#[test]
fn a_large_download_cancelled_at_its_question_is_no_error() -> Result {
    let sandbox = Sandbox::new()?;
    let huge = || reply("200 OK", &[("Content-Length", "2147483648")], b"");
    let server = Server::start("/huge.bin", vec![huge(), huge()])?;
    let mut command = sandbox.command(&["get", &server.url]);
    command.env("FETCHLOOM_ASK_ABOVE", "1G");
    for (keys, code) in [("n\r", 1), ("\u{3}", 130)] {
        // -isig lets ctrl-c reach the question as the key it reads, whenever it is typed
        let Some((exit, screen)) = crate::support::typed(
            &sandbox.work(),
            &command,
            "-isig",
            "download huge.bin (2.0 GiB)?",
            keys,
        )?
        else {
            return Ok(());
        };
        assert!(screen.contains("download huge.bin (2.0 GiB)?"), "{screen}");
        assert_eq!(exit, Some(code), "{keys:?}: {screen}");
        assert!(
            screen.contains("  Cancelled the download of huge.bin (2.0 GiB), so nothing changed\n"),
            "{keys:?}: {screen}"
        );
        assert!(!screen.contains("error:"), "{keys:?}: {screen}");
        assert!(!sandbox.work().join("huge").exists(), "{screen}");
        assert_eq!(
            partial_files(&sandbox.cache()),
            Vec::<std::path::PathBuf>::new(),
            "{keys:?}"
        );
    }
    Ok(())
}

/// with `FETCHLOOM_ACCESSIBLE=1`, even `TERM=dumb` gets the question, free of escape codes, and
/// yes downloads; CI, a coding agent and --json never ask.
#[cfg(target_os = "linux")]
#[test]
fn an_accessible_terminal_asks_on_plain_lines_and_ci_never_does() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, (0..8).map(|_| file(IRIS, "\"v1\"")).collect())?;
    let get = |args: &[&str], unattended: Option<(&str, &str)>| {
        let mut command =
            sandbox.command(&[&["get", &server.url, "-o", "iris.csv"], args].concat());
        // the plain line that tells the download begins comes as its size is known, as the
        // question does, and never inside it
        command
            .env("FETCHLOOM_ASK_ABOVE", "1B")
            .env("FETCHLOOM_ACCESSIBLE", "1")
            .env("FETCHLOOM_TEST_TICKER", "on")
            .env("TERM", "dumb");
        if let Some((name, value)) = unattended {
            command.env(name, value);
        }
        command
    };
    for (args, unattended) in [
        (&[][..], Some(("CI", "true"))),
        (&[][..], Some(("CLAUDECODE", "1"))),
        (&["--json"][..], None),
    ] {
        let Some((code, screen)) =
            crate::support::typed(&sandbox.work(), &get(args, unattended), "", "", "")?
        else {
            return Ok(());
        };
        assert_eq!(code, Some(1), "{args:?} {unattended:?}: {screen}");
        assert!(
            !screen.contains("[y/N]"),
            "{args:?} {unattended:?}: {screen}"
        );
    }
    let Some((code, screen)) =
        crate::support::typed(&sandbox.work(), &get(&[], None), "", "[y/N] ", "y\r")?
    else {
        return Ok(());
    };
    assert_eq!(code, Some(0), "{screen}");
    let asked = format!("download iris.csv ({} B)? [y/N] y\n", IRIS.len());
    assert!(screen.contains(&asked), "{screen}");
    assert!(!screen.contains('\u{1b}'), "{screen:?}");
    assert_eq!(fs::read(sandbox.work().join("iris.csv"))?, IRIS);
    Ok(())
}

/// a server that names the file in Content-Disposition decides the file's name, not the link.
#[test]
fn the_server_can_name_the_file() -> Result {
    let sandbox = Sandbox::new()?;
    let named = reply(
        "200 OK",
        &[
            ("Content-Length", &IRIS.len().to_string()),
            (
                "Content-Disposition",
                "attachment; filename=\"measurements.csv\"",
            ),
        ],
        IRIS,
    );
    let server = Server::start("/download?id=5", vec![named])?;
    let output = sandbox.run(&["get", &server.url])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    assert_eq!(
        fs::read(sandbox.work().join("measurements").join("measurements.csv"))?,
        IRIS
    );
    Ok(())
}

/// in a folder a sync client watches, a get places a reflink, or a copy with the reason said where
/// the disk has no reflinks, since such a client breaks a hardlink.
#[test]
fn a_synced_folder_gets_a_reflink_or_a_copy() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let output = sandbox
        .command(&["get", &server.url])
        .env("OneDrive", sandbox.work())
        .output()?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    let name = if sandbox.links()?.reflink {
        "a_synced_folder_gets_a_reflink"
    } else {
        "a_synced_folder_gets_a_copy_and_says_why"
    };
    sandbox
        .filters()
        .bind(|| insta::assert_snapshot!(name, stderr));
    Ok(())
}

/// two gets of one link, the second started while the first downloads, download it once.
#[test]
fn two_runs_of_one_link_download_it_once() -> Result {
    two_runs_download_once(&Sandbox::new()?)
}

/// in a cache a group shares, the second run takes what the first kept as their user's own.
#[cfg(unix)]
#[test]
fn two_runs_of_one_link_in_a_shared_cache_download_it_once() -> Result {
    let sandbox = Sandbox::new()?;
    if !crate::support::shared_cache(&sandbox)? {
        return crate::support::skipped("permissions", "this disk keeps no setgid folder");
    }
    two_runs_download_once(&sandbox)
}

/// two gets of one link in `sandbox`, the second started while the first downloads.
fn two_runs_download_once(sandbox: &Sandbox) -> Result {
    let mut slow = reply(
        "200 OK",
        &[
            ("Content-Length", &IRIS.len().to_string()),
            ("ETag", "\"v1\""),
        ],
        b"",
    );
    let (release, held) = std::sync::mpsc::channel();
    slow.push(Part::Wait(held));
    slow.push(Part::Bytes(IRIS.to_vec()));
    let unchanged = reply("304 Not Modified", &[("ETag", "\"v1\"")], b"");
    let server = Server::start(PATH, vec![slow, unchanged])?;
    let first = crate::support::Running::start(&mut sandbox.command(&[
        "get",
        &server.url,
        "--dir",
        "first",
    ]))?;
    server.wait_for_requests(1)?;
    let second = crate::support::Running::start(
        sandbox
            .command(&["get", &server.url, "--dir", "second"])
            .env("FETCHLOOM_TEST_TICKER", "on"),
    )?;
    let waiting = second.wait_for("Waiting iris.csv · another fetchloom is downloading it");
    drop(release);
    waiting?;
    let second = second.finish()?;
    let first = first.finish()?;
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr)?);
    assert_eq!(second.status.code(), Some(0), "{}", text(&second.stderr)?);
    assert!(
        !text(&second.stderr)?.contains("Downloading"),
        "{}",
        text(&second.stderr)?
    );
    let downloads = server
        .requests()
        .iter()
        .filter(|head| !head.contains("if-none-match"))
        .count();
    assert_eq!(
        downloads, 1,
        "however the two runs overlap, the file is downloaded once"
    );
    assert_eq!(
        fs::read(sandbox.work().join("second").join("iris.csv"))?,
        IRIS
    );
    Ok(())
}

/// the second run waits, then keeps the file as a later run would, though its bytes left the
/// cache: the server answers unchanged, and with `--sha256` nobody asks.
#[test]
fn a_second_output_of_one_link_keeps_the_file_the_first_wrote() -> Result {
    for extra in [&[][..], &["--sha256", IRIS_SHA256][..]] {
        let sandbox = Sandbox::new()?;
        let mut slow = reply(
            "200 OK",
            &[
                ("Content-Length", &IRIS.len().to_string()),
                ("ETag", "\"v1\""),
            ],
            b"",
        );
        let (release, held) = std::sync::mpsc::channel();
        slow.push(Part::Wait(held));
        slow.push(Part::Bytes(IRIS.to_vec()));
        let unchanged = reply("304 Not Modified", &[("ETag", "\"v1\"")], b"");
        let server = Server::start(PATH, vec![slow, unchanged])?;
        let args = [&["get", &server.url, "-o", "out/data.csv"][..], extra].concat();
        let first = crate::support::Running::start(&mut sandbox.command(&args))?;
        server.wait_for_requests(1)?;
        let second = crate::support::Running::start(
            sandbox.command(&args).env("FETCHLOOM_TEST_TICKER", "on"),
        )?;
        let waiting = second.wait_for("Waiting iris.csv · another fetchloom is downloading it");
        drop(release);
        waiting?;
        let second = second.finish()?;
        let first = first.finish()?;
        assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr)?);
        assert_eq!(second.status.code(), Some(0), "{}", text(&second.stderr)?);
        let downloads = server
            .requests()
            .iter()
            .filter(|head| !head.contains("if-none-match"))
            .count();
        assert_eq!(downloads, 1, "{extra:?}: the second run downloads nothing");
        assert_eq!(fs::read(sandbox.work().join("out").join("data.csv"))?, IRIS);
    }
    Ok(())
}

/// a run that comes in once the first has the bytes in the cache and not yet in its file finds
/// the link busy and decides only once the first has written the file: the link downloads once,
/// with or without `--sha256`.
#[cfg(debug_assertions)]
#[test]
fn a_run_that_comes_in_before_the_first_has_written_its_file_downloads_nothing() -> Result {
    for extra in [&[][..], &["--sha256", IRIS_SHA256][..]] {
        let sandbox = Sandbox::new()?;
        let mut slow = reply(
            "200 OK",
            &[
                ("Content-Length", &IRIS.len().to_string()),
                ("ETag", "\"v1\""),
            ],
            b"",
        );
        let (release, held) = std::sync::mpsc::channel();
        slow.push(Part::Wait(held));
        slow.push(Part::Bytes(IRIS.to_vec()));
        let unchanged = reply("304 Not Modified", &[("ETag", "\"v1\"")], b"");
        let server = Server::start(PATH, vec![slow, unchanged])?;
        let args = [&["get", &server.url, "-o", "out/data.csv"][..], extra].concat();
        let folder = sandbox.folder("hold")?;
        let (fetched, claimed) = (folder.join("fetched"), folder.join("claimed"));
        let first = Running::start(
            sandbox
                .command(&args)
                .env("FETCHLOOM_TEST_HOLD_FETCHED", &fetched),
        )?;
        server.wait_for_requests(1)?;
        drop(release);
        wait_until("the first run to have the bytes in the cache", || {
            Ok(held_mark(&fetched).exists())
        })?;
        // the first run still holds the link here, so the second finds it busy
        let second = Running::start(
            sandbox
                .command(&args)
                .env("FETCHLOOM_TEST_HOLD_CLAIMED", &claimed),
        )?;
        wait_until("the second run to find the link busy", || {
            Ok(held_mark(&claimed).exists())
        })?;
        fs::write(&fetched, b"")?;
        let first = first.finish()?;
        fs::write(&claimed, b"")?;
        let second = second.finish()?;
        assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr)?);
        assert_eq!(second.status.code(), Some(0), "{}", text(&second.stderr)?);
        let downloads = server
            .requests()
            .iter()
            .filter(|head| !head.contains("if-none-match"))
            .count();
        assert_eq!(downloads, 1, "{extra:?}: the second run downloads nothing");
        assert_eq!(fs::read(sandbox.work().join("out").join("data.csv"))?, IRIS);
    }
    Ok(())
}

/// `folder` and all it holds, made unwritable for everyone, or writable for its owner again.
#[cfg(unix)]
fn set_writable(folder: &std::path::Path, writable: bool) -> Result {
    use std::os::unix::fs::PermissionsExt;
    let (folders, files) = if writable {
        (0o755, 0o644)
    } else {
        (0o555, 0o444)
    };
    let set =
        |path: &std::path::Path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode));
    if writable {
        set(folder, folders)?;
    }
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if fs::symlink_metadata(&path)?.is_dir() {
            set_writable(&path, writable)?;
        } else if writable {
            set(&path, files)?;
        }
    }
    if !writable {
        set(folder, folders)?;
    }
    Ok(())
}

/// a cache this user may not write, as a lab's shared one may be, still lets a get keep a file
/// that holds the bytes `--sha256` names. it did so before a get claimed its link first. a get
/// that needs a download there fails with the shared cache's help, before any request.
#[cfg(unix)]
#[test]
fn a_cache_that_cannot_be_written_still_keeps_a_file_holding_the_named_bytes() -> Result {
    if rustix::process::geteuid().is_root() {
        return crate::support::skipped("unprivileged", "root ignores file permissions");
    }
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    let first = sandbox.run(&["get", &server.url, "-o", "out/data.csv"])?;
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr)?);
    let cache = sandbox.cache();
    set_writable(&cache, false)?;
    let refused = fs::write(cache.join("probe"), b"").is_ok();
    let args = [
        "get",
        &server.url,
        "-o",
        "out/data.csv",
        "--sha256",
        IRIS_SHA256,
    ];
    let kept = if refused {
        None
    } else {
        let again = sandbox.run(&args);
        let elsewhere = sandbox.run(&[args[0], args[1], "-o", "out/other.csv", args[4], args[5]]);
        Some((again, elsewhere))
    };
    set_writable(&cache, true)?;
    let Some((again, elsewhere)) = kept else {
        return crate::support::skipped(
            "permissions",
            "this disk lets anyone write a read-only folder",
        );
    };
    let (again, elsewhere) = (again?, elsewhere?);
    let stderr = text(&again.stderr)?;
    assert_eq!(again.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains("already holds what --sha256 names"),
        "{stderr}"
    );
    let stderr = text(&elsewhere.stderr)?;
    assert_eq!(elsewhere.status.code(), Some(50), "{stderr}");
    assert!(stderr.contains("could not write to the cache"), "{stderr}");
    assert!(
        stderr.contains("the cache is read-only for you"),
        "{stderr}"
    );
    assert_eq!(server.requests().len(), 1, "no download began");
    assert!(!sandbox.work().join("out/other.csv").exists());
    Ok(())
}

/// a get of a file already there, with no hash, in a cache this user may not write, needs a
/// download to compare, which the cache refuses; its help names the two ways that keep the file
/// without one, and both work.
#[cfg(unix)]
#[test]
fn a_cache_that_cannot_be_written_tells_how_to_keep_a_file_already_there() -> Result {
    if rustix::process::geteuid().is_root() {
        return crate::support::skipped("unprivileged", "root ignores file permissions");
    }
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let first = sandbox.run(&["get", &server.url, "-o", "out/data.csv"])?;
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr)?);
    let cache = sandbox.cache();
    set_writable(&cache, false)?;
    let refused = fs::write(cache.join("probe"), b"").is_ok();
    let runs = if refused {
        None
    } else {
        let args = ["get", &server.url, "-o", "out/data.csv"];
        let plain = sandbox.run(&args);
        let offline = sandbox.run(&["--offline", args[0], args[1], args[2], args[3]]);
        let new = sandbox.run(&["get", &server.url, "-o", "out/new.csv"]);
        Some((plain, offline, new))
    };
    set_writable(&cache, true)?;
    let Some((plain, offline, new)) = runs else {
        return crate::support::skipped(
            "permissions",
            "this disk lets anyone write a read-only folder",
        );
    };
    let (plain, offline, new) = (plain?, offline?, new?);
    let stderr = text(&plain.stderr)?;
    assert_eq!(plain.status.code(), Some(50), "{stderr}");
    assert!(stderr.contains("could not write to the cache"), "{stderr}");
    assert!(
        stderr.contains("give its hash with `--sha256 <hash>`, or add `--offline`"),
        "{stderr}"
    );
    assert!(!stderr.contains("ask whoever keeps"), "{stderr}");
    let stderr = text(&offline.stderr)?;
    assert_eq!(offline.status.code(), Some(0), "{stderr}");
    assert!(stderr.contains("already holds what"), "{stderr}");
    let stderr = text(&new.stderr)?;
    assert_eq!(new.status.code(), Some(50), "{stderr}");
    assert!(stderr.contains("ask whoever keeps"), "{stderr}");
    assert_eq!(server.requests().len(), 1, "no download began");
    Ok(())
}

/// a run held just before it claims the link, while the first has the bytes in the cache and not
/// yet in the file, still claims it. it does so once the first has written the file and let it
/// go, with the bytes out of the cache. it decides then, and with `--sha256` asks nothing.
#[cfg(debug_assertions)]
#[test]
fn a_run_held_before_its_claim_decides_after_the_first_has_written_its_file() -> Result {
    let sandbox = Sandbox::new()?;
    let mut slow = reply(
        "200 OK",
        &[
            ("Content-Length", &IRIS.len().to_string()),
            ("ETag", "\"v1\""),
        ],
        b"",
    );
    let (release, held) = std::sync::mpsc::channel();
    slow.push(Part::Wait(held));
    slow.push(Part::Bytes(IRIS.to_vec()));
    let unchanged = reply("304 Not Modified", &[("ETag", "\"v1\"")], b"");
    let server = Server::start(PATH, vec![slow, unchanged])?;
    let args = [
        "get",
        &server.url,
        "-o",
        "out/data.csv",
        "--sha256",
        IRIS_SHA256,
    ];
    let folder = sandbox.folder("hold")?;
    let (fetched, claiming) = (folder.join("fetched"), folder.join("claiming"));
    let first = Running::start(
        sandbox
            .command(&args)
            .env("FETCHLOOM_TEST_HOLD_FETCHED", &fetched),
    )?;
    server.wait_for_requests(1)?;
    drop(release);
    wait_until("the first run to have the bytes in the cache", || {
        Ok(held_mark(&fetched).exists())
    })?;
    let second = Running::start(
        sandbox
            .command(&args)
            .env("FETCHLOOM_TEST_HOLD_CLAIMING", &claiming),
    )?;
    wait_until("the second run to be about to claim the link", || {
        Ok(held_mark(&claiming).exists())
    })?;
    fs::write(&fetched, b"")?;
    let first = first.finish()?;
    fs::write(&claiming, b"")?;
    let second = second.finish()?;
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr)?);
    assert_eq!(second.status.code(), Some(0), "{}", text(&second.stderr)?);
    assert_eq!(server.requests().len(), 1, "the second run asks nothing");
    assert_eq!(fs::read(sandbox.work().join("out").join("data.csv"))?, IRIS);
    Ok(())
}

/// a folder named through a link is common where a drive is mounted into a home folder.
#[test]
fn a_folder_named_through_a_link_gets_the_files_and_their_updates() -> Result {
    let sandbox = Sandbox::new()?;
    let newer = b"sepal_length,species\n5.1,setosa\n";
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(newer, "\"v2\"")])?;
    let real = sandbox.folder("real")?;
    if link_folder(&real, &sandbox.work().join("linked")).is_err() {
        return crate::support::skipped("symlinks", "no symbolic link can be made here");
    }
    for (bytes, run) in [(IRIS, "first"), (newer, "second")] {
        let output = sandbox.run(&["get", &server.url, "--dir", "linked"])?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(0), "{run} run: {stderr}");
        assert_eq!(fs::read(real.join("iris.csv"))?, bytes, "{run} run");
    }
    Ok(())
}

/// the count says files written to the cache, never objects, the cache's own word for them.
#[test]
fn verbose_counters_name_new_files_in_the_cache() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let output = sandbox.run(&["-v", "get", &server.url])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains(" · 1 file written to the cache · "),
        "{stderr}"
    );
    assert!(!stderr.contains("new object"), "{stderr}");
    Ok(())
}

/// an empty file in a synced folder is still reported as a clone or a copy of 0 bytes, with the
/// reason.
#[test]
fn get_reports_zero_byte_copies_in_a_synced_folder() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start("/empty.csv", vec![file(b"", "\"empty\"")])?;
    let output = sandbox
        .command(&["get", &server.url, "-v"])
        .env("OneDrive", sandbox.work())
        .output()?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    if sandbox.links()?.reflink {
        assert!(stderr.contains("cloned from the cache"), "{stderr}");
    } else {
        assert!(stderr.contains("copied, 0 B"), "{stderr}");
        assert!(stderr.contains("1 copy"), "{stderr}");
        assert!(stderr.contains("is inside onedrive"), "{stderr}");
    }
    assert_eq!(
        fs::metadata(sandbox.work().join("empty/empty.csv"))?.len(),
        0
    );
    Ok(())
}

/// a link whose name promises a data file and answers with a web page, as a sign-in form does, is
/// refused unless the page is asked for; a link named as a page, or a file the server names, is
/// taken, the latter with a warning.
#[test]
fn data_file_links_that_answer_with_html_are_refused() -> Result {
    let page = |headers: &[(&'static str, &'static str)]| {
        let mut headers = headers.to_vec();
        headers.push(("Content-Type", "text/html; charset=utf-8"));
        reply("200 OK", &headers, b"<html><form>sign in</form></html>")
    };
    let named = [("Content-Disposition", "attachment; filename=\"iris.csv\"")];
    for (path, headers, args, refused, warns) in [
        ("/iris.csv", &[][..], &[][..], true, false),
        ("/iris.CSV", &[][..], &[][..], true, false),
        ("/iris.csv", &[][..], &["--web-page"][..], false, false),
        ("/export", &named[..], &[][..], false, true),
        ("/index.html", &[][..], &[][..], false, false),
        ("/index.HTM", &[][..], &[][..], false, false),
        ("/index.xhtml", &[][..], &[][..], false, false),
    ] {
        let sandbox = Sandbox::new()?;
        let server = Server::start(path, vec![page(headers)])?;
        let mut asked = vec!["get", server.url.as_str()];
        asked.extend_from_slice(args);
        let output = sandbox.run(&asked)?;
        let stderr = text(&output.stderr)?;
        let code = if refused { 10 } else { 0 };
        assert_eq!(output.status.code(), Some(code), "{path}: {stderr}");
        assert_eq!(
            stderr.contains(&format!(
                "error: {} answered with a web page, such as a sign-in page, not a data file",
                server.url
            )),
            refused,
            "{path}: {stderr}"
        );
        assert_eq!(
            stderr.contains("came back as a web page, not a data file"),
            warns,
            "{path}: {stderr}"
        );
    }
    // a server that labels every file text/html is wrong, not a sign-in page: the bytes decide
    for (path, body) in [
        ("/a.csv", &b"a,b\n1,2\n3,4\n"[..]),
        ("/a.json", br#"{"rows": [1, 2]}"#),
        (
            "/a.xml",
            b"<?xml version=\"1.0\"?><rows><row>1</row></rows>",
        ),
    ] {
        let sandbox = Sandbox::new()?;
        let mislabelled = reply(
            "200 OK",
            &[("Content-Type", "text/html; charset=utf-8")],
            body,
        );
        let server = Server::start(path, vec![mislabelled])?;
        let output = sandbox.run(&["get", &server.url, "-o", "got"])?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(0), "{path}: {stderr}");
        assert_eq!(fs::read(sandbox.work().join("got"))?, body, "{path}");
    }
    // a refused add wrote no data.toml entry, with --as or without, so the flag is the way in
    for named in [&[][..], &["--as", "fpx"][..]] {
        let sandbox = Sandbox::new()?;
        let server = Server::start("/iris.csv", vec![page(&[])])?;
        let mut args = vec!["add", server.url.as_str()];
        args.extend_from_slice(named);
        let added = sandbox.run(&args)?;
        let stderr = text(&added.stderr)?;
        assert_eq!(added.status.code(), Some(10), "{stderr}");
        assert!(
            stderr.contains("if the page itself is the data, add --web-page"),
            "{named:?}: {stderr}"
        );
        assert!(!stderr.contains("[datasets."), "{named:?}: {stderr}");
        let site = server.url.trim_start_matches("http://");
        let site = site.split('/').next().unwrap_or(site);
        assert!(
            stderr.contains(&format!("`fetchloom auth login {site}`")),
            "the sign-in names the port: {stderr}"
        );
        assert!(!sandbox.work().join("data.lock").exists());
    }
    Ok(())
}

/// a link that answers with a web page is refused as an invalid source before the cache sees it,
/// by `get` and by `add` alike.
#[test]
fn a_link_that_answers_with_a_web_page_is_refused_before_the_cache() -> Result {
    let sandbox = Sandbox::new()?;
    let listing = || {
        reply(
            "200 OK",
            &[("Content-Type", "text/html; charset=utf-8")],
            b"<html><a href=\"part-1.zip\">part-1.zip</a></html>",
        )
    };
    let server = Server::start("/shards/", vec![listing(), listing()])?;
    for command in ["get", "add"] {
        let output = sandbox.run(&["--json", command, &server.url])?;
        let document = json(&output)?;
        assert_eq!(output.status.code(), Some(10), "{command}: {document}");
        assert_eq!(document["errors"][0]["kind"], "source.invalid");
        assert_eq!(
            document["errors"][0]["message"],
            format!(
                "{} answered with a web page, not a file or a folder listing fetchloom reads",
                server.url
            )
        );
        assert_eq!(document["work"]["objects_written"], 0);
    }
    assert_eq!(server.requests().len(), 2);
    assert_eq!(objects(&sandbox), 0);
    assert!(!sandbox.work().join("data.toml").exists());
    assert!(!sandbox.work().join("shards").exists());
    Ok(())
}

/// the help for the page of a share on onedrive, sharepoint or box.
#[cfg(debug_assertions)]
const SAVED_IN_A_BROWSER: &str = "download the file from that page in a browser, then add the file it saved with `fetchloom add <file>`";

/// shares on each service, whose links answer with a page, and two nextcloud or owncloud shares
/// whose links with /download answer with the file, through `FETCHLOOM_TEST_HOSTS`.
#[cfg(debug_assertions)]
fn shares() -> Result<crate::support::Routes> {
    let page = || {
        reply(
            "200 OK",
            &[("Content-Type", "text/html; charset=utf-8")],
            b"<!doctype html><html><body>shared with you</body></html>",
        )
    };
    let length = IRIS.len().to_string();
    let shared = || {
        reply(
            "200 OK",
            &[
                ("Content-Length", &length),
                ("Content-Disposition", "attachment; filename=\"iris.csv\""),
            ],
            IRIS,
        )
    };
    crate::support::Routes::start(vec![
        ("/1drv.ms/u/s!AbCdEf".to_owned(), page()),
        (
            "/contoso.sharepoint.com/:x:/g/personal/ada/EAbC?e=x1".to_owned(),
            page(),
        ),
        (
            "/contoso.sharepoint.com/sites/lab/Shared%20Documents/iris.csv".to_owned(),
            page(),
        ),
        ("/app.box.com/s/abc123".to_owned(), page()),
        ("/cloud.example.org/s/AbCdEf123".to_owned(), page()),
        (
            "/cloud.example.org/s/AbCdEf123/download".to_owned(),
            shared(),
        ),
        (
            "/lab.example.org/owncloud/index.php/s/XyZ789/".to_owned(),
            page(),
        ),
        (
            "/lab.example.org/owncloud/index.php/s/XyZ789/download".to_owned(),
            shared(),
        ),
    ])
}

/// the page a link to a share on onedrive, sharepoint or box answers with is not its file: the
/// refusal names the service and says to save the file from a browser and add it by its path. a
/// nextcloud or owncloud share's help adds the same link with /download, given whole.
#[cfg(debug_assertions)]
#[test]
fn a_shares_page_is_told_apart_from_its_file() -> Result {
    let sandbox = Sandbox::new()?;
    let hosts = shares()?;
    let cloud = |download: &str| {
        format!(
            "{SAVED_IN_A_BROWSER}. if it is a nextcloud or owncloud share, the same link with /download gives the file: {download}"
        )
    };
    for (link, message, help) in [
        (
            "https://1drv.ms/u/s!AbCdEf",
            "https://1drv.ms/u/s!AbCdEf answered with a OneDrive page, not the file",
            SAVED_IN_A_BROWSER.to_owned(),
        ),
        (
            "https://contoso.sharepoint.com/:x:/g/personal/ada/EAbC?e=x1",
            "https://contoso.sharepoint.com/:x:/g/personal/ada/EAbC?e=*** answered with a SharePoint page, not the file",
            SAVED_IN_A_BROWSER.to_owned(),
        ),
        (
            "https://contoso.sharepoint.com/sites/lab/Shared%20Documents/iris.csv",
            "https://contoso.sharepoint.com/sites/lab/Shared%20Documents/iris.csv answered with a SharePoint page, not the file",
            SAVED_IN_A_BROWSER.to_owned(),
        ),
        (
            "https://app.box.com/s/abc123",
            "https://app.box.com/s/abc123 answered with a Box page, not the file",
            SAVED_IN_A_BROWSER.to_owned(),
        ),
        (
            "https://cloud.example.org/s/AbCdEf123",
            "https://cloud.example.org/s/AbCdEf123 answered with a web page, such as a nextcloud share's page, not the file",
            cloud("https://cloud.example.org/s/AbCdEf123/download"),
        ),
        (
            "https://lab.example.org/owncloud/index.php/s/XyZ789/",
            "https://lab.example.org/owncloud/index.php/s/XyZ789/ answered with a web page, such as a nextcloud share's page, not the file",
            cloud("https://lab.example.org/owncloud/index.php/s/XyZ789/download"),
        ),
    ] {
        for args in [
            &["--json", "add", link][..],
            &["--json", "add", link, "--dry-run"],
            &["--json", "get", link],
        ] {
            let output = sandbox
                .command(args)
                .env("FETCHLOOM_TEST_HOSTS", &hosts.url)
                .output()?;
            assert_eq!(
                output.status.code(),
                Some(10),
                "{args:?}: {}",
                text(&output.stderr)?
            );
            let error = &json(&output)?["errors"][0];
            assert_eq!(error["kind"], "source.invalid", "{args:?}: {error}");
            assert_eq!(error["message"], message, "{args:?}: {error}");
            assert_eq!(error["help"], help, "{args:?}: {error}");
        }
    }
    Ok(())
}

/// what a share's refusal offers works as it reads: `get` and `add` fetch a nextcloud or owncloud
/// share's link with /download, and the file a browser saved is added by the line the help gives.
#[cfg(debug_assertions)]
#[test]
fn what_a_shares_refusal_offers_gets_its_file() -> Result {
    let sandbox = Sandbox::new()?;
    let hosts = shares()?;
    let run = |args: &[&str]| {
        sandbox
            .command(args)
            .env("FETCHLOOM_TEST_HOSTS", &hosts.url)
            .output()
    };
    for (download, saved) in [
        ("https://cloud.example.org/s/AbCdEf123/download", "a.csv"),
        (
            "https://lab.example.org/owncloud/index.php/s/XyZ789/download",
            "b.csv",
        ),
    ] {
        let got = run(&["get", download, "-o", saved])?;
        assert_eq!(got.status.code(), Some(0), "{}", text(&got.stderr)?);
        assert_eq!(fs::read(sandbox.work().join(saved))?, IRIS);
    }
    let added = run(&["add", "https://cloud.example.org/s/AbCdEf123/download"])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    assert_eq!(
        fs::read(sandbox.work().join("data").join("iris").join("iris.csv"))?,
        IRIS
    );
    fs::write(sandbox.work().join("saved.csv"), IRIS)?;
    let line = SAVED_IN_A_BROWSER.split('`').nth(1).unwrap_or_default();
    let line = line.replace("<file>", "./saved.csv");
    let words: Vec<&str> = line.split(' ').skip(1).collect();
    let saved = run(&words)?;
    assert_eq!(saved.status.code(), Some(0), "{}", text(&saved.stderr)?);
    assert_eq!(
        fs::read(sandbox.work().join("data").join("saved").join("saved.csv"))?,
        IRIS
    );
    Ok(())
}

/// the page of a file in a repository is turned into the raw link of the file, which is said before
/// anything downloads.
#[test]
fn repository_file_pages_report_the_raw_link_before_downloading() -> Result {
    let sandbox = Sandbox::new()?;
    let output = sandbox.run(&[
        "get",
        "https://github.com/mwaskom/seaborn-data/blob/master/iris.csv",
        "--offline",
    ])?;
    let stderr = text(&output.stderr)?;
    assert!(!output.status.success());
    assert!(stderr.contains("Using raw file"), "{stderr}");
    assert!(
        stderr.contains("https://raw.githubusercontent.com/mwaskom/seaborn-data/master/iris.csv"),
        "{stderr}"
    );
    Ok(())
}

/// a link with no file name takes the name of its redirect, unless the final answer names the
/// file, which wins.
#[test]
fn extensionless_links_use_redirect_names_and_prefer_final_names() -> Result {
    for final_name in [None, Some("final.mat")] {
        let sandbox = Sandbox::new()?;
        let mut headers = vec![("Content-Type", "application/octet-stream")];
        let disposition = final_name.map(|name| format!("attachment; filename={name}"));
        if let Some(value) = disposition.as_deref() {
            headers.push(("Content-Disposition", value));
        }
        let server = Server::start(
            "/files/9778519",
            vec![
                reply(
                    "302 Found",
                    &[
                        ("Location", "/storage"),
                        ("Content-Disposition", "attachment;filename=dir.mat"),
                    ],
                    b"",
                ),
                reply("200 OK", &headers, IRIS),
            ],
        )?;
        let output = sandbox.run(&["get", &server.url])?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let (folder, name) = if final_name.is_some() {
            ("final", "final.mat")
        } else {
            ("dir", "dir.mat")
        };
        assert_eq!(fs::read(sandbox.work().join(folder).join(name))?, IRIS);
        let offline = sandbox.run(&["get", &server.url, "--offline", "--dir", "cached"])?;
        assert!(offline.status.success(), "{}", text(&offline.stderr)?);
        assert_eq!(fs::read(sandbox.work().join("cached").join(name))?, IRIS);
        assert_eq!(server.requests().len(), 2);
    }
    Ok(())
}

/// a link that is only a number keeps the number as its name and suggests a link to the article or
/// its DOI instead.
#[test]
fn unnamed_numeric_links_keep_the_number_and_suggest_an_article_or_doi() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start("/files/9778519", vec![file(IRIS, "\"v1\"")])?;
    let output = sandbox.run(&["get", &server.url])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert_eq!(
        fs::read(sandbox.work().join("9778519").join("9778519"))?,
        IRIS
    );
    assert!(stderr.contains("article or DOI link"), "{stderr}");
    Ok(())
}

/// offline, an identifier that needs a lookup says the lookup needs the internet.
#[test]
fn offline_identifiers_explain_why_lookup_needs_the_internet() -> Result {
    for reference in [
        "zenodo:3608990",
        "figshare:123",
        "doi:10.5281/zenodo.3608990",
    ] {
        let sandbox = Sandbox::new()?;
        let output = sandbox.run(&["get", reference, "--offline"])?;
        assert_eq!(output.status.code(), Some(20));
        let stderr = text(&output.stderr)?;
        assert!(
            stderr.contains(&format!("looking up {reference} needs the internet")),
            "{stderr}"
        );
        assert!(
            stderr.contains(
                "help: run it again without --offline. after that, a link that keeps one file works offline too"
            ),
            "{stderr}"
        );
        assert!(!stderr.contains("project"), "{stderr}");
        assert!(!stderr.contains("to pin it"), "{stderr}");
    }
    Ok(())
}

const WINE: &[u8] = b"alcohol,malic_acid,class\n14.23,1.71,1\n";
const IRIS_SHA256: &str = "d144ff83495e88cf892b8415db97343ff575bf11e47b6d08727499c4f32ffa9d";

/// two links on servers of their own, each serving its file once.
fn two_files() -> Result<(Server, Server)> {
    Ok((
        Server::start("/iris.csv", vec![file(IRIS, "\"v1\"")])?,
        Server::start("/wine.csv", vec![file(WINE, "\"w1\"")])?,
    ))
}

/// several links with `--dir` each get a folder of their own inside it, and stdout names them.
#[test]
fn several_links_land_in_folders_of_their_own_inside_the_output() -> Result {
    let sandbox = Sandbox::new()?;
    let (iris, wine) = two_files()?;
    let output = sandbox.run(&["get", &iris.url, &wine.url, "--dir", "downloads"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    let downloads = sandbox.work().join("downloads");
    assert_eq!(fs::read(downloads.join("iris").join("iris.csv"))?, IRIS);
    assert_eq!(fs::read(downloads.join("wine").join("wine.csv"))?, WINE);
    assert_eq!(
        text(&output.stdout)?,
        format!(
            "{}\n{}\n",
            downloads.join("iris").display(),
            downloads.join("wine").display()
        ),
        "one folder a line, in the order given"
    );
    assert!(stderr.contains("Finished 2 links · 2 files"), "{stderr}");
    Ok(())
}

/// an input file lists one link a line, and blank lines, comments and padding around a link are
/// skipped.
#[test]
fn an_input_file_lists_links_and_skips_blank_lines_and_comments() -> Result {
    let sandbox = Sandbox::new()?;
    let (iris, wine) = two_files()?;
    // links in a list are not typed on the command line, so their servers must be allowed
    sandbox.allow(&iris.url);
    sandbox.allow(&wine.url);
    let list = format!(
        "# measurements to compare\r\n\r\n{}\n   {}   \n# done\n",
        iris.url, wine.url
    );
    fs::write(sandbox.work().join("links.txt"), list)?;
    let output = sandbox.run(&["--json", "get", "-i", "links.txt"])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout)?);
    let document = json(&output)?;
    let items = document["result"]["items"]
        .as_array()
        .ok_or("items is not an array")?;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["reference"], iris.url.as_str());
    assert_eq!(items[1]["reference"], wine.url.as_str());
    assert!(items.iter().all(|item| item["status"] == "ok"), "{items:?}");
    assert_eq!(document["result"]["folder"], serde_json::Value::Null);
    assert_eq!(
        fs::read(sandbox.work().join("iris").join("iris.csv"))?,
        IRIS
    );
    assert_eq!(
        fs::read(sandbox.work().join("wine").join("wine.csv"))?,
        WINE
    );
    Ok(())
}

/// a line of an input file may end in a sha256, and a wrong one fails that link alone.
#[test]
fn get_reads_an_optional_sha256_per_line() -> Result {
    let sandbox = Sandbox::new()?;
    let (iris, wine) = two_files()?;
    sandbox.allow(&iris.url);
    sandbox.allow(&wine.url);
    let wrong = "0".repeat(64);
    fs::write(
        sandbox.work().join("links.txt"),
        format!("{} sha256:{IRIS_SHA256}\n{} {wrong}\n", iris.url, wine.url),
    )?;
    let output = sandbox.run(&["--json", "get", "-i", "links.txt", "--dir", "out"])?;
    assert_eq!(output.status.code(), Some(30), "{}", text(&output.stdout)?);
    let document = json(&output)?;
    let items = &document["result"]["items"];
    assert_eq!(items[0]["status"], "ok", "{items}");
    assert_eq!(items[1]["status"], "error", "{items}");
    assert_eq!(items[1]["error"]["kind"], "integrity.mismatch");
    assert_eq!(
        items[1]["error"]["message"],
        "wine.csv does not match the SHA-256 on line 2 of links.txt"
    );
    let out = sandbox.work().join("out");
    assert_eq!(fs::read(out.join("iris").join("iris.csv"))?, IRIS);
    assert!(
        !out.join("wine").exists(),
        "a wrong hash keeps its file out"
    );
    Ok(())
}

/// `--input-file -` reads the links from stdin.
#[test]
fn a_dash_reads_the_links_from_stdin() -> Result {
    let sandbox = Sandbox::new()?;
    let (iris, wine) = two_files()?;
    sandbox.allow(&iris.url);
    sandbox.allow(&wine.url);
    let mut child = sandbox
        .command(&["get", "--input-file", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().ok_or("stdin was not piped")?;
    std::io::Write::write_all(
        &mut stdin,
        format!("{}\n{}\n", iris.url, wine.url).as_bytes(),
    )?;
    drop(stdin);
    let output = child.wait_with_output()?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    // a pipe is no person typing, so nothing says how to end it
    assert!(!stderr.contains("reading links"), "{stderr}");
    assert_eq!(
        fs::read(sandbox.work().join("iris").join("iris.csv"))?,
        IRIS
    );
    assert_eq!(
        fs::read(sandbox.work().join("wine").join("wine.csv"))?,
        WINE
    );
    Ok(())
}

/// one link that fails leaves the others placed, and the run fails with that link's exit code.
#[test]
fn one_failed_link_leaves_the_others_and_fails_the_run() -> Result {
    let sandbox = Sandbox::new()?;
    let unchanged = || reply("304 Not Modified", &[("ETag", "\"v1\"")], b"");
    let gone = || reply("404 Not Found", &[("Content-Length", "0")], b"");
    let iris = Server::start("/iris.csv", vec![file(IRIS, "\"v1\""), unchanged()])?;
    let missing = Server::start("/gone.csv", vec![gone(), gone()])?;
    let wine = Server::start("/wine.csv", vec![file(WINE, "\"w1\"")])?;
    let output = sandbox.run(&["--json", "get", &iris.url, &missing.url, &wine.url])?;
    assert_eq!(output.status.code(), Some(10), "{}", text(&output.stdout)?);
    assert_eq!(
        fs::read(sandbox.work().join("iris").join("iris.csv"))?,
        IRIS
    );
    assert_eq!(
        fs::read(sandbox.work().join("wine").join("wine.csv"))?,
        WINE
    );
    assert!(!sandbox.work().join("gone").exists());
    let document = json(&output)?;
    assert_eq!(document["status"], "error");
    let error = &document["errors"][0];
    assert_eq!(error["kind"], "reference.unresolved");
    assert_eq!(error["message"], "1 of 3 links could not be fetched");
    assert_eq!(error["failures"][0]["file"], missing.url.as_str());
    assert_eq!(error["failures"][0]["kind"], "reference.unresolved");
    let items = document["result"]["items"]
        .as_array()
        .ok_or("a failed run keeps its items")?;
    let statuses: Vec<&str> = items
        .iter()
        .filter_map(|item| item["status"].as_str())
        .collect();
    assert_eq!(statuses, ["ok", "error", "ok"]);
    assert_eq!(items[1]["error"]["kind"], "reference.unresolved");
    assert_eq!(items[1]["folder"], serde_json::Value::Null);
    assert_eq!(
        items[2]["folder"],
        sandbox.work().join("wine").display().to_string()
    );
    assert_eq!(items[2]["files"][0]["path"], "wine.csv");

    let told = sandbox.run(&["get", &iris.url, &missing.url])?;
    let stderr = text(&told.stderr)?;
    assert_eq!(told.status.code(), Some(10), "{stderr}");
    assert!(
        stderr.contains("error: 1 of 2 links could not be fetched"),
        "{stderr}"
    );
    sandbox.filters().bind(|| insta::assert_snapshot!(stderr));
    Ok(())
}

/// the cause and its help come once, with each link once, while `--json` keeps every link's own
/// failure; an add of the same links tells the cause once too.
#[test]
fn links_that_fail_alike_are_told_once() -> Result {
    let sandbox = Sandbox::new()?;
    let site = crate::support::Routes::start(vec![(
        "/denied.csv".to_owned(),
        reply("403 Forbidden", &[("Content-Length", "0")], b""),
    )])?;
    sandbox.allow(&site.url);
    let links: Vec<String> = ["gone/a.csv", "gone/b.csv", "denied.csv", "gone/d.csv"]
        .iter()
        .map(|path| format!("{}/{path}", site.url))
        .collect();
    fs::write(sandbox.work().join("links.txt"), links.join("\n"))?;
    let output = sandbox.run(&["get", "-i", "links.txt"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(10), "{stderr}");
    for link in &links {
        assert_eq!(stderr.matches(link.as_str()).count(), 1, "{link}\n{stderr}");
    }
    assert_eq!(stderr.matches("has nothing at").count(), 1, "{stderr}");
    assert_eq!(stderr.matches("if it moved").count(), 1, "{stderr}");
    sandbox.filters().bind(|| insta::assert_snapshot!(stderr));

    let document = json(&sandbox.run(&["--json", "get", "-i", "links.txt"])?)?;
    let failures = document["errors"][0]["failures"]
        .as_array()
        .ok_or("each failed link keeps its failure")?;
    assert_eq!(failures.len(), links.len(), "{document}");
    for (failure, link) in failures.iter().zip(&links) {
        assert_eq!(failure["file"], link.as_str(), "{document}");
        let message = failure["message"].as_str().unwrap_or_default();
        assert!(message.contains(link.as_str()), "{document}");
    }

    let mut args = vec!["add"];
    args.extend(links.iter().map(String::as_str));
    let added = sandbox.run(&args)?;
    let stderr = text(&added.stderr)?;
    assert_eq!(added.status.code(), Some(10), "{stderr}");
    assert_eq!(stderr.matches("has nothing at").count(), 1, "{stderr}");
    assert_eq!(stderr.matches("if it moved").count(), 1, "{stderr}");
    Ok(())
}

/// a sha256 that matches lets the file in, whatever the case it is written in.
#[test]
fn a_matching_sha256_lets_the_file_in() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let output = sandbox.run(&["get", &server.url, "--sha256", &IRIS_SHA256.to_uppercase()])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    assert_eq!(
        fs::read(sandbox.work().join("iris").join("iris.csv"))?,
        IRIS
    );
    Ok(())
}

/// `--sha256` takes a hash as `-i` lists and sites write it, after `sha256:`.
#[test]
fn sha256_takes_the_form_sites_write() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let prefixed = format!("sha256:{IRIS_SHA256}");
    let output = sandbox.run(&["get", &server.url, "-o", "data.csv", "--sha256", &prefixed])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    assert_eq!(fs::read(sandbox.work().join("data.csv"))?, IRIS);
    Ok(())
}

/// a hash that differs late still reads apart: both print whole, one under the other within 80
/// columns, to check against a published checksum, and JSON gives them in one detail.
#[test]
fn another_sha256_stops_the_file_before_it_is_placed() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    let late = if &IRIS_SHA256[30..31] == "0" {
        "1"
    } else {
        "0"
    };
    let wrong = format!("{}{late}{}", &IRIS_SHA256[..30], &IRIS_SHA256[31..]);
    let output = sandbox.run(&["--json", "get", &server.url, "--sha256", &wrong])?;
    assert_eq!(output.status.code(), Some(30), "{}", text(&output.stdout)?);
    let document = json(&output)?;
    let error = &document["errors"][0];
    assert_eq!(error["kind"], "integrity.mismatch");
    assert_eq!(error["message"], "iris.csv does not match --sha256");
    assert_eq!(
        error["details"][0],
        format!("expected sha256 {wrong}, got {IRIS_SHA256}")
    );
    let told = sandbox.run(&["get", &server.url, "--sha256", &wrong])?;
    assert_eq!(told.status.code(), Some(30));
    assert!(
        text(&told.stderr)?.contains(&format!("  expected {wrong}\n  got      {IRIS_SHA256}\n")),
        "{}",
        text(&told.stderr)?
    );
    assert!(!sandbox.work().join("iris").exists());
    Ok(())
}

/// search words go with no other link, and one `--sha256` goes with one link, each said plainly.
#[test]
fn several_links_take_no_search_words_and_one_sha256_takes_one_link() -> Result {
    let sandbox = Sandbox::new()?;
    for (arguments, expected) in [
        (
            &["get", "https://example.org/iris.csv", "iris"][..],
            "\"iris\" is not a link, a DOI or an id",
        ),
        (
            &[
                "get",
                "https://example.org/iris.csv",
                "https://example.org/wine.csv",
                "--sha256",
                IRIS_SHA256,
            ],
            "--sha256 checks one file, and this get has 2 links",
        ),
        (
            &["get", "https://example.org/iris.csv", "--sha256", "abc"],
            "error: --sha256 cannot be \"abc\"\n  help: a SHA-256 is 64 hex digits",
        ),
    ] {
        let output = sandbox.run(arguments)?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(2), "{arguments:?}: {stderr}");
        assert!(stderr.contains(expected), "{arguments:?}: {stderr}");
    }
    fs::write(
        sandbox.work().join("links.txt"),
        "https://example.org/iris.csv\nfashion mnist\n",
    )?;
    let listed = sandbox.run(&["get", "-i", "links.txt"])?;
    let stderr = text(&listed.stderr)?;
    assert_eq!(listed.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("line 2 of links.txt is not a link, a DOI or an id"),
        "{stderr}"
    );
    fs::write(sandbox.work().join("empty.txt"), "# nothing yet\n\n")?;
    let empty = sandbox.run(&["get", "-i", "empty.txt"])?;
    assert_eq!(empty.status.code(), Some(2));
    let stderr = text(&empty.stderr)?;
    assert!(stderr.contains("empty.txt lists no links"), "{stderr}");
    assert!(
        stderr.contains("help: put one link per line in it."),
        "{stderr}"
    );
    Ok(())
}
/// a line of a list holding what a shell would run gets a search that runs none of it when pasted:
/// on windows, where no command holds `$` or `&` safely, placeholders stand in and are named.
#[test]
fn a_listed_line_of_shell_words_suggests_a_search_that_runs_nothing() -> Result {
    let sandbox = Sandbox::new()?;
    fs::write(sandbox.work().join("links.txt"), "iris $(id) a;b&c it's\n")?;
    let search = if cfg!(windows) {
        r#"fetchloom search iris "<name>" "<name 2>" "it's""#
    } else {
        r#"fetchloom search iris '$(id)' "a;b&c" "it's""#
    };
    let help = format!("find its id with `{search}`, then list that instead");
    let named = [
        "<name> is $(id), which no command here can hold safely",
        "<name 2> is a;b&c, which no command here can hold safely",
    ];
    let shown = sandbox.run(&["get", "-i", "links.txt"])?;
    let stderr = text(&shown.stderr)?;
    assert_eq!(shown.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains(&format!("help: {help}")), "{stderr}");
    let output = sandbox.run(&["--json", "get", "-i", "links.txt"])?;
    let document = json(&output)?;
    let error = &document["errors"][0];
    assert_eq!(error["help"], help.as_str(), "{document}");
    // a search changes nothing, so its words, quoted, make a fix; a placeholder makes none
    let fix = if cfg!(windows) {
        serde_json::Value::Null
    } else {
        serde_json::Value::from(search)
    };
    assert_eq!(error["fix"], fix, "{document}");
    let details = error["details"].as_array().ok_or("no details")?;
    for line in named {
        let told = details.iter().any(|detail| detail == line);
        assert_eq!(told, cfg!(windows), "{line}: {document}");
        assert_eq!(stderr.contains(line), cfg!(windows), "{line}: {stderr}");
    }
    Ok(())
}

/// two links that would take one folder name get a folder each, the second numbered.
#[test]
fn links_named_alike_each_get_their_own_folder() -> Result {
    let sandbox = Sandbox::new()?;
    let first = Server::start("/data.csv", vec![file(IRIS, "\"v1\"")])?;
    let second = Server::start("/data.csv", vec![file(WINE, "\"w1\"")])?;
    let output = sandbox.run(&["--json", "get", &first.url, &second.url])?;
    assert!(output.status.success(), "{}", text(&output.stdout)?);
    assert_eq!(
        fs::read(sandbox.work().join("data").join("data.csv"))?,
        IRIS
    );
    assert_eq!(
        fs::read(sandbox.work().join("data-2").join("data.csv"))?,
        WINE
    );
    let document = json(&output)?;
    let folders: Vec<String> = document["result"]["items"]
        .as_array()
        .ok_or("no items")?
        .iter()
        .filter_map(|item| item["folder"].as_str().map(str::to_owned))
        .collect();
    assert!(
        folders[0].ends_with("data") && folders[1].ends_with("data-2"),
        "{folders:?}"
    );
    Ok(())
}

/// a link or junction to the first link's folder is that folder, so the second gets its own.
#[test]
fn a_folder_reached_through_a_link_is_not_filled_twice() -> Result {
    let sandbox = Sandbox::new()?;
    let one = sandbox.work().join("one");
    fs::create_dir_all(&one)?;
    if link_folder(&one, &sandbox.work().join("two")).is_err() {
        return crate::support::skipped("symlinks", "no symbolic link can be made here");
    }
    let zipped = |bytes: &[u8]| -> Result<Vec<u8>> { zip_of(&[("data.csv", bytes)]) };
    let first = Server::start("/one.zip", vec![file(&zipped(IRIS)?, "\"one\"")])?;
    let second = Server::start("/two.zip", vec![file(&zipped(WINE)?, "\"two\"")])?;
    let output = sandbox.run(&["--json", "get", &first.url, &second.url])?;
    assert!(output.status.success(), "{}", text(&output.stdout)?);
    assert_eq!(fs::read(one.join("data.csv"))?, IRIS);
    assert_eq!(
        fs::read(sandbox.work().join("two-2").join("data.csv"))?,
        WINE
    );
    let document = json(&output)?;
    let folders: Vec<&str> = document["result"]["items"]
        .as_array()
        .ok_or("no items")?
        .iter()
        .filter_map(|item| item["folder"].as_str())
        .collect();
    assert!(
        folders.len() == 2 && folders[0].ends_with("one") && folders[1].ends_with("two-2"),
        "{folders:?}"
    );
    Ok(())
}

/// a rerun of links that took numbered folders finds the same folders again, whether the links
/// came on the command line or in a list.
#[test]
fn duplicate_stems_reuse_their_folders_on_a_rerun() -> Result {
    for listed in [false, true] {
        let sandbox = Sandbox::new()?;
        let first = Server::start(
            "/data.csv",
            vec![
                file(IRIS, "\"v1\""),
                reply("304 Not Modified", &[("ETag", "\"v1\"")], b""),
            ],
        )?;
        sandbox.allow(&first.url);
        let second = Server::start(
            "/data.tsv",
            vec![
                file(WINE, "\"w1\""),
                reply("304 Not Modified", &[("ETag", "\"w1\"")], b""),
            ],
        )?;
        sandbox.allow(&second.url);
        fs::write(
            sandbox.work().join("links.txt"),
            format!("{}\n{}\n", first.url, second.url),
        )?;
        let args = if listed {
            vec!["--json", "get", "-i", "links.txt", "--dir", "downloads"]
        } else {
            vec![
                "--json",
                "get",
                first.url.as_str(),
                second.url.as_str(),
                "--dir",
                "downloads",
            ]
        };
        for again in [false, true] {
            let output = sandbox.run(&args)?;
            assert!(
                output.status.success(),
                "listed={listed}, again={again}: {}",
                text(&output.stdout)?
            );
            let document = json(&output)?;
            let items = document["result"]["items"].as_array().ok_or("no items")?;
            assert_eq!(items.len(), 2);
            assert!(items.iter().all(|item| item["status"] == "ok"));
            let parent = sandbox.work().join("downloads");
            for (index, folder, name, bytes) in [
                (0, "data", "data.csv", IRIS),
                (1, "data-2", "data.tsv", WINE),
            ] {
                assert_eq!(
                    items[index]["folder"],
                    parent.join(folder).display().to_string()
                );
                assert_eq!(fs::read(parent.join(folder).join(name))?, bytes);
            }
            if again {
                assert_eq!(document["work"]["bytes_down"], 0);
            }
        }
        assert_eq!(first.requests().len(), 2);
        assert_eq!(second.requests().len(), 2);
    }
    Ok(())
}

/// `--yes` goes on anyway, as a disk that compresses what it stores may hold it.
#[test]
fn a_download_the_cache_disk_cannot_hold_asks_first() -> Result {
    let sandbox = Sandbox::new()?;
    let body = vec![b'x'; 2048];
    let server = Server::start(PATH, vec![file(&body, "\"v1\""), file(&body, "\"v1\"")])?;
    let output = sandbox
        .command(&["--json", "get", &server.url])
        .env("FETCHLOOM_TEST_FREE", "1000")
        .output()?;
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr)?);
    let document = json(&output)?;
    assert_eq!(document["errors"][0]["kind"], "unconfirmed");
    assert_eq!(
        document["errors"][0]["message"],
        format!(
            "downloading iris.csv needs at least 2.0 KiB on the disk holding the cache at {}, which has 1000 B free",
            sandbox.cache().display()
        )
    );
    assert!(
        document["errors"][0]["help"]
            .as_str()
            .is_some_and(|help| help.contains("FETCHLOOM_CACHE") && help.contains("--yes")),
        "{}",
        document["errors"][0]["help"]
    );
    assert_eq!(document["work"]["bytes_down"], 0);
    let output = sandbox
        .command(&["get", "--yes", &server.url])
        .env("FETCHLOOM_TEST_FREE", "1000")
        .output()?;
    assert!(output.status.success(), "{}", text(&output.stderr)?);
    Ok(())
}

/// a get, which has no project, past the `cache_budget` is told what frees room without one: with
/// --yes it warns without the refusal's `add --yes`, and a cache past its budget before the
/// download is said to be, not to leave the download 0 B.
#[test]
fn a_get_past_the_budget_is_told_what_frees_room_without_a_project() -> Result {
    let sandbox = Sandbox::new()?;
    let body = vec![b'x'; 4096];
    // without a length, the body ends when the server hangs up
    let server = Server::start(
        PATH,
        vec![reply("200 OK", &[], &body), reply("200 OK", &[], &body)],
    )?;
    let get = |args: &[&str]| {
        sandbox
            .command(args)
            .env("FETCHLOOM_CACHE_BUDGET", "1B")
            .output()
    };
    let gone_on = get(&["--json", "get", "--yes", &server.url])?;
    let document = json(&gone_on)?;
    assert_eq!(gone_on.status.code(), Some(0), "{document}");
    let warned = crate::support::warning(&document, "cache.over_budget");
    assert_eq!(
        warned["message"],
        "downloading iris.csv took all of the 1 B cache_budget, and its server never said its size; --yes goes on while the disk has room",
        "{document}"
    );
    assert_eq!(
        warned["help"],
        "`fetchloom cache gc --now` frees what no project needs, or raise FETCHLOOM_CACHE_BUDGET",
        "{document}"
    );
    let refused = get(&["--json", "get", "-o", "again.csv", &server.url])?;
    let document = json(&refused)?;
    assert_eq!(refused.status.code(), Some(1), "{document}");
    let error = &document["errors"][0];
    let message = error["message"].as_str().unwrap_or_default();
    assert!(
        message.starts_with("the cache already held ")
            && message.ends_with(
                ", past its 1 B cache_budget, before downloading iris.csv, and its server never said its size"
            ),
        "{document}"
    );
    let help = error["help"].as_str().unwrap_or_default();
    assert!(
        help.starts_with(
            "`fetchloom cache gc --now` frees what no project needs, or raise FETCHLOOM_CACHE_BUDGET, then run "
        ) && help.ends_with(" again. add --yes to go on anyway"),
        "{document}"
    );
    Ok(())
}

/// the bytes are counted as they come, so it stops before the disk fills; `--yes` goes on.
#[test]
fn a_download_of_unknown_size_stops_once_it_passes_the_free_space() -> Result {
    let sandbox = Sandbox::new()?;
    let body = vec![b'x'; 4096];
    // without a length, the body ends when the server hangs up
    let server = Server::start(
        PATH,
        vec![reply("200 OK", &[], &body), reply("200 OK", &[], &body)],
    )?;
    // with --yes too: nothing else would end a body that never ends
    for args in [
        ["--json", "get", server.url.as_str()].as_slice(),
        ["--json", "get", "--yes", server.url.as_str()].as_slice(),
    ] {
        // 1 MiB stays free, so the disk spares 1,000 bytes
        let output = sandbox
            .command(args)
            .env("FETCHLOOM_TEST_FREE", ((1 << 20) + 1000).to_string())
            .output()?;
        assert_eq!(output.status.code(), Some(50), "{}", text(&output.stderr)?);
        let document = json(&output)?;
        let error = &document["errors"][0];
        assert_eq!(error["kind"], "local.io", "{error}");
        assert_eq!(
            error["message"],
            format!(
                "downloading iris.csv took the 1000 B the disk holding the cache at {} could spare, and its server never said its size",
                sandbox.cache().display()
            ),
            "{args:?}"
        );
        assert!(!sandbox.work().join("iris").exists());
        // no later run could go on from bytes of no length or version, so none are kept
        let kept: u64 = partial_files(&sandbox.cache())
            .iter()
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "part")
            })
            .filter_map(|path| fs::metadata(path).ok())
            .map(|metadata| metadata.len())
            .sum();
        assert_eq!(kept, 0, "{args:?}");
    }
    Ok(())
}

/// a terminal's question names the cache folder as the error without a terminal does; a yes or
/// --yes downloads all the same, as on a disk that compresses what it stores.
#[cfg(target_os = "linux")]
#[test]
fn the_question_about_room_names_the_cache_folder() -> Result {
    let sandbox = Sandbox::new()?;
    let body = [b'x'; 2048];
    let server = Server::start(PATH, (0..3).map(|_| file(&body, "\"v1\"")).collect())?;
    let command = |args: &[&str]| {
        let mut command = sandbox.command(&[&["get", &server.url], args].concat());
        command.env("FETCHLOOM_TEST_FREE", "1000");
        command
    };
    let Some((exit, screen)) =
        crate::support::typed(&sandbox.work(), &command(&[]), "", "go on anyway?", "n\r")?
    else {
        return Ok(());
    };
    assert_eq!(exit, Some(1), "{screen}");
    let asked = format!(
        "downloading iris.csv needs at least 2.0 KiB on the disk holding the cache at {}, which has 1000 B free. go on anyway? [y/N]",
        sandbox.cache().display()
    );
    assert!(screen.contains(&asked), "{screen}");
    assert!(!sandbox.work().join("iris.csv").exists(), "{screen}");
    for (args, keys, name) in [
        (&["-o", "yes.csv"][..], "y\r", "yes.csv"),
        (&["-o", "told.csv", "--yes"][..], "", "told.csv"),
    ] {
        let after = if keys.is_empty() { "" } else { "go on anyway?" };
        let Some((exit, screen)) =
            crate::support::typed(&sandbox.work(), &command(args), "", after, keys)?
        else {
            return Ok(());
        };
        assert_eq!(exit, Some(0), "{args:?}: {screen}");
        assert_eq!(
            screen.contains("go on anyway?"),
            !keys.is_empty(),
            "{screen}"
        );
        assert_eq!(fs::read(sandbox.work().join(name))?, body, "{screen}");
    }
    Ok(())
}

/// FAT32 holds no file of 4 GiB, the size only the server states; exFAT does, so that run goes on
/// to ask about the size.
#[test]
fn a_download_fat32_cannot_hold_is_refused_before_any_byte_moves() -> Result {
    let sandbox = Sandbox::new()?;
    let stated = [("Content-Length", "4294967296")];
    let server = Server::start(
        PATH,
        vec![reply("200 OK", &stated, b""), reply("200 OK", &stated, b"")],
    )?;
    let mut kinds = Vec::new();
    for filesystem in ["fat32", "exfat"] {
        let output = sandbox
            .command(&["--json", "get", &server.url])
            .env("FETCHLOOM_TEST_FILESYSTEM", filesystem)
            .env("FETCHLOOM_ASK_ABOVE", "1G")
            .output()?;
        let document = json(&output)?;
        kinds.push(document["errors"][0]["kind"].clone());
        assert_eq!(document["work"]["bytes_down"], 0, "{filesystem}");
        if filesystem == "fat32" {
            assert_eq!(output.status.code(), Some(50));
            assert_eq!(
                document["errors"][0]["message"],
                format!(
                    "the cache at {} is on a FAT32 disk, which holds no file of 4 GiB or more, and iris.csv is 4.0 GiB",
                    sandbox.cache().display()
                )
            );
        }
    }
    assert_eq!(kinds, ["local.io", "unconfirmed"]);
    Ok(())
}

/// get marks its work finishing once its files are placed or it begins the `-o` file. a ctrl-c
/// while the disk writes a large copy then lets it end with exit 0 rather than as stopped.
#[cfg(unix)]
#[test]
fn a_ctrl_c_past_gets_mark_lets_it_finish() -> Result {
    for (args, placed) in [
        (vec!["get"], "iris/iris.csv"),
        (vec!["get", "-o", "data.csv"], "data.csv"),
    ] {
        let sandbox = Sandbox::new()?;
        let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
        let mut words = args.clone();
        words.insert(1, &server.url);
        let (running, release) =
            crate::support::held_at_its_mark(&sandbox, &mut sandbox.command(&words))?;
        let stderr = crate::support::finished_anyway(running, &release)?;
        assert_eq!(
            fs::read(sandbox.work().join(placed))?,
            IRIS,
            "{args:?}: {stderr}"
        );
    }
    Ok(())
}

/// a link of several that fails before the downloads is told at once, and the others go on.
#[test]
fn one_failing_link_of_several_is_told_and_the_rest_go_on() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    let zenodo = Server::start(
        "/",
        vec![reply("404 Not Found", &[("Content-Length", "0")], b"")],
    )?;
    let output = sandbox
        .command(&["get", &server.url, "zenodo:999999"])
        .env("FETCHLOOM_TEST_ZENODO_API", &zenodo.url)
        .output()?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(10), "{stderr}");
    assert!(
        stderr.contains(
            "     Failed zenodo:999999 · zenodo:999999 does not exist, or is not public\n"
        ),
        "{stderr}"
    );
    assert_eq!(fs::read(sandbox.work().join("iris/iris.csv"))?, IRIS);
    Ok(())
}

/// an ftp link is asked once over https: a host that serves the same tree there gets its https
/// link pinned and the output says so; one that does not is named, with no retry.
#[cfg(debug_assertions)]
#[test]
fn an_ftp_link_is_taken_over_https_when_its_host_serves_it() -> Result {
    let sandbox = Sandbox::new()?;
    let hosts = crate::support::Routes::start(vec![
        (
            "/ftp.example.org/geo/iris.csv".to_owned(),
            file(IRIS, "\"v1\""),
        ),
        (
            "/ftp-only.example.org/pub/iris.csv".to_owned(),
            reply("503 Service Unavailable", &[("Content-Length", "0")], b""),
        ),
    ])?;
    let run = |args: &[&str]| {
        sandbox
            .command(args)
            .env("FETCHLOOM_TEST_HOSTS", &hosts.url)
            .output()
    };
    let added = run(&["add", "ftp://ftp.example.org/geo/iris.csv"])?;
    let stderr = text(&added.stderr)?;
    assert_eq!(added.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains(
            "Using https://ftp.example.org/geo/iris.csv, since fetchloom does not speak ftp\n"
        ),
        "{stderr}"
    );
    let toml = fs::read_to_string(sandbox.work().join("data.toml"))?;
    assert!(
        toml.contains("ref = \"https://ftp.example.org/geo/iris.csv\""),
        "{toml}"
    );
    let lock = fs::read_to_string(sandbox.work().join("data.lock"))?;
    assert!(
        lock.contains("url = \"https://ftp.example.org/geo/iris.csv\""),
        "{lock}"
    );
    assert!(!lock.contains("ftp://"), "{lock}");
    let got = run(&[
        "get",
        "ftp://ftp.example.org/geo/iris.csv",
        "-o",
        "iris.csv",
    ])?;
    assert_eq!(got.status.code(), Some(0), "{}", text(&got.stderr)?);
    assert_eq!(fs::read(sandbox.work().join("iris.csv"))?, IRIS);
    for args in [
        &["add", "ftp://ftp-only.example.org/pub/iris.csv"][..],
        &[
            "get",
            "ftp://ftp-only.example.org/pub/iris.csv",
            "-o",
            "x.csv",
        ],
    ] {
        let before = hosts.targets().len();
        let refused = run(args)?;
        let stderr = text(&refused.stderr)?;
        assert_eq!(refused.status.code(), Some(10), "{stderr}");
        assert!(
            stderr.contains("error: ftp-only.example.org serves no https copy of ftp://ftp-only.example.org/pub/iris.csv, and fetchloom does not speak ftp\n"),
            "{stderr}"
        );
        assert!(!stderr.contains("again in"), "{stderr}");
        assert_eq!(hosts.targets().len(), before + 1, "{:?}", hosts.targets());
    }
    Ok(())
}

/// an sftp link is refused in plain words: fetchloom does not speak sftp, and the help names what
/// works, a copy made with sftp or rclone and added by its path, which runs here as it reads.
#[test]
fn an_sftp_link_says_fetchloom_does_not_speak_sftp() -> Result {
    let sandbox = Sandbox::new()?;
    let mut help = String::new();
    for (args, shown) in [
        (
            &["--json", "add", "sftp://lab.example.org/data/iris.csv"][..],
            "sftp://lab.example.org/data/iris.csv",
        ),
        (
            &[
                "--json",
                "get",
                "SFTP://me:secret@lab.example.org:2222/data/",
            ],
            "SFTP://***@lab.example.org:2222/data/",
        ),
    ] {
        let output = sandbox.run(args)?;
        assert_eq!(output.status.code(), Some(10), "{}", text(&output.stdout)?);
        let error = &json(&output)?["errors"][0];
        assert_eq!(error["kind"], "reference.invalid", "{error}");
        assert_eq!(
            error["message"],
            format!("fetchloom does not speak sftp, so it cannot fetch {shown}"),
            "{error}"
        );
        help = error["help"].as_str().unwrap_or_default().to_owned();
        assert_eq!(
            help,
            "copy the file or folder with sftp or rclone, then add the copy with `fetchloom add <path>`"
        );
    }
    // the copy beside the project, as sftp or rclone leave it; one inside it is pinned there
    let copied = sandbox.folder("copied")?;
    fs::write(copied.join("iris.csv"), IRIS)?;
    let line = help.split('`').nth(1).unwrap_or_default();
    let line = line.replace("<path>", "../copied");
    let words: Vec<&str> = line.split(' ').skip(1).collect();
    let added = sandbox.run(&words)?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    assert_eq!(
        fs::read(sandbox.work().join("data").join("copied").join("iris.csv"))?,
        IRIS
    );
    Ok(())
}

/// an sftp link written in data.toml gets help that puts the copy in place of its entry, by the
/// two commands it gives, after which a sync has nothing left to fetch.
#[test]
fn an_sftp_entry_is_told_to_make_way_for_its_copy() -> Result {
    let sandbox = Sandbox::new()?;
    fs::write(
        sandbox.work().join("data.toml"),
        "[datasets.iris]\nref = \"sftp://lab.example.org/data/iris.csv\"\n",
    )?;
    let refused = sandbox.run(&["--json", "sync"])?;
    assert_eq!(
        refused.status.code(),
        Some(10),
        "{}",
        text(&refused.stdout)?
    );
    let error = &json(&refused)?["errors"][0];
    assert_eq!(
        error["message"],
        "fetchloom does not speak sftp, so it cannot fetch sftp://lab.example.org/data/iris.csv"
    );
    let help = error["help"].as_str().unwrap_or_default();
    assert_eq!(
        help,
        "copy the file or folder with sftp or rclone, then put the copy in place of this entry: `fetchloom remove iris`, then `fetchloom add <path> --as iris`"
    );
    let copied = sandbox.folder("copied")?;
    fs::write(copied.join("iris.csv"), IRIS)?;
    for line in help.split('`').skip(1).step_by(2) {
        let line = line.replace("<path>", "../copied");
        let words: Vec<&str> = line.split(' ').skip(1).collect();
        let ran = sandbox.run(&words)?;
        assert_eq!(ran.status.code(), Some(0), "{line}: {}", text(&ran.stderr)?);
    }
    let synced = sandbox.run(&["sync"])?;
    assert_eq!(synced.status.code(), Some(0), "{}", text(&synced.stderr)?);
    assert_eq!(
        fs::read(sandbox.work().join("data").join("iris").join("iris.csv"))?,
        IRIS
    );
    Ok(())
}

/// a data.lock link of a scheme fetchloom never asks fails at once, with no retry, and offers no
/// `allowed_origins` value that would then be refused.
#[cfg(debug_assertions)]
#[test]
fn a_locked_link_of_another_scheme_fails_at_once() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    sandbox.allow(&server.url);
    let added = sandbox.run(&["add", &server.url, "--as", "iris"])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let lock_path = sandbox.work().join("data.lock");
    let lock = fs::read_to_string(&lock_path)?;
    let port = server
        .url
        .split(':')
        .nth(2)
        .and_then(|rest| rest.split('/').next())
        .unwrap_or_default()
        .to_owned();
    for scheme in [
        format!("ftp://127.0.0.1:{port}"),
        "ftp://data.example.org".to_owned(),
        "s3://data.example.org".to_owned(),
        "gs://data.example.org".to_owned(),
        "ws://data.example.org".to_owned(),
    ] {
        let changed = lock.replace(&format!("http://127.0.0.1:{port}"), &scheme);
        assert_ne!(changed, lock);
        fs::write(&lock_path, changed)?;
        for folder in [sandbox.cache(), sandbox.work().join("data")] {
            if folder.exists() {
                delete_folder(&folder)?;
            }
        }
        let synced = sandbox
            .command(&["sync"])
            .env("FETCHLOOM_RETRIES", "3")
            .output()?;
        let stderr = text(&synced.stderr)?;
        assert_eq!(synced.status.code(), Some(10), "{scheme}: {stderr}");
        assert!(
            stderr.contains(&format!(
                "error: fetchloom will not follow {scheme}{PATH}: fetchloom speaks http and https alone\n"
            )),
            "{scheme}: {stderr}"
        );
        assert!(!stderr.contains("again in"), "{scheme}: {stderr}");
        assert!(!stderr.contains("ALLOWED_ORIGINS"), "{scheme}: {stderr}");
        assert!(!stderr.contains("allowed_origins"), "{scheme}: {stderr}");
    }
    Ok(())
}

/// a server may name its file as a repository's metadata, which no project may hold: the file
/// keeps its bytes under that name with `_` in front, as a name windows reserves does, so `get`
/// and `add` land it rather than stop after the download.
#[test]
fn a_file_its_server_names_as_repository_metadata_gets_a_safe_name() -> Result {
    for (given, saved) in [
        (".git", "_.git"),
        (".HG", "_.HG"),
        (".fetchloom", "_.fetchloom"),
    ] {
        let sandbox = Sandbox::new()?;
        let named = format!("attachment; filename=\"{given}\"");
        let length = IRIS.len().to_string();
        let headers = [
            ("Content-Length", length.as_str()),
            ("Content-Disposition", named.as_str()),
        ];
        let answers = (0..4).map(|_| reply("200 OK", &headers, IRIS)).collect();
        let server = Server::start("/x/download", answers)?;
        sandbox.allow(&server.url);
        let output = sandbox.run(&["get", &server.url, "--dir", "got"])?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
        assert_eq!(fs::read(sandbox.work().join("got").join(saved))?, IRIS);
        let output = sandbox.run(&["add", &server.url, "--as", "meta"])?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
        assert_eq!(
            fs::read(sandbox.work().join("data/meta").join(saved))?,
            IRIS,
            "{given}"
        );
    }
    Ok(())
}

/// a server's address typed without its scheme, as people type a local server's, gets the link it
/// likely means: http for this machine's name or an address, https for a name, and the guess for
/// a running server fetches its file. a reference no guess reads gets help that names no command
/// but the one typed.
#[test]
fn an_address_without_its_scheme_gets_the_link_it_means() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start("/files/iris.csv", vec![file(IRIS, "\"v1\"")])?;
    let bare = server
        .url
        .strip_prefix("http://")
        .ok_or("a server's link starts with http://")?
        .to_owned();
    for (typed, meant) in [
        (bare.as_str(), format!("http://{bare}")),
        (
            "localhost:8000/data.csv",
            "http://localhost:8000/data.csv".to_owned(),
        ),
        (
            "127.0.0.1/files/iris.csv",
            "http://127.0.0.1/files/iris.csv".to_owned(),
        ),
        ("localhost/data.csv", "http://localhost/data.csv".to_owned()),
        (
            "example.org:8443/x.csv",
            "https://example.org:8443/x.csv".to_owned(),
        ),
        ("example.org/x.csv", "https://example.org/x.csv".to_owned()),
    ] {
        let output = sandbox.run(&["--json", "get", typed])?;
        assert_ne!(output.status.code(), Some(0), "{typed}");
        let scheme = meant.split("://").next().unwrap_or_default();
        assert_eq!(
            json(&output)?["errors"][0]["help"],
            format!("did you mean `fetchloom --json get {meant}`? a link starts with {scheme}://"),
            "{typed}"
        );
    }
    // brackets are quoted for the shell, as each one's quotes go
    let output = sandbox.run(&["--json", "get", "[::1]:8000/data.csv"])?;
    let help = json(&output)?["errors"][0]["help"].clone();
    assert!(
        help.as_str()
            .is_some_and(|help| help.contains("http://[::1]:8000/data.csv")
                && help.ends_with("a link starts with http://")),
        "{help}"
    );
    let output = sandbox.run(&["get", &format!("http://{bare}")])?;
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
    assert_eq!(
        fs::read(sandbox.work().join("iris").join("iris.csv"))?,
        IRIS
    );
    let output = sandbox.run(&["--json", "get", "lab:iris"])?;
    let help = json(&output)?["errors"][0]["help"].clone();
    assert!(
        help.as_str()
            .is_some_and(|help| !help.contains("fetchloom add")),
        "{help}"
    );
    Ok(())
}

/// windows can deadlock giving a file its name on a `ReFS` drive, and the thread in that call never
/// returns: once the watch gives up on it, the run ends with what is stuck and that a restart
/// frees it, as text and in `--json`, rather than waiting forever. here every name change hangs,
/// and the watch gives up at once.
#[cfg(debug_assertions)]
#[test]
fn a_name_change_that_never_returns_ends_the_run_with_what_to_do() -> Result {
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(IRIS, "\"v1\"")])?;
    let stalled = |args: &[&str]| -> Result<std::process::Output> {
        let sandbox = Sandbox::new()?;
        let output = sandbox
            .command(args)
            .env("FETCHLOOM_TEST_STALL", "0")
            .output()?;
        assert_eq!(output.status.code(), Some(50), "{}", text(&output.stderr)?);
        Ok(output)
    };
    let stderr = text(&stalled(&["get", &server.url])?.stderr)?;
    let again = format!(
        "restart windows, then run `fetchloom get {}` again",
        server.url
    );
    assert!(
        stderr.contains("its name after 0 s, so fetchloom stopped\n") && stderr.contains(&again),
        "{stderr}"
    );
    let document = json(&stalled(&["--json", "get", &server.url])?)?;
    assert_eq!(document["errors"][0]["kind"], "local.io");
    assert!(
        document["errors"][0]["message"]
            .as_str()
            .is_some_and(|message| message.starts_with("windows has not finished giving ")),
        "{document}"
    );
    Ok(())
}

/// a tar in one xz stream of several blocks decodes on the archive's share of the threads, as
/// `-vv` tells. it unpacks to the same files on the one thread a cap of one leaves it.
#[test]
fn a_get_unpacks_xz_blocks_on_its_share_of_the_threads() -> Result {
    let sandbox = Sandbox::new()?;
    let big: Vec<u8> = (0..300_000_u32).map(|at| (at * 7 % 251) as u8).collect();
    let tar = crate::support::tar_of(&[("big.bin", &big), ("notes.txt", b"notes\n")])?;
    let stream = liblzma::stream::MtStreamBuilder::new()
        .threads(2)
        .block_size(64 << 10)
        .preset(1)
        .encoder()?;
    let mut encoder = liblzma::write::XzEncoder::new_stream(Vec::new(), stream);
    std::io::Write::write_all(&mut encoder, &tar)?;
    let packed = encoder.finish()?;
    let server = Server::start(
        "/set.tar.xz",
        vec![file(&packed, "\"s1\""), file(&packed, "\"s1\"")],
    )?;
    let mut expected = vec![
        crate::support::sha256_hex(&big),
        crate::support::sha256_hex(b"notes\n"),
    ];
    expected.sort();
    for (cap, told) in [("3", Some("threads=3")), ("1", None)] {
        let got = sandbox
            .command(&["-vv", "--json", "get", &server.url, "--dir", cap])
            .env("FETCHLOOM_THREADS", cap)
            .env("FETCHLOOM_CACHE", sandbox.folder(&format!("cache {cap}"))?)
            .output()?;
        let document = json(&got)?;
        assert_eq!(got.status.code(), Some(0), "{document}");
        let mut hashes: Vec<String> = document["result"]["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| file["sha256"].as_str().map(str::to_owned))
            .collect();
        hashes.sort();
        assert_eq!(hashes, expected, "{document}");
        let stderr = text(&got.stderr)?;
        let threads = stderr
            .lines()
            .find_map(|line| line.split_once("the xz stream decodes on several threads"))
            .map(|(_, fields)| fields.trim());
        assert_eq!(threads, told, "{stderr}");
    }
    Ok(())
}

/// `get -o` never writes over a project's own data.toml or data.lock, or into its data.lock.d,
/// `--force` or not, from the project's folder or one below it, or through a folder not made yet
/// that `..` leaves: it refuses before any request, and makes no folder.
#[test]
fn get_never_writes_over_a_projects_own_files() -> Result {
    let sandbox = Sandbox::new()?;
    let server = crate::support::Routes::start(vec![
        ("/iris.csv".to_owned(), file(b"a,b\n1,2\n", "\"i1\"")),
        ("/hello.txt".to_owned(), file(b"hello\n", "\"h1\"")),
    ])?;
    sandbox.allow(&server.url);
    let added = sandbox.run(&["add", &format!("{}/iris.csv", server.url)])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let work = sandbox.work();
    let (manifest, lock) = (
        std::fs::read(work.join("data.toml"))?,
        std::fs::read(work.join("data.lock"))?,
    );
    let below = sandbox.folder("work/notes")?;
    let link = format!("{}/hello.txt", server.url);
    let asked = server.requests().len();
    for (folder, target) in [
        (&work, "data.lock"),
        (&work, "data.toml"),
        (&work, "data.lock.d/hello.txt"),
        (&below, "../data.lock"),
        (&work, "new/../data.lock"),
        (&work, "new/deeper/../../data.toml"),
        // a kelvin sign, which a disk folding unicode case takes for k
        (&work, "data.loc\u{212a}"),
        (&work, "data.loc\u{212a}.d/hello.txt"),
    ] {
        let output = sandbox
            .command_in(folder, &["--json", "get", &link, "-o", target, "--force"])
            .output()?;
        let document = json(&output)?;
        assert_eq!(output.status.code(), Some(2), "{target}: {document}");
        assert_eq!(
            document["errors"][0]["kind"], "usage",
            "{target}: {document}"
        );
    }
    assert_eq!(server.requests().len(), asked, "nothing was asked for");
    assert_eq!(std::fs::read(work.join("data.toml"))?, manifest);
    assert_eq!(std::fs::read(work.join("data.lock"))?, lock);
    assert!(!work.join("data.lock.d").exists());
    // a disk that takes the kelvin sign for k finds data.lock itself there, unchanged above
    let kelvin = work.join("data.loc\u{212a}");
    assert!(!kelvin.exists() || same_file::is_same_file(&kelvin, work.join("data.lock"))?);
    assert!(!work.join("data.loc\u{212a}.d").exists());
    assert!(!work.join("new").exists());
    Ok(())
}

/// windows answers a file by its 8.3 short name and drops a name's trailing dots and spaces, as
/// linux's FAT driver does too. `get -o` and `export -o` therefore refuse those spellings of a
/// project's pins and placed files too, wherever the disk takes them for those files.
#[test]
fn o_never_writes_a_projects_files_by_a_short_name_or_a_trailing_dot() -> Result {
    let sandbox = Sandbox::new()?;
    let server = crate::support::Routes::start(vec![
        (
            "/measurements-long-name.csv".to_owned(),
            file(b"a,b\n1,2\n", "\"m1\""),
        ),
        ("/hello.txt".to_owned(), file(b"hello\n", "\"h1\"")),
    ])?;
    sandbox.allow(&server.url);
    let source = format!("{}/measurements-long-name.csv", server.url);
    let added = sandbox.run(&["add", &source, "--as", "m"])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let work = sandbox.work();
    let guarded = [
        "data.lock",
        "data.toml",
        "data/m/measurements-long-name.csv",
    ];
    let kept = guarded.map(|path| std::fs::read(work.join(path)));
    let mut spellings = vec![
        "data.lock.".to_owned(),
        "data.lock ".to_owned(),
        "data.toml.".to_owned(),
        "data/m/measurements-long-name.csv.".to_owned(),
        "data/m./measurements-long-name.csv".to_owned(),
    ];
    for path in guarded {
        spellings.extend(short_name(&work, path)?);
    }
    spellings.retain(|spelled| {
        guarded.iter().any(|path| {
            same_file::is_same_file(work.join(spelled), work.join(path)).unwrap_or(false)
        })
    });
    if spellings.is_empty() {
        return crate::support::skipped(
            "short-names",
            "this disk keeps no other name for data.lock",
        );
    }
    let link = format!("{}/hello.txt", server.url);
    let asked = server.requests().len();
    for spelled in &spellings {
        for args in [
            vec!["--json", "get", &link, "-o", spelled, "--force"],
            vec!["--json", "export", "-o", spelled, "--force"],
        ] {
            let output = sandbox.command(&args).output()?;
            let document = json(&output)?;
            assert_eq!(output.status.code(), Some(2), "{args:?}: {document}");
            assert_eq!(
                document["errors"][0]["kind"], "usage",
                "{args:?}: {document}"
            );
        }
    }
    assert_eq!(server.requests().len(), asked, "nothing was asked for");
    for (path, before) in guarded.iter().zip(kept) {
        assert_eq!(std::fs::read(work.join(path))?, before?, "{path}");
    }
    Ok(())
}

/// `relative`, a file in `work`, with its last name as its 8.3 short name, as cmd's `%~snx` gives
/// it, or none where the volume keeps no short names.
#[cfg(windows)]
fn short_name(work: &std::path::Path, relative: &str) -> Result<Option<String>> {
    use std::os::windows::process::CommandExt as _;
    let path = work.join(relative);
    let output = std::process::Command::new("cmd")
        .raw_arg(format!(
            "/d /c for %I in (\"{}\") do @echo %~snxI",
            path.display()
        ))
        .output()?;
    let short = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let long = relative.rsplit('/').next().unwrap_or(relative);
    if short.is_empty() || short.eq_ignore_ascii_case(long) {
        return Ok(None);
    }
    Ok(Some(match relative.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/{short}"),
        None => short,
    }))
}

/// `relative`, a file in `work`, with its last name as the first 8.3 short name FAT gives a long
/// name, as DATA~1.LOC for data.lock, which the test keeps only where the disk takes it.
#[cfg(not(windows))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "windows asks cmd for the short name, which can fail"
)]
fn short_name(_work: &std::path::Path, relative: &str) -> Result<Option<String>> {
    let (folder, long) = match relative.rsplit_once('/') {
        Some((folder, long)) => (Some(folder), long),
        None => (None, relative),
    };
    let (stem, extension) = long.rsplit_once('.').unwrap_or((long, ""));
    let shorten = |part: &str, length: usize| -> String {
        part.chars()
            .filter(char::is_ascii_alphanumeric)
            .take(length)
            .collect::<String>()
            .to_ascii_uppercase()
    };
    let short = format!("{}~1.{}", shorten(stem, 6), shorten(extension, 3));
    Ok(Some(match folder {
        Some(folder) => format!("{folder}/{short}"),
        None => short,
    }))
}

/// a FAT drive drops a name's trailing dots and spaces, so `-o data.lock.` would write data.lock
/// itself. `-o` refuses those spellings of a project's own files on every disk, even before
/// data.lock exists.
#[test]
fn o_never_writes_a_projects_file_spelled_with_a_trailing_dot_or_space() -> Result {
    let sandbox = Sandbox::new()?;
    let server =
        crate::support::Routes::start(vec![("/hello.txt".to_owned(), file(b"hello\n", "\"h1\""))])?;
    sandbox.allow(&server.url);
    let work = sandbox.work();
    std::fs::write(work.join("data.toml"), b"")?;
    let link = format!("{}/hello.txt", server.url);
    for name in [
        "data.lock.",
        "data.lock ",
        "data.lock. .",
        "DATA.TOML.",
        "data.lock.d .",
    ] {
        let output = sandbox
            .command_in(&work, &["--json", "get", &link, "-o", name, "--force"])
            .output()?;
        let document = json(&output)?;
        assert_eq!(output.status.code(), Some(2), "{name:?}: {document}");
        assert_eq!(
            document["errors"][0]["kind"], "usage",
            "{name:?}: {document}"
        );
    }
    // windows reads `DATA.TOML.` as data.toml, so the folder's own listing is what tells
    let mut names: Vec<String> = std::fs::read_dir(&work)?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
        .collect::<Result<_>>()?;
    names.sort();
    assert_eq!(names, ["data.toml"]);
    assert_eq!(std::fs::read(work.join("data.toml"))?, b"");
    assert!(server.requests().is_empty(), "nothing was asked for");
    Ok(())
}

/// `get -o` and `export -o` never write into a `.git` or `.fetchloom` folder, nor over a file a
/// sync placed or the .gitignore it keeps in a dataset's folder, `--force` or not. they never offer
/// `--force` for them: git would break, or keep the dataset's files, and no command would notice.
#[test]
fn o_never_writes_into_git_fetchloom_or_what_sync_placed() -> Result {
    let sandbox = Sandbox::new()?;
    let server = crate::support::Routes::start(vec![
        ("/iris.csv".to_owned(), file(b"a,b\n1,2\n", "\"i1\"")),
        ("/hello.txt".to_owned(), file(b"hello\n", "\"h1\"")),
    ])?;
    sandbox.allow(&server.url);
    let added = sandbox.run(&["add", &format!("{}/iris.csv", server.url)])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let work = sandbox.work();
    std::fs::create_dir(work.join(".git"))?;
    std::fs::write(work.join(".git/config"), b"[core]\n")?;
    let kept = [".git/config", "data/iris/.gitignore", "data/iris/iris.csv"]
        .map(|path| std::fs::read(work.join(path)));
    let elsewhere = sandbox.folder("elsewhere")?;
    let below = sandbox.folder("work/notes")?;
    let link = format!("{}/hello.txt", server.url);
    let asked = server.requests().len();
    for (folder, args) in [
        (&work, ["get", &link, "-o", ".git/config"].as_slice()),
        (&work, &["get", &link, "-o", ".git/config", "--force"]),
        (&work, &["get", &link, "-o", ".GIT/hooks/pre-commit"]),
        (&work, &["get", &link, "-o", ".fetchloom/x", "--force"]),
        (
            &work,
            &["get", &link, "-o", "data/iris/.gitignore", "--force"],
        ),
        (
            &work,
            &["get", &link, "-o", "data/iris/iris.csv", "--force"],
        ),
        (&below, &["get", &link, "-o", "../data/iris/iris.csv"]),
        (&elsewhere, &["get", &link, "-o", ".git/config"]),
        (&work, &["export", "-o", ".git/config", "--force"]),
        (&work, &["export", "-o", "data/iris/.gitignore", "--force"]),
    ] {
        let output = sandbox
            .command_in(folder, &[&["--json"], args].concat())
            .output()?;
        let document = json(&output)?;
        assert_eq!(output.status.code(), Some(2), "{args:?}: {document}");
        let error = &document["errors"][0];
        assert_eq!(error["kind"], "usage", "{args:?}: {document}");
        assert!(
            !error.to_string().contains("--force"),
            "{args:?}: {document}"
        );
    }
    assert_eq!(server.requests().len(), asked, "nothing was asked for");
    for (path, before) in [".git/config", "data/iris/.gitignore", "data/iris/iris.csv"]
        .iter()
        .zip(kept)
    {
        assert_eq!(std::fs::read(work.join(path))?, before?, "{path}");
    }
    assert!(!work.join(".fetchloom/x").exists());
    assert!(!elsewhere.join(".git").exists());
    // it is -o that never writes there; fetchloom keeps its own files there
    for (target, said) in [
        (
            ".fetchloom/x",
            "which fetchloom keeps for itself, so -o never writes there",
        ),
        (
            "data/iris/iris.csv",
            "and -o never writes over a file sync placed",
        ),
        (
            "data/iris/.gitignore",
            "keeps the dataset's files in data/iris out of git",
        ),
    ] {
        let output = sandbox
            .command(&["--json", "get", &link, "-o", target, "--force"])
            .output()?;
        let document = json(&output)?;
        assert!(
            document["errors"][0]["message"]
                .as_str()
                .is_some_and(|message| message.contains(said)),
            "{target}: {document}"
        );
    }
    // a data.toml in the dataset's folder hides no record of the project that placed its files
    let guarded = ["data/iris/.gitignore", "data/iris/iris.csv"];
    let held = guarded.map(|path| std::fs::read(work.join(path)));
    std::fs::write(work.join("data/iris/data.toml"), "")?;
    for args in [
        ["get", &link, "-o", "data/iris/iris.csv", "--force"].as_slice(),
        &["export", "-o", "data/iris/.gitignore", "--force"],
    ] {
        let output = sandbox.command(&[&["--json"], args].concat()).output()?;
        let document = json(&output)?;
        assert_eq!(output.status.code(), Some(2), "{args:?}: {document}");
    }
    assert_eq!(server.requests().len(), asked, "nothing was asked for");
    for (path, before) in guarded.iter().zip(held) {
        assert_eq!(std::fs::read(work.join(path))?, before?, "{path}");
    }
    std::fs::remove_file(work.join("data/iris/data.toml"))?;
    let own = sandbox.run(&["get", &link, "-o", "data/iris/notes.txt"])?;
    assert_eq!(own.status.code(), Some(0), "{}", text(&own.stderr)?);
    Ok(())
}

/// a spelling that a disk ignoring case or how unicode is composed takes for a placed file is
/// refused as that file is, and the refusal names the file as the state records it.
#[test]
fn o_never_writes_over_a_placed_file_spelled_another_way() -> Result {
    let sandbox = Sandbox::new()?;
    let server = crate::support::Routes::start(vec![
        ("/hello.txt".to_owned(), file(b"hello\n", "\"h1\"")),
        ("/caf%C3%A9.csv".to_owned(), file(b"dish\nsoup\n", "\"c1\"")),
    ])?;
    sandbox.allow(&server.url);
    let work = sandbox.work();
    let link = format!("{}/hello.txt", server.url);
    let menu = format!("{}/caf%C3%A9.csv", server.url);
    let added = sandbox.run(&["add", &menu, "--as", "menu"])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    let placed = std::fs::read(work.join("data/menu/caf\u{e9}.csv"))?;
    let asked = server.requests().len();
    for spelled in [
        "data/menu/cafe\u{301}.csv",
        "data/menu/CAF\u{c9}.csv",
        "DATA/Menu/caf\u{e9}.csv",
    ] {
        let args = ["--json", "get", &link, "-o", spelled, "--force"];
        let output = sandbox.command(&args).output()?;
        let document = json(&output)?;
        assert_eq!(output.status.code(), Some(2), "{spelled}: {document}");
        assert!(
            document["errors"][0]["message"]
                .as_str()
                .is_some_and(|message| message.contains("data/menu/caf\u{e9}.csv")),
            "{spelled}: {document}"
        );
    }
    // a typed folder that leads to the recorded one, as a disk that ignores case finds `DATA` in
    // `data`, still names the file as recorded
    #[cfg(unix)]
    {
        // a disk that ignores case, as macos's, finds `Data` in `data` itself; elsewhere a link does
        let linked = !work.join("Data").exists();
        if linked {
            std::os::unix::fs::symlink("data", work.join("Data"))?;
        }
        let args = [
            "--json",
            "get",
            &link,
            "-o",
            "Data/menu/caf\u{e9}.csv",
            "--force",
        ];
        let output = sandbox.command(&args).output()?;
        let document = json(&output)?;
        assert_eq!(output.status.code(), Some(2), "{document}");
        assert!(
            document["errors"][0]["message"]
                .as_str()
                .is_some_and(|message| message.contains(
                    "Data/menu/caf\u{e9}.csv, which some disks take for data/menu/caf\u{e9}.csv"
                )),
            "{document}"
        );
        if linked {
            std::fs::remove_file(work.join("Data"))?;
        }
    }
    assert_eq!(server.requests().len(), asked, "nothing was asked for");
    assert_eq!(std::fs::read(work.join("data/menu/caf\u{e9}.csv"))?, placed);
    Ok(())
}
