//! the version, the welcome, help and usage errors.

use serde_json::Value;

use crate::support::{Result, Sandbox, command_help, text};

/// `--version` prints the package version.
#[test]
fn version_prints_the_package_version() -> Result {
    let output = Sandbox::new()?.run(&["--version"])?;
    assert!(output.status.success());
    assert_eq!(
        text(&output.stdout)?,
        format!("fetchloom {}\n", env!("CARGO_PKG_VERSION"))
    );
    Ok(())
}

/// the commit, which a bug report needs, shows with `-v` and in the json with or without it; a
/// test build always comes from a git checkout.
#[test]
fn the_version_names_the_commit_it_was_built_from() -> Result {
    let sandbox = Sandbox::new()?;
    let said = text(&sandbox.run(&["--version", "-v"])?.stdout)?;
    let commit = said
        .split(" \u{b7} commit ")
        .nth(1)
        .and_then(|rest| rest.split(' ').next())
        .ok_or("no commit")?;
    assert!(
        matches!(commit.len(), 40 | 64) && commit.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{said}"
    );
    for args in [&["--version", "--json"][..], &["--version", "-v", "--json"]] {
        let document: Value = serde_json::from_slice(&sandbox.run(args)?.stdout)?;
        assert_eq!(document["result"]["commit"], commit, "{args:?}");
    }
    Ok(())
}

/// `help_opens_with_examples_not_the_welcome` holds what comes above the usage line.
#[test]
fn help_lists_every_command() -> Result {
    let output = Sandbox::new()?.run(&["--help"])?;
    assert!(output.status.success());
    let help = text(&output.stdout)?;
    let (_, listed) = help
        .split_once("\n\nusage: ")
        .ok_or("help has no usage line")?;
    insta::assert_snapshot!(format!("usage: {listed}"));
    Ok(())
}

/// `drop -h` says what its names are and when each is freed in a few lines, leaving the rules
/// for each kind of mirror and source to its page.
#[test]
fn drop_short_help_explains_its_names_briefly() -> Result {
    let sandbox = Sandbox::new()?;
    let help = text(&sandbox.run(&["drop", "-h"])?.stdout)?;
    let arguments: Vec<&str> = help
        .lines()
        .skip_while(|line| *line != "arguments:")
        .skip(1)
        .take_while(|line| !line.is_empty())
        .collect();
    assert!(
        (1..=4).contains(&arguments.len()),
        "{} lines: {help}",
        arguments.len()
    );
    Ok(())
}

/// `help -h` is help's own page, as `help help` is, never the top command's.
#[test]
fn help_dash_h_shows_help_s_own_page() -> Result {
    let sandbox = Sandbox::new()?;
    for line in [&["help", "-h"][..], &["help", "--help"], &["help", "help"]] {
        let shown = text(&sandbox.run(line)?.stdout)?;
        assert!(
            shown.starts_with("explain the ideas behind fetchloom, or one command\n"),
            "{line:?}: {shown}"
        );
    }
    Ok(())
}

/// a word after a command that names no command under it is a usage error, exit 2, whether the
/// command takes values (`add`, `sync`) or only subcommands (`cache`); a word that does name one
/// still shows its help.
#[test]
fn help_for_an_unknown_word_after_a_command_is_a_usage_error() -> Result {
    let sandbox = Sandbox::new()?;
    for line in [
        &["help", "add", "nosuch"][..],
        &["help", "sync", "zzz"],
        &["help", "cache", "nosuch"],
        &["help", "cache", "gc", "nosuch"],
    ] {
        let output = sandbox.run(line)?;
        let stderr = text(&output.stderr)?;
        assert_eq!(output.status.code(), Some(2), "{line:?}: {stderr}");
        assert!(output.stdout.is_empty(), "{line:?}");
        assert!(stderr.contains("there is no help topic called"), "{stderr}");
    }
    for line in [&["help", "add"][..], &["help", "cache", "gc"], &["help"]] {
        let output = sandbox.run(line)?;
        assert_eq!(output.status.code(), Some(0), "{line:?}");
        assert!(!output.stdout.is_empty(), "{line:?}");
    }
    Ok(())
}

