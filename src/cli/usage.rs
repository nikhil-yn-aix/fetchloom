//! a command line clap cannot read, answered like every other failure.

use std::fmt::Write as _;
use std::process::ExitCode;
use std::time::Instant;

use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::{ArgMatches, CommandFactory, ValueEnum};

use super::{Context, args, finish, level};
use crate::error::{Error, Kind};
use crate::name;
use crate::output::{ColorChoice, Level, Output, Style};

/// turns a command line clap could not read into fetchloom's own error, printed as the `--json`
/// document or as text with the detail and colors the options clap did read ask for. `-h` and
/// `--help` print their text here; with `--json`, [`args::read`] makes them `help --json` first.
pub(super) fn answer(err: &clap::Error, started: Instant) -> ExitCode {
    if err.kind() == ErrorKind::DisplayHelp {
        let color = args::color();
        let output = Output::new(Style::detect(color), Level::Normal, false, false);
        let shown = args::short_help()
            .and_then(|topic| super::help::short(&topic))
            .unwrap_or_else(|| super::help::examples_first(&err.render().to_string()));
        let outcome = crate::output::help(&shown, color);
        return finish(&Context::new(output), None, outcome, started);
    }
    let read = args::Args::command()
        .ignore_errors(true)
        .try_get_matches()
        .ok();
    let (level, color) = read
        .as_ref()
        .map_or((Level::Normal, ColorChoice::Auto), |read| {
            let quiet = read.get_flag("quiet");
            let color = read.get_one("color").copied().unwrap_or_default();
            (level(quiet, read.get_count("verbose")), color)
        });
    let output = Output::new(Style::detect(color), level, asks_for_json(), false)
        .fitted(crate::output::story_columns());
    // help prints text, never a document, so a mistake after it names no command
    let command = read
        .as_ref()
        .and_then(named_command)
        .filter(|name| name != "help");
    let shell = std::env::var_os("SHELL");
    let line: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    let error = describe(err, (command.as_deref(), &line), shell.as_deref());
    finish::<()>(
        &Context::new(output),
        command.as_deref(),
        Err(error),
        started,
    )
}

/// the command `line` names after `argument`, an option clap could not place, as `sync` in
/// `--dry-run sync`, or `cache gc` a level down.
fn command_after(line: &[String], argument: &str) -> Option<String> {
    let root = args::Args::command();
    let at = line.iter().position(|word| word == argument)?;
    let mut command = &root;
    let mut names = Vec::new();
    for word in &line[at + 1..] {
        match command.find_subcommand(word) {
            Some(inner) => {
                names.push(inner.get_name());
                command = inner;
            }
            None if names.is_empty() && word.starts_with('-') => {}
            None => break,
        }
    }
    (!names.is_empty()).then(|| names.join(" "))
}

/// whether the command line asks for `--json`, read from the arguments themselves, since clap
/// stops at the first mistake and `--json` may come after it.
fn asks_for_json() -> bool {
    std::env::args_os()
        .skip(1)
        .take_while(|arg| arg != "--")
        .any(|arg| arg == "--json")
}

/// the command `read` names, such as `cache` in `fetchloom cache gx`.
fn named_command(read: &ArgMatches) -> Option<String> {
    let mut names = Vec::new();
    let mut current = read;
    while let Some((name, inner)) = current.subcommand() {
        names.push(name);
        current = inner;
    }
    (!names.is_empty()).then(|| names.join(" "))
}

/// `verify` for `cache verify`: the full command when `command` only exists one level down.
fn nested(command: &str) -> Option<String> {
    args::Args::command().get_subcommands().find_map(|parent| {
        parent
            .find_subcommand(command)
            .map(|_| format!("{} {command}", parent.get_name()))
    })
}

/// the first value clap recorded for `kind`, if any, a secret in it masked.
fn context_value(err: &clap::Error, kind: ContextKind) -> Option<String> {
    typed(err, kind)
        .into_iter()
        .next()
        .map(|value| crate::shown::mask_reference(&value).into_owned())
}

/// every value clap recorded for `kind`, as it was typed.
fn typed(err: &clap::Error, kind: ContextKind) -> Vec<String> {
    match err.get(kind) {
        Some(ContextValue::String(value)) => vec![value.clone()],
        Some(ContextValue::Strings(values)) => values.clone(),
        _ => Vec::new(),
    }
}

/// a conflict whose reason one sentence gives better than clap's words. the cases are --force with
/// --dir, and an option given a value twice, which clap calls a conflict with itself, where which
/// value was meant is the person's to say.
fn explained(err: &clap::Error) -> Option<Error> {
    if err.kind() != ErrorKind::ArgumentConflict {
        return None;
    }
    let arg = context_value(err, ContextKind::InvalidArg)?;
    let prior = context_value(err, ContextKind::PriorArg)?;
    let pair = [bare(&arg), bare(&prior)];
    if pair[0] == pair[1] {
        let option = pair[0];
        return Some(
            Error::new(Kind::Usage, format!("{option} was given twice"))
                .help(format!("give {option} once, with the value you mean")),
        );
    }
    (pair.contains(&"--force") && pair.contains(&"--dir")).then(|| {
        Error::new(
            Kind::Usage,
            "--force replaces only the file -o names, so it cannot go with --dir",
        )
        .help("leave out --force and give --dir an empty folder, or write one file with -o <file> --force")
    })
}

/// the error line, in fetchloom's words where clap's are stiff.
fn message(err: &clap::Error) -> String {
    let named = |kind| context_value(err, kind);
    match (
        err.kind(),
        named(ContextKind::InvalidSubcommand),
        named(ContextKind::InvalidArg),
    ) {
        (ErrorKind::InvalidSubcommand, Some(command), _) => {
            format!("there is no command called \"{command}\"")
        }
        (ErrorKind::UnknownArgument, _, Some(arg)) => {
            format!("unexpected argument \"{arg}\"")
        }
        (ErrorKind::MissingRequiredArgument, _, Some(arg)) => format!("{arg} is missing"),
        (ErrorKind::InvalidValue | ErrorKind::ValueValidation, _, Some(arg)) => {
            match named(ContextKind::InvalidValue) {
                Some(value) if !value.is_empty() => format!("{} cannot be \"{value}\"", bare(&arg)),
                _ => format!("{} needs a value", bare(&arg)),
            }
        }
        (ErrorKind::ArgumentConflict, _, Some(arg)) => match named(ContextKind::PriorArg) {
            Some(prior) => format!(
                "{} and {} cannot be used together",
                bare(&arg),
                bare(&prior)
            ),
            None => first_line(err),
        },
        _ => first_line(err),
    }
}

