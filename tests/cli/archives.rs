//! archives: unpacked into projects and folders, checked against data.lock, kept out of the cache
//! once their files are in, and refused whole when unsafe.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Output;

use sevenz_rust2::{ArchiveEntry, ArchiveWriter, SourceReader};

use crate::support::{
    Part, Result, Sandbox, Server, delete, edit, file, json, ok, reply, text, zip_of,
};

const PATH: &str = "/files/dataset.zip";
/// the tree python computed over the files in tests/fixtures/archives/python.zip.
const TREE: &str = "8c79dd9ba52babe269e8d1d2183c1c2201f677df8175749fe496f4d37bd0f2c1";
const ZIP_SHA256: &str = "0f9bec8699653333da43d8c5ff9092ad403447f8ec072040b22b8902fb34a8de";
const LONG: &str = "long/a-file-name-longer-than-one-hundred-bytes-so-old-tar-headers-cannot-hold-it-and-pax-or-gnu-records-must.txt";

/// every file python.zip holds, by its path under the zip's one top folder.
const FILES: [(&str, &[u8]); 5] = [
    ("README.md", b"# sample dataset\n"),
    ("data/caf\u{e9}.csv", b"a,b\n"),
    ("data/empty.txt", b""),
    ("data/train.csv", b"x,y\n1,2\n3,4\n"),
    (LONG, b"long path\n"),
];

fn fixture(name: &str) -> Result<Vec<u8>> {
    let path = crate::support::workspace()
        .join("tests/fixtures/archives")
        .join(name);
    Ok(fs::read(path)?)
}

/// checks the folder holds exactly the archive's files, besides the .gitignore that keeps a
/// project's dataset folder out of git.
fn holds_the_archive(folder: &Path) -> Result {
    for (path, bytes) in FILES {
        assert_eq!(fs::read(folder.join(path))?, bytes, "{path}");
    }
    let mut found = 0;
    let mut folders = vec![folder.to_path_buf()];
    while let Some(next) = folders.pop() {
        for entry in fs::read_dir(next)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                folders.push(entry.path());
            } else if entry.path() != folder.join(".gitignore") {
                found += 1;
            }
        }
    }
    assert_eq!(found, FILES.len(), "no other file in {}", folder.display());
    Ok(())
}

fn zip_object(cache: &Path) -> PathBuf {
    cache
        .join("objects")
        .join(&ZIP_SHA256[..2])
        .join(&ZIP_SHA256[2..])
}

/// every file below `folder`, by its path from there.
fn files_in(folder: &Path) -> Result<Vec<String>> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(next) = folders.pop() {
        for entry in fs::read_dir(next)? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let below = path.strip_prefix(folder)?.to_string_lossy();
                found.push(below.replace('\\', "/"));
            }
        }
    }
    found.sort();
    Ok(found)
}

/// runs fetchloom in `sandbox` with `routes` standing in for every host, as only debug builds
/// allow.
#[cfg(debug_assertions)]
fn run(sandbox: &Sandbox, routes: &crate::support::Routes, args: &[&str]) -> Result<Output> {
    Ok(sandbox
        .command(args)
        .env("FETCHLOOM_TEST_HOSTS", &routes.url)
        .output()?)
}

/// a dataset that is one zip lands unpacked, data.lock pins the tree it unpacks to, and the zip
/// itself is not kept in the cache once its files are in.
#[test]
fn a_dataset_that_is_one_zip_lands_unpacked_and_leaves_the_cache() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(&fixture("python.zip")?, "\"z1\"")])?;
    ok(&sandbox.run(&["add", &server.url])?)?;
    holds_the_archive(&sandbox.work().join("data").join("dataset"))?;
    let lock = fs::read_to_string(sandbox.work().join("data.lock"))?;
    assert!(
        lock.contains(&format!("unpacks_to = \"sha256:{TREE}\"")),
        "{lock}"
    );
    assert!(
        !zip_object(&sandbox.cache()).exists(),
        "the zip's own bytes leave the cache once its files are in"
    );
    let again = sandbox.run(&["sync"])?;
    ok(&again)?;
    assert_eq!(
        text(&again.stderr)?,
        "         Ok all pinned files are in place by size and time, nothing to do\n"
    );
    assert_eq!(server.requests().len(), 1);
    let status = sandbox.run(&["status"])?;
    assert_eq!(
        text(&status.stderr)?,
        "         Ok everything matches data.lock by size and time\n"
    );
    Ok(())
}

/// a clone with a cold cache unpacks the zip into the files data.lock pins.
#[test]
fn a_fresh_clone_unpacks_what_the_lock_pins() -> Result {
    let sandbox = Sandbox::new()?;
    let zip = fixture("python.zip")?;
    let server = Server::start(PATH, vec![file(&zip, "\"z1\""), file(&zip, "\"z1\"")])?;
    sandbox.allow(&server.url);
    ok(&sandbox.run(&["add", &server.url])?)?;
    let clone = sandbox.folder("clone")?;
    for name in ["data.toml", "data.lock"] {
        fs::copy(sandbox.work().join(name), clone.join(name))?;
    }
    let cold = sandbox.folder("cold")?;
    let synced = sandbox
        .command_in(&clone, &["sync"])
        .env("FETCHLOOM_CACHE", &cold)
        .output()?;
    ok(&synced)?;
    holds_the_archive(&clone.join("data").join("dataset"))?;
    assert!(!zip_object(&cold).exists());
    assert_eq!(server.requests().len(), 2);
    Ok(())
}

/// a disk without room for an archive and its files asks first, and says the room it names counts
/// the files as no larger than the archive, since nothing tells more before it unpacks.
#[test]
fn an_archive_the_cache_disk_cannot_hold_says_its_files_may_need_more() -> Result {
    let sandbox = Sandbox::new()?;
    // a disk that copies asks first about room for the copy in the data folder
    let links = sandbox.links()?;
    if !links.hardlink && !links.reflink {
        return crate::support::skipped("links", "this disk places copies already");
    }
    let body = zip_of(&[("a.csv", b"a,b\n1,2\n")])?;
    let server = Server::start(PATH, vec![file(&body, "\"v1\"")])?;
    let output = sandbox
        .command(&["--json", "add", &server.url])
        .env("FETCHLOOM_TEST_FREE", "10")
        .output()?;
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr)?);
    let document = json(&output)?;
    let error = &document["errors"][0];
    assert_eq!(error["kind"], "unconfirmed");
    assert!(
        error["message"]
            .as_str()
            .is_some_and(|message| message
                .starts_with("downloading and unpacking dataset.zip needs at least ")),
        "{error}"
    );
    assert_eq!(
        error["details"][0],
        "that counts each archive's files as taking no more room than the archive itself; they often take more, and how much more shows only as it unpacks",
        "{error}"
    );
    Ok(())
}

/// `extract = false` in data.toml keeps the zip as it is on the next sync.
#[test]
fn extract_false_keeps_the_zip_as_it_is() -> Result {
    let sandbox = Sandbox::new()?;
    let zip = fixture("python.zip")?;
    let server = Server::start(PATH, vec![file(&zip, "\"z1\""), file(&zip, "\"z1\"")])?;
    sandbox.allow(&server.url);
    ok(&sandbox.run(&["add", &server.url])?)?;
    let manifest = sandbox.work().join("data.toml");
    let text_before = fs::read_to_string(&manifest)?;
    fs::write(&manifest, format!("{text_before}extract = false\n"))?;
    ok(&sandbox.run(&["sync"])?)?;
    let folder = sandbox.work().join("data").join("dataset");
    assert_eq!(fs::read(folder.join("dataset.zip"))?, zip);
    assert!(!folder.join("README.md").exists(), "unpacked files go");
    let lock = fs::read_to_string(sandbox.work().join("data.lock"))?;
    assert!(!lock.contains("unpacks_to"), "{lock}");
    Ok(())
}

/// a zip macos finder made carries `__MACOSX` twins and `.DS_Store`, which are no data: they
/// are left out, told once, and the one real top folder goes, as for the zip made elsewhere.
#[test]
fn a_zip_finder_made_lands_as_one_made_elsewhere() -> Result {
    let bytes = zip_of(&[
        ("recordings/a.wav", &b"RIFF"[..]),
        ("recordings/.DS_Store", b"finder"),
        ("__MACOSX/recordings/._a.wav", b"appledouble"),
    ])?;
    let sandbox = Sandbox::new()?;
    let server = Server::start("/files/finder.zip", vec![file(&bytes, "\"f1\"")])?;
    let added = sandbox.run(&["add", &server.url])?;
    ok(&added)?;
    let stderr = text(&added.stderr)?;
    assert!(
        stderr.contains(
            "    Skipped recordings/.DS_Store and 1 more the system makes in finder/finder.zip\n"
        ),
        "{stderr}"
    );
    let folder = sandbox.work().join("data").join("finder");
    assert_eq!(fs::read(folder.join("a.wav"))?, b"RIFF");
    assert_eq!(files_in(&folder)?, [".gitignore", "a.wav"]);
    Ok(())
}

/// `--select` chooses among the files a link lists, so a pattern for files inside the zip matches
/// nothing, and the help must serve get as well as add.
#[test]
fn a_select_meant_for_inside_an_archive_points_at_its_members_table() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(&fixture("python.zip")?, "\"z1\"")])?;
    let help = "  help: --select chooses among the files the link lists, and dataset.zip is one of them, unpacked whole. to keep only some files inside it, leave --select out and keep what you need from the folder it unpacks to, which --dir names for get. in a project, a members table keeps them instead, as select = [\"**/*.csv\"] under [datasets.<name>.members.\"dataset.zip\"] in data.toml, or `fetchloom exclude <path>` leaves files out\n";
    for args in [
        &["add", &server.url, "--select", "**/*.csv"][..],
        &[
            "get",
            &server.url,
            "--dir",
            "python",
            "--select",
            "**/*.csv",
        ],
    ] {
        let refused = sandbox.run(args)?;
        let stderr = text(&refused.stderr)?;
        assert_eq!(refused.status.code(), Some(2), "{args:?}: {stderr}");
        assert!(stderr.contains(help), "{args:?}: {stderr}");
    }
    assert!(!sandbox.work().join("python").exists());
    Ok(())
}

/// the add is undone, so the help names its options, not a table of a dataset data.toml lacks.
#[test]
fn a_clash_beside_a_zip_names_the_options_of_the_add() -> Result {
    let sandbox = Sandbox::new()?;
    let folder = sandbox.folder("clash")?;
    fs::write(folder.join("notes.txt"), b"mine")?;
    fs::write(
        folder.join("bundle.zip"),
        zip_of(&[("notes.txt", b"theirs")])?,
    )?;
    let refused = sandbox.run(&["add", "../clash"])?;
    let stderr = text(&refused.stderr)?;
    assert_eq!(refused.status.code(), Some(50), "{stderr}");
    assert!(
        stderr.contains(
            "error: two files would land on data/clash/notes.txt\n  help: leave out the notes.txt beside bundle.zip with --exclude \"notes.txt\", or keep bundle.zip packed with --no-extract\n"
        ),
        "{stderr}"
    );
    assert!(
        !sandbox.work().join("data.toml").exists(),
        "the add is undone"
    );
    ok(&sandbox.run(&["add", "../clash", "--exclude", "notes.txt"])?)?;
    assert_eq!(
        fs::read(sandbox.work().join("data/clash/notes.txt"))?,
        b"theirs"
    );
    Ok(())
}

/// a zip with a member that climbs out of its folder is refused whole, with exit code 10 and the
/// setting that keeps it packed, and the add leaves no trace.
#[test]
fn an_unsafe_archive_is_refused_whole() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(&fixture("python-escape.zip")?, "\"e1\"")])?;
    let output = sandbox.run(&["add", &server.url])?;
    assert_eq!(output.status.code(), Some(10));
    let stderr = text(&output.stderr)?;
    assert!(stderr.contains("climbs out of its folder"), "{stderr}");
    assert!(stderr.contains("extract = false"), "{stderr}");
    assert!(
        !sandbox.work().join("data.toml").exists(),
        "add leaves no trace"
    );
    assert!(!sandbox.work().join("data").join("dataset").exists());
    Ok(())
}

/// windows flushes the members of several archives in one sync to disk one at a time, as `-vv`
/// tells, and every member lands with its bytes.
#[cfg(windows)]
#[test]
fn several_archives_unpack_flushing_one_at_a_time() -> Result {
    several_archives_land("unpacked files flush to disk one at a time")
}

/// windows places a sync's files holding each folder once for the batch's files there, as `-vv`
/// tells, and every member lands with its bytes.
#[cfg(windows)]
#[test]
fn several_archives_place_holding_each_folder_once() -> Result {
    several_archives_land("the batch holds each folder once for its files")
}

