//! the command line as clap reads it. every heading and placeholder is lowercase, like the docs.

#![allow(
    rustdoc::invalid_html_tags,
    reason = "clap prints doc comments as help text, so `<file>` and `<dir>` cannot be escaped"
)]

use std::path::PathBuf;

use clap::error::ErrorKind;
use clap::{ArgAction, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};

use crate::digest::Sha256;
use crate::error::{SITE, site};
use crate::output::{ColorChoice, Style};

const TEMPLATE: &str = "{about}\n\nusage: {usage}\n\n{all-args}{after-help}";

/// the heading of the options every command takes, apart from a command's own `options`.
const GLOBAL: &str = "global options";

/// what each command's help ends with: command lines to copy, then what it changes on disk.
mod examples {
    pub(super) const ADD: &str = "examples:
  fetchloom add iris    # at a terminal, pick one from a list
  fetchloom add geo:GSE60450 --select \"matrix/*\" --dry-run
  fetchloom add ./flowers    # files on this machine, copied into the cache
  fetchloom add -i links.txt    # one dataset of the files a list links to

on disk: writes data.toml and data.lock, and places the dataset's files in data/<name>, where fetchloom manages them, with a .gitignore that keeps them out of git. files on this machine are only read, and a folder inside the project is kept where it is instead, as an output, whose files stay yours. --no-sync writes only data.toml and data.lock. --dry-run writes nothing";

    pub(super) const REMOVE: &str = "examples:
  fetchloom remove iris
  fetchloom remove iris wine --dry-run
  fetchloom remove flowers --json

on disk: edits data.toml and data.lock, and deletes the unchanged files fetchloom placed for the dataset in data/. an output, a folder of your own files inside the project that add recorded where it is, keeps its files, which fetchloom stops tracking, and loses only the .gitignore fetchloom made there. a dataset imported from files on this machine is removed only after a yes, since no source can give its files back once they leave data/ and the cache: the run asks, and --yes answers for scripts. --dry-run writes nothing";

    pub(super) const EXCLUDE: &str = "examples:
  fetchloom exclude data/pets/images/dog_010_corrupt.png
  fetchloom exclude data/pets/images/blurry --dry-run
  fetchloom exclude data/eeg/sub-07 --json

on disk: writes a pattern for each file into data.toml, takes a file its source lists out of data.lock too, and deletes the unchanged files it names from data/. to bring a file back, delete its pattern from data.toml and run `fetchloom sync`. --dry-run writes nothing";

    pub(super) const DROP: &str = "examples:
  fetchloom drop pets    # free its space here; data.lock keeps it
  fetchloom drop pets --dry-run    # check where its files are, freeing nothing

on disk: deletes the unchanged files fetchloom placed for the datasets in data/ and their files in the cache that no other dataset or project needs, and notes in .fetchloom/state that they are dropped here. an output, a folder of your own files inside the project that add recorded where it is, keeps its files, and only the cache's copy goes. it first asks the mirrors and sources whether they still have each file. `fetchloom sync <name>` brings one back. --dry-run writes nothing";

    pub(super) const SYNC: &str = "examples:
  fetchloom sync    # put data.lock's files in data/
  fetchloom sync iris    # only iris
  fetchloom sync --locked --verify    # for CI, hashing every file
  fetchloom sync --force iris --dry-run    # what --force would replace in iris

on disk: updates the data folder from data.lock, writing data.lock first if needed unless --locked, and keeps each dataset's folder out of git with a .gitignore in it. given names, it changes only those datasets' entries and files. reports files it cannot replace without --force. --dry-run writes nothing";

    pub(super) const LOCK: &str = "examples:
  fetchloom lock    # write data.lock from data.toml only
  fetchloom lock --check    # fail if data.lock is out of date, for CI
  fetchloom lock --upgrade iris    # record the newest data iris's source has
  fetchloom lock --theirs iris    # after a git merge, keep their side of iris

on disk: writes data.lock and may add files to the cache. after a git merge, it merges data.toml and data.lock without downloading. --check and --dry-run write nothing";

    pub(super) const STATUS: &str = "examples:
  fetchloom status
  fetchloom status --verify
  fetchloom status --check    # for scripts: fail while the data is not ready
  fetchloom status --json

on disk: nothing. it reads data.toml, data.lock and data/, and asks no server";

    pub(super) const AUDIT: &str = "examples:
  fetchloom audit
  fetchloom audit iris
  fetchloom audit --check    # for CI: fail if a source lost a file or changed
  fetchloom audit --json

on disk: nothing. it reads data.toml and data.lock and asks each source and mirror over the network: one small request a file, and one or two a dataset";

    pub(super) const DIFF: &str = "examples:
  fetchloom diff    # data.lock against HEAD's, files too
  fetchloom diff main    # this branch, edits too, against main
  fetchloom diff HEAD~1 HEAD --json    # what the last commit changed
  fetchloom diff -q origin/main    # a line for each dataset alone

on disk: nothing. it reads data.lock and data.lock.d from git's objects, and from the project folder when no second commit is named";

    pub(super) const LIST: &str = "examples:
  fetchloom list
  fetchloom list iris
  fetchloom list --json

on disk: nothing. it reads data.toml, data.lock and what the cache recorded of each archive";

    pub(super) const EXPORT: &str = "examples:
  fetchloom export > data.sha256    # for sha256sum -c
  fetchloom export --format links iris    # each link and SHA-256
  fetchloom export --format aria2 -o sources.aria2    # for aria2c -i
  fetchloom export --format bibtex -o data.bib    # a citation per dataset

on disk: nothing, or the one file -o names, which it never replaces without --force. it reads data.toml, data.lock and what the cache recorded of each archive. bibtex, csl and ris ask doi.org once for each DOI, and nothing offline";

    pub(super) const PUSH: &str = "examples:
  fetchloom push --to /mnt/lab/fetchloom
  fetchloom push --to s3://lab-data/fetchloom
  fetchloom push iris --dry-run

on disk: copies the files data.lock lists from the cache into the mirror, which it starts in a folder that is new or empty, or a bucket prefix with no fetchloom-mirror file. what the cache lacks it takes from the data folder or downloads first. it never changes the project. --dry-run writes nothing

in a bucket: each file goes up once, checked by S3 against its SHA-256 and signed with the AWS keys fetchloom finds, as for s3_buckets. a key S3 refuses is named, with what the bucket's policy must grant it";

    pub(super) const PATH: &str = "examples:
  fetchloom path iris    # in python, fetchloom.path(\"iris\")
  fetchloom path iris/Iris.csv    # in R, fetchloom::path(\"iris/Iris.csv\")
  fetchloom path iris -q
  fetchloom path iris --locked

on disk: nothing when the dataset is ready. otherwise it syncs that dataset alone first, as `fetchloom sync <name>` does, or with --locked fails rather than change data.lock";

    pub(super) const SETTINGS: &str = "examples:
  fetchloom settings
  fetchloom settings --json
  fetchloom settings set push_to /mnt/lab/fetchloom
  fetchloom settings unset jobs

on disk: nothing. it reads the FETCHLOOM_* variables and the settings file. `settings set` and `settings unset` change the settings file";

    /// fetchloom's settings folder as the system `os` names it, in `std::env::consts::OS` words.
    /// the folder is the one `machine::settings_folder` gives, before an override of it.
    pub(super) fn settings_folder(os: &str) -> &'static str {
        match os {
            "windows" => "%APPDATA%\\fetchloom",
            "macos" => "~/Library/Application Support/fetchloom",
            _ => "~/.config/fetchloom",
        }
    }

    pub(super) fn set(os: &str) -> String {
        format!(
            "examples:
  fetchloom settings set jobs 16
  fetchloom settings set push_to /mnt/lab/fetchloom
  fetchloom settings set mirrors /mnt/lab/fetchloom https://data.lab.example

on disk: writes the one setting into your settings file: the file FETCHLOOM_SETTINGS names, else settings.toml in fetchloom's settings folder, {}, making the file and its folder when missing. comments and other settings stay. a value fetchloom would refuse is not written",
            settings_folder(os)
        )
    }

    pub(super) const UNSET: &str = "examples:
  fetchloom settings unset jobs
  fetchloom settings unset mirrors

on disk: takes the one setting out of the settings file. comments and other settings stay";

    pub(super) const CACHE: &str = "examples:
  fetchloom cache
  fetchloom cache gc
  fetchloom cache gc --now
  fetchloom cache verify

on disk: `cache` reports usage, against the cache_budget setting when one is set. `cache gc` deletes unused cached files; `cache verify` notes changed ones, which are downloaded again when needed. neither changes data/";

    pub(super) const GC: &str = "examples:
  fetchloom cache gc
  fetchloom cache gc --now
  fetchloom cache gc --now --dry-run

on disk: deletes cached files no project needs once they are a day old, or at once with --now. data/ stays as it is. --dry-run deletes nothing";

    pub(super) const VERIFY: &str = "examples:
  fetchloom cache verify
  fetchloom cache verify --json