/// what a command people bring from pip, git, gh, npm or wget is called here: the nearest
/// spelling would send `install` to `list` and `update` to `path`.
fn habit(command: &str) -> Option<String> {
    let anywhere = crate::suggested::anywhere;
    Some(match command {
        "auth status" => format!(
            "`{}` alone lists each account and whether it is signed in",
            anywhere("auth")
        ),
        "init" => "no init needed: `fetchloom add <link>` starts a project in this folder".to_owned(),
        "new" => "no setup needed: `fetchloom add <link>` starts a project in this folder".to_owned(),
        "install" => "`fetchloom add <name>` adds a dataset; `fetchloom sync` fills data/".to_owned(),
        "download" | "fetch" => {
            "`fetchloom get <name>` downloads once; `fetchloom add <name>` pins it".to_owned()
        }
        "pull" => "`fetchloom sync` puts the files data.lock pins into data/".to_owned(),
        "clone" => "clone the git repository, then run `fetchloom sync`".to_owned(),
        "update" | "upgrade" => {
            "`fetchloom lock --upgrade` looks for newer data, then `fetchloom sync`".to_owned()
        }
        "delete" | "uninstall" => {
            "`fetchloom remove <name>` removes a dataset from the project".to_owned()
        }
        "config" | "configure" => format!(
            "`{}` shows each setting; `fetchloom settings set <key> <value>` changes one",
            anywhere("settings")
        ),
        "clean" | "clear" => {
            "`fetchloom cache gc` frees what no project needs; `fetchloom drop <name>` frees a dataset here".to_owned()
        }
        "import" => "`fetchloom add <path>` adds files on this machine to the project".to_owned(),
        "settings get" | "settings show" | "settings list" => format!(
            "`{}` shows each setting, its value and where it came from",
            anywhere("settings")
        ),
        "show" | "info" => format!(
            "`{}` shows the project's datasets; `fetchloom list <name>` one",
            crate::suggested::command("list")
        ),
        _ => return None,
    })
}

/// the line to run for `settings set jobs=4`, which gives the key and its value as one word. it
/// has them apart, and it is the help for the value the command lacks.
fn key_and_value(parent: Option<&str>, line: &[String]) -> Option<String> {
    if parent != Some("settings set") {
        return None;
    }
    let after = line.iter().position(|word| word == "set")?;
    let joined = line[after + 1..]
        .iter()
        .find(|word| !word.starts_with('-') && word.contains('='))?;
    let (key, value) = joined.split_once('=')?;
    let shown = format!(
        "fetchloom settings set {key} {}",
        crate::suggested::shell_word(value)
    );
    let retyped = super::meant(&[joined], &[key, value], shown);
    Some(format!(
        "write the key and its value apart, as in `{retyped}`"
    ))
}

/// `err` where a sentence of fetchloom's own says it better than clap's words: a conflict
/// [`explained`] knows, several keys for `settings unset`, or a revision typed with a `-`.
fn special(err: &clap::Error, parent: Option<&str>, line: &[String]) -> Option<Error> {
    explained(err)
        .or_else(|| several_keys(err, parent, line))
        .or_else(|| dashed_revision(err, parent, line))
}

/// the error for `settings unset` given several keys. it takes out one key at a time, as
/// `settings set` saves one.
fn several_keys(err: &clap::Error, parent: Option<&str>, line: &[String]) -> Option<Error> {
    if parent != Some("settings unset") || err.kind() != ErrorKind::UnknownArgument {
        return None;
    }
    let keys: Vec<&str> = line
        .iter()
        .skip_while(|word| *word != "unset")
        .skip(1)
        .filter(|word| !word.starts_with('-'))
        .map(String::as_str)
        .collect();
    let [first, _, ..] = keys.as_slice() else {
        return None;
    };
    Some(
        Error::new(
            Kind::Usage,
            format!(
                "settings unset takes out one key at a time, and was given {}",
                crate::units::listed(&keys, "and")
            ),
        )
        .help(format!(
            "run `{}`, then unset the next",
            crate::suggested::anywhere(&format!(
                "settings unset {}",
                crate::suggested::shell_word(first)
            ))
        )),
    )
}

/// `diff -HEAD`: a revision typed with a `-` before it, which clap reads as options. one whose
/// first letter is no option of fetchloom's is taken as the revision meant.
fn dashed_revision(err: &clap::Error, parent: Option<&str>, line: &[String]) -> Option<Error> {
    if parent != Some("diff") || err.kind() != ErrorKind::UnknownArgument {
        return None;
    }
    let read = typed(err, ContextKind::InvalidArg).into_iter().next()?;
    let word = line
        .iter()
        .find(|word| !word.starts_with("--") && word.len() > 2 && word.starts_with(&read))?;
    let revision = word.strip_prefix('-')?;
    let letter = revision.chars().next()?;
    let root = args::Args::command();
    if root
        .get_arguments()
        .any(|arg| arg.get_short() == Some(letter))
    {
        return None;
    }
    let shown = format!("fetchloom diff {}", crate::suggested::shell_word(revision));
    let retyped = super::meant(&[word], &[revision], shown);
    Some(
        Error::new(
            Kind::Usage,
            format!("a revision cannot start with -, as \"{word}\" does"),
        )
        .help(format!("did you mean `{retyped}`?")),
    )
}