/// syncs three zips of 30 members each, in folders of their own: `-vv` says `told`, and every
/// member lands with its bytes.
#[cfg(windows)]
fn several_archives_land(told: &str) -> Result {
    let sandbox = Sandbox::new()?;
    let member = |archive: &str, index: usize| {
        let name = format!("part{}/{archive}{index:02}.csv", index % 3);
        (name, format!("{archive},{index}\n").into_bytes())
    };
    let mut routes = Vec::new();
    for archive in ["a", "b", "c"] {
        let members: Vec<_> = (0..30).map(|index| member(archive, index)).collect();
        let entries: Vec<(&str, &[u8])> = members
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect();
        routes.push((
            format!("/files/{archive}.zip"),
            file(&zip_of(&entries)?, "\"z\""),
        ));
    }
    let server = crate::support::Routes::start(routes)?;
    sandbox.allow(&server.url);
    let toml = ["a", "b", "c"]
        .map(|archive| {
            format!(
                "[datasets.{archive}]\nref = \"{}/files/{archive}.zip\"\n",
                server.url
            )
        })
        .concat();
    let project = sandbox.folder("project")?;
    fs::write(project.join("data.toml"), &toml)?;
    let synced = sandbox
        .command_in(&project, &["-vv", "--yes", "sync"])
        .env("FETCHLOOM_CACHE", sandbox.folder("cache")?)
        .output()?;
    ok(&synced)?;
    let stderr = text(&synced.stderr)?;
    assert!(stderr.contains(told), "{stderr}");
    for archive in ["a", "b", "c"] {
        for (name, bytes) in (0..30).map(|index| member(archive, index)) {
            let placed = project.join("data").join(archive).join(name);
            assert_eq!(fs::read(&placed)?, bytes, "{}", placed.display());
        }
    }
    Ok(())
}

/// a get unpacks a zip into its folder, and a second get asks whether it changed and moves
/// nothing.
#[test]
fn get_unpacks_a_zip_into_its_folder_and_a_second_run_moves_nothing() -> Result {
    let sandbox = Sandbox::new()?;
    let unchanged = reply("304 Not Modified", &[("ETag", "\"z1\"")], b"");
    let server = Server::start(
        PATH,
        vec![file(&fixture("python.zip")?, "\"z1\""), unchanged],
    )?;
    let first = sandbox.run(&["get", &server.url])?;
    ok(&first)?;
    let folder = sandbox.work().join("dataset");
    assert_eq!(text(&first.stdout)?, format!("{}\n", folder.display()));
    let told = text(&first.stderr)?;
    for line in [
        "README.md  17 B",
        "data/      3 files · 16 B",
        "long/      1 file · 10 B",
    ] {
        assert!(told.contains(line), "the top level is listed: {told}");
    }
    holds_the_archive(&folder)?;
    assert!(!zip_object(&sandbox.cache()).exists());
    let second = sandbox.run(&["--json", "get", &server.url])?;
    ok(&second)?;
    let document = json(&second)?;
    assert_eq!(document["work"]["bytes_down"], 0);
    assert_eq!(
        document["result"]["files"].as_array().map(Vec::len),
        Some(FILES.len())
    );
    let asked = &server.requests()[1];
    assert!(asked.contains("if-none-match: \"z1\""), "{asked}");
    holds_the_archive(&folder)?;
    Ok(())
}

/// the cache counts an archive by the files it unpacked to, and the zip alongside them.
#[test]
fn the_cache_counts_an_archive_by_the_files_it_unpacked_to() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(&fixture("python.zip")?, "\"z1\"")])?;
    let added = json(&sandbox.run(&["--json", "add", &server.url])?)?;
    assert_eq!(
        added["work"]["objects_written"],
        FILES.len() + 1,
        "the zip and each file it holds"
    );
    let info = json(&sandbox.run(&["--json", "cache"])?)?;
    let bytes: usize = FILES.iter().map(|(_, bytes)| bytes.len()).sum();
    assert_eq!(info["result"]["needed"], bytes);
    assert_eq!(info["result"]["bytes"], bytes);
    Ok(())
}

/// a get of a tar.gz unpacks it into a folder named without the tar ending.
#[test]
fn get_unpacks_a_tar_gz_into_a_folder_named_without_tar() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(
        "/files/dataset.tar.gz",
        vec![file(&fixture("python.tar.gz")?, "\"t1\"")],
    )?;
    ok(&sandbox.run(&["get", &server.url])?)?;
    holds_the_archive(&sandbox.work().join("dataset"))
}

#[test]
fn an_archive_only_the_server_names_moves_nothing_the_second_time() -> Result {
    let sandbox = Sandbox::new()?;
    let zip = fixture("python.zip")?;
    let length = zip.len().to_string();
    let named = reply(
        "200 OK",
        &[
            ("Content-Length", &length),
            ("ETag", "\"z1\""),
            (
                "Content-Disposition",
                "attachment; filename=\"dataset.zip\"",
            ),
        ],
        &zip,
    );
    let unchanged = reply("304 Not Modified", &[("ETag", "\"z1\"")], b"");
    let server = Server::start("/download/5", vec![named, unchanged])?;
    ok(&sandbox.run(&["get", &server.url])?)?;
    let folder = sandbox.work().join("dataset");
    holds_the_archive(&folder)?;
    let second = sandbox.run(&["--json", "get", &server.url])?;
    ok(&second)?;
    assert_eq!(json(&second)?["work"]["bytes_down"], 0);
    let asked = &server.requests()[1];
    assert!(asked.contains("if-none-match: \"z1\""), "{asked}");
    holds_the_archive(&folder)
}

#[test]
fn a_select_on_the_links_own_name_holds_when_the_server_names_the_file() -> Result {
    let sandbox = Sandbox::new()?;
    let named = reply(
        "200 OK",
        &[
            ("Content-Length", "4"),
            ("ETag", "\"n1\""),
            ("Content-Disposition", "attachment; filename=\"iris.csv\""),
        ],
        b"a,b\n",
    );
    let server = Server::start("/download.csv", vec![named])?;
    let output = sandbox.run(&["add", &server.url, "--select", "download.csv"])?;
    ok(&output)?;
    let lock = fs::read_to_string(sandbox.work().join("data.lock"))?;
    assert!(lock.contains("path = \"iris.csv\""), "{lock}");
    Ok(())
}

/// `get --no-extract` keeps the zip packed in its folder, as the only file there.
#[test]
fn get_with_no_extract_keeps_the_zip_packed() -> Result {
    let sandbox = Sandbox::new()?;
    let zip = fixture("python.zip")?;
    let server = Server::start(PATH, vec![file(&zip, "\"z1\"")])?;
    ok(&sandbox.run(&["get", "--no-extract", &server.url])?)?;
    let folder = sandbox.work().join("dataset");
    assert_eq!(fs::read(folder.join("dataset.zip"))?, zip);
    assert_eq!(fs::read_dir(&folder)?.count(), 1, "only the zip");
    Ok(())
}

/// `add --no-extract` writes `extract = false` to data.toml and places the zip packed.
#[test]
fn add_with_no_extract_writes_extract_false() -> Result {
    let sandbox = Sandbox::new()?;
    let zip = fixture("python.zip")?;
    let server = Server::start(PATH, vec![file(&zip, "\"z1\"")])?;
    ok(&sandbox.run(&["add", "--no-extract", &server.url])?)?;
    let manifest = fs::read_to_string(sandbox.work().join("data.toml"))?;
    assert!(manifest.contains("extract = false"), "{manifest}");
    let folder = sandbox.work().join("data").join("dataset");
    assert_eq!(fs::read(folder.join("dataset.zip"))?, zip);
    Ok(())
}

/// the files python.zip holds, under the same top folder, in one solid 7z block.
fn seven_zip() -> Result<Vec<u8>> {
    let mut entries = Vec::new();
    let mut readers = Vec::new();
    for (path, bytes) in FILES {
        let mut entry = ArchiveEntry::new_file(&format!("dataset/{path}"));
        entry.has_stream = !bytes.is_empty();
        entries.push(entry);
        readers.push(SourceReader::from(bytes));
    }
    let mut writer = ArchiveWriter::new(Cursor::new(Vec::new()))?;
    writer.push_archive_entries(entries, readers)?;
    Ok(writer.finish()?.into_inner())
}

#[test]
fn a_7z_unpacks_and_no_extract_keeps_it_packed() -> Result {
    let seven = seven_zip()?;
    let server = Server::start(
        "/files/dataset.7z",
        vec![file(&seven, "\"s1\""), file(&seven, "\"s1\"")],
    )?;
    let unpacked = Sandbox::new()?;
    ok(&unpacked.run(&["add", &server.url])?)?;
    holds_the_archive(&unpacked.work().join("data").join("dataset"))?;
    let lock = fs::read_to_string(unpacked.work().join("data.lock"))?;
    assert!(
        lock.contains(&format!("unpacks_to = \"sha256:{TREE}\"")),
        "{lock}"
    );
    let packed = Sandbox::new()?;
    ok(&packed.run(&["add", "--no-extract", &server.url])?)?;
    let folder = packed.work().join("data").join("dataset");
    assert_eq!(fs::read(folder.join("dataset.7z"))?, seven);
    assert_eq!(
        files_in(&folder)?,
        [".gitignore", "dataset.7z"],
        "only the 7z"
    );
    Ok(())
}

#[test]
fn removing_a_dataset_keeps_files_of_an_archive_the_cache_never_saw() -> Result {
    let sandbox = Sandbox::new()?;
    let zip = Server::start(PATH, vec![file(&fixture("python.zip")?, "\"z1\"")])?;
    let notes = Server::start("/files/notes.csv", vec![file(b"a,b\n", "\"n1\"")])?;
    ok(&sandbox.run(&["add", &zip.url])?)?;
    ok(&sandbox.run(&["add", &notes.url])?)?;
    let removed = sandbox
        .command(&["remove", "notes"])
        .env("FETCHLOOM_CACHE", sandbox.folder("cold")?)
        .output()?;
    ok(&removed)?;
    assert!(!sandbox.work().join("data").join("notes").exists());
    holds_the_archive(&sandbox.work().join("data").join("dataset"))
}

#[test]
fn an_archive_another_project_places_as_a_file_stays_in_the_cache() -> Result {
    let sandbox = Sandbox::new()?;
    // python-nested.zip holds python.zip, byte for byte, under nested/
    let nested = Server::start(
        "/files/nested.zip",
        vec![file(&fixture("python-nested.zip")?, "\"n1\"")],
    )?;
    ok(&sandbox.run(&["add", &nested.url])?)?;
    let other = sandbox.folder("other")?;
    let zip = Server::start(PATH, vec![file(&fixture("python.zip")?, "\"z1\"")])?;
    ok(&sandbox.command_in(&other, &["add", &zip.url]).output()?)?;
    holds_the_archive(&other.join("data").join("dataset"))?;
    assert!(zip_object(&sandbox.cache()).exists());
    let clone = sandbox.folder("clone")?;
    for name in ["data.toml", "data.lock"] {
        fs::copy(sandbox.work().join(name), clone.join(name))?;
    }
    ok(&sandbox
        .command_in(&clone, &["sync", "--offline"])
        .output()?)?;
    assert_eq!(
        fs::read(clone.join("data").join("nested").join("python.zip"))?,
        fixture("python.zip")?
    );
    Ok(())
}

/// an unpacked zip still leaves the cache when a registered project's data.toml is gone, as when
/// its folder was deleted.
#[test]
fn an_unpack_drops_the_archive_though_a_registered_project_is_gone() -> Result {
    let sandbox = Sandbox::new()?;
    let notes = Server::start("/files/notes.csv", vec![file(b"a,b\n", "\"n1\"")])?;
    let gone = sandbox.folder("gone")?;
    ok(&sandbox.command_in(&gone, &["add", &notes.url]).output()?)?;
    fs::remove_file(gone.join("data.toml"))?;
    let zip = Server::start(PATH, vec![file(&fixture("python.zip")?, "\"z1\"")])?;
    ok(&sandbox.run(&["add", &zip.url])?)?;
    holds_the_archive(&sandbox.work().join("data").join("dataset"))?;
    assert!(
        !zip_object(&sandbox.cache()).exists(),
        "the zip's own bytes leave the cache once its files are in"
    );
    Ok(())
}

#[test]
fn get_drops_an_archive_it_unpacked_on_an_earlier_run() -> Result {
    let sandbox = Sandbox::new()?;
    let unchanged = reply("304 Not Modified", &[("ETag", "\"z1\"")], b"");
    let server = Server::start(
        PATH,
        vec![file(&fixture("python.zip")?, "\"z1\""), unchanged],
    )?;
    let taken = sandbox.work().join("dataset");
    fs::create_dir(&taken)?;
    fs::write(taken.join("notes.txt"), "mine")?;
    let refused = sandbox.run(&["get", &server.url])?;
    assert_eq!(
        refused.status.code(),
        Some(50),
        "{}",
        text(&refused.stderr)?
    );
    assert!(
        zip_object(&sandbox.cache()).exists(),
        "refused before placing"
    );
    ok(&sandbox.run(&["get", &server.url, "--dir", "fresh"])?)?;
    holds_the_archive(&sandbox.work().join("fresh"))?;
    assert!(
        !zip_object(&sandbox.cache()).exists(),
        "its files are in, so its own bytes go"
    );
    Ok(())
}