on disk: notes changed cached files, which are downloaded again when next needed. data/ stays as it is";

    pub(super) const GET: &str = "examples:
  fetchloom get iris
  fetchloom get https://example.org/iris.csv -o iris.csv
  fetchloom get geo:GSE60450 --select \"matrix/*\"
  fetchloom get zenodo:3608990 figshare:34744689@1 --dir downloads

on disk: writes one folder for each link, or with -o the one file it names, through the cache. does not create data.toml or data.lock";

    pub(super) const SEARCH: &str = "examples:
  fetchloom search iris
  fetchloom search fashion mnist
  fetchloom search iris --source kaggle,zenodo --limit 5
  fetchloom search iris --json

on disk: nothing. prints the exact reference of each match, such as zenodo:3608990, and downloads nothing";

    pub(super) fn auth(os: &str) -> String {
        format!(
            "examples:
  fetchloom auth
  fetchloom auth login hf
  fetchloom auth logout zenodo

on disk: nothing. `auth login` saves hugging face and kaggle keys where their own tools read them, logins in .netrc, and other keys in the system's credential store, or where there is none, in credentials.json in fetchloom's settings folder, {}, readable only by you",
            settings_folder(os)
        )
    }

    pub(super) fn login(os: &str) -> String {
        format!(
            "examples:
  fetchloom auth login hf
  fetchloom auth login demo.dataverse.org --header x-dataverse-key
  fetchloom auth login data.example.org --browser firefox
  fetchloom auth login hf --with-token < token.txt    # the key on stdin

on disk: hugging face keys go where `hf auth login` puts them, kaggle keys in ~/.kaggle, logins in .netrc, which curl and wget read too unless the login names a port, and other keys in the system's credential store, or where there is none, in credentials.json in fetchloom's settings folder, {}, readable only by you. asks before saving",
            settings_folder(os)
        )
    }

    pub(super) const LOGOUT: &str = "examples:
  fetchloom auth logout zenodo
  fetchloom auth logout hf

on disk: removes the saved key. asks first when other tools read it too";

    pub(super) const HELP: &str = "examples:
  fetchloom help concepts
  fetchloom help agents
  fetchloom help cache gc

on disk: nothing";

    pub(super) const COMPLETIONS: &str = "examples:
  fetchloom completions bash >> ~/.bash_completion
  fetchloom completions zsh > ~/.zfunc/_fetchloom
  fetchloom completions fish > ~/.config/fish/completions/fetchloom.fish
  fetchloom completions powershell | Out-String | Invoke-Expression

the script completes fl too, the short name the installers make, when fl runs this fetchloom

on disk: nothing. it prints the script on stdout, for a file your shell loads";
}

/// what fetchloom does, in the one line `--help` and `help` open with.
pub(crate) const ABOUT: &str =
    "fetchloom gives every copy of a project the exact research data it needs";

/// the commands a newcomer starts with, which `-h` and `--help` show first.
pub(super) const TOP_EXAMPLES: &str = "examples:
  fetchloom add iris    # in a project folder, pick an iris dataset
  fetchloom add geo:GSE60450    # a GEO series, by its accession
  fetchloom add ../measurements    # files on this machine, no network needed
  fetchloom sync    # in a clone, put data.lock's files in data/";

/// where the R package and the python helper are, which run fetchloom from R and python.
pub(super) fn helpers() -> String {
    format!("R and python helpers: {SITE}user/reference/")
}

/// what the welcome says fetchloom is for, below its name.
pub(crate) const PURPOSE: &str = "exact research data for every project, on every machine";

/// what a bare `fetchloom` shows outside a project, below its name: where to start, what it writes
/// and where to read more, each by its own name, since the analogy belongs to `help concepts`.
pub(crate) const WELCOME: &str = concat!(
    "start in a folder for your project:
  mkdir iris-study
  cd iris-study
  fetchloom add iris              pick an iris dataset online and pin its files
  fetchloom add ../measurements   copy this machine's files, no network needed

in a project you cloned:
  fetchloom sync                  put the pinned files in data/

what fetchloom writes:
  data.toml   the datasets you asked for
  data.lock   each file's size and SHA-256, so every machine gets the same bytes
  the cache   one copy of each file, shared by all your projects

more: `fetchloom --help` lists every command
docs: ",
    site!("")
);

/// put the exact data a project needs onto any machine with one command
#[derive(Debug, Parser)]
#[command(
    name = "fetchloom",
    about = ABOUT,
    long_about = None,
    after_help = TOP_EXAMPLES,
    version,
    disable_help_flag = true,
    disable_version_flag = true,
    disable_help_subcommand = true,
    subcommand_help_heading = "commands",
    subcommand_value_name = "command",
    override_usage = "fetchloom [options] <command>",
    help_template = TEMPLATE
)]
pub(crate) struct Args {
    #[command(subcommand)]
    pub(crate) command: Option<Command>,

    #[command(flatten)]
    pub(crate) global: Global,

    /// print help: -h the common part, --help all of it
    #[arg(short, long, action = ArgAction::Help, global = true, help_heading = GLOBAL)]
    help: Option<bool>,

    /// print the version
    #[arg(short = 'V', long, help_heading = GLOBAL)]
    pub(crate) version: bool,
}

/// `line` with each `/?`, `/h` and `/help` before a `--` read as `--help`, as windows programs
/// take them.
fn windows_help(line: Vec<std::ffi::OsString>) -> Vec<std::ffi::OsString> {
    let mut literal = false;
    line.into_iter()
        .map(|word| {
            literal |= word == "--";
            let asks = !literal
                && word.to_str().is_some_and(|word| {
                    ["/?", "/h", "/help"]
                        .iter()
                        .any(|ask| word.eq_ignore_ascii_case(ask))
                });
            if asks { "--help".into() } else { word }
        })
        .collect()
}

pub(super) fn read() -> Result<Args, clap::Error> {
    let mut command = command();
    let mut line = windows_help(std::env::args_os().collect());
    if let Some(topic) = json_help(&command, &line) {
        line = std::iter::once("fetchloom".into())
            .chain(std::iter::once("help".into()))
            .chain(topic.into_iter().map(Into::into))
            .chain(std::iter::once("--json".into()))
            .collect();
    }
    let mut matches = match command.try_get_matches_from_mut(line.clone()) {
        Ok(matches) => matches,
        // a mistake elsewhere on a line that asks for help still gets the help it asked for
        Err(error)
            if !matches!(
                error.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) =>
        {
            let Some(topic) = help_topic(&command, &line) else {
                return Err(error);
            };
            let asked = std::iter::once("fetchloom".to_owned())
                .chain(topic)
                .chain(std::iter::once("--help".to_owned()));
            return Err(match command.try_get_matches_from_mut(asked) {
                Err(help) if help.kind() == ErrorKind::DisplayHelp => help,
                _ => error,
            });
        }
        Err(error) => return Err(error),
    };
    Args::from_arg_matches_mut(&mut matches).map_err(|error| error.format(&mut command))
}

/// `--help` beside `--json` asks for the help document, which stdout promises under `--json`.
/// returns the command that help is about, in the form `help` takes.
fn json_help(command: &clap::Command, line: &[std::ffi::OsString]) -> Option<Vec<String>> {
    let json = line
        .iter()
        .skip(1)
        .take_while(|word| *word != "--")
        .any(|word| word == "--json");
    if !json {
        return None;
    }
    help_topic(command, line)
}

/// the command that a line asking for `-h` or `--help` is about, in the form `help` takes.
fn help_topic(command: &clap::Command, line: &[std::ffi::OsString]) -> Option<Vec<String>> {
    help_request(command, line).map(|(topic, _)| topic)
}

/// the command whose short help `-h` asks for on this run's command line, in the form `help`
/// takes. it is none when the line asks for no help, or asks for the whole help first with
/// `--help`.
pub(super) fn short_help() -> Option<Vec<String>> {
    let line: Vec<std::ffi::OsString> = std::env::args_os().collect();
    help_request(&Args::command(), &line)
        .filter(|(_, short)| *short)
        .map(|(topic, _)| topic)
}

/// the command that a line asking for help is about, in the form `help` takes, and whether the
/// first help it asks for is the short `-h`. clap takes the first.
fn help_request(
    command: &clap::Command,
    line: &[std::ffi::OsString],
) -> Option<(Vec<String>, bool)> {
    let mut topic = Vec::new();
    let mut current = command;
    let mut short = None;
    let mut value_next = false;
    let mut names = true;
    for word in line.iter().skip(1).take_while(|word| *word != "--") {
        if word == "--help" || word == "-h" {
            short.get_or_insert(word == "-h");
        }
        if std::mem::take(&mut value_next) {
            continue;
        }
        let option = word.to_string_lossy();
        if option.starts_with('-') {
            let (help, value) = help_option(command, current, &option);
            if help {
                short.get_or_insert(!option.starts_with("--"));
            }
            value_next = value;
            continue;
        }
        let Some(word) = word.to_str() else {
            names = false;
            continue;
        };
        if names {
            match current.find_subcommand(word) {
                // the words after help are its topic, so help's own page is the one asked for
                Some(sub) if sub.get_name() == "help" => {
                    topic.push(sub.get_name().to_owned());
                    names = false;
                }
                Some(sub) => {
                    topic.push(sub.get_name().to_owned());
                    current = sub;
                }
                None => names = false,
            }
        }
    }
    short.map(|short| (topic, short))
}