/// the help that lists what a missing argument of `command` may be, when that is a short closed
/// list. for `completions` the shell named by `shell` comes first, and the first choice is used in
/// an example.
fn choices(command: &str, shell: Option<&std::ffi::OsStr>) -> Option<String> {
    let mut values: Vec<String> = match command {
        "auth login" | "auth logout" => {
            return Some(format!(
                "use one of {}, as in `fetchloom {command} hf`",
                crate::auth::NAMES
            ));
        }
        "completions" => clap_complete::Shell::value_variants()
            .iter()
            .filter_map(|shell| Some(shell.to_possible_value()?.get_name().to_owned()))
            .collect(),
        _ => return None,
    };
    // a shell named by its path, as /usr/bin/zsh, or a windows one by its file, as pwsh.exe
    let own = shell
        .and_then(|shell| std::path::Path::new(shell).file_stem()?.to_str())
        .map(|own| if own == "pwsh" { "powershell" } else { own });
    if let Some(at) = own.and_then(|own| values.iter().position(|value| value == own)) {
        let first = values.remove(at);
        values.insert(0, first);
    }
    Some(format!(
        "use one of {}, as in `fetchloom {command} {}`",
        crate::units::listed(&values, "or"),
        values.first()?
    ))
}

/// `err` as fetchloom's own error: `parent` is the command clap read, `line` the words typed.
fn describe(
    err: &clap::Error,
    (parent, line): (Option<&str>, &[String]),
    shell: Option<&std::ffi::OsStr>,
) -> Error {
    if let Some(error) = special(err, parent, line) {
        return error;
    }
    let named = |kind| context_value(err, kind);
    // a missing or wrong value is easiest to fix next to the usage lines, one for each form
    let usage: Option<Vec<String>> = match err.get(ContextKind::Usage) {
        Some(ContextValue::StyledStr(text))
            if matches!(
                err.kind(),
                ErrorKind::MissingRequiredArgument | ErrorKind::InvalidValue
            ) =>
        {
            let text = text.to_string();
            let text = text.trim();
            Some(
                text.strip_prefix("Usage:")
                    .map_or(text, str::trim)
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(str::to_owned)
                    .collect(),
            )
        }
        _ => None,
    };
    let (message, needed) = said(err, parent, usage.as_deref());
    let placement = (err.kind() == ErrorKind::UnknownArgument)
        .then(|| {
            let arg = named(ContextKind::InvalidArg)?;
            let raw = typed(err, ContextKind::InvalidArg).into_iter().next()?;
            let after = parent
                .map(str::to_owned)
                .or_else(|| command_after(line, &raw));
            misplaced_option(&arg, after.as_deref())
        })
        .flatten();
    // a key and its value as one word is answered before the list of what a value may be
    let choices = (err.kind() == ErrorKind::MissingRequiredArgument)
        .then(|| {
            key_and_value(parent, line).or_else(|| parent.and_then(|parent| choices(parent, shell)))
        })
        .flatten();
    let help = if let Some(placement) = placement {
        placement
    } else if let Some(needed) = needed {
        needed
    } else if let Some(choices) = choices {
        choices
    } else if let Some(meant) = (err.kind() == ErrorKind::InvalidSubcommand)
        .then(|| named(ContextKind::InvalidSubcommand))
        .flatten()
        .and_then(|command| {
            let command = command.to_lowercase();
            match parent {
                Some(parent) => habit(&format!("{parent} {command}")),
                None => habit(&command),
            }
        })
    {
        meant
    } else if let Some(meant) = guess(err, parent) {
        format!("did you mean `{meant}`?")
    } else if let Some(meant) = dataset_meant(err, parent) {
        meant
    } else if let Some(reason) = (err.kind() == ErrorKind::ValueValidation)
        .then(|| std::error::Error::source(err))
        .flatten()
    {
        // the readers in args.rs word a refusal as what to give instead
        reason.to_string()
    } else if let Some(ContextValue::Strings(values)) = err
        .get(ContextKind::ValidValue)
        .filter(|values| !matches!(values, ContextValue::Strings(values) if values.is_empty()))
    {
        match values.as_slice() {
            [] => String::new(),
            [only] => format!("use {only}"),
            many => format!("use one of {}", crate::units::listed(many, "or")),
        }
    } else if let Some(first) = usage.as_ref().and_then(|forms| forms.first()) {
        let command: Vec<&str> = first
            .split_whitespace()
            .take_while(|word| !word.starts_with(['[', '<']))
            .collect();
        format!("`{} --help` says what it takes", command.join(" "))
    } else if let Some(parent) = parent {
        format!("`fetchloom {parent} --help` says what it takes")
    } else {
        "`fetchloom --help` lists commands and options".to_owned()
    };
    let mut error = Error::new(Kind::Usage, message);
    for (at, form) in usage.iter().flatten().enumerate() {
        error = error.detail(if at == 0 {
            format!("usage: {form}")
        } else {
            format!("       {form}")
        });
    }
    error.help(help)
}

/// the error line for `err`, a missing argument. it says what `parent` needs, from its usage lines
/// `forms`, and gives help when all that is missing is the file that -o names, which --force
/// needs.
fn said(
    err: &clap::Error,
    parent: Option<&str>,
    forms: Option<&[String]>,
) -> (String, Option<String>) {
    let (Some(forms), Some(parent)) = (forms, parent) else {
        return (message(err), None);
    };
    if err.kind() != ErrorKind::MissingRequiredArgument {
        return (message(err), None);
    }
    let missing = typed(err, ContextKind::InvalidArg);
    // the one option that needs another is the --force of export and get, which needs -o
    let output = matches!(parent, "export" | "get")
        && missing.iter().any(|missing| missing == "--output <file>");
    if !output {
        return (needs(parent, forms), None);
    }
    let force = "--force needs -o <file>";
    // an argument of the command itself is missing too, as clap names it in angle brackets
    if missing.iter().any(|missing| !missing.starts_with('-')) {
        (format!("{}, and {force}", needs(parent, forms)), None)
    } else {
        (
            force.to_owned(),
            Some("add -o <file>, or leave out --force".to_owned()),
        )
    }
}

