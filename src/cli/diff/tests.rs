use super::*;
use crate::digest;
use crate::source::Access;
use serde_json::json;

fn file(path: &str, bytes: &[u8]) -> LockedFile {
    LockedFile {
        path: path.to_owned(),
        size: bytes.len() as u64,
        sha256: digest::sha256(bytes),
        md5: None,
        url: format!("https://example.org/{path}"),
        unpacks_to: None,
    }
}

fn fetched(name: &str, version: u8, files: Vec<LockedFile>) -> Locked {
    Locked {
        name: name.to_owned(),
        reference: format!("zenodo:{name}"),
        spec: format!("sha256:{}", digest::sha256(name.as_bytes())),
        at: None,
        extract: true,
        decompress: false,
        web_page: false,
        resolved: format!("zenodo:{name}@{version}"),
        title: None,
        license: Some("cc-by-4.0".to_owned()),
        doi: None,
        access: Access::Public,
        timestamp: "2026-11-10T00:00:00Z".to_owned(),
        files,
    }
}

/// the datasets that differ from `before` to `after`, each lock whole, with every list.
fn diffed(before: &Lock, after: &Lock) -> Vec<Dataset> {
    let whole = |lock: &Lock| Read {
        lock: lock.clone(),
        found: true,
        unlisted: Vec::new(),
    };
    compared(&whole(before), &whole(after))
}

/// what a person reads for each dataset: its summary, then a line for each file.
fn told(datasets: &[Dataset]) -> Vec<String> {
    datasets
        .iter()
        .flat_map(|dataset| {
            std::iter::once(summary(dataset, "A", "B", "\u{2192}")).chain(
                dataset
                    .files
                    .iter()
                    .map(|file| line(&dataset.name, file, "\u{2192}")),
            )
        })
        .collect()
}

/// a file changes with its bytes, and one with the same bytes at another link, as a hand edit of
/// data.lock leaves it, is told with the host it went to before and after; a dataset whose pin is
/// the same stays out, and one added or removed lists every file it pins.
#[test]
fn each_dataset_and_file_that_differs_has_a_line() {
    let before = Lock {
        datasets: vec![
            fetched(
                "iris",
                1,
                vec![
                    file("a.csv", b"same"),
                    file("b.csv", b"short"),
                    file("c.csv", b"four"),
                    file("e.csv", b"e"),
                    file("gone.csv", b"x"),
                ],
            ),
            fetched("old", 1, vec![file("old.csv", b"old bytes")]),
            fetched("still", 1, vec![file("s.csv", b"s")]),
        ],
        stated: Vec::new(),
        waiting: Vec::new(),
    };
    let mut moved = file("a.csv", b"same");
    moved.url = "https://mirror.example.org/a.csv".to_owned();
    let mut changed = file("c.csv", b"FOUR");
    changed.url = "https://mirror.example.org/c.csv".to_owned();
    let mut along = file("e.csv", b"e");
    along.url = "https://example.org/v2/e.csv".to_owned();
    let after = Lock {
        datasets: vec![
            fetched(
                "iris",
                2,
                vec![
                    moved,
                    file("b.csv", b"longer"),
                    changed,
                    file("d.csv", b"new"),
                    along,
                ],
            ),
            fetched("new", 3, vec![file("new.csv", b"fresh")]),
            fetched("still", 1, vec![file("s.csv", b"s")]),
        ],
        stated: Vec::new(),
        waiting: Vec::new(),
    };
    let datasets = diffed(&before, &after);
    assert_eq!(
        told(&datasets),
        [
            "iris changed: version zenodo:iris@1 \u{2192} zenodo:iris@2; 1 file added, 1 removed, 2 changed, 2 at other links",
            "M  iris/a.csv  4 B, the same bytes, link example.org \u{2192} mirror.example.org",
            "M  iris/b.csv  5 B \u{2192} 6 B",
            "M  iris/c.csv  4 B, other bytes, link example.org \u{2192} mirror.example.org",
            "A  iris/d.csv  3 B",
            "M  iris/e.csv  1 B, the same bytes at another link on example.org",
            "D  iris/gone.csv  1 B",
            "new added: zenodo:new@3; 1 file added, 5 B",
            "A  new/new.csv  5 B",
            "old removed: zenodo:old@1; 1 file removed, 9 B",
            "D  old/old.csv  9 B",
        ]
    );
    let iris = &datasets[0];
    assert_eq!(
        (iris.added, iris.removed, iris.changed, iris.relinked),
        (1, 1, 2, 2)
    );
    assert_eq!(
        iris.files[0].link,
        Some(Link {
            before: "https://example.org/a.csv".to_owned(),
            after: "https://mirror.example.org/a.csv".to_owned(),
        })
    );
    assert_eq!(iris.files[1].link, None, "b.csv kept its link");
    assert_eq!(
        iris.fields,
        [Field {
            name: "resolved",
            before: Some("zenodo:iris@1".to_owned()),
            after: Some("zenodo:iris@2".to_owned()),
        }]
    );
    assert!(diffed(&after, &after).is_empty());
}

