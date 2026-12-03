use std::fs;

use super::*;

#[cfg(target_os = "linux")]
#[test]
fn parallel_scans_do_not_retain_one_descriptor_per_folder() {
    const CHILD: &str = "FETCHLOOM_TEST_SCAN_DESCRIPTOR_LIMIT";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "cli::sync::disk::tests::parallel_scans_do_not_retain_one_descriptor_per_folder",
                "--test-threads=1",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let old = rustix::process::getrlimit(rustix::process::Resource::Nofile);
    rustix::process::setrlimit(
        rustix::process::Resource::Nofile,
        rustix::process::Rlimit {
            current: Some(64),
            maximum: old.maximum,
        },
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    for index in 0..512 {
        let folder = dir.path().join(format!("data/folder-{index}"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("x"), b"data").unwrap();
    }
    for walk in [at::walk, walk_by_paths] {
        let found = scan_with(
            dir.path(),
            &Folders::data("data"),
            None,
            Threads::default(),
            &Stop::default(),
            walk,
        )
        .unwrap()
        .found;
        assert_eq!(found.len(), 512);
    }
}

#[test]
fn scan_thread_limits_preserve_files_and_staging_names() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for index in 0..512 {
        let path = root.join(format!("data/folder-{}/file-{index}", index / 64));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, index.to_string()).unwrap();
    }
    fs::write(
        root.join("data/.fetchloom-0123456789abcdef.copy"),
        b"partial",
    )
    .unwrap();
    fs::create_dir(root.join("outside")).unwrap();
    fs::write(root.join("outside/foreign"), b"outside").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("outside"), root.join("data/linked")).unwrap();
        std::os::unix::fs::symlink(root.join("outside/foreign"), root.join("data/linked-file"))
            .unwrap();
    }
    let serial = Threads::read(&|_| Some("1".into())).unwrap();
    let expected = scan(root, &Folders::data("data"), None, serial, &Stop::default()).unwrap();
    assert_eq!(expected.found.len(), 513);
    assert_eq!(
        expected.temporaries,
        ["data/.fetchloom-0123456789abcdef.copy"]
    );
    for count in ["1", "8"] {
        let threads = Threads::read(&|_| Some(count.into())).unwrap();
        let actual = scan(
            root,
            &Folders::data("data"),
            None,
            threads,
            &Stop::default(),
        )
        .unwrap();
        assert_eq!(actual, expected);
        assert_eq!(
            scan(
                root,
                &Folders::data("absent"),
                None,
                threads,
                &Stop::default()
            )
            .unwrap(),
            Scanned::default()
        );
    }
}

/// a data folder of every kind of entry a walk meets. it has files in batches past 512 and 4,096
/// and across more than 8 folders, links to a folder and to a file, a fifo, staged copies at three
/// depths, two names beyond utf-8 that show as one path, a read-only file with another name and
/// one alone, empty and unreadable folders, outputs beside the data folder, and a data folder
/// that is a link.
#[cfg(target_os = "linux")]
fn every_kind_of_entry(root: &Path) {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    for index in 0..5_000 {
        let path = root.join(format!("data/big/{index:05}.bin"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, index.to_string()).unwrap();
    }
    for index in 0..40 {
        let path = root.join(format!("data/many/f{index:02}/g/x.csv"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "x").unwrap();
    }
    for staged in [
        "data/.fetchloom-0123456789abcdef.copy",
        "data/many/f03/.fetchloom-00000000000000aa.copy",
        "data/many/f07/g/.fetchloom-ffffffffffffffff.copy",
    ] {
        fs::write(root.join(staged), "partial").unwrap();
    }
    let read_only = root.join("data/many/f01/g/x.csv");
    fs::set_permissions(&read_only, fs::Permissions::from_mode(0o444)).unwrap();
    fs::hard_link(&read_only, root.join("data/many/f01/g/y.csv")).unwrap();
    fs::write(root.join("data/many/f02/alone.csv"), "1").unwrap();
    fs::set_permissions(
        root.join("data/many/f02/alone.csv"),
        fs::Permissions::from_mode(0o400),
    )
    .unwrap();
    fs::create_dir_all(root.join("data/empty")).unwrap();
    fs::create_dir_all(root.join("outside")).unwrap();
    fs::write(root.join("outside/foreign"), "outside").unwrap();
    std::os::unix::fs::symlink(root.join("outside"), root.join("data/linked")).unwrap();
    std::os::unix::fs::symlink(root.join("outside/foreign"), root.join("data/linked-file"))
        .unwrap();
    rustix::fs::mknodat(
        rustix::fs::CWD,
        root.join("data/pipe"),
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .unwrap();
    let odd = std::ffi::OsStr::from_bytes(b"data/odd-\xff.bin");
    fs::write(root.join(odd), "odd").unwrap();
    // a second name not utf-8 that shows as the same path, with another size
    let shares = std::ffi::OsStr::from_bytes(b"data/odd-\xfe.bin");
    fs::write(root.join(shares), "odd too").unwrap();
    let closed = root.join("data/closed");
    fs::create_dir_all(closed.join("inner")).unwrap();
    fs::write(closed.join("inner/hidden.bin"), "h").unwrap();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    fs::create_dir_all(root.join("results/run")).unwrap();
    fs::write(root.join("results/run/out.csv"), "o").unwrap();
    std::os::unix::fs::symlink(root.join("data"), root.join("linked-data")).unwrap();
}

/// a walk whose first folder holds many files by itself has helpers join once that folder is
/// listed, to look at its files, and finds what a walk by paths finds.
#[cfg(target_os = "linux")]
#[test]
fn helpers_join_a_walk_at_its_first_large_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let flat = root.join("data/flat");
    fs::create_dir_all(&flat).unwrap();
    for index in 0..1_001 {
        fs::write(flat.join(format!("{index:04}.bin")), "x").unwrap();
    }
    let threads = Threads::read(&|_| Some("8".into())).unwrap();
    let stop = Stop::default();
    let folders = Folders::data("data");
    let by_paths = scan_with(root, &folders, None, threads, &stop, walk_by_paths).unwrap();
    let counting = crate::threads::refuse_after(usize::MAX);
    let walked = scan(root, &folders, None, threads, &stop).unwrap();
    let started = usize::MAX - crate::threads::spawns_left().unwrap();
    drop(counting);
    assert_eq!(walked, by_paths);
    let cores = crate::threads::available_parallelism().map_or(1, std::num::NonZero::get);
    assert_eq!(started > 0, cores > 1, "{started} helpers on {cores} cores");
}

/// a walk of each folder in its parent finds what a walk by whole paths finds, in the same order,
/// over [`every_kind_of_entry`]. this holds for the data folder with outputs beside it, through a
/// link, for one that is absent and within folders, on one thread or more, and with helpers the
/// system refuses. a stop ends either walk.
#[cfg(target_os = "linux")]
#[test]
fn a_walk_in_each_open_folder_finds_what_a_walk_by_paths_finds() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    every_kind_of_entry(root);
    let closed = root.join("data/closed");
    let outputs = Folders {
        data_dir: "data".to_owned(),
        outputs: vec!["results/run".to_owned()],
    };
    let within = ["data/many".to_owned(), "data/big".to_owned()];
    for count in ["1", "2", "8"] {
        let threads = Threads::read(&|_| Some(count.into())).unwrap();
        for (folders, within) in [
            (Folders::data("data"), None),
            (outputs.clone(), None),
            (Folders::data("linked-data"), None),
            (Folders::data("absent"), None),
            (Folders::data("data"), Some(&within[..])),
        ] {
            let case = format!("{count} threads, {folders:?}, {within:?}");
            let stop = Stop::default();
            let by_paths = scan_with(root, &folders, within, threads, &stop, walk_by_paths);
            let by_paths = by_paths.unwrap();
            let walked = scan(root, &folders, within, threads, &stop);
            assert_eq!(walked.unwrap(), by_paths, "{case}");
            // helpers the system refuses leave their work to the walk itself
            for started in [0, 1] {
                let _refusing = crate::threads::refuse_after(started);
                let walked = scan(root, &folders, within, threads, &stop);
                assert_eq!(
                    walked.unwrap(),
                    by_paths,
                    "{case}, {started} helpers started"
                );
            }
        }
    }
    let whole = scan(
        root,
        &Folders::data("data"),
        None,
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    assert!(whole.found.contains_key("data/big/04999.bin"));
    assert!(whole.found.contains_key("data/odd-\u{fffd}.bin"));
    assert_eq!(whole.temporaries.len(), 3);
    assert_eq!(whole.entries.get("data/pipe"), Some(&Entry::Special));
    assert_eq!(whole.entries.get("data/linked"), Some(&Entry::Link));
    assert_eq!(whole.entries.get("data/linked-file"), Some(&Entry::Link));
    assert!(
        whole
            .alone
            .split('\0')
            .any(|path| path == "data/many/f02/alone.csv")
    );
    assert!(
        !whole
            .alone
            .split('\0')
            .any(|path| path == "data/many/f01/g/x.csv")
    );
    assert!(!whole.writable.contains("data/many/f01/g/y.csv"));
    assert!(whole.writable.contains("data/big/00000.bin"));
    let stop = Stop::default();
    stop.ask();
    for walk in [at::walk, walk_by_paths] {
        let stopped = scan_with(
            root,
            &Folders::data("data"),
            None,
            Threads::default(),
            &stop,
            walk,
        );
        assert!(stopped.is_err());
    }
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn two_spellings_both_listed_are_two_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let composed = "caf\u{e9}";
    let decomposed = "cafe\u{301}";
    for name in [composed, decomposed] {
        fs::create_dir_all(root.join("data").join(name)).unwrap();
        fs::write(root.join("data").join(name).join("a.txt"), name).unwrap();
    }
    // apfs and hfs+ see both spellings as one name, which leaves one folder
    if fs::read_dir(root.join("data")).unwrap().count() < 2 {
        return crate::test_skips::skip(
            "distinct-names",
            "this disk takes one unicode form of `café` for the other",
        );
    }
    let mut listings = Listings::new();
    for name in [composed, decomposed] {
        let path = format!("data/{name}/a.txt");
        assert!(!spelled_otherwise(root, &path, &mut listings), "{name}");
    }
    assert!(spelled_otherwise(
        root,
        "Data/caf\u{e9}/a.txt",
        &mut listings
    ));
}

/// a project of four recorded files and one new one, its state written.
fn recorded_project(dir: &Path) -> Project {
    let project = Project::at(dir.to_path_buf());
    let root = &project.root;
    let mut state = State::default();
    for path in ["data/a/x", "data/a/y", "data/b/z", "data/c"] {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), path).unwrap();
        let placed = record(root, path, path.as_bytes(), Method::Copy);
        state.files.insert(path.to_owned(), placed);
    }
    fs::write(root.join("data/new"), b"new").unwrap();
    project.write_state(&state).unwrap();
    project
}