/// `-h` shows the commands a newcomer uses first, a GEO example and where the R and python helpers
/// are, or a command's examples and most used options, in one screen of 24 rows with the line
/// typed and the next prompt; `--help` keeps every option. when a line has both `-h` and
/// `--help`, the first one decides.
#[test]
fn short_help_shows_the_common_part_and_points_to_the_rest() -> Result {
    let sandbox = Sandbox::new()?;
    let short = text(&sandbox.run(&["-h"])?.stdout)?;
    let long = text(&sandbox.run(&["--help"])?.stdout)?;
    assert!(
        short.lines().count() < long.lines().count() * 2 / 3,
        "{short}"
    );
    for shown in [
        "\nexamples:\n  fetchloom add iris ",
        "\n  fetchloom add geo:GSE60450 ",
        "\n  add ",
        "\n  get ",
        "\n  sync ",
        "\nR and python helpers: https://nikhil-yn-aix.github.io/fetchloom/user/reference/\n",
    ] {
        assert!(short.contains(shown), "{shown}: {short}");
        assert!(long.contains(shown), "{shown}: {long}");
    }
    for left in ["\n  completions ", "--mirror", "--no-config", "--offline"] {
        assert!(
            !short.contains(left) && long.contains(left),
            "{left}: {short}"
        );
    }
    // a notebook that runs --json alone shows nothing while a download runs
    let below_json = long
        .lines()
        .skip_while(|line| !line.trim_start().starts_with("--json "))
        .nth(1)
        .unwrap_or_default();
    assert!(below_json.trim_start().starts_with("--progress "), "{long}");
    for command in [
        "", "add", "get", "sync", "status", "path", "list", "remove", "search",
    ] {
        let line: Vec<&str> = [command, "-h"]
            .into_iter()
            .filter(|word| !word.is_empty())
            .collect();
        let help = text(&sandbox.run(&line)?.stdout)?;
        assert!(help.lines().count() <= 22, "{command} -h:\n{help}");
    }
    for (command, rare) in [
        (
            "add",
            &[
                "--no-sync",
                "--web-page",
                "--decompress",
                "-i, --input-file",
            ][..],
        ),
        ("get", &["--sha256", "--force", "--web-page"]),
        ("sync", &["--strict"]),
    ] {
        let short = text(&sandbox.run(&[command, "-h"])?.stdout)?;
        let long = text(&sandbox.run(&[command, "--help"])?.stdout)?;
        for option in rare {
            assert!(
                !short.contains(&format!("  {option} ")) && long.contains(&format!("  {option} ")),
                "{command} {option}: {short}"
            );
        }
    }
    assert!(
        short
            .trim_end()
            .ends_with("`fetchloom --help` shows every command and option"),
        "{short}"
    );
    let add = text(&sandbox.run(&["add", "-h"])?.stdout)?;
    let full = text(&sandbox.run(&["add", "--help"])?.stdout)?;
    for shown in [
        "usage: fetchloom add",
        "examples:",
        "--select <glob>",
        "--dry-run",
    ] {
        assert!(add.contains(shown), "{shown}: {add}");
    }
    for left in ["--mirror", "on disk:", "docs:"] {
        assert!(!add.contains(left) && full.contains(left), "{left}: {add}");
    }
    assert!(
        add.trim_end()
            .ends_with("`fetchloom add --help` lists every option"),
        "{add}"
    );
    assert_eq!(text(&sandbox.run(&["add", "--help", "-h"])?.stdout)?, full);
    assert_eq!(text(&sandbox.run(&["add", "-h", "--help"])?.stdout)?, add);
    Ok(())
}

/// `--color` works in any place of the command line, for help as for any other output.
#[test]
fn help_follows_color_flags_anywhere() -> Result {
    let sandbox = Sandbox::new()?;
    for (arguments, colored) in [
        (&["--color", "always", "--help"][..], true),
        (&["--help", "--color", "always"], true),
        (&["--color", "always", "get", "-h"], true),
        (&["get", "--color=always", "--help"], true),
        (&["cache", "gc", "-h", "--color=always"], true),
        (&["--color", "always", "help", "get"], true),
        (&["help", "cache", "gc", "--color", "always"], true),
        (&["--color", "never", "--help"], false),
        (&["get", "-h", "--color=never"], false),
        (&["help", "get", "--color", "never"], false),
        (&["--help", "--", "--color", "always"], false),
        (&["--help", "--color", "invalid"], false),
    ] {
        let output = sandbox
            .command(arguments)
            .env("NO_COLOR", "1")
            .env("CLICOLOR_FORCE", "1")
            .output()?;
        assert!(
            output.status.success(),
            "{arguments:?}: {}",
            text(&output.stderr)?
        );
        let stdout = text(&output.stdout)?;
        assert_eq!(stdout.contains("\x1b["), colored, "{arguments:?}: {stdout}");
        assert!(stdout.contains("usage:"), "{arguments:?}: {stdout}");
        assert!(output.stderr.is_empty(), "{arguments:?}");
    }
    Ok(())
}

/// help is colored when `CLICOLOR_FORCE` asks for it, even into a pipe, and `NO_COLOR` still wins.
#[test]
fn help_follows_color_environment() -> Result {
    let sandbox = Sandbox::new()?;
    for arguments in [
        &["--help"][..],
        &["get", "-h"],
        &["help", "get"],
        &["cache", "gc", "--help"],
        &["help", "cache", "gc"],
    ] {
        // CLICOLOR_FORCE colors even into a pipe, as the convention says; NO_COLOR still wins
        for (no_color, force, colored) in [("1", "1", false), ("", "1", true), ("", "0", false)] {
            let output = sandbox
                .command(arguments)
                .env("NO_COLOR", no_color)
                .env("CLICOLOR_FORCE", force)
                .output()?;
            assert!(
                output.status.success(),
                "{arguments:?}: {}",
                text(&output.stderr)?
            );
            let stdout = text(&output.stdout)?;
            assert_eq!(
                stdout.contains("\x1b["),
                colored,
                "{arguments:?}, NO_COLOR={no_color}, CLICOLOR_FORCE={force}: {stdout}"
            );
        }
    }
    Ok(())
}

/// only `help concepts` tells the analogy; the welcome names each thing itself.
#[test]
fn welcome_and_concepts_follow_color_flags() -> Result {
    let sandbox = Sandbox::new()?;
    for (arguments, colored) in [
        (&["--color", "always"][..], true),
        (&["--color", "never"][..], false),
        (&[][..], false),
        (&["help", "concepts", "--color", "always"][..], true),
        (&["help", "concepts", "--color", "never"][..], false),
    ] {
        let output = sandbox
            .command(arguments)
            .env("NO_COLOR", "1")
            .env("CLICOLOR_FORCE", "1")
            .output()?;
        assert!(output.status.success(), "{arguments:?}");
        assert!(output.stderr.is_empty(), "{arguments:?}");
        let stdout = text(&output.stdout)?;
        assert_eq!(stdout.contains("\x1b["), colored, "{arguments:?}: {stdout}");
        let concepts = arguments.first() == Some(&"help");
        for analogy in [
            "the shopping list",
            "the receipt",
            "the pantry",
            "restocking",
        ] {
            assert_eq!(
                stdout.contains(analogy),
                concepts,
                "{arguments:?}: {stdout}"
            );
        }
        if colored {
            assert!(stdout.contains("\x1b[1mfetchloom\x1b[0m"), "{stdout}");
            assert!(stdout.contains("\x1b[36m"), "{stdout}");
        }
    }
    Ok(())
}