#[test]
fn a_file_the_server_never_named_an_archive_needs_its_own_bytes() -> Result {
    let sandbox = Sandbox::new()?;
    let zip = fixture("python.zip")?;
    let named = Server::start(PATH, vec![file(&zip, "\"z1\"")])?;
    ok(&sandbox.run(&["get", &named.url])?)?;
    let bare = Server::start("/download/12345", vec![file(&zip, "\"z1\"")])?;
    ok(&sandbox.run(&["get", &bare.url])?)?;
    assert_eq!(fs::read(sandbox.work().join("12345").join("12345"))?, zip);
    // as cache gc would, once the object is a day old
    delete(&zip_object(&sandbox.cache()))?;
    let offline = sandbox.run(&["--offline", "get", &bare.url, "--dir", "fresh"])?;
    let stderr = text(&offline.stderr)?;
    assert_eq!(offline.status.code(), Some(20), "{stderr}");
    assert!(stderr.contains("is not in the cache"), "{stderr}");
    Ok(())
}

/// an archive that holds nothing still leaves its folder, which a get prints.
#[test]
fn an_archive_that_holds_nothing_still_leaves_its_folder() -> Result {
    let sandbox = Sandbox::new()?;
    // the end of a zip's central directory, and nothing before it
    let mut empty = b"PK\x05\x06".to_vec();
    empty.extend([0; 18]);
    let server = Server::start("/files/empty.zip", vec![file(&empty, "\"e1\"")])?;
    let output = sandbox.run(&["get", &server.url])?;
    ok(&output)?;
    let folder = text(&output.stdout)?;
    assert!(Path::new(folder.trim()).is_dir(), "{folder}");
    Ok(())
}

fn directory_only_archive() -> Result<Vec<u8>> {
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    archive.add_directory("empty/", zip::write::SimpleFileOptions::default())?;
    Ok(archive.finish()?.into_inner())
}

/// an archive of folders only is added with a note that it holds no regular files, and no path
/// is offered for it.
#[test]
fn add_of_an_empty_archive_does_not_offer_a_path() -> Result {
    let sandbox = Sandbox::new()?;
    let zip = directory_only_archive()?;
    let server = Server::start("/empty.zip", vec![file(&zip, "\"empty\"")])?;
    let output = sandbox.run(&["add", &server.url, "--as", "empty"])?;
    ok(&output)?;
    let stderr = text(&output.stderr)?;
    assert!(
        stderr.contains("Added empty, its archives contain no regular files"),
        "{stderr}"
    );
    assert!(!stderr.contains("fetchloom path"), "{stderr}");
    assert!(!sandbox.work().join("data/empty").exists());
    let again = sandbox.run(&["add", &server.url])?;
    ok(&again)?;
    let stderr = text(&again.stderr)?;
    assert!(
        stderr.contains("empty is already in data.toml, its archives contain no regular files"),
        "{stderr}"
    );
    assert!(!stderr.contains("its files are in"), "{stderr}");
    Ok(())
}

/// `path` of an empty archive, or of a file in it, says why there is no folder to print.
#[test]
fn path_of_an_empty_archive_explains_why_it_has_no_folder() -> Result {
    let sandbox = Sandbox::new()?;
    let zip = directory_only_archive()?;
    let server = Server::start(
        "/empty.zip",
        vec![file(&zip, "\"empty\""), file(&zip, "\"empty\"")],
    )?;
    sandbox.allow(&server.url);
    ok(&sandbox.run(&["add", &server.url, "--as", "empty"])?)?;
    for target in ["empty", "empty/missing"] {
        let output = sandbox.run(&["path", target])?;
        assert_eq!(output.status.code(), Some(2), "{}", text(&output.stdout)?);
        assert!(output.stdout.is_empty(), "{}", text(&output.stdout)?);
        let stderr = text(&output.stderr)?;
        assert!(
            stderr.contains("empty has no regular files after extraction"),
            "{stderr}"
        );
        assert!(stderr.contains("extract = false"), "{stderr}");
    }
    fs::remove_dir_all(sandbox.cache().join("unpacked"))?;
    let output = sandbox.run(&["path", "empty", "--json"])?;
    assert_eq!(output.status.code(), Some(2));
    let document = json(&output)?;
    assert_eq!(document["errors"][0]["kind"], "usage");
    assert_eq!(
        document["errors"][0]["message"],
        "empty has no regular files after extraction"
    );
    assert!(document["result"].is_null());
    assert!(!sandbox.work().join("data/empty").exists());
    assert_eq!(
        server.requests().len(),
        2,
        "path retried after rebuilding the missing archive record"
    );
    Ok(())
}

/// the SHA-256 of python-v7.tar, which holds dataset/README.md and dataset/data/train.csv, with
/// train.csv's bytes from byte 1536.
const V7_SHA256: &str = "9a2f3adae7925e1f1db798d92b4c394d2883f42aeb04ee00363e6e851ab56fdd";
const V7_TREE: &str = "aac41d8ac40805957f5260c833a02f89a62665783d5a02ef907b532a205ff4fd";

/// a tar holds no checksum, so a changed byte in its cached copy unpacks without error; what that
/// copy unpacked to is never recorded, so neither sync nor an upgrade pins the damage.
#[test]
fn a_cached_archive_whose_bytes_changed_is_fetched_again() -> Result {
    let sandbox = Sandbox::new()?;
    let tar = fixture("python-v7.tar")?;
    let server = Server::start(
        "/files/set.tar",
        (0..4).map(|_| file(&tar, "\"t1\"")).collect(),
    )?;
    sandbox.allow(&server.url);
    // a project that keeps the tar packed keeps it in the cache
    let packed = sandbox.folder("packed")?;
    ok(&sandbox
        .command_in(&packed, &["add", "--no-extract", &server.url])
        .output()?)?;
    ok(&sandbox.run(&["add", &server.url])?)?;
    let cache = sandbox.cache();
    let object = |hex: &str| cache.join("objects").join(&hex[..2]).join(&hex[2..]);
    let record = cache.join("unpacked").join(V7_SHA256);
    let pinned = fs::read_to_string(&record)?;
    let mut damaged = tar.clone();
    damaged[1536] = b'X';
    edit(&object(V7_SHA256), &damaged)?;
    // as gc would once README.md's object is a day old, so the tar must be unpacked again
    let readme = pinned
        .lines()
        .find_map(|line| line.strip_prefix("dataset/README.md\t"))
        .and_then(|line| line.rsplit('\t').next())
        .ok_or("README.md is in the record")?;
    delete(&object(readme))?;
    let clone = sandbox.folder("clone")?;
    for name in ["data.toml", "data.lock"] {
        fs::copy(sandbox.work().join(name), clone.join(name))?;
    }

    let synced = sandbox.command_in(&clone, &["sync"]).output()?;

    assert_eq!(fs::read_to_string(&record)?, pinned, "the record changed");
    ok(&synced)?;
    let set = clone.join("data").join("set");
    assert_eq!(
        fs::read(set.join("data").join("train.csv"))?,
        b"x,y\n1,2\n3,4\n"
    );
    assert_eq!(fs::read(object(V7_SHA256))?, tar);
    ok(&sandbox
        .command_in(&clone, &["lock", "--upgrade"])
        .output()?)?;
    let lock = fs::read_to_string(clone.join("data.lock"))?;
    assert!(
        lock.contains(&format!("unpacks_to = \"sha256:{V7_TREE}\"")),
        "{lock}"
    );
    Ok(())
}

#[test]
fn path_checks_known_archive_members_before_syncing() -> Result {
    let sandbox = Sandbox::new()?;
    let zip = fixture("python.zip")?;
    let server = Server::start(PATH, vec![file(&zip, "\"z1\""), file(&zip, "\"z1\"")])?;
    sandbox.allow(&server.url);
    ok(&sandbox.run(&["add", &server.url])?)?;
    for known in [true, false] {
        let clone = sandbox.folder(if known {
            "known-clone"
        } else {
            "unknown-clone"
        })?;
        for name in ["data.toml", "data.lock"] {
            fs::copy(sandbox.work().join(name), clone.join(name))?;
        }
        let mut command = sandbox.command_in(&clone, &["--json", "path", "dataset/no.csv"]);
        if !known {
            command.env("FETCHLOOM_CACHE", sandbox.folder("cold-cache")?);
        }
        let output = command.output()?;
        assert_eq!(output.status.code(), Some(2), "{}", text(&output.stdout)?);
        assert_eq!(clone.join("data").exists(), !known);
        if !known {
            holds_the_archive(&clone.join("data").join("dataset"))?;
        }
    }
    assert_eq!(server.requests().len(), 2);
    Ok(())
}

#[test]
fn a_cached_archive_with_crc_damage_is_fetched_again() -> Result {
    let sandbox = Sandbox::new()?;
    let zip = fixture("python.zip")?;
    let server = Server::start(PATH, (0..4).map(|_| file(&zip, "\"z1\"")).collect())?;
    sandbox.allow(&server.url);
    let packed = sandbox.folder("packed")?;
    ok(&sandbox
        .command_in(&packed, &["add", "--no-extract", &server.url])
        .output()?)?;
    ok(&sandbox.run(&["add", &server.url])?)?;
    let cache = sandbox.cache();
    let record = cache.join("unpacked").join(ZIP_SHA256);
    let pinned = fs::read_to_string(&record)?;
    let mut damaged = zip.clone();
    let central = damaged
        .windows(4)
        .position(|bytes| bytes == b"PK\x01\x02")
        .ok_or("zip has a central directory")?;
    damaged[central + 16] ^= 1;
    let permissions = fs::metadata(zip_object(&cache))?.permissions();
    edit(&zip_object(&cache), &damaged)?;
    fs::set_permissions(zip_object(&cache), permissions)?;
    let readme = pinned
        .lines()
        .find_map(|line| line.strip_prefix("dataset/README.md\t"))
        .and_then(|line| line.rsplit('\t').next())
        .ok_or("README.md is in the record")?;
    delete(&cache.join("objects").join(&readme[..2]).join(&readme[2..]))?;
    let clone = sandbox.folder("clone")?;
    for name in ["data.toml", "data.lock"] {
        fs::copy(sandbox.work().join(name), clone.join(name))?;
    }
    let requests = server.requests().len();
    let synced = sandbox.command_in(&clone, &["sync"]).output()?;
    ok(&synced)?;
    holds_the_archive(&clone.join("data").join("dataset"))?;
    assert_eq!(fs::read_to_string(&record)?, pinned);
    assert_eq!(fs::read(zip_object(&cache))?, zip);
    assert_eq!(server.requests().len(), requests + 1);
    Ok(())
}

#[test]
fn sync_drops_an_archive_extracted_by_a_failed_get() -> Result {
    let sandbox = Sandbox::new()?;
    let zip = fixture("python.zip")?;
    let server = Server::start(PATH, (0..3).map(|_| file(&zip, "\"z1\"")).collect())?;
    let taken = sandbox.work().join("dataset");
    fs::create_dir(&taken)?;
    fs::write(taken.join("notes.txt"), b"mine")?;
    let refused = sandbox.run(&["get", &server.url])?;
    assert_eq!(
        refused.status.code(),
        Some(50),
        "{}",
        text(&refused.stderr)?
    );
    assert!(zip_object(&sandbox.cache()).exists());
    assert!(sandbox.cache().join("unpacked").join(ZIP_SHA256).is_file());
    let added = sandbox.run(&["add", &server.url])?;
    ok(&added)?;
    holds_the_archive(&sandbox.work().join("data").join("dataset"))?;
    assert!(
        !zip_object(&sandbox.cache()).exists(),
        "placed cached members left their packed archive behind"
    );
    Ok(())
}

/// an archive past a limit says which setting lifts that limit.
#[test]
fn an_archive_past_a_limit_names_the_setting_that_lifts_it() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(&fixture("python.zip")?, "\"z1\"")])?;
    let output = sandbox
        .command(&["--json", "get", &server.url])
        .env("FETCHLOOM_ARCHIVE_FILES", "3")
        .output()?;
    assert_eq!(output.status.code(), Some(10), "{}", text(&output.stderr)?);
    let document = json(&output)?;
    assert_eq!(
        document["errors"][0]["message"],
        "the archive holds more than 3 entries, the most fetchloom unpacks from one archive"
    );
    assert_eq!(
        document["errors"][0]["help"],
        "if you trust the archive, raise FETCHLOOM_ARCHIVE_FILES, or archive_files in the settings file. otherwise keep the archive packed with extract = false on its dataset in data.toml, or with --no-extract"
    );
    Ok(())
}