/// a state read on a thread of its own while the data folder is walked gives the survey a read
/// before the walk gives, and so does one whose thread the system refused.
#[test]
fn a_state_read_beside_the_walk_is_the_same_survey() {
    let dir = tempfile::tempdir().unwrap();
    let project = recorded_project(dir.path());
    let survey = |beside_from| {
        let stop = Stop::default();
        let threads = Threads::default();
        Survey::surveyed_from(
            &project,
            &Folders::data("data"),
            None,
            threads,
            &stop,
            beside_from,
            Level::Default,
        )
        .unwrap()
    };
    let before = survey(u64::MAX);
    assert_eq!(before.state.files.len(), 4);
    assert_eq!(before.disk.len(), 5);
    let counting = crate::threads::refuse_after(usize::MAX);
    let beside = survey(0);
    assert_eq!(crate::threads::spawns_left(), Some(usize::MAX - 1));
    drop(counting);
    let _refusing = crate::threads::refuse_after(0);
    let refused = survey(0);
    for survey in [beside, refused] {
        assert_eq!(survey.state.files, before.state.files);
        assert_eq!(survey.disk, before.disk);
        assert_eq!(survey.entries, before.entries);
    }
}

/// the run's cap on workers, as `FETCHLOOM_THREADS` sets it, or none.
fn capped(cap: &str) -> Threads {
    Threads::read(&|_| (!cap.is_empty()).then(|| cap.into())).unwrap()
}

/// a run kept to one worker, and a lean run, which spends memory before time, read the state on
/// their own thread, however large.
#[test]
fn one_worker_or_lean_reads_the_state_itself() {
    let dir = tempfile::tempdir().unwrap();
    let project = recorded_project(dir.path());
    for (cap, level) in [("1", Level::Default), ("", Level::Lean), ("2", Level::Lean)] {
        let _counting = crate::threads::refuse_after(usize::MAX);
        let stop = Stop::default();
        let survey = Survey::surveyed_from(
            &project,
            &Folders::data("data"),
            None,
            capped(cap),
            &stop,
            0,
            level,
        )
        .unwrap();
        assert_eq!(survey.state.files.len(), 4);
        assert_eq!(
            crate::threads::spawns_left(),
            Some(usize::MAX),
            "{cap:?} {level}"
        );
    }
}

/// a whole state is read beside the walk from its size on, with two workers or more, at the
/// default and max levels, never at lean.
#[test]
fn a_state_is_read_beside_the_walk_unless_lean_or_one_worker() {
    let from = 16 << 20;
    for (size, cap, level, read_beside) in [
        (0, "", Level::Max, false),
        (from - 1, "", Level::Default, false),
        (from, "", Level::Default, true),
        (from, "", Level::Max, true),
        (u64::MAX, "8", Level::Max, true),
        (from, "2", Level::Default, true),
        (from, "1", Level::Default, false),
        (from, "1", Level::Max, false),
        (from, "", Level::Lean, false),
        (from, "2", Level::Lean, false),
        (u64::MAX, "8", Level::Lean, false),
    ] {
        assert_eq!(
            beside(size, from, capped(cap), level),
            read_beside,
            "{size} bytes, cap {cap:?}, {level}"
        );
    }
}

fn record(root: &Path, path: &str, bytes: &[u8], method: Method) -> crate::project::state::Placed {
    crate::project::state::Placed {
        dataset: "set".to_owned(),
        sha256: crate::digest::sha256(bytes),
        method,
        look: Look::of(&fs::metadata(root.join(path)).unwrap()),
        writable: method == Method::Copy,
        checked: 0,
        adopted: false,
        output: false,
        unlinkable: false,
        racy_intact: std::sync::OnceLock::new(),
    }
}

#[test]
fn folder_order_matches_a_terminal_separator() {
    let paths = [
        "", "a", "a-", "a.", "a/", "a//", "a/b", "a0", "é", "é-", "é/", "/", "/a",
    ];
    for left in paths {
        for right in paths {
            assert_eq!(
                folder_order(left, right),
                format!("{left}/").cmp(&format!("{right}/")),
                "{left:?}, {right:?}"
            );
        }
    }
}

#[test]
fn selected_folders_keep_separator_boundaries_and_shared_paths() {
    let folders = [
        "data/a/inner",
        "data/a-",
        "data/a",
        "data/a",
        "data/z/inner",
        "data/café/child",
        "data/café-",
        "data/café",
    ]
    .map(String::from);
    let roots = outermost(&Folders::data("data"), &folders);
    assert_eq!(
        roots.iter().map(String::as_str).collect::<HashSet<_>>(),
        HashSet::from([
            "data/a",
            "data/a-",
            "data/z/inner",
            "data/café",
            "data/café-"
        ])
    );
    for (path, expected) in [
        ("data/a", true),
        ("data/a/x", true),
        ("data/a/inner/x", true),
        ("data/a-", true),
        ("data/a-/x", true),
        ("data/a--/x", false),
        ("data/ab/x", false),
        ("data/a.b/x", false),
        ("data", false),
        ("data/z", false),
        ("data/z/inner", true),
        ("data/z/inner/x", true),
        ("data/z/inner-/x", false),
        ("data/café/x", true),
        ("data/café-/x", true),
        ("data/café--/x", false),
        ("other/data/a/x", false),
        ("", false),
    ] {
        assert_eq!(inside_any(path, &roots), expected, "{path}");
    }
    let roots = outermost(
        &Folders::data("data"),
        &["data/a".into(), "data".into(), "data/a-".into()],
    );
    assert_eq!(roots, ["data"]);
    for (path, expected) in [
        ("data", true),
        ("data/a/x", true),
        ("data-", false),
        ("database/x", false),
    ] {
        assert_eq!(inside_any(path, &roots), expected, "{path}");
    }
    assert!(!inside_any(
        "data/a/x",
        &outermost(&Folders::data("data"), &[])
    ));
}

/// a first ctrl-c need not wait for the whole listing of a large or slow data folder.
#[test]
fn a_survey_ends_at_a_stop_asked_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    fs::create_dir_all(project.root.join("data/a")).unwrap();
    fs::write(project.root.join("data/a/x"), b"x").unwrap();
    let stop = Stop::default();
    stop.ask();
    let Err(error) = Survey::read(&project, &Folders::data("data"), Threads::default(), &stop)
    else {
        panic!("the survey listed the data folder after a stop");
    };
    assert_eq!(error.kind, crate::error::Kind::Interrupted);
}