/// a palette recolors the output, and an entry that makes no sense only warns.
#[test]
fn a_palette_recolors_output_and_a_typo_only_warns() -> Result {
    let sandbox = Sandbox::new()?;
    let output = sandbox
        .command(&["help", "concepts", "--color", "always"])
        .env("FETCHLOOM_COLORS", "accent=magenta:done=teal")
        .output()?;
    assert!(output.status.success());
    let stdout = text(&output.stdout)?;
    assert!(stdout.contains("\x1b[35m"), "{stdout}");
    assert!(!stdout.contains("\x1b[36m"), "{stdout}");
    let stderr = text(&output.stderr)?;
    assert!(
        stderr.contains("FETCHLOOM_COLORS: kept the default for done=teal\n"),
        "{stderr}"
    );
    let document: Value = serde_json::from_slice(
        &sandbox
            .command(&["help", "--json"])
            .env("FETCHLOOM_COLORS", "unknown=red")
            .output()?
            .stdout,
    )?;
    assert_eq!(
        crate::support::kinds(&document),
        ["settings.colors_unread"],
        "{document}"
    );
    Ok(())
}

/// `help --json` describes every command in one call, for a script or an agent to read.
#[test]
fn help_json_teaches_every_command_in_one_call() -> Result {
    let sandbox = Sandbox::new()?;
    let output = sandbox.run(&["help", "--json"])?;
    assert!(output.status.success(), "{}", text(&output.stderr)?);
    let document: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(document["command"], "help");
    let commands = document["result"]["commands"]
        .as_array()
        .ok_or("no commands")?;
    for name in ["add", "sync", "get", "search", "cache gc", "auth login"] {
        let command = commands
            .iter()
            .find(|command| command["name"] == name)
            .ok_or(name)?;
        assert!(
            command["usage"]
                .as_str()
                .is_some_and(|usage| usage.starts_with(&format!("fetchloom {name}"))),
            "{name}"
        );
        assert!(
            command["examples"]
                .as_array()
                .is_some_and(|examples| !examples.is_empty()),
            "{name}"
        );
    }
    let options = document["result"]["options"]
        .as_array()
        .ok_or("no options")?;
    assert!(options.iter().any(|option| option["name"] == "--json"));
    assert!(
        options
            .iter()
            .any(|option| option["name"] == "--version" && option["short"] == "-V")
    );
    let one = serde_json::from_slice::<Value>(&sandbox.run(&["help", "get", "--json"])?.stdout)?;
    assert_eq!(one["result"]["commands"].as_array().map(Vec::len), Some(1));
    assert!(!String::from_utf8_lossy(&output.stdout).contains('\u{1b}'));
    Ok(())
}

/// a mistyped command is guessed at in help, and the guess is never handed to a script as a fix.
#[test]
fn json_errors_carry_the_command_that_fixes_them() -> Result {
    let sandbox = Sandbox::new()?;
    let document: Value = serde_json::from_slice(&sandbox.run(&["--json", "sycn"])?.stdout)?;
    // a guess is said in help, never handed to a script to run
    assert_eq!(
        document["errors"][0]["help"],
        "did you mean `fetchloom --json sync`?"
    );
    assert_eq!(document["errors"][0]["fix"], Value::Null);
    // an agent reads stdout as JSON whatever the terminal says, so no escape code may reach it
    for args in [
        &["--json", "--color", "always", "sycn"][..],
        &["--json", "--color", "always", "auth", "--offline"],
        &["--json", "--color", "always", "help"],
    ] {
        let output = sandbox.run(args)?;
        assert!(!output.stdout.contains(&0x1b), "{args:?}");
        serde_json::from_slice::<Value>(&output.stdout)?;
    }
    let document: Value = serde_json::from_slice(&sandbox.run(&["--json", "status"])?.stdout)?;
    assert_eq!(document["errors"][0]["kind"], "project.not_found");
    assert!(
        document["errors"][0]["fix"].is_null(),
        "a command with a placeholder is not runnable"
    );
    Ok(())
}

#[test]
fn get_has_its_own_help() -> Result {
    let output = Sandbox::new()?.run(&["get", "--help"])?;
    assert!(output.status.success());
    let help = text(&output.stdout)?;
    command_help().bind(|| insta::assert_snapshot!(help));
    Ok(())
}

/// the analogy `help concepts` explains the ideas with, and only it.
pub(crate) const ANALOGY: [&str; 4] = [
    "data.toml, the shopping list: which datasets you want",
    "data.lock, the receipt: the exact files and their fingerprints",
    "the cache, the pantry: shared by projects using it",
    "sync, restocking: fill data/ from the receipt",
];

/// what a beginner meets on the first run: each file fetchloom writes by its own name.
const NAMED: [&str; 3] = [
    "data.toml   the datasets you asked for",
    "data.lock   each file's size and SHA-256, so every machine gets the same bytes",
    "the cache   one copy of each file, shared by all your projects",
];

/// `/?`, `/h` and `/help`, a windows reflex, show the help `--help` does, and `clone` is answered
/// with what a clone of a project needs, not a dataset called clone.
#[test]
fn windows_help_words_show_help_and_clone_says_what_a_clone_needs() -> Result {
    let sandbox = Sandbox::new()?;
    let long = sandbox.run(&["--help"])?;
    for ask in ["/?", "/h", "/help"] {
        let output = sandbox.run(&[ask])?;
        assert_eq!(output.status.code(), Some(0), "{ask}");
        assert_eq!(output.stdout, long.stdout, "{ask}");
    }
    assert_eq!(
        sandbox.run(&["add", "/?"])?.stdout,
        sandbox.run(&["add", "--help"])?.stdout
    );
    let clone = text(&sandbox.run(&["clone"])?.stderr)?;
    assert!(
        clone.contains(
            "error: there is no command called \"clone\"\n  help: clone the git repository, then run `fetchloom sync`\n"
        ),
        "{clone}"
    );
    Ok(())
}