/// whether an option asks for help or consumes the next word. a value inside a short bundle,
/// such as the folder in `-qChome`, is neither another option nor a command name.
fn help_option(root: &clap::Command, current: &clap::Command, word: &str) -> (bool, bool) {
    let arguments = || current.get_arguments().chain(root.get_arguments());
    if let Some(long) = word.strip_prefix("--") {
        let next = !long.contains('=')
            && arguments()
                .any(|arg| arg.get_long() == Some(long) && arg.get_action().takes_values());
        return (word == "--help", next);
    }
    let mut shorts = word.trim_start_matches('-').chars();
    let mut asked = false;
    while let Some(short) = shorts.next() {
        let Some(arg) = arguments().find(|arg| arg.get_short() == Some(short)) else {
            break;
        };
        asked |= matches!(arg.get_action(), ArgAction::Help);
        if arg.get_action().takes_values() {
            return (asked, shorts.as_str().is_empty());
        }
    }
    (asked, false)
}

pub(super) fn command() -> clap::Command {
    // help is wrapped as it is printed, which keeps command lines in the examples whole
    linked(repeatable(Args::command()))
        .term_width(0)
        .color(if Style::stdout_color(color()) {
            clap::ColorChoice::Always
        } else {
            clap::ColorChoice::Never
        })
}

/// `command` with each switch allowed twice, the second mention counting as the first. a `--json`
/// that a wrapper adds to a line already holding it then runs. an option with a value given twice
/// still stops, since the person has to say which value was meant.
fn repeatable(command: clap::Command) -> clap::Command {
    command
        .mut_args(|arg| {
            if matches!(arg.get_action(), ArgAction::SetTrue) {
                let id = arg.get_id().clone();
                arg.overrides_with(id)
            } else {
                arg
            }
        })
        .mut_subcommands(repeatable)
}

/// the command with a docs link at the end of every command's help, and the place to report a bug
/// at the end of the top one.
fn linked(root: clap::Command) -> clap::Command {
    let page = |name: &str| match name {
        "help" => format!("{SITE}user/commands/"),
        "cache gc" => format!("{SITE}user/commands/cache/#gc"),
        "cache verify" => format!("{SITE}user/commands/cache/#verify"),
        "auth login" | "auth logout" => format!("{SITE}user/commands/auth/"),
        "settings set" | "settings unset" => format!("{SITE}user/commands/settings/"),
        _ => format!("{SITE}user/commands/{name}/"),
    };
    let append = |command: clap::Command, line: String| {
        let before = command
            .get_after_help()
            .map(ToString::to_string)
            .unwrap_or_default();
        let text = if before.is_empty() {
            line
        } else {
            format!("{before}\n\n{line}")
        };
        command.after_help(text)
    };
    let names: Vec<(String, Vec<String>)> = root
        .get_subcommands()
        .filter(|command| !command.is_hide_set())
        .map(|command| {
            let inner = command
                .get_subcommands()
                .filter(|inner| !inner.is_hide_set())
                .map(|inner| inner.get_name().to_owned())
                .collect();
            (command.get_name().to_owned(), inner)
        })
        .collect();
    let mut root = append(
        root,
        format!(
            "help topics: `fetchloom help <topic>` for concepts, environment, exit-codes, or \
             agents, what --json and exit codes tell scripts\n\
             {}\ndocs: {SITE}\nreport a bug: {}",
            helpers(),
            crate::error::ISSUES
        ),
    );
    for (name, inner) in names {
        root = root.mut_subcommand(&name, |mut command| {
            for sub in &inner {
                let docs = format!("docs: {}", page(&format!("{name} {sub}")));
                command = command.mut_subcommand(sub, |sub| append(sub, docs));
            }
            append(command, format!("docs: {}", page(&name)))
        });
    }
    root
}

/// the color choice from the command line. help can arrive before clap parses `--color`, and
/// flags after `--help` count too.
pub(super) fn color() -> ColorChoice {
    let mut choice = ColorChoice::Auto;
    let mut arguments = std::env::args_os().skip(1).take_while(|arg| arg != "--");
    while let Some(argument) = arguments.next() {
        let value = match argument.to_str() {
            Some("--color") => arguments.next().and_then(|value| value.into_string().ok()),
            Some(argument) => argument.strip_prefix("--color=").map(str::to_owned),
            None => None,
        };
        if let Some(value) = value.and_then(|value| ColorChoice::from_str(&value, false).ok()) {
            choice = value;
        }
    }
    choice
}

/// options every command takes.
#[derive(Clone, Debug, clap::Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a yes or no on the command line"
)]
pub(crate) struct Global {
    /// print only the answer, warnings and errors
    #[arg(
        short,
        long,
        global = true,
        conflicts_with = "verbose",
        help_heading = GLOBAL
    )]
    pub(crate) quiet: bool,

    /// say more: -v adds detail and counters, -vv adds debug logs
    #[arg(short, long, action = ArgAction::Count, global = true, help_heading = GLOBAL)]
    pub(crate) verbose: u8,

    /// print one JSON document on stdout, not the usual output
    #[arg(long, global = true, help_heading = GLOBAL)]
    pub(crate) json: bool,

    /// with --json, keep plain progress lines on stderr
    #[arg(long, global = true, help_heading = GLOBAL)]
    pub(crate) progress: bool,

    /// use only what is already on this machine
    #[arg(long, global = true, help_heading = GLOBAL)]
    pub(crate) offline: bool,

    /// answer yes to questions, but never pick a dataset for you
    #[arg(short, long, global = true, help_heading = GLOBAL)]
    pub(crate) yes: bool,

    /// when to use color: auto, the default, always or never
    #[arg(long, value_enum, value_name = "when", default_value_t = ColorChoice::Auto, hide_default_value = true, hide_possible_values = true, global = true, help_heading = GLOBAL)]
    pub(crate) color: ColorChoice,

    /// run as if fetchloom started in <dir>
    #[arg(
        short = 'C',
        value_name = "dir",
        global = true,
        help_heading = GLOBAL
    )]
    pub(crate) directory: Option<PathBuf>,

    /// ask the mirror at this folder, web address or S3 bucket, as `s3://bucket/prefix`, or
    /// `s3:https://host:port/bucket/prefix` at another service, for files before their sources.
    /// repeat it for more
    #[arg(long, value_name = "url", global = true, help_heading = GLOBAL)]
    pub(crate) mirror: Vec<String>,

    /// leave the settings file unread for this run
    #[arg(long, global = true, help_heading = GLOBAL)]
    pub(crate) no_config: bool,
}

#[derive(Clone, Debug, Subcommand)]
pub(crate) enum Command {
    /// add a dataset to the project and download it into the data folder
    #[command(override_usage = "fetchloom add [options] <link>...\n       fetchloom add [options] <path>\n       fetchloom add [options] -i <file>", help_template = TEMPLATE, after_help = examples::ADD)]
    Add(Add),

    /// remove a dataset and the files fetchloom placed for it
    #[command(override_usage = "fetchloom remove [options] <name>...", help_template = TEMPLATE, mut_arg("dry_run", |arg| arg.help(LOCAL_DRY_RUN)), after_help = examples::REMOVE)]
    Remove(Remove),

    /// leave files out of their dataset for good, such as bad samples
    #[command(override_usage = "fetchloom exclude [options] <path>...", help_template = TEMPLATE, mut_arg("dry_run", |arg| arg.help(LOCAL_DRY_RUN)), after_help = examples::EXCLUDE)]
    Exclude(Exclude),

    /// free a dataset's space here, keeping it in data.lock
    #[command(override_usage = "fetchloom drop [options] <name>...", help_template = TEMPLATE, mut_arg("dry_run", |arg| arg.help(DROP_DRY_RUN)), after_help = examples::DROP)]
    Drop(Drop),

    /// put the files data.lock lists into the data folder
    #[command(override_usage = "fetchloom sync [options] [name]...", help_template = TEMPLATE, after_help = examples::SYNC)]
    Sync(Sync),

    /// update data.lock from data.toml, without changing the data folder
    #[command(override_usage = "fetchloom lock [options]", help_template = TEMPLATE, after_help = examples::LOCK)]
    Lock(Lock),

    /// list files that are missing, changed locally or extra
    #[command(override_usage = "fetchloom status [options]", help_template = TEMPLATE, after_help = examples::STATUS)]
    Status(Status),

    /// ask the sources if data.lock's files are still served or changed
    #[command(override_usage = "fetchloom audit [options] [name]...", help_template = TEMPLATE, after_help = examples::AUDIT)]
    Audit(Audit),

    /// show what data.lock and its file lists changed between commits
    #[command(override_usage = "fetchloom diff [options] [from] [to]", help_template = TEMPLATE, after_help = examples::DIFF)]
    Diff(Diff),

    /// list the datasets: source, size and, if there is room, folder
    #[command(override_usage = "fetchloom list [options] [name]", help_template = TEMPLATE, after_help = examples::LIST)]
    List(List),