/// what stands on the way down to the named folders is listed as a whole survey lists it, and
/// a link there is never followed.
#[test]
fn a_survey_within_folders_lists_and_keeps_only_them() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    let root = &project.root;
    for path in [
        "data/a/x",
        "data/a/inner/y",
        "data/a-/v",
        "data/b/z",
        "data/ab/w",
        "data/f",
    ] {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), path).unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("data/a"), root.join("data/link")).unwrap();
    let mut state = State::default();
    for path in [
        "data/a/x",
        "data/a/inner/y",
        "data/a-/v",
        "data/b/z",
        "data/ab/w",
    ] {
        let placed = record(root, path, path.as_bytes(), Method::Copy);
        state.files.insert(path.to_owned(), placed);
    }
    project.write_state(&state).unwrap();
    let sorted = |paths: Vec<&String>| {
        let mut paths: Vec<String> = paths.into_iter().cloned().collect();
        paths.sort();
        paths
    };
    let whole = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    assert_eq!(whole.disk.len(), 6);
    assert_eq!(whole.state.files.len(), 5);
    let within = [
        "data/a",
        "data/a-",
        "data/a",
        "data/a/inner",
        "data/link",
        "data/f/g",
        "data/missing",
    ]
    .map(String::from);
    let survey = Survey::read_within(
        &project,
        &Folders::data("data"),
        &within,
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    assert_eq!(
        sorted(survey.disk.keys().collect()),
        ["data/a-/v", "data/a/inner/y", "data/a/x", "data/f"]
    );
    assert_eq!(
        sorted(survey.state.files.keys().collect()),
        ["data/a-/v", "data/a/inner/y", "data/a/x"]
    );
    assert_eq!(survey.entries.get("data/a"), Some(&Entry::Folder));
    #[cfg(unix)]
    assert_eq!(survey.entries.get("data/link"), Some(&Entry::Link));
    assert!(survey.edited.is_empty());
    let all = Survey::read_within(
        &project,
        &Folders::data("data"),
        &["data/a".to_owned(), "data".to_owned()],
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    assert_eq!(all.disk, whole.disk);
    assert_eq!(all.state.files, whole.state.files);
    let none = Survey::read_within(
        &project,
        &Folders::data("data"),
        &[],
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    assert_eq!(none.disk.len(), 0);
    assert_eq!(none.state.files.len(), 0);
}

#[test]
fn racy_edits_are_hashed_and_smudged_without_distrusting_unchanged_files() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    fs::create_dir(project.root.join("data")).unwrap();
    for path in ["data/changed", "data/intact"] {
        fs::write(project.root.join(path), b"original").unwrap();
    }
    let mut survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    for path in ["data/changed", "data/intact"] {
        survey.state.files.insert(
            path.to_owned(),
            record(&project.root, path, b"original", Method::Copy),
        );
    }
    let path = project.root.join("data/changed");
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, b"modified").unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(
        Look::of(&fs::metadata(&path).unwrap()),
        survey.disk["data/changed"]
    );
    survey.hash_racy(&project.root, 0, false);
    assert_eq!(survey.edited, HashSet::from(["data/changed".to_owned()]));
    assert!(survey.needs_writing);
    survey.smudge_edited();
    assert_eq!(survey.state.files["data/changed"].look.size, u64::MAX);
    assert_eq!(survey.state.files["data/intact"].look.size, 8);
    assert_eq!(fs::read(path).unwrap(), b"modified");
}

/// a changed link that still shares its bytes is the cache's copy and any other changed file
/// is damaged; files already found edited, or of a dataset the run leaves alone, are skipped.
#[test]
fn verifying_finds_changes_that_kept_their_size_and_time() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    fs::create_dir(project.root.join("data")).unwrap();
    let placed = [
        ("copy", Method::Copy),
        ("link", Method::Hardlink),
        ("lone", Method::Hardlink),
        ("intact", Method::Copy),
        ("edited", Method::Copy),
        ("other", Method::Copy),
    ];
    for (name, _) in placed {
        fs::write(project.root.join("data").join(name), b"original").unwrap();
    }
    // the cache's own name for the link's bytes; "lone" was a link once but has only its own
    let linked = fs::hard_link(
        project.root.join("data").join("link"),
        project.root.join("object"),
    )
    .is_ok();
    let mut survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    for (name, method) in placed {
        let path = format!("data/{name}");
        let mut record = record(&project.root, &path, b"original", method);
        if name == "other" {
            "another set".clone_into(&mut record.dataset);
        }
        survey.state.files.insert(path, record);
    }
    for name in ["copy", "link", "lone", "edited", "other"] {
        let path = project.root.join("data").join(name);
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        fs::write(&path, b"Original").unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    }
    survey.edited.insert("data/edited".to_owned());

    let named = Scope::Only(std::collections::BTreeSet::from(["set".to_owned()]));
    survey.verify(&project.root, &named, None).unwrap();

    let (shared, alone): (Vec<_>, Vec<_>) = ["data/copy", "data/link", "data/lone"]
        .into_iter()
        .map(str::to_owned)
        .partition(|path| linked && path == "data/link");
    assert_eq!(survey.damaged, HashSet::from_iter(alone));
    assert_eq!(survey.elsewhere, HashSet::from_iter(shared));
    assert_eq!(survey.edited, HashSet::from(["data/edited".to_owned()]));
    fs::remove_file(project.root.join("data/intact")).unwrap();
    survey.disk.insert(
        "data/intact".to_owned(),
        survey.state.files["data/intact"].look,
    );
    assert!(
        survey.verify(&project.root, &Scope::All, None).is_err(),
        "an unreadable file stops it"
    );
}

#[test]
fn verification_reuses_intact_racy_hashes_without_hiding_unchecked_files() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    fs::create_dir(project.root.join("data")).unwrap();
    let old = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let recent = old + std::time::Duration::from_secs(4);
    let files = [
        ("racy-intact", recent),
        ("racy-edited", recent),
        ("unchecked", old),
        ("outside", old),
    ];
    let write = |name: &str, time: SystemTime, bytes: &[u8]| {
        let path = project.root.join("data").join(name);
        fs::write(&path, bytes).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    };
    for (name, time) in files {
        write(name, time, b"original");
    }
    let mut survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    for (name, _) in files {
        let path = format!("data/{name}");
        let mut placed = record(&project.root, &path, b"original", Method::Copy);
        if name == "outside" {
            "other".clone_into(&mut placed.dataset);
        }
        survey.state.files.insert(path, placed);
    }
    for (name, time) in files.into_iter().filter(|(name, _)| *name != "racy-intact") {
        write(name, time, b"modified");
        assert_eq!(
            Look::of(&fs::metadata(project.root.join("data").join(name)).unwrap()),
            survey.disk[&format!("data/{name}")]
        );
    }
    survey.hash_racy(&project.root, nanos(old) + 2_000_000_000, false);
    let checked = project.root.join("already-read");
    fs::rename(project.root.join("data/racy-intact"), &checked).unwrap();
    let scope = Scope::Only(std::collections::BTreeSet::from(["set".to_owned()]));
    let found = survey.verify(&project.root, &scope, None).unwrap();
    assert_eq!(found, HashSet::from(["data/unchecked".to_owned()]));
    assert_eq!(
        survey.edited,
        HashSet::from(["data/racy-edited".to_owned()])
    );
    assert_eq!(survey.damaged, HashSet::from(["data/unchecked".to_owned()]));
    assert!(survey.vouched.is_empty());
    fs::rename(checked, project.root.join("data/racy-intact")).unwrap();
    write("racy-intact", recent, b"modified");
    survey.damaged.insert("data/racy-intact".to_owned());
    assert_eq!(
        survey.verify(&project.root, &scope, None).unwrap(),
        HashSet::from(["data/racy-intact".to_owned(), "data/unchecked".to_owned()])
    );
}

#[test]
fn a_data_folder_on_another_device_allows_for_a_coarser_clock() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    fs::create_dir(project.root.join("data")).unwrap();
    let path = "data/table.csv";
    fs::write(project.root.join(path), b"original").unwrap();
    let mut survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    fs::write(project.root.join(path), b"modified").unwrap();
    let second = 1_000_000_000;
    let placed = 1_700_000_010 * second;
    let fine = placed + 345_678_901;
    // (the time the file keeps, when the state was written after it, on another device, hashed)
    let cases = [
        // fat cuts times down to two seconds: a file placed at 10.3 s and edited at 11 s keeps
        // 10 s, while a state on a finer clock was written at 10.5 s. one clock dating both
        // would show the edit as no older than the state
        (placed, second / 2, false, false),
        (placed, second / 2, true, true),
        // one clock may trail the other by a tick
        (placed, 2 * second + second / 100, true, true),
        // a time off the hundredths came from a finer clock, so only its tick is in doubt
        (fine, second / 2, true, false),
        (fine, second / 100, true, true),
    ];
    for (modified, later, other_device, hashed) in cases {
        let original = record(&project.root, path, b"original", Method::Copy);
        let look = Look {
            modified,
            ..original.look
        };
        survey.disk.insert(path.to_owned(), look);
        let recorded = crate::project::state::Placed { look, ..original };
        survey.state.files.insert(path.to_owned(), recorded);
        survey.edited.clear();
        survey.hash_racy(&project.root, modified + later, other_device);
        let case = (modified - placed, later, other_device);
        assert_eq!(survey.edited.contains(path), hashed, "{case:?}");
    }
}

