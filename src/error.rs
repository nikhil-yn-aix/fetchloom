//! failures, in a form both people and scripts can read.

use std::{fmt, io};

use crate::account::Account;

pub(crate) const ISSUES: &str = "https://github.com/nikhil-yn-aix/fetchloom/issues";

/// the help for a service's answer fetchloom cannot read, which only a newer fetchloom fixes,
/// not the person or the dataset's owner.
pub(crate) fn report_answer() -> String {
    format!("this usually means the service changed. please report it at {ISSUES}")
}

/// a stable name for each kind of failure, and the exit code it ends with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Usage,
    /// a question went unanswered or was answered no, so nothing happened.
    Unconfirmed,
    ReferenceInvalid,
    ReferenceUnresolved,
    ReferenceAmbiguous,
    /// a source answered in a way fetchloom cannot use, such as a listing it cannot read.
    SourceInvalid,
    NetworkUnreachable,
    NetworkStatus,
    NetworkRateLimited,
    NetworkRefused,
    OfflineMissing,
    IntegrityMismatch,
    AuthRequired,
    LocalIo,
    LocalNotEmpty,
    /// no data.toml in the folder a command ran in or any folder above it.
    ProjectNotFound,
    /// data.toml, data.lock or the project's folders are not in a state fetchloom can work with.
    ProjectInvalid,
    /// data.toml or data.lock changed while a command that writes them ran, so it wrote neither.
    ProjectChanged,
    /// a check found data.lock out of date with data.toml, which `fetchloom lock` brings in line.
    Outdated,
    /// `audit --check` found a source that lists a newer version or changed a dataset's title,
    /// license or access, which only `lock --upgrade` pins and a person should review first.
    SourceChanged,
    /// a strict check found data the run asked for not ready: a file with other bytes than
    /// data.lock pins, one not in place yet, or a dataset not pinned as data.toml asks; or `audit
    /// --check` found a file data.lock pins that no mirror or source serves, or a dataset its
    /// source no longer lists.
    NotReady,
    Interrupted,
}

impl Kind {
    /// the name scripts match on. `-v` and `--json` show it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Usage => "usage",
            Kind::Unconfirmed => "unconfirmed",
            Kind::ReferenceInvalid => "reference.invalid",
            Kind::ReferenceUnresolved => "reference.unresolved",
            Kind::ReferenceAmbiguous => "reference.ambiguous",
            Kind::SourceInvalid => "source.invalid",
            Kind::NetworkUnreachable => "network.unreachable",
            Kind::NetworkStatus => "network.status",
            Kind::NetworkRateLimited => "network.rate_limited",
            Kind::NetworkRefused => "network.refused",
            Kind::OfflineMissing => "offline.missing",
            Kind::IntegrityMismatch => "integrity.mismatch",
            Kind::AuthRequired => "auth.required",
            Kind::LocalIo => "local.io",
            Kind::LocalNotEmpty => "local.not_empty",
            Kind::ProjectNotFound => "project.not_found",
            Kind::ProjectInvalid => "project.invalid",
            Kind::ProjectChanged => "project.changed",
            Kind::Outdated => "lock.outdated",
            Kind::SourceChanged => "source.changed",
            Kind::NotReady => "data.not_ready",
            Kind::Interrupted => "interrupted",
        }
    }

    pub(crate) fn exit_code(self) -> u8 {
        match self {
            Kind::Unconfirmed | Kind::Outdated | Kind::SourceChanged | Kind::NotReady => 1,
            Kind::Usage => 2,
            // a refusal is fetchloom's own rule, which no later try changes
            Kind::ReferenceInvalid
            | Kind::ReferenceUnresolved
            | Kind::ReferenceAmbiguous
            | Kind::SourceInvalid
            | Kind::NetworkRefused => 10,
            Kind::NetworkUnreachable
            | Kind::NetworkStatus
            | Kind::NetworkRateLimited
            | Kind::OfflineMissing => 20,
            Kind::IntegrityMismatch => 30,
            Kind::AuthRequired => 40,
            Kind::LocalIo
            | Kind::LocalNotEmpty
            | Kind::ProjectNotFound
            | Kind::ProjectInvalid
            | Kind::ProjectChanged => 50,
            // a pipeline's output is not what was pinned, which no disk or network fault causes
            Kind::Interrupted => 130,
        }
    }
}