    /// write the SHA-256 or link of each file, or citations of datasets
    #[command(override_usage = "fetchloom export [options] [name]...", help_template = TEMPLATE, after_help = examples::EXPORT)]
    Export(Export),

    /// copy the files data.lock lists into a folder or S3 bucket mirror
    #[command(override_usage = "fetchloom push [options] [name]...", help_template = TEMPLATE, mut_arg("dry_run", |arg| arg.help(PUSH_DRY_RUN)), after_help = examples::PUSH)]
    Push(Push),

    /// print where a dataset or a file in it is, syncing it if needed
    #[command(override_usage = "fetchloom path [options] <name>[/file]", help_template = TEMPLATE, after_help = examples::PATH)]
    Path(Path),

    /// show the cache, free what no project needs, or verify it
    #[command(override_usage = "fetchloom cache [options] [command]", help_template = TEMPLATE, subcommand_help_heading = "commands", subcommand_value_name = "command", after_help = examples::CACHE)]
    Cache(Cache),

    /// show each setting, or change one in the settings file
    #[command(override_usage = "fetchloom settings [options] [command]", help_template = TEMPLATE, subcommand_help_heading = "commands", subcommand_value_name = "command", after_help = examples::SETTINGS)]
    Settings(Settings),

    /// download a dataset once, without a project
    #[command(override_usage = "fetchloom get [options] <link>...", help_template = TEMPLATE, after_help = examples::GET)]
    Get(Get),

    /// find datasets on hugging face, kaggle, zenodo, GEO and more
    #[command(override_usage = "fetchloom search [options] <words>...", help_template = TEMPLATE, after_help = examples::SEARCH)]
    Search(Search),

    /// sign in for private data, or data with terms to accept
    #[command(override_usage = "fetchloom auth [options] [command]", help_template = TEMPLATE, subcommand_help_heading = "commands", subcommand_value_name = "command", after_help = examples::auth(std::env::consts::OS))]
    Auth(Auth),

    /// print a script that completes fetchloom's commands in a shell
    #[command(override_usage = "fetchloom completions [options] <shell>", help_template = TEMPLATE, after_help = examples::COMPLETIONS)]
    Completions(Completions),

    /// explain the ideas behind fetchloom, or one command
    #[command(override_usage = "fetchloom help [topic]...", help_template = TEMPLATE, after_help = examples::HELP)]
    Help(Help),
}

impl Command {
    /// the command's name, as `--json` reports it.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Command::Add(_) => "add",
            Command::Remove(_) => "remove",
            Command::Exclude(_) => "exclude",
            Command::Drop(_) => "drop",
            Command::Sync(_) => "sync",
            Command::Lock(_) => "lock",
            Command::Status(_) => "status",
            Command::Audit(_) => "audit",
            Command::Diff(_) => "diff",
            Command::List(_) => "list",
            Command::Export(_) => "export",
            Command::Push(_) => "push",
            Command::Path(_) => "path",
            Command::Cache(Cache { action: None }) => "cache",
            Command::Cache(Cache {
                action: Some(CacheAction::Gc(_)),
            }) => "cache gc",
            Command::Cache(Cache {
                action: Some(CacheAction::Verify),
            }) => "cache verify",
            Command::Settings(Settings { action: None }) => "settings",
            Command::Settings(Settings {
                action: Some(SettingsAction::Set(_)),
            }) => "settings set",
            Command::Settings(Settings {
                action: Some(SettingsAction::Unset(_)),
            }) => "settings unset",
            Command::Get(_) => "get",
            Command::Search(_) => "search",
            Command::Auth(Auth { action: None }) => "auth",
            Command::Auth(Auth {
                action: Some(AuthAction::Login(_)),
            }) => "auth login",
            Command::Auth(Auth {
                action: Some(AuthAction::Logout(_)),
            }) => "auth logout",
            Command::Completions(_) => "completions",
            Command::Help(_) => "help",
        }
    }

    /// whether `--locked` asked to leave data.lock as it is.
    pub(crate) fn locked(&self) -> bool {
        match self {
            Command::Sync(sync) => sync.locked,
            Command::Path(path) => path.locked,
            _ => false,
        }
    }

    /// whether the command may write data.lock, as no dry run, check or locked run does.
    pub(crate) fn writes_lock(&self) -> bool {
        match self {
            Command::Lock(lock) => !lock.check && !lock.dry.dry_run,
            Command::Sync(sync) => !sync.locked && !sync.dry.dry_run,
            Command::Path(path) => !path.locked,
            Command::Add(add) => !add.dry.dry_run,
            Command::Remove(remove) => !remove.dry.dry_run,
            Command::Exclude(exclude) => !exclude.dry.dry_run,
            _ => false,
        }
    }

    /// whether a script may run the command a help names next, with no person to choose: not one
    /// that downloads into place, writes outside the project or publishes, nor one that deletes,
    /// overwrites or repins what a person keeps or signs in, unless a dry run.
    pub(crate) fn harmless(&self) -> bool {
        match self {
            Command::Status(_)
            | Command::Audit(_)
            | Command::Diff(_)
            | Command::List(_)
            | Command::Settings(Settings { action: None })
            | Command::Search(_)
            | Command::Completions(_)
            | Command::Help(_)
            | Command::Cache(Cache {
                action: None | Some(CacheAction::Verify),
            })
            | Command::Auth(Auth { action: None }) => true,
            // a lock may download a file to pin it; --check only compares
            Command::Lock(lock) => lock.check || lock.dry.dry_run,
            // -o may name a file anywhere, outside the project too
            Command::Export(export) => export.output.is_none(),
            Command::Add(Add { dry, .. })
            | Command::Get(Get { dry, .. })
            | Command::Push(Push { dry, .. })
            | Command::Sync(Sync { dry, .. })
            | Command::Remove(Remove { dry, .. })
            | Command::Exclude(Exclude { dry, .. })
            | Command::Drop(Drop { dry, .. })
            | Command::Cache(Cache {
                action: Some(CacheAction::Gc(Gc { dry, .. })),
            }) => dry.dry_run,
            // path syncs the dataset it names when that is not ready, and has no dry run
            Command::Path(_)
            | Command::Auth(Auth {
                action: Some(AuthAction::Login(_) | AuthAction::Logout(_)),
            })
            | Command::Settings(Settings { action: Some(_) }) => false,
        }
    }
}

/// show the cache, free what no project needs, or verify it
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Cache {
    #[command(subcommand)]
    pub(crate) action: Option<CacheAction>,
}

#[derive(Clone, Debug, Subcommand)]
pub(crate) enum CacheAction {
    /// free what no project needs once it is a day old, or at once with --now
    #[command(override_usage = "fetchloom cache gc [options]", help_template = TEMPLATE, mut_arg("dry_run", |arg| arg.help(LOCAL_DRY_RUN)), after_help = examples::GC)]
    Gc(Gc),

    /// check cached files, so a changed one is downloaded again
    #[command(override_usage = "fetchloom cache verify [options]", help_template = TEMPLATE, after_help = examples::VERIFY)]
    Verify,
}

/// options of `cache gc`.
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Gc {
    /// also free files no project needs that are less than a day old, such as a `get` from
    /// today. downloads still running keep what they have so far
    #[arg(long, help_heading = "options")]
    pub(crate) now: bool,

    #[command(flatten)]
    pub(crate) dry: DryRun,
}

/// `auth`: which accounts are signed in, or a change to one.
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Auth {
    #[command(subcommand)]
    pub(crate) action: Option<AuthAction>,
}

#[derive(Clone, Debug, Subcommand)]
pub(crate) enum AuthAction {
    /// sign in once, for fetchloom and for the source's own tools where it has them
    #[command(override_usage = "fetchloom auth login [options] <account>", help_template = TEMPLATE, after_help = examples::login(std::env::consts::OS))]
    Login(Login),

    /// remove a key fetchloom or the source's tools saved
    #[command(override_usage = "fetchloom auth logout [options] <account>", help_template = TEMPLATE, after_help = examples::LOGOUT)]
    Logout(Logout),
}

/// options of `auth login`.
#[derive(Clone, Debug, Default, clap::Args)]
pub(crate) struct Login {
    /// hf, kaggle, zenodo, figshare, osf, dryad, github, gitlab, s2, earthdata, physionet or a
    /// host name
    #[arg(value_name = "account", help_heading = "arguments")]
    pub(crate) account: String,

    /// read the key from stdin instead of asking, for scripts and CI. a login reads
    /// `username:password`
    #[arg(long, help_heading = "options")]
    pub(crate) with_token: bool,

    /// for any website: save a token it gave you, sent as a bearer token
    #[arg(long, help_heading = "options")]
    pub(crate) token: bool,

    /// for any website: save a key it reads from this header, such as x-api-key, or
    /// x-dataverse-key for a dataverse installation
    #[arg(
        long,
        value_name = "name",
        help_heading = "options",
        conflicts_with = "token"
    )]
    pub(crate) header: Option<String>,

    /// for any website: save its cookies from a cookies.txt file a browser extension
    /// exported
    #[arg(
        long,
        value_name = "file",
        help_heading = "options",
        conflicts_with_all = ["token", "header", "with_token"]
    )]
    pub(crate) cookies: Option<std::path::PathBuf>,

    /// for any website: save its cookies from your browser once you signed in there:
    /// firefox, chrome, chromium, brave, edge, vivaldi or opera, with :<profile> for
    /// another profile
    #[arg(
        long,
        value_name = "name",
        help_heading = "options",
        conflicts_with_all = ["token", "header", "cookies", "with_token"]
    )]
    pub(crate) browser: Option<String>,
}