#[test]
fn only_folders_on_different_devices_are_apart() {
    let dir = tempfile::tempdir().unwrap();
    let (data, own) = (dir.path().join("data"), dir.path().join(".fetchloom"));
    fs::create_dir(&data).unwrap();
    fs::create_dir(&own).unwrap();
    assert!(!apart(&data, &own));
    assert!(apart(&dir.path().join("missing"), &own));
    #[cfg(target_os = "linux")]
    assert!(apart(Path::new("/proc"), &own));
}

#[test]
fn change_marks_hash_old_links_and_refresh_their_listing_metadata() {
    use crate::test_support::{hardlinks, store};

    let dir = tempfile::tempdir().unwrap();
    if !hardlinks(dir.path()) {
        return crate::test_skips::skip("hardlinks", "this disk makes no hardlinks");
    }
    let project = Project::at(dir.path().to_path_buf());
    fs::create_dir(project.root.join("data")).unwrap();
    let cache = Cache::open(project.root.join("cache")).unwrap();
    let good = store(&cache, b"intact");
    let bad = store(&cache, b"before");
    for (name, stored) in [("intact", &good), ("changed", &bad)] {
        let object = cache.object_path(&stored.digest);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&object, fs::Permissions::from_mode(0o644)).unwrap();
        }
        #[cfg(not(unix))]
        {
            let mut permissions = fs::metadata(&object).unwrap().permissions();
            #[expect(
                clippy::permissions_set_readonly_false,
                reason = "the test edits a cached object as a writable hardlink would"
            )]
            permissions.set_readonly(false);
            fs::set_permissions(&object, permissions).unwrap();
        }
        fs::File::options()
            .write(true)
            .open(&object)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000))
            .unwrap();
        fs::hard_link(object, project.root.join("data").join(name)).unwrap();
    }
    let mut survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    survey.state.files.insert(
        "data/intact".to_owned(),
        record(&project.root, "data/intact", b"intact", Method::Hardlink),
    );
    survey.state.files.insert(
        "data/changed".to_owned(),
        record(&project.root, "data/changed", b"before", Method::Hardlink),
    );
    fs::write(
        cache.object_path(&bad.digest),
        b"changed through another link",
    )
    .unwrap();
    cache.mark_changed(&good.digest).unwrap();
    cache.mark_changed(&bad.digest).unwrap();
    assert_eq!(survey.doubted(&project.root, &cache).unwrap().len(), 2);
    survey.check_doubted(&project.root, &cache).unwrap();
    assert_eq!(survey.elsewhere, HashSet::from(["data/changed".to_owned()]));
    assert_eq!(survey.vouched, HashSet::from(["data/intact".to_owned()]));
    assert_eq!(
        fs::read(project.root.join("data/changed")).unwrap(),
        b"changed through another link"
    );
}

/// a hardlink replaced by a file of its own that kept the recorded size and time shares
/// nothing with the cache, so hashing after a change mark finds it damaged.
#[test]
fn a_changed_file_that_is_no_longer_a_link_is_damaged_not_changed_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    fs::create_dir(project.root.join("data")).unwrap();
    fs::write(project.root.join("data/file"), b"other").unwrap();
    let cache = Cache::open(project.root.join("cache")).unwrap();
    let mut survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    let placed = record(&project.root, "data/file", b"bytes", Method::Hardlink);
    cache.mark_changed(&placed.sha256).unwrap();
    survey.state.files.insert("data/file".to_owned(), placed);

    survey.check_doubted(&project.root, &cache).unwrap();

    assert_eq!(survey.damaged, HashSet::from(["data/file".to_owned()]));
    assert!(survey.elsewhere.is_empty());
}

/// a mark records the changed link's own copy, so other projects linking that copy check it.
#[test]
fn a_changed_shared_link_the_cache_lost_is_marked_for_the_other_projects() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    fs::create_dir(project.root.join("data")).unwrap();
    let file = project.root.join("data/file");
    fs::write(&file, b"other").unwrap();
    if fs::hard_link(&file, project.root.join("another project's link")).is_err() {
        return crate::test_skips::skip("hardlinks", "this disk makes no hardlinks");
    }
    let cache = Cache::open(project.root.join("cache")).unwrap();
    let mut survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    let placed = record(&project.root, "data/file", b"bytes", Method::Hardlink);
    let digest = placed.sha256;
    survey.state.files.insert("data/file".to_owned(), placed);
    survey.elsewhere.insert("data/file".to_owned());

    audit(&project, &survey, &cache).unwrap();

    let copy = crate::cache::Identity::of(&file).unwrap();
    assert!(cache.marks().unwrap()[&digest].copies.contains(&copy));
}

#[test]
fn an_unreadable_doubted_link_is_not_silently_vouched_for() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    fs::create_dir(project.root.join("data")).unwrap();
    fs::write(project.root.join("data/file"), b"bytes").unwrap();
    let cache = Cache::open(project.root.join("cache")).unwrap();
    let mut survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    let mut placed = record(&project.root, "data/file", b"bytes", Method::Hardlink);
    placed.look.modified = 0;
    survey.disk.insert("data/file".to_owned(), placed.look);
    cache.mark_changed(&placed.sha256).unwrap();
    survey.state.files.insert("data/file".to_owned(), placed);
    fs::remove_file(project.root.join("data/file")).unwrap();
    let error = survey.check_doubted(&project.root, &cache).unwrap_err();
    assert_eq!(error.kind, crate::error::Kind::LocalIo);
    assert!(error.message.contains("data/file"));
    assert_eq!(survey.vouched.len(), 0);
    assert_eq!(survey.elsewhere.len(), 0);
}

#[test]
fn a_mark_whose_time_a_coarse_clock_cut_down_still_doubts_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    fs::create_dir(project.root.join("data")).unwrap();
    fs::write(project.root.join("data/file"), b"bytes").unwrap();
    let cache = Cache::open(project.root.join("cache")).unwrap();
    let mut survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    let mut placed = record(&project.root, "data/file", b"bytes", Method::Hardlink);
    placed.look.modified = 0;
    placed.checked = 1_700_000_000_500_000_000;
    survey.disk.insert("data/file".to_owned(), placed.look);
    cache.mark_changed(&placed.sha256).unwrap();
    let mark = project
        .root
        .join("cache")
        .join("changed")
        .join(placed.sha256.hex());
    survey.state.files.insert("data/file".to_owned(), placed);
    for (seconds, doubted) in [(1_700_000_000, true), (1_699_999_997, false)] {
        fs::File::options()
            .write(true)
            .open(&mark)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds))
            .unwrap();
        assert_eq!(
            survey.doubted(&project.root, &cache).unwrap().len(),
            usize::from(doubted),
            "{seconds}"
        );
    }
}

/// a changed link is damage while it is the cache's copy, or the old copy a mark records after
/// a repair; a file the project put at the link's name is its own edit, which needs no hash.
#[test]
fn a_changed_link_that_is_the_cached_copy_is_doubted_and_found_damaged() {
    use crate::test_support::{hardlinks, rewrite, seal, store};

    let dir = tempfile::tempdir().unwrap();
    if !hardlinks(dir.path()) {
        return crate::test_skips::skip("hardlinks", "this disk makes no hardlinks");
    }
    let project = Project::at(dir.path().to_path_buf());
    fs::create_dir(project.root.join("data")).unwrap();
    let cache = Cache::open(project.root.join("cache")).unwrap();
    let stored = store(&cache, b"good");
    let object = cache.object_path(&stored.digest);
    for name in ["mine", "theirs", "replaced"] {
        fs::hard_link(&object, project.root.join("data").join(name)).unwrap();
    }
    let records: Vec<_> = ["mine", "theirs", "replaced"]
        .iter()
        .map(|name| {
            let path = format!("data/{name}");
            let placed = record(&project.root, &path, b"good", Method::Hardlink);
            (path, placed)
        })
        .collect();
    let replaced = project.root.join("data/replaced");
    fs::remove_file(&replaced).unwrap();
    fs::write(&replaced, b"a file of its own").unwrap();
    rewrite(
        &project.root.join("data/mine"),
        b"good, edited through a link",
    );
    seal(&object);
    let surveyed = || {
        let mut survey = Survey::read(
            &project,
            &Folders::data("data"),
            Threads::default(),
            &Stop::default(),
        )
        .unwrap();
        survey.state.files.extend(records.iter().cloned());
        // as reading a state that records them does, so windows reads the links as they are
        survey.look_through_links(&project.root);
        survey
    };

    let mut survey = surveyed();
    assert_eq!(
        survey.doubted(&project.root, &cache).unwrap(),
        ["data/mine", "data/theirs"]
    );
    survey.check_doubted(&project.root, &cache).unwrap();
    assert_eq!(
        survey.elsewhere,
        HashSet::from(["data/mine".to_owned(), "data/theirs".to_owned()])
    );

    assert!(!cache.verify(&stored.digest).unwrap());
    assert!(store(&cache, b"good").new);
    fs::remove_file(project.root.join("data/mine")).unwrap();
    fs::hard_link(&object, project.root.join("data/mine")).unwrap();
    let mut survey = surveyed();
    survey.state.files.get_mut("data/mine").unwrap().look =
        Look::of(&fs::metadata(project.root.join("data/mine")).unwrap());
    assert_eq!(
        survey.doubted(&project.root, &cache).unwrap(),
        ["data/theirs"]
    );
    survey.check_doubted(&project.root, &cache).unwrap();
    assert_eq!(survey.elsewhere, HashSet::from(["data/theirs".to_owned()]));
}