/// what a command needs, from the part of each usage line after its options, without what is
/// optional there, as in `add needs <link>, <path> or -i <file>` and `path needs <name>`.
fn needs(command: &str, forms: &[String]) -> String {
    let wanted: Vec<String> = forms
        .iter()
        .map(|form| {
            let wanted = form
                .split_once("[options] ")
                .map_or(form.as_str(), |(_, wanted)| wanted);
            let mut kept = String::new();
            let mut optional = 0_usize;
            for c in wanted.chars() {
                match c {
                    '[' => optional += 1,
                    ']' => optional = optional.saturating_sub(1),
                    c if optional == 0 => kept.push(c),
                    _ => {}
                }
            }
            kept.trim().trim_end_matches("...").to_owned()
        })
        .collect();
    format!("{command} needs {}", crate::units::listed(&wanted, "or"))
}

/// the command line the person likely meant, with a wrong command or option corrected.
fn guess(err: &clap::Error, parent: Option<&str>) -> Option<String> {
    let raw = |kind| typed(err, kind).into_iter().next();
    match err.kind() {
        ErrorKind::InvalidSubcommand => {
            command_meant(&raw(ContextKind::InvalidSubcommand)?, parent)
        }
        ErrorKind::UnknownArgument => option_meant(&raw(ContextKind::InvalidArg)?, parent),
        _ => None,
    }
}

/// what to run for a link, an id, search words or a path typed where the command goes, as in
/// `fetchloom iris`. it is the person's own line with `get` or `add` before the word, as
/// `download` is answered. a word that may hold a secret is never repeated.
fn dataset_meant(err: &clap::Error, parent: Option<&str>) -> Option<String> {
    if parent.is_some() || err.kind() != ErrorKind::InvalidSubcommand {
        return None;
    }
    let word = typed(err, ContextKind::InvalidSubcommand)
        .into_iter()
        .next()?;
    let path = crate::source::local::is_path(&word);
    let reference = crate::source::Reference::parse(&word).is_ok();
    if !path && !reference && !crate::source::search::is_search(&word) {
        return None;
    }
    let repeated =
        !super::typed::may_hold_secret(&word) && crate::shown::mask_reference(&word) == word;
    let line = |command: &str| {
        let instead = if repeated {
            format!(
                "fetchloom {command} {}",
                crate::suggested::shell_word(&word)
            )
        } else {
            format!("fetchloom {command} <link>")
        };
        super::meant(&[&word], &[command, &word], instead)
    };
    Some(if path {
        format!(
            "`{}` adds files on this machine to the project",
            line("add")
        )
    } else {
        format!(
            "`{}` downloads once; `{}` pins it",
            line("get"),
            line("add")
        )
    })
}

/// the long option whose name is nearest to `typed` in spelling, ignoring case, among those of
/// the command `parent` and those every command takes.
fn option_meant(typed: &str, parent: Option<&str>) -> Option<String> {
    let long = typed.strip_prefix("--")?.to_lowercase();
    // what other tools call it, which no spelling reaches
    if parent == Some("add") && long == "name" {
        return Some(super::meant(&[typed], &["--as"], "--as".to_owned()));
    }
    let root = args::Args::command();
    let command = parent.map_or(Some(&root), |parent| {
        parent
            .split(' ')
            .try_fold(&root, |command, name| command.find_subcommand(name))
    })?;
    let own = parent
        .map(|_| command.get_arguments())
        .into_iter()
        .flatten();
    let every = root
        .get_arguments()
        .filter(|arg| parent.is_none() || arg.is_global_set());
    let names = own
        .chain(every)
        .filter(|arg| !arg.is_hide_set())
        .filter_map(clap::Arg::get_long);
    let option = format!("--{}", name::closest(&long, names)?);
    Some(super::meant(&[typed], &[&option], option.clone()))
}

/// the command nearest to `typed` in spelling, ignoring case, among those of `parent`, or the
/// whole command when `typed` names one a level down, as `verify` does `cache verify`.
fn command_meant(typed: &str, parent: Option<&str>) -> Option<String> {
    let root = args::Args::command();
    let holder = parent.map_or(Some(&root), |parent| {
        parent
            .split(' ')
            .try_fold(&root, |command, name| command.find_subcommand(name))
    })?;
    let lower = typed.to_lowercase();
    // what other tools call them, which no spelling reaches
    let other = match lower.as_str() {
        "rm" => Some("remove"),
        "ls" => Some("list"),
        "version" => Some("--version"),
        _ => None,
    };
    if let Some(meant) = other.filter(|_| parent.is_none()) {
        return Some(super::meant(
            &[typed],
            &[meant],
            format!("fetchloom {meant}"),
        ));
    }
    let names = holder
        .get_subcommands()
        .filter(|command| !command.is_hide_set())
        .map(clap::Command::get_name);
    if let Some(best) = name::closest(&lower, names) {
        let instead = match parent {
            Some(parent) => format!("fetchloom {parent} {best}"),
            None => format!("fetchloom {best}"),
        };
        return Some(super::meant(&[typed], &[best], instead));
    }
    let nested = nested(&lower).filter(|_| parent.is_none())?;
    let meant: Vec<&str> = nested.split(' ').collect();
    Some(super::meant(
        &[typed],
        &meant,
        format!("fetchloom {nested}"),
    ))
}

/// an argument as a person types it: `--as <name>` is `--as`, and `--verbose...` is `--verbose`.
fn bare(arg: &str) -> &str {
    arg.split(' ').next().unwrap_or(arg).trim_end_matches("...")
}