/// options of `auth logout`.
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Logout {
    /// the account, as `auth login` takes it
    #[arg(value_name = "account", help_heading = "arguments")]
    pub(crate) account: String,
}

/// words to look up in public dataset catalogs.
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Search {
    /// dataset names or keywords, with or without quotes
    #[arg(value_name = "words", required = true, num_args = 1.., help_heading = "arguments")]
    pub(crate) words: Vec<String>,

    /// search only this site: hf, kaggle, zenodo, ena, geo, dandi, openneuro, arxiv or s2. repeat
    /// it or use commas for more. without it, every site but ena, dandi, arxiv and s2, searched
    /// only when named
    #[arg(
        long,
        value_name = "source",
        value_delimiter = ',',
        help_heading = "options"
    )]
    pub(crate) source: Vec<crate::source::search::Catalog>,

    /// keep up to this many matches from each site, 1 to 20. without it, 12 in all, each site's
    /// best among them
    #[arg(long, value_name = "n", value_parser = limit, help_heading = "options")]
    pub(crate) limit: Option<u8>,
}

/// which files of a dataset to keep, for `add` and `get`.
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Filter {
    /// keep only files matching this pattern, such as "**/*.csv". repeat it for more
    #[arg(long, value_name = "glob", help_heading = "options")]
    pub(crate) select: Vec<String>,

    /// leave out files matching this pattern. repeat it for more
    #[arg(long, value_name = "glob", help_heading = "options")]
    pub(crate) exclude: Vec<String>,
}

/// `--dry-run` help for commands that never ask a source anything.
const LOCAL_DRY_RUN: &str = "show what would change on disk without changing it";

/// `--dry-run` help for `drop`, which still asks the mirrors and sources.
const DROP_DRY_RUN: &str =
    "ask where each file is found and show what would be freed, deleting nothing";

/// `--dry-run` help for `push`, which writes the mirror and the cache.
const PUSH_DRY_RUN: &str =
    "say what would be downloaded, what would be copied and what is there already; change nothing";

/// `--dry-run`, for the commands that change files.
#[derive(Clone, Copy, Debug, clap::Args)]
pub(crate) struct DryRun {
    /// show what would change on disk without changing it. sources may still be asked what a
    /// link holds
    #[arg(short = 'n', long, help_heading = "options")]
    pub(crate) dry_run: bool,
}

/// add a dataset to the project and download it into the data folder
#[derive(Clone, Debug, clap::Args)]
#[command(group(clap::ArgGroup::new("what").required(true).args(["links", "input_file"])))]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a yes or no on the command line"
)]
pub(crate) struct Add {
    /// search words, a link, a DOI, an id such as zenodo:3608990, or a path to files on this
    /// machine, such as ./flowers, which are copied into the cache. a folder inside the project,
    /// such as data/processed, stays where it is, as an output: a folder of your own files that
    /// fetchloom records in place. several links add a dataset each
    #[arg(value_name = "link", help_heading = "arguments")]
    pub(crate) links: Vec<String>,

    /// the dataset's name in data.toml, and its folder's name in the data folder; an output
    /// keeps its own folder
    #[arg(long = "as", value_name = "name", help_heading = "options")]
    pub(crate) name: Option<String>,

    /// add the files the list in <file> names as one dataset: a file's link a line, then its
    /// MD5 or SHA-256 if known. the list stays in the project, where data.toml names it
    #[arg(short, long, value_name = "file", help_heading = "options")]
    pub(crate) input_file: Option<PathBuf>,

    #[command(flatten)]
    pub(crate) filter: Filter,

    /// keep zip, 7z and tar archives packed, as extract = false in data.toml does
    #[arg(long, help_heading = "options")]
    pub(crate) no_extract: bool,

    /// place each single .gz, .bz2, .xz or .zst file decompressed, under its name without the
    /// ending, as decompress = true in data.toml does. a compressed tar, as .tar.gz, stays
    /// extract's
    #[arg(long, help_heading = "options")]
    pub(crate) decompress: bool,

    /// keep the web page a link answers with as the data, as `web_page = true` in data.toml
    /// does. without it, a page where a file was expected is refused
    #[arg(long, help_heading = "options")]
    pub(crate) web_page: bool,

    /// download nothing: record each file in data.lock by the size and SHA-256 or MD5 its
    /// source states, for a later `fetchloom sync` to download and check. refused when the
    /// source states neither for some file, and for files on this machine
    #[arg(long, conflicts_with = "input_file", help_heading = "options")]
    pub(crate) no_sync: bool,

    #[command(flatten)]
    pub(crate) dry: DryRun,
}

/// remove a dataset and the files fetchloom placed for it
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Remove {
    /// the datasets' names in data.toml
    #[arg(value_name = "name", help_heading = "arguments")]
    pub(crate) names: Vec<String>,

    #[command(flatten)]
    pub(crate) dry: DryRun,
}

/// leave files out of their dataset for good, such as bad samples
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Exclude {
    /// files or folders in the data folder, from the current folder. a file may be deleted
    /// already
    #[arg(value_name = "path", required = true, help_heading = "arguments")]
    pub(crate) paths: Vec<PathBuf>,

    #[command(flatten)]
    pub(crate) dry: DryRun,
}

/// free a dataset's space here, keeping it in data.lock
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Drop {
    /// the datasets to free, by their names in data.toml. each is freed only once every one of
    /// its files can be had again, from a folder mirror or its source; --yes also takes a web or
    /// S3 mirror, or a source that states no checksum
    #[arg(value_name = "name", required = true, help_heading = "arguments")]
    pub(crate) names: Vec<String>,

    #[command(flatten)]
    pub(crate) dry: DryRun,
}

/// put the files data.lock lists into the data folder
#[derive(Clone, Debug, clap::Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a yes or no on the command line"
)]
pub(crate) struct Sync {
    /// the datasets to sync, by their names in data.toml; all of them when none is named. the
    /// others keep their entries in data.lock and their files as they are
    #[arg(value_name = "name", help_heading = "arguments")]
    pub(crate) names: Vec<String>,

    /// replace edited files, and files fetchloom did not place, at the paths data.lock lists,
    /// naming each. in an output, a folder of your own files inside the project that add recorded
    /// where it is, such as data/processed, it also deletes each file there that data.lock does
    /// not list for it, but never one git tracks. it finds changes by size and time; add --verify
    /// for changes that kept both
    #[arg(long, help_heading = "options")]
    pub(crate) force: bool,

    /// fail instead of updating data.lock when it is out of date with data.toml, for CI. add
    /// --strict to fail as well while the data is not ready, as when sync keeps an edited file
    #[arg(long, help_heading = "options")]
    pub(crate) locked: bool,

    #[command(flatten)]
    pub(crate) dry: DryRun,

    /// check the SHA-256 of every placed file and of each cached file it places, and put back
    /// or download again those that changed though their size and time did not
    #[arg(long, help_heading = "options")]
    pub(crate) verify: bool,

    /// fail when the data asked for is not ready to use afterwards, as when sync kept an
    /// edited file, naming each, for scripts. the sync and the edit stay as without it
    #[arg(long, help_heading = "options")]
    pub(crate) strict: bool,
}

/// list files that are missing, changed locally or extra
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Status {
    /// check the SHA-256 of every placed file, so a change that kept its size and time shows
    /// too
    #[arg(long, help_heading = "options")]
    pub(crate) verify: bool,

    /// fail when the data is not ready to use, naming each file or dataset in the way, as
    /// sync --strict does, for scripts. it still changes nothing
    #[arg(long, help_heading = "options")]
    pub(crate) check: bool,
}

/// ask the sources if data.lock's files are still served or changed
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Audit {
    /// the datasets to audit, by their names in data.toml; all of them when none is named
    #[arg(value_name = "name", help_heading = "arguments")]
    pub(crate) names: Vec<String>,

    /// fail when a source no longer serves a file data.lock lists, lists a newer version, or
    /// changed a dataset's title, license or access, naming each, so CI can run it on a fresh
    /// clone
    #[arg(long, help_heading = "options")]
    pub(crate) check: bool,
}

/// bring data.lock in line with data.toml
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Lock {
    /// check sources again for newer data, keeping any version data.toml names. without it, a
    /// dataset keeps the version data.lock records, even once data.toml names none
    #[arg(long, value_name = "name", num_args = 0.., help_heading = "options")]
    pub(crate) upgrade: Option<Vec<String>>,

    /// change nothing, and fail when data.lock is out of date, for CI
    #[arg(long, conflicts_with_all = ["upgrade", "dry_run"], help_heading = "options")]
    pub(crate) check: bool,

    /// after a git merge or rebase, keep our side, as git names it, of a dataset the two sides
    /// changed each their own way. repeat it for more
    #[arg(long, value_name = "name", conflicts_with_all = ["check", "upgrade"], help_heading = "options")]
    pub(crate) ours: Vec<String>,

    /// the same, keeping their side. repeat it for more
    #[arg(long, value_name = "name", conflicts_with_all = ["check", "upgrade"], help_heading = "options")]
    pub(crate) theirs: Vec<String>,

    #[command(flatten)]
    pub(crate) dry: DryRun,
}