/// an archive whose files would take more than the room the cache's disk had free stops before
/// it fills that disk, naming the archive, the room and what its files take, and none of its
/// files are kept.
#[cfg(debug_assertions)]
#[test]
fn an_archive_past_the_room_its_disk_had_free_stops_before_filling_it() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(&fixture("python.zip")?, "\"z1\"")])?;
    let cache = sandbox.folder("small-disk")?;
    // twice the archive fits, as the room is weighed before downloading, but its four files take
    // a block of 4 KiB each
    let output = sandbox
        .command(&["--json", "get", &server.url])
        .env("FETCHLOOM_CACHE", &cache)
        .env("FETCHLOOM_TEST_FREE", "8192")
        .output()?;
    let document = json(&output)?;
    assert_eq!(output.status.code(), Some(50), "{document}");
    let error = &document["errors"][0];
    assert_eq!(error["kind"], "local.io", "{document}");
    assert_eq!(
        error["message"],
        format!(
            "the archive unpacks to 16.0 KiB, more than the 8.0 KiB the disk holding the cache at {} had free",
            cache.display()
        )
    );
    assert_eq!(error["details"], serde_json::json!(["in dataset.zip"]));
    assert!(
        error["help"]
            .as_str()
            .is_some_and(|help| help.starts_with("free at least 8.0 KiB more on that disk")),
        "{error}"
    );
    assert!(!cache.join("unpacked").join(ZIP_SHA256).exists());
    Ok(())
}

/// the start of a rar5 archive. fetchloom unpacks no rar, so the name alone keeps it packed and
/// nothing reads further.
const RAR: &[u8] = b"Rar!\x1a\x07\x01\x00no decoder reads this";

/// the help a warning about a rar left packed gives on this system: a command that unpacks the
/// rar at `path` into sample-unpacked, then what stops the warning.
fn next_step(path: &str, stop: &str) -> String {
    next_step_into(path, "sample-unpacked", stop)
}

/// [`next_step`] for a rar that unpacks into `folder`.
fn next_step_into(path: &str, folder: &str, stop: &str) -> String {
    if cfg!(windows) {
        format!(
            r#"unpack it with 7-Zip: `winget install 7zip.7zip`, then `& "C:\Program Files\7-Zip\7z.exe" x {} {}`. {stop} stops this warning"#,
            path.replace('/', "\\"),
            seven_zip_out(folder)
        )
    } else if cfg!(target_os = "macos") {
        format!(
            "unpack it with unar: `brew install unar`, then `unar -D -o {folder} {path}`. {stop} stops this warning"
        )
    } else {
        format!(
            "unpack it with unrar from your package manager: `unrar x {path} {folder}/`. {stop} stops this warning"
        )
    }
}

/// 7-Zip's `-o` word for `folder` as a windows help writes it: quoted when it holds a dot, since
/// powershell splits a word starting with one `-` at its first dot.
fn seven_zip_out(folder: &str) -> String {
    let word = format!("-o{}", folder.replace('/', "\\"));
    if word.contains('.') {
        format!("\"{word}\"")
    } else {
        word
    }
}

/// the command unpacks beside the rar, inside the data folder git ignores, where sync keeps it.
#[test]
fn rar_stays_packed_with_a_next_step_for_this_system() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start("/files/sample.rar", vec![file(RAR, "\"r1\"")])?;
    let added = sandbox.run(&["add", &server.url])?;
    ok(&added)?;
    let stderr = text(&added.stderr)?;
    let warned = format!(
        "warning: sample/sample.rar stays packed, since fetchloom does not unpack rar\n  help: {}\n",
        next_step_into(
            "data/sample/sample.rar",
            "data/sample/sample-unpacked",
            "extract = false"
        )
    );
    assert!(stderr.contains(&warned), "{stderr}");
    assert_eq!(
        stderr.matches(warned.as_str()).count(),
        1,
        "told once: {stderr}"
    );
    assert_eq!(
        fs::read(sandbox.work().join("data/sample/sample.rar"))?,
        RAR
    );
    // what the command leaves behind
    let unpacked = sandbox.folder("work/data/sample/sample-unpacked")?;
    fs::write(unpacked.join("clip.avi"), b"frames")?;
    ok(&sandbox.run(&["sync"])?)?;
    assert_eq!(fs::read(unpacked.join("clip.avi"))?, b"frames");
    Ok(())
}

/// a later sync, with the rar already in place, says nothing more.
#[test]
fn a_sync_that_places_a_rar_says_once_how_to_unpack_it() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(
        "/files/sample.rar",
        vec![file(RAR, "\"r1\""), file(RAR, "\"r1\"")],
    )?;
    sandbox.allow(&server.url);
    ok(&sandbox.run(&["add", &server.url])?)?;
    let clone = crate::support::clone(&sandbox, "clone")?;
    let cold = sandbox.folder("cold")?;
    let sync = || {
        sandbox
            .command_in(&clone, &["sync"])
            .env("FETCHLOOM_CACHE", &cold)
            .output()
    };
    let first = sync()?;
    ok(&first)?;
    let stderr = text(&first.stderr)?;
    let warned = format!(
        "warning: sample/sample.rar stays packed, since fetchloom does not unpack rar\n  help: {}\n",
        next_step_into(
            "data/sample/sample.rar",
            "data/sample/sample-unpacked",
            "extract = false"
        )
    );
    assert!(stderr.contains(&warned), "{stderr}");
    assert_eq!(stderr.matches(warned.as_str()).count(), 1, "{stderr}");
    assert_eq!(fs::read(clone.join("data/sample/sample.rar"))?, RAR);
    let again = sync()?;
    ok(&again)?;
    let stderr = text(&again.stderr)?;
    assert!(!stderr.contains("warning:"), "{stderr}");
    Ok(())
}

/// the bytes choose the decoder, so the add and a clone's first sync give a rar's next step.
#[test]
fn a_rar_under_a_zip_name_says_how_to_unpack_it() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(
        "/files/sample.zip",
        vec![file(RAR, "\"r1\""), file(RAR, "\"r1\"")],
    )?;
    sandbox.allow(&server.url);
    let warned = format!(
        "warning: sample/sample.zip stays packed: its bytes are a rar, which fetchloom does not unpack\n  help: {}\n",
        next_step_into(
            "data/sample/sample.zip",
            "data/sample/sample-unpacked",
            "extract = false"
        )
    );
    let added = sandbox.run(&["add", &server.url])?;
    ok(&added)?;
    let stderr = text(&added.stderr)?;
    assert!(stderr.contains(&warned), "{stderr}");
    assert_eq!(stderr.matches(warned.as_str()).count(), 1, "{stderr}");
    let clone = crate::support::clone(&sandbox, "clone")?;
    let synced = sandbox
        .command_in(&clone, &["sync"])
        .env("FETCHLOOM_CACHE", sandbox.folder("cold")?)
        .output()?;
    ok(&synced)?;
    let stderr = text(&synced.stderr)?;
    assert!(stderr.contains(&warned), "{stderr}");
    assert_eq!(fs::read(clone.join("data/sample/sample.zip"))?, RAR);
    Ok(())
}

/// the help for a zip that came inside another archive, on this system: a command that unpacks
/// the zip at `path` into `folder`.
fn inner_step(path: &str, folder: &str) -> String {
    if cfg!(windows) {
        format!(
            "unpack it with powershell's Expand-Archive: `Expand-Archive {} -DestinationPath {}`",
            path.replace('/', "\\"),
            folder.replace('/', "\\")
        )
    } else if cfg!(target_os = "macos") {
        format!("unpack it with the unzip macos has: `unzip {path} -d {folder}`")
    } else {
        format!("unpack it with unzip from your package manager: `unzip {path} -d {folder}`")
    }
}

/// an add of a zip that holds a zip says once how to unpack the inner one.
#[test]
fn a_zip_inside_a_zip_says_once_how_to_unpack_it() -> Result {
    let bytes = zip_of(&[
        ("bundle/inner.zip", &b"PK\x05\x06"[..]),
        ("bundle/README.txt", b"hi"),
    ])?;
    let sandbox = Sandbox::new()?;
    let server = Server::start("/files/nested.zip", vec![file(&bytes, "\"n1\"")])?;
    let added = sandbox.run(&["add", &server.url])?;
    ok(&added)?;
    let stderr = text(&added.stderr)?;
    let warned = format!(
        "warning: nested/inner.zip stays packed: it came inside nested.zip, and fetchloom unpacks no archive inside another\n  help: {}\n",
        inner_step("data/nested/inner.zip", "data/nested/inner-unpacked")
    );
    assert!(stderr.contains(&warned), "{stderr}");
    assert_eq!(stderr.matches(warned.as_str()).count(), 1, "{stderr}");
    // a sync that puts another file back leaves the zip where it was, and says nothing of it
    delete(&sandbox.work().join("data/nested/README.txt"))?;
    let again = sandbox.run(&["sync"])?;
    ok(&again)?;
    let stderr = text(&again.stderr)?;
    assert!(stderr.contains("Placed data/nested · 1 file"), "{stderr}");
    assert!(!stderr.contains("stays packed"), "{stderr}");
    Ok(())
}

/// a get of a rar leaves it packed, since fetchloom does not unpack rar, and warns with the next
/// step.
#[test]
fn get_says_how_to_unpack_a_rar_it_keeps_packed() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start("/files/sample.rar", vec![file(RAR, "\"r1\"")])?;
    let got = sandbox.run(&["--json", "get", &server.url])?;
    ok(&got)?;
    let warning = format!(
        "sample.rar stays packed, since fetchloom does not unpack rar; {}",
        next_step("sample/sample.rar", "--no-extract")
    );
    let document = json(&got)?;
    assert_eq!(crate::support::warned(&document), [warning]);
    assert_eq!(crate::support::kinds(&document), ["archive.packed"]);
    assert_eq!(fs::read(sandbox.work().join("sample/sample.rar"))?, RAR);
    Ok(())
}

/// shards in a folder on a lab disk are the likely inode-quota case, so a folder import hints as
/// a bucket does, before anything is copied into the cache.
#[test]
fn a_folder_of_shards_hints_keeping_them_packed() -> Result {
    let sandbox = Sandbox::new()?;
    let folder = sandbox.folder("shards")?;
    for number in 0..8 {
        let mut builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(1);
        header.set_mode(0o644);
        builder.append_data(&mut header, format!("sample-{number}.txt"), &b"x"[..])?;
        fs::write(
            folder.join(format!("part-{number:03}.tar")),
            builder.into_inner()?,
        )?;
    }
    let added = sandbox.run(&["add", "../shards"])?;
    ok(&added)?;
    let stderr = text(&added.stderr)?;
    let hinted = stderr.find(
        "  hint: ../shards holds 8 numbered .tar shards, which webdataset loaders read packed. keep them packed with --no-extract, or extract = false in data.toml. to unpack them and keep only some files of each, write one members table, [datasets.shards.members.\"part-*.tar\"]\n",
    );
    assert!(
        hinted.is_some() && hinted < stderr.find("Imported"),
        "{stderr}"
    );
    Ok(())
}

/// webdataset shards: many numbered tars, which loaders read packed. a server stands in for S3,
/// which only debug builds can be pointed at.
#[cfg(debug_assertions)]
mod shards {
    use super::{Result, Sandbox, file, files_in, fs, ok, run, text};
    use crate::support::Routes;
    use crate::support::{md5_hex, tar_of};
    use crate::support::{s3_listing, s3_page};

    const LINK: &str = "s3://shard-bucket/shards/";

    /// the hint's start for the 8 shards of [`bucket`] in a dataset named shards.
    const HINT: &str = "shards holds 8 numbered .tar shards, which webdataset loaders read packed. keep them packed with";

    /// the hint's end for them in a project: one members table for every shard.
    const MEMBERS: &str = "to unpack them and keep only some files of each, write one members table, [datasets.shards.members.\"train-*.tar\"]";

    /// a bucket whose `shards/` prefix holds 8 numbered tar shards of one file each.
    fn bucket() -> Result<Routes> {
        let mut objects = Vec::new();
        for number in 0..8 {
            let body = tar_of(&[(&format!("sample-{number}.txt"), b"x")])?;
            objects.push((format!("shards/train-{number:06}.tar"), body));
        }
        served(&objects)
    }