/// one failed download, kept whole for scripts when the human summary is shortened.
#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct FileFailure {
    pub(crate) file: String,
    pub(crate) kind: &'static str,
    pub(crate) message: String,
    pub(crate) details: Vec<String>,
    pub(crate) help: Option<String>,
}

/// what a refused request needs: the account to sign in to, and a page whose terms the person
/// must accept first, when a key alone is not enough.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Need {
    pub(crate) account: Account,
    pub(crate) terms: Option<String>,
    /// the page that shows the name asked, from a source that answers alike for a name that
    /// does not exist, so the name may be wrong rather than the account missing.
    pub(crate) maybe_missing: Option<String>,
    /// a website whose refusal named no way in, so the person picks one: a browser's cookies,
    /// a cookies.txt file, a token, a header or a username and password.
    pub(crate) site: bool,
    /// the header of the key of one installation that would let the request through, as its
    /// source names it: `x-dataverse-key` for a dataverse installation at the account's host.
    pub(crate) header: Option<&'static str>,
    /// the DOI that led to that host, when the reference was one.
    pub(crate) via: Option<String>,
}

/// a failure: what happened in one sentence, supporting lines, and what to do next.
#[derive(Clone, Debug)]
pub(crate) struct Error {
    pub(crate) kind: Kind,
    pub(crate) message: String,
    pub(crate) details: Vec<String>,
    pub(crate) help: Option<Box<str>>,
    /// a command's partial result. boxed, since most errors carry none.
    pub(crate) result: Option<Box<serde_json::Value>>,
    pub(crate) failures: Box<[FileFailure]>,
    /// the account that would let the request through, so a person can sign in and retry.
    pub(crate) need: Option<Box<Need>>,
    /// the source showed no dataset of the name asked: none exists, or none this machine may
    /// see, so the name may be what is wrong.
    pub(crate) unseen: bool,
    /// what a person cancelled on purpose, such as "the download of x.zip": shown as a plain line,
    /// not an error, while `--json` and the exit code still report the error.
    pub(crate) cancelled: Option<Box<str>>,
}

impl Error {
    pub(crate) fn new(kind: Kind, message: impl Into<String>) -> Error {
        Error {
            kind,
            message: message.into(),
            details: Vec::new(),
            result: None,
            failures: Box::default(),
            need: None,
            unseen: false,
            cancelled: None,
            help: (kind == Kind::NetworkStatus).then(|| {
                "check the link in a browser, then run the same command again, or ask its owner for a direct download link"
                    .into()
            }),
        }
    }

    /// a failure of the disk or the system: what fetchloom was doing, the system's reason, and
    /// what to do when that reason is one a person can fix.
    pub(crate) fn io(doing: impl fmt::Display, err: &io::Error) -> Error {
        let error = Error::new(Kind::LocalIo, format!("{doing}: {}", said(err)));
        match explained_help(err).or(advice(err)) {
            Some(help) => error.help(help),
            None => error,
        }
    }

    /// [`Error::io`] for `err` about `path`, which names a file where a folder of the path must
    /// be.
    pub(crate) fn io_at(
        doing: impl fmt::Display,
        err: &io::Error,
        path: &std::path::Path,
    ) -> Error {
        let error = Error::new(Kind::LocalIo, format!("{doing}: {}", said_at(err, path)));
        match explained_help(err).or(advice(err)) {
            Some(help) => error.help(help),
            None => error,
        }
    }

    pub(crate) fn with_result(mut self, result: serde_json::Value) -> Error {
        self.result = Some(Box::new(result));
        self
    }

    /// the error with `report`, what its command found or did so far, so `--json` still gives
    /// it. a report that cannot be written as JSON leaves the error as it was.
    pub(crate) fn with_report(self, report: &impl serde::Serialize) -> Error {
        match serde_json::to_value(report) {
            Ok(value) => self.with_result(value),
            Err(_) => self,
        }
    }

