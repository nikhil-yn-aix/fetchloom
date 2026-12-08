//! `search`: what each catalog answers, how matches show at a terminal and in a pipe, and the
//! refusals when no person can choose or a word is a path, against servers on this machine.
#![cfg(debug_assertions)]

use crate::support::{Fetchloom, Result, Sandbox, Server, command_help, json, reply, text};

const HF: &[u8] = include_bytes!("../fixtures/sources/search/hf.json");
const KAGGLE: &[u8] = include_bytes!("../fixtures/sources/search/kaggle.json");
const ZENODO: &[u8] = include_bytes!("../fixtures/sources/search/zenodo.json");
const ENA: &[u8] = include_bytes!("../fixtures/sources/search/ena.json");
const GEO_SEARCH: &[u8] = include_bytes!("../fixtures/sources/search/geo-search.json");
const GEO_SUMMARY: &[u8] = include_bytes!("../fixtures/sources/search/geo-summary.json");
const DANDI: &[u8] = include_bytes!("../fixtures/sources/search/dandi.json");
const OPENNEURO: &[u8] = include_bytes!("../fixtures/sources/search/openneuro.json");

/// what ENA, GEO, dandi and openneuro answer a search that finds nothing, by the variable that
/// stands in for each.
const NOTHING_MORE: [(&str, &[&[u8]]); 4] = [
    ("FETCHLOOM_TEST_ENA_API", &[br#"{"entries":[]}"#]),
    (
        "FETCHLOOM_TEST_GEO_API",
        &[br#"{"esearchresult":{"idlist":[]}}"#],
    ),
    ("FETCHLOOM_TEST_DANDI_API", &[br#"{"results":[]}"#]),
    (
        "FETCHLOOM_TEST_OPENNEURO_API",
        &[br#"{"data":{"advancedSearch":{"edges":[]}}}"#],
    ),
];

/// a catalog that answers each request with the next of `answers`, as JSON.
fn serve(answers: &[&[u8]]) -> Result<Server> {
    Server::start(
        "/",
        answers
            .iter()
            .map(|body| reply("200 OK", &[("Content-Type", "application/json")], body))
            .collect(),
    )
}

/// ENA, GEO, dandi and openneuro, each answering `answers`, by the variable that stands in for
/// each.
fn others(answers: [(&'static str, &[&[u8]]); 4]) -> Result<Vec<(&'static str, Server)>> {
    answers
        .into_iter()
        .map(|(variable, answers)| Ok((variable, serve(answers)?)))
        .collect()
}

struct Catalogs {
    hf: Server,
    kaggle: Server,
    zenodo: Server,
    others: Vec<(&'static str, Server)>,
}

impl Catalogs {
    /// hugging face, kaggle and zenodo answering these, and the other catalogs finding nothing.
    fn new(hf: &[u8], kaggle: &[u8], zenodo: &[u8]) -> Result<Self> {
        Ok(Self {
            hf: serve(&[hf])?,
            kaggle: serve(&[kaggle])?,
            zenodo: serve(&[zenodo])?,
            others: others(NOTHING_MORE)?,
        })
    }

    fn command(&self, sandbox: &Sandbox, args: &[&str]) -> Fetchloom {
        let mut command = sandbox.command(args);
        command
            .env("FETCHLOOM_TEST_HF_API", &self.hf.url)
            .env("FETCHLOOM_TEST_KAGGLE_API", &self.kaggle.url)
            .env("FETCHLOOM_TEST_ZENODO_API", &self.zenodo.url);
        for (variable, catalog) in &self.others {
            command.env(variable, &catalog.url);
        }
        command
    }
}

#[cfg(target_os = "linux")]
#[test]
fn search_at_a_terminal_says_how_to_add_a_match() -> Result {
    let sandbox = Sandbox::new()?;
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    let command = catalogs.command(&sandbox, &["search", "iris"]);
    let Some(screen) = sandbox.on_a_terminal_running(&command)? else {
        return Ok(());
    };
    assert!(
        screen.contains(
            "next: `fetchloom add hf:datasets/scikit-learn/iris` puts the first match in a project"
        ),
        "{screen}"
    );
    // no row is numbered, since `fetchloom add 1` would search for "1"
    assert!(
        screen.contains("\n            hf:datasets/scikit-learn/iris "),
        "{screen}"
    );
    assert!(!screen.contains("          1 "), "{screen}");
    Ok(())
}

/// `fetchloom search iris | less` once showed every match twice, the table through stderr in the
/// middle of the pager's screen: with stdout in a pipe or a file, it holds the matches alone and
/// stderr says only that the sites are searched.
#[cfg(target_os = "linux")]
#[test]
fn a_search_into_a_pipe_leaves_the_matches_to_it() -> Result {
    let sandbox = Sandbox::new()?;
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    let command = catalogs.command(&sandbox, &["search", "iris"]);
    let answer = sandbox.folder("answer")?.join("rows.txt");
    let Some(screen) = sandbox.on_a_terminal_into(&command, &answer)? else {
        return Ok(());
    };
    let rows = std::fs::read_to_string(&answer)?;
    assert!(
        rows.starts_with("hf:datasets/scikit-learn/iris\t"),
        "{rows}"
    );
    assert!(rows.lines().all(|row| row.contains('\t')), "{rows}");
    let told: Vec<&str> = screen
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    assert_eq!(told.len(), 1, "{screen:?}");
    assert!(told[0].trim_start().starts_with("Searching "), "{screen:?}");
    Ok(())
}

/// a list taller than the terminal scrolls in place: a draw that climbed past the top of the
/// screen could not reach its own first row again, and each key would add another copy below.
#[cfg(target_os = "linux")]
#[test]
fn a_list_taller_than_the_terminal_scrolls_in_place() -> Result {
    let sandbox = Sandbox::new()?;
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    let command = catalogs.command(&sandbox, &["add", "iris"]);
    let Some((code, screen)) = crate::support::typed(
        &sandbox.work(),
        &command,
        "rows 8 cols 60",
        "which one?",
        "jjjjjjjq",
    )?
    else {
        return Ok(());
    };
    // q cancels the choice, which exits as a no does
    assert_eq!(code, Some(1), "{screen}");
    let climbs: Vec<usize> = screen
        .split("\x1b[")
        .filter_map(|escape| {
            let digits = escape.find(|c: char| !c.is_ascii_digit())?;
            escape[digits..]
                .starts_with('A')
                .then(|| escape[..digits].parse().ok())
                .flatten()
        })
        .collect();
    assert!(climbs.iter().all(|rows| *rows < 8), "{climbs:?}\n{screen}");
    // the last list drawn, which q wiped, has the cursor on the eighth match
    let frames: Vec<&str> = screen.split("\r\x1b[0J").collect();
    let last = frames
        .len()
        .checked_sub(2)
        .map_or_default(|index| frames[index]);
    assert!(
        last.lines()
            .any(|line| line.contains("› 8 ") || line.contains("> 8 ")),
        "{last}"
    );
    // too short for even one match between the question and the footer, the list is drawn once,
    // numbered, as a screen reader's is
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    let command = catalogs.command(&sandbox, &["add", "iris"]);
    let Some((code, screen)) = crate::support::typed(
        &sandbox.work(),
        &command,
        "rows 4 cols 60",
        "type a number",
        "q\r",
    )?
    else {
        return Ok(());
    };
    assert_eq!(code, Some(1), "{screen}");
    assert_eq!(screen.matches("zenodo:4135078").count(), 1, "{screen}");
    Ok(())
}

/// at a terminal too narrow for an id beside the verb column, every match starts at the edge
/// alike, one without a title too, and its facts go under it at one indent.
#[cfg(target_os = "linux")]
#[test]
fn a_narrow_list_starts_every_match_at_the_edge_alike() -> Result {
    let sandbox = Sandbox::new()?;
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    let command = catalogs.command(&sandbox, &["search", "iris"]);
    let Some((_, screen)) =
        crate::support::typed(&sandbox.work(), &command, "rows 60 cols 40", "", "")?
    else {
        return Ok(());
    };
    let lines: Vec<&str> = screen.lines().map(|line| line.trim_matches('\r')).collect();
    let ids: Vec<&&str> = lines
        .iter()
        .filter(|line| {
            ["hf:", "kaggle:", "zenodo:"]
                .iter()
                .any(|id| line.trim_start().starts_with(id))
        })
        .collect();
    assert!(
        ids.iter()
            .any(|line| line.contains("hf:datasets/scikit-learn/iris")),
        "{screen}"
    );
    assert!(
        ids.iter()
            .all(|line| line.starts_with("  ") && !line.starts_with("   ")),
        "{screen}"
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.starts_with("            ") && line.contains(" KiB")),
        "{screen}"
    );
    Ok(())
}

/// `TERM=dumb` is how a screen reader's user runs fetchloom; the error comes after the list.
#[cfg(target_os = "linux")]
#[test]
fn a_dumb_terminal_lists_the_matches_first_in_its_width() -> Result {
    let sandbox = Sandbox::new()?;
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    let mut command = catalogs.command(&sandbox, &["add", "iris"]);
    command.env("TERM", "dumb");
    let Some((code, screen)) =
        crate::support::typed(&sandbox.work(), &command, "rows 40 cols 60", "", "")?
    else {
        return Ok(());
    };
    assert_eq!(code, Some(10), "{screen}");
    let found = screen
        .find("Found 9 datasets for \"iris\"; add one by its id:\n")
        .ok_or_else(|| format!("no list first: {screen}"))?;
    let error = screen.find("error: ").ok_or("no error")?;
    assert!(found < error, "{screen}");
    let rows: Vec<&str> = screen[found..error]
        .lines()
        .skip(1)
        .filter(|line| line.starts_with("            "))
        .collect();
    assert!(rows.len() >= 9, "{screen}");
    assert!(rows.iter().all(|row| row.chars().count() <= 60), "{screen}");
    assert!(
        rows.iter().any(|row| row
            .trim_start()
            .starts_with("hf:datasets/scikit-learn/iris ")),
        "{screen}"
    );
    Ok(())
}

#[test]
fn unattended_add_refuses_to_guess_even_with_yes() -> Result {
    let sandbox = Sandbox::new()?;
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    let output = catalogs
        .command(&sandbox, &["add", "iris", "--yes", "--json"])
        .output()?;
    assert_eq!(
        output.status.code(),
        Some(10),
        "stderr: {}\nstdout: {}",
        text(&output.stderr)?,
        text(&output.stdout)?
    );
    let document = json(&output)?;
    assert_eq!(document["command"], "add");
    assert_eq!(
        document["errors"][0]["kind"], "reference.ambiguous",
        "{document}"
    );
    assert_eq!(
        document["result"]["candidates"].as_array().map(Vec::len),
        Some(9),
        "{document}"
    );
    assert_eq!(
        document["result"]["candidates"][0]["reference"],
        "hf:datasets/scikit-learn/iris"
    );
    assert!(
        document["errors"][0]["help"]
            .as_str()
            .unwrap_or_default()
            .contains("fetchloom add hf:datasets/scikit-learn/iris")
    );
    assert_eq!(output.stderr, b"");
    assert!(!sandbox.work().join("data.toml").exists());
    assert!(!sandbox.work().join("data.lock").exists());
    Ok(())
}

#[test]
fn ambiguous_add_leaves_an_existing_manifest_unchanged() -> Result {
    let sandbox = Sandbox::new()?;
    let manifest = "# keep this comment\n[datasets]\n";
    std::fs::write(sandbox.work().join("data.toml"), manifest)?;
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    let output = catalogs.command(&sandbox, &["add", "iris"]).output()?;
    assert_eq!(output.status.code(), Some(10));
    assert!(text(&output.stderr)?.contains("will not guess which dataset you mean"));
    assert_eq!(
        std::fs::read_to_string(sandbox.work().join("data.toml"))?,
        manifest
    );
    Ok(())
}

#[test]
fn unattended_get_suggests_get_and_accepts_an_owner_name_as_words() -> Result {
    let sandbox = Sandbox::new()?;
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    let output = catalogs
        .command(&sandbox, &["get", "uciml/iris", "--json"])
        .output()?;
    assert_eq!(output.status.code(), Some(10));
    let document = json(&output)?;
    assert_eq!(document["errors"][0]["kind"], "reference.ambiguous");
    assert!(
        document["errors"][0]["help"]
            .as_str()
            .unwrap_or_default()
            .contains("fetchloom get hf:datasets/scikit-learn/iris")
    );
    assert!(catalogs.kaggle.requests()[0].contains("search=uciml%2firis"));
    assert!(!sandbox.work().join("iris").exists());
    Ok(())
}

#[test]
fn search_prints_references_on_stdout_even_when_quiet() -> Result {
    let sandbox = Sandbox::new()?;
    for quiet in [false, true] {
        let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
        let args = if quiet {
            vec!["search", "iris", "-q"]
        } else {
            vec!["search", "iris"]
        };
        let output = catalogs.command(&sandbox, &args).output()?;
        assert!(output.status.success(), "{}", text(&output.stderr)?);
        let stdout = text(&output.stdout)?;
        assert_eq!(
            stdout.lines().count(),
            9,
            "stderr: {}",
            text(&output.stderr)?
        );
        let first: Vec<&str> = stdout
            .lines()
            .filter_map(|line| line.split('\t').next())
            .take(3)
            .collect();
        assert_eq!(
            first,
            [
                "hf:datasets/scikit-learn/iris",
                "kaggle:uciml/iris",
                "zenodo:23233774"
            ]
        );
        assert!(
            stdout.contains("kaggle:uciml/iris\tIris Species\t3.6 KiB\n"),
            "{stdout}"
        );
        assert!(stdout.contains("hf:datasets/scikit-learn/iris\tscikit-learn/iris\t18.1 KiB\n"));
        let stderr = text(&output.stderr)?;
        if quiet {
            assert_eq!(stderr, "");
        } else {
            assert!(stderr.contains(
                "Searching hugging face, kaggle, zenodo, GEO and openneuro for \"iris\""
            ));
            assert!(stderr.contains("Found"));
            for hint in [
                "each site's first 3 matches are shown; `--limit 20` shows up to 20 from each",
                "sizes are as each site lists them, and a zipped download is larger once unpacked",
            ] {
                assert!(stderr.contains(hint), "{stderr}");
            }
            // nobody watches stderr here, so stdout alone carries the list
            assert!(!stderr.contains("Iris Species"));
        }
    }
    Ok(())
}

#[test]
fn source_and_limit_narrow_the_search() -> Result {
    let sandbox = Sandbox::new()?;
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    let output = catalogs
        .command(
            &sandbox,
            &[
                "search", "iris", "--source", "kaggle", "--limit", "2", "--json",
            ],
        )
        .output()?;
    assert!(output.status.success(), "{}", text(&output.stderr)?);
    let document = json(&output)?;
    let candidates = document["result"]["candidates"].as_array().cloned();
    assert_eq!(candidates.as_ref().map(Vec::len), Some(2), "{document}");
    assert_eq!(catalogs.hf.requests().len(), 0);
    assert_eq!(catalogs.zenodo.requests().len(), 0);
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    let output = catalogs
        .command(
            &sandbox,
            &["search", "iris", "--source", "kaggle", "--limit", "1"],
        )
        .output()?;
    assert!(output.status.success(), "{}", text(&output.stderr)?);
    let stderr = text(&output.stderr)?;
    assert!(
        stderr.contains("each site's first match is shown; `--limit 20` shows up to 20 from each"),
        "{stderr}"
    );
    assert!(
        stderr.contains("Found 1 dataset for \"iris\"\n"),
        "one site's limit is the whole count: {stderr}"
    );
    // --limit counts per site, so the count says so where it runs past the limit
    let output = Catalogs::new(HF, KAGGLE, ZENODO)?
        .command(&sandbox, &["search", "iris", "--limit", "2"])
        .output()?;
    let stderr = text(&output.stderr)?;
    assert!(output.status.success(), "{stderr}");
    assert_eq!(text(&output.stdout)?.lines().count(), 6, "{stderr}");
    assert!(
        stderr.contains("Found 6 datasets for \"iris\", up to 2 from each site\n"),
        "{stderr}"
    );
    let output = catalogs
        .command(&sandbox, &["search", "iris", "--source", "figshare"])
        .output()?;
    assert_eq!(output.status.code(), Some(2));
    Ok(())
}

/// ENA, GEO, dandi and openneuro, each answering the matches recorded from it.
fn finding() -> Result<Vec<(&'static str, Server)>> {
    others([
        ("FETCHLOOM_TEST_ENA_API", &[ENA]),
        ("FETCHLOOM_TEST_GEO_API", &[GEO_SEARCH, GEO_SUMMARY]),
        ("FETCHLOOM_TEST_DANDI_API", &[DANDI]),
        ("FETCHLOOM_TEST_OPENNEURO_API", &[OPENNEURO]),
    ])
}

/// ENA and dandi are slow specialist archives. GEO finds series, then asks for their titles, and
/// openneuro gets the header its API asks of a query sent by GET.
#[test]
fn ena_and_dandi_are_searched_when_named_and_geo_and_openneuro_with_the_others() -> Result {
    let sandbox = Sandbox::new()?;
    let catalogs = Catalogs {
        others: finding()?,
        ..Catalogs::new(b"[]", b"[]", br#"{"hits":{"hits":[]}}"#)?
    };
    let references = |output: &std::process::Output| -> Result<Vec<String>> {
        Ok(text(&output.stdout)?
            .lines()
            .filter_map(|line| line.split('\t').next())
            .map(str::to_owned)
            .collect())
    };
    let output = catalogs.command(&sandbox, &["search", "iris"]).output()?;
    let stderr = text(&output.stderr)?;
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains("Searching hugging face, kaggle, zenodo, GEO and openneuro for \"iris\""),
        "{stderr}"
    );
    assert_eq!(
        references(&output)?,
        [
            "geo:GSE318345",
            "openneuro:ds001037",
            "geo:GSE311178",
            "openneuro:ds007046",
            "geo:GSE320313",
        ],
        "{stderr}"
    );
    let asked = |at: usize| catalogs.others[at].1.requests();
    assert!(asked(0).is_empty(), "ENA: {:?}", asked(0));
    assert!(asked(2).is_empty(), "dandi: {:?}", asked(2));
    let geo = asked(1);
    assert_eq!(geo.len(), 2, "{geo:?}");
    assert!(
        geo[0].starts_with("get /entrez/eutils/esearch.fcgi?db=gds&term=iris+and+gse%5betyp%5d&"),
        "{geo:?}"
    );
    assert!(
        geo[1].starts_with(
            "get /entrez/eutils/esummary.fcgi?db=gds&id=200318345%2c200311178%2c200320313&"
        ),
        "{geo:?}"
    );
    let openneuro = asked(3);
    assert!(
        openneuro[0].starts_with("get /crn/graphql?query="),
        "{openneuro:?}"
    );
    assert!(
        openneuro[0].contains("\r\napollo-require-preflight: true\r\n"),
        "{openneuro:?}"
    );
    let output = catalogs
        .command(&sandbox, &["search", "iris", "--source", "ena,dandi"])
        .output()?;
    let stderr = text(&output.stderr)?;
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains("Searching ENA and dandi for \"iris\""),
        "{stderr}"
    );
    assert_eq!(
        references(&output)?,
        [
            "ena:SRP455996",
            "dandi:000623",
            "ena:SRP630995",
            "dandi:000044",
            "ena:SRP266745",
            "dandi:001361",
        ],
        "{stderr}"
    );
    assert!(
        asked(0)[0].starts_with(
            "get /ebisearch/ws/rest/sra-study?query=iris&size=3&format=json&fields=name%2cdescription "
        ),
        "{:?}",
        asked(0)
    );
    assert!(
        asked(2)[0].starts_with("get /api/dandisets/?search=iris&page_size=3&ordering=-stars "),
        "{:?}",
        asked(2)
    );
    Ok(())
}

/// the names are the ones references use, and each match carries the facts its catalog gives.
#[test]
fn source_names_ena_geo_dandi_and_openneuro_alone() -> Result {
    let sandbox = Sandbox::new()?;
    let catalogs = Catalogs {
        others: finding()?,
        ..Catalogs::new(HF, KAGGLE, ZENODO)?
    };
    let output = catalogs
        .command(
            &sandbox,
            &[
                "search",
                "iris",
                "--source",
                "ena,geo",
                "--source",
                "dandi,openneuro",
                "--json",
            ],
        )
        .output()?;
    assert!(output.status.success(), "{}", text(&output.stderr)?);
    let document = json(&output)?;
    let candidates = &document["result"]["candidates"];
    assert_eq!(candidates.as_array().map(Vec::len), Some(11), "{document}");
    assert_eq!(
        candidates[0],
        serde_json::json!({
            "reference": "ena:SRP455996", "title": "Iris germanica Assembly", "source": "ENA",
            "size": null, "downloads": null, "note": null, "time": null,
        })
    );
    assert_eq!(candidates[1]["source"], "GEO");
    assert_eq!(
        candidates[2],
        serde_json::json!({
            "reference": "dandi:000623",
            "title": "Data for: Multimodal single-neuron, intracranial EEG, and fMRI brain responses during movie watching in human patients",
            "source": "dandi", "size": 27_744_749_325_u64, "downloads": null, "note": null,
            "time": null,
        })
    );
    assert_eq!(
        candidates[3],
        serde_json::json!({
            "reference": "openneuro:ds001037", "title": "The brain of Chris",
            "source": "openneuro", "size": 8_600_815, "downloads": 42, "note": null,
            "time": null,
        })
    );
    for catalog in [&catalogs.hf, &catalogs.kaggle, &catalogs.zenodo] {
        assert_eq!(catalog.requests(), Vec::<String>::new());
    }
    Ok(())
}

/// twelve fit a terminal of 24 rows: each site's best first, by rank, then the next of each in
/// turn. `--limit` asks each site for that many and shows them all.
#[test]
fn a_search_without_a_limit_shows_twelve_matches_and_each_sites_best() -> Result {
    let sandbox = Sandbox::new()?;
    let every = || -> Result<Catalogs> {
        Ok(Catalogs {
            others: finding()?,
            ..Catalogs::new(HF, KAGGLE, ZENODO)?
        })
    };
    let found = |args: &[&str]| -> Result<Vec<String>> {
        let output = every()?.command(&sandbox, args).output()?;
        assert!(output.status.success(), "{}", text(&output.stderr)?);
        let document = json(&output)?;
        let candidates = document["result"]["candidates"].as_array().cloned();
        Ok(candidates
            .unwrap_or_default()
            .iter()
            .filter_map(|candidate| candidate["reference"].as_str().map(str::to_owned))
            .collect())
    };
    assert_eq!(
        found(&["search", "iris", "--json"])?,
        [
            "hf:datasets/scikit-learn/iris",
            "kaggle:uciml/iris",
            "zenodo:23233774",
            "geo:GSE318345",
            "openneuro:ds001037",
            "hf:datasets/fatdove/Iris_Database",
            "kaggle:himanshunakrani/iris-dataset",
            "zenodo:1319069",
            "geo:GSE311178",
            "openneuro:ds007046",
            "hf:datasets/irisreto/HAL",
            "kaggle:arshid/iris-flower-dataset",
        ]
    );
    assert_eq!(
        found(&["search", "iris", "--limit", "3", "--json"])?.len(),
        14
    );
    let output = every()?.command(&sandbox, &["search", "iris"]).output()?;
    let stderr = text(&output.stderr)?;
    assert!(output.status.success(), "{stderr}");
    assert_eq!(text(&output.stdout)?.lines().count(), 12, "{stderr}");
    assert!(
        stderr.contains(
            "each site's best matches are shown, 12 in all; `--limit 20` shows up to 20 from each"
        ),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn search_json_carries_metadata_and_joins_words() -> Result {
    let sandbox = Sandbox::new()?;
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    let output = catalogs
        .command(&sandbox, &["search", "fashion", "mnist", "--json"])
        .output()?;
    assert!(output.status.success(), "{}", text(&output.stderr)?);
    assert_eq!(output.stderr, b"");
    let document = json(&output)?;
    assert_eq!(document["command"], "search");
    assert_eq!(document["status"], "ok");
    assert_eq!(
        document["result"]["candidates"][1],
        serde_json::json!({
            "reference":"kaggle:uciml/iris", "title":"Iris Species", "source":"kaggle",
            "size":3687, "downloads":958_555, "note":null, "time":null,
        })
    );
    assert!(catalogs.hf.requests()[0].contains("search=fashion+mnist"));
    assert!(catalogs.zenodo.requests()[0].contains("q=title%3a%28fashion+and+mnist%29"));
    Ok(())
}

/// plain words with no link, id, DOI or path among them can only be one search, quoted or not. a
/// word that names something here, or a mix with a link, is refused, asking nobody.
#[test]
fn unquoted_words_are_one_search() -> Result {
    let sandbox = Sandbox::new()?;
    for command in ["add", "get"] {
        let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
        let output = catalogs
            .command(&sandbox, &["--json", command, "fashion", "mnist"])
            .output()?;
        assert_eq!(output.status.code(), Some(10), "{}", text(&output.stdout)?);
        let document = json(&output)?;
        assert_eq!(
            document["errors"][0]["kind"], "reference.ambiguous",
            "{command}"
        );
        assert!(
            catalogs.hf.requests()[0].contains("search=fashion+mnist"),
            "{command}"
        );
    }
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    std::fs::create_dir(sandbox.work().join("flowers"))?;
    for args in [
        &["add", "fashion", "zenodo:1"][..],
        &["add", "flowers", "iris"],
        &["get", "iris", "flowers"],
    ] {
        let output = catalogs
            .command(&sandbox, &[&["--json"], args].concat())
            .output()?;
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(json(&output)?["work"]["requests"], 0, "{args:?}");
    }
    assert_eq!(catalogs.hf.requests(), Vec::<String>::new());
    Ok(())
}

#[test]
fn zenodo_preserves_whitespace_in_quoted_words() -> Result {
    let sandbox = Sandbox::new()?;
    for words in ["fashion mnist", "fashion\t mnist", "fashion\u{a0}mnist"] {
        let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
        let output = catalogs
            .command(&sandbox, &["search", words, "--source", "zenodo", "--json"])
            .output()?;
        assert!(output.status.success(), "{}", text(&output.stderr)?);
        assert_eq!(json(&output)?["status"], "ok");
        let requests = catalogs.zenodo.requests();
        assert_eq!(requests.len(), 1);
        assert!(
            requests[0].contains("q=title%3a%28fashion+and+mnist%29"),
            "{words:?}: {requests:?}"
        );
        assert_eq!(catalogs.hf.requests(), Vec::<String>::new());
        assert_eq!(catalogs.kaggle.requests(), Vec::<String>::new());
    }
    Ok(())
}

#[test]
fn zero_matches_explain_how_to_try_again() -> Result {
    let sandbox = Sandbox::new()?;
    for command in ["add", "get", "search"] {
        let catalogs = Catalogs::new(b"[]", b"[]", br#"{"hits":{"hits":[]}}"#)?;
        let output = catalogs
            .command(&sandbox, &[command, "nothing", "--json"])
            .output()?;
        assert_eq!(output.status.code(), Some(10));
        let document = json(&output)?;
        assert_eq!(document["errors"][0]["kind"], "reference.unresolved");
        assert_eq!(
            document["errors"][0]["message"],
            "found no dataset matching \"nothing\""
        );
        assert!(
            document["errors"][0]["help"]
                .as_str()
                .unwrap_or_default()
                .contains("try other words")
        );
    }
    assert!(!sandbox.work().join("data.toml").exists());
    Ok(())
}

#[test]
fn a_failed_catalog_is_a_warning_in_json() -> Result {
    let sandbox = Sandbox::new()?;
    let catalogs = Catalogs::new(HF, b"broken json", ZENODO)?;
    let output = catalogs
        .command(&sandbox, &["search", "iris", "--json"])
        .output()?;
    assert!(output.status.success());
    let document = json(&output)?;
    assert_eq!(
        document["result"]["candidates"].as_array().map(Vec::len),
        Some(6),
        "{document}"
    );
    assert!(
        crate::support::warning(&document, "search.partial")["message"]
            .as_str()
            .unwrap_or_default()
            .starts_with("kaggle search failed:"),
        "{document}"
    );
    Ok(())
}

/// the stop ends add as it ends search, with exit 130, no warning about the catalog it cut short
/// and no choice from the others' matches.
#[cfg(unix)]
#[test]
fn a_first_stop_while_a_catalog_searches_ends_add() -> Result {
    use std::io::BufRead as _;

    use crate::support::Part;

    let sandbox = Sandbox::new()?;
    let (hf, kaggle) = (serve(&[HF])?, serve(&[KAGGLE])?);
    let (_release, held) = std::sync::mpsc::channel();
    let zenodo = Server::start("/", vec![vec![Part::Wait(held)]])?;
    let others = others(NOTHING_MORE)?;
    let mut command = sandbox.command(&["-vv", "add", "iris"]);
    for (variable, catalog) in &others {
        command.env(variable, &catalog.url);
    }
    let mut child = command
        .env("FETCHLOOM_TEST_HF_API", &hf.url)
        .env("FETCHLOOM_TEST_KAGGLE_API", &kaggle.url)
        .env("FETCHLOOM_TEST_ZENODO_API", &zenodo.url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    let stream = child.stderr.take().ok_or("no stderr")?;
    let (heard, lines) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut told = String::new();
        for line in std::io::BufReader::new(stream)
            .lines()
            .map_while(std::io::Result::ok)
        {
            let _ = heard.send(line.clone());
            told.push_str(&line);
            told.push('\n');
        }
        told
    });
    let mut answers = 0;
    while answers < 2 {
        let line = lines.recv_timeout(std::time::Duration::from_mins(1))?;
        if line.contains("net::api: answer") {
            answers += 1;
        }
    }
    zenodo.wait_for_requests(1)?;
    let sent = std::process::Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()?;
    assert!(sent.success());
    let status = child.wait()?;
    let stderr = reader.join().map_err(|_| "reading stderr failed")?;
    assert_eq!(status.code(), Some(130), "{stderr}");
    assert!(stderr.contains("Stopped"), "{stderr}");
    assert!(!stderr.contains("warning:"), "{stderr}");
    assert!(!sandbox.work().join("data.toml").exists(), "{stderr}");
    Ok(())
}

#[test]
fn offline_search_uses_the_existing_offline_error() -> Result {
    let sandbox = Sandbox::new()?;
    for command in ["add", "get", "search"] {
        let output = sandbox.run(&[command, "iris", "--offline", "--json"])?;
        assert_eq!(output.status.code(), Some(20));
        assert_eq!(json(&output)?["errors"][0]["kind"], "offline.missing");
    }
    Ok(())
}

#[test]
fn search_has_lowercase_help_and_is_a_help_topic() -> Result {
    let sandbox = Sandbox::new()?;
    let output = sandbox.run(&["search", "--help"])?;
    assert!(output.status.success());
    assert!(text(&output.stdout)?.contains("usage: fetchloom search [options] <words>..."));
    assert_eq!(output.stdout, sandbox.run(&["help", "search"])?.stdout);
    let help = text(&output.stdout)?;
    command_help().bind(|| insta::assert_snapshot!(help));
    Ok(())
}

#[test]
fn even_one_match_needs_a_person_to_choose() -> Result {
    let sandbox = Sandbox::new()?;
    let catalogs = Catalogs::new(
        br#"[{"id":"scikit-learn/iris"}]"#,
        b"[]",
        br#"{"hits":{"hits":[]}}"#,
    )?;
    let output = catalogs
        .command(&sandbox, &["add", "iris", "--yes", "--json"])
        .output()?;
    assert_eq!(output.status.code(), Some(10));
    let document = json(&output)?;
    assert_eq!(document["errors"][0]["kind"], "reference.ambiguous");
    assert_eq!(
        document["result"]["candidates"].as_array().map(Vec::len),
        Some(1)
    );
    assert!(!sandbox.work().join("data.toml").exists());
    Ok(())
}

#[test]
fn server_titles_are_clipped_and_cannot_control_the_terminal() -> Result {
    let sandbox = Sandbox::new()?;
    let kaggle = serde_json::to_vec(&serde_json::json!([{
        "ref":"uciml/iris", "title": format!("iris\x1b[2J {}", "long ".repeat(40))
    }]))?;
    let catalogs = Catalogs::new(b"[]", &kaggle, br#"{"hits":{"hits":[]}}"#)?;
    let output = catalogs.command(&sandbox, &["get", "iris"]).output()?;
    assert_eq!(output.status.code(), Some(10));
    let stderr = text(&output.stderr)?;
    assert!(!stderr.contains('\x1b'));
    // a control character in a title becomes a space, so it neither acts nor shifts the columns
    assert!(stderr.contains("iris [2J long"), "{stderr}");
    assert!(!stderr.contains(&"long ".repeat(15)));
    Ok(())
}

#[test]
fn prefixed_references_and_bare_dois_are_not_search_words() -> Result {
    let sandbox = Sandbox::new()?;
    for reference in ["zenodo:abc", "https://example.org/iris", "10.5281/zenodo.1"] {
        let output = sandbox.run(&["get", reference, "--offline"])?;
        assert!(!output.status.success());
        assert!(!text(&output.stderr)?.contains("Searching"));
    }
    Ok(())
}

#[test]
fn a_local_path_or_name_is_refused_without_a_request() -> Result {
    let sandbox = Sandbox::new()?;
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    std::fs::write(sandbox.work().join("flowers.csv"), b"a,b\n")?;
    std::fs::create_dir(sandbox.work().join("iris"))?;
    let absolute = sandbox.work().join("flowers.csv").display().to_string();
    // add imports what a path names, and finds nothing at these
    for (args, code, kind) in [
        (["add", "~/flowers.csv"], 2, "usage"),
        (["add", "C:\\data\\flowers.csv"], 2, "usage"),
        (["get", absolute.as_str()], 10, "reference.invalid"),
        (["get", "./flowers.csv"], 10, "reference.invalid"),
        (["get", "file:///etc/hostname"], 10, "reference.invalid"),
        (["search", "./flowers.csv"], 2, "usage"),
        (["add", "iris"], 2, "usage"),
        (["get", "flowers.csv"], 2, "usage"),
    ] {
        let output = catalogs
            .command(&sandbox, &[&["--json"], &args[..]].concat())
            .output()?;
        let document = json(&output)?;
        assert_eq!(output.status.code(), Some(code), "{args:?}: {document}");
        assert_eq!(document["errors"][0]["kind"], kind, "{args:?}");
        assert_eq!(document["work"]["requests"], 0, "{args:?}");
    }
    let path = json(
        &catalogs
            .command(&sandbox, &["--json", "get", "./flowers.csv"])
            .output()?,
    )?;
    assert_eq!(
        path["errors"][0]["message"],
        "\"./flowers.csv\" is a path on this machine, and fetchloom downloads data from links, DOIs and ids"
    );
    let name = json(
        &catalogs
            .command(&sandbox, &["--json", "add", "iris"])
            .output()?,
    )?;
    assert_eq!(
        name["errors"][0]["message"],
        "\"iris\" is a folder here, so fetchloom did not search for it"
    );
    assert_eq!(
        name["errors"][0]["help"],
        "run `fetchloom add ./iris` to pin it, or `fetchloom search iris` to search"
    );
    assert_eq!(
        name["errors"][0]["fix"],
        serde_json::Value::Null,
        "which of the two the person meant is theirs to say"
    );
    for catalog in [&catalogs.hf, &catalogs.kaggle, &catalogs.zenodo]
        .into_iter()
        .chain(catalogs.others.iter().map(|(_, catalog)| catalog))
    {
        assert_eq!(catalog.requests(), Vec::<String>::new());
    }
    assert!(!sandbox.work().join("data.toml").exists());
    assert!(!sandbox.work().join(".fetchloom").exists());
    Ok(())
}

/// a name of a folder here never goes out as search words in the quotes a shell kept, and, where `\`
/// is no separator, a windows-style path to it gets the near name with `/`. a path pasted with its
/// own quotes, as windows' copy as path gives one inside a string, is told so, with the line meant.
#[test]
fn a_folder_here_in_quotes_or_backslashes_never_reaches_a_catalog() -> Result {
    let sandbox = Sandbox::new()?;
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    std::fs::create_dir_all(sandbox.work().join("flowers"))?;
    let whole = sandbox.work().join("flowers").display().to_string();
    let quoted_whole = format!("\"{whole}\"");
    let pasted = |path: &str| {
        (
            format!("the path {path} came with quotes around it"),
            format!(
                "quotes typed inside a quoted word stay in it: did you mean `fetchloom --json add {path}`?"
            ),
        )
    };
    let (relative, relative_help) = pasted("./flowers");
    let (absolute, absolute_help) = pasted(&whole);
    let mut cases = vec![
        (
            "\"flowers\"",
            "\"flowers\" is a folder here, so fetchloom did not search for it".to_owned(),
            "run `fetchloom add ./flowers` to pin it, or `fetchloom search flowers` to search"
                .to_owned(),
        ),
        ("'./flowers'", relative, relative_help),
    ];
    // a windows path may need quotes of its own in the line meant
    if cfg!(not(windows)) {
        cases.extend([
            (quoted_whole.as_str(), absolute, absolute_help),
            (
                ".\\flowers",
                "there is no file or folder \".\\flowers\"".to_owned(),
                "did you mean `fetchloom --json add ./flowers`?".to_owned(),
            ),
            (
                "flowers\\",
                "there is no file or folder \"flowers\\\" here".to_owned(),
                "did you mean `fetchloom --json add ./flowers`? or run `fetchloom search flowers` to search for these words".to_owned(),
            ),
        ]);
    }
    for (typed, message, help) in cases {
        let output = catalogs
            .command(&sandbox, &["--json", "add", typed])
            .output()?;
        let document = json(&output)?;
        assert_eq!(output.status.code(), Some(2), "{typed}: {document}");
        let error = &document["errors"][0];
        assert_eq!(error["message"], message, "{typed}");
        assert_eq!(error["help"], help, "{typed}");
        assert_eq!(document["work"]["requests"], 0, "{typed}");
    }
    assert_eq!(catalogs.hf.requests(), Vec::<String>::new());
    Ok(())
}

/// a word written as a path that names nothing here, such as a typo of a folder, is refused on
/// this machine with the near name, and `search` stays the way to look such words up on purpose.
#[test]
fn a_mistyped_path_never_reaches_a_catalog() -> Result {
    let sandbox = Sandbox::new()?;
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    std::fs::create_dir_all(sandbox.work().join("flowers"))?;
    std::fs::create_dir_all(sandbox.work().join("patients"))?;
    std::fs::write(sandbox.work().join("patients/visit.csv"), b"id\n1\n")?;
    let search = |words: &str| format!("run `fetchloom search {words}` to search for these words");
    for (args, help) in [
        (
            &["add", "flowerz/", "--offline"][..],
            format!(
                "did you mean `fetchloom --json add ./flowers --offline`? or {}",
                search("flowerz/")
            ),
        ),
        (
            &["add", "patients/visits.csv"],
            format!(
                "did you mean `fetchloom --json add ./patients/visit.csv`? or {}",
                search("patients/visits.csv")
            ),
        ),
        (
            &["add", "nonexistent.csv"],
            format!("check the path, or {}", search("nonexistent.csv")),
        ),
        (
            &["add", "zenodo.org/records/3608990", "--dry-run"],
            "did you mean `fetchloom --json add https://zenodo.org/records/3608990 --dry-run`? a link starts with https://".to_owned(),
        ),
        (
            &["get", "huggingface.co/datasets/scikit-learn/iris"],
            "did you mean `fetchloom --json get https://huggingface.co/datasets/scikit-learn/iris`? a link starts with https://".to_owned(),
        ),
        (
            &["get", "nonexistent.csv"],
            format!(
                "give a link, a DOI or an id, or {}",
                search("nonexistent.csv")
            ),
        ),
    ] {
        let output = catalogs
            .command(&sandbox, &[&["--json"], args].concat())
            .output()?;
        let document = json(&output)?;
        assert_eq!(output.status.code(), Some(2), "{args:?}: {document}");
        let error = &document["errors"][0];
        assert_eq!(
            error["message"],
            format!("there is no file or folder \"{}\" here", args[1]),
            "{args:?}"
        );
        assert_eq!(error["help"], help, "{args:?}");
        assert_eq!(error["fix"], serde_json::Value::Null, "{args:?}");
        assert_eq!(document["work"]["requests"], 0, "{args:?}");
    }
    for catalog in [&catalogs.hf, &catalogs.kaggle, &catalogs.zenodo]
        .into_iter()
        .chain(catalogs.others.iter().map(|(_, catalog)| catalog))
    {
        assert_eq!(catalog.requests(), Vec::<String>::new());
    }
    let searched = catalogs
        .command(&sandbox, &["--json", "search", "nonexistent.csv"])
        .output()?;
    assert_eq!(
        searched.status.code(),
        Some(0),
        "{}",
        text(&searched.stdout)?
    );
    assert_eq!(catalogs.hf.requests().len(), 1);
    Ok(())
}

/// a match's time counts files as a download plan does: zenodo's 23233774 lists two, as long as the
/// larger alone, 1074.6 s; hugging face counts none, so 81.7 GiB spreads over 4 streams, 20925.8 s.
#[test]
fn a_match_without_a_file_count_spreads_over_the_hosts_downloads() -> Result {
    let sandbox = Sandbox::new()?;
    let speeds = sandbox.speeds();
    std::fs::create_dir_all(speeds.parent().ok_or("no folder")?)?;
    std::fs::write(
        &speeds,
        r#"{"hosts":{"huggingface.co":{"rate":1048576.0,"overhead":0.5,"heard":1},"zenodo.org":{"rate":1048576.0,"overhead":0.5,"heard":1}}}"#,
    )?;
    let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
    let mut command = catalogs.command(&sandbox, &["--json", "search", "iris"]);
    command
        .env("FETCHLOOM_JOBS", "8")
        .env("FETCHLOOM_HOST_JOBS", "4");
    let document = json(&command.output()?)?;
    let seconds = |reference: &str| {
        document["result"]["candidates"]
            .as_array()
            .and_then(|found| found.iter().find(|found| found["reference"] == reference))
            .map(|found| found["time"]["seconds"].clone())
    };
    assert_eq!(seconds("zenodo:23233774"), Some(1075.into()), "{document}");
    assert_eq!(
        seconds("hf:datasets/fatdove/Iris_Database"),
        Some(20926.into()),
        "{document}"
    );
    Ok(())
}

/// a match has a time once this machine remembers its host's speed, at a terminal and in
/// `--json`, other sites' staying blank; at 80 columns the times give way to the titles and the
/// rows still fit.
#[test]
fn a_remembered_host_times_its_sites_matches() -> Result {
    let sandbox = Sandbox::new()?;
    let searched = |args: &[&str]| -> Result<Vec<serde_json::Value>> {
        let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
        let document = json(&catalogs.command(&sandbox, args).output()?)?;
        Ok(document["result"]["candidates"]
            .as_array()
            .ok_or("no candidates")?
            .clone())
    };
    let fresh = searched(&["--json", "search", "iris"])?;
    assert!(
        fresh.iter().all(|found| found["time"].is_null()),
        "{fresh:?}"
    );
    let speeds = sandbox.speeds();
    std::fs::create_dir_all(speeds.parent().ok_or("no folder")?)?;
    std::fs::write(
        &speeds,
        r#"{"hosts":{"huggingface.co":{"rate":100.0,"overhead":0.5,"heard":1}}}"#,
    )?;
    let known = searched(&["--json", "search", "iris"])?;
    let timed: Vec<&serde_json::Value> = known
        .iter()
        .filter(|found| !found["time"].is_null())
        .collect();
    assert!(!timed.is_empty(), "{known:?}");
    for found in &timed {
        assert_eq!(found["source"], "hugging face", "{found}");
        assert_eq!(found["time"]["bound"], "about", "{found}");
        assert!(found["time"]["seconds"].is_u64(), "{found}");
    }
    #[cfg(target_os = "linux")]
    for columns in [120, 80] {
        let catalogs = Catalogs::new(HF, KAGGLE, ZENODO)?;
        let command = catalogs.command(&sandbox, &["search", "iris"]);
        let size = format!("rows 40 cols {columns}");
        let Some((_, screen)) = crate::support::typed(&sandbox.work(), &command, &size, "", "")?
        else {
            return Ok(());
        };
        let rows: Vec<&str> = screen
            .lines()
            .map(|line| line.trim_matches('\r'))
            .filter(|line| line.starts_with("            ") && line.contains(':'))
            .collect();
        assert!(!rows.is_empty(), "{screen}");
        assert!(
            rows.iter().all(|row| row.chars().count() <= columns),
            "{screen}"
        );
        assert!(
            rows.iter()
                .any(|row| row.contains("zenodo:23233774") && row.contains("IRIS")),
            "{columns}: {screen}"
        );
        assert_eq!(
            rows.iter()
                .any(|row| row.contains(" about ") || row.contains(" under 10 s")),
            columns == 120,
            "{screen}"
        );
    }
    Ok(())
}
