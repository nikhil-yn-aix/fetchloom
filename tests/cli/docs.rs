//! the documentation against the binary: options on their pages, real commands and options in the
//! agent guides, only real ones in shell examples, every setting, each JSON result, the exit codes
//! and the files on the code map. each page is held to the binary in one test.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::support::{Result, Sandbox, json, text};

/// the options each command family accepts, and the global ones, as `help --json` teaches them.
struct Cli {
    global: BTreeSet<String>,
    families: BTreeMap<String, BTreeSet<String>>,
    commands: Vec<(String, Vec<String>)>,
}

fn cli() -> Result<Cli> {
    let output = Sandbox::new()?.run(&["help", "--json"])?;
    let document = json(&output)?;
    let result = &document["result"];
    let names = |arguments: &serde_json::Value| -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        for argument in arguments.as_array().into_iter().flatten() {
            for key in ["name", "short"] {
                if let Some(name) = argument[key].as_str().filter(|name| name.starts_with('-')) {
                    names.insert(name.to_owned());
                }
            }
        }
        names
    };
    let global = names(&result["options"]);
    let mut families: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut commands = Vec::new();
    for command in result["commands"].as_array().into_iter().flatten() {
        let name = command["name"]
            .as_str()
            .ok_or("a command without a name")?
            .to_owned();
        let options = names(&command["arguments"]);
        let mut words = name.split(' ');
        let family = words.next().unwrap_or_default().to_owned();
        let entry = families.entry(family).or_default();
        entry.extend(options.iter().cloned());
        entry.extend(words.map(str::to_owned));
        commands.push((name, options.into_iter().collect()));
    }
    Ok(Cli {
        global,
        families,
        commands,
    })
}

/// what `fetchloom help <topic>` prints.
fn topic(name: &str) -> Result<String> {
    text(&Sandbox::new()?.run(&["help", name])?.stdout)
}

fn repository() -> PathBuf {
    crate::support::workspace().to_path_buf()
}

fn markdown(folder: &Path, found: &mut Vec<PathBuf>) -> Result {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            markdown(&path, found)?;
        } else if path.extension().is_some_and(|extension| extension == "md") {
            found.push(path);
        }
    }
    Ok(())
}

/// pages a user or an agent reads: the user guide, the front page and the agent guides.
fn user_pages() -> Result<Vec<PathBuf>> {
    let root = repository();
    let mut pages = Vec::new();
    markdown(&root.join("docs/user"), &mut pages)?;
    pages
        .extend(["README.md", "llms.txt", "skills/fetchloom/SKILL.md"].map(|page| root.join(page)));
    pages.sort();
    Ok(pages)
}

/// lines inside fenced shell examples, with their line numbers.
fn shell_lines(text: &str) -> Vec<(usize, String)> {
    let mut lines = Vec::new();
    let mut shell = None;
    for (number, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        if let Some(language) = trimmed.strip_prefix("```") {
            shell = match shell {
                Some(_) => None,
                None => Some(matches!(
                    language.trim(),
                    "sh" | "bash" | "shell" | "console" | "powershell"
                )),
            };
        } else if shell == Some(true) {
            lines.push((number + 1, trimmed.to_owned()));
        }
    }
    lines
}