    pub(crate) fn detail(mut self, line: impl Into<String>) -> Error {
        self.details.push(line.into());
        self
    }

    /// the error with the first `most` of `lines` as details, then a line saying how many more
    /// there are.
    pub(crate) fn details_up_to(mut self, lines: &[impl AsRef<str>], most: usize) -> Error {
        for line in lines.iter().take(most) {
            self.details.push(line.as_ref().to_owned());
        }
        if lines.len() > most {
            self.details.push(format!(
                "and {} more",
                crate::units::grouped((lines.len() - most) as u64)
            ));
        }
        self
    }

    /// marks the error as a refusal `account` could lift, after accepting `terms` where a source
    /// asks for that too.
    pub(crate) fn needs(mut self, account: Account, terms: Option<String>) -> Error {
        self.need = Some(Box::new(Need {
            account,
            terms,
            maybe_missing: None,
            site: false,
            header: None,
            via: None,
        }));
        self
    }

    /// marks the error as a refusal from the website `host`, with its port when that is not
    /// 443, which a sign-in of the person's choosing could lift.
    pub(crate) fn needs_site(mut self, host: String) -> Error {
        self.need = Some(Box::new(Need {
            account: Account::Login(host),
            terms: None,
            maybe_missing: None,
            site: true,
            header: None,
            via: None,
        }));
        self
    }

    /// marks the error as a refusal the key of the installation at `host` could lift, sent in the
    /// `header` its source names, as a dataverse key goes in `x-dataverse-key`.
    pub(crate) fn needs_key(mut self, host: String, header: &'static str) -> Error {
        self.need = Some(Box::new(Need {
            account: Account::Login(host),
            terms: None,
            maybe_missing: None,
            site: true,
            header: Some(header),
            via: None,
        }));
        self
    }

    /// says the DOI `via` led to the host whose key this refusal needs.
    pub(crate) fn via(mut self, via: String) -> Error {
        if let Some(need) = self.need.as_mut().filter(|need| need.site) {
            need.via = Some(via);
        }
        self
    }

    /// marks the error as a refusal `account` could lift, from a source that refuses a missing
    /// name as it refuses a private one, so the name may be wrong: `page` shows which.
    pub(crate) fn needs_or_missing(mut self, account: Account, page: String) -> Error {
        self.need = Some(Box::new(Need {
            account,
            terms: None,
            maybe_missing: Some(page),
            site: false,
            header: None,
            via: None,
        }));
        self.unseen()
    }

    /// marks the error as a source's answer that it shows no dataset of the name asked, which
    /// may be a typo.
    pub(crate) fn unseen(mut self) -> Error {
        self.unseen = true;
        self
    }

    /// the help. a name no command here can hold safely in it gets its placeholder once the
    /// error is told, as [`Error::told`] gives it.
    pub(crate) fn help(mut self, help: impl Into<String>) -> Error {
        self.help = Some(help.into().into_boxed_str());
        self
    }

    /// the error as it is told, on a terminal and in `--json` alike: each name no command here
    /// can hold safely given its placeholder in the message, the details and the help, one name
    /// one placeholder, a detail saying once which name each stands for, and each failure the
    /// same, with the lines its own placeholders need.
    pub(crate) fn told(&self) -> Error {
        let mut told = self.clone();
        let mut withheld = crate::suggested::Withheld::default();
        let mut texts: Vec<&str> = vec![&self.message];
        texts.extend(self.details.iter().map(String::as_str));
        texts.extend(self.help.as_deref());
        let mut lines = Vec::new();
        let place = |withheld: &mut crate::suggested::Withheld, text: &mut String| {
            let (shown, named) = withheld.place(text, &texts);
            if let std::borrow::Cow::Owned(shown) = shown {
                *text = shown;
            }
            named
        };
        lines.extend(place(&mut withheld, &mut told.message));
        for detail in &mut told.details {
            lines.extend(place(&mut withheld, detail));
        }
        if let Some(help) = &self.help {
            let mut help = help.to_string();
            lines.extend(place(&mut withheld, &mut help));
            told.help = Some(help.into_boxed_str());
        }
        told.details.extend(lines);
        for failure in &mut told.failures {
            let mut own = withheld.untold();
            let mut named = Vec::new();
            named.extend(place(&mut own, &mut failure.message));
            for detail in &mut failure.details {
                named.extend(place(&mut own, detail));
            }
            if let Some(help) = &mut failure.help {
                named.extend(place(&mut own, help));
            }
            failure.details.extend(named);
        }
        told
    }