/// the records of a project's files, by path.
#[cfg(windows)]
type Records = Vec<(String, crate::project::state::Placed)>;

/// a project of hardlinks of every kind the look through links tells apart, with their records:
/// two links to one cached object, one edited through another name; a lone read-only link whose
/// other name went; a writable link with another name outside the data folder.
#[cfg(windows)]
fn linked_project() -> Option<(tempfile::TempDir, Project, Records)> {
    use crate::test_support::{hardlinks, rewrite, seal, store};

    let dir = tempfile::tempdir().unwrap();
    if !hardlinks(dir.path()) {
        crate::test_skips::skip("hardlinks", "this disk makes no hardlinks");
        return None;
    }
    let project = Project::at(dir.path().to_path_buf());
    let data = project.root.join("data");
    fs::create_dir_all(data.join("deeper")).unwrap();
    let cache = Cache::open(project.root.join("cache")).unwrap();
    let object = cache.object_path(&store(&cache, b"good").digest);
    for name in ["edited", "deeper/kept"] {
        fs::hard_link(&object, data.join(name)).unwrap();
    }
    let gone = project.root.join("gone");
    fs::write(&gone, b"lone").unwrap();
    fs::hard_link(&gone, data.join("lone")).unwrap();
    fs::remove_file(&gone).unwrap();
    seal(&data.join("lone"));
    let open = project.root.join("open");
    fs::write(&open, b"writable").unwrap();
    fs::hard_link(&open, data.join("writable")).unwrap();
    let records: Vec<_> = ["edited", "deeper/kept", "lone", "writable"]
        .iter()
        .map(|name| {
            let path = format!("data/{name}");
            let bytes = fs::read(project.root.join(&path)).unwrap();
            let placed = record(&project.root, &path, &bytes, Method::Hardlink);
            (path, placed)
        })
        .collect();
    rewrite(&data.join("edited"), b"good, edited through a link");
    seal(&object);
    Some((dir, project, records))
}

/// the survey of `project` with `records` as its state's files.
#[cfg(windows)]
fn surveyed(project: &Project, records: &[(String, crate::project::state::Placed)]) -> Survey {
    let mut survey = Survey::read(
        project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    survey.state.files.extend(records.iter().cloned());
    survey
}

/// the look through links as it was before it asked each hardlink once: std's `metadata`, then a
/// second information call for the name count. the oracle the one-call look is held to.
#[cfg(windows)]
fn looked_with_two_calls(survey: &mut Survey, root: &Path) {
    use crate::volume::win32::FILE_FLAG_BACKUP_SEMANTICS;
    use std::os::windows::fs::OpenOptionsExt;
    for (path, placed) in &survey.state.files {
        if placed.method != Method::Hardlink {
            continue;
        }
        let Some(seen) = survey.disk.get_mut(path) else {
            continue;
        };
        let Ok(file) = fs::OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(native(root, path))
        else {
            continue;
        };
        let Ok(metadata) = file.metadata() else {
            continue;
        };
        *seen = Look::of(&metadata);
        if metadata.permissions().readonly() {
            survey.writable.remove(path);
        } else {
            survey.writable.insert(path.clone());
        }
        let handle = winapi_util::Handle::from_file(file);
        if winapi_util::file::information(&handle)
            .is_ok_and(|information| information.number_of_links() == 1)
        {
            push_alone(&mut survey.alone, path);
        }
    }
}

/// the look with one information call a hardlink finds what the two-call look it replaced finds:
/// each link as it is, an edit through another name included, its read-only flag, and only the
/// links left with no other name, a link a program holds open sharing nothing included.
#[cfg(windows)]
#[test]
fn the_look_with_one_call_finds_what_the_look_with_two_finds() {
    let Some((_dir, project, records)) = linked_project() else {
        return;
    };
    let held = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(project.root.join("data/writable"))
            .unwrap()
    };
    let mut two = surveyed(&project, &records);
    looked_with_two_calls(&mut two, &project.root);
    let mut one = surveyed(&project, &records);
    one.look_through_links(&project.root);
    drop(held);
    assert_eq!(one.disk, two.disk);
    assert_eq!(one.writable, two.writable);
    assert_eq!(one.alone, two.alone);
    let now = |path: &str| Look::of(&fs::metadata(project.root.join(path)).unwrap());
    assert_eq!(one.disk["data/deeper/kept"], now("data/deeper/kept"));
    assert_eq!(one.disk["data/deeper/kept"].size, 27);
    assert_eq!(one.alone, "data/lone\0");
    assert!(one.writable.contains("data/writable"));
    assert!(!one.writable.contains("data/deeper/kept"));
}

/// the survey of `project` with `records` as its state's files, over a listing whose looks are all
/// 0 and whose read-only flags for `data/lone` and `data/writable` are the other way round.
#[cfg(windows)]
fn listed_wrongly(
    project: &Project,
    records: &[(String, crate::project::state::Placed)],
) -> Survey {
    let mut survey = surveyed(project, records);
    for seen in survey.disk.values_mut() {
        *seen = Look {
            size: 0,
            modified: 0,
        };
    }
    survey.writable.insert("data/lone".to_owned());
    survey.writable.remove("data/writable");
    survey
}

/// where the one information call fails, the look takes each link's look and read-only flag from
/// std's `metadata`, as the look with two calls takes them, and counts it as having another name:
/// over a listing whose looks and flags are all wrong, every one is put right.
#[cfg(windows)]
#[test]
fn the_look_with_one_call_takes_metadata_where_its_call_fails() {
    let Some((_dir, project, records)) = linked_project() else {
        return;
    };
    let mut two = listed_wrongly(&project, &records);
    looked_with_two_calls(&mut two, &project.root);
    let mut one = listed_wrongly(&project, &records);
    one.look_through_links_asking(
        &project.root,
        |_| Err(std::io::Error::other("no information")),
        fs::File::metadata,
    );
    assert_eq!(one.disk, two.disk);
    assert_eq!(one.writable, two.writable);
    assert_eq!(two.alone, "data/lone\0");
    assert_eq!(one.alone, "");
    let now = |path: &str| Look::of(&fs::metadata(project.root.join(path)).unwrap());
    assert_eq!(one.disk["data/edited"], now("data/edited"));
    assert!(one.writable.contains("data/writable"));
    assert!(!one.writable.contains("data/lone"));
}

/// a reparse point's look and read-only flag come from std's `metadata`, as the look with two
/// calls takes them, whatever the one call says. its name count comes from that call. told a
/// size, a time and a flag that are all wrong, the look keeps none of them.
#[cfg(windows)]
#[test]
fn the_look_with_one_call_asks_std_of_a_reparse_point() {
    use crate::volume::win32::{FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT};
    let Some((_dir, project, records)) = linked_project() else {
        return;
    };
    let mut two = surveyed(&project, &records);
    looked_with_two_calls(&mut two, &project.root);
    let mut one = surveyed(&project, &records);
    one.look_through_links_asking(
        &project.root,
        |handle| {
            Facts::of(handle).map(|facts| Facts {
                size: facts.size + 1,
                written: facts.written.map(|steps| steps + 10_000_000),
                attributes: (facts.attributes ^ u64::from(FILE_ATTRIBUTE_READONLY))
                    | u64::from(FILE_ATTRIBUTE_REPARSE_POINT),
                ..facts
            })
        },
        fs::File::metadata,
    );
    assert_eq!(one.disk, two.disk);
    assert_eq!(one.writable, two.writable);
    assert_eq!(one.alone, two.alone);
    assert_eq!(one.alone, "data/lone\0");
}