/// the welcome says where to start, with a first command that needs the network and one that
/// does not, and that a clone needs only sync.
#[test]
fn a_bare_run_prints_a_short_welcome_with_a_first_command() -> Result {
    let output = Sandbox::new()?.run(&[])?;
    assert!(output.status.success());
    let stdout = text(&output.stdout)?;
    assert!(stdout.lines().count() <= 19, "{stdout}");
    assert!(
        stdout.starts_with(&format!(
            "fetchloom {}\nexact research data for every project, on every machine\n\n",
            env!("CARGO_PKG_VERSION")
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("\n  {}\n", NAMED.join("\n  "))),
        "{stdout}"
    );
    for line in ANALOGY {
        assert!(!stdout.contains(line), "{line}");
    }
    for first in [
        "start in a folder for your project:\n  mkdir iris-study\n  cd iris-study\n  fetchloom add iris ",
        "\n  fetchloom add ../measurements ",
        "in a project you cloned:\n  fetchloom sync ",
    ] {
        assert!(stdout.contains(first), "{first}: {stdout}");
    }
    assert!(
        stdout.ends_with(
            "more: `fetchloom --help` lists every command\ndocs: https://nikhil-yn-aix.github.io/fetchloom/\n"
        ),
        "the welcome ends with where to read more: {stdout}"
    );
    let mut settings = insta::Settings::clone_current();
    settings.add_filter(r"^fetchloom \d+\.\d+\.\d+\S*", "fetchloom [version]");
    settings.bind(|| insta::assert_snapshot!(stdout));
    Ok(())
}

/// the quick start in the readme matches what the welcome shows, bar its version line.
#[test]
fn the_readme_quick_start_is_the_first_run() -> Result {
    let readme = std::fs::read_to_string(crate::support::workspace().join("README.md"))?
        .replace("\r\n", "\n");
    let (_, start) = readme
        .split_once("## quick start\n")
        .ok_or("README.md has no quick start")?;
    let (_, block) = start
        .split_once("```text\n")
        .ok_or("the quick start shows no first run")?;
    let (shown, _) = block.split_once("```").ok_or("the first run never ends")?;
    let welcome = text(&Sandbox::new()?.run(&[])?.stdout)?;
    // the version line is left out, so a release never dates the readme
    let (_, welcome) = welcome
        .split_once("\n\n")
        .ok_or("the welcome has no version line")?;
    assert_eq!(shown, welcome);
    Ok(())
}

/// `--help`, `help` and `-h` open with what fetchloom does in one line and commands to copy, and
/// leave the welcome to a bare run.
#[test]
fn help_opens_with_examples_not_the_welcome() -> Result {
    let sandbox = Sandbox::new()?;
    for arguments in [&["--help"][..], &["help"], &["-h"]] {
        let help = text(&sandbox.run(arguments)?.stdout)?;
        assert!(
            help.starts_with(
                "fetchloom gives every copy of a project the exact research data it needs\n\n\
                 usage: fetchloom [options] <command>\n\n\
                 examples:\n  fetchloom add iris               # in a project folder, "
            ),
            "{arguments:?}: {help}"
        );
        for line in NAMED {
            assert!(!help.contains(line), "{arguments:?}: {line}");
        }
    }
    Ok(())
}

#[test]
fn help_concepts_explains_the_ideas_with_the_analogy() -> Result {
    let sandbox = Sandbox::new()?;
    let output = sandbox.run(&["help", "concepts"])?;
    assert!(output.status.success(), "{}", text(&output.stderr)?);
    let stdout = text(&output.stdout)?;
    assert!(stdout.lines().count() < 45, "{stdout}");
    for line in ANALOGY {
        assert!(stdout.contains(&format!("\n  {line}\n")), "{line}");
    }
    // under --json a topic is one document like any answer, with no ANSI even when color is forced
    for topic in ["concepts", "environment", "exit-codes"] {
        let json = sandbox
            .command(&["--json", "help", topic])
            .env("CLICOLOR_FORCE", "1")
            .output()?;
        let document: Value = serde_json::from_slice(&json.stdout)?;
        assert_eq!(document["command"], "help", "{topic}");
        assert_eq!(document["result"]["topic"], topic);
        assert!(!json.stdout.contains(&0x1b), "{topic}");
    }
    insta::assert_snapshot!(stdout);
    Ok(())
}

#[test]
fn help_shows_a_command_and_suggests_a_topic() -> Result {
    let sandbox = Sandbox::new()?;
    for (topic, flag) in [
        (&[][..], &["--help"][..]),
        (&["get"], &["get", "--help"]),
        (&["cache", "gc"], &["cache", "gc", "--help"]),
    ] {
        let help = sandbox.run(&[&["help"][..], topic].concat())?;
        assert!(help.status.success(), "{topic:?}");
        assert_eq!(help.stdout, sandbox.run(flag)?.stdout, "{topic:?}");
    }
    let typo = sandbox.run(&["--json", "help", "concept"])?;
    assert_eq!(typo.status.code(), Some(2));
    let document: Value = serde_json::from_slice(&typo.stdout)?;
    assert_eq!(document["command"], Value::Null, "help runs no command");
    assert_eq!(document["errors"][0]["kind"], "usage");
    assert_eq!(
        document["errors"][0]["help"],
        "did you mean `fetchloom --json help concepts`?"
    );
    Ok(())
}

/// options are named as they were typed. `cli::usage::tests` decides each answer; these rows
/// check what the binary prints.
#[test]
fn usage_errors_say_what_is_wrong_and_where_help_is() -> Result {
    let sandbox = Sandbox::new()?;
    for (args, stderr) in [
        (
            &["--verison"][..],
            "error: unexpected argument \"--verison\"\n  help: did you mean `fetchloom --version`?\n",
        ),
        (
            &["get"],
            "error: get needs <link>\n  \
             usage: fetchloom get [options] <link>...\n  \
             help: `fetchloom get --help` says what it takes\n",
        ),
        (
            &["add"],
            "error: add needs <link>, <path> or -i <file>\n  \
             usage: fetchloom add [options] <link>...\n         \
             fetchloom add [options] <path>\n         \
             fetchloom add [options] -i <file>\n  \
             help: `fetchloom add --help` says what it takes\n",
        ),
        (
            &["add", "--as"],
            "error: --as needs a value\n  help: `fetchloom add --help` says what it takes\n",
        ),
        (
            &["export", "--force"],
            "error: --force needs -o <file>\n  \
             usage: fetchloom export [options] [name]...\n  \
             help: add -o <file>, or leave out --force\n",
        ),
        (
            &["get", "zenodo:1", "--force"],
            "error: --force needs -o <file>\n  \
             usage: fetchloom get [options] <link>...\n  \
             help: add -o <file>, or leave out --force\n",
        ),
        (
            &["--color", "never", "-C", ".", "export", "--force"],
            "error: --force needs -o <file>\n  \
             usage: fetchloom export [options] [name]...\n  \
             help: add -o <file>, or leave out --force\n",
        ),
        (
            &["get", "--force"],
            "error: get needs <link>, and --force needs -o <file>\n  \
             usage: fetchloom get [options] <link>...\n  \
             help: `fetchloom get --help` says what it takes\n",
        ),
        (
            &["completions", "nope"],
            "error: <shell> cannot be \"nope\"\n  help: use one of bash, elvish, fish, powershell or zsh\n",
        ),
        (
            &["status", "-v", "-q"],
            "error: --verbose and --quiet cannot be used together\n  \
             help: `fetchloom status --help` says what it takes\n",
        ),
        (
            &["lock", "--check", "--dry-run"],
            "error: --check and --dry-run cannot be used together\n  \
             help: `fetchloom lock --help` says what it takes\n",
        ),
    ] {
        let output = sandbox.run(args)?;
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(text(&output.stderr)?, stderr, "{args:?}");
    }
    let output = sandbox.run(&["--json", "add"])?;
    let document: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(
        document["errors"][0]["details"],
        serde_json::json!([
            "usage: fetchloom add [options] <link>...",
            "       fetchloom add [options] <path>",
            "       fetchloom add [options] -i <file>"
        ])
    );
    Ok(())
}

/// `-v` makes a usage error name its kind.
#[test]
fn a_usage_error_names_its_kind_with_verbose() -> Result {
    let verbose = Sandbox::new()?.run(&["-v", "sycn"])?;
    assert_eq!(verbose.status.code(), Some(2));
    let stderr = text(&verbose.stderr)?;
    assert!(stderr.contains("\n  kind: usage\n"), "{stderr}");
    Ok(())
}

#[test]
fn color_marks_meaning_with_labels_and_stays_off_when_asked() -> Result {
    let sandbox = Sandbox::new()?;
    let colored = text(&sandbox.run(&["--color", "always", "sycn"])?.stderr)?;
    assert!(
        colored.contains("31merror:"),
        "an error has a red label: {colored}"
    );
    assert!(
        colored.contains("\u{1b}[1m\u{1b}[36m`fetchloom --color always sync`\u{1b}[0m"),
        "a command takes the accent: {colored}"
    );
    for (flag, variables) in [
        (&["--color", "never"][..], &[("CLICOLOR_FORCE", "1")][..]),
        (&[], &[("NO_COLOR", "1"), ("CLICOLOR_FORCE", "1")]),
        (&[], &[]),
    ] {
        let mut command = sandbox.command(&[flag, &["sycn"]].concat());
        command.envs(variables.iter().copied());
        let stderr = text(&command.output()?.stderr)?;
        assert!(
            !stderr.contains('\u{1b}'),
            "{flag:?} {variables:?}: {stderr}"
        );
        assert!(stderr.starts_with("error: "), "{stderr}");
    }
    Ok(())
}

/// `--json` gives one document whatever the command line is, wrong or right, and wherever the
/// flag stands.
#[test]
fn json_gets_one_document_whatever_the_command_line() -> Result {
    let sandbox = Sandbox::new()?;
    let version = env!("CARGO_PKG_VERSION");
    for (args, command, code) in [
        (&["--json", "sycn"][..], Value::Null, 2),
        (&["sycn", "--json"], Value::Null, 2),
        (&["--json", "add"], "add".into(), 2),
        (&["cache", "gx", "--json"], "cache".into(), 2),
        (&["--json", "--version"], Value::Null, 0),
        (&["--json"], Value::Null, 0),
    ] {
        let output = sandbox.run(args)?;
        assert_eq!(output.status.code(), Some(code), "{args:?}");
        assert!(
            output.stderr.is_empty(),
            "{args:?}: {}",
            text(&output.stderr)?
        );
        let document: Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(document["schema"], 1, "{args:?}");
        assert_eq!(document["command"], command, "{args:?}");
        let errors = document["errors"].as_array().ok_or("no errors")?;
        if code == 0 {
            assert_eq!(document["status"], "ok", "{args:?}");
            assert_eq!(document["result"]["version"], version, "{args:?}");
            assert!(errors.is_empty(), "{args:?}");
        } else {
            assert_eq!(document["status"], "error", "{args:?}");
            assert_eq!(errors.len(), 1, "{args:?}");
            assert_eq!(errors[0]["kind"], "usage", "{args:?}");
        }
    }
    let typo = sandbox.run(&["--json", "sycn"])?;
    let document: Value = serde_json::from_slice(&typo.stdout)?;
    assert_eq!(
        document["errors"][0]["message"],
        "there is no command called \"sycn\""
    );
    assert_eq!(
        document["errors"][0]["help"],
        "did you mean `fetchloom --json sync`?"
    );
    let nested: Value = serde_json::from_slice(&sandbox.run(&["--json", "verify"])?.stdout)?;
    assert_eq!(
        nested["errors"][0]["help"],
        "did you mean `fetchloom --json cache verify`?"
    );
    for (args, commands) in [
        (&["--json", "--help"][..], None),
        (&["add", "--help", "--json"], Some("add")),
        (&["-C", ".", "list", "--help", "--json"], Some("list")),
        (
            &["--color", "never", "cache", "gc", "--json", "--help"],
            Some("cache gc"),
        ),
    ] {
        let document: Value = serde_json::from_slice(&sandbox.run(args)?.stdout)?;
        assert_eq!(document["command"], "help", "{args:?}");
        if let Some(name) = commands {
            let listed = document["result"]["commands"]
                .as_array()
                .ok_or("no commands")?;
            assert_eq!(listed.len(), 1, "{args:?}");
            assert_eq!(listed[0]["name"], name, "{args:?}");
        }
    }
    Ok(())
}

/// both are the same document, with no color and no progress.
#[cfg(target_os = "linux")]
#[test]
fn json_is_indented_at_a_terminal_and_one_line_in_a_pipe() -> Result {
    let sandbox = Sandbox::new()?;
    let piped = text(&sandbox.run(&["--json", "--version"])?.stdout)?;
    assert_eq!(piped.lines().count(), 1, "{piped}");
    let version = sandbox.command(&["--json", "--version"]);
    let Some((code, screen)) = crate::support::typed(&sandbox.work(), &version, "", "", "")? else {
        return Ok(());
    };
    assert_eq!(code, Some(0), "{screen}");
    assert!(screen.starts_with("{\n  \"schema\": 1,\n"), "{screen}");
    assert!(!screen.contains('\u{1b}'), "{screen}");
    let mut documents = [
        serde_json::from_str::<Value>(&screen)?,
        serde_json::from_str::<Value>(&piped)?,
    ];
    for document in &mut documents {
        document["work"]["elapsed_ms"] = 0.into();
    }
    assert_eq!(documents[0], documents[1]);
    Ok(())
}

/// a c1 control, which some terminals act on, and a bidi control, which reorders the text around
/// it, become `\u` escapes that read back as the same text a pipe gets.
#[cfg(target_os = "linux")]
#[test]
fn json_at_a_terminal_escapes_what_could_steer_it() -> Result {
    let sandbox = Sandbox::new()?;
    std::fs::write(
        sandbox.work().join("data.toml"),
        "[datasets.x]\nref = \"zenodo:1\"\nbogus = \"\u{9b}2J \u{202e} evil\"\n",
    )?;
    let piped = text(&sandbox.run(&["--json", "status"])?.stdout)?;
    let status = sandbox.command(&["--json", "status"]);
    let Some((code, screen)) = crate::support::typed(&sandbox.work(), &status, "", "", "")? else {
        return Ok(());
    };
    assert_eq!(code, Some(50), "{screen}");
    assert!(screen.contains(r"\u009b2J \u202e evil"), "{screen}");
    assert!(!screen.contains(['\u{9b}', '\u{202e}']), "{screen:?}");
    let mut documents = [
        serde_json::from_str::<Value>(&screen)?,
        serde_json::from_str::<Value>(&piped)?,
    ];
    for document in &mut documents {
        document["work"]["elapsed_ms"] = 0.into();
    }
    assert_eq!(documents[0], documents[1]);
    Ok(())
}

/// the typo exits 2 and changes nothing. `cli::usage::tests` and
/// `cli::typed::tests::a_guess_keeps_every_other_word_of_the_command_line` decide the guesses.
#[test]
fn a_typo_suggests_the_line_typed_with_one_word_fixed() -> Result {
    let sandbox = Sandbox::new()?;
    let manifest = "[datasets.iris]\nref = \"https://example.org/iris.csv\"\n\n[datasets.penguins]\nref = \"https://example.org/penguins.csv\"\n";
    std::fs::write(sandbox.work().join("data.toml"), manifest)?;
    for (typed, meant) in [
        (
            &["seach", "iris", "--limit", "5"][..],
            "fetchloom search iris --limit 5",
        ),
        (
            &["search", "iris", "--limt=5"],
            "fetchloom search iris --limit=5",
        ),
        (
            &["remove", "--dry-run", "imdb"],
            "fetchloom remove --dry-run iris",
        ),
    ] {
        let output = sandbox.run(typed)?;
        assert_eq!(output.status.code(), Some(2), "{typed:?}");
        let said = text(&output.stderr)?;
        assert!(said.contains(&format!("`{meant}`")), "{typed:?}: {said}");
    }
    // the password of a login before a host is never shown back
    let output = sandbox.run(&["auth", "logn", "ada:hunter2@data.example.org"])?;
    assert_eq!(output.status.code(), Some(2));
    let said = text(&output.stderr)?;
    assert!(
        said.contains("`fetchloom auth login \"***@data.example.org\"`"),
        "{said}"
    );
    assert!(
        !said.contains("hunter2") && !said.contains("ada:"),
        "{said}"
    );
    let output = sandbox.run(&["cache", "verfiy", "--json"])?;
    assert_eq!(output.status.code(), Some(2));
    let document: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(
        document["errors"][0]["help"],
        "did you mean `fetchloom cache verify --json`?"
    );
    assert_eq!(
        std::fs::read_to_string(sandbox.work().join("data.toml"))?,
        manifest
    );
    Ok(())
}

/// a path that is not unicode, as unix allows, still gets an error document and never a crash.
#[cfg(unix)]
#[test]
fn a_path_that_is_not_unicode_gets_an_error_document() -> Result {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt as _;

    let sandbox = Sandbox::new()?;
    let project = sandbox
        .work()
        .join(OsString::from_vec(b"project-\xff".to_vec()));
    // apfs and other filesystems refuse a name that is not UTF-8, so no such path reaches
    // fetchloom there
    match std::fs::create_dir(&project) {
        Err(err) if err.raw_os_error() == Some(rustix::io::Errno::ILSEQ.raw_os_error()) => {
            return crate::support::skipped(
                "raw-names",
                "this filesystem refuses names that are not text",
            );
        }
        made => made?,
    }
    std::fs::write(project.join("data.toml"), "[datasets]\n")?;
    let cache = sandbox
        .work()
        .join(OsString::from_vec(b"cache-\xff".to_vec()));
    std::fs::create_dir(&cache)?;
    let commands = [sandbox.command_in(&project, &["--json", "status"]), {
        let mut command = sandbox.command(&["--json", "cache"]);
        command.env("FETCHLOOM_CACHE", cache);
        command
    }];
    for mut command in commands {
        let output = command.env("FETCHLOOM_COLORS", "done=teal").output()?;
        assert_eq!(output.status.code(), Some(50), "{}", text(&output.stdout)?);
        assert!(output.stderr.is_empty(), "{}", text(&output.stderr)?);
        let document: Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(document["status"], "error");
        assert_eq!(document["result"], Value::Null);
        assert_eq!(document["errors"][0]["kind"], "local.io");
        assert!(
            document["errors"][0]["message"]
                .as_str()
                .is_some_and(|message| message.contains("UTF-8"))
        );
        assert!(
            document["warnings"]
                .as_array()
                .is_some_and(|warnings| warnings.iter().any(|warning| warning["message"]
                    .as_str()
                    .is_some_and(|text| text.contains("done=teal"))))
        );
    }
    let version = sandbox
        .command_in(&project, &["--json", "--version"])
        .output()?;
    assert!(version.status.success());
    serde_json::from_slice::<Value>(&version.stdout)?;
    Ok(())
}

/// answers and help written to a stdout with no room left end in an error, not in silence.
#[cfg(target_os = "linux")]
#[test]
fn a_full_stdout_is_an_error_for_answers_and_help() -> Result {
    let sandbox = Sandbox::new()?;
    for args in [
        &["--version"][..],
        &["--json", "--version"],
        &["--help"],
        &["get", "--help"],
        &["help", "get"],
        &["help", "concepts"],
        &["completions", "bash"],
    ] {
        let full = std::fs::OpenOptions::new().write(true).open("/dev/full")?;
        let output = sandbox.command(args).stdout(full).output()?;
        assert_eq!(
            output.status.code(),
            Some(50),
            "{args:?}: {}",
            text(&output.stderr)?
        );
        assert!(
            text(&output.stderr)?.contains("could not print"),
            "{args:?}: {}",
            text(&output.stderr)?
        );
    }
    Ok(())
}

/// the pin's head hangs before the name only where its lines fit and the whole welcome still fits
/// below it, and a narrow terminal gets the welcome wrapped between words.
#[cfg(target_os = "linux")]
#[test]
fn the_welcome_wraps_between_words_and_the_pin_shows_where_it_fits() -> Result {
    let drawn = "\u{2022}";
    let pin = format!("{drawn} fetchloom ");
    let sandbox = Sandbox::new()?;
    let piped = text(&sandbox.run(&[])?.stdout)?;
    let words = |text: &str| -> Vec<String> {
        text.split_whitespace()
            .filter(|word| *word != drawn)
            .map(str::to_owned)
            .collect()
    };
    let welcome = sandbox.command(&[]);
    let at = |stty: &str| crate::support::typed(&sandbox.work(), &welcome, stty, "", "");
    let Some((code, wide)) = at("rows 40 cols 100")? else {
        return Ok(());
    };
    assert_eq!(code, Some(0), "{wide}");
    assert!(wide.contains(&pin), "{wide}");
    assert_eq!(words(&wide), words(&piped), "{wide}");
    // the purpose is 55 columns and sits two in, so 57 is too narrow for the pin
    let (_, narrow) = at("rows 40 cols 57")?.unwrap_or_default();
    assert!(!narrow.contains(&pin), "{narrow}");
    assert!(
        narrow.lines().all(|line| line.chars().count() <= 57),
        "{narrow}"
    );
    assert_eq!(
        words(&narrow),
        words(&piped),
        "no word is split or lost\n{narrow}"
    );
    let (_, short) = at("rows 19 cols 120")?.unwrap_or_default();
    assert!(!short.contains(&pin), "{short}");
    let (_, tall) = at("rows 20 cols 120")?.unwrap_or_default();
    assert!(tall.contains(&pin), "{tall}");
    Ok(())
}

/// a wrapped error goes on under its own text past `error:`, at a dumb terminal too.
#[cfg(target_os = "linux")]
#[test]
fn story_lines_wrap_between_words_at_a_narrow_terminal() -> Result {
    let sandbox = Sandbox::new()?;
    std::fs::write(
        sandbox.work().join("data.toml"),
        "[datasets.iris]\nref = \"zenodo:1\"\nselectt = \"*.csv\"\n",
    )?;
    let status = sandbox.command(&["status"]);
    let Some((code, screen)) =
        crate::support::typed(&sandbox.work(), &status, "rows 30 cols 60", "", "")?
    else {
        return Ok(());
    };
    assert_eq!(code, Some(50), "{screen}");
    assert!(
        screen.replace('\r', "").contains(
            "error: data.toml has a key fetchloom does not know:\n       \"selectt\" in datasets.iris\n  data.toml:3   selectt = \"*.csv\"\n  help: did you mean `select`?\n"
        ),
        "{screen}"
    );
    let server = crate::support::Server::start(
        "/files/dumb-prompt.bin",
        vec![crate::support::file(&[0; 1024], "\"v1\"")],
    )?;
    let mut get = sandbox.command(&["get", &server.url, "-o", "dumb-prompt.bin"]);
    get.env("TERM", "dumb").env("FETCHLOOM_ASK_ABOVE", "100B");
    let Some((code, screen)) =
        crate::support::typed(&sandbox.work(), &get, "rows 30 cols 60", "", "")?
    else {
        return Ok(());
    };
    assert_eq!(code, Some(1), "{screen}");
    assert!(
        screen.contains(
            "error: downloading dumb-prompt.bin needs 1.0 KiB, and\n       fetchloom cannot ask you here\n  help: fetchloom asks before a download over 100 B, its\n        ask_above setting: add --yes to download it without\n        being asked\n"
        ),
        "{screen}"
    );
    Ok(())
}

/// where the locale shows no unicode, fetchloom's own marks on stdout turn ascii as the story's do,
/// as the `·` of the list and of `--version -v`.
#[test]
fn stdout_answers_use_ascii_marks_where_the_locale_has_no_unicode() -> Result {
    let sandbox = Sandbox::new()?;
    let folder = sandbox.folder("notes")?;
    std::fs::write(folder.join("a.csv"), b"a\n")?;
    let added = sandbox.run(&["add", &folder.display().to_string()])?;
    assert_eq!(added.status.code(), Some(0), "{}", text(&added.stderr)?);
    for args in [&["list"][..], &["--version", "-v"]] {
        let output = sandbox.command(args).env("LC_ALL", "C").output()?;
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr)?);
        let shown = text(&output.stdout)?;
        assert!(shown.is_ascii(), "{args:?}: {shown}");
        assert!(shown.contains(" - "), "{args:?}: {shown}");
    }
    Ok(())
}