/// show each setting, its value and where it came from, or change one in the settings file
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Settings {
    #[command(subcommand)]
    pub(crate) action: Option<SettingsAction>,
}

#[derive(Clone, Debug, Subcommand)]
pub(crate) enum SettingsAction {
    /// save a setting in your settings file, for every run of yours on this machine
    #[command(override_usage = "fetchloom settings set [options] <key> <value>...", help_template = TEMPLATE, after_help = examples::set(std::env::consts::OS))]
    Set(SetSetting),

    /// take a setting out of the settings file, so its default holds again
    #[command(override_usage = "fetchloom settings unset [options] <key>", help_template = TEMPLATE, after_help = examples::UNSET)]
    Unset(UnsetSetting),
}

/// options of `settings set`.
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct SetSetting {
    /// the setting, as `fetchloom settings` names it, such as `jobs` or `push_to`
    #[arg(value_name = "key", value_parser = SettingKey, hide_possible_values = true, help_heading = "arguments")]
    pub(crate) key: String,

    /// its value. a list, such as mirrors, takes several, separated by spaces or commas, and
    /// they replace the whole list. a relative folder is taken from the current folder
    #[arg(value_name = "value", required = true, num_args = 1.., allow_negative_numbers = true, help_heading = "arguments")]
    pub(crate) values: Vec<String>,
}

/// options of `settings unset`.
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct UnsetSetting {
    /// the setting, as `fetchloom settings` names it, such as `jobs` or `push_to`
    #[arg(value_name = "key", value_parser = SettingKey, hide_possible_values = true, help_heading = "arguments")]
    pub(crate) key: String,
}

/// a setting's key, read as any text, since `settings set` and `unset` answer a wrong one
/// themselves; its possible values are the keys the completion scripts offer.
#[derive(Clone)]
struct SettingKey;

impl clap::builder::TypedValueParser for SettingKey {
    type Value = String;

    fn parse_ref(
        &self,
        command: &clap::Command,
        arg: Option<&clap::Arg>,
        value: &std::ffi::OsStr,
    ) -> Result<String, clap::Error> {
        clap::builder::StringValueParser::new().parse_ref(command, arg, value)
    }

    fn possible_values(
        &self,
    ) -> Option<Box<dyn Iterator<Item = clap::builder::PossibleValue> + '_>> {
        Some(Box::new(
            crate::settings::keys().map(clap::builder::PossibleValue::new),
        ))
    }
}

/// show what data.lock and its file lists changed between commits
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Diff {
    /// the commit to compare from, as git names it, such as HEAD~1, main or a tag; HEAD when
    /// none is named
    #[arg(value_name = "from", help_heading = "arguments")]
    pub(crate) from: Option<String>,

    /// the commit to compare with; the project folder as it is now, uncommitted changes and
    /// all, when none is named
    #[arg(value_name = "to", help_heading = "arguments")]
    pub(crate) to: Option<String>,
}

/// list the project's datasets, or the files of one
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct List {
    /// a dataset's name, to list the files data.lock has for it
    #[arg(value_name = "name", help_heading = "arguments")]
    pub(crate) name: Option<String>,
}

/// write the SHA-256 or link of each file, or citations of datasets
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Export {
    /// the datasets to export, by their names in data.toml; all of them when none is named
    #[arg(value_name = "name", help_heading = "arguments")]
    pub(crate) names: Vec<String>,

    /// what to write, sha256 when not given. sha256: the SHA-256 of each file in the data
    /// folder, as sha256sum -c reads them. links: the link of each file downloaded, with its
    /// SHA-256. aria2: an input file for aria2c -i. bibtex, csl or ris: a citation of each
    /// dataset, from the record of its DOI at doi.org where it has one, else from data.lock.
    /// statement: a data availability paragraph with the SHA-256 of each file
    #[arg(long, value_enum, value_name = "format", default_value_t = Format::Sha256, hide_default_value = true, hide_possible_values = true, help_heading = "options")]
    pub(crate) format: Format,

    /// write to <file> instead of stdout. a file already there is kept
    #[arg(short, long, value_name = "file", help_heading = "options")]
    pub(crate) output: Option<PathBuf>,

    /// replace the file -o names when it exists
    #[arg(long, requires = "output", help_heading = "options")]
    pub(crate) force: bool,
}

/// copy the files data.lock lists into a folder or S3 bucket mirror
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Push {
    /// the datasets to push, by their names in data.toml; all of them when none is named, but
    /// for any not downloaded yet, which a warning names
    #[arg(value_name = "name", help_heading = "arguments")]
    pub(crate) names: Vec<String>,

    /// the mirror to copy the files into: a folder, or an S3 bucket as `s3://bucket/prefix`,
    /// sent where `AWS_ENDPOINT_URL` points when it is set, or as
    /// `s3:https://host:port/bucket/prefix` at another service; the `push_to` setting names it
    /// otherwise. a new or empty folder, or a prefix with no
    /// fetchloom-mirror file, becomes a mirror
    #[arg(long, value_name = "mirror", help_heading = "options")]
    pub(crate) to: Option<PathBuf>,

    /// read back each copy already on a folder mirror and replace one whose bytes are not the
    /// ones data.lock lists. without it a copy of the right size counts as there
    #[arg(long, help_heading = "options")]
    pub(crate) verify: bool,

    #[command(flatten)]
    pub(crate) dry: DryRun,
}

/// what `export` writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(crate) enum Format {
    /// `<sha256>  <path>` for each file in the data folder, archive members included.
    Sha256,
    /// `<link> <sha256>` for each file downloaded.
    Links,
    /// each file downloaded, as an aria2c input file with `out=` and `checksum=`.
    Aria2,
    /// a BibTeX entry for each dataset.
    Bibtex,
    /// a CSL-JSON item for each dataset, as citation processors read them.
    Csl,
    /// an RIS record for each dataset.
    Ris,
    /// a data availability paragraph for a paper: each dataset with its DOI or link, and the
    /// SHA-256 of each of its files.
    Statement,
}

impl Format {
    /// whether it cites each dataset, from its DOI's record where it has one.
    pub(crate) fn cites(self) -> bool {
        matches!(self, Format::Bibtex | Format::Csl | Format::Ris)
    }
}

/// print where a dataset or a file in it is
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Path {
    /// a dataset's name, or a file inside it as name/path or by its path, as data/name/path
    #[arg(value_name = "name", help_heading = "arguments")]
    pub(crate) target: String,

    /// fail instead of updating data.lock when it is out of date with data.toml, for CI
    #[arg(long, help_heading = "options")]
    pub(crate) locked: bool,
}

/// download a dataset once, without a project
#[derive(Clone, Debug, clap::Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a yes or no on the command line"
)]
pub(crate) struct Get {
    /// what to download: a link, a DOI, an id such as zenodo:3608990, or search words. several
    /// links download together, but search words go alone, in quotes
    #[arg(
        value_name = "link",
        required_unless_present = "input_file",
        help_heading = "arguments"
    )]
    pub(crate) links: Vec<String>,

    /// write the downloaded file to <file> as it came, or decompressed with --decompress, never
    /// unpacked. needs one link to one file
    #[arg(
        short,
        long,
        value_name = "file",
        conflicts_with = "dir",
        help_heading = "options"
    )]
    pub(crate) output: Option<PathBuf>,

    /// replace a file already at <file> that holds other bytes. it stays whole until the new
    /// file takes its name
    #[arg(
        long,
        requires = "output",
        conflicts_with = "dir",
        help_heading = "options"
    )]
    pub(crate) force: bool,

    /// put the download in <folder> instead of a new folder named after it. with several
    /// links, each gets its own folder inside <folder>
    #[arg(short, long, value_name = "folder", help_heading = "options")]
    pub(crate) dir: Option<PathBuf>,

    /// read links from <file>, one per line, or from stdin for -. an MD5 or SHA-256 after a
    /// link checks its one file. blank lines and lines starting with # are skipped
    #[arg(short, long, value_name = "file", help_heading = "options")]
    pub(crate) input_file: Option<PathBuf>,

    /// check that the downloaded file, still compressed with --decompress, has this SHA-256
    /// before it takes its name or goes in the folder. needs one link to one file
    #[arg(long, value_name = "hex", value_parser = super::links::sha256, help_heading = "options")]
    pub(crate) sha256: Option<Sha256>,

    #[command(flatten)]
    pub(crate) filter: Filter,

    /// keep zip, 7z and tar archives packed instead of unpacking them
    #[arg(long, help_heading = "options")]
    pub(crate) no_extract: bool,

    /// decompress each single .gz, .bz2, .xz or .zst file to its name without the ending, or to
    /// -o's file. never a compressed tar, as .tar.gz, which stays an archive
    #[arg(long, help_heading = "options")]
    pub(crate) decompress: bool,

    /// keep the web page a link answers with as the file. without it, a page where a file
    /// was expected is refused
    #[arg(long, help_heading = "options")]
    pub(crate) web_page: bool,

    #[command(flatten)]
    pub(crate) dry: DryRun,
}