fn misplaced_option(argument: &str, parent: Option<&str>) -> Option<String> {
    let long = argument.strip_prefix("--")?.split('=').next()?;
    // `add --check` reads as a check of a pin, which for an output is a status check, and a dry
    // run of the same add shows what pinning it again changes
    if parent == Some("add") && long == "check" {
        return Some(format!(
            "add has no --check: `{}` checks every pinned file, each output's folder whole, and `{}` shows what pinning an output again would change",
            crate::suggested::command("status --verify --check"),
            crate::suggested::command("add <folder> --as <name> --dry-run")
        ));
    }
    let command = args::Args::command();
    let nested = command.get_subcommands().flat_map(|outer| {
        std::iter::once((outer, outer.get_name().to_owned())).chain(
            outer
                .get_subcommands()
                .map(move |inner| (inner, format!("{} {}", outer.get_name(), inner.get_name()))),
        )
    });
    let owners: Vec<_> = nested
        .filter_map(|(command, name)| {
            let option = command
                .get_arguments()
                .find(|arg| arg.get_long() == Some(long))?;
            Some((command, name, option))
        })
        .collect();
    let (first, first_name, option) = owners.first()?;
    let names: Vec<_> = owners.iter().map(|(_, name, _)| name.as_str()).collect();
    let commands = crate::units::listed(&names, "and");
    let mut example = format!("fetchloom {first_name}");
    // a positional also counts when the command needs it or an option in its place
    let needed = |arg: &clap::Arg| {
        arg.is_required_set()
            || first.get_groups().any(|group| {
                group.is_required_set() && group.get_args().any(|id| id == arg.get_id())
            })
    };
    for arg in first.get_positionals().filter(|arg| needed(arg)) {
        let name = arg
            .get_value_names()
            .and_then(|names| names.first())
            .map_or(arg.get_id().as_str(), |name| name.as_str());
        let _ = write!(example, " <{name}>");
    }
    let _ = write!(example, " --{long}");
    if option.get_action().takes_values() {
        let value = option
            .get_value_names()
            .and_then(|names| names.first())
            .map_or("value", |name| name.as_str());
        if value == "glob" {
            example.push_str(" \"*.csv\"");
        } else {
            let _ = write!(example, " <{value}>");
        }
    }
    // after a command that lacks it, the place was right and the command was not, unless the
    // command has an option of a near spelling
    if let Some(parent) = parent.filter(|parent| !names.contains(parent)) {
        if let Some(meant) = option_meant(argument, Some(parent)) {
            return Some(format!("did you mean `{meant}`?"));
        }
        return Some(format!(
            "{parent} has no --{long}; it is an option of {commands}, as in {example}"
        ));
    }
    // before the command it belongs to, the line with it moved after that command is the fix
    let flag = !option.get_action().takes_values() || argument.contains('=');
    if let Some(parent) = parent.filter(|_| flag) {
        let mut typed = vec![argument];
        typed.extend(parent.split(' '));
        let mut meant: Vec<&str> = parent.split(' ').collect();
        meant.push(argument);
        let line = super::meant(&typed, &meant, format!("fetchloom {parent} {argument}"));
        return Some(format!("did you mean `{line}`?"));
    }
    Some(format!(
        "--{long} is an option of {commands}, so it goes after the command, as in {example}"
    ))
}