/// a terminal wraps inside a word, so fetchloom wraps itself: an example goes on after the mark a
/// shell continues it at, and a word wider than the terminal is cut at its edge and goes on under
/// its text, never from the first column.
#[cfg(target_os = "linux")]
#[test]
fn at_a_narrow_terminal_help_and_errors_wrap_between_words() -> Result {
    let sandbox = Sandbox::new()?;
    let wide = text(&sandbox.run(&["get", "--help"])?.stdout)?;
    let help = sandbox.command(&["get", "--help"]);
    let Some((code, narrow)) =
        crate::support::typed(&sandbox.work(), &help, "rows 30 cols 40", "", "")?
    else {
        return Ok(());
    };
    assert_eq!(code, Some(0), "{narrow}");
    assert!(
        narrow.lines().count() > wide.lines().count(),
        "help wraps to the terminal\n{narrow}"
    );
    let words = |text: &str| -> Vec<String> {
        text.split_whitespace()
            .filter(|word| !matches!(*word, "\\" | "#"))
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(
        words(&narrow),
        words(&wide),
        "no word is split or lost\n{narrow}"
    );
    let long = format!("/records/{}/iris.csv", "a".repeat(60));
    let server = crate::support::Server::start(
        &long,
        vec![crate::support::reply(
            "404 Not Found",
            &[("Content-Length", "0")],
            b"",
        )],
    )?;
    let get = sandbox.command(&["get", &server.url]);
    let Some((code, screen)) =
        crate::support::typed(&sandbox.work(), &get, "rows 30 cols 40", "", "")?
    else {
        return Ok(());
    };
    assert_eq!(code, Some(10), "{screen}");
    // the terminal may clear a progress line first, so the error need not start its line
    assert!(screen.contains("error: "), "{screen}");
    let joined: String = screen.lines().map(str::trim).collect();
    assert!(joined.contains(server.url.as_str()), "{screen}");
    assert!(
        screen.lines().all(|line| !line.starts_with(['h', 'a'])),
        "the link goes on under the error's text\n{screen}"
    );
    Ok(())
}

#[test]
fn linked_files_are_said_to_be_linked_to_the_cache() -> Result {
    let sandbox = Sandbox::new()?;
    let links = sandbox.links()?;
    if !links.reflink && !links.hardlink {
        return crate::support::skipped(
            "hardlinks",
            "this disk makes neither reflinks nor hardlinks",
        );
    }
    let server = crate::support::Server::start(
        "/files/iris.csv",
        vec![
            crate::support::file(b"a,b\n1,2\n", "\"v1\""),
            crate::support::file(b"a,b\n1,2\n", "\"v1\""),
        ],
    )?;
    sandbox.allow(&server.url);
    let how = if sandbox.links()?.reflinks_read_only() {
        "cloned from the cache"
    } else {
        "linked to the cache"
    };
    let fetched = text(
        &sandbox
            .run(&["get", &server.url, "--dir", "fetched"])?
            .stderr,
    )?;
    assert!(
        fetched.contains(&format!("Fetched iris.csv into fetched · {how}\n")),
        "{fetched}"
    );
    std::fs::write(
        sandbox.work().join("data.toml"),
        format!("[datasets.iris]\nref = \"{}\"\n", server.url),
    )?;
    let synced = text(&sandbox.run(&["sync"])?.stderr)?;
    assert!(
        synced.contains(&format!("Placed data/iris · 1 file {how}\n")),
        "{synced}"
    );
    Ok(())
}