    /// shard `number` of a speech dataset: two samples, each a `.json`, a `.txt` and a `.wav`
    /// named by its key, as webdataset writes them.
    fn speech_shard(number: usize) -> Result<Vec<u8>> {
        let mut files = Vec::new();
        for sample in 0..2 {
            let key = format!("{:08}", number * 1000 + sample);
            for kind in ["json", "txt", "wav"] {
                files.push((
                    format!("{key}.{kind}"),
                    format!("{kind} {key}").into_bytes(),
                ));
            }
        }
        let entries: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(name, body)| (name.as_str(), body.as_slice()))
            .collect();
        tar_of(&entries)
    }

    /// a bucket whose `shards/` prefix holds the first `count` speech shards.
    fn speech(count: usize) -> Result<Routes> {
        let objects = (0..count)
            .map(|number| {
                Ok((
                    format!("shards/train-{number:06}.tar"),
                    speech_shard(number)?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        served(&objects)
    }

    /// a bucket serving `objects`, each a key and its bytes, and a listing of them.
    fn served(objects: &[(String, Vec<u8>)]) -> Result<Routes> {
        let base = "/shard-bucket.s3.amazonaws.com/";
        let listed: Vec<(&str, &[u8])> = objects
            .iter()
            .map(|(key, body)| (key.as_str(), body.as_slice()))
            .collect();
        let mut routes = vec![(s3_listing(base, "shards/", None), s3_page(&listed, None))];
        for (key, body) in objects {
            routes.push((
                format!("{base}{key}"),
                file(body, &format!("\"{}\"", md5_hex(body))),
            ));
        }
        Routes::start(routes)
    }

    /// the hint comes after the listing and before anything downloads, while the choice is free.
    fn hinted_before_downloading(stderr: &str, hint: &str) {
        let hinted = stderr.find(hint);
        let downloaded = stderr.find("Downloaded");
        assert!(
            hinted.is_some() && hinted < downloaded,
            "{hint:?} before any download in:\n{stderr}"
        );
    }

    #[test]
    fn adding_shards_hints_no_extract_before_anything_downloads() -> Result {
        let sandbox = Sandbox::new()?;
        let routes = bucket()?;
        let added = run(&sandbox, &routes, &["add", LINK, "--as", "shards"])?;
        ok(&added)?;
        hinted_before_downloading(
            &text(&added.stderr)?,
            &format!("  hint: {HINT} --no-extract, or extract = false in data.toml. {MEMBERS}\n"),
        );
        assert_eq!(
            fs::read(sandbox.work().join("data/shards/sample-7.txt"))?,
            b"x"
        );
        Ok(())
    }

    #[test]
    fn a_sync_hints_only_for_a_new_entry_of_shards() -> Result {
        let sandbox = Sandbox::new()?;
        let routes = bucket()?;
        let manifest = sandbox.work().join("data.toml");
        let entry = format!("[datasets.shards]\nref = \"{LINK}\"\n");
        fs::write(&manifest, &entry)?;
        let first = run(&sandbox, &routes, &["sync"])?;
        ok(&first)?;
        hinted_before_downloading(
            &text(&first.stderr)?,
            &format!("  hint: {HINT} extract = false in data.toml. {MEMBERS}\n"),
        );
        let unhinted = |args: &[&str]| -> Result {
            let output = run(&sandbox, &routes, args)?;
            ok(&output)?;
            let stderr = text(&output.stderr)?;
            assert!(!stderr.contains("webdataset"), "{args:?}: {stderr}");
            Ok(())
        };
        // a later sync keeps the entry, an upgrade lists the entry already hinted, and a switch
        // of extract is a choice the person just made
        unhinted(&["sync"])?;
        unhinted(&["lock", "--upgrade"])?;
        fs::write(&manifest, format!("{entry}extract = false\n"))?;
        unhinted(&["sync"])?;
        fs::write(&manifest, &entry)?;
        unhinted(&["sync"])
    }

    #[test]
    fn get_hints_no_extract_for_shards() -> Result {
        let sandbox = Sandbox::new()?;
        let routes = bucket()?;
        let got = run(&sandbox, &routes, &["get", LINK])?;
        ok(&got)?;
        hinted_before_downloading(
            &text(&got.stderr)?,
            &format!(
                "  hint: {LINK} holds 8 numbered .tar shards, which webdataset loaders read packed. keep them packed with --no-extract\n"
            ),
        );
        Ok(())
    }

    #[test]
    fn no_hint_when_shards_stay_packed_or_the_run_is_quiet() -> Result {
        let routes = bucket()?;
        for args in [
            &["add", "--no-extract", LINK][..],
            &["get", "--no-extract", LINK],
            &["--json", "add", LINK],
            &["-q", "get", LINK],
        ] {
            let sandbox = Sandbox::new()?;
            let output = run(&sandbox, &routes, args)?;
            ok(&output)?;
            for told in [&output.stdout, &output.stderr] {
                let told = text(told)?;
                assert!(!told.contains("webdataset"), "{args:?}: {told}");
            }
        }
        Ok(())
    }

    /// a members table chose to unpack the shards, which extract = false would refuse.
    #[test]
    fn no_hint_when_a_members_table_covers_the_shards() -> Result {
        let routes = bucket()?;
        for key in ["train-*.tar", "train-000003.tar"] {
            let sandbox = Sandbox::new()?;
            fs::write(
                sandbox.work().join("data.toml"),
                format!(
                    "[datasets.shards]\nref = \"{LINK}\"\n\n[datasets.shards.members.\"{key}\"]\nselect = [\"*.txt\"]\n"
                ),
            )?;
            let synced = run(&sandbox, &routes, &["sync"])?;
            ok(&synced)?;
            let stderr = text(&synced.stderr)?;
            assert!(!stderr.contains("webdataset"), "{key}: {stderr}");
        }
        Ok(())
    }

    /// the help moves the pattern to one table for every shard, not to a table for the first.
    #[test]
    fn a_select_over_shard_members_points_at_one_glob_table() -> Result {
        let sandbox = Sandbox::new()?;
        let routes = bucket()?;
        fs::write(
            sandbox.work().join("data.toml"),
            format!("[datasets.shards]\nref = \"{LINK}\"\nselect = [\"*.txt\"]\n"),
        )?;
        let synced = run(&sandbox, &routes, &["sync"])?;
        assert_eq!(synced.status.code(), Some(50));
        let stderr = text(&synced.stderr)?;
        assert!(
            stderr.contains(
                "  help: select chooses among the files the source lists, and its 8 numbered .tar shards are among them, each unpacked whole. to keep only some files inside them, move the pattern to one members table for every shard, as select = [\"*.txt\"] under [datasets.shards.members.\"train-*.tar\"], or leave files out with `fetchloom exclude <path>`\n"
            ),
            "{stderr}"
        );
        Ok(())
    }

    #[test]
    fn a_glob_members_table_keeps_one_kind_in_every_shard_and_a_later_one() -> Result {
        let sandbox = Sandbox::new()?;
        fs::write(
            sandbox.work().join("data.toml"),
            format!(
                "[datasets.shards]\nref = \"{LINK}\"\n\n[datasets.shards.members.\"train-*.tar\"]\nselect = [\"*.wav\"]\n"
            ),
        )?;
        ok(&run(&sandbox, &speech(2)?, &["sync"])?)?;
        let data = sandbox.work().join("data/shards");
        let mut kept = vec![
            ".gitignore",
            "train-000000/00000000.wav",
            "train-000000/00000001.wav",
            "train-000001/00001000.wav",
            "train-000001/00001001.wav",
        ];
        assert_eq!(files_in(&data)?, kept);
        let three = speech(3)?;
        ok(&run(&sandbox, &three, &["lock", "--upgrade", "shards"])?)?;
        ok(&run(&sandbox, &three, &["sync"])?)?;
        kept.extend(["train-000002/00002000.wav", "train-000002/00002001.wav"]);
        assert_eq!(files_in(&data)?, kept);
        assert_eq!(
            fs::read(data.join("train-000002/00002001.wav"))?,
            b"wav 00002001"
        );
        Ok(())
    }
}

/// a members table changes which files land, not what data.lock pins, so `sync --locked` takes
/// the edit, and taking it out brings the file back from the cache.
#[test]
fn a_member_filter_edit_makes_no_request() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(&fixture("python.zip")?, "\"z1\"")])?;
    ok(&sandbox.run(&["add", &server.url])?)?;
    let manifest = sandbox.work().join("data.toml");
    let plain = fs::read_to_string(&manifest)?;
    let lock = fs::read(sandbox.work().join("data.lock"))?;
    fs::write(
        &manifest,
        format!(
            "{plain}\n[datasets.dataset.members.\"dataset.zip\"]\nexclude = [\"dataset/data/train.csv\"]\n"
        ),
    )?;
    let filtered = sandbox.run(&["--json", "sync", "--locked"])?;
    ok(&filtered)?;
    let document = json(&filtered)?;
    assert_eq!(document["work"]["requests"], 0);
    assert_eq!(document["result"]["lock_changed"], false);
    assert_eq!(document["result"]["placement"]["removed"], 1);
    let folder = sandbox.work().join("data").join("dataset");
    assert!(!folder.join("data/train.csv").exists());
    assert_eq!(fs::read(folder.join("README.md"))?, FILES[0].1);
    assert_eq!(fs::read(sandbox.work().join("data.lock"))?, lock);
    let status = sandbox.run(&["status"])?;
    assert_eq!(
        text(&status.stderr)?,
        "         Ok everything matches data.lock by size and time\n"
    );

    fs::write(&manifest, plain)?;
    let undone = sandbox.run(&["--json", "sync", "--locked"])?;
    ok(&undone)?;
    assert_eq!(json(&undone)?["work"]["requests"], 0);
    holds_the_archive(&folder)?;
    assert_eq!(server.requests().len(), 1);
    Ok(())
}

#[test]
fn gc_frees_a_file_a_members_table_leaves_out() -> Result {
    for key in ["dataset.zip", "*.zip"] {
        let sandbox = Sandbox::new()?;
        let server = Server::start(PATH, vec![file(&fixture("python.zip")?, "\"z1\"")])?;
        ok(&sandbox.run(&["add", &server.url])?)?;
        let manifest = sandbox.work().join("data.toml");
        let plain = fs::read_to_string(&manifest)?;
        fs::write(
            &manifest,
            format!(
                "{plain}\n[datasets.dataset.members.\"{key}\"]\nexclude = [\"dataset/data/train.csv\"]\n"
            ),
        )?;
        ok(&sandbox.run(&["sync"])?)?;
        let object = |bytes: &[u8]| {
            let hex = crate::support::sha256_hex(bytes);
            sandbox
                .cache()
                .join("objects")
                .join(&hex[..2])
                .join(&hex[2..])
        };
        let (readme, train) = (FILES[0].1, FILES[3].1);
        assert!(object(train).exists());
        ok(&sandbox.run(&["cache", "gc", "--now"])?)?;
        assert!(
            !object(train).exists(),
            "{key}: no project places train.csv"
        );
        assert!(
            object(readme).exists(),
            "{key}: the project places README.md"
        );
    }
    Ok(())
}

/// an exclude naming a file inside the zip matches nothing the source lists, so the file stays.
/// status reads only data.lock, which keeps no excluded file, so it cannot tell and says nothing.
#[test]
fn an_exclude_naming_a_member_warns_and_points_at_the_command() -> Result {
    let sandbox = Sandbox::new()?;
    let zip = fixture("python.zip")?;
    let server = Server::start(PATH, vec![file(&zip, "\"z1\""), file(&zip, "\"z1\"")])?;
    sandbox.allow(&server.url);
    ok(&sandbox.run(&["add", &server.url])?)?;
    let manifest = sandbox.work().join("data.toml");
    let plain = fs::read_to_string(&manifest)?;
    fs::write(
        &manifest,
        format!("{plain}exclude = [\"data/train.csv\"]\n"),
    )?;
    let said = "exclude \"data/train.csv\" in datasets.dataset names a file inside dataset.zip, which exclude does not reach";
    let help = "run `fetchloom exclude data/dataset/data/train.csv`";
    let status = text(&sandbox.run(&["status"])?.stderr)?;
    assert!(!status.contains("does not reach"), "{status}");
    let synced = sandbox.run(&["sync"])?;
    ok(&synced)?;
    let stderr = text(&synced.stderr)?;
    assert!(
        stderr.contains(&format!("warning: {said}\n  help: {help}\n")),
        "{stderr}"
    );
    let train = sandbox.work().join("data/dataset/data/train.csv");
    assert!(train.exists(), "exclude does not reach it");
    ok(&sandbox.run(&["exclude", "data/dataset/data/train.csv"])?)?;
    assert!(!train.exists());
    let stderr = text(&sandbox.run(&["sync"])?.stderr)?;
    assert!(!stderr.contains("warning"), "{stderr}");
    Ok(())
}

/// archives cut into parts, as `split` and 7-Zip cut them: `scans.zip.001` and on.
mod split {
    use std::path::{Path, PathBuf};

    use super::{RAR, Result, Sandbox, Server, file, files_in, fs, next_step_into, ok, text};
    use crate::support::without_copy_warning;

    /// five files under one top folder, as a dataset's authors zip them.
    const SCANS: [(&str, &[u8]); 5] = [
        ("scans/a.csv", b"a\n"),
        ("scans/b.csv", b"b\n"),
        ("scans/c/d.csv", b"d\n"),
        ("scans/e.txt", b"e\n"),
        ("scans/f.txt", b"f\n"),
    ];

    fn scans_zip() -> Result<Vec<u8>> {
        crate::support::zip_of(&SCANS)
    }

    /// `bytes` cut into as many parts as `names`, of nearly one size, each written to
    /// `folder` under its name.
    fn cut(folder: &Path, bytes: &[u8], names: &[&str]) -> Result<Vec<Vec<u8>>> {
        let size = bytes.len().div_ceil(names.len());
        let parts: Vec<Vec<u8>> = bytes.chunks(size).map(<[u8]>::to_vec).collect();
        for (name, part) in names.iter().zip(&parts) {
            fs::write(folder.join(name), part)?;
        }
        Ok(parts)
    }

    fn object(cache: &Path, bytes: &[u8]) -> PathBuf {
        let digest = crate::support::sha256_hex(bytes);
        cache.join("objects").join(&digest[..2]).join(&digest[2..])
    }