/// shell words up to the first comment, pipe or command separator, without their quotes.
fn words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    for character in line.chars() {
        match (quote, character) {
            (Some(open), c) if c == open => quote = None,
            (None, '"' | '\'') => quote = Some(character),
            (None, '#' | '|' | ';' | '&') if word.is_empty() => break,
            (None, c) if c.is_whitespace() => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            (Some(_) | None, c) => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    let redirect = |word: &String| {
        word.trim_start_matches(|c: char| c.is_ascii_digit())
            .starts_with(['>', '<'])
    };
    words.truncate(words.iter().position(redirect).unwrap_or(words.len()));
    words
}

#[test]
fn every_option_is_on_its_command_page() -> Result {
    let cli = cli()?;
    let mut missing = Vec::new();
    for (name, options) in &cli.commands {
        if name == "help" {
            continue;
        }
        let family = name.split(' ').next().unwrap_or_default();
        let page = repository().join(format!("docs/user/commands/{family}.md"));
        let text = fs::read_to_string(&page).map_err(|err| format!("{}: {err}", page.display()))?;
        for word in name
            .split(' ')
            .skip(1)
            .chain(options.iter().map(String::as_str))
        {
            if !text.contains(word) {
                missing.push(format!(
                    "{family}.md does not mention {word} of `fetchloom {name}`"
                ));
            }
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
    Ok(())
}

/// each command of `help --json` has its page, and the cache page has the headings `cache gc` and
/// `cache verify` print as `#gc` and `#verify`, so no `--help` footer points at nothing.
#[test]
fn every_command_has_its_page_and_the_cache_page_its_anchors() -> Result {
    let cli = cli()?;
    let commands = repository().join("docs/user/commands");
    let mut missing = Vec::new();
    for family in cli.families.keys() {
        if !commands.join(format!("{family}.md")).is_file() {
            missing.push(format!("docs/user/commands/{family}.md does not exist"));
        }
    }
    let cache = fs::read_to_string(commands.join("cache.md")).unwrap_or_default();
    let anchors: BTreeSet<String> = cache
        .lines()
        .filter_map(|line| line.strip_prefix('#'))
        .map(|heading| {
            heading
                .trim_start_matches('#')
                .trim()
                .to_lowercase()
                .replace(' ', "-")
        })
        .collect();
    for anchor in ["gc", "verify"] {
        if !anchors.contains(anchor) {
            missing.push(format!(
                "docs/user/commands/cache.md has no heading for #{anchor}"
            ));
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
    Ok(())
}

/// the global options table lists each global option and no other, besides the `--dry-run` that
/// most commands take themselves.
#[test]
fn the_global_options_table_lists_the_global_options() -> Result {
    let cli = cli()?;
    let page = fs::read_to_string(repository().join("docs/user/commands/global-options.md"))?;
    let mut listed = BTreeSet::new();
    for row in page
        .lines()
        .skip_while(|line| !line.starts_with("| option |"))
        .skip(2)
        .take_while(|line| line.starts_with('|'))
    {
        let cell = row
            .trim_start_matches('|')
            .split('|')
            .next()
            .unwrap_or_default();
        for span in cell.split('`').skip(1).step_by(2) {
            let word = span.split(' ').next().unwrap_or_default();
            // `-vv` is `-v` said twice
            let repeated = word.strip_prefix('-').and_then(|letters| {
                let first = letters.chars().next()?;
                (letters.len() > 1 && letters.chars().all(|c| c == first)).then_some(first)
            });
            listed.insert(repeated.map_or_else(|| word.to_owned(), |letter| format!("-{letter}")));
        }
    }
    let per_command = ["-n", "--dry-run"];
    for option in per_command {
        assert!(
            cli.commands
                .iter()
                .any(|(_, options)| options.iter().any(|known| known == option)),
            "{option} is no command's option"
        );
    }
    let unknown: Vec<&String> = listed
        .iter()
        .filter(|option| !cli.global.contains(*option) && !per_command.contains(&option.as_str()))
        .collect();
    assert!(
        unknown.is_empty(),
        "the table lists {unknown:?}, which no global option is"
    );
    let unlisted: Vec<&String> = cli.global.difference(&listed).collect();
    assert!(unlisted.is_empty(), "the table lacks {unlisted:?}");
    Ok(())
}

/// the code spans of a text outside fenced blocks, which `shell_examples_use_real_commands_and_options`
/// reads.
fn inline_code(text: &str) -> Vec<&str> {
    let mut fenced = false;
    let mut spans = Vec::new();
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if !fenced {
            spans.extend(line.split('`').skip(1).step_by(2));
        }
    }
    spans
}

/// the options in a code span, as `--name` or `-n`, not a hyphen inside a word.
fn options_in(span: &str) -> Vec<&str> {
    span.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .filter(|word| {
            let name = word
                .strip_prefix("--")
                .or_else(|| word.strip_prefix('-').filter(|short| short.len() == 1));
            name.is_some_and(|name| name.starts_with(|c: char| c.is_ascii_alphabetic()))
        })
        .collect()
}

/// an agent that reads only its skill or llms.txt must not meet a command or option fetchloom lacks.
/// the spans checked are `fetchloom ...` ones, bare options and commands' own words, so another
/// tool's flags, as in `sha256sum -c`, are left alone.
#[test]
fn the_agent_guides_name_only_real_commands_and_options() -> Result {
    let cli = cli()?;
    let plain = |word: &&str| word.chars().all(|c| c.is_ascii_lowercase());
    let family = |word: &str| {
        cli.commands
            .iter()
            .any(|(name, _)| name.split(' ').next() == Some(word))
    };
    let mut wrong = Vec::new();
    for guide in ["skills/fetchloom/SKILL.md", "llms.txt"] {
        let text = fs::read_to_string(repository().join(guide))?;
        for span in inline_code(&text) {
            let words: Vec<&str> = span.split_whitespace().collect();
            let Some(first) = words.first().copied() else {
                continue;
            };
            let mut own = None;
            if first == "fetchloom" {
                let command = [2, 1].into_iter().find_map(|count| {
                    let name = words.get(1..=count)?.join(" ");
                    cli.commands.iter().find(|(known, _)| *known == name)
                });
                let invented = match command {
                    None => words.get(1).is_some_and(plain),
                    Some((name, _)) => {
                        let subcommands = format!("{name} ");
                        !name.contains(' ')
                            && words.get(2).is_some_and(plain)
                            && cli
                                .commands
                                .iter()
                                .any(|(known, _)| known.starts_with(&subcommands))
                    }
                };
                if invented {
                    wrong.push(format!("{guide}: `{span}` names a command fetchloom lacks"));
                    continue;
                }
                own = command.map(|(_, options)| options);
            } else if !first.starts_with('-') && !family(first) {
                continue;
            }
            for option in options_in(span) {
                let real = cli.global.contains(option)
                    || match own {
                        Some(options) => options.iter().any(|known| known == option),
                        None => cli.families.values().any(|family| family.contains(option)),
                    };
                if !real {
                    wrong.push(format!(
                        "{guide}: `{span}` names {option}, which is no option here"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

#[test]
fn shell_examples_use_real_commands_and_options() -> Result {
    let cli = cli()?;
    let mut wrong = Vec::new();
    for page in user_pages()? {
        let text = fs::read_to_string(&page)?;
        for (number, line) in shell_lines(&text) {
            let line = line.strip_prefix("$ ").unwrap_or(&line);
            let words = words(line);
            if words.first().is_none_or(|first| first != "fetchloom") {
                continue;
            }
            let at = format!("{}:{number}", page.strip_prefix(repository())?.display());
            let mut rest = words[1..].iter().skip_while(|word| word.starts_with('-'));
            let Some(command) = rest.next() else { continue };
            let Some(known) = cli.families.get(command.as_str()) else {
                if command != "help" {
                    wrong.push(format!("{at}: `fetchloom {command}` is not a command"));
                }
                continue;
            };
            for word in &words[1..] {
                let flag = word.split('=').next().unwrap_or(word);
                let option = flag.starts_with("--") || (flag.len() == 2 && flag.starts_with('-'));
                if option
                    && !known.contains(flag)
                    && !cli.global.contains(flag)
                    && !["--help", "-h", "--version", "-V"].contains(&flag)
                {
                    wrong.push(format!("{at}: `fetchloom {command}` has no option {flag}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

/// `FETCHLOOM_` names in a text, without the bare prefix.
fn settings(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut rest = text;
    while let Some(at) = rest.find("FETCHLOOM_") {
        let tail = &rest[at..];
        let end = tail
            .find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
            .unwrap_or(tail.len());
        let name = tail[..end].trim_end_matches('_');
        if name.len() > "FETCHLOOM_".len() {
            found.insert(name.to_owned());
        }
        rest = &tail[end.max(1)..];
    }
    found
}

/// the words of `text` shaped like an environment variable, as `HF_TOKEN` or `NETRC`.
fn variable_words(text: &str) -> BTreeSet<&str> {
    text.split(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
        .filter(|word| word.starts_with(|c: char| c.is_ascii_uppercase()))
        .filter(|word| word.contains('_') || *word == "NETRC")
        .collect()
}

#[test]
fn every_setting_is_documented_and_every_documented_one_is_read() -> Result {
    let root = repository();
    let mut sources = Vec::new();
    collect_rust(&root.join("src"), &mut sources)?;
    let mut read = BTreeSet::new();
    for source in &sources {
        let text = fs::read_to_string(source)?;
        for name in settings(&text) {
            // test hooks and build-time stamps are not user settings
            let build_time = text.contains(&format!("option_env!(\"{name}\")"));
            if !name.starts_with("FETCHLOOM_TEST_") && !build_time {
                read.insert(name);
            }
        }
    }
    let installers: BTreeSet<String> = ["install.sh", "install.ps1"]
        .iter()
        .map(|name| fs::read_to_string(root.join(name)))
        .collect::<std::io::Result<Vec<_>>>()?
        .iter()
        .flat_map(|text| settings(text))
        .collect();
    let page = "docs/user/reference/environment.md";
    let environment = fs::read_to_string(root.join(page))?;
    let mut problems: Vec<String> = read
        .iter()
        .filter(|name| !environment.contains(name.as_str()))
        .map(|name| format!("{name} is read by fetchloom but not in {page}"))
        .collect();
    // the help topic names the variables the page does, and each other one it names is on the page
    let environment_topic = topic("environment")?;
    if settings(&environment_topic) != settings(&environment) {
        problems.push(format!(
            "the environment topic and {page} name different FETCHLOOM_ variables"
        ));
    }
    for name in variable_words(&environment_topic) {
        if !name.starts_with("FETCHLOOM_") && !environment.contains(&format!("`{name}`")) {
            problems.push(format!(
                "the environment topic names {name}, which {page} does not"
            ));
        }
    }
    let mut documented = BTreeSet::new();
    for page in user_pages()? {
        documented.extend(settings(&fs::read_to_string(page)?));
    }
    for name in documented {
        if !read.contains(&name)
            && !installers.contains(&name)
            && !name.starts_with("FETCHLOOM_TEST_")
        {
            problems.push(format!(
                "the user docs name {name}, which neither fetchloom nor its installers read"
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    Ok(())
}

/// `completions` is left out, since its `--json` is always a usage error.
/// the kinds a warning has, which the match of `Warning::name` names all of.
fn warning_kinds(source: &str) -> BTreeSet<&str> {
    source
        .lines()
        .skip_while(|line| !line.contains("fn name(self)"))
        .take_while(|line| *line != "    }")
        .filter_map(|line| line.split_once("=> \"")?.1.strip_suffix("\","))
        .collect()
}

#[test]
fn the_json_reference_has_every_command_result_and_warning_kind() -> Result {
    let cli = cli()?;
    let root = repository();
    let page = fs::read_to_string(root.join("docs/user/reference/json-output.md"))?;
    let listed: BTreeSet<&str> = page
        .lines()
        .skip_while(|line| *line != "## Command results")
        .skip_while(|line| !line.starts_with('|'))
        .take_while(|line| line.starts_with('|'))
        .filter_map(|row| row.split('|').nth(1))
        .flat_map(|cell| cell.split('`').skip(1).step_by(2))
        .collect();
    let missing: Vec<&str> = cli
        .commands
        .iter()
        .map(|(name, _)| name.as_str())
        .filter(|name| *name != "completions" && !listed.contains(name))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/user/reference/json-output.md has no result row for {missing:?}"
    );
    let warnings = fs::read_to_string(root.join("src/output/warning.rs"))?;
    let named = warning_kinds(&warnings);
    assert!(named.len() > 50, "{named:?}");
    let documented: BTreeSet<&str> = page
        .lines()
        .skip_while(|line| *line != "## Warning kinds")
        .skip_while(|line| !line.starts_with("| `"))
        .take_while(|line| line.starts_with('|'))
        .filter_map(|row| row.split('`').nth(1))
        .collect();
    assert_eq!(
        documented, named,
        "docs/user/reference/json-output.md and Warning::name differ"
    );
    Ok(())
}

/// the kinds `help agents` gives with their exit codes, a line of its table starting a code or
/// going on with the one above.
fn agent_kinds(agents: &str) -> Vec<(u8, String)> {
    let mut code = 0;
    let mut found = Vec::new();
    for line in agents
        .lines()
        .skip_while(|line| !line.starts_with("errors[0].kind"))
        .skip(1)
        .take_while(|line| line.starts_with("  "))
    {
        let (number, kinds) = line.trim().split_once("  ").unwrap_or(("", line));
        if let Ok(number) = number.parse() {
            code = number;
        }
        for kind in kinds
            .split(',')
            .map(str::trim)
            .filter(|kind| !kind.is_empty())
        {
            found.push((code, kind.to_owned()));
        }
    }
    found
}

/// the kinds and codes exit-codes.md gives: each cell of backticked names after the code, in
/// the table that starts with `header`.
fn documented_kinds(page: &str, header: &str) -> Vec<(Option<u8>, String)> {
    let mut found = Vec::new();
    for row in page
        .lines()
        .skip_while(|line| !line.starts_with(header))
        .skip(2)
        .take_while(|line| line.starts_with("| "))
    {
        let cells: Vec<&str> = row.split('|').map(str::trim).collect();
        let code = cells[1].parse::<u8>().ok();
        let names = if code.is_some() { cells[2] } else { cells[1] };
        for name in names.split('`').skip(1).step_by(2) {
            found.push((code, name.to_owned()));
        }
    }
    found
}

/// the page gives each kind its exit code and next step and no kind that does not exist, and
/// the help topic says what the page says of each code. a kind is listed by its name, or as one
/// of a family such as `network.*`.
#[test]
fn the_exit_codes_page_matches_the_kinds_and_the_topic() -> Result {
    let page = fs::read_to_string(repository().join("docs/user/reference/exit-codes.md"))?;
    let kinds = agent_kinds(&topic("agents")?);
    assert!(kinds.len() > 20, "{kinds:?}");
    let mut coded: Vec<(Option<u8>, String)> = kinds
        .iter()
        .map(|(code, name)| (Some(*code), name.clone()))
        .collect();
    coded.sort();
    let mut by_code = documented_kinds(&page, "| Exit |");
    by_code.sort();
    assert_eq!(by_code, coded, "the exit codes of exit-codes.md");
    let mut named: Vec<&str> = kinds.iter().map(|(_, name)| name.as_str()).collect();
    named.sort_unstable();
    let mut steps: Vec<String> = documented_kinds(&page, "| Kind |")
        .into_iter()
        .map(|(_, name)| name)
        .collect();
    steps.sort();
    assert_eq!(steps, named, "the kinds with a next step in exit-codes.md");
    let topic = topic("exit-codes")?;
    for line in page.lines().filter(|line| line.starts_with("| ")) {
        let Some(code) = line[2..]
            .split(' ')
            .next()
            .filter(|code| code.parse::<u8>().is_ok())
        else {
            continue;
        };
        let said: String = topic
            .lines()
            .skip_while(|row| !row.trim_start().starts_with(&format!("{code} ")))
            .enumerate()
            .take_while(|(at, row)| *at == 0 || row.starts_with("       "))
            .map(|(_, row)| row)
            .collect();
        assert!(!said.is_empty(), "exit {code}");
        for kind in line.split('`').skip(1).step_by(2) {
            let family = kind
                .split_once('.')
                .map(|(family, _)| format!("{family}.*"));
            assert!(
                said.contains(kind) || family.is_some_and(|family| said.contains(&family)),
                "exit {code} lacks {kind}: {said}"
            );
        }
    }
    Ok(())
}

/// the code map names only files that exist, so a moved or removed file cannot leave a stale row.
#[test]
fn every_file_on_the_code_map_exists() -> Result {
    let root = repository();
    let page = "docs/dev/architecture/codemap.md";
    let text = fs::read_to_string(root.join(page))?;
    let missing: Vec<String> = text
        .lines()
        .filter_map(|line| line.strip_prefix("| `")?.split_once('`'))
        .map(|(path, _)| path)
        .filter(|path| {
            Path::new(path)
                .extension()
                .is_some_and(|extension| extension == "rs")
        })
        .filter(|path| !root.join(path).is_file())
        .map(|path| format!("{page} names {path}, which does not exist"))
        .collect();
    assert!(missing.is_empty(), "{}", missing.join("\n"));
    Ok(())
}

fn collect_rust(folder: &Path, found: &mut Vec<PathBuf>) -> Result {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_rust(&path, found)?;
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
    Ok(())
}

/// hugging face's answers for the scikit-learn iris the home page and the README add, recorded in
/// docs-site/home: the hub's api, and the server of its files.
#[cfg(all(debug_assertions, target_os = "linux"))]
fn recorded_iris() -> Result<(crate::support::Routes, crate::support::Routes)> {
    use crate::support::{Routes, file, reply};

    let recorded = repository().join("docs-site/home");
    let read = |name: &str| fs::read_to_string(recorded.join(name));
    let lock: toml::Table = read("data.lock")?.parse()?;
    let dataset = lock["dataset"]
        .as_array()
        .and_then(|datasets| datasets.first())
        .ok_or("data.lock pins no dataset")?;
    let (repo, commit) = dataset["resolved"]
        .as_str()
        .and_then(|resolved| resolved.strip_prefix("hf:datasets/"))
        .and_then(|resolved| resolved.split_once('@'))
        .ok_or("the recorded dataset is not one of hugging face's")?;
    let answer = |body: &str| {
        let length = body.len().to_string();
        reply(
            "200 OK",
            &[
                ("Content-Type", "application/json"),
                ("Content-Length", length.as_str()),
            ],
            body.as_bytes(),
        )
    };
    let hub = Routes::start(vec![
        (
            format!(
                "/api/datasets/{repo}/revision/main?expand=sha&expand=gated&expand=private&expand=tags&expand=cardData"
            ),
            answer(&read("revision.json")?),
        ),
        (
            format!("/api/datasets/{repo}/tree/{commit}?recursive=true"),
            answer(&read("tree.json")?),
        ),
    ])?;
    let mut served = Vec::new();
    for pinned in dataset["files"].as_array().ok_or("no files")? {
        let path = pinned["path"].as_str().ok_or("a file without a path")?;
        let size = pinned["size"].as_integer().ok_or("a file without a size")?;
        served.push((
            format!("/huggingface.co/datasets/{repo}/resolve/{commit}/{path}"),
            file(&vec![b'.'; usize::try_from(size)?], "\"v1\""),
        ));
    }
    Ok((hub, Routes::start(served)?))
}

/// runs `shown`'s `$ fetchloom` line in `folder` against the recorded hub, with `cache`, and checks
/// that fetchloom still prints the lines after it that a terminal keeps, but for the times.
#[cfg(all(debug_assertions, target_os = "linux"))]
fn replays(
    sandbox: &Sandbox,
    iris: &(crate::support::Routes, crate::support::Routes),
    folder: &Path,
    shown: &str,
    cache: &Path,
) -> Result {
    let (typed, said) = shown.split_once('\n').ok_or("an empty transcript")?;
    let words: Vec<&str> = typed
        .strip_prefix("$ fetchloom ")
        .ok_or("not a fetchloom command")?
        .split(' ')
        .collect();
    let output = sandbox
        .command_in(folder, &words)
        .env("FETCHLOOM_TEST_HF_API", &iris.0.url)
        .env("FETCHLOOM_TEST_HOSTS", &iris.1.url)
        .env("FETCHLOOM_CACHE", cache)
        .output()?;
    let stderr = crate::support::text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    // the transcripts were recorded on a disk that hardlinks; one that clones says cloned
    let mut printed = kept(&stderr);
    if sandbox.links()?.reflinks_read_only() {
        printed = printed.replace(" cloned from the cache", " linked to the cache");
    }
    assert_eq!(
        printed,
        kept(said),
        "{typed} no longer prints what the page shows: record the run again, as building and testing says"
    );
    Ok(())
}

/// the home page's add of hugging face's iris and a teammate's sync, replayed on linux from the
/// hub's answers in docs-site/home, still print every line a terminal keeps, but for the times.
#[cfg(all(debug_assertions, target_os = "linux"))]
#[test]
fn the_home_page_shows_what_fetchloom_prints() -> Result {
    let iris = recorded_iris()?;
    let recorded = repository().join("docs-site/home");
    let read = |name: &str| fs::read_to_string(recorded.join(name));
    let sandbox = Sandbox::new()?;
    let mine = sandbox.folder("home/iris-study")?;
    if crate::support::git(&sandbox, &mine, &["init", "-q"])?.is_none() {
        return Ok(());
    }
    replays(&sandbox, &iris, &mine, &read("add.txt")?, &sandbox.cache())?;
    let theirs = sandbox.folder("teammate/iris-study")?;
    crate::support::git(&sandbox, &theirs, &["init", "-q"])?;
    for name in ["data.toml", "data.lock"] {
        fs::copy(mine.join(name), theirs.join(name))?;
    }
    replays(
        &sandbox,
        &iris,
        &theirs,
        &read("sync.txt")?,
        &sandbox.folder("teammate-cache")?,
    )?;
    Ok(())
}

/// the README's quick start, an add in a new folder outside git, still prints every line its
/// transcript shows but the `next:` line, which goes to a person at a terminal alone.
#[cfg(all(debug_assertions, target_os = "linux"))]
#[test]
fn the_readme_shows_what_its_quick_start_prints() -> Result {
    let readme = fs::read_to_string(repository().join("README.md"))?;
    let shown = text_block(&readme, "$ mkdir iris-study && cd iris-study\n")
        .ok_or("README.md shows no quick start")?;
    let (_, shown) = shown.split_once('\n').ok_or("a quick start with no add")?;
    let shown: Vec<&str> = shown
        .lines()
        .filter(|line| !line.trim_start().starts_with("next: "))
        .collect();
    let iris = recorded_iris()?;
    let sandbox = Sandbox::new()?;
    let folder = sandbox.folder("home/iris-study")?;
    replays(
        &sandbox,
        &iris,
        &folder,
        &shown.join("\n"),
        &sandbox.cache(),
    )
}

/// data-toml.md shows the refusal of two files of one archive that are one name on a disk that
/// ignores case as an add prints it, since keeping that archive packed is the only way on.
#[test]
fn data_toml_shows_a_clash_inside_an_archive_as_add_prints_it() -> Result {
    use crate::support::{Server, file, text, zip_of};

    let page = fs::read_to_string(repository().join("docs/user/reference/data-toml.md"))?;
    let shown = text_block(&page, "error: the archive holds \"Data.csv\"")
        .ok_or("data-toml.md shows no clash inside an archive")?;
    let sandbox = Sandbox::new()?;
    let zip = zip_of(&[("Data.csv", b"a\n"), ("data.csv", b"b\n")])?;
    let server = Server::start("/case.zip", vec![file(&zip, "\"c1\"")])?;
    let added = sandbox.run(&["add", &server.url, "--as", "case"])?;
    let stderr = text(&added.stderr)?;
    assert_eq!(added.status.code(), Some(10), "{stderr}");
    assert!(
        stderr.contains(&shown),
        "data-toml.md shows\n{shown}\nwhere add printed\n{stderr}"
    );
    Ok(())
}

/// the first block of `page` fenced as text that starts with `first`, without its fences.
fn text_block(page: &str, first: &str) -> Option<String> {
    page.split("```text\n")
        .skip(1)
        .filter_map(|rest| rest.split_once("```").map(|(block, _)| block))
        .find(|block| block.starts_with(first))
        .map(str::to_owned)
}

/// the lines of `text` a terminal keeps once its bars clear, those of work under way left out, with
/// the time a line says its work took, as `in 214 ms`, as `in [time]`, and no rate after it, which a
/// transfer of a second or more adds.
#[cfg(all(debug_assertions, target_os = "linux"))]
fn kept(text: &str) -> String {
    let number =
        |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit() || c == '.');
    let took = |rest: &str| {
        rest.split_once(' ')
            .is_some_and(|(amount, unit)| matches!(unit, "ms" | "s") && number(amount))
    };
    let rate = |part: &str| {
        part.strip_suffix("/s")
            .and_then(|size| size.split_once(' '))
            .is_some_and(|(amount, _)| number(amount))
    };
    let under_way = |line: &str| {
        line.get(..11)
            .map(str::trim_start)
            .is_some_and(|verb| verb.ends_with("ing") && !verb.contains(' '))
    };
    text.lines()
        .filter(|line| !under_way(line))
        .map(|line| match line.rsplit_once(" · ") {
            Some((before, after)) if rate(after) => before,
            _ => line,
        })
        .map(|line| match line.rsplit_once(" in ") {
            Some((before, rest)) if took(rest) => format!("{before} in [time]"),
            _ => line.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}