/// where std's `metadata` fails, for a reparse point whose tag it cannot read or a file whose one
/// call failed too, the look keeps the listing's look and flag and counts the file as having
/// another name, as the look with two calls leaves a file whose `metadata` fails. each survey is
/// held against its own listing, which opening a link through its name can refresh.
#[cfg(windows)]
#[test]
fn the_look_with_one_call_keeps_the_listing_where_metadata_fails() {
    use crate::volume::win32::FILE_ATTRIBUTE_REPARSE_POINT;
    fn unchanged(
        project: &Project,
        records: &[(String, crate::project::state::Placed)],
        ask: impl Fn(&winapi_util::Handle) -> std::io::Result<Facts>,
    ) {
        let mut one = listed_wrongly(project, records);
        let (disk, writable) = (one.disk.clone(), one.writable.clone());
        one.look_through_links_asking(&project.root, ask, |_| Err(std::io::Error::other("no tag")));
        assert_eq!(one.disk, disk);
        assert_eq!(one.writable, writable);
        assert_eq!(one.alone, "");
    }
    let Some((_dir, project, records)) = linked_project() else {
        return;
    };
    unchanged(&project, &records, |handle| {
        Facts::of(handle).map(|facts| Facts {
            attributes: facts.attributes | u64::from(FILE_ATTRIBUTE_REPARSE_POINT),
            ..facts
        })
    });
    unchanged(&project, &records, |_| {
        Err(std::io::Error::other("no information"))
    });
}

/// the look with one information call through ten thousand hardlinks keeps each file's look, flag
/// and name count as the look with two keeps them: every seventh file edited through its other
/// link, every eleventh writable, every thirteenth alone, with times from 1957 to 2286.
#[cfg(windows)]
#[test]
#[ignore = "slow: ten thousand hardlinks"]
fn the_look_with_one_call_through_ten_thousand_links_finds_what_two_calls_find() {
    use crate::test_support::{hardlinks, rewrite, seal};
    use std::time::{Duration, UNIX_EPOCH};

    const FILES: u64 = 10_000;
    const EDIT: &[u8] = b"edited through another link";
    let dir = tempfile::tempdir().unwrap();
    if !hardlinks(dir.path()) {
        return crate::test_skips::skip("hardlinks", "this disk makes no hardlinks");
    }
    let project = Project::at(dir.path().to_path_buf());
    let others = project.root.join("others");
    fs::create_dir_all(&others).unwrap();
    let path_of = |index: u64| format!("data/d{:03}/f{index:05}", index / 100);
    let mut records = Vec::new();
    let mut edited = Vec::new();
    for index in 0..FILES {
        let path = path_of(index);
        let file = project.root.join(&path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let other = others.join(index.to_string());
        let bytes = format!("file {index}").into_bytes();
        fs::write(&other, &bytes).unwrap();
        let time =
            UNIX_EPOCH + Duration::from_secs(index * 997_331) - Duration::from_secs(400_000_000);
        fs::File::options()
            .write(true)
            .open(&other)
            .unwrap()
            .set_modified(time)
            .unwrap();
        fs::hard_link(&other, &file).unwrap();
        if index % 13 == 0 {
            fs::remove_file(&other).unwrap();
        }
        if index % 11 != 0 {
            seal(&file);
        }
        records.push((
            path.clone(),
            record(&project.root, &path, &bytes, Method::Hardlink),
        ));
        if index % 7 == 0 && index % 13 != 0 {
            edited.push((index, other));
        }
    }
    for (index, other) in &edited {
        rewrite(other, EDIT);
        if index % 11 != 0 {
            seal(other);
        }
    }
    let mut two = surveyed(&project, &records);
    looked_with_two_calls(&mut two, &project.root);
    let mut one = surveyed(&project, &records);
    one.look_through_links(&project.root);
    assert_eq!(one.disk.len() as u64, FILES);
    assert_eq!(one.disk, two.disk);
    assert_eq!(one.writable, two.writable);
    assert_eq!(one.alone, two.alone);
    let alone: String = (0..FILES)
        .filter(|index| index % 13 == 0)
        .map(|index| path_of(index) + "\0")
        .collect();
    assert_eq!(one.alone, alone);
    let writable: Vec<String> = (0..FILES)
        .filter(|index| index % 11 == 0)
        .map(path_of)
        .collect();
    assert_eq!(one.writable.len(), writable.len());
    assert!(writable.iter().all(|path| one.writable.contains(path)));
    for (index, _) in &edited {
        assert_eq!(one.disk[&path_of(*index)].size, EDIT.len() as u64);
    }
}

/// a windows file time reads as the nanoseconds since 1970 std's `modified` gives, a time
/// before 1970 or none as 0.
#[cfg(windows)]
#[test]
fn a_file_time_reads_as_std_reads_it() {
    use std::time::{Duration, UNIX_EPOCH};

    assert_eq!(since_1970(None), 0);
    assert_eq!(since_1970(Some(0)), 0);
    // std reads a time's 64 bits as signed: past 2^63 steps it lies before 1601, so before 1970
    assert_eq!(since_1970(Some(u64::MAX)), 0);
    let steps_to_1970 = 116_444_736_000_000_000_u64;
    assert_eq!(since_1970(Some(steps_to_1970 - 1)), 0);
    assert_eq!(since_1970(Some(steps_to_1970)), 0);
    assert_eq!(since_1970(Some(steps_to_1970 + 1)), 100);
    // nanoseconds past u64's most saturate, as `units::nanos` does
    assert_eq!(since_1970(Some(i64::MAX.cast_unsigned())), u64::MAX);
    let dir = tempfile::tempdir().unwrap();
    // the look reads a time only through a hardlink, and fat and exfat, which make none, keep no
    // time before 1980 or finer than 10 ms
    if !crate::test_support::hardlinks(dir.path()) {
        return crate::test_skips::skip("hardlinks", "this disk makes no hardlinks");
    }
    let path = dir.path().join("dated");
    fs::write(&path, b"x").unwrap();
    for (time, nanos) in [
        (UNIX_EPOCH - Duration::from_hours(24), 0),
        (UNIX_EPOCH, 0),
        (UNIX_EPOCH + Duration::from_nanos(100), 100),
        (
            UNIX_EPOCH + Duration::new(1_700_000_000, 123_456_700),
            1_700_000_000_123_456_700,
        ),
        (
            UNIX_EPOCH + Duration::from_hours(4_645_896),
            16_725_225_600_000_000_000,
        ),
    ] {
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(time)
            .unwrap();
        let information =
            winapi_util::file::information(winapi_util::Handle::from_path_any(&path).unwrap())
                .unwrap();
        let modified = since_1970(information.last_write_time());
        assert_eq!(modified, nanos, "{time:?}");
        assert_eq!(modified, Look::of(&fs::metadata(&path).unwrap()).modified);
    }
}

/// a repair replaces a changed object. its mark must still reach a link to the old copy that
/// was checked before the change was found, while a link to the new copy stays trusted.
#[test]
fn a_repair_doubts_links_to_the_old_copy_alone() {
    use crate::test_support::{hardlinks, seal, store};

    let dir = tempfile::tempdir().unwrap();
    if !hardlinks(dir.path()) {
        return crate::test_skips::skip("hardlinks", "this disk makes no hardlinks");
    }
    let project = Project::at(dir.path().to_path_buf());
    fs::create_dir(project.root.join("data")).unwrap();
    let cache = Cache::open(project.root.join("cache")).unwrap();
    let stored = store(&cache, b"good");
    let object = cache.object_path(&stored.digest);
    let long_ago = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
    let mut permissions = fs::metadata(&object).unwrap().permissions();
    #[expect(
        clippy::permissions_set_readonly_false,
        reason = "the test edits a cached object as a writable hardlink would"
    )]
    permissions.set_readonly(false);
    fs::set_permissions(&object, permissions).unwrap();
    let set_time = || {
        fs::File::options()
            .write(true)
            .open(&object)
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
    };
    set_time();
    fs::hard_link(&object, project.root.join("data/old")).unwrap();
    let mut old = record(&project.root, "data/old", b"good", Method::Hardlink);
    // the scan of the sync that repairs, and the last check of the old link, come first
    let checked = nanos(SystemTime::now());
    old.checked = checked;
    // the old copy changes keeping its size and time, then a fresh download replaces it
    fs::write(&object, b"evil").unwrap();
    set_time();
    seal(&object);
    assert!(store(&cache, b"good").new);
    fs::hard_link(&object, project.root.join("data/new")).unwrap();
    let mut new = record(&project.root, "data/new", b"good", Method::Hardlink);
    new.checked = checked;
    let mut survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    survey.state.files.insert("data/old".to_owned(), old);
    survey.state.files.insert("data/new".to_owned(), new);
    assert_eq!(survey.doubted(&project.root, &cache).unwrap(), ["data/old"]);

    // a coarse clock can give the old copy the very time of the new one; only the file
    // itself says which copy a link names
    let old_path = project.root.join("data/old");
    let replaced = fs::metadata(&object).unwrap().modified().unwrap();
    let mut permissions = fs::metadata(&old_path).unwrap().permissions();
    #[expect(
        clippy::permissions_set_readonly_false,
        reason = "the test retimes the old copy, which its seal made read-only"
    )]
    permissions.set_readonly(false);
    fs::set_permissions(&old_path, permissions.clone()).unwrap();
    fs::File::options()
        .write(true)
        .open(&old_path)
        .unwrap()
        .set_modified(replaced)
        .unwrap();
    permissions.set_readonly(true);
    fs::set_permissions(&old_path, permissions).unwrap();
    let mut old = record(&project.root, "data/old", b"good", Method::Hardlink);
    old.checked = checked;
    let mut survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    let new = record(&project.root, "data/new", b"good", Method::Hardlink);
    assert_eq!(old.look.modified, new.look.modified);
    survey.state.files.insert("data/old".to_owned(), old);
    survey.state.files.insert(
        "data/new".to_owned(),
        crate::project::state::Placed { checked, ..new },
    );
    assert_eq!(survey.doubted(&project.root, &cache).unwrap(), ["data/old"]);
}