    /// marks the error as a cancel the person chose, of `what`.
    pub(crate) fn cancelled(mut self, what: impl Into<String>) -> Error {
        self.cancelled = Some(what.into().into_boxed_str());
        self
    }

    /// names what a cancelled question was about, once the caller knows it. any other error
    /// stays as it is.
    pub(crate) fn cancelling(self, what: impl Into<String>) -> Error {
        if self.cancelled.is_some() {
            self.cancelled(what)
        } else {
            self
        }
    }

    /// says that a cancel left everything as it was, once the caller knows that nothing changed
    /// before it. any other error stays as it is.
    pub(crate) fn unchanged(mut self) -> Error {
        if let Some(what) = self.cancelled.take() {
            self.cancelled = Some(format!("{what}, so nothing changed").into_boxed_str());
        }
        self
    }

    /// the help, unless the error has one already.
    pub(crate) fn or_help(self, help: impl Into<String>) -> Error {
        if self.help.is_some() {
            self
        } else {
            self.help(help)
        }
    }

    /// the help with `command` where it says to run "the command" or "the same command".
    pub(crate) fn naming(mut self, command: &str) -> Error {
        if let Some(help) = self.help.take() {
            let named = format!("run `{command}`");
            let help = help
                .replace("run the same command", &named)
                .replace("run the command", &named);
            return self.help(help);
        }
        self
    }

    /// the help with `command` as the step that finishes `what`, for a run that already changed
    /// what running it again would read, so a help to run the same command again would mislead.
    pub(crate) fn finished_by(mut self, command: &str, what: &str) -> Error {
        let named = format!("run `{command}` to finish {what}");
        let help = match self.help.take() {
            Some(help) if help.contains("command again") => help
                .replace("run the same command again", &named)
                .replace("run the command again", &named),
            Some(help) => format!("{help}; then {named}"),
            None => format!("fix that, then {named}"),
        };
        self.help(help)
    }
}

/// the native filesystem failure inside an archive reader's wrappers, if any.
pub(crate) fn io_cause<'e>(
    mut cause: &'e (dyn std::error::Error + 'static),
) -> Option<&'e io::Error> {
    loop {
        if let Some(error) = cause.downcast_ref::<io::Error>() {
            if error.raw_os_error().is_some() {
                return Some(error);
            }
            cause = error.get_ref()?;
        } else {
            cause = cause.source()?;
        }
    }
}

/// [`said`] for `err` about `path`: a file where a folder of the path must be is named.
pub(crate) fn said_at(err: &io::Error, path: &std::path::Path) -> String {
    if err.kind() == io::ErrorKind::NotADirectory
        && err.raw_os_error().is_some()
        && let Some(file) = file_in_the_way(path)
    {
        return file;
    }
    said(err)
}

/// the file on the way to `path`, or `path` itself, where a folder of the path must be, said as
/// a reason.
pub(crate) fn file_in_the_way(path: &std::path::Path) -> Option<String> {
    let file = path
        .ancestors()
        .find(|path| std::fs::metadata(path).is_ok_and(|found| !found.is_dir()))?;
    Some(if file == path {
        "it is a file, not a folder".to_owned()
    } else {
        format!("{} is a file, not a folder", file.display())
    })
}