    /// only the first part pins what the archive unpacks to, and no part stays in the cache.
    #[test]
    fn a_folder_of_parts_unpacks_as_one_archive() -> Result {
        let sandbox = Sandbox::new()?;
        let folder = sandbox.folder("scans")?;
        let zip = scans_zip()?;
        let halves = cut(&folder, &zip, &["scans.zip.001", "scans.zip.002"])?;
        ok(&sandbox.run(&["add", "../scans"])?)?;
        let data = sandbox.work().join("data/scans");
        assert_eq!(
            files_in(&data)?,
            [".gitignore", "a.csv", "b.csv", "c/d.csv", "e.txt", "f.txt"]
        );
        for (path, bytes) in SCANS {
            assert_eq!(fs::read(data.join(&path["scans/".len()..]))?, bytes);
        }
        let lock = fs::read_to_string(sandbox.work().join("data.lock"))?;
        let line = |name: &str| {
            lock.lines()
                .find(|line| line.contains(name))
                .unwrap_or_default()
        };
        assert!(
            line("scans.zip.001").contains("unpacks_to = \"sha256:"),
            "{lock}"
        );
        assert!(!line("scans.zip.002").is_empty() && !line("scans.zip.002").contains("unpacks_to"));
        assert_eq!(lock.matches("unpacks_to").count(), 1, "{lock}");
        for half in &halves {
            assert!(
                !object(&sandbox.cache(), half).exists(),
                "a part left the cache"
            );
        }
        let status = sandbox.run(&["status"])?;
        assert_eq!(
            text(&status.stderr)?,
            "         Ok everything matches data.lock by size and time\n"
        );
        // another project on this machine places the files from what the parts unpacked to
        let clone = sandbox.folder("clone")?;
        for name in ["data.toml", "data.lock"] {
            fs::copy(sandbox.work().join(name), clone.join(name))?;
        }
        ok(&sandbox
            .command_in(&clone, &["--offline", "sync"])
            .output()?)?;
        assert_eq!(files_in(&clone.join("data/scans"))?.len(), 6);
        Ok(())
    }

    /// excluding every file of an archive split into parts leaves out every part, not only the
    /// first, so data.lock pins none of them, while the dataset keeps its other files.
    #[test]
    fn excluding_every_file_of_a_split_archive_leaves_out_every_part() -> Result {
        let sandbox = Sandbox::new()?;
        let folder = sandbox.folder("scans")?;
        cut(&folder, &scans_zip()?, &["scans.zip.001", "scans.zip.002"])?;
        fs::write(folder.join("notes.txt"), "n\n")?;
        ok(&sandbox.run(&["add", "../scans"])?)?;
        ok(&sandbox.run(&["exclude", "data/scans/scans"])?)?;
        assert_eq!(
            fs::read_to_string(sandbox.work().join("data.toml"))?,
            "[datasets.scans]\nref = \"local\"\nexclude = [\n  \"scans.zip.001\",\n  \"scans.zip.002\",\n]\n"
        );
        let lock = fs::read_to_string(sandbox.work().join("data.lock"))?;
        assert!(!lock.contains("scans.zip"), "{lock}");
        assert_eq!(
            files_in(&sandbox.work().join("data/scans"))?,
            [".gitignore", "notes.txt"]
        );
        ok(&sandbox.run(&["sync", "--locked"])?)?;
        Ok(())
    }

    #[test]
    fn a_missing_part_is_named_and_the_others_stay_as_they_are() -> Result {
        let sandbox = Sandbox::new()?;
        let folder = sandbox.folder("scans")?;
        let names = ["scans.zip.001", "scans.zip.002", "scans.zip.003"];
        let parts = cut(&folder, &scans_zip()?, &names)?;
        fs::remove_file(folder.join("scans.zip.002"))?;
        let added = sandbox.run(&["add", "../scans"])?;
        ok(&added)?;
        assert!(
            text(&added.stderr)?.contains(
                "warning: scans/scans.zip.002 is missing, so the parts of scans.zip stay as they are\n  help: fetchloom joins a split archive only from every one of its parts: check that select and exclude keep them all, or ask the dataset's authors for the missing one\n"
            ),
            "{}",
            text(&added.stderr)?
        );
        let data = sandbox.work().join("data/scans");
        assert_eq!(
            files_in(&data)?,
            [".gitignore", "scans.zip.001", "scans.zip.003"]
        );
        assert_eq!(fs::read(data.join("scans.zip.003"))?, parts[2]);
        let lock = fs::read_to_string(sandbox.work().join("data.lock"))?;
        assert!(!lock.contains("unpacks_to"), "{lock}");
        Ok(())
    }

    /// the help for a zip spanned over `.z01` files, on this system, whose joined zip and
    /// unpacked folder start with `name`.
    fn join_step(path: &str, name: &str) -> String {
        if cfg!(windows) {
            format!(
                r#"unpack it with 7-Zip, which reads its parts: `winget install 7zip.7zip`, then `& "C:\Program Files\7-Zip\7z.exe" x {} {}`. extract = false stops this warning"#,
                path.replace('/', "\\"),
                super::seven_zip_out(&format!("{name}-unpacked"))
            )
        } else {
            let zip = if cfg!(target_os = "macos") {
                "the zip macos has"
            } else {
                "zip from your package manager"
            };
            format!(
                "join its parts with {zip}, then unpack them: `zip -s 0 {path} --out {name}-joined.zip`, then `unzip {name}-joined.zip -d {name}-unpacked`. extract = false stops this warning"
            )
        }
    }

    /// each next step names a tool that reads all of the archive's volumes.
    #[test]
    fn rar_volumes_and_a_spanned_zip_stay_packed_with_one_next_step_each() -> Result {
        let sandbox = Sandbox::new()?;
        let folder = sandbox.folder("shots")?;
        for name in ["clips.part1.rar", "clips.part2.rar"] {
            fs::write(folder.join(name), RAR)?;
        }
        fs::write(folder.join("maps.z01"), b"PK\x07\x08the first volume")?;
        fs::write(
            folder.join("maps.zip"),
            b"the last volume, and its directory",
        )?;
        let added = sandbox.run(&["add", "../shots"])?;
        ok(&added)?;
        let stderr = text(&added.stderr)?;
        let rar = format!(
            "warning: shots/clips.part1.rar stays packed with 1 other volume of its rar, since fetchloom does not unpack rar\n  help: {}\n",
            next_step_into(
                "data/shots/clips.part1.rar",
                "data/shots/clips.part1-unpacked",
                "extract = false"
            )
        );
        let zip = format!(
            "warning: shots/maps.zip stays packed with 1 other file it spans, since fetchloom does not unpack a zip spanned over several files\n  help: {}\n",
            join_step("data/shots/maps.zip", "data/shots/maps")
        );
        assert!(stderr.contains(&rar), "{stderr}");
        assert!(stderr.contains(&zip), "{stderr}");
        assert_eq!(stderr.matches("warning:").count(), 2, "{stderr}");
        assert_eq!(
            files_in(&sandbox.work().join("data/shots"))?,
            [
                ".gitignore",
                "clips.part1.rar",
                "clips.part2.rar",
                "maps.z01",
                "maps.zip"
            ]
        );
        Ok(())
    }

    /// parts in a bucket prefix, which only debug builds can point at a server of their own.
    #[cfg(debug_assertions)]
    mod bucket {
        use super::super::{ok, run, text};
        use super::{SCANS, Sandbox, cut, files_in, fs, scans_zip};
        use crate::support::md5_hex;
        use crate::support::{Result, Routes, file};
        use crate::support::{s3_listing, s3_page, s3_stated};

        const LINK: &str = "s3://split-bucket/scans/";

        /// a bucket whose `scans/` prefix holds two halves of a zip of five files, and the halves.
        fn bucket() -> Result<(Routes, Vec<Vec<u8>>)> {
            let base = "/split-bucket.s3.amazonaws.com/";
            let folder = tempfile::tempdir()?;
            let halves = cut(folder.path(), &scans_zip()?, &["001", "002"])?;
            let keys = ["scans/scans.zip.001", "scans/scans.zip.002"];
            let listed: Vec<(&str, &[u8])> = keys
                .iter()
                .zip(&halves)
                .map(|(key, half)| (*key, half.as_slice()))
                .collect();
            let mut routes = vec![(s3_listing(base, "scans/", None), s3_page(&listed, None))];
            for (key, half) in keys.iter().zip(&halves) {
                for _ in 0..2 {
                    routes.push((
                        format!("{base}{key}"),
                        file(half, &format!("\"{}\"", md5_hex(half))),
                    ));
                }
            }
            Ok((Routes::start(routes)?, halves))
        }

        /// no part lands, and a clone with an empty cache downloads each part once.
        #[test]
        fn a_bucket_prefix_of_parts_unpacks_as_one_archive_here_and_in_a_clone() -> Result {
            let sandbox = Sandbox::new()?;
            let (routes, _) = bucket()?;
            let added = run(&sandbox, &routes, &["add", LINK, "--as", "scans"])?;
            ok(&added)?;
            assert!(!text(&added.stderr)?.contains("webdataset"));
            let placed = [".gitignore", "a.csv", "b.csv", "c/d.csv", "e.txt", "f.txt"];
            assert_eq!(files_in(&sandbox.work().join("data/scans"))?, placed);
            let clone = sandbox.folder("clone")?;
            for name in ["data.toml", "data.lock"] {
                fs::copy(sandbox.work().join(name), clone.join(name))?;
            }
            let cold = sandbox.folder("cold")?;
            let before = routes.requests().len();
            let synced = sandbox
                .command_in(&clone, &["sync"])
                .env("FETCHLOOM_TEST_HOSTS", &routes.url)
                .env("FETCHLOOM_CACHE", &cold)
                .output()?;
            ok(&synced)?;
            assert_eq!(files_in(&clone.join("data/scans"))?, placed);
            let asked = routes.requests()[before..].to_vec();
            assert_eq!(asked.len(), 2, "each part once: {asked:?}");
            for (path, bytes) in SCANS {
                let placed = clone.join("data/scans").join(&path["scans/".len()..]);
                assert_eq!(fs::read(placed)?, bytes);
            }
            Ok(())
        }

        #[test]
        fn export_names_files_by_the_first_part_and_lists_every_part() -> Result {
            let sandbox = Sandbox::new()?;
            let (routes, _) = bucket()?;
            ok(&run(&sandbox, &routes, &["add", LINK, "--as", "scans"])?)?;
            let exported = sandbox.run(&["--json", "export"])?;
            ok(&exported)?;
            let result = &crate::support::json(&exported)?["result"];
            let from: Vec<&str> = result["placed"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|placed| placed["unpacked_from"].as_str())
                .collect();
            assert_eq!(from, ["scans.zip.001"; 5]);
            let sources: Vec<&str> = result["sources"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|source| source["path"].as_str())
                .collect();
            assert_eq!(sources, ["scans.zip.001", "scans.zip.002"]);
            Ok(())
        }

        #[test]
        fn exclude_names_a_split_archive_by_its_first_part() -> Result {
            let sandbox = Sandbox::new()?;
            let (routes, _) = bucket()?;
            ok(&run(&sandbox, &routes, &["add", LINK, "--as", "scans"])?)?;
            ok(&sandbox.run(&["exclude", "data/scans/a.csv"])?)?;
            let manifest = fs::read_to_string(sandbox.work().join("data.toml"))?;
            assert!(
                manifest.contains("[datasets.scans.members.\"scans.zip.001\"]"),
                "{manifest}"
            );
            assert!(!sandbox.work().join("data/scans/a.csv").exists());
            assert_eq!(files_in(&sandbox.work().join("data/scans"))?.len(), 5);
            Ok(())
        }

        #[test]
        fn kept_packed_the_parts_are_files_and_switching_back_asks_nothing() -> Result {
            let sandbox = Sandbox::new()?;
            let (routes, halves) = bucket()?;
            let added = run(
                &sandbox,
                &routes,
                &["add", LINK, "--as", "scans", "--no-extract"],
            )?;
            ok(&added)?;
            let data = sandbox.work().join("data/scans");
            assert_eq!(
                files_in(&data)?,
                [".gitignore", "scans.zip.001", "scans.zip.002"]
            );
            assert_eq!(fs::read(data.join("scans.zip.002"))?, halves[1]);
            let manifest = sandbox.work().join("data.toml");
            let text_before = fs::read_to_string(&manifest)?;
            fs::write(&manifest, text_before.replace("extract = false\n", ""))?;
            let before = routes.requests().len();
            let switched = sandbox.run(&["--offline", "sync"])?;
            ok(&switched)?;
            assert_eq!(routes.requests().len(), before, "no request");
            assert_eq!(files_in(&data)?.len(), 6, "{}", text(&switched.stderr)?);
            let lock = fs::read_to_string(sandbox.work().join("data.lock"))?;
            assert_eq!(lock.matches("unpacks_to").count(), 1, "{lock}");
            Ok(())
        }