fn first_line(err: &clap::Error) -> String {
    let text = err.to_string();
    let line = text.lines().next().unwrap_or_default();
    let mut line = line.strip_prefix("error: ").unwrap_or(line).to_owned();
    // clap quotes what was typed, which may be a link with a secret in its query
    for kind in [
        ContextKind::InvalidArg,
        ContextKind::InvalidValue,
        ContextKind::InvalidSubcommand,
    ] {
        for value in typed(err, kind) {
            let masked = crate::shown::mask_reference(&value);
            if masked != value {
                line = line.replace(&value, &masked);
            }
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(arguments: &[&str]) -> Result<Error, Box<dyn std::error::Error>> {
        problem_in(arguments, None)
    }

    /// [`problem`] where `SHELL` is `shell`.
    fn problem_in(
        arguments: &[&str],
        shell: Option<&str>,
    ) -> Result<Error, Box<dyn std::error::Error>> {
        let error = args::Args::command()
            .try_get_matches_from(arguments)
            .err()
            .ok_or("the invalid command unexpectedly parsed")?;
        let parsed = args::Args::command()
            .ignore_errors(true)
            .try_get_matches_from(arguments)?;
        let line: Vec<String> = arguments[1..]
            .iter()
            .map(|word| (*word).to_owned())
            .collect();
        Ok(describe(
            &error,
            (named_command(&parsed).as_deref(), &line),
            shell.map(std::ffi::OsStr::new),
        ))
    }

    /// a command that needs one of a few values lists them, the shell `SHELL` names first, so the
    /// fix needs no second run for the list.
    #[test]
    fn a_missing_choice_lists_what_it_may_be() -> Result<(), Box<dyn std::error::Error>> {
        let accounts = "use one of hf, kaggle, zenodo, figshare, osf, dryad, github, gitlab, s2, earthdata, physionet or a host name";
        for (arguments, shell, help) in [
            (
                &["fetchloom", "completions"][..],
                Some("/usr/bin/zsh"),
                "use one of zsh, bash, elvish, fish or powershell, as in `fetchloom completions zsh`".to_owned(),
            ),
            (
                &["fetchloom", "completions"],
                None,
                "use one of bash, elvish, fish, powershell or zsh, as in `fetchloom completions bash`".to_owned(),
            ),
            (
                &["fetchloom", "auth", "login"],
                None,
                format!("{accounts}, as in `fetchloom auth login hf`"),
            ),
            (
                &["fetchloom", "auth", "logout"],
                None,
                format!("{accounts}, as in `fetchloom auth logout hf`"),
            ),
        ] {
            let error = problem_in(arguments, shell)?;
            assert_eq!(error.help.as_deref(), Some(help.as_str()), "{arguments:?}");
        }
        Ok(())
    }

    /// an option of the command typed after it, put before it, gets that very line with the
    /// option moved, as other typos do.
    #[test]
    fn an_option_before_its_command_is_moved_after_it() -> Result<(), Box<dyn std::error::Error>> {
        for (arguments, meant) in [
            (
                &["fetchloom", "--dry-run", "sync"][..],
                "fetchloom sync --dry-run",
            ),
            (
                &["fetchloom", "--now", "cache", "gc"],
                "fetchloom cache gc --now",
            ),
        ] {
            let error = problem(arguments)?;
            assert_eq!(
                error.help.as_deref(),
                Some(format!("did you mean `{meant}`?").as_str()),
                "{arguments:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn misplaced_options_name_their_commands_and_show_correct_placement()
    -> Result<(), Box<dyn std::error::Error>> {
        for (option, arguments, expected) in [
            (
                "--select",
                vec!["fetchloom", "--select", "*.csv", "add", "zenodo:1"],
                "--select is an option of add and get, so it goes after the command, as in fetchloom add <link> --select \"*.csv\"",
            ),
            (
                "--force",
                vec!["fetchloom", "--force"],
                "--force is an option of sync, export and get, so it goes after the command, as in fetchloom sync --force",
            ),
            (
                "--select",
                vec!["fetchloom", "status", "--select", "*.csv"],
                "status has no --select; it is an option of add and get, as in fetchloom add <link> --select \"*.csv\"",
            ),
            (
                "--check",
                vec![
                    "fetchloom",
                    "add",
                    "data/processed",
                    "--as",
                    "processed",
                    "--check",
                ],
                "add has no --check: `fetchloom status --verify --check` checks every pinned file, each output's folder whole, and `fetchloom add <folder> --as <name> --dry-run` shows what pinning an output again would change",
            ),
        ] {
            let error = problem(&arguments)?;
            assert_eq!(error.help.as_deref(), Some(expected), "{option}");
        }
        Ok(())
    }

    #[test]
    fn extra_positionals_are_arguments_not_options() -> Result<(), Box<dyn std::error::Error>> {
        for (arguments, expected) in [
            (
                &["fetchloom", "status", "iris"][..],
                "unexpected argument \"iris\"",
            ),
            (
                &["fetchloom", "status", "--", "-iris"],
                "unexpected argument \"-iris\"",
            ),
        ] {
            assert_eq!(problem(arguments)?.message, expected);
        }
        Ok(())
    }

    /// the error has one shape everywhere: the command, what its usage says it needs, the usage.
    #[test]
    fn a_missing_argument_is_named_as_what_the_command_needs()
    -> Result<(), Box<dyn std::error::Error>> {
        let table = [
            ("add", "add needs <link>, <path> or -i <file>"),
            ("get", "get needs <link>"),
            ("search", "search needs <words>"),
            ("exclude", "exclude needs <path>"),
            ("drop", "drop needs <name>"),
            ("path", "path needs <name>"),
            ("completions", "completions needs <shell>"),
            ("auth login", "auth login needs <account>"),
            ("auth logout", "auth logout needs <account>"),
            ("settings set", "settings set needs <key> <value>"),
            ("settings unset", "settings unset needs <key>"),
        ];
        for (command, expected) in table {
            let arguments: Vec<&str> = std::iter::once("fetchloom")
                .chain(command.split(' '))
                .collect();
            let error = problem(&arguments)?;
            assert_eq!(error.message, expected, "{command}");
            assert!(error.details[0].starts_with(&format!("usage: fetchloom {command} ")));
        }
        let root = args::Args::command();
        let mut commands: Vec<Vec<&str>> = root
            .get_subcommands()
            .map(|command| vec![command.get_name()])
            .collect();
        let mut refused = Vec::new();
        while let Some(path) = commands.pop() {
            let command = path
                .iter()
                .try_fold(&root, |command, name| command.find_subcommand(name))
                .ok_or("a listed command is not found")?;
            commands.extend(command.get_subcommands().map(|inner| {
                let mut deeper = path.clone();
                deeper.push(inner.get_name());
                deeper
            }));
            let arguments = std::iter::once("fetchloom").chain(path.iter().copied());
            if args::Args::command()
                .try_get_matches_from(arguments)
                .is_err_and(|err| err.kind() == ErrorKind::MissingRequiredArgument)
            {
                refused.push(path.join(" "));
            }
        }
        refused.sort_unstable();
        let mut named: Vec<&str> = table.iter().map(|(command, _)| *command).collect();
        named.sort_unstable();
        assert_eq!(
            refused, named,
            "every command refused without an argument is in the table"
        );
        Ok(())
    }

    #[test]
    fn a_secret_in_a_mistyped_link_stays_masked() -> Result<(), Box<dyn std::error::Error>> {
        let link = "https://example.org/file?token=AUDIT_CANARY";
        for arguments in [
            &["fetchloom", "status", link][..],
            &["fetchloom", link],
            &[
                "fetchloom",
                "get",
                "https://example.org/x",
                "--sha256",
                link,
            ],
            &["fetchloom", "--color", link, "sync"],
        ] {
            let error = problem(arguments)?;
            let shown = format!("{} {:?} {:?}", error.message, error.details, error.help);
            assert!(!shown.contains("AUDIT_CANARY"), "{arguments:?}: {shown}");
            assert!(shown.contains("token=***"), "{arguments:?}: {shown}");
        }
        Ok(())
    }

    /// clap words an error the match above leaves alone, as too many values, and a link it quotes
    /// keeps its secret masked there too.
    #[test]
    fn a_usage_error_clap_words_masks_a_query_secret() {
        let mut error = clap::Error::new(ErrorKind::TooManyValues).with_cmd(&args::Args::command());
        error.insert(
            ContextKind::InvalidArg,
            ContextValue::String("--select <glob>".to_owned()),
        );
        error.insert(
            ContextKind::InvalidValue,
            ContextValue::String("https://example.org/a.csv?token=AUDIT_CANARY".to_owned()),
        );
        let said = message(&error);
        assert!(
            said.contains("https://example.org/a.csv?token=***"),
            "{said}"
        );
        assert!(!said.contains("AUDIT_CANARY"), "{said}");
    }

    #[test]
    fn command_typos_find_the_command_by_its_spelling() -> Result<(), Box<dyn std::error::Error>> {
        for (arguments, meant) in [
            (&["fetchloom", "seach", "iris"][..], "fetchloom search"),
            (&["fetchloom", "sarch"], "fetchloom search"),
            (&["fetchloom", "serach"], "fetchloom search"),
            (&["fetchloom", "saerch"], "fetchloom search"),
            (&["fetchloom", "Search", "iris"], "fetchloom search"),
            (&["fetchloom", "SEARCH"], "fetchloom search"),
            (&["fetchloom", "stauts"], "fetchloom status"),
            (&["fetchloom", "settigns"], "fetchloom settings"),
            (&["fetchloom", "auht"], "fetchloom auth"),
            (&["fetchloom", "pth"], "fetchloom path"),
            (&["fetchloom", "ad", "iris"], "fetchloom add"),
            (&["fetchloom", "Add"], "fetchloom add"),
            (&["fetchloom", "snyc"], "fetchloom sync"),
            (&["fetchloom", "cache", "gx"], "fetchloom cache gc"),
            (&["fetchloom", "VERIFY"], "fetchloom cache verify"),
            (&["fetchloom", "rm", "iris"], "fetchloom remove"),
            (&["fetchloom", "ls"], "fetchloom list"),
            (&["fetchloom", "version"], "fetchloom --version"),
        ] {
            assert_eq!(
                problem(arguments)?.help.as_deref(),
                Some(format!("did you mean `{meant}`?").as_str()),
                "{arguments:?}"
            );
        }
        assert_eq!(
            problem(&["fetchloom", "Install"])?.help.as_deref(),
            Some("`fetchloom add <name>` adds a dataset; `fetchloom sync` fills data/")
        );
        assert_eq!(
            problem(&["fetchloom", "%%"])?.help.as_deref(),
            Some("`fetchloom --help` lists commands and options")
        );
        Ok(())
    }

    /// a link, an id, a name or a path where the command goes is what the person wants fetched,
    /// so the help puts get or add before it, as it does for `download`.
    #[test]
    fn a_dataset_where_the_command_goes_is_answered_with_get_and_add()
    -> Result<(), Box<dyn std::error::Error>> {
        for word in [
            "iris",
            "GSE60450",
            "https://example.org/data/penguins.csv",
            "zenodo:3608990",
            "10.5281/zenodo.3608990",
        ] {
            let error = problem(&["fetchloom", word])?;
            assert_eq!(
                error.message,
                format!("there is no command called \"{word}\"")
            );
            assert_eq!(
                error.help.as_deref(),
                Some(
                    format!(
                        "`fetchloom get {word}` downloads once; `fetchloom add {word}` pins it"
                    )
                    .as_str()
                ),
                "{word}"
            );
        }
        assert_eq!(
            problem(&["fetchloom", "../measurements"])?.help.as_deref(),
            Some("`fetchloom add ../measurements` adds files on this machine to the project")
        );
        // a link that may hold a secret is never repeated
        assert_eq!(
            problem(&[
                "fetchloom",
                "https://example.org/data.csv?token=SECRET_CANARY"
            ])?
            .help
            .as_deref(),
            Some("`fetchloom get <link>` downloads once; `fetchloom add <link>` pins it")
        );
        // a word a level down is no dataset
        assert_eq!(
            problem(&["fetchloom", "cache", "iris"])?.help.as_deref(),
            Some("`fetchloom cache --help` says what it takes")
        );
        Ok(())
    }

    #[test]
    fn option_typos_and_wrong_values_are_answered_alike() -> Result<(), Box<dyn std::error::Error>>
    {
        for (arguments, meant) in [
            (
                &["fetchloom", "add", "--yse", "zenodo:3608990"][..],
                "--yes",
            ),
            (&["fetchloom", "search", "iris", "--limt", "5"], "--limit"),
            (&["fetchloom", "search", "iris", "--limt=5"], "--limit"),
            (
                &["fetchloom", "search", "iris", "--sorce", "kaggle"],
                "--source",
            ),
            (&["fetchloom", "--ofline", "sync"], "--offline"),
            (&["fetchloom", "sync", "--Dry-Run"], "--dry-run"),
            (&["fetchloom", "--verison"], "--version"),
            (&["fetchloom", "add", "--name", "x", "iris"], "--as"),
        ] {
            let error = problem(arguments)?;
            assert_eq!(
                error.help.as_deref(),
                Some(format!("did you mean `{meant}`?").as_str()),
                "{arguments:?}"
            );
        }
        for (arguments, message, help) in [
            (
                &["fetchloom", "search", "iris", "--limit", "50"][..],
                "--limit cannot be \"50\"",
                "use a whole number from 1 to 20",
            ),
            (
                &["fetchloom", "search", "iris", "--limit=0"],
                "--limit cannot be \"0\"",
                "use a whole number from 1 to 20",
            ),
            (
                &["fetchloom", "search", "iris", "--limit", "many"],
                "--limit cannot be \"many\"",
                "use a whole number from 1 to 20",
            ),
            (
                &[
                    "fetchloom",
                    "get",
                    "https://example.org/x",
                    "--sha256",
                    "abc",
                ],
                "--sha256 cannot be \"abc\"",
                "a SHA-256 is 64 hex digits",
            ),
        ] {
            let error = problem(arguments)?;
            assert_eq!(error.message, message, "{arguments:?}");
            assert_eq!(error.help.as_deref(), Some(help), "{arguments:?}");
        }
        Ok(())
    }

    /// a key and its value written as one word, and a revision with a `-` before it, are each
    /// answered with the line they meant.
    #[test]
    fn a_joined_setting_and_a_dashed_revision_get_the_line_meant()
    -> Result<(), Box<dyn std::error::Error>> {
        let joined = problem(&["fetchloom", "settings", "set", "jobs=4"])?;
        assert_eq!(joined.message, "settings set needs <key> <value>");
        assert_eq!(
            joined.help.as_deref(),
            Some("write the key and its value apart, as in `fetchloom settings set jobs 4`")
        );
        for (revision, meant) in [("-HEAD", "HEAD"), ("-main", "main"), ("-HEAD~1", "HEAD~1")] {
            let dashed = problem(&["fetchloom", "diff", revision])?;
            assert_eq!(
                dashed.message,
                format!("a revision cannot start with -, as \"{revision}\" does")
            );
            assert_eq!(
                dashed.help.as_deref(),
                Some(format!("did you mean `fetchloom diff {meant}`?").as_str()),
                "{revision}"
            );
        }
        // a short option of fetchloom's own, as -v, is no revision
        let option = problem(&["fetchloom", "diff", "-vx"])?;
        assert!(!option.message.contains("revision"), "{}", option.message);
        Ok(())
    }

    #[test]
    fn init_says_no_setup_is_needed() -> Result<(), Box<dyn std::error::Error>> {
        let init = problem(&["fetchloom", "init"])?;
        assert_eq!(init.message, "there is no command called \"init\"");
        assert_eq!(
            init.help.as_deref(),
            Some("no init needed: `fetchloom add <link>` starts a project in this folder")
        );
        let new = problem(&["fetchloom", "new"])?;
        assert!(new.help.unwrap().starts_with("no setup needed: "));
        Ok(())
    }

    #[test]
    fn words_from_other_tools_point_to_the_command_meant() -> Result<(), Box<dyn std::error::Error>>
    {
        for (word, help) in [
            (
                "install",
                "`fetchloom add <name>` adds a dataset; `fetchloom sync` fills data/",
            ),
            (
                "download",
                "`fetchloom get <name>` downloads once; `fetchloom add <name>` pins it",
            ),
            (
                "fetch",
                "`fetchloom get <name>` downloads once; `fetchloom add <name>` pins it",
            ),
            (
                "pull",
                "`fetchloom sync` puts the files data.lock pins into data/",
            ),
            (
                "clone",
                "clone the git repository, then run `fetchloom sync`",
            ),
            (
                "update",
                "`fetchloom lock --upgrade` looks for newer data, then `fetchloom sync`",
            ),
            (
                "upgrade",
                "`fetchloom lock --upgrade` looks for newer data, then `fetchloom sync`",
            ),
            (
                "delete",
                "`fetchloom remove <name>` removes a dataset from the project",
            ),
            (
                "uninstall",
                "`fetchloom remove <name>` removes a dataset from the project",
            ),
            (
                "config",
                "`fetchloom settings` shows each setting; `fetchloom settings set <key> <value>` changes one",
            ),
            (
                "clean",
                "`fetchloom cache gc` frees what no project needs; `fetchloom drop <name>` frees a dataset here",
            ),
            (
                "import",
                "`fetchloom add <path>` adds files on this machine to the project",
            ),
            (
                "show",
                "`fetchloom list` shows the project's datasets; `fetchloom list <name>` one",
            ),
            (
                "info",
                "`fetchloom list` shows the project's datasets; `fetchloom list <name>` one",
            ),
        ] {
            let error = problem(&["fetchloom", word])?;
            assert_eq!(
                error.message,
                format!("there is no command called \"{word}\"")
            );
            assert_eq!(error.help.as_deref(), Some(help), "{word}");
        }
        for word in ["get", "show", "list"] {
            assert_eq!(
                problem(&["fetchloom", "settings", word, "jobs"])?
                    .help
                    .as_deref(),
                Some("`fetchloom settings` shows each setting, its value and where it came from"),
                "{word}"
            );
        }
        let status = problem(&["fetchloom", "auth", "status"])?;
        assert_eq!(status.message, "there is no command called \"status\"");
        assert_eq!(
            status.help.as_deref(),
            Some("`fetchloom auth` alone lists each account and whether it is signed in")
        );
        Ok(())
    }

    /// an option with a value given twice is told as that, never as a clash with itself, since
    /// which value was meant is the person's to say.
    #[test]
    fn an_option_given_twice_is_told_as_twice() -> Result<(), Box<dyn std::error::Error>> {
        let error = problem(&["fetchloom", "push", "--to", "/mnt/a", "--to", "/mnt/b"])?;
        assert_eq!(error.kind, Kind::Usage);
        assert_eq!(error.message, "--to was given twice");
        assert_eq!(
            error.help.as_deref(),
            Some("give --to once, with the value you mean")
        );
        Ok(())
    }

    /// `settings unset` takes out one key at a time, as `settings set` saves one, so a second key
    /// is told as that, with the first unset to run.
    #[test]
    fn settings_unset_of_two_keys_takes_one_at_a_time() -> Result<(), Box<dyn std::error::Error>> {
        let error = problem(&["fetchloom", "settings", "unset", "cache_budget", "cache"])?;
        assert_eq!(error.kind, Kind::Usage);
        assert_eq!(
            error.message,
            "settings unset takes out one key at a time, and was given cache_budget and cache"
        );
        assert_eq!(
            error.help.as_deref(),
            Some("run `fetchloom settings unset cache_budget`, then unset the next")
        );
        Ok(())
    }

    /// --force with --dir in either order says what --force replaces, not only that they clash.
    #[test]
    fn force_with_a_folder_says_what_force_replaces() -> Result<(), Box<dyn std::error::Error>> {
        for arguments in [
            &["fetchloom", "get", "zenodo:1", "--dir", "a", "--force"][..],
            &["fetchloom", "get", "zenodo:1", "--force", "--dir", "a"],
        ] {
            let error = problem(arguments)?;
            assert_eq!(error.kind, Kind::Usage);
            assert_eq!(
                error.message,
                "--force replaces only the file -o names, so it cannot go with --dir"
            );
            assert_eq!(
                error.help.as_deref(),
                Some(
                    "leave out --force and give --dir an empty folder, or write one file with -o <file> --force"
                )
            );
        }
        Ok(())
    }

    #[test]
    fn command_errors_link_to_their_own_help() -> Result<(), Box<dyn std::error::Error>> {
        for (arguments, expected) in [
            (
                &["fetchloom", "get", "--wat"][..],
                "`fetchloom get --help` says what it takes",
            ),
            (
                &["fetchloom", "status", "iris"],
                "`fetchloom status --help` says what it takes",
            ),
            (
                &["fetchloom", "cache", "verify", "--wat"],
                "`fetchloom cache verify --help` says what it takes",
            ),
            (
                &["fetchloom", "--wat"],
                "`fetchloom --help` lists commands and options",
            ),
        ] {
            assert_eq!(problem(arguments)?.help.as_deref(), Some(expected));
        }
        Ok(())
    }
}