/// what went wrong on the machine in plain words, without the system's own phrasing and its
/// error number, which mean little to a person.
pub(crate) fn said(err: &io::Error) -> String {
    // an error fetchloom built carries its own words, such as the file it concerns
    let bare = err.raw_os_error().is_some();
    match err.kind() {
        io::ErrorKind::NotFound if bare => "it does not exist".to_owned(),
        io::ErrorKind::PermissionDenied if bare => "permission was denied".to_owned(),
        // the system does not say which name on the path is the file
        io::ErrorKind::NotADirectory if bare => "it, or a folder above it, is a file".to_owned(),
        io::ErrorKind::IsADirectory if bare => "it is a folder, not a file".to_owned(),
        io::ErrorKind::StorageFull if bare => "the disk is full".to_owned(),
        _ => {
            let text = err.to_string();
            let text = match text.rfind(" (os error ") {
                Some(at) if text.ends_with(')') => text[..at].to_owned(),
                _ => text,
            };
            let text = text.trim_end_matches('.');
            // a capitalized first word, never a drive letter as in C:\ or an acronym
            let mut chars = text.chars();
            match (chars.next(), chars.as_str().chars().next()) {
                (Some(first), next)
                    if first.is_uppercase()
                        && next.is_none_or(|c| c.is_lowercase() || c.is_whitespace()) =>
                {
                    first.to_lowercase().chain(chars).collect()
                }
                _ => text.to_owned(),
            }
        }
    }
}

/// what a disk out of files, though not of bytes, refused, as [`crate::volume::out_of_files`]
/// tells it.
pub(crate) const NO_FILES: &str = "the disk has no room for more files";

/// what to do about [`NO_FILES`].
pub(crate) const FEWER_FILES: &str =
    "remove files you no longer need from that disk, then run the command again";

/// [`FEWER_FILES`] where an archive's members were being made, which keeping it packed avoids.
pub(crate) const FEWER_MEMBERS: &str = "remove files you no longer need from that disk, or keep the archive packed with extract = false in data.toml or --no-extract, then run the same command again";

/// where a system's settings raise the hard limit on open files, as a literal a help can be built
/// from with `concat!`. macos has no limits.conf or systemd.
#[cfg(target_os = "macos")]
macro_rules! raise_in {
    () => {
        "such as `launchctl limit maxfiles`"
    };
}

#[cfg(not(target_os = "macos"))]
macro_rules! raise_in {
    () => {
        "such as limits.conf or systemd's LimitNOFILE"
    };
}

pub(crate) use raise_in;

/// what a run that already has as many files open as it may was refused: the shell's limit on
/// open files, not anything about the disk or the cache.
#[cfg(unix)]
pub(crate) const NO_HANDLES: &str = "fetchloom has as many files open as this shell allows";

/// what to do about [`NO_HANDLES`]: a soft limit is raised at start, so only the hard one is left,
/// which a shell cannot raise.
#[cfg(unix)]
pub(crate) const MORE_HANDLES: &str = concat!(
    "the hard limit on open files (`ulimit -Hn`) is too low; raise it in the system's settings, ",
    raise_in!(),
    ", then run the same command again"
);

/// what a run was refused when the whole system has as many files open as it allows, which no
/// limit of the shell's changes.
#[cfg(unix)]
pub(crate) const NO_SYSTEM_HANDLES: &str = "the system has as many files open as it allows";

/// what to do about [`NO_SYSTEM_HANDLES`].
#[cfg(unix)]
pub(crate) const FEWER_PROGRAMS: &str =
    "close programs you no longer need, then run the same command again";

/// the words and help for `err`, or the system failure inside it, when this process or the whole
/// system has no room for another open file.
pub(crate) fn out_of_handles(err: &io::Error) -> Option<(&'static str, &'static str)> {
    let code = io_cause(err).and_then(io::Error::raw_os_error)?;
    #[cfg(unix)]
    let limits = [
        (
            rustix::io::Errno::MFILE.raw_os_error(),
            (NO_HANDLES, MORE_HANDLES),
        ),
        (
            rustix::io::Errno::NFILE.raw_os_error(),
            (NO_SYSTEM_HANDLES, FEWER_PROGRAMS),
        ),
    ];
    #[cfg(not(unix))]
    let limits: [(i32, (&str, &str)); 0] = [];
    limits
        .into_iter()
        .find(|&(limit, _)| limit == code)
        .map(|(_, said)| said)
}