        /// parts no checksum pins, as an upload in parts leaves S3 an `ETag` that is no MD5, are
        /// known again by what their links served while the files they unpacked to are cached,
        /// though the parts' own bytes left, before gc and after it: an upgrade asks for none.
        #[test]
        fn an_upgrade_downloads_no_unchanged_part_again() -> Result {
            let sandbox = Sandbox::new()?;
            let base = "/split-bucket.s3.amazonaws.com/";
            let folder = tempfile::tempdir()?;
            let halves = cut(folder.path(), &scans_zip()?, &["001", "002"])?;
            let keys = ["scans/scans.zip.001", "scans/scans.zip.002"];
            let tagged = |half: &[u8]| format!("{}-2", md5_hex(half));
            let listed: Vec<(&str, String, u64)> = keys
                .iter()
                .zip(&halves)
                .map(|(key, half)| (*key, tagged(half), half.len() as u64))
                .collect();
            let mut routes = vec![(s3_listing(base, "scans/", None), s3_stated(&listed, None))];
            for (key, half) in keys.iter().zip(&halves) {
                let etag = format!("\"{}\"", tagged(half));
                routes.push((format!("{base}{key}"), file(half, &etag)));
            }
            let routes = Routes::start(routes)?;
            ok(&run(&sandbox, &routes, &["add", LINK, "--as", "scans"])?)?;
            let pins = |lock: &str| -> Vec<String> {
                let pinned = lock.lines().filter(|line| line.contains("sha256:"));
                pinned.map(str::to_owned).collect()
            };
            let pinned = pins(&fs::read_to_string(sandbox.work().join("data.lock"))?);
            for gc in [false, true] {
                if gc {
                    ok(&sandbox.run(&["cache", "gc", "--now"])?)?;
                }
                let before = routes.requests().len();
                ok(&run(&sandbox, &routes, &["lock", "--upgrade"])?)?;
                let asked = routes.requests()[before..]
                    .iter()
                    .filter(|head| head.contains("scans.zip.00"))
                    .count();
                assert_eq!(asked, 0, "after gc: {gc}");
                let lock = fs::read_to_string(sandbox.work().join("data.lock"))?;
                assert_eq!(pins(&lock), pinned, "after gc: {gc}");
            }
            Ok(())
        }

        /// a part the server says is unchanged is downloaded after all when another part of its
        /// archive changed, since the archive unpacks again from every part.
        #[test]
        fn a_changed_part_brings_back_the_unchanged_ones() -> Result {
            let sandbox = Sandbox::new()?;
            let base = "/split-bucket.s3.amazonaws.com/";
            let before = scans_zip()?;
            let mut changed = SCANS;
            changed[4].1 = b"changed\n";
            let after = crate::support::zip_of(&changed)?;
            // both zips start alike, so one first part serves either
            let alike = before
                .iter()
                .zip(&after)
                .take_while(|(a, b)| a == b)
                .count();
            let (first, tail) = before.split_at(alike / 2);
            let tails = [tail.to_vec(), after[alike / 2..].to_vec()];
            let keys = ["scans/scans.zip.001", "scans/scans.zip.002"];
            let tagged = |part: &[u8]| format!("{}-2", md5_hex(part));
            let serve = |second: &[u8]| -> Vec<(String, Vec<crate::support::Part>)> {
                let listed: Vec<(&str, String, u64)> = keys
                    .iter()
                    .zip([first, second])
                    .map(|(key, part)| (*key, tagged(part), part.len() as u64))
                    .collect();
                let mut routes = vec![(s3_listing(base, "scans/", None), s3_stated(&listed, None))];
                for (key, part) in keys.iter().zip([first, second]) {
                    let etag = format!("\"{}\"", tagged(part));
                    routes.push((format!("{base}{key}"), file(part, &etag)));
                }
                routes
            };
            let routes = Routes::start(serve(&tails[0]))?;
            ok(&run(&sandbox, &routes, &["add", LINK, "--as", "scans"])?)?;
            routes.change(serve(&tails[1]));
            let unchanged = format!("\"{}\"", tagged(first));
            let target = format!("{base}{}", keys[0]);
            routes.turns(
                &target,
                vec![crate::support::reply(
                    "304 Not Modified",
                    &[("ETag", &unchanged)],
                    b"",
                )],
            );
            let start = routes.requests().len();
            ok(&run(&sandbox, &routes, &["lock", "--upgrade"])?)?;
            let requests = routes.requests();
            let asked: Vec<&String> = requests[start..]
                .iter()
                .filter(|head| head.contains(&target))
                .collect();
            assert_eq!(asked.len(), 2, "{asked:?}");
            assert!(asked[0].contains("if-none-match"), "{}", asked[0]);
            assert!(!asked[1].contains("if-none-match"), "{}", asked[1]);
            ok(&sandbox.run(&["sync"])?)?;
            let placed = sandbox.work().join("data/scans/f.txt");
            assert_eq!(fs::read(placed)?, b"changed\n");
            Ok(())
        }
    }

    /// both `.00` and `.01` could start an archive, as `split -d` numbers parts from `00`, or
    /// from `01` with `--numeric-suffixes=1`.
    #[test]
    fn parts_added_one_link_each_say_they_join_only_inside_one_dataset() -> Result {
        let sandbox = Sandbox::new()?;
        let folder = sandbox.folder("parts")?;
        let names = ["scans.zip.00", "scans.zip.01", "scans.zip.02"];
        let parts = cut(&folder, &scans_zip()?, &names)?;
        let mut servers = Vec::new();
        for (name, part) in names.iter().zip(&parts) {
            let server = Server::start(&format!("/files/{name}"), vec![file(part, "\"p\"")])?;
            sandbox.allow(&server.url);
            servers.push(server);
        }
        let mut args = vec!["add"];
        args.extend(servers.iter().map(|server| server.url.as_str()));
        let added = sandbox.run(&args)?;
        ok(&added)?;
        let stderr = text(&added.stderr)?;
        for start in ["scans.zip.00", "scans.zip.01"] {
            assert!(
                stderr.contains(&format!("/{start} stays packed, since it does not unpack on its own\n  help: it may be the first part of an archive split into several files, which fetchloom joins only inside one dataset, such as a folder or a record that lists every part\n")),
                "{stderr}"
            );
        }
        assert_eq!(
            without_copy_warning(&stderr).matches("warning: ").count(),
            2,
            "one for each first part, since each part's name is its own: {stderr}"
        );
        assert!(!fs::read_to_string(sandbox.work().join("data.lock"))?.contains("unpacks_to"));
        Ok(())
    }
}

/// a zip's bytes, and the files it holds by their paths.
type Zipped = (Vec<u8>, Vec<(String, Vec<u8>)>);

/// a zip of `count` csv files whose names start with `name`, and those files by their paths.
fn csv_zip(name: &str, count: usize) -> Result<Zipped> {
    let files: Vec<(String, Vec<u8>)> = (0..count)
        .map(|n| {
            (
                format!("{name}{n}.csv"),
                format!("{name},{n}\n").into_bytes(),
            )
        })
        .collect();
    let entries: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
        .collect();
    Ok((zip_of(&entries)?, files))
}

/// a clone of `sandbox`'s project in the folder `name`: its data.toml and data.lock, with `from`
/// put as `to` in both.
fn cloned(sandbox: &Sandbox, name: &str, (from, to): (&str, &str)) -> Result<PathBuf> {
    let clone = sandbox.folder(name)?;
    for file in ["data.toml", "data.lock"] {
        let text = fs::read_to_string(sandbox.work().join(file))?;
        fs::write(clone.join(file), text.replace(from, to))?;
    }
    Ok(clone)
}

/// a server for /files/`name`.zip that answers the add of `zip` to `sandbox`'s project, which
/// this makes, and then `answers`.
fn added(sandbox: &Sandbox, name: &str, zip: &[u8], answers: Vec<Vec<Part>>) -> Result<Server> {
    let mut all = vec![file(zip, "\"z\"")];
    all.extend(answers);
    let server = Server::start(&format!("/files/{name}.zip"), all)?;
    sandbox.allow(&server.url);
    ok(&sandbox.run(&["add", &server.url])?)?;
    Ok(server)
}

/// an archive that fails to unpack leaves its own dataset waiting and every other archive to
/// unpack and place. the one error names each that failed. of a, b and c, unpacked one at a time
/// in that order, a and c are past `FETCHLOOM_ARCHIVE_FILES` and b between them still lands. this
/// holds whether the archives unpack as their downloads end or, as
/// `FETCHLOOM_TEST_UNPACKED_EARLY=0` makes a small sync do, once they all end.
#[test]
fn an_archive_that_fails_to_unpack_leaves_the_others_to_place() -> Result {
    let sandbox = Sandbox::new()?;
    let zips = [csv_zip("a", 5)?, csv_zip("b", 3)?, csv_zip("c", 6)?];
    let mut servers = Vec::new();
    for (name, (zip, _)) in ["a", "b", "c"].into_iter().zip(&zips) {
        let answers = (0..2).map(|_| file(zip, "\"z\"")).collect();
        servers.push(added(&sandbox, name, zip, answers)?);
    }
    for most in ["0", "64"] {
        let clone = cloned(&sandbox, &format!("clone-{most}"), ("", ""))?;
        let synced = sandbox
            .command_in(&clone, &["sync"])
            .env("FETCHLOOM_CACHE", sandbox.folder(&format!("cold-{most}"))?)
            .env("FETCHLOOM_ARCHIVE_FILES", "4")
            .env("FETCHLOOM_THREADS", "1")
            .env("FETCHLOOM_TEST_UNPACKED_EARLY", most)
            .output()?;
        let stderr = text(&synced.stderr)?;
        assert_eq!(synced.status.code(), Some(10), "{most}: {stderr}");
        for told in [
            "2 archives could not be unpacked",
            "a/a.zip: the archive holds more than 4 entries",
            "c/c.zip",
            "placed b, whose files are all on this machine",
            "a, c wait for files this run could not get",
        ] {
            assert!(stderr.contains(told), "{most}: {told}: {stderr}");
        }
        let data = clone.join("data");
        for (path, bytes) in &zips[1].1 {
            assert_eq!(&fs::read(data.join("b").join(path))?, bytes);
        }
        for (name, (_, files)) in [("a", &zips[0]), ("c", &zips[2])] {
            assert!(
                files
                    .iter()
                    .all(|(path, _)| !data.join(name).join(path).exists())
            );
        }
    }
    Ok(())
}

/// where the cache at `cache` keeps `bytes`.
fn object_of(cache: &Path, bytes: &[u8]) -> PathBuf {
    let hex = crate::support::sha256_hex(bytes);
    cache.join("objects").join(&hex[..2]).join(&hex[2..])
}