// runs where the disk ignores case, as windows and macos disks do by default
#[test]
fn alias_retargeting_carries_edits_and_the_original_listed_spelling() {
    use crate::project::lock::LockedFile;

    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    fs::create_dir(project.root.join("data")).unwrap();
    fs::write(project.root.join("data/A.txt"), b"a").unwrap();
    if !project.root.join("data/a.txt").is_file() {
        return crate::test_skips::skip("aliases", "this disk keeps `a.txt` apart from `A.txt`");
    }
    let mut survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    let placed = record(&project.root, "data/a.txt", b"a", Method::Copy);
    survey
        .state
        .files
        .insert("data/a.txt".to_owned(), placed.clone());
    survey.hash_racy(&project.root, 0, false);
    placed.racy_intact.set(()).unwrap();
    assert_eq!(survey.disk.len(), 1);
    assert_eq!(survey.disk["data/a.txt"], placed.look);
    assert_eq!(survey.listed["data/a.txt"], "data/A.txt");
    for paths in [
        &mut survey.edited,
        &mut survey.elsewhere,
        &mut survey.vouched,
    ] {
        paths.insert("data/a.txt".to_owned());
    }
    let locked = LockedFile {
        path: "A.txt".to_owned(),
        size: 1,
        sha256: placed.sha256,
        md5: None,
        url: "https://example.org/a".to_owned(),
        unpacks_to: None,
    };
    let target = Target {
        dataset: "set",
        path: "data/A.txt".to_owned(),
        sha256: placed.sha256,
        size: 1,
        copy: true,
        file: &locked,
    };
    survey.retarget(&project.root, &[target]);
    assert_eq!(survey.state.files.len(), 1);
    assert_eq!(survey.state.files["data/A.txt"], placed);
    assert_eq!(survey.listed["data/A.txt"], "data/A.txt");
    for paths in [&survey.edited, &survey.elsewhere, &survey.vouched] {
        assert_eq!(paths, &HashSet::from(["data/A.txt".to_owned()]));
    }
    assert!(survey.needs_writing);
}

fn target<'a>(locked: &'a crate::project::lock::LockedFile, path: &str) -> Target<'a> {
    Target {
        dataset: "set",
        path: path.to_owned(),
        sha256: locked.sha256,
        size: locked.size,
        copy: false,
        file: locked,
    }
}

fn locked(path: &str, bytes: &[u8]) -> crate::project::lock::LockedFile {
    crate::project::lock::LockedFile {
        path: path.to_owned(),
        size: bytes.len() as u64,
        sha256: crate::digest::sha256(bytes),
        md5: None,
        url: "https://example.org/a".to_owned(),
        unpacks_to: None,
    }
}

// runs where the disk sees composed and decomposed unicode as one name, as macos disks do
#[test]
fn a_name_listed_in_another_composition_is_the_targets_own_file() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    fs::create_dir(project.root.join("data")).unwrap();
    fs::write(project.root.join("data/cafe\u{301}.txt"), b"a").unwrap();
    if !project.root.join("data/caf\u{e9}.txt").is_file() {
        return crate::test_skips::skip(
            "aliases",
            "this disk keeps two unicode forms of a name apart",
        );
    }
    let mut survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    let listed = survey.disk.keys().next().unwrap().clone();
    let locked = locked("caf\u{e9}.txt", b"a");
    survey.retarget(&project.root, &[target(&locked, "data/caf\u{e9}.txt")]);
    assert_eq!(
        survey.disk.keys().collect::<Vec<_>>(),
        ["data/caf\u{e9}.txt"]
    );
    assert_eq!(survey.listed["data/caf\u{e9}.txt"], listed);
    assert!(survey.state.files.is_empty());
    assert!(!survey.needs_writing);
}

// runs where the disk sees composed and decomposed unicode as one name, as macos disks do
#[test]
fn a_writable_file_listed_in_another_composition_stays_writable_under_the_targets_name() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    fs::create_dir(project.root.join("data")).unwrap();
    fs::write(project.root.join("data/cafe\u{301}.txt"), b"a").unwrap();
    if !project.root.join("data/caf\u{e9}.txt").is_file() {
        return crate::test_skips::skip(
            "aliases",
            "this disk keeps two unicode forms of a name apart",
        );
    }
    let mut survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    assert_eq!(survey.writable.len(), 1);
    let locked = locked("caf\u{e9}.txt", b"a");
    survey.retarget(&project.root, &[target(&locked, "data/caf\u{e9}.txt")]);
    assert!(
        survey.writable.contains("data/caf\u{e9}.txt"),
        "{:?}",
        survey.writable
    );
}

// runs where the disk ignores case, as windows and macos disks do by default
#[test]
fn a_name_listed_in_another_case_stays_apart_until_a_record_joins_them() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    fs::create_dir(project.root.join("data")).unwrap();
    fs::write(project.root.join("data/A.txt"), b"a").unwrap();
    if !project.root.join("data/a.txt").is_file() {
        return crate::test_skips::skip("aliases", "this disk keeps `a.txt` apart from `A.txt`");
    }
    let mut survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    let locked = locked("a.txt", b"a");
    survey.retarget(&project.root, &[target(&locked, "data/a.txt")]);
    assert_eq!(survey.disk.keys().collect::<Vec<_>>(), ["data/A.txt"]);
    assert!(survey.listed.is_empty());
}

#[cfg(unix)]
#[test]
fn whatever_stands_in_a_files_way_is_found_from_the_scan_alone() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    let data = project.root.join("data");
    for folder in ["real", "empty.csv", "full.csv/inner"] {
        fs::create_dir_all(data.join(folder)).unwrap();
    }
    fs::write(data.join("file"), b"notes").unwrap();
    fs::write(data.join("full.csv/inner/kept"), b"work").unwrap();
    symlink(dir.path(), data.join("linked")).unwrap();
    symlink(dir.path().join("elsewhere"), data.join("real/link.csv")).unwrap();
    let survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    let blocker = |path: &str| {
        survey
            .blocker(path)
            .map(|found| (found.path, found.found, found.folder, found.clearable))
    };

    assert_eq!(
        blocker("data/file/a.csv"),
        Some(("data/file".to_owned(), Entry::File, true, true))
    );
    assert_eq!(
        blocker("data/linked/deep/a.csv"),
        Some(("data/linked".to_owned(), Entry::Link, true, true))
    );
    assert_eq!(
        blocker("data/real/link.csv"),
        Some(("data/real/link.csv".to_owned(), Entry::Link, false, true))
    );
    assert_eq!(
        blocker("data/empty.csv"),
        Some(("data/empty.csv".to_owned(), Entry::Folder, false, true))
    );
    assert_eq!(
        blocker("data/full.csv"),
        Some(("data/full.csv".to_owned(), Entry::Folder, false, false))
    );
    assert_eq!(blocker("data/real/free.csv"), None);
    assert_eq!(blocker("data/absent/a.csv"), None);
    assert_eq!(blocker("elsewhere/a.csv"), None);
}

/// an empty folder inside a folder in the way keeps it there, as removing files never takes it.
#[test]
fn a_folder_in_the_way_is_freed_only_when_removing_files_empties_it() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    let data = project.root.join("data");
    for folder in ["alone", "mixed", "nested/inner", "beside/empty", "empty"] {
        fs::create_dir_all(data.join(folder)).unwrap();
    }
    for file in [
        "alone/a",
        "mixed/a",
        "mixed/kept",
        "nested/inner/a",
        "beside/a",
        "going",
        "staying",
    ] {
        fs::write(data.join(file), file).unwrap();
    }
    let survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    let going: HashSet<String> = [
        "data/alone/a",
        "data/mixed/a",
        "data/nested/inner/a",
        "data/beside/a",
        "data/going",
    ]
    .map(str::to_owned)
    .into();
    let freeing = survey.freeing(&going);
    let frees = |path: &str, found: Entry| {
        freeing.frees(&Blocker {
            path: path.to_owned(),
            found,
            folder: false,
            clearable: true,
            dataset: None,
        })
    };
    assert!(frees("data/alone", Entry::Folder));
    assert!(frees("data/nested", Entry::Folder));
    assert!(!frees("data/mixed", Entry::Folder), "a file that stays");
    assert!(
        !frees("data/beside", Entry::Folder),
        "an empty folder stays"
    );
    assert!(!frees("data/empty", Entry::Folder), "nothing to remove");
    assert!(frees("data/going", Entry::File));
    assert!(!frees("data/staying", Entry::File));
}