/// reads `search --limit`: how many matches to keep from each site.
fn limit(text: &str) -> Result<u8, String> {
    text.parse()
        .ok()
        .filter(|limit| (1..=20).contains(limit))
        .ok_or_else(|| "use a whole number from 1 to 20".to_owned())
}

/// the shell a completion script is for.
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Completions {
    /// the shell that loads the script
    #[arg(value_name = "shell", value_enum, help_heading = "arguments")]
    pub(crate) shell: clap_complete::Shell,

    /// for the scripts: the dataset names that complete this word, after the words after --
    #[arg(long, hide = true, value_name = "word")]
    pub(crate) names: Option<String>,

    /// a command line as the shell holds it, from the word after the program's name to the one
    /// before the word being completed
    #[arg(last = true, hide = true, value_name = "word")]
    pub(crate) words: Vec<String>,
}

/// explain the ideas behind fetchloom, or one command
#[derive(Clone, Debug, clap::Args)]
pub(crate) struct Help {
    /// agents, concepts, environment, exit-codes, or a command such as add or cache gc
    #[arg(value_name = "topic", value_parser = HelpTopic, hide_possible_values = true, help_heading = "arguments")]
    pub(crate) topic: Vec<String>,
}

/// a help topic, read as any text, since `help` answers an unknown one itself; its possible
/// values are the topics and command names the completion scripts offer.
#[derive(Clone)]
struct HelpTopic;

impl clap::builder::TypedValueParser for HelpTopic {
    type Value = String;

    fn parse_ref(
        &self,
        command: &clap::Command,
        arg: Option<&clap::Arg>,
        value: &std::ffi::OsStr,
    ) -> Result<String, clap::Error> {
        clap::builder::StringValueParser::new().parse_ref(command, arg, value)
    }

    fn possible_values(
        &self,
    ) -> Option<Box<dyn Iterator<Item = clap::builder::PossibleValue> + '_>> {
        Some(Box::new(
            topics()
                .iter()
                .map(|name| clap::builder::PossibleValue::new(*name)),
        ))
    }
}