/// an io error in words that say what to fix, with the help that fits it better than its kind's,
/// which keeps the error it explains as its source, so the system's own code stays within reach of
/// [`io_cause`].
#[derive(Debug)]
pub(crate) struct Explained {
    pub(crate) words: String,
    pub(crate) help: Option<String>,
    pub(crate) cause: io::Error,
}

impl fmt::Display for Explained {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.words)
    }
}

impl std::error::Error for Explained {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.cause)
    }
}

/// the help an [`Explained`] error carries.
pub(crate) fn explained_help(err: &io::Error) -> Option<&str> {
    err.get_ref()?.downcast_ref::<Explained>()?.help.as_deref()
}

/// what a person can do about an io error, when its cause is one they can change.
pub(crate) fn advice(err: &io::Error) -> Option<&'static str> {
    if let Some((_, help)) = out_of_handles(err) {
        return Some(help);
    }
    // windows refuses a file another program opened without sharing it, with a sharing or a
    // lock violation
    if cfg!(windows) && matches!(err.raw_os_error(), Some(32 | 33)) {
        return Some("close the program using the file, then run the command again");
    }
    match err.kind() {
        // windows also says access is denied when it cannot replace or delete a file that
        // another program has open
        io::ErrorKind::PermissionDenied if cfg!(windows) => Some(
            "close any program that has it open and check its permissions, then run the command again",
        ),
        io::ErrorKind::PermissionDenied => {
            Some("check its permissions, then run the command again")
        }
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => {
            Some("free some space on that disk, then run the command again")
        }
        _ => None,
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// every kind, listed once. a kind missing from the list fails to compile, since the match
    /// in it must name them all.
    macro_rules! every_kind {
        ($($kind:ident),* $(,)?) => {{
            fn listed(kind: Kind) {
                match kind {
                    $(Kind::$kind)|* => {}
                }
            }
            let _ = listed;
            [$(Kind::$kind),*]
        }};
    }

    /// the kinds and codes exit-codes.md gives: each cell of backticked names after the code, in
    /// the table that starts with `header`.
    fn documented(header: &str) -> Vec<(Option<u8>, String)> {
        let docs = include_str!("../docs/user/reference/exit-codes.md");
        let mut found = Vec::new();
        for row in docs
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

    /// every kind there is, for the pages that list them.
    pub(crate) fn every() -> Vec<Kind> {
        every_kind![
            Usage,
            Unconfirmed,
            ReferenceInvalid,
            ReferenceUnresolved,
            ReferenceAmbiguous,
            SourceInvalid,
            NetworkUnreachable,
            NetworkStatus,
            NetworkRateLimited,
            NetworkRefused,
            OfflineMissing,
            IntegrityMismatch,
            AuthRequired,
            LocalIo,
            LocalNotEmpty,
            ProjectNotFound,
            ProjectInvalid,
            ProjectChanged,
            Outdated,
            SourceChanged,
            NotReady,
            Interrupted,
        ]
        .to_vec()
    }

    /// the exit codes page also names no kind that does not exist.
    #[test]
    fn every_kind_is_documented_with_its_exit_code_and_next_step() {
        let kinds = every();
        let mut coded: Vec<(Option<u8>, String)> = kinds
            .iter()
            .map(|kind| (Some(kind.exit_code()), kind.name().to_owned()))
            .collect();
        coded.sort();
        let mut by_code = documented("| Exit |");
        by_code.sort();
        assert_eq!(by_code, coded);
        let mut named: Vec<String> = kinds.iter().map(|kind| kind.name().to_owned()).collect();
        named.sort();
        let mut steps: Vec<String> = documented("| Kind |")
            .into_iter()
            .map(|(_, name)| name)
            .collect();
        steps.sort();
        assert_eq!(steps, named);
    }

    #[test]
    fn io_errors_a_person_can_fix_come_with_help() {
        let full = Error::io(
            "could not write data.toml",
            &io::ErrorKind::StorageFull.into(),
        );
        assert_eq!(full.kind, Kind::LocalIo);
        assert!(
            full.message.starts_with("could not write data.toml: "),
            "{}",
            full.message
        );
        assert_eq!(
            full.help.as_deref(),
            Some("free some space on that disk, then run the command again")
        );
        let missing = Error::io("could not read x", &io::ErrorKind::NotFound.into());
        assert_eq!(missing.help, None);
        assert_eq!(
            missing.or_help("fallback").help.as_deref(),
            Some("fallback")
        );
        assert_eq!(
            full.or_help("fallback").help.as_deref(),
            Some("free some space on that disk, then run the command again")
        );
    }

    /// a file where a folder must be is named where the path is known, as a file above the path
    /// asked for or the path itself; without the path the words fit either.
    #[cfg(unix)]
    #[test]
    fn a_file_in_the_way_is_named_by_its_own_path() {
        let folder = tempfile::tempdir().unwrap();
        let blocker = folder.path().join("blocker");
        std::fs::write(&blocker, b"x").unwrap();
        let below = blocker.join("sub").join("deeper");
        let err = std::fs::read_dir(&below).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotADirectory);
        assert_eq!(
            said_at(&err, &below),
            format!("{} is a file, not a folder", blocker.display())
        );
        let err = std::fs::read_dir(&blocker).unwrap_err();
        assert_eq!(said_at(&err, &blocker), "it is a file, not a folder");
        assert_eq!(said(&err), "it, or a folder above it, is a file");
    }

    /// a sentence's first word reads on after a colon; a drive letter or an acronym keeps its case.
    #[test]
    fn an_io_error_lowercases_only_a_first_word() {
        let cases = [
            ("Access is denied.", "access is denied"),
            ("A device is not ready", "a device is not ready"),
            (
                r"C:\cache\gc.lock is a folder",
                r"C:\cache\gc.lock is a folder",
            ),
            ("TLS handshake failed", "TLS handshake failed"),
            ("I/O error", "I/O error"),
            ("already lowercase", "already lowercase"),
        ];
        for (text, shown) in cases {
            assert_eq!(said(&io::Error::other(text)), shown, "{text}");
        }
    }

    /// the message scripts read stays as it was.
    #[test]
    fn only_a_cancel_takes_the_name_of_what_was_cancelled() {
        let failed = Error::new(Kind::LocalIo, "x").cancelling("the download of x");
        assert_eq!(failed.cancelled, None);
        let cancel = Error::new(Kind::Interrupted, "stopped")
            .cancelled("the question")
            .cancelling("the download of x");
        assert_eq!(cancel.cancelled.as_deref(), Some("the download of x"));
        assert_eq!(cancel.message, "stopped");
        assert_eq!(cancel.kind.exit_code(), 130);
    }

    /// the message scripts read stays, and an error that is no cancel is left alone.
    #[test]
    fn a_cancel_says_nothing_changed_once_its_caller_knows_so() {
        let cancel = Error::new(Kind::Unconfirmed, "did not download x")
            .cancelled("the download of x (2.0 GiB)")
            .unchanged();
        assert_eq!(
            cancel.cancelled.as_deref(),
            Some("the download of x (2.0 GiB), so nothing changed")
        );
        assert_eq!(cancel.message, "did not download x");
        let failed = Error::new(Kind::LocalIo, "x").unchanged();
        assert_eq!((failed.cancelled, failed.message.as_str()), (None, "x"));
    }

    /// a report JSON cannot hold, such as a map keyed by pairs, leaves the error as it was.
    #[test]
    fn a_report_rides_along_as_the_result_when_json_can_hold_it() {
        use std::collections::BTreeMap;
        let cases = [
            (BTreeMap::new(), Some(serde_json::json!({}))),
            (BTreeMap::from([((1, 2), "a pair as a key")]), None),
        ];
        for (report, result) in cases {
            let error = Error::new(Kind::Unconfirmed, "needs a yes").with_report(&report);
            assert_eq!(error.result.as_deref(), result.as_ref(), "{report:?}");
            assert_eq!(
                (error.kind, error.message.as_str()),
                (Kind::Unconfirmed, "needs a yes")
            );
        }
    }

    /// the count of the rest groups its thousands, as in 1,202.
    #[test]
    fn details_name_the_first_lines_and_count_the_rest() {
        let lines: Vec<String> = (1..=1_204).map(|n| format!("file {n}")).collect();
        let cases: [(usize, usize, &[&str]); 4] = [
            (0, 5, &[]),
            (5, 5, &["file 1", "file 2", "file 3", "file 4", "file 5"]),
            (
                6,
                5,
                &[
                    "file 1",
                    "file 2",
                    "file 3",
                    "file 4",
                    "file 5",
                    "and 1 more",
                ],
            ),
            (1_204, 2, &["file 1", "file 2", "and 1,202 more"]),
        ];
        for (given, most, details) in cases {
            let error = Error::new(Kind::OfflineMissing, "x").details_up_to(&lines[..given], most);
            assert_eq!(
                error.details, details,
                "{given} lines, at most {most} named"
            );
        }
    }

    #[test]
    fn help_to_run_the_command_again_names_it() {
        let named = |help: &str| {
            Error::new(Kind::LocalIo, "x")
                .help(help)
                .naming("fetchloom sync")
                .help
        };
        assert_eq!(
            named("close the program using the file, then run the command again").as_deref(),
            Some("close the program using the file, then run `fetchloom sync` again")
        );
        assert_eq!(
            named("run the same command again later").as_deref(),
            Some("run `fetchloom sync` again later")
        );
        assert_eq!(
            named("run it again without --offline").as_deref(),
            Some("run it again without --offline")
        );
        assert_eq!(
            Error::new(Kind::LocalIo, "x").naming("fetchloom sync").help,
            None
        );
    }

    /// a run that already changed what a rerun reads names the command that finishes it instead.
    #[test]
    fn help_after_a_change_names_what_finishes_it() {
        let finished = |help: Option<&str>| {
            let error = Error::new(Kind::LocalIo, "x");
            let error = match help {
                Some(help) => error.help(help),
                None => error,
            };
            error.finished_by("fetchloom sync", "the removal").help
        };
        assert_eq!(
            finished(Some(
                "close the program using the file, then run the command again"
            ))
            .as_deref(),
            Some(
                "close the program using the file, then run `fetchloom sync` to finish the removal"
            )
        );
        assert_eq!(
            finished(Some("replace the link with a real folder")).as_deref(),
            Some(
                "replace the link with a real folder; then run `fetchloom sync` to finish the removal"
            )
        );
        assert_eq!(
            finished(None).as_deref(),
            Some("fix that, then run `fetchloom sync` to finish the removal")
        );
    }

    #[test]
    fn the_codes_each_platform_uses_are_known() {
        let codes: &[(i32, &str)] = if cfg!(windows) {
            &[
                (32, "close the program using the file"),
                (33, "close the program using the file"),
                (5, "check its permissions"),
                (112, "free some space"),
            ]
        } else {
            &[
                (1, "check its permissions"),
                (13, "check its permissions"),
                (28, "free some space"),
                (23, "close programs"),
                (24, "limit on open files"),
            ]
        };
        for (code, help) in codes {
            let advice = advice(&io::Error::from_raw_os_error(*code));
            assert!(
                advice.is_some_and(|text| text.contains(help)),
                "{code}: {advice:?}"
            );
        }
    }

    #[test]
    fn native_io_causes_survive_decoder_wrappers() {
        let native = io::Error::from_raw_os_error(5);
        assert_eq!(io_cause(&native).and_then(io::Error::raw_os_error), Some(5));
        let wrapped = io::Error::other(io::Error::other(native));
        let zipped = zip::result::ZipError::Io(wrapped);
        assert_eq!(io_cause(&zipped).and_then(io::Error::raw_os_error), Some(5));
        let corrupt = io::Error::new(io::ErrorKind::InvalidData, "bad archive");
        assert!(io_cause(&corrupt).is_none());
        assert!(io_cause(&std::fmt::Error).is_none());
    }
}