/// a dataset whose table data.toml renamed keeps its pin, so diff tells one rename, not a
/// dataset removed and another added; one that changed besides, its version or a file's link,
/// stays both.
#[test]
fn a_renamed_dataset_is_told_as_one() {
    let files = vec![file("penguins.csv", b"species\n")];
    let before = Lock {
        datasets: vec![fetched("penguins", 1, files.clone())],
        ..Lock::default()
    };
    let mut birds = fetched("penguins", 1, files.clone());
    birds.name = "birds".to_owned();
    let after = Lock {
        datasets: vec![birds],
        ..Lock::default()
    };
    let datasets = diffed(&before, &after);
    assert_eq!(
        told(&datasets),
        ["penguins renamed to birds; the same files"]
    );
    assert_eq!(datasets[0].renamed_from.as_deref(), Some("penguins"));
    let mut other = fetched("penguins", 2, files.clone());
    other.name = "birds".to_owned();
    let changed = Lock {
        datasets: vec![other],
        ..Lock::default()
    };
    let datasets = diffed(&before, &changed);
    assert_eq!(datasets.len(), 2, "{:?}", told(&datasets));
    let mut moved = fetched("penguins", 1, files);
    moved.name = "birds".to_owned();
    moved.files[0].url = "https://mirror.example.org/penguins.csv".to_owned();
    let relinked = Lock {
        datasets: vec![moved],
        ..Lock::default()
    };
    let datasets = diffed(&before, &relinked);
    assert_eq!(datasets.len(), 2, "a link moved too: {:?}", told(&datasets));
}

/// a terminal shows a dataset's first file lines and counts the rest, naming the command that
/// lists them all; a pipe has every line.
#[test]
fn a_terminal_shows_the_first_files_and_counts_the_rest() {
    let before = Lock {
        datasets: vec![fetched("iris", 1, Vec::new())],
        ..Lock::default()
    };
    let files: Vec<LockedFile> = ["a.csv", "b.csv", "c.csv", "d.csv"]
        .into_iter()
        .map(|path| file(path, path.as_bytes()))
        .collect();
    let after = Lock {
        datasets: vec![fetched("iris", 1, files)],
        ..Lock::default()
    };
    let datasets = diffed(&before, &after);
    let again = "fetchloom diff HEAD~1 -v";
    assert_eq!(
        file_lines(&datasets[0], 2, again, "\u{2192}"),
        "\nA  iris/a.csv  5 B\nA  iris/b.csv  5 B\nand 2 more \u{b7} `fetchloom diff HEAD~1 -v` names each"
    );
    assert_eq!(
        file_lines(&datasets[0], usize::MAX, again, "\u{2192}")
            .lines()
            .count(),
        5
    );
}

/// a spec is a hash of what data.toml asks; with `ref` and `web_page` the same, select or
/// exclude changed.
#[test]
fn a_spec_tells_select_changed() {
    let before = Lock {
        datasets: vec![fetched("iris", 1, vec![file("a.csv", b"a")])],
        ..Lock::default()
    };
    let mut selected = fetched("iris", 1, vec![file("a.csv", b"a")]);
    selected.spec = format!("sha256:{}", digest::sha256(b"select *.csv"));
    selected.extract = false;
    let after = Lock {
        datasets: vec![selected],
        ..Lock::default()
    };
    assert_eq!(
        told(&diffed(&before, &after)),
        [
            "iris changed: select or exclude changed in data.toml; extract true \u{2192} false; the same files",
        ]
    );
}