/// the help topics and the names of the commands and subcommands, made once, as clap keeps a
/// possible value's name for as long as the program runs.
pub(super) fn topics() -> &'static [&'static str] {
    static NAMES: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        let root = Args::command();
        let mut names: Vec<String> = super::help::TOPICS
            .iter()
            .map(|(name, _)| (*name).to_owned())
            .collect();
        for command in root
            .get_subcommands()
            .filter(|command| !command.is_hide_set())
        {
            names.push(command.get_name().to_owned());
            for inner in command
                .get_subcommands()
                .filter(|inner| !inner.is_hide_set())
            {
                names.push(inner.get_name().to_owned());
            }
        }
        names.sort();
        names.dedup();
        names
            .into_iter()
            .map(|name| &*Box::leak(name.into_boxed_str()))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use super::Args;

    #[test]
    fn cache_verify_and_auth_each_have_one_name() {
        for line in [
            &["fetchloom", "cache", "check"][..],
            &["fetchloom", "auth", "status"][..],
        ] {
            assert_eq!(
                Args::try_parse_from(line).unwrap_err().kind(),
                clap::error::ErrorKind::InvalidSubcommand
            );
        }
        assert_eq!(
            Args::try_parse_from(["fetchloom", "auth"])
                .unwrap()
                .command
                .unwrap()
                .name(),
            "auth"
        );
        assert_eq!(
            Args::try_parse_from(["fetchloom", "cache", "verify"])
                .unwrap()
                .command
                .unwrap()
                .name(),
            "cache verify"
        );
    }

    /// a switch given twice, as `--json` a wrapper adds to a line that has it, means what it means
    /// once, before or after the command; an option with a value given twice still stops.
    #[test]
    fn a_switch_given_twice_reads_as_once() {
        for line in [
            &["fetchloom", "--json", "--json", "status"][..],
            &["fetchloom", "--json", "status", "--json"],
            &[
                "fetchloom",
                "sync",
                "--dry-run",
                "-n",
                "--offline",
                "--offline",
            ],
        ] {
            assert!(
                super::command().try_get_matches_from(line).is_ok(),
                "{line:?}"
            );
        }
        let twice = super::command()
            .try_get_matches_from(["fetchloom", "push", "--to", "/mnt/a", "--to", "/mnt/b"])
            .unwrap_err();
        assert_eq!(twice.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn bundled_help_does_not_read_an_option_value_as_flags() {
        let root = Args::command();
        let get = root.find_subcommand("get").unwrap();
        for (word, expected) in [
            ("-qh", (true, false)),
            ("-qC", (false, true)),
            ("-qCcache", (false, false)),
            ("-qCh", (false, false)),
            ("-dh", (false, false)),
            ("--dir=--help", (false, false)),
        ] {
            assert_eq!(super::help_option(&root, get, word), expected, "{word}");
        }
    }

    /// -o writes one file and --dir fills a folder, and --force replaces only the file -o names.
    #[test]
    fn output_and_dir_exclude_each_other_and_force_needs_output() {
        for (line, kind) in [
            (
                &["fetchloom", "get", "zenodo:1", "-o", "a.csv", "--dir", "a"][..],
                clap::error::ErrorKind::ArgumentConflict,
            ),
            (
                &["fetchloom", "get", "zenodo:1", "--force"],
                clap::error::ErrorKind::MissingRequiredArgument,
            ),
            (
                &["fetchloom", "get", "zenodo:1", "--dir", "a", "--force"],
                clap::error::ErrorKind::ArgumentConflict,
            ),
        ] {
            assert_eq!(
                Args::try_parse_from(line).unwrap_err().kind(),
                kind,
                "{line:?}"
            );
        }
        assert!(
            Args::try_parse_from(["fetchloom", "get", "zenodo:1", "-o", "a.csv", "--force"])
                .is_ok()
        );
    }

    /// the words a shell makes of `line`, where double quotes keep a pattern such as "*.csv"
    /// whole.
    fn words(line: &str) -> Vec<String> {
        let mut words = Vec::new();
        let mut word: Option<String> = None;
        let mut quoted = false;
        for c in line.chars() {
            match c {
                '"' => {
                    quoted = !quoted;
                    word.get_or_insert_default();
                }
                c if c.is_whitespace() && !quoted => words.extend(word.take()),
                c => word.get_or_insert_default().push(c),
            }
        }
        words.extend(word);
        words
    }

    /// `fetchloom --help`.
    fn top_help() -> String {
        match Args::command().try_get_matches_from(["fetchloom", "--help"]) {
            Ok(_) => String::new(),
            Err(err) => err.render().to_string(),
        }
    }

    /// capitals belong to acronyms such as JSON, setting names such as `FETCHLOOM_CACHE`, option
    /// letters such as `-C` and what an example runs, as `iris/Iris.csv` or `Out-String`.
    #[test]
    fn help_screens_are_lowercase_but_for_acronyms_and_option_letters() {
        let mut screens = every_help();
        screens.push(("fetchloom".to_owned(), top_help()));
        // the settings folder is a path the system names, as `%APPDATA%` or `Application Support`
        let folder = super::examples::settings_folder(std::env::consts::OS);
        for (name, help) in &screens {
            let prose: Vec<&str> = help
                .lines()
                .filter(|line| {
                    !(line.starts_with(' ') && line.trim_start().starts_with("fetchloom "))
                })
                .flat_map(str::split_whitespace)
                .collect();
            // joined first, since a line may break inside the folder's name
            let prose = prose.join(" ").replace(folder, "");
            for word in prose.split_whitespace() {
                let mixed =
                    word.chars().any(char::is_uppercase) && word.chars().any(char::is_lowercase);
                assert!(!mixed, "{name} says {word}\n{help}");
            }
        }
    }

    /// the help of every command and subcommand, as `fetchloom <command> --help` prints it.
    fn every_help() -> Vec<(String, String)> {
        let root = Args::command();
        let mut names: Vec<Vec<String>> = Vec::new();
        for command in root
            .get_subcommands()
            .filter(|command| !command.is_hide_set())
        {
            names.push(vec![command.get_name().to_owned()]);
            for inner in command
                .get_subcommands()
                .filter(|inner| !inner.is_hide_set())
            {
                names.push(vec![
                    command.get_name().to_owned(),
                    inner.get_name().to_owned(),
                ]);
            }
        }
        names
            .into_iter()
            .map(|name| {
                let line = std::iter::once("fetchloom".to_owned())
                    .chain(name.iter().cloned())
                    .chain(std::iter::once("--help".to_owned()));
                let help = match Args::command().try_get_matches_from(line) {
                    Ok(_) => String::new(),
                    Err(err) => err.render().to_string(),
                };
                (name.join(" "), help)
            })
            .collect()
    }

    /// every width from 40 to 100 columns, the range help uses, is checked. wrapping adds only a
    /// shell's continuation mark in an example, and `#` before each line of its comment.
    #[test]
    fn help_wraps_between_words_and_never_inside_one() {
        let mut screens = every_help();
        screens.push(("fetchloom".to_owned(), top_help()));
        let words = |text: &str| -> Vec<String> {
            text.split_whitespace()
                .filter(|word| !matches!(*word, "\\" | "`" | "#"))
                .map(str::to_owned)
                .collect()
        };
        for (name, help) in screens {
            assert!(words(&help).len() > 20, "{name}\n{help}");
            for width in 40..=100 {
                let wrapped = crate::output::wrap_help(&help, width, true);
                assert_eq!(
                    words(&wrapped),
                    words(&help),
                    "{name} at {width} columns\n{wrapped}"
                );
            }
        }
    }

    /// a command or option in backticks, as `fetchloom sync` or `--mirror <folder>`, is never
    /// split across lines at any width, in any command's help or any topic. the spans are read
    /// from the text as written, from lines whose backticks pair up.
    #[test]
    fn help_never_splits_a_backtick_span() {
        let mut screens = every_help();
        screens.push(("fetchloom".to_owned(), top_help()));
        screens.extend(
            super::super::help::TOPICS
                .iter()
                .map(|(name, text)| ((*name).to_owned(), (*text).to_owned())),
        );
        let mut checked = 0;
        for (name, help) in screens {
            let spans: Vec<String> = help
                .lines()
                .filter(|line| line.matches('`').count() % 2 == 0)
                .flat_map(|line| {
                    line.split('`')
                        .skip(1)
                        .step_by(2)
                        .filter(|span| span.contains(' '))
                        .map(|span| format!("`{span}`"))
                        .collect::<Vec<_>>()
                })
                .collect();
            checked += spans.len();
            for width in 30..=120 {
                for terminal in [false, true] {
                    let wrapped = crate::output::wrap_help(&help, width, terminal);
                    for span in &spans {
                        assert!(
                            wrapped.contains(span.as_str()),
                            "{name} at {width} columns splits {span}\n{wrapped}"
                        );
                    }
                }
            }
        }
        assert!(checked > 20, "{checked} spans with a space");
    }

    /// help into a pipe keeps each example whole, so every long and short help fits 80 columns as
    /// written.
    #[test]
    fn every_help_fits_80_columns_in_a_pipe() {
        let mut screens = every_help();
        screens.push((String::new(), top_help()));
        for (name, help) in screens {
            let topic: Vec<String> = name.split_whitespace().map(str::to_owned).collect();
            let short = super::super::help::short(&topic).unwrap();
            for text in [super::super::help::examples_first(&help), short] {
                for line in crate::output::wrap_help(&text, 80, false).lines() {
                    assert!(console::measure_text_width(line) <= 80, "{name}: {line}");
                }
            }
        }
    }

    /// a bare `fetchloom` shows the welcome whole at 80 columns, so no word of it wraps alone.
    #[test]
    fn the_welcome_fits_80_columns() {
        assert_eq!(
            crate::output::wrap_help(super::WELCOME, 80, true),
            super::WELCOME
        );
    }

    /// `/?`, `/h` and `/help` ask for help as windows programs take them, until a `--` says the
    /// rest is a name.
    #[test]
    fn windows_help_words_read_as_help() {
        let read = |words: &[&str]| -> Vec<String> {
            super::windows_help(words.iter().map(Into::into).collect())
                .into_iter()
                .map(|word| word.to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(read(&["fetchloom", "/?"]), ["fetchloom", "--help"]);
        assert_eq!(
            read(&["fetchloom", "add", "/H"]),
            ["fetchloom", "add", "--help"]
        );
        assert_eq!(read(&["fetchloom", "/help"]), ["fetchloom", "--help"]);
        assert_eq!(
            read(&["fetchloom", "add", "--", "/?", "/help"]),
            ["fetchloom", "add", "--", "/?", "/help"]
        );
        assert_eq!(
            read(&["fetchloom", "add", "/home/ada", "/hh"]),
            ["fetchloom", "add", "/home/ada", "/hh"]
        );
    }

    /// `-h` ends with a line saying what `--help` adds, which at 80 columns never leaves one word
    /// alone on its last line.
    #[test]
    fn the_short_help_pointer_strands_no_word() {
        let mut names: Vec<String> = every_help().into_iter().map(|(name, _)| name).collect();
        names.push(String::new());
        for name in names {
            let topic: Vec<String> = name.split_whitespace().map(str::to_owned).collect();
            let short = super::super::help::short(&topic).unwrap();
            let wrapped = crate::output::wrap_help(&short, 80, false);
            let last = wrapped.lines().last().unwrap();
            assert!(last.contains(' '), "{name}: {last}");
        }
    }

    /// at 80 columns the comments of each examples block start at one column, in a pipe and at a
    /// terminal, so they read as a column beside their commands.
    #[test]
    fn every_help_lines_up_its_example_comments() {
        let mut screens = every_help();
        screens.push((String::new(), top_help()));
        for (name, help) in screens {
            let topic: Vec<String> = name.split_whitespace().map(str::to_owned).collect();
            let short = super::super::help::short(&topic).unwrap();
            for text in [super::super::help::examples_first(&help), short] {
                for terminal in [false, true] {
                    let wrapped = crate::output::wrap_help(&text, 80, terminal);
                    for block in wrapped.split("examples:\n").skip(1) {
                        let comments: Vec<usize> = block
                            .lines()
                            .take_while(|line| line.starts_with("  "))
                            .filter_map(|line| line.find("    # "))
                            .collect();
                        assert!(
                            comments.windows(2).all(|pair| pair[0] == pair[1]),
                            "{name}\n{wrapped}"
                        );
                    }
                }
            }
        }
    }

    /// verify keeps a changed file to download again; only `cache gc` deletes cached files.
    #[test]
    fn cache_verify_help_does_not_promise_deleting() {
        let screens = every_help();
        let verify = &screens
            .iter()
            .find(|(name, _)| name == "cache verify")
            .unwrap()
            .1;
        assert!(!verify.contains("deletes cached files"), "{verify}");
    }

    /// where `auth login` saves a key that has no tool's file to go in is named, folder and all,
    /// and a .netrc login is promised to curl and wget only without a port, which they skip.
    #[test]
    fn auth_help_names_where_a_key_goes_without_a_credential_store() {
        let screens = every_help();
        let flat = |name: &str| {
            let help = &screens.iter().find(|(shown, _)| shown == name).unwrap().1;
            help.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let folder = if cfg!(windows) {
            "%APPDATA%\\fetchloom"
        } else if cfg!(target_os = "macos") {
            "~/Library/Application Support/fetchloom"
        } else {
            "~/.config/fetchloom"
        };
        for name in ["auth", "auth login"] {
            let help = flat(name);
            assert!(
                help.contains(&format!("other keys in the system's credential store, or where there is none, in credentials.json in fetchloom's settings folder, {folder}, readable only by you")),
                "{name}: {help}"
            );
            assert!(!help.contains("works in all of them"), "{name}: {help}");
        }
        assert!(
            flat("settings set").contains(&format!(
                "else settings.toml in fetchloom's settings folder, {folder}, making the file"
            )),
            "{}",
            flat("settings set")
        );
        assert!(
            flat("auth login").contains(
                "logins in .netrc, which curl and wget read too unless the login names a port"
            ),
            "{}",
            flat("auth login")
        );
    }

    /// each system's help names its own settings folder, the one `machine::settings_folder` gives.
    #[test]
    fn settings_footers_name_the_folder_of_each_system() {
        for (os, folder) in [
            ("windows", "%APPDATA%\\fetchloom"),
            ("macos", "~/Library/Application Support/fetchloom"),
            ("linux", "~/.config/fetchloom"),
        ] {
            for footer in [
                super::examples::auth(os),
                super::examples::login(os),
                super::examples::set(os),
            ] {
                assert!(
                    footer.contains(&format!("fetchloom's settings folder, {folder}, ")),
                    "{os}: {footer}"
                );
            }
        }
    }

    #[test]
    fn every_command_shows_examples_to_copy_and_what_it_changes_on_disk() {
        for (name, help) in every_help() {
            let examples: Vec<&str> = help
                .split_once("\nexamples:\n")
                .map(|(_, rest)| {
                    rest.lines()
                        .take_while(|line| line.starts_with("  "))
                        .collect()
                })
                .unwrap_or_default();
            assert!(
                (2..=4).contains(&examples.len()),
                "{name} shows {} examples\n{help}",
                examples.len()
            );
            for example in examples {
                assert!(
                    example.starts_with(&format!("  fetchloom {name}")),
                    "{name}: {example}"
                );
                // a redirect, a pipe or a comment belongs to the shell, not to fetchloom
                let command = example
                    .split(['<', '>', '|', '#'])
                    .next()
                    .unwrap_or(example);
                let words = words(command);
                if let Err(err) = Args::try_parse_from(&words) {
                    panic!("{name}: `{example}` does not parse: {err}");
                }
            }
            let disk = help
                .lines()
                .filter(|line| line.starts_with("on disk: "))
                .count();
            assert_eq!(disk, 1, "{name}\n{help}");
        }
    }
}