#[cfg(unix)]
#[test]
fn scanning_skips_links_even_when_their_targets_are_files_or_folders() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("data/nested")).unwrap();
    fs::create_dir(dir.path().join("outside")).unwrap();
    fs::write(dir.path().join("outside/private"), b"outside").unwrap();
    fs::write(dir.path().join("data/nested/kept"), b"inside").unwrap();
    symlink(
        dir.path().join("outside"),
        dir.path().join("data/folder-link"),
    )
    .unwrap();
    symlink(
        dir.path().join("outside/private"),
        dir.path().join("data/file-link"),
    )
    .unwrap();
    let Scanned {
        found: files,
        temporaries: leftovers,
        entries,
        ..
    } = scan(
        dir.path(),
        &Folders::data("data"),
        None,
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files["data/nested/kept"].size, 6);
    assert_eq!(leftovers, Vec::<String>::new());
    assert_eq!(
        entries,
        HashMap::from([
            ("data/nested".to_owned(), Entry::Folder),
            ("data/folder-link".to_owned(), Entry::Link),
            ("data/file-link".to_owned(), Entry::Link),
        ])
    );
    assert_eq!(
        scan(
            dir.path(),
            &Folders::data("missing"),
            None,
            Threads::default(),
            &Stop::default()
        )
        .unwrap()
        .found
        .len(),
        0
    );
}

/// a retired folder lists links and a person's files but no staged copy, the files an operating
/// system made apart, and `pets-extra` is no part of `pets`.
#[cfg(unix)]
#[test]
fn a_retired_folder_is_the_highest_holding_no_wanted_file() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    let placed = [
        "data/pets/pets.csv",
        "data/pets-extra/keep.csv",
        "data/a/b/old.csv",
        "data/a/c/new.csv",
        "data/old/deep/only.csv",
        "data/gone/only.csv",
    ];
    let own = [
        "data/pets/notes.txt",
        "data/pets/sub/x.txt",
        "data/pets-extra/mine.txt",
        "data/a/b/own.txt",
        "data/a/b/.fetchloom-0123456789abcdef.copy",
        "data/old/mine.txt",
        "data/pets/._pets.csv",
        "data/gone/.DS_Store",
        "data/gone/__MACOSX/._only.csv",
    ];
    for path in placed.iter().chain(&own) {
        let file = project.root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, path).unwrap();
    }
    std::os::unix::fs::symlink(dir.path(), project.root.join("data/pets/link")).unwrap();
    let mut survey = Survey::read(
        &project,
        &Folders::data("data"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    for path in placed {
        let record = record(&project.root, path, path.as_bytes(), Method::Copy);
        survey.state.files.insert(path.to_owned(), record);
    }
    let wanted = HashSet::from(["data/pets-extra/keep.csv", "data/a/c/new.csv"]);
    let going = HashSet::from([
        "data/pets/pets.csv",
        "data/a/b/old.csv",
        "data/old/deep/only.csv",
        "data/gone/only.csv",
    ]);

    assert_eq!(
        survey.retired(&wanted, &going),
        [
            Retired {
                folder: "data/a/b".to_owned(),
                unplaced: vec!["data/a/b/own.txt".to_owned()],
                system: Vec::new(),
                output: None,
            },
            Retired {
                folder: "data/gone".to_owned(),
                unplaced: Vec::new(),
                system: vec![
                    "data/gone/.DS_Store".to_owned(),
                    "data/gone/__MACOSX/._only.csv".to_owned(),
                ],
                output: None,
            },
            Retired {
                folder: "data/old".to_owned(),
                unplaced: vec!["data/old/mine.txt".to_owned()],
                system: Vec::new(),
                output: None,
            },
            Retired {
                folder: "data/pets".to_owned(),
                unplaced: vec![
                    "data/pets/link".to_owned(),
                    "data/pets/notes.txt".to_owned(),
                    "data/pets/sub/x.txt".to_owned(),
                ],
                system: vec!["data/pets/._pets.csv".to_owned()],
                output: None,
            },
        ]
    );
}

/// a file reached through a link is not left behind, nor is a data folder file that a disk
/// ignoring case reads under another spelling.
#[cfg(unix)]
#[test]
fn only_real_files_outside_the_data_folder_are_left_behind() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for path in [
        "data/iris/iris.csv",
        "elsewhere/x.csv",
        "inputs/raw/new.csv",
    ] {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, b"bytes").unwrap();
    }
    std::os::unix::fs::symlink(root.join("elsewhere"), root.join("linked")).unwrap();
    fs::create_dir(root.join("special")).unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere/x.csv"), root.join("special/x.csv")).unwrap();
    let mut state = State::default();
    for path in [
        "data/iris/iris.csv",
        "data/gone.csv",
        "linked/x.csv",
        "special/x.csv",
        "../outside.csv",
        "inputs/raw/new.csv",
    ] {
        state.files.insert(
            path.to_owned(),
            record(root, "elsewhere/x.csv", b"bytes", Method::Copy),
        );
    }

    assert_eq!(
        outside(root, &Folders::data("inputs/raw"), &state, &HashMap::new()),
        ["data/iris/iris.csv"]
    );
    let names_alias = root.join("INPUTS").try_exists().unwrap();
    assert_eq!(
        outside(root, &Folders::data("INPUTS/raw"), &state, &HashMap::new())
            .contains(&"inputs/raw/new.csv".to_owned()),
        !names_alias
    );
}

/// the old data folder's links are named, but not its folders or a copy a placement staged.
#[cfg(unix)]
#[test]
fn a_folder_left_behind_names_what_fetchloom_did_not_place() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let project = Project::at(root.to_path_buf());
    for path in [
        "data/iris/iris.csv",
        "data/iris/notes.txt",
        "data/iris/.fetchloom-0123456789abcdef.copy",
        "data/scratch/plot.py",
        "inputs/iris/iris.csv",
    ] {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, b"bytes").unwrap();
    }
    std::os::unix::fs::symlink(root.join("inputs"), root.join("data/shortcut")).unwrap();
    let mut survey = Survey::read(
        &project,
        &Folders::data("inputs"),
        Threads::default(),
        &Stop::default(),
    )
    .unwrap();
    survey.state.files.insert(
        "data/iris/iris.csv".to_owned(),
        record(root, "data/iris/iris.csv", b"bytes", Method::Copy),
    );
    survey.outside = vec!["data/iris/iris.csv".to_owned()];
    let going = HashSet::from(["data/iris/iris.csv"]);
    let wanted = HashSet::from(["inputs/iris/iris.csv"]);

    let left = survey.left_behind(root, &wanted, &going).unwrap();
    assert_eq!(left.folder.as_deref(), Some("data"));
    assert_eq!(
        left.others,
        [
            "data/iris/notes.txt",
            "data/scratch/plot.py",
            "data/shortcut"
        ]
    );
}

/// the folder named for files left behind is the old data folder, found from where the same
/// files sit now, else the folder they share.
#[test]
fn the_folder_left_behind_never_holds_the_data_folder() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::at(dir.path().to_path_buf());
    let left = |data_dir: &str, outside: &[&str], wanted: &[&str]| {
        let mut survey = Survey::read(
            &project,
            &Folders::data(data_dir),
            Threads::default(),
            &Stop::default(),
        )
        .unwrap();
        survey.outside = outside.iter().map(|path| (*path).to_owned()).collect();
        let going: HashSet<&str> = outside.iter().copied().collect();
        let wanted: HashSet<&str> = wanted.iter().copied().collect();
        survey
            .left_behind(&project.root, &wanted, &going)
            .map(|left| left.folder)
    };

    let moved = ["data/iris/iris.csv", "data/pets/pets.csv"];
    assert_eq!(
        left("inputs", &moved[..1], &["inputs/iris/iris.csv"]),
        Some(Some("data".to_owned())),
        "the data folder, though one dataset alone was in it"
    );
    assert_eq!(
        left("inputs", &moved, &["inputs/iris/iris.csv"]),
        Some(Some("data".to_owned())),
        "the folder they share"
    );
    assert_eq!(
        left("data/new", &moved, &["data/new/iris/iris.csv"]),
        Some(None)
    );
    assert_eq!(
        left("Data", &moved, &[]),
        Some(None),
        "a disk that ignores case"
    );
    assert_eq!(left("inputs", &[], &["inputs/iris/iris.csv"]), None);
}