/// `zip`'s answer held back until `path` exists, ten seconds at most, and the channel that then
/// tells whether `path` came in time.
fn held_until(path: PathBuf, zip: &[u8]) -> (Vec<Part>, std::sync::mpsc::Receiver<bool>) {
    let (told, heard) = std::sync::mpsc::channel();
    let mut held = vec![Part::Action(Box::new(move || {
        let in_time = (0..1000).any(|_| {
            let there = path.exists();
            if !there {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            there
        });
        let _ = told.send(in_time);
    }))];
    held.extend(file(zip, "\"z\""));
    (held, heard)
}

/// `command` run with its stderr read as it comes, telling `heard` once a line holds `marker`, as an
/// answer held until then needs; its output once it ended.
fn watched(
    command: &mut crate::support::Fetchloom,
    marker: &'static str,
    heard: std::sync::mpsc::Sender<()>,
) -> Result<Output> {
    use std::io::BufRead as _;
    let mut child = command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    let stderr = child.stderr.take().ok_or("no stderr")?;
    let reader = std::thread::spawn(move || {
        let mut told = String::new();
        for line in std::io::BufReader::new(stderr)
            .lines()
            .map_while(std::result::Result::ok)
        {
            if line.contains(marker) {
                let _ = heard.send(());
            }
            told.push_str(&line);
            told.push('\n');
        }
        told
    });
    let mut output = child.wait_with_output()?;
    output.stderr = reader
        .join()
        .map_err(|_| "the stderr reader panicked")?
        .into_bytes();
    Ok(output)
}

/// an answer of `zip` held back until `heard` hears, ten seconds at most, and the channel that then
/// tells whether it heard in time.
fn held_for(
    heard: std::sync::mpsc::Receiver<()>,
    zip: &[u8],
) -> (Vec<Part>, std::sync::mpsc::Receiver<bool>) {
    let (told, in_time) = std::sync::mpsc::channel();
    let mut held = vec![Part::Action(Box::new(move || {
        let heard = heard
            .recv_timeout(std::time::Duration::from_secs(10))
            .is_ok();
        let _ = told.send(heard);
    }))];
    held.extend(file(zip, "\"z\""));
    (held, in_time)
}

/// the files under a clone's data folder, none before anything was placed.
fn placed(clone: &Path) -> Result<Vec<String>> {
    let data = clone.join("data");
    if data.exists() {
        files_in(&data)
    } else {
        Ok(Vec::new())
    }
}

/// a clone's sync unpacks an archive as soon as its download ends, while another still downloads,
/// whichever of the two data.toml names first: the other's server answers only once the first
/// one's files are in the cache, and every file lands.
#[test]
fn an_archive_unpacks_while_another_downloads() -> Result {
    for first in [0, 1] {
        let sandbox = Sandbox::new()?;
        let zips = [csv_zip("a", 3)?, csv_zip("b", 3)?];
        let cold = sandbox.folder("cold")?;
        let (held, heard) = held_until(object_of(&cold, &zips[first].1[0].1), &zips[1 - first].0);
        let mut answers = [
            vec![file(&zips[0].0, "\"z\"")],
            vec![file(&zips[1].0, "\"z\"")],
        ];
        answers[1 - first] = vec![held];
        let [a_answers, b_answers] = answers;
        let _a = added(&sandbox, "a", &zips[0].0, a_answers)?;
        let _b = added(&sandbox, "b", &zips[1].0, b_answers)?;
        let clone = cloned(&sandbox, "clone", ("", ""))?;
        let synced = sandbox
            .command_in(&clone, &["sync"])
            .env("FETCHLOOM_CACHE", &cold)
            .output()?;
        ok(&synced)?;
        assert!(
            heard.try_recv()?,
            "{first}'s files came before the other's answer"
        );
        for (name, (_, files)) in ["a", "b"].into_iter().zip(&zips) {
            for (path, bytes) in files {
                assert_eq!(&fs::read(clone.join("data").join(name).join(path))?, bytes);
            }
        }
    }
    Ok(())
}

/// an archive the cache held, never unpacked, unpacks as a clone's sync begins downloading
/// another: that one's server answers only once the held one's files are in the cache, the sync
/// asks nothing of the held one's server, and every file lands.
#[test]
fn a_cached_archive_unpacks_while_another_downloads() -> Result {
    let sandbox = Sandbox::new()?;
    let (a, a_files) = csv_zip("a", 3)?;
    let (b, b_files) = csv_zip("b", 3)?;
    let cold = sandbox.folder("cold")?;
    let (held, heard) = held_until(object_of(&cold, &a_files[0].1), &b);
    let a_server = added(&sandbox, "a", &a, vec![file(&a, "\"z\"")])?;
    let _b = added(&sandbox, "b", &b, vec![held])?;
    let elsewhere = sandbox.folder("elsewhere")?;
    let got = sandbox
        .command_in(&elsewhere, &["get", "--no-extract", &a_server.url])
        .env("FETCHLOOM_CACHE", &cold)
        .output()?;
    ok(&got)?;
    assert!(object_of(&cold, &a).exists(), "the cache holds a");
    assert!(
        !object_of(&cold, &a_files[0].1).exists(),
        "a is not unpacked"
    );
    let asked = a_server.requests().len();
    let clone = cloned(&sandbox, "clone", ("", ""))?;
    let synced = sandbox
        .command_in(&clone, &["sync"])
        .env("FETCHLOOM_CACHE", &cold)
        .output()?;
    ok(&synced)?;
    assert!(heard.try_recv()?, "a's files came before b's answer");
    assert_eq!(a_server.requests().len(), asked);
    for (name, files) in [("a", &a_files), ("b", &b_files)] {
        for (path, bytes) in files {
            assert_eq!(&fs::read(clone.join("data").join(name).join(path))?, bytes);
        }
    }
    Ok(())
}

/// a download that fails ends a clone's sync the same way whether its archives unpack as their
/// downloads end or once they all end, as `FETCHLOOM_TEST_UNPACKED_EARLY=0` makes a small sync do.
/// both give the same exit code, the same error naming the archive that failed, the same files
/// placed, and the archive that came unpacked into the cache. a second sync, once that archive's
/// server answers, asks for the one that came no more and places both.
#[test]
fn a_failed_download_ends_alike_when_archives_unpack_early() -> Result {
    let sandbox = Sandbox::new()?;
    let (a, a_files) = csv_zip("a", 3)?;
    let (b, b_files) = csv_zip("b", 3)?;
    let a_server = added(
        &sandbox,
        "a",
        &a,
        (0..3).map(|_| file(&a, "\"z\"")).collect(),
    )?;
    let b_server = added(
        &sandbox,
        "b",
        &b,
        (0..3).map(|_| file(&b, "\"z\"")).collect(),
    )?;
    let missing = Server::start(
        "/files/b.zip",
        (0..40)
            .map(|_| reply("404 Not Found", &[("Content-Length", "0")], b""))
            .collect(),
    )?;
    sandbox.allow(&missing.url);
    // whole links, so no other link that starts the same is touched
    let (found, lost) = (b_server.url.clone(), missing.url.clone());
    let mut ended = Vec::new();
    let mut clones = Vec::new();
    for most in ["0", "64"] {
        let clone = cloned(&sandbox, &format!("clone-{most}"), (&found, &lost))?;
        let cache = sandbox.folder(&format!("cache-{most}"))?;
        let synced = sandbox
            .command_in(&clone, &["sync"])
            .env("FETCHLOOM_CACHE", &cache)
            .env("FETCHLOOM_TEST_UNPACKED_EARLY", most)
            .output()?;
        let stderr = text(&synced.stderr)?;
        let error: Vec<&str> = stderr
            .lines()
            .filter(|line| line.starts_with("error"))
            .collect();
        let unpacked = a_files
            .iter()
            .all(|(_, bytes)| object_of(&cache, bytes).exists());
        ended.push((
            synced.status.code(),
            error.join("\n"),
            placed(&clone)?,
            unpacked,
        ));
        clones.push((clone, cache));
    }
    assert_ne!(ended[0].0, Some(0), "{:?}", ended[0]);
    assert!(ended[0].1.contains("b.zip"), "{:?}", ended[0]);
    assert!(
        ended[0].3,
        "the archive that came is unpacked: {:?}",
        ended[0]
    );
    assert_eq!(ended[1], ended[0]);
    let (clone, cache) = &clones[1];
    for file in ["data.toml", "data.lock"] {
        let text = fs::read_to_string(clone.join(file))?;
        fs::write(clone.join(file), text.replace(&lost, &found))?;
    }
    let asked = a_server.requests().len();
    let again = sandbox
        .command_in(clone, &["sync"])
        .env("FETCHLOOM_CACHE", cache)
        .output()?;
    ok(&again)?;
    assert_eq!(a_server.requests().len(), asked, "a came once");
    for (name, files) in [("a", &a_files), ("b", &b_files)] {
        for (path, bytes) in files {
            assert_eq!(&fs::read(clone.join("data").join(name).join(path))?, bytes);
        }
    }
    Ok(())
}

/// b fails to unpack, past `FETCHLOOM_ARCHIVE_FILES`, and a fails to download. a clone's sync ends
/// alike whether its archives unpack as their downloads end, as `-vv` then says, or once they all
/// end: the unpack's error goes first, with the same exit code and lines, and nothing is placed.
#[test]
fn an_unpack_error_goes_before_a_download_error_when_archives_unpack_early() -> Result {
    let sandbox = Sandbox::new()?;
    let (a, _) = csv_zip("a", 3)?;
    let (b, _) = csv_zip("b", 5)?;
    let a_server = added(&sandbox, "a", &a, Vec::new())?;
    let _b = added(
        &sandbox,
        "b",
        &b,
        (0..2).map(|_| file(&b, "\"z\"")).collect(),
    )?;
    let missing = Server::start(
        "/files/a.zip",
        (0..40)
            .map(|_| reply("404 Not Found", &[("Content-Length", "0")], b""))
            .collect(),
    )?;
    sandbox.allow(&missing.url);
    let mut ended = Vec::new();
    for most in ["0", "64"] {
        let clone = cloned(
            &sandbox,
            &format!("clone-{most}"),
            (&a_server.url, &missing.url),
        )?;
        let synced = sandbox
            .command_in(&clone, &["-vv", "sync"])
            .env("FETCHLOOM_CACHE", sandbox.folder(&format!("cache-{most}"))?)
            .env("FETCHLOOM_ARCHIVE_FILES", "4")
            .env("FETCHLOOM_TEST_UNPACKED_EARLY", most)
            .output()?;
        let stderr = text(&synced.stderr)?;
        let early = stderr.contains("archives unpack as their downloads end");
        assert_eq!(early, most != "0", "{stderr}");
        let error: Vec<&str> = stderr
            .lines()
            .filter(|line| line.starts_with("error"))
            .collect();
        ended.push((synced.status.code(), error.join("\n"), placed(&clone)?));
    }
    assert_eq!(ended[0].0, Some(10), "{:?}", ended[0]);
    assert!(ended[0].1.contains("more than 4 entries"), "{:?}", ended[0]);
    assert_eq!(ended[0].2, Vec::<String>::new());
    assert_eq!(ended[1], ended[0]);
    Ok(())
}

/// an archive that comes after another that failed to unpack early still unpacks and places.
/// archives unpack while others download, so b's server answers only once the run said a's unpack
/// failed, a being past `FETCHLOOM_ARCHIVE_FILES`, and b lands. it lands as it does when archives
/// unpack once the downloads end, where b answers at once. both runs end with a's error, its exit
/// code and the same files placed.
#[test]
fn an_archive_after_an_early_unpack_error_still_places() -> Result {
    let sandbox = Sandbox::new()?;
    let (a, _) = csv_zip("a", 5)?;
    let (b, b_files) = csv_zip("b", 3)?;
    let (heard, hear) = std::sync::mpsc::channel();
    let (held, in_time) = held_for(hear, &b);
    let _a = added(
        &sandbox,
        "a",
        &a,
        (0..2).map(|_| file(&a, "\"z\"")).collect(),
    )?;
    let _b = added(&sandbox, "b", &b, vec![file(&b, "\"z\""), held])?;
    let mut ended = Vec::new();
    for most in ["0", "64"] {
        let clone = cloned(&sandbox, &format!("clone-{most}"), ("", ""))?;
        let cache = sandbox.folder(&format!("cache-{most}"))?;
        let mut command = sandbox.command_in(&clone, &["-vv", "sync"]);
        command
            .env("FETCHLOOM_CACHE", &cache)
            .env("FETCHLOOM_ARCHIVE_FILES", "4")
            .env("FETCHLOOM_TEST_UNPACKED_EARLY", most);
        let synced = if most == "64" {
            watched(&mut command, "an unpack failed", heard.clone())?
        } else {
            command.output()?
        };
        let stderr = text(&synced.stderr)?;
        let error: Vec<&str> = stderr
            .lines()
            .filter(|line| line.starts_with("error"))
            .collect();
        ended.push((synced.status.code(), error.join("\n"), placed(&clone)?));
        for (path, bytes) in &b_files {
            assert_eq!(&fs::read(clone.join("data").join("b").join(path))?, bytes);
        }
    }
    assert!(in_time.try_recv()?, "a's unpack failed before b answered");
    assert_eq!(ended[0].0, Some(10), "{:?}", ended[0]);
    assert!(ended[0].1.contains("more than 4 entries"), "{:?}", ended[0]);
    assert_eq!(ended[1], ended[0]);
    Ok(())
}

/// a sync whose unpacking stops, as a ctrl-c stops it, ends alike whether its archives unpack as
/// their downloads end or once they all end: exit code 130, nothing placed, nothing recorded as
/// unpacked, nothing half written in the cache. a second sync places both archives without asking
/// either server again.
#[cfg(debug_assertions)]
#[test]
fn a_stopped_unpacking_ends_alike_when_archives_unpack_early() -> Result {
    let sandbox = Sandbox::new()?;
    let (a, a_files) = csv_zip("a", 3)?;
    let (b, b_files) = csv_zip("b", 3)?;
    let a_server = added(
        &sandbox,
        "a",
        &a,
        (0..2).map(|_| file(&a, "\"z\"")).collect(),
    )?;
    let b_server = added(
        &sandbox,
        "b",
        &b,
        (0..2).map(|_| file(&b, "\"z\"")).collect(),
    )?;
    for most in ["0", "64"] {
        let clone = cloned(&sandbox, &format!("clone-{most}"), ("", ""))?;
        let cache = sandbox.folder(&format!("cache-{most}"))?;
        let stopped = sandbox
            .command_in(&clone, &["sync"])
            .env("FETCHLOOM_CACHE", &cache)
            .env("FETCHLOOM_TEST_STOP_UNPACKING", "1")
            .env("FETCHLOOM_TEST_UNPACKED_EARLY", most)
            .output()?;
        assert_eq!(
            stopped.status.code(),
            Some(130),
            "{}",
            text(&stopped.stderr)?
        );
        assert_eq!(placed(&clone)?, Vec::<String>::new(), "{most}");
        let records = fs::read_dir(cache.join("unpacked")).map_or_default(Iterator::count);
        assert_eq!(records, 0, "{most}");
        assert_eq!(fs::read_dir(cache.join("tmp"))?.count(), 0, "{most}");
        let asked = (a_server.requests().len(), b_server.requests().len());
        let again = sandbox
            .command_in(&clone, &["sync"])
            .env("FETCHLOOM_CACHE", &cache)
            .env("FETCHLOOM_TEST_UNPACKED_EARLY", most)
            .output()?;
        ok(&again)?;
        assert_eq!(
            (a_server.requests().len(), b_server.requests().len()),
            asked,
            "{most}"
        );
        for (name, files) in [("a", &a_files), ("b", &b_files)] {
            for (path, bytes) in files {
                assert_eq!(&fs::read(clone.join("data").join(name).join(path))?, bytes);
            }
        }
    }
    Ok(())
}