/// in `--json` a flag is a boolean, as data.lock writes it, and a spec, a hash a script cannot
/// read, gives way to `selection_changed`, which says what it stood for.
#[test]
fn json_says_flags_as_booleans_and_a_spec_as_selection_changed() {
    let pinned = fetched("iris", 1, vec![file("a.csv", b"a")]);
    let lock = |locked: &Locked| Lock {
        datasets: vec![locked.clone()],
        ..Lock::default()
    };
    let mut selected = pinned.clone();
    selected.spec = format!("sha256:{}", digest::sha256(b"select *.csv"));
    selected.extract = false;
    let datasets = diffed(&lock(&pinned), &lock(&selected));
    let report = serde_json::to_value(&datasets[0]).unwrap();
    assert_eq!(
        report["fields"],
        json!([{"name": "extract", "before": true, "after": false}])
    );
    assert_eq!(report["selection_changed"], true, "{report}");

    // a new version moves the spec with its ref, which says nothing of the patterns
    let mut moved = pinned.clone();
    moved.spec = format!("sha256:{}", digest::sha256(b"zenodo:other"));
    moved.reference = "zenodo:other".to_owned();
    let datasets = diffed(&lock(&pinned), &lock(&moved));
    let report = serde_json::to_value(&datasets[0]).unwrap();
    assert_eq!(report["selection_changed"], false, "{report}");
    assert!(
        report["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|field| field["name"] != "spec"),
        "{report}"
    );

    let datasets = diffed(&Lock::default(), &lock(&pinned));
    let report = serde_json::to_value(&datasets[0]).unwrap();
    assert_eq!(report["selection_changed"], false, "{report}");
    let fields = report["fields"].as_array().unwrap();
    let said = |name: &str| fields.iter().find(|field| field["name"] == name).unwrap();
    for (name, flag) in [
        ("extract", true),
        ("decompress", false),
        ("web_page", false),
        ("downloaded", true),
    ] {
        assert_eq!(said(name)["after"], flag, "{name}");
        assert_eq!(said(name)["before"], json!(null), "{name}");
    }
    assert_eq!(said("access")["after"], "public");
    assert!(
        fields.iter().all(|field| field["name"] != "spec"),
        "{report}"
    );
}

/// a changed ref hides a changed selection from data.lock alone; where data.toml of both sides
/// says what each asked, `selection_changed` follows the patterns.
#[test]
fn selection_changed_follows_the_patterns_data_toml_names() {
    let asked = |reference: &str, select: &str| {
        Manifest::parse(&format!(
            "[datasets.iris]\nref = \"{reference}\"\nselect = {select}\n"
        ))
        .unwrap()
    };
    let pinned = |manifest: &Manifest| Lock {
        datasets: vec![Locked {
            reference: manifest.datasets["iris"].source.reference.clone(),
            spec: lock::spec(&manifest.datasets["iris"].source),
            ..fetched("iris", 1, vec![file("a.csv", b"a")])
        }],
        ..Lock::default()
    };
    let selected = |before: &Manifest, after: &Manifest| {
        let mut datasets = diffed(&pinned(before), &pinned(after));
        let from_lock = datasets[0].selection_changed;
        name_patterns(
            &mut datasets,
            || Some(before.clone()),
            || Some(after.clone()),
        );
        (from_lock, datasets[0].selection_changed)
    };
    let csv = asked("zenodo:iris", r#"["*.csv"]"#);
    let both = asked("zenodo:other", r#"["*.csv", "README"]"#);
    assert_eq!(selected(&csv, &both), (false, true));
    let moved = asked("zenodo:other", r#"["*.csv"]"#);
    assert_eq!(selected(&csv, &moved), (false, false));
}

/// only a side whose data.toml asks for what its data.lock pinned names its patterns: one edited
/// since its lock leaves the line saying that they changed.
#[test]
fn patterns_are_named_only_as_each_side_pinned_them() {
    let asked = |select: &str| {
        Manifest::parse(&format!(
            "[datasets.iris]\nref = \"zenodo:iris\"\nselect = {select}\n"
        ))
        .unwrap()
    };
    let (csv, both) = (asked(r#"["*.csv"]"#), asked(r#"["*.csv", "README"]"#));
    let pinned = |manifest: &Manifest| Lock {
        datasets: vec![Locked {
            spec: lock::spec(&manifest.datasets["iris"].source),
            ..fetched("iris", 1, vec![file("a.csv", b"a")])
        }],
        ..Lock::default()
    };
    let named = |before: &Manifest, after: &Manifest| {
        let mut datasets = diffed(&pinned(&csv), &pinned(&both));
        name_patterns(
            &mut datasets,
            || Some(before.clone()),
            || Some(after.clone()),
        );
        told(&datasets)
    };
    assert_eq!(
        named(&csv, &both),
        ["iris changed: select [\"*.csv\"] \u{2192} [\"*.csv\", \"README\"]; the same files"]
    );
    assert_eq!(
        named(&both, &both),
        ["iris changed: select or exclude changed in data.toml; the same files"]
    );
}

/// a name from a lock, which a commit anyone made can hold, reaches the terminal escaped.
#[test]
fn a_control_character_in_a_path_is_shown_escaped() {
    let before = Lock::default();
    let after = Lock {
        datasets: vec![fetched("iris", 1, vec![file("a\u{1b}[2J.csv", b"a")])],
        ..Lock::default()
    };
    let told = told(&diffed(&before, &after));
    assert!(!told.iter().any(|line| line.contains('\u{1b}')), "{told:?}");
}

/// a dataset `add --no-sync` pinned by the digests its source states is a fetched dataset not
/// downloaded yet: its files compare by their MD5 where no SHA-256 is stated, so a sync that
/// downloads the same bytes changes nothing of them.
#[test]
fn a_dataset_not_downloaded_yet_is_said_and_compared_by_its_stated_digests() {
    let md5 = |bytes: &[u8]| {
        let mut hasher = digest::Hasher::with_md5();
        hasher.update(bytes);
        hasher.finish().1
    };
    let stated_file = |path: &str, bytes: &[u8]| StatedFile {
        path: path.to_owned(),
        size: bytes.len() as u64,
        sha256: None,
        md5: md5(bytes),
        url: format!("https://example.org/{path}"),
    };
    let mut pin = fetched("zen", 1, Vec::new());
    pin.title = None;
    let stated = Stated {
        written: crate::project::lock::Words::of(&pin),
        pin,
        files: vec![stated_file("a.csv", b"aa"), stated_file("b.csv", b"bbb")],
    };
    let not_yet = Lock {
        stated: vec![stated],
        ..Lock::default()
    };
    assert_eq!(
        told(&diffed(&Lock::default(), &not_yet)),
        [
            "zen added: zenodo:zen@1, not downloaded yet; 2 files added, 5 B",
            "A  zen/a.csv  2 B",
            "A  zen/b.csv  3 B",
        ]
    );
    let with_md5 = |path: &str, bytes: &[u8]| LockedFile {
        md5: md5(bytes),
        ..file(path, bytes)
    };
    let downloaded = Lock {
        datasets: vec![fetched(
            "zen",
            1,
            vec![with_md5("a.csv", b"aa"), with_md5("b.csv", b"BBB")],
        )],
        ..Lock::default()
    };
    assert_eq!(
        told(&diffed(&not_yet, &downloaded)),
        [
            "zen changed: now downloaded; 1 file changed",
            "M  zen/b.csv  3 B, other bytes",
        ]
    );
    // pins that share no checksum, an MD5 alone and a SHA-256 alone, never show the same bytes
    let sha256_alone = Lock {
        datasets: vec![fetched(
            "zen",
            1,
            vec![file("a.csv", b"aa"), file("b.csv", b"BBB")],
        )],
        ..Lock::default()
    };
    assert_eq!(
        told(&diffed(&not_yet, &sha256_alone)),
        [
            "zen changed: now downloaded; 2 files changed",
            "M  zen/a.csv  2 B, pinned by another checksum",
            "M  zen/b.csv  3 B, pinned by another checksum",
        ]
    );
}

/// a dataset whose file list a side's commit lacks is told with what else changed, its files
/// left uncompared rather than all counted as added or removed.
#[test]
fn a_dataset_whose_list_a_commit_lacks_is_said_so() {
    let before = Read {
        lock: Lock {
            datasets: vec![fetched("sim", 7, vec![file("draws.csv", b"1\n")])],
            ..Lock::default()
        },
        found: true,
        unlisted: Vec::new(),
    };
    let after = Read {
        lock: Lock {
            datasets: vec![fetched("sim", 8, Vec::new())],
            ..Lock::default()
        },
        found: true,
        unlisted: vec!["sim".to_owned()],
    };
    let datasets = compared(&before, &after);
    assert_eq!(
        told(&datasets),
        [
            "sim changed: version zenodo:sim@7 \u{2192} zenodo:sim@8; its file list is not in B, so its files were not compared"
        ]
    );
    assert_eq!(datasets[0].unlisted, ["to"]);
    assert_eq!(datasets[0].files, []);
}
