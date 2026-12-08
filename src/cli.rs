//! the command line: read the arguments, run the command, return the exit code.

mod add;
mod args;
mod audit;
mod auth;
mod cache;
mod completions;
mod diff;
mod drop;
mod exclude;
mod export;
mod fetch;
mod ftp;
mod get;
mod help;
mod import;
mod links;
mod list;
mod logs;
mod path;
mod probe;
mod project;
mod push;
mod remove;
mod search;
mod settings;
mod share;
mod status;
mod sync;
mod typed;
mod usage;

use std::fmt::Write as _;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::cache::{Access, Cache};
use crate::error::{Error, Kind};
use crate::machine::Machine;
use crate::net::{self, Net, Notice};
use crate::output::{Interrupt, Level, Output, Style, Warning};
use crate::settings::{File, Settings};
use crate::stop::{Heard, Stop};
use crate::threads::Threads;
use crate::units;
use crate::work::Work;

pub(crate) use typed::judged;
pub(in crate::cli) use typed::meant;
use typed::{TYPED, command_line, moved_command};

/// how long retries to one host stay quiet after a retry line for it. downloads that lose the
/// network together then do not fill the screen with the same line.
const RETRY_LINES: Duration = Duration::from_secs(30);

/// how long the end of a run on windows waits for the runtime's threads to exit. in 1,920
/// measured runs the threads let go within 10.1 ms. a stopped run whose scan still runs ends this
/// long after `Stopped`.
const EXIT_WAIT: Duration = Duration::from_millis(25);

/// the output and stop signal of the running command, set once they exist. a run that waits for
/// the cache prints to the first and listens to the second, and `open_cache` is called where
/// neither is at hand.
static WAITS: std::sync::OnceLock<(Arc<Output>, Arc<Stop>)> = std::sync::OnceLock::new();

/// the settings file this run read. the places that open the cache without a [`Context`] use it.
static SETTINGS_FILE: std::sync::OnceLock<File> = std::sync::OnceLock::new();

/// what every command gets: where to print, the settings, the counters and the stop signal.
struct Context {
    output: Arc<Output>,
    offline: net::Offline,
    yes: bool,
    settings: Settings,
    rate: Option<Arc<net::Rate>>,
    /// the mirror of huggingface.co that `HF_ENDPOINT` names.
    hf_endpoint: Option<net::Endpoint>,
    threads: Threads,
    /// when a large download splits across streams. `FETCHLOOM_SPLIT` sets it.
    split: net::Splitting,
    work: Arc<Work>,
    stop: Arc<Stop>,
    /// the refusal that ended a failed command, when signing in may lift it. a person at the
    /// terminal can then sign in and run the command again.
    needed: std::sync::Mutex<Option<Refusal>>,
    /// keys signed in with during this command but not saved. a rerun in the same command still
    /// uses them.
    unsaved: std::sync::Mutex<Vec<crate::auth::Credential>>,
    /// the same as `unsaved` for website keys, each with the host it is sent to.
    unsaved_sites: std::sync::Mutex<Vec<(String, crate::auth::site::Saved)>>,
    /// whether this run has already warned about keys it cannot use safely or at all.
    cautioned: Arc<std::sync::atomic::AtomicBool>,
    /// the mirrors asked for pinned files before their sources, and what they answered.
    mirrors: fetch::mirrors::Mirrored,
    /// the folders read for pinned files before any mirror, such as hugging face's cache.
    reuse: fetch::reuse::Reused,
    /// what the run may ask web archives for a pinned file that no source gives any more.
    archived: Arc<fetch::archived::Archived>,
    /// the file-list parts this run newly wrote into a project's data.lock.d, with the project
    /// folder. the run ends by naming the ones git does not have yet.
    lists: std::sync::Mutex<Vec<(std::path::PathBuf, String)>>,
    /// the speed this machine remembers for each host, plus what this run's transfers add.
    speeds: net::speeds::Speeds,
    /// whether the command works with no project, as `get` does, so no advice names a dataset.
    projectless: bool,
    /// how this run's downloads hash. read from the settings once and shared by every download.
    hashing: crate::cache::Hashing,
    /// the data folder this run places files in, once a project's run knows it. a download whose
    /// server states its size is then checked against that disk before the body arrives.
    placing_in: std::sync::OnceLock<std::path::PathBuf>,
}

/// a refusal that signing in may lift.
struct Refusal {
    error: Error,
    /// whether the error was already printed, as `-q` prints it, above the sign-in offer.
    told: bool,
}

impl Context {
    /// records `data_dir`, a project's data folder below `root`, as where this run places files.
    /// only the first call counts.
    fn placing_into(&self, root: &std::path::Path, data_dir: &str) {
        let _ = self.placing_in.set(crate::project::native(root, data_dir));
    }

    /// takes the refusal that ended the command, if signing in may lift it.
    fn refusal(&self) -> Option<Refusal> {
        self.needed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }

    /// a context with every setting at its default, printing through `output`.
    fn new(output: Output) -> Context {
        Context {
            output: Arc::new(output),
            offline: net::Offline::No,
            yes: false,
            settings: Settings::defaults(Machine::default()),
            rate: None,
            hf_endpoint: None,
            threads: Threads::default(),
            split: net::Splitting::WhenSlow,
            work: Arc::default(),
            stop: Arc::default(),
            needed: std::sync::Mutex::default(),
            unsaved: std::sync::Mutex::default(),
            unsaved_sites: std::sync::Mutex::default(),
            cautioned: Arc::default(),
            mirrors: fetch::mirrors::Mirrored::default(),
            reuse: fetch::reuse::Reused::default(),
            archived: Arc::default(),
            lists: std::sync::Mutex::default(),
            speeds: net::speeds::Speeds::default(),
            projectless: false,
            hashing: crate::cache::Hashing::default(),
            placing_in: std::sync::OnceLock::new(),
        }
    }

    /// switches this run to `settings`. they set the thread cap, how downloads hash, and what the
    /// code deep inside a run reads.
    fn take_settings(&mut self, settings: Settings) {
        if let Some(threads) = settings.threads {
            self.threads = self.threads.at_most(threads.value);
        }
        let listed = settings.reuse.origin != crate::settings::Origin::Default;
        self.reuse = fetch::reuse::Reused::new(settings.reuse.value.clone(), listed);
        self.archived = Arc::new(fetch::archived::Archived::new(&settings));
        share(&settings);
        self.rate = settings
            .rate
            .value
            .map(|per_second| Arc::new(net::Rate::new(per_second)));
        self.hashing = crate::cache::Hashing::new(
            settings.hash_batches(),
            self.threads.limit(settings.hash_workers()),
        );
        self.settings = settings;
    }

    fn wrote_lists(&self, root: &std::path::Path, written: Vec<String>) {
        self.lists
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend(written.into_iter().map(|part| (root.to_path_buf(), part)));
    }

    /// the network. credentials come from where each source keeps them, are looked for when a
    /// request first needs one, and retries are reported as warnings.
    fn net(&self) -> Net {
        // a key signed in with but not saved comes first, so this run keeps using it
        let mut credentials = self
            .unsaved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let mut sites = self
            .unsaved_sites
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let output = Arc::clone(&self.output);
        let cautioned = Arc::clone(&self.cautioned);
        // checking a key goes through `net_with`, so a hugging face token is checked against
        // huggingface.co, the one host it is sent to
        self.net_with(Vec::new())
            .with_hf_endpoint(self.hf_endpoint.clone())
            .finding_credentials(move || {
                credentials.extend(crate::auth::credentials(&crate::machine::env));
                caution(&output, &cautioned, &credentials);
                credentials
            })
            .finding_sites(move || {
                sites.extend(crate::auth::site::sites(&crate::machine::env));
                sites
            })
    }

    /// the `allowed_origins` setting. `by_variable` is true when only the environment variable
    /// decides it for this run: the variable sets it, or the run reads no settings file.
    fn allowed(&self) -> net::Allowed {
        let allowed = &self.settings.allowed_origins;
        net::Allowed {
            origins: allowed.value.clone(),
            by_variable: allowed.origin == crate::settings::Origin::Environment
                || self.settings.file.bypassed.is_some(),
        }
    }

    /// the network with only `credentials`, which is what checking a single key needs.
    fn net_with(&self, credentials: Vec<crate::auth::Credential>) -> Net {
        let output = self.output.clone();
        let lines = RetryLines::default();
        let notify: net::Notify = Arc::new(move |notice| match notice {
            Notice::Retrying {
                host,
                what,
                reason,
                wait,
                next,
                of,
                waited,
                open,
            } => {
                if lines.tell(&host, Instant::now()) {
                    output.warn(
                        Warning::NetworkRetry,
                        &retry_line(&what, &reason, wait, (next, of, open), waited),
                    );
                }
            }
            Notice::Waiting {
                host,
                quota,
                window,
                wait,
            } => output.step("Waiting", &rate_wait(&host, quota, window, wait)),
            Notice::NetworkGone { longest } => output.step(
                "Waiting",
                &format!(
                    "up to {} for this machine's network to come back",
                    units::at_least(longest)
                ),
            ),
        });
        let options = net::Options {
            offline: self.offline,
            jobs: self.settings.jobs.value,
            credentials,
            split: self.split,
        };
        // a bucket mirror a person named counts as listed, since data.toml can never name a mirror
        let mut listed = self.settings.s3_buckets.value.clone();
        for bucket in self.mirrors.mirrors.buckets() {
            if !listed.contains(bucket) {
                listed.push(bucket.clone());
            }
        }
        let signing = net::s3::Signing::new(listed, Arc::new(crate::machine::env));
        let google = net::Google::new(
            self.settings.gcs_buckets.value.clone(),
            Arc::new(crate::machine::env),
        )
        .with_drive(self.settings.drive_folders.value.clone());
        #[cfg(debug_assertions)]
        let google = google
            .with_token_endpoint(net::test_token_endpoint())
            .with_test_machine_server();
        let azure = net::Azure::new(
            self.settings.azure_containers.value.clone(),
            Arc::new(crate::machine::env),
        );
        #[cfg(debug_assertions)]
        let azure = azure.with_identity_endpoint(net::test_identity_endpoint());
        let net = Net::new(options, self.work.clone(), self.stop.clone(), notify)
            .hearing(Arc::clone(&self.speeds.run))
            .with_memory(self.settings.memory.value)
            .with_most_files(self.settings.most_files.value)
            .with_rate(self.rate.clone())
            .with_allowed_origins(self.allowed())
            .with_rules(crate::source::rules())
            .with_signing(signing)
            .with_google(google)
            .with_azure(azure)
            .with_hashing(self.hashing.clone())
            .with_archive_limits(self.settings.archive_limits())
            .with_retries(self.settings.retries.value)
            .with_watched(self.output.can_ask())
            .with_host_jobs(self.settings.host_jobs.value)
            .with_timeout(self.settings.timeout.value);
        let net = if self.mirrors.mirrors.only {
            net.with_mirrors_only(self.mirrors.mirrors.web().cloned().collect())
                .with_mirror_buckets(self.mirrors.mirrors.buckets().cloned().collect())
        } else {
            net
        };
        // a person types a mirror like a link, so it may be a lab server on their network. only
        // its own origin is trusted, not another port or scheme of the same host
        net.trust(self.mirrors.mirrors.web().map(url::Url::origin));
        net.trust(
            self.mirrors
                .mirrors
                .buckets()
                .filter_map(|bucket| bucket.endpoint().cloned()),
        );
        net
    }
}

/// warns once per run about keys it cannot use: a `.netrc` other users can open, an unreadable
/// key file of fetchloom's own, and keys no request header can carry. a command that quietly
/// signs in without them then says why.
fn caution(
    output: &Output,
    cautioned: &std::sync::atomic::AtomicBool,
    credentials: &[crate::auth::Credential],
) {
    if cautioned.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    if let Some(path) = crate::auth::netrc::path(&crate::machine::env)
        .filter(|path| crate::auth::netrc::too_open(path))
    {
        output.warn_with(
            Warning::AuthReadable,
            &format!(
                "other users of this machine can open {}, which holds logins",
                path.display()
            ),
            &format!(
                "limit it to yourself with `chmod 600 {}`",
                crate::suggested::shell_word(&path.display().to_string())
            ),
        );
    }
    if let Some(error) = crate::auth::store::unreadable(&crate::machine::env) {
        output.warn_with(
            Warning::AuthUnusable,
            &error.message,
            error.help.as_deref().unwrap_or_default(),
        );
    }
    auth::tell_kept_out(output, &crate::machine::env);
    for credential in credentials {
        if reqwest::header::HeaderValue::from_str(&credential.value).is_err() {
            output.warn_with(
                Warning::AuthKeyUnsendable,
                &format!(
                    "a key for {} is never sent, since it holds a character no request header can carry, such as a line break",
                    credential.host
                ),
                "`fetchloom auth` shows where it is kept",
            );
        }
    }
}

/// the last time each host's retries got a line.
#[derive(Default)]
struct RetryLines {
    told: std::sync::Mutex<std::collections::HashMap<String, Instant>>,
}

impl RetryLines {
    /// whether a retry to `host` at `now` gets a line. the first retry does, then one every
    /// [`RETRY_LINES`] while trouble lasts. a host that takes one request at a time always does,
    /// since its retries come seconds apart.
    fn tell(&self, host: &str, now: Instant) -> bool {
        if crate::source::access::most_at_once(&crate::source::paced_as(host)) == Some(1) {
            return true;
        }
        let mut told = self
            .told
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if told
            .get(host)
            .is_some_and(|at| now.saturating_duration_since(*at) < RETRY_LINES)
        {
            return false;
        }
        told.insert(host.to_owned(), now);
        true
    }
}

/// the project folder `root` as a path from `here`, a folder inside it: `../` for each folder
/// between them. a command that a help line names then works where the person ran fetchloom.
fn up_to(root: &std::path::Path, here: &std::path::Path) -> String {
    let depth = here
        .strip_prefix(root)
        .map_or(0, |inside| inside.components().count());
    "../".repeat(depth)
}

/// `folder`, a project folder as data.toml names it, written as a path from the current folder.
/// `root` is the project folder.
fn folder_from_here(root: &std::path::Path, folder: &str) -> String {
    let here = std::env::current_dir().unwrap_or_else(|_| root.to_path_buf());
    format!("{}{folder}", up_to(root, &here))
}

/// the warning that `what` is tried again after `wait`, as try `next` of `of`: `trying iris.csv
/// again in 1.2 s (try 2 of 5)`. when `waited` tries were rate-limit waits, the line says so.
fn retry_line(
    what: &str,
    reason: &str,
    wait: Duration,
    (next, of, open): (u32, u32, bool),
    waited: u32,
) -> String {
    let waits = match waited {
        0 => String::new(),
        1 => ", after 1 wait for its rate limit".to_owned(),
        waited => format!(", after {waited} waits for its rate limit"),
    };
    format!(
        "{reason}. trying {what} again in {} ({}{waits})",
        units::duration(wait),
        units::try_count(next, of, open)
    )
}

/// why requests wait for a host: `20 s for zenodo.org, whose limit of 133 requests is used up`.
fn rate_wait(host: &str, quota: Option<u64>, window: Option<Duration>, wait: Duration) -> String {
    let wait = units::seconds(Duration::from_secs(
        wait.as_secs() + u64::from(wait.subsec_nanos() > 0),
    ));
    let Some(quota) = quota else {
        return format!("{wait} for {host}, which asked for a pause");
    };
    let every = window.map_or_else(String::new, |window| {
        let seconds = window.as_secs();
        match seconds {
            60 => " every minute".to_owned(),
            3600 => " every hour".to_owned(),
            86_400 => " every day".to_owned(),
            _ if seconds % 60 == 0 => format!(" every {} minutes", seconds / 60),
            _ => format!(" every {seconds} s"),
        }
    });
    format!(
        "{wait} for {host}, whose limit of {}{every} is used up",
        units::count(quota, "request", "requests")
    )
}

/// whether `FETCHLOOM_OFFLINE`, as `value` holds it, asks for offline mode. a value [`switch`]
/// cannot read is an error, so a run meant to be offline never goes online.
fn offline(value: Option<&std::ffi::OsStr>) -> Result<bool, Error> {
    switch(
        "FETCHLOOM_OFFLINE",
        value,
        "set FETCHLOOM_OFFLINE to true to work offline, or unset it to work online",
    )
}

/// reads the on/off variables that a named command needs into `context`. `flag` is `--offline`.
/// a value that is neither true nor false stops the run before any request.
fn read_switches(
    context: &mut Context,
    flag: bool,
    var: crate::machine::Var<'_>,
) -> Result<(), Error> {
    let environment = offline(var("FETCHLOOM_OFFLINE").as_deref())?;
    context.offline = net::Offline::from_settings(flag, environment);
    context.split = splits(var("FETCHLOOM_SPLIT").as_deref())?;
    keyring(var("FETCHLOOM_KEYRING").as_deref())
}

/// the settings file, or a file left unread when `flag` (`--no-config`) or `FETCHLOOM_NO_CONFIG`
/// asks for that.
fn settings_file(flag: bool, var: crate::machine::Var<'_>) -> Result<File, Error> {
    match no_config(flag, var("FETCHLOOM_NO_CONFIG").as_deref())? {
        Some(by) => Ok(File::bypassed(var, by)),
        None => File::read(var),
    }
}

/// `error`, with how to run without the settings file added when the error is about that file.
/// every message about the file names it. a bad file stops every named command, `settings`
/// included, so the way around it has to be in the message.
fn bypassable(mut error: Error, var: crate::machine::Var<'_>) -> Error {
    let named = File::bypassed(var, "")
        .path
        .is_some_and(|path| error.message.contains(&path.display().to_string()));
    if named {
        let help = match error.help.as_deref() {
            Some(help) if help.ends_with('?') => format!("{help} "),
            Some(help) => format!("{help}; "),
            None => String::new(),
        };
        error.help = Some(format!("{help}--no-config runs without the settings file").into());
    }
    error
}

/// what leaves the settings file unread: `flag` (`--no-config`) or `FETCHLOOM_NO_CONFIG`.
fn no_config(flag: bool, value: Option<&std::ffi::OsStr>) -> Result<Option<&'static str>, Error> {
    if flag {
        return Ok(Some("--no-config"));
    }
    let bypassed = switch(
        "FETCHLOOM_NO_CONFIG",
        value,
        "set FETCHLOOM_NO_CONFIG to true to leave the settings file unread, or unset it",
    )?;
    Ok(bypassed.then_some("FETCHLOOM_NO_CONFIG"))
}

/// the variable `name` with `value` as true or false. like every on/off variable, unset or empty
/// is false, and anything but true, false, 1 or 0 is a usage error with `help`.
fn switch(name: &str, value: Option<&std::ffi::OsStr>, help: &str) -> Result<bool, Error> {
    crate::machine::switched(name, value)
        .map(|on| on.unwrap_or(false))
        .map_err(|error| error.help(help))
}

/// when large downloads split, from `FETCHLOOM_SPLIT`. unset waits until a stream proves slow.
/// in lab runs, splitting at once lost on the lan and home profiles and won only on far, where a
/// single stream is slow.
fn splits(value: Option<&std::ffi::OsStr>) -> Result<net::Splitting, Error> {
    let split = crate::machine::switched("FETCHLOOM_SPLIT", value).map_err(|error| {
        error.help("set FETCHLOOM_SPLIT to true to split large downloads from the start or false to never split them, or unset it to split one once it proves slow")
    })?;
    Ok(match split {
        Some(true) => net::Splitting::Always,
        Some(false) => net::Splitting::Never,
        None => net::Splitting::WhenSlow,
    })
}

/// refuses a `FETCHLOOM_KEYRING` that is neither true nor false before any work. a setting that
/// cannot be read stops every named command, though only `auth login` saves keys.
fn keyring(value: Option<&std::ffi::OsStr>) -> Result<(), Error> {
    switch(
        "FETCHLOOM_KEYRING",
        value,
        "set FETCHLOOM_KEYRING to false to keep keys out of the system's credential store, or unset it",
    )
    .map(|_| ())
}

/// the cache this machine uses, created on first use. it is held shared until the last clone is
/// dropped, so `cache gc` waits for this run.
fn open_cache() -> Result<Cache, Error> {
    let unset = Stop::default();
    let (output, stop) = match WAITS.get() {
        Some((output, stop)) => (Some(output.as_ref()), stop.as_ref()),
        None => (None, &unset),
    };
    let _setup = output.map(|output| output.setup("Opening", "the cache"));
    // on a terminal this counts the seconds spent waiting until the cache is held
    let waiting = std::sync::Mutex::new(None);
    let cache = hold_cache(open_unheld()?, Access::Shared, stop, &|| {
        if let Some(output) = output {
            *waiting
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(output.waiting(
                "Waiting",
                "for `fetchloom cache gc` to finish with the cache",
            ));
        }
    })?;
    if let Some(output) = output {
        tell_exposed(output, cache.root());
        #[cfg(unix)]
        tell_unshared(output, cache.root());
    }
    Ok(cache)
}

/// warns once per run when the cache at `root` is shared by a group but the group may no longer
/// add to it. a folder there that only its owner may write causes this.
#[cfg(unix)]
fn tell_unshared(output: &Output, root: &std::path::Path) {
    if let Some(unshared) = crate::cache::unshared(root)
        && output.once("cache unshared")
    {
        output.warn_with(Warning::CacheUnshared, &unshared.said, &unshared.help);
    }
}

/// warns once per run when the cache at `root` is another user's or others may write it.
fn tell_exposed(output: &Output, root: &std::path::Path) {
    // a run may open the cache more than once, but warns only the first time
    if let Some(exposed) = crate::cache::exposed(root)
        && output.once("cache exposed")
    {
        let keep = if cfg!(windows) {
            "keep the cache inside your user profile, as the one in LOCALAPPDATA is"
        } else {
            "keep the cache in a folder only you can write"
        };
        output.warn_with(
            Warning::CacheForeign,
            &exposed,
            &format!(
                "{keep}, set with `fetchloom settings set cache <folder>` or FETCHLOOM_CACHE, unless your team shares this one on purpose"
            ),
        );
    }
}

/// holds `cache` for `access`, calling `waiting` once if another run makes this one wait.
fn hold_cache(
    cache: Cache,
    access: Access,
    stop: &Stop,
    waiting: &dyn Fn(),
) -> Result<Cache, Error> {
    let root = cache.root().to_path_buf();
    cache.hold(access, stop, waiting).map_err(|err| {
        if err.kind() == std::io::ErrorKind::Interrupted {
            return Error::new(
                Kind::Interrupted,
                "stopped while waiting for another fetchloom",
            );
        }
        // only gc needs the lock, so other runs go on without it where the disk gives none
        if crate::volume::gives_no_locks(&err) {
            return Error::io(
                format_args!("could not lock the cache at {}", root.display()),
                &err,
            )
            .help("the disk under the cache gives no file locks, so gc cannot tell that no other run uses it: ask your admins to turn locks on there, or keep the cache on a disk that has them");
        }
        moved_by_variable(
            Error::io(
                format_args!("could not lock the cache at {}", root.display()),
                &err,
            ),
            &err,
            &root,
        )
    })
}

/// whether `FETCHLOOM_CACHE` names the cache, which means the cache setting does not.
fn cache_named_by_variable() -> bool {
    crate::machine::folder_var(&crate::machine::env, "FETCHLOOM_CACHE").is_some()
}

/// adds help to `error` for the cache folder `root` that could not be used. fetchloom may have
/// chosen a folder the user does not own, as in a container whose user has `/` as home, so the
/// help also names the variable. when other files fill the folder, it suggests an empty or new
/// folder, such as one inside it.
fn moved_by_variable(error: Error, err: &std::io::Error, root: &std::path::Path) -> Error {
    // a folder where fetchloom wants a file has its own fix, and moving the cache would hide it
    if err.kind() == std::io::ErrorKind::IsADirectory {
        return error;
    }
    let chosen = cache_named_by_variable();
    let filed = SETTINGS_FILE
        .get()
        .filter(|file| !chosen && file.cache().is_some())
        .is_some_and(|file| file.path.is_some());
    if crate::cache::is_foreign(err) {
        let inside = root.join("fetchloom-cache");
        let inside = inside.to_string_lossy();
        return error.or_help(if filed {
            format!(
                "choose an empty folder or a new one, as in `fetchloom settings set cache {}`, or set FETCHLOOM_CACHE to one",
                crate::suggested::shell_folder(&inside)
            )
        } else {
            format!("set FETCHLOOM_CACHE to an empty folder or a new one, such as {inside}")
        });
    }
    if filed {
        error.or_help(
            "choose a folder fetchloom may write to with `fetchloom settings set cache <folder>`, or set FETCHLOOM_CACHE to one",
        )
    } else if !chosen && err.kind() == std::io::ErrorKind::PermissionDenied {
        error.help("check its permissions, or set FETCHLOOM_CACHE to a folder fetchloom may write to, then run the command again")
    } else {
        error.or_help("set FETCHLOOM_CACHE to a folder fetchloom may write to")
    }
}

/// refuses the cache at `root` when a file stands where it or a folder on the way to it must be.
fn blocked(root: &std::path::Path) -> Result<(), Error> {
    match crate::error::file_in_the_way(root) {
        Some(why) => Err(moved_by_variable(
            Error::new(
                Kind::LocalIo,
                format!("could not open the cache at {}: {why}", root.display()),
            ),
            &std::io::Error::from(std::io::ErrorKind::NotADirectory),
            root,
        )),
        None => Ok(()),
    }
}

/// the cache this machine uses, created on first use, without the cache-wide lock.
fn open_unheld() -> Result<Cache, Error> {
    let root = cache_root()?;
    blocked(&root)?;
    if let Some(why) = crate::cache::root_refusal(&root) {
        return Err(Error::new(
            Kind::LocalIo,
            format!("could not open the cache at {}: {why}", root.display()),
        )
        .help("run fetchloom as the cache's owner, as `docker run --user $(id -u):$(id -g)` runs a container as you, or give root a cache of its own with FETCHLOOM_CACHE"));
    }
    let existed = root.is_dir();
    let cache = Cache::open(root.clone()).map_err(|err| {
        let error = Error::io(
            format_args!("could not open the cache at {}", root.display()),
            &err,
        );
        // a cache folder that is there but takes no write is read-only for this account, as an
        // empty shared cache may be. a folder that could not be made is the container case below
        if existed && crate::cache::read_only(&err) {
            return error.help(crate::cache::refused_help(&root));
        }
        moved_by_variable(error, &err, &root)
    })?;
    if cache.lost_tag {
        tell_untagged(&root, true);
    }
    Ok(cache)
}

/// the cache this machine uses, for a dry run. it is read as it is, with no folder or file
/// created, so a missing cache or cache folder stands for an empty one.
fn peek_cache() -> Result<Cache, Error> {
    let root = cache_root()?;
    blocked(&root)?;
    let cache = Cache::unopened(root.clone()).map_err(|err| {
        moved_by_variable(
            Error::io(
                format_args!("could not open the cache at {}", root.display()),
                &err,
            ),
            &err,
            &root,
        )
    })?;
    // a command that only reads, such as status, still warns about what others may change
    if let Some((output, _)) = WAITS.get() {
        tell_exposed(output, cache.root());
    }
    if cache.lost_tag {
        tell_untagged(cache.root(), false);
    }
    Ok(cache)
}

/// warns once per run that the cache at `root` had lost its tag, which a cleaner that deletes
/// files by age takes first. a run that opens the cache to write puts the tag back. a run that
/// only reads it, as status does, keeps the promise to change nothing.
fn tell_untagged(root: &std::path::Path, put_back: bool) {
    let Some((output, _)) = WAITS.get() else {
        return;
    };
    if !output.once("cache untagged") {
        return;
    }
    let root = root.display();
    output.warn(
        Warning::CacheUntagged,
        &if put_back {
            format!(
                "the cache at {root} had lost its tag, CACHEDIR.TAG, which a cleaner deleting old files takes first, so fetchloom put it back"
            )
        } else {
            format!(
                "the cache at {root} has lost its tag, CACHEDIR.TAG, which a cleaner deleting old files takes first; a command that writes to the cache puts it back"
            )
        },
    );
}

/// the cache folder for a command that only frees or checks a cache, such as gc and verify.
/// it is the folder when it holds no cache yet, which the first command that needs one will
/// make there, and none when a cache is there. a missing folder that `FETCHLOOM_CACHE` or the
/// cache setting names is refused, so a mistyped one never answers Ok, and the help names where
/// it was set, since that is where the typo is. an empty folder is answered as `fetchloom cache`
/// answers it, because a lab makes its shared cache folder before anyone syncs.
fn absent_cache(nothing: &str) -> Result<Option<std::path::PathBuf>, Error> {
    let root = cache_root()?;
    // windows says a path through a file is missing, so the file is looked for first
    blocked(&root)?;
    if !crate::cache::absent(&root) {
        return Ok(None);
    }
    if root.is_dir() {
        return Ok(Some(root));
    }
    let chosen = cache_named_by_variable();
    let help = if chosen {
        "FETCHLOOM_CACHE names that folder: check it for a typo"
    } else if SETTINGS_FILE.get().and_then(File::cache).is_some() {
        "the cache setting names that folder: check it for a typo, or change it with `fetchloom settings set cache <folder>`"
    } else {
        return Ok(Some(root));
    };
    Err(Error::new(
        Kind::LocalIo,
        format!(
            "there is no cache at {}, so there is nothing {nothing}",
            root.display()
        ),
    )
    .help(help))
}

/// the cache folder: `FETCHLOOM_CACHE`, else the settings file's `cache`, else the platform's.
fn cache_folder() -> Option<std::path::PathBuf> {
    #[cfg(test)]
    if let Some(folder) = tests::CACHE.with_borrow(Clone::clone) {
        return Some(folder);
    }
    let filed = SETTINGS_FILE.get().and_then(File::cache);
    Cache::locate(&|name| std::env::var_os(name), filed.as_deref())
}

/// the cache folder from [`cache_folder`], or an error when there is none.
fn cache_root() -> Result<std::path::PathBuf, Error> {
    cache_folder().ok_or_else(|| {
        Error::new(Kind::LocalIo, "could not find a folder for the cache")
            .help("set FETCHLOOM_CACHE to a folder fetchloom may write to")
    })
}

/// why fetchloom cannot start in `folder`, which `-C` named. `typed` is the command line the run
/// was given and `windows` says whether this is windows. windows calls a name it refuses invalid,
/// and also calls a working folder whose path passes 258 characters invalid. so a refused
/// character is named there, and a project deeper than that is named with its length.
fn unusable(
    folder: &std::path::Path,
    err: &std::io::Error,
    typed: impl IntoIterator<Item = std::ffi::OsString>,
    windows: bool,
) -> Error {
    let exists = "give -C a folder that exists and that you may open";
    if err.kind() != std::io::ErrorKind::InvalidFilename {
        return Error::new(
            Kind::Usage,
            format!(
                "cannot work in {}: {}",
                crate::shown::mask_query(&folder.display().to_string()),
                crate::error::said_at(err, folder)
            ),
        )
        .help(exists);
    }
    let path = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
    let typed: Vec<std::ffi::OsString> = typed.into_iter().collect();
    if let Some(refused) = typed::refused_in_name(&path).filter(|_| windows) {
        return Error::new(
            Kind::Usage,
            format!(
                "cannot work in {}: windows takes no {refused} in a folder's name",
                crate::shown::mask_query(&path.display().to_string())
            ),
        )
        .help(typed::refused_help(
            refused,
            &folder.to_string_lossy(),
            &typed,
            exists,
        ));
    }
    let length = path.as_os_str().to_string_lossy().chars().count();
    Error::new(
        Kind::Usage,
        format!(
            "cannot work in {}: at {length} characters, its path is too long for a working folder",
            crate::shown::mask_query(&path.display().to_string())
        ),
    )
    .help(match moved_command(typed.into_iter()) {
        Some(command) => {
            format!("move the project to a folder with a shorter path, then run `{command}` there")
        }
        None => {
            "move the project to a folder with a shorter path, then run fetchloom from that folder"
                .to_owned()
        }
    })
}

/// hands the settings that code deep inside a run reads over to it, once the run has read them.
fn share(settings: &Settings) {
    crate::project::lock::set_most_files(settings.most_files.value);
    crate::project::lock::set_room(settings.machine.container_room());
    if settings.machine.container_room().is_some() {
        crate::machine::small_pages();
    }
    sync::disk::set_level(settings.resources.value);
}

/// the folder whose programs a run in `here` never runs. it is the project the run works in,
/// else the repository around it. a repository that is the home folder, or that holds it as a
/// dotfiles repository does, is skipped, because what a person installs under their home, such
/// as in ~/.local/bin, is theirs.
fn untrusted(
    here: &std::path::Path,
    home: Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    if let Some(project) = crate::project::Project::find(here) {
        return Some(project.root);
    }
    let repository = crate::project::Project::repository(here)?;
    let real = |path: &std::path::Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let holds_home = home.is_some_and(|home| real(&home).starts_with(real(repository)));
    (!holds_home).then(|| repository.to_path_buf())
}

pub(crate) fn run() -> ExitCode {
    let started = Instant::now();
    let _ = TYPED.set(std::env::args_os().skip(1).collect());
    let args = match args::read() {
        Ok(args) => args,
        Err(err) => return usage::answer(&err, started),
    };
    let global = args.global;
    let level = level(global.quiet, global.verbose);
    let var = |name: &str| std::env::var_os(name);
    let style = Style::detect(global.color);
    let logs = logs::start(level, style.color, &var);
    let output = Output::new(style, level, global.json, logs.on_stderr())
        .without_hints(crate::machine::is_on(&var, "FETCHLOOM_NO_HINTS"))
        .with_progress(global.progress)
        .fitted(crate::output::story_columns())
        .started_at(started);
    let mut context = Context::new(output);
    if let Some(refused) = &logs.refused {
        context.output.warn(Warning::TraceUnwritable, refused);
    }
    context.yes = global.yes;
    context.projectless = matches!(args.command, Some(args::Command::Get(_)));
    context.speeds = net::speeds::Speeds::at(crate::machine::state_folder(&var));
    if args.version {
        let mut text = format!("fetchloom {}", env!("CARGO_PKG_VERSION"));
        // what a bug report needs: which build, on which system
        if level >= Level::Verbose {
            let dot = context.output.dot();
            let _ = write!(
                text,
                "\n{} {} {dot} commit {} {dot} cache {}",
                std::env::consts::OS,
                std::env::consts::ARCH,
                commit().unwrap_or("unknown, built outside git"),
                // a broken settings file is reported by the commands that use it, not by --version
                Cache::locate(
                    &var,
                    settings_file(global.no_config, &var)
                        .ok()
                        .and_then(|file| file.cache())
                        .as_deref()
                )
                .map_or_else(|| "unknown".to_owned(), |root| root.display().to_string())
            );
        }
        return about(&context, "", &text, started);
    }
    if let Some(args::Command::Help(asked)) = &args.command {
        return help::show(&context, &asked.topic, started);
    }
    // a shell profile loads the script on every start, so no setting that fetchloom reads for its
    // work may stop it
    if let Some(args::Command::Completions(asked)) = &args.command {
        return completions::print(&context, asked, started);
    }
    let name = args.command.as_ref().map(args::Command::name);
    let _command = tracing::debug_span!("command", name).entered();
    if let Some(folder) = &global.directory {
        if let Err(err) = std::env::set_current_dir(folder) {
            let error = unusable(folder, &err, std::env::args_os().skip(1), cfg!(windows));
            return finish::<()>(&context, name, Err(error), started);
        }
        // the folder as the system names it, so a pasted command works from any folder
        let worked_in = std::env::current_dir().unwrap_or_else(|_| folder.clone());
        crate::suggested::set_directory(crate::suggested::shell_folder_path(&worked_in));
    }
    // no command ever runs a program that the project holds
    if let Ok(here) = std::env::current_dir()
        && let Some(folder) = untrusted(&here, crate::machine::home(&crate::machine::env))
    {
        crate::machine::distrust(folder);
    }
    match Threads::read(&var) {
        Ok(threads) => context.threads = threads,
        Err(error) => return finish::<()>(&context, name, Err(error), started),
    }
    let Some(command) = args.command else {
        return execute(context, None, started);
    };
    settings::warn_misnamed(&context.output, std::env::vars_os().map(|(name, _)| name));
    settings::warn_unread(&context.output, &var);
    // set and unset read the settings file themselves, so a file that would stop other commands
    // can still be fixed with them
    if let args::Command::Settings(args::Settings {
        action: Some(action),
    }) = &command
    {
        let outcome = settings::change(&context, action, global.no_config, &var);
        return finish(&context, name, outcome, started);
    }
    if let Err(error) = read_switches(&mut context, global.offline, &var) {
        return finish::<()>(&context, name, Err(error), started);
    }
    let file = match settings_file(global.no_config, &var) {
        Ok(file) => file,
        Err(error) => return finish::<()>(&context, name, Err(bypassable(error, &var)), started),
    };
    let _ = SETTINGS_FILE.set(file.clone());
    match Settings::read(&var, file, Machine::read()) {
        Ok(settings) => context.take_settings(settings),
        Err(error) => return finish::<()>(&context, name, Err(bypassable(error, &var)), started),
    }
    if let Err(error) = read_mirrors(&mut context, &global.mirror, &var) {
        return finish::<()>(&context, name, Err(error), started);
    }
    execute(context, Some(command), started)
}

/// reads the mirror of huggingface.co that `HF_ENDPOINT` names, then the mirrors `given` and the
/// settings name. mirror-only mode counts the huggingface mirror among them.
fn read_mirrors(
    context: &mut Context,
    given: &[String],
    var: crate::machine::Var<'_>,
) -> Result<(), Error> {
    context.hf_endpoint = net::Endpoint::read(var)?;
    let mirrors = fetch::mirrors::read(given, &context.settings, context.hf_endpoint.as_ref())?;
    context.mirrors = fetch::mirrors::Mirrored::new(mirrors);
    Ok(())
}

fn execute(context: Context, command: Option<args::Command>, started: Instant) -> ExitCode {
    crate::threads::remember_processors();
    crate::place::remember_synced();
    // a run kept to one thread, or lean, keeps each hash's reads on its own thread, as the md5
    // lanes do
    if context.threads.limit(context.settings.hash_workers()) > 1 {
        crate::digest::read_ahead();
    }
    let name = command.as_ref().map(args::Command::name);
    if let Some(error) = context.settings.machine.too_few_open_files() {
        return finish::<()>(&context, name, Err(error), started);
    }
    let context = Arc::new(context);
    let runtime = match command_runtime(&context) {
        Ok(runtime) => runtime,
        Err(error) => return finish::<()>(&context, name, Err(error), started),
    };
    let entered = runtime.enter();
    let _ = WAITS.set((Arc::clone(&context.output), Arc::clone(&context.stop)));
    end_at_a_stall(&context, name, started);
    let mut outcome = match command.clone() {
        Some(command) => dispatch(&context, command, started),
        None => alone(&context, started),
    };
    if outcome == ExitCode::SUCCESS && command.as_ref().is_some_and(reminds) {
        cache::remind(&context);
    }
    if let Some(refusal) = context.refusal() {
        let offered = match (&refusal.error.need, command) {
            (Some(need), Some(command)) => {
                let lead = (!refusal.told).then_some(&refusal.error);
                Some((
                    block_on(&context, auth::offer(&context, need, lead)),
                    command,
                ))
            }
            _ => None,
        };
        match offered {
            Some((Ok(true), command)) => {
                outcome = dispatch(&context, command, Instant::now());
                // after signing in, the command is not offered a sign-in again. a key kept out of
                // files, which `fetchloom auth` cannot show, is the one this refusal came with
                if let Some(again) = context.refusal().filter(|again| !again.told) {
                    let error = with_key(again.error, "the key you signed in with", None);
                    context.output.error(&error);
                    outcome = ExitCode::from(error.kind.exit_code());
                }
            }
            Some((Ok(false), _)) => {}
            Some((Err(error), _)) => {
                let error = stop_named(error, context.output.stopped_by());
                context.output.error(&error);
                // a stop at the offer exits as every stop does. a no keeps the refusal's own code
                if error.kind == Kind::Interrupted {
                    outcome = ExitCode::from(error.kind.exit_code());
                }
            }
            None if refusal.told => {}
            None => context.output.error(&refusal.error),
        }
    }
    context.speeds.save();
    drop(entered);
    end_runtime(runtime, EXIT_WAIT);
    outcome
}

/// ends the run, with its error printed like any other, once windows never finishes giving a
/// file its name. no kill ends the thread stuck in that call, so the run cannot wait for it.
fn end_at_a_stall(context: &Arc<Context>, name: Option<&'static str>, started: Instant) {
    let context = Arc::clone(context);
    crate::volume::stall::when_stalled(move |error| {
        context.output.abandon();
        let code = error.kind.exit_code();
        let _ = finish::<()>(&context, name, Err(error), started);
        std::process::exit(i32::from(code));
    });
}

/// ends `runtime`. on windows it waits at most `wait` for the runtime's threads. returning from
/// main ends them wherever they are, and a thread ended while holding a lock that `-vv` logging
/// takes once hung the run.
fn end_runtime(runtime: tokio::runtime::Runtime, wait: Duration) {
    if cfg!(windows) {
        runtime.shutdown_timeout(wait);
    } else {
        runtime.shutdown_background();
    }
}

/// fetchloom's commands and options as clap defines them, for tests that walk every one.
#[cfg(test)]
pub(crate) fn definition() -> clap::Command {
    <args::Args as clap::CommandFactory>::command()
}

/// what fetchloom does, plus the welcome. the manual page describes the program with it.
#[cfg(test)]
pub(crate) fn description() -> String {
    format!("{}\n\n{}", args::ABOUT, args::WELCOME)
}

/// commands after which the cache may remind a person of what no project needs. they change what
/// projects need, but a dry run changes nothing.
fn reminds(command: &args::Command) -> bool {
    match command {
        args::Command::Add(args) => !args.dry.dry_run,
        args::Command::Remove(args) => !args.dry.dry_run,
        args::Command::Exclude(args) => !args.dry.dry_run,
        args::Command::Drop(args) => !args.dry.dry_run,
        args::Command::Sync(args) => !args.dry.dry_run,
        args::Command::Get(_) => true,
        _ => false,
    }
}

/// whether `command` moves, hashes or places data, so `-v` starts it by printing what it spends.
fn spends(command: &args::Command) -> bool {
    matches!(
        command,
        args::Command::Add(_)
            | args::Command::Remove(_)
            | args::Command::Exclude(_)
            | args::Command::Drop(_)
            | args::Command::Sync(_)
            | args::Command::Lock(_)
            | args::Command::Status(_)
            | args::Command::Audit(_)
            | args::Command::Path(_)
            | args::Command::Push(_)
            | args::Command::Get(_)
            | args::Command::Cache(args::Cache {
                action: Some(args::CacheAction::Verify),
            })
    )
}

#[expect(clippy::too_many_lines, reason = "an arm for each command")]
fn dispatch(context: &Arc<Context>, command: args::Command, started: Instant) -> ExitCode {
    let name = Some(command.name());
    if command.locked() {
        context.output.leave_lock();
    }
    if spends(&command) {
        settings::tell_spending(context);
    }
    match command {
        args::Command::Add(args) => {
            let outcome = block_on(context, add::add(context, args));
            finish(context, name, outcome, started)
        }
        args::Command::Remove(args) => {
            let outcome = block_on(context, remove::remove(context, args));
            finish(context, name, outcome, started)
        }
        args::Command::Exclude(args) => {
            let outcome = block_on(context, exclude::run(context, args));
            finish(context, name, outcome, started)
        }
        args::Command::Drop(args) => {
            let outcome = block_on(context, drop::run(context, args));
            finish(context, name, outcome, started)
        }
        args::Command::Sync(args) => {
            let outcome = block_on(context, project::sync(context, args));
            finish(context, name, outcome, started)
        }
        args::Command::Lock(args) => {
            let outcome = block_on(context, project::lock(context, args));
            finish(context, name, outcome, started)
        }
        args::Command::Status(args) => {
            let outcome = blocking(context, Effect::Reads, move |context| {
                status::run(context, args.verify, args.check)
            });
            finish(context, name, outcome, started)
        }
        args::Command::Audit(args) => {
            let outcome = block_on(context, audit::run(context, args));
            finish(context, name, outcome, started)
        }
        args::Command::Path(args) => {
            let outcome = block_on(context, path::path(context, args));
            finish(context, name, outcome, started)
        }
        args::Command::Cache(args::Cache { action: None }) => {
            let outcome = cache::info(context);
            finish(context, name, outcome, started)
        }
        args::Command::List(args) => {
            let outcome = blocking(context, Effect::Reads, move |context| {
                list::run(context, args.name.as_deref())
            });
            finish(context, name, outcome, started)
        }
        args::Command::Diff(args) => finish(context, name, diff::run(context, args), started),
        args::Command::Export(args) => {
            // with -o, export writes a file, and with --force moves the one there aside first
            let effect = if args.output.is_some() {
                Effect::Writes
            } else {
                Effect::Reads
            };
            let outcome = blocking(context, effect, move |context| export::run(context, &args));
            finish(context, name, outcome, started)
        }
        args::Command::Push(args) => {
            let outcome = blocking(context, Effect::Writes, move |context| {
                push::run(context, &args)
            });
            finish(context, name, outcome, started)
        }
        args::Command::Cache(args::Cache {
            action: Some(args::CacheAction::Gc(gc)),
        }) => {
            let outcome = cache::gc(context, gc.now, gc.dry.dry_run);
            finish(context, name, outcome, started)
        }
        args::Command::Cache(args::Cache {
            action: Some(args::CacheAction::Verify),
        }) => {
            let outcome = cache::verify(context);
            finish(context, name, outcome, started)
        }
        args::Command::Settings(_) => {
            let outcome = Ok(settings::run(context));
            finish(context, name, outcome, started)
        }
        args::Command::Get(args) => {
            let outcome = block_on(context, get::run(context, args));
            finish(context, name, outcome, started)
        }
        args::Command::Search(args) => {
            let outcome = block_on(context, search::run(context, &args));
            finish(context, name, outcome, started)
        }
        args::Command::Auth(args) => {
            let outcome = block_on(context, auth::run(context, args));
            finish(context, name, outcome, started)
        }
        args::Command::Completions(asked) => completions::print(context, &asked, started),
        args::Command::Help(asked) => help::show(context, &asked.topic, started),
    }
}

/// what `--version` and `fetchloom` alone report in `--json`.
#[derive(Serialize)]
struct About {
    version: &'static str,
    commit: Option<&'static str>,
}

/// the commit this build of fetchloom came from, as build.rs found it, or none for a build
/// outside git.
fn commit() -> Option<&'static str> {
    option_env!("FETCHLOOM_COMMIT").filter(|commit| !commit.is_empty())
}

/// prints `text` for a person, after `banner`, or the version in the document `--json` asked for.
fn about(context: &Context, banner: &str, text: &str, started: Instant) -> ExitCode {
    context.output.answer(&format!(
        "{banner}{}",
        crate::output::help_text(text, Style::stdout_color(args::color()))
    ));
    let about = About {
        version: env!("CARGO_PKG_VERSION"),
        commit: commit(),
    };
    finish(context, None, Ok(about), started)
}

/// `fetchloom` alone: a short status inside a project, and the welcome outside one.
fn alone(context: &Arc<Context>, started: Instant) -> ExitCode {
    if let Ok(project) = project::find(context) {
        let outcome = blocking(context, Effect::Reads, move |context| {
            status::brief(context, &project)
        });
        return finish(context, Some("status"), outcome, started);
    }
    let version = env!("CARGO_PKG_VERSION");
    let plain = format!(
        "fetchloom {version}\n{}\n\n{}",
        args::PURPOSE,
        args::WELCOME
    );
    let Some(width) = context.output.answer_width() else {
        return about(context, "", &plain, started);
    };
    let pinned = crate::output::pinned_title(
        version,
        args::PURPOSE,
        width,
        Style::stdout_color(args::color()),
        context.output.draws_unicode(),
    );
    let below = crate::output::wrap_help(args::WELCOME, width, true);
    let rows = usize::from(console::Term::stdout().size().0);
    if pinned.is_empty() || pinned.lines().count() + below.lines().count() >= rows {
        return about(
            context,
            "",
            &crate::output::wrap_help(&plain, width, true),
            started,
        );
    }
    about(context, &pinned, &below, started)
}

/// asks before a download that is large past `above`, or that the cache's disk may lack room
/// for. `size` is the download's size, about as large as a listing rounds it, and `room` is the
/// cache folder with the bytes needed on its disk. `yes` answers the question, and with no
/// terminal the run stops and names the flag. it returns true when a person said yes to going on
/// without room, which also covers the size.
fn confirm(
    output: &Output,
    yes: bool,
    above: u64,
    what: &str,
    size: crate::net::estimate::Size,
    room: Option<(&std::path::Path, u64)>,
) -> Result<bool, Error> {
    confirm_doing(
        output,
        yes,
        above,
        what,
        size,
        room,
        (&format!("downloading {what}"), false),
    )
}

/// [`confirm`], with `doing` naming what needs the room, such as downloading or unpacking, and
/// whether that room counts archives' files, as [`ask_room`] takes them.
fn confirm_doing(
    output: &Output,
    yes: bool,
    above: u64,
    what: &str,
    size: crate::net::estimate::Size,
    room: Option<(&std::path::Path, u64)>,
    (doing, unpacks): (&str, bool),
) -> Result<bool, Error> {
    if let Some((cache, needed)) = room
        && !yes
    {
        let free = crate::space::free(cache);
        if crate::space::short(needed, free).is_some() {
            ask_room(
                output,
                doing,
                (needed, unpacks),
                free.unwrap_or_default(),
                cache,
            )?;
            return Ok(true);
        }
    }
    if size.bytes() <= above {
        return Ok(false);
    }
    ask(output, yes, what, &size.words(), above).map(|()| false)
}

/// asks whether to go on with `doing`, which needs `needed` bytes on the disk holding `cache`.
/// the disk has `free` bytes. a disk that compresses can hold more than it reports, so a person
/// may say yes. `unpacks` says `needed` counts archives' files as no larger than the archives,
/// which the question then says.
fn ask_room(
    output: &Output,
    doing: &str,
    (needed, unpacks): (u64, bool),
    free: u64,
    cache: &std::path::Path,
) -> Result<(), Error> {
    ask_room_noting(
        output,
        doing,
        (needed, free),
        &format!("the cache at {}", units::path(cache)),
        "free space on that disk, or set FETCHLOOM_CACHE to a folder on a bigger one, then run the same command again. add --yes to go on anyway, as on a disk that compresses what it stores",
        unpacks.then_some(crate::space::UNPACKED_UNKNOWN),
    )
}

/// [`ask_room`] on the disk holding `place`, a phrase such as `the cache at ~/.cache/fetchloom`.
/// `help` is what a run that no one can answer says.
fn ask_room_on(
    output: &Output,
    doing: &str,
    room: (u64, u64),
    place: &str,
    help: &str,
) -> Result<(), Error> {
    ask_room_noting(output, doing, room, place, help, None)
}

/// [`ask_room_on`], saying `note` after the shortage.
fn ask_room_noting(
    output: &Output,
    doing: &str,
    (needed, free): (u64, u64),
    place: &str,
    help: &str,
    note: Option<&str>,
) -> Result<(), Error> {
    let cancel = format!("{doing} ({})", units::size(needed));
    let shortage = shortage(doing, (needed, free), place);
    let asked = match note {
        Some(note) => format!("{shortage}. {note}. go on anyway?"),
        None => format!("{shortage}. go on anyway?"),
    };
    match output
        .confirm(&asked)
        .map_err(|error| error.cancelling(&cancel))?
    {
        Some(true) => Ok(()),
        Some(false) => {
            Err(Error::new(Kind::Unconfirmed, format!("did not start {doing}")).cancelled(cancel))
        }
        None => {
            let error = Error::new(Kind::Unconfirmed, shortage).help(help.to_owned());
            Err(match note {
                Some(note) => error.detail(note),
                None => error,
            })
        }
    }
}

/// what `doing` needs on the disk holding `place` and what it has free, in words.
fn shortage(doing: &str, (needed, free): (u64, u64), place: &str) -> String {
    let needs = units::size(needed);
    let mut has = units::size(free);
    // sizes that round to the same text would read as a contradiction, so the gap is given instead
    if has == needs {
        has = format!(
            "{} less than that",
            units::size(needed.saturating_sub(free))
        );
    }
    format!("{doing} needs at least {needs} on the disk holding {place}, which has {has} free")
}

/// warns, for a run told `--yes`, that `doing` may lack room on the disk holding `place`. free
/// space is only an estimate on network disks and under quotas, so the run goes on.
fn warn_short(output: &Output, doing: &str, room: (u64, u64), place: &str) {
    output.warn(Warning::SpaceShort, &shortage(doing, room, place));
}

/// asks whether to download `what`, which needs `size`, when it is past `above` (the `ask_above`
/// setting). it answers like [`confirm`].
fn ask(output: &Output, yes: bool, what: &str, size: &str, above: u64) -> Result<(), Error> {
    if yes {
        return Ok(());
    }
    let cancel = format!("the download of {what} ({size})");
    match output
        .confirm(&format!("download {what} ({size})?"))
        .map_err(|error| error.cancelling(&cancel))?
    {
        Some(true) => Ok(()),
        Some(false) => {
            Err(Error::new(Kind::Unconfirmed, format!("did not download {what}")).cancelled(cancel))
        }
        None => Err(Error::new(
            Kind::Unconfirmed,
            format!("downloading {what} needs {size}, and fetchloom cannot ask you here"),
        )
        .help(format!(
            "fetchloom asks before a download over {}, its ask_above setting: add --yes to download it without being asked",
            units::size(above)
        ))),
    }
}

/// the runtime for a command, with ctrl-c and SIGTERM, or on windows ctrl-break and closing the
/// console window, handled before any work starts.
fn command_runtime(context: &Arc<Context>) -> Result<tokio::runtime::Runtime, Error> {
    let workers = crate::threads::available_parallelism().map_or(2, |n| n.get().min(4));
    let runtime = crate::threads::start_runtime(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(context.threads.limit(workers))
            .enable_all()
            .build()
    })
    .map_err(|err| Error::io("could not start", &err))?;
    let mut signal = Box::pin(tokio::signal::ctrl_c());
    // polling once installs the OS signal listener before a synchronous scan can occupy this thread
    let already_stopped = runtime
        .block_on(std::future::poll_fn(|cx| {
            std::task::Poll::Ready(match signal.as_mut().poll(cx) {
                std::task::Poll::Pending => Ok(false),
                std::task::Poll::Ready(result) => result.map(|()| true),
            })
        }))
        .map_err(|err| Error::io("could not listen for ctrl-c", &err))?;
    if already_stopped {
        context.stop.ask();
    }
    let late = Arc::clone(&context.output);
    context.stop.on_late(move || late.finishing());
    let (heard, interrupted) = tokio::sync::mpsc::unbounded_channel();
    #[cfg(unix)]
    listen_for_terminate(&runtime, heard.clone());
    #[cfg(windows)]
    listen_for_console_stops(&runtime, &heard);
    runtime.spawn(pass_on_ctrl_c(signal, already_stopped, heard));
    let stopping = Arc::clone(context);
    let quitting = Arc::clone(context);
    runtime.spawn(interrupts(
        interrupted,
        move |interrupt| {
            heard_first(&stopping.stop, &stopping.output, interrupt);
        },
        move || {
            quitting.output.quit();
            quitting.stop.quitting();
            std::process::exit(130);
        },
    ));
    Ok(runtime)
}

/// passes each ctrl-c on to `heard`. the first one is awaited through `first`, which started
/// listening before the work did, or counts at once when it came `already`. each later ctrl-c
/// follows.
async fn pass_on_ctrl_c(
    first: impl Future<Output = std::io::Result<()>>,
    already: bool,
    heard: tokio::sync::mpsc::UnboundedSender<Interrupt>,
) {
    if already || first.await.is_ok() {
        while heard.send(Interrupt::CtrlC).is_ok() && tokio::signal::ctrl_c().await.is_ok() {}
    }
}

/// passes each SIGTERM on to `heard`. a scheduler sends one to end a job. tokio keeps the handler
/// for the rest of the process, so a SIGTERM stops the work as a ctrl-c does.
#[cfg(unix)]
fn listen_for_terminate(
    runtime: &tokio::runtime::Runtime,
    heard: tokio::sync::mpsc::UnboundedSender<Interrupt>,
) {
    use tokio::signal::unix::{SignalKind, signal};
    let _entered = runtime.enter();
    match signal(SignalKind::terminate()) {
        Ok(mut terminate) => {
            runtime.spawn(async move {
                while terminate.recv().await.is_some() && heard.send(Interrupt::Terminate).is_ok() {
                }
            });
        }
        Err(err) => tracing::debug!(%err, "could not listen for SIGTERM"),
    }
}

/// passes each ctrl-break and each closing of the console window on to `heard`, as ctrl-c goes.
/// without a listener windows ends the run at once, with no line and no `--json` document. a
/// closing window allows about five seconds, which tokio holds the close handler for.
#[cfg(windows)]
fn listen_for_console_stops(
    runtime: &tokio::runtime::Runtime,
    heard: &tokio::sync::mpsc::UnboundedSender<Interrupt>,
) {
    use tokio::signal::windows::{ctrl_break, ctrl_close};
    let _entered = runtime.enter();
    match ctrl_break() {
        Ok(mut stop) => {
            let heard = heard.clone();
            runtime.spawn(async move {
                while stop.recv().await.is_some() && heard.send(Interrupt::CtrlC).is_ok() {}
            });
        }
        Err(err) => tracing::debug!(%err, "could not listen for ctrl-break"),
    }
    match ctrl_close() {
        Ok(mut stop) => {
            let heard = heard.clone();
            runtime.spawn(async move {
                while stop.recv().await.is_some() && heard.send(Interrupt::CtrlC).is_ok() {}
            });
        }
        Err(err) => tracing::debug!(%err, "could not listen for closing the console window"),
    }
}

/// what a first ctrl-c does, as [`Stop::hear`] decides. `tell` runs only after that, so the work
/// sees the stop by the time `Stopping` shows.
fn first_ctrl_c(stop: &Stop, tell: impl FnOnce(Heard)) -> Heard {
    let heard = stop.hear();
    tell(heard);
    heard
}

/// handles a first `interrupt`. `output` says so in words that name a second one, and every
/// other line waits, so no line from the stopping work comes before `Stopping`.
fn heard_first(stop: &Stop, output: &Output, interrupt: Interrupt) -> Heard {
    output.interrupted_by(interrupt);
    let mut alone = output.alone();
    first_ctrl_c(stop, |heard| match heard {
        Heard::Stop => alone.stopping(),
        Heard::Started => alone.finishing(),
        Heard::Downloaded(count) => alone.finishing_downloads(count),
    })
}

/// what ctrl-c and SIGTERM do. at the first interrupt `heard`, `stopping` asks the work to wind
/// down and says which interrupt it was. at the next one of either, `quitting` ends the run now.
async fn interrupts(
    mut heard: tokio::sync::mpsc::UnboundedReceiver<Interrupt>,
    stopping: impl FnOnce(Interrupt),
    quitting: impl FnOnce(),
) {
    if let Some(first) = heard.recv().await {
        stopping(first);
        if heard.recv().await.is_some() {
            quitting();
        }
    }
}

fn block_on<T>(
    context: &Context,
    command: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    let runtime = tokio::runtime::Handle::try_current()
        .map_err(|err| Error::new(Kind::LocalIo, format!("cannot run the command: {err}")))?;
    let outcome = runtime.block_on(command);
    // a command that was stopped has already said what it left behind
    if outcome
        .as_ref()
        .is_err_and(|error| error.kind == Kind::Interrupted)
    {
        return outcome;
    }
    // work that a stop cut short ends as stopped, even if it ended well, unless the command marked
    // it as finishing. a stop asked between its last look for one and that mark leaves the work
    // done
    context.stop.check_unfinished()?;
    outcome
}

/// what a command on a blocking thread does to files. it decides what a stop does to the command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
    /// only reads, so a stop returns at once and leaves the scan to end with the process.
    Reads,
    /// writes, so a stop waits for the work to see it and remove what it started. a second
    /// ctrl-c still ends the run at once.
    Writes,
}

fn blocking<T: Send + 'static>(
    context: &Arc<Context>,
    effect: Effect,
    command: impl FnOnce(&Context) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    block_on(context, on_its_thread(context, effect, command))
}

/// runs `command` on a thread that may block, where a stop does what `effect` says.
async fn on_its_thread<T: Send + 'static>(
    context: &Arc<Context>,
    effect: Effect,
    command: impl FnOnce(&Context) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let owned = Arc::clone(context);
    let task = tokio::task::spawn_blocking(move || command(&owned));
    match effect {
        Effect::Writes => ended(task.await),
        Effect::Reads => tokio::select! {
            biased;
            () = context.stop.asked() => Err(Stop::stopped()),
            outcome = task => ended(outcome),
        },
    }
}

/// what a command on its own thread returned, or an error saying why it ended without returning.
fn ended<T>(outcome: Result<Result<T, Error>, tokio::task::JoinError>) -> Result<T, Error> {
    outcome.map_err(|err| {
        Error::new(
            Kind::LocalIo,
            format!("could not finish the command: {err}"),
        )
    })?
}

/// prints how the run ended and turns it into an exit code.
fn finish<T: Serialize>(
    context: &Context,
    command: Option<&str>,
    outcome: Result<T, Error>,
    started: Instant,
) -> ExitCode {
    let elapsed = started.elapsed();
    let counts = context.work.counts();
    let outcome = outcome.map_err(|error| match command_line(std::env::args_os().skip(1)) {
        Some(line) => error.naming(&line),
        None => error,
    });
    let outcome = outcome
        .map_err(|error| stop_named(error, context.output.stopped_by()))
        .map_err(|error| with_key_here(error, &crate::machine::env));
    if outcome.is_ok() {
        project::remind_lists(context);
    }
    let printed = context
        .output
        .document(command, outcome.as_ref(), counts, elapsed, judged);
    let outcome = outcome.and_then(|result| printed.map(|()| result));
    if outcome.is_ok() {
        context.output.retell();
    }
    if let Err(error) = &outcome {
        // a person who can answer the sign-in offer reads it first. `-q` prints the error above
        // it, as it would without the offer
        let offered = error.need.is_some() && context.output.can_ask();
        let told = !offered || !context.output.shows_items();
        if told {
            context.output.error(error);
        }
        if offered {
            *context
                .needed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Refusal {
                error: error.clone(),
                told,
            });
        }
    }
    // a run that did no work, such as `--version`, has no counters worth a line
    if command.is_some() || counts != crate::work::Counts::default() {
        context.output.summary(counts, elapsed);
    }
    match outcome {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => ExitCode::from(error.kind.exit_code()),
    }
}

/// `error`, with a stop that a SIGTERM caused named as such instead of as a person's request, as
/// in `stopped by a SIGTERM while talking to zenodo.org`. any other error stays as it is.
fn stop_named(mut error: Error, by: Option<Interrupt>) -> Error {
    // a SIGTERM at a question ends it though no person chose to cancel, so the message says so
    if error.kind == Kind::Interrupted
        && by == Some(Interrupt::Terminate)
        && let Some(what) = error.cancelled.take()
    {
        error.message = format!("stopped by a SIGTERM, which cancelled {what}");
        return error;
    }
    if error.kind == Kind::Interrupted
        && by == Some(Interrupt::Terminate)
        && let Some(rest) = error
            .message
            .strip_prefix("stopped at your request")
            .or_else(|| error.message.strip_prefix("stopped"))
    {
        error.message = format!("stopped by a SIGTERM{rest}");
    }
    error
}

/// `error`, when it is a refusal that signing in could lift and `var` already gives a key for its
/// account. signing in is no remedy then, so [`with_key`] says to check that key. any other error
/// stays as it is.
fn with_key_here(error: Error, var: crate::machine::Var<'_>) -> Error {
    let Some(need) = error.need.as_deref() else {
        return error;
    };
    let account = &need.account;
    let Some(found) = account.find(var).filter(|found| account.sendable(found)) else {
        return error;
    };
    let named = found.origin.named();
    // a detail that already names the key, such as one saying it went with the request, is enough
    let key = if error.details.iter().any(|line| line.starts_with(&named)) {
        "the key".to_owned()
    } else {
        named
    };
    let check = format!(
        "`{}` shows where it comes from and whose it is",
        crate::suggested::anywhere("auth")
    );
    with_key(error, &key, Some(&check))
}

/// `error`, a refusal that signing in could lift, when it was refused with `key`. its help says
/// the key was refused or has no access, then gives `check`. only a need for terms to accept
/// stays. a key was sent, so the kind becomes `auth.required` even where a source that hides the
/// names it does not know answered the same way.
fn with_key(mut error: Error, key: &str, check: Option<&str>) -> Error {
    let Some(need) = error.need.as_deref() else {
        return error;
    };
    error.kind = Kind::AuthRequired;
    let check = check.map_or_else(String::new, |check| format!(": {check}"));
    let help = match (&need.maybe_missing, &need.terms) {
        (Some(page), _) => {
            format!("check the name at {page}. if it is right, {key} has no access to it{check}")
        }
        (None, Some(terms)) => {
            format!("accept the terms at {terms} with the account {key} belongs to{check}")
        }
        (None, None) => format!("{key} was refused, or has no access to it{check}"),
    };
    if need.terms.is_none() {
        error.need = None;
    }
    error.help(help)
}

/// how much output `-q` and `-v` ask for.
fn level(quiet: bool, verbose: u8) -> Level {
    match (quiet, verbose) {
        (true, _) => Level::Quiet,
        (false, 0) => Level::Normal,
        (false, 1) => Level::Verbose,
        (false, _) => Level::Debug,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// the cache a unit test's commands open, set by the test. no test reaches the cache of
        /// the machine running it, which other runs hold and which would list the test's project.
        pub(super) static CACHE: std::cell::RefCell<Option<std::path::PathBuf>> =
            const { std::cell::RefCell::new(None) };
    }

    /// a context whose output says nothing but its `--json` document, when `json`.
    fn quiet(json: bool) -> Context {
        Context::new(Output::new(
            crate::output::Style {
                color: false,
                unicode: false,
                interactive: false,
                watched: false,
                links: false,
                accessible: false,
            },
            Level::Quiet,
            json,
            false,
        ))
    }

    /// a disk short by less than the sizes' last digit says by how much, so a refusal never reads
    /// "needs at least 4.0 GiB ... which has 4.0 GiB free". a disk short by more names its free
    /// size.
    #[test]
    fn a_shortage_the_sizes_round_away_names_the_gap() {
        let place = "the data folder at R:\\p\\data";
        assert_eq!(
            shortage("this add", (4 << 30, (4 << 30) - (256 << 10)), place),
            "this add needs at least 4.0 GiB on the disk holding the data folder at R:\\p\\data, which has 256.0 KiB less than that free"
        );
        assert_eq!(
            shortage("this add", (3 << 30, 1 << 30), place),
            "this add needs at least 3.0 GiB on the disk holding the data folder at R:\\p\\data, which has 1.0 GiB free"
        );
    }

    /// a rate the settings give becomes the one byte budget the run's networks share.
    #[test]
    fn the_settings_rate_is_the_runs_cap() {
        let mut context = quiet(false);
        assert!(context.rate.is_none());
        let mut settings = Settings::defaults(Machine::default());
        settings.rate = crate::settings::Set {
            value: Some(500 << 10),
            origin: crate::settings::Origin::File,
        };
        context.take_settings(settings);
        assert!(context.rate.is_some());
    }

    /// windows calls a working folder whose name holds a character it refuses invalid, as it does
    /// a path that is too long. so the error names the character. a `"` left by a backslash before
    /// a closing quote is told as that slip, with the words it took and the line meant. only a
    /// name with none of these is too long.
    #[test]
    fn a_folder_windows_refuses_names_its_character_not_its_length() {
        let invalid = std::io::Error::from(std::io::ErrorKind::InvalidFilename);
        let typed = |folder: &str| {
            ["--json", "-C", folder]
                .into_iter()
                .map(std::ffi::OsString::from)
                .collect::<Vec<_>>()
        };
        let root = std::path::absolute("/").unwrap();
        let slipped = root.join("lab").join("renamed proj\" status");
        let error = unusable(&slipped, &invalid, typed(&slipped.to_string_lossy()), true);
        assert_eq!(
            error.message,
            format!(
                "cannot work in {}: windows takes no \" in a folder's name",
                slipped.display()
            )
        );
        let meant = format!(
            "fetchloom --json -C {} status",
            crate::suggested::shell_word(&root.join("lab").join("renamed proj").to_string_lossy())
        );
        assert_eq!(
            error.help.as_deref(),
            Some(
                format!(
                    "a backslash right before a closing quote, as in \"C:\\my data\\\", keeps the quote in the path, with the words after it: did you mean `{meant}`?"
                )
                .as_str()
            )
        );
        let starred = root.join("lab").join("a*b");
        let error = unusable(&starred, &invalid, typed(&starred.to_string_lossy()), true);
        assert_eq!(
            error.message,
            format!(
                "cannot work in {}: windows takes no * in a folder's name",
                starred.display()
            )
        );
        assert_eq!(
            error.help.as_deref(),
            Some("give -C a folder that exists and that you may open")
        );
        // a name too long elsewhere may hold what windows refuses
        let deep = root
            .join("lab")
            .join(format!("2026-11-16T08:43:{}", "x".repeat(300)));
        for windows in [false, true] {
            let error = unusable(&deep, &invalid, typed(&deep.to_string_lossy()), windows);
            assert_eq!(
                error
                    .message
                    .ends_with("its path is too long for a working folder"),
                !windows,
                "{}",
                error.message
            );
        }
    }

    /// a stop asked after the command marked its work finished leaves it finished, and one asked
    /// before ends it as stopped.
    #[test]
    fn a_stop_after_a_command_finished_its_work_leaves_it_finished() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = runtime.enter();
        let finished = quiet(false);
        let outcome = block_on(&finished, async {
            finished.stop.finish();
            finished.stop.ask();
            Ok(())
        });
        assert!(outcome.is_ok());
        let unfinished = quiet(false);
        let outcome = block_on(&unfinished, async {
            unfinished.stop.ask();
            Ok(())
        });
        assert_eq!(outcome.unwrap_err().kind, Kind::Interrupted);
    }

    #[cfg(windows)]
    #[test]
    fn ending_the_runtime_waits_until_its_threads_have_exited() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static EXITED: AtomicUsize = AtomicUsize::new(0);
        struct Exiting;
        impl Drop for Exiting {
            fn drop(&mut self) {
                // a thread still in here when the process ends is what windows cuts short
                std::thread::sleep(Duration::from_millis(20));
                EXITED.fetch_add(1, Ordering::SeqCst);
            }
        }
        thread_local! {
            static EXITING: Exiting = const { Exiting };
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            tokio::spawn(async { EXITING.with(|_| ()) }).await.unwrap();
            tokio::task::spawn_blocking(|| EXITING.with(|_| ()))
                .await
                .unwrap();
        });
        end_runtime(runtime, Duration::from_secs(60));
        assert_eq!(
            EXITED.load(Ordering::SeqCst),
            2,
            "the run ended while a runtime thread was still exiting"
        );
    }

    /// waiting for runtime threads cost commands such as `path` most of a millisecond.
    #[cfg(not(windows))]
    #[test]
    fn the_run_ends_without_waiting_for_threads_still_exiting() {
        use std::sync::Mutex;
        use std::sync::mpsc::{Receiver, channel};
        static HELD: Mutex<Option<Receiver<()>>> = Mutex::new(None);
        struct Exiting;
        impl Drop for Exiting {
            fn drop(&mut self) {
                let held = HELD
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take();
                if let Some(held) = held {
                    let _ = held.recv();
                }
            }
        }
        thread_local! {
            static EXITING: Exiting = const { Exiting };
        }
        let (release, held) = channel::<()>();
        *HELD.lock().unwrap() = Some(held);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            tokio::spawn(async { EXITING.with(|_| ()) }).await.unwrap();
        });
        let (ended, end) = channel();
        std::thread::spawn(move || {
            end_runtime(runtime, Duration::from_secs(600));
            let _ = ended.send(());
        });
        let waited = end.recv_timeout(Duration::from_secs(60));
        drop(release);
        assert!(
            waited.is_ok(),
            "the run waited for a runtime thread still exiting"
        );
    }

    /// a scan a stop left running, or `get -i`'s reader of a pipe kept open, may never end.
    #[test]
    fn a_task_that_never_ends_still_lets_the_run_end() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let (release, held) = std::sync::mpsc::channel::<()>();
        runtime.spawn_blocking(move || held.recv());
        let (ended, end) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            end_runtime(runtime, EXIT_WAIT);
            let _ = ended.send(());
        });
        end.recv_timeout(Duration::from_secs(60))
            .expect("the run waited for a task that never ends");
        drop(release);
    }

    /// a stopped push once ended before removing its unfinished copies.
    #[test]
    fn a_stop_waits_for_work_that_writes_and_leaves_a_scan_behind() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        for (effect, waits) in [(Effect::Reads, false), (Effect::Writes, true)] {
            let context = Arc::new(quiet(false));
            context.stop.ask();
            let (release, released) = std::sync::mpsc::channel::<()>();
            let removed = Arc::new(AtomicBool::new(false));
            let removing = Arc::clone(&removed);
            let mut running = std::pin::pin!(on_its_thread(&context, effect, move |_| {
                // the work sees the stop once the test lets it, then removes what it started
                let _ = released.recv();
                removing.store(true, Ordering::SeqCst);
                Err::<(), Error>(Stop::stopped())
            }));
            let returned = runtime.block_on(std::future::poll_fn(|cx| {
                std::task::Poll::Ready(running.as_mut().poll(cx).is_ready())
            }));
            assert_eq!(returned, !waits, "{effect:?}");
            drop(release);
            if waits {
                let outcome = runtime.block_on(running);
                assert!(
                    removed.load(Ordering::SeqCst),
                    "returned before the work ended"
                );
                assert_eq!(outcome.unwrap_err().kind, Kind::Interrupted);
            }
        }
    }

    /// a rate limit wait is told in whole seconds, rounded up.
    #[test]
    fn a_rate_limit_wait_names_the_limit_it_waits_for() {
        assert_eq!(
            rate_wait("127.0.0.1", Some(133), None, Duration::from_millis(600)),
            "1 s for 127.0.0.1, whose limit of 133 requests is used up"
        );
    }

    /// lines for several requests to one host name each request, and a count that starts past
    /// the tries that waited for a rate limit says they were waits.
    #[test]
    fn a_retry_line_names_its_request_and_the_waits_before_it() {
        let second = Duration::from_millis(1200);
        assert_eq!(
            retry_line(
                "iris.csv",
                "127.0.0.1 answered 503",
                second,
                (2, 5, false),
                0
            ),
            "127.0.0.1 answered 503. trying iris.csv again in 1.2 s (try 2 of 5)"
        );
        assert_eq!(
            retry_line(
                "big.bin",
                "127.0.0.1 answered 429",
                second,
                (12, 15, false),
                10
            ),
            "127.0.0.1 answered 429. trying big.bin again in 1.2 s (try 12 of 15, after 10 waits for its rate limit)"
        );
    }

    #[test]
    fn a_key_no_header_can_carry_is_told_once_per_run() {
        let context = quiet(true);
        context
            .unsaved
            .lock()
            .unwrap()
            .push(crate::auth::Credential {
                host: "lab.example.org".to_owned(),
                header: "authorization",
                value: "Bearer abc\ndef".to_owned(),
                every_hop: false,
                every_port: false,
            });
        let _ = context.net().credential_hosts();
        let _ = context.net().credential_hosts();
        let told = context.output.warned();
        let about = told
            .iter()
            .filter(|text| text.contains("a key for lab.example.org is never sent"))
            .count();
        assert_eq!(about, 1, "{told:?}");
        assert!(!told.iter().any(|text| text.contains("abc")), "{told:?}");
    }

    /// a command's network lets a source's walk of folders ask a host for as many at once as the
    /// host takes requests.
    #[test]
    fn a_walk_of_folders_asks_as_many_at_once_as_its_host_takes() {
        use crate::net::Api as _;
        let tree = url::Url::parse("https://openneuro.org/crn/graphql").unwrap();
        assert_eq!(quiet(true).net().walk_window(&tree), net::HOST_JOBS);
    }

    /// a command's network lets a listing ask a host for as many of its numbered pages at once
    /// as the host takes requests.
    #[test]
    fn a_listing_asks_as_many_numbered_pages_at_once_as_its_host_takes() {
        use crate::net::Api as _;
        let files = url::Url::parse("https://datadryad.org/api/v2/versions/1/files").unwrap();
        assert_eq!(quiet(true).net().pages_window(&files), net::HOST_JOBS);
    }

    /// the network a command's sources ask keeps what data.lock pins whole, by the pin's
    /// `resolved`, until a listing forgets it.
    #[test]
    fn the_network_keeps_what_data_lock_pins_until_a_listing_forgets_it() {
        use crate::net::Api as _;
        let pin = net::Pin::of(["CHANGES", "sub-01/anat/sub-01_T1w.nii.gz"]);
        let net = quiet(true).net();
        net.know_pinned("openneuro:ds000001@1.0.0", pin);
        assert_eq!(net.pinned("openneuro:ds000001@1.0.0"), Some(pin));
        assert_eq!(net.pinned("openneuro:ds000001@1.0.1"), None);
        net.forget_pinned("openneuro:ds000001@1.0.0");
        assert_eq!(net.pinned("openneuro:ds000001@1.0.0"), None);
    }

    /// keys are looked for when a request first needs one, so a settled sync reads no key files.
    #[test]
    fn a_network_that_sends_nothing_looks_for_no_keys() {
        let context = quiet(true);
        context
            .unsaved
            .lock()
            .unwrap()
            .push(crate::auth::Credential {
                host: "lab.example.org".to_owned(),
                header: "authorization",
                value: "Bearer abc\ndef".to_owned(),
                every_hop: false,
                every_port: false,
            });
        let net = context.net();
        let about = |told: Vec<String>| {
            told.iter()
                .filter(|text| text.contains("a key for lab.example.org is never sent"))
                .count()
        };
        assert_eq!(about(context.output.warned()), 0);
        let _ = net.credential_hosts();
        assert_eq!(about(context.output.warned()), 1);
    }

    /// ctrl-c and SIGTERM both count as an interrupt, and the first is told as the one it was.
    #[test]
    fn the_first_interrupt_stops_the_work_and_the_second_quits() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let wait = Duration::from_millis(20);
        for (first, next) in [
            (Interrupt::CtrlC, Interrupt::CtrlC),
            (Interrupt::Terminate, Interrupt::CtrlC),
        ] {
            let told = std::sync::Mutex::new(Vec::new());
            runtime.block_on(async {
                let (heard, interrupted) = tokio::sync::mpsc::unbounded_channel();
                let listening = interrupts(
                    interrupted,
                    |interrupt| told.lock().unwrap().push(format!("stopping {interrupt:?}")),
                    || told.lock().unwrap().push("quitting".to_owned()),
                );
                tokio::pin!(listening);
                assert!(tokio::time::timeout(wait, &mut listening).await.is_err());
                assert!(told.lock().unwrap().is_empty());
                heard.send(first).unwrap();
                assert!(tokio::time::timeout(wait, &mut listening).await.is_err());
                assert_eq!(*told.lock().unwrap(), [format!("stopping {first:?}")]);
                heard.send(next).unwrap();
                listening.await;
            });
            assert_eq!(
                *told.lock().unwrap(),
                [format!("stopping {first:?}"), "quitting".to_owned()]
            );
        }
    }

    /// the stop names SIGTERM whatever the work said it stopped doing, since no person asked.
    #[test]
    fn a_stop_a_sigterm_asked_names_it() {
        for (said, named) in [
            (
                "stopped at your request, so data.lock and the data folder are as they were",
                "stopped by a SIGTERM, so data.lock and the data folder are as they were",
            ),
            (
                "stopped while talking to 127.0.0.1, so nothing changed",
                "stopped by a SIGTERM while talking to 127.0.0.1, so nothing changed",
            ),
            ("stopped", "stopped by a SIGTERM"),
        ] {
            let stopped = || Error::new(Kind::Interrupted, said);
            assert_eq!(
                stop_named(stopped(), Some(Interrupt::Terminate)).message,
                named
            );
            assert_eq!(stop_named(stopped(), Some(Interrupt::CtrlC)).message, said);
        }
    }

    /// a SIGTERM at a question names itself, as the docs say, where a ctrl-c there is a cancel the
    /// person chose.
    #[test]
    fn a_sigterm_at_a_question_names_itself() {
        let asked = || {
            Error::new(Kind::Interrupted, "stopped at your request")
                .cancelled("the removal of measurements")
        };
        let named = stop_named(asked(), Some(Interrupt::Terminate));
        assert_eq!(
            (named.message.as_str(), named.cancelled.as_deref()),
            (
                "stopped by a SIGTERM, which cancelled the removal of measurements",
                None
            )
        );
        let pressed = stop_named(asked(), Some(Interrupt::CtrlC));
        assert_eq!(
            pressed.cancelled.as_deref(),
            Some("the removal of measurements")
        );
    }

    /// a test that waited for `Stopping` once found the work done anyway. a run past its mark is
    /// not stopped but told it finishes.
    #[test]
    fn a_first_ctrl_c_is_told_once_the_work_can_see_it() {
        let stop = Stop::default();
        let mut seen = Vec::new();
        first_ctrl_c(&stop, |heard| seen.push((heard, stop.is_asked())));
        assert_eq!(seen, [(Heard::Stop, true)]);
        let finished = Stop::default();
        finished.finish();
        first_ctrl_c(&finished, |heard| seen.push((heard, finished.is_asked())));
        assert_eq!(seen[1..], [(Heard::Started, false)]);
        assert!(!finished.is_asked());
    }

    /// the stop is asked before `Stopping` is written, and every other line waits for `Stopping`.
    #[test]
    fn a_line_told_once_the_stop_is_seen_follows_stopping() {
        let output = crate::test_support::plain_output(Level::Normal);
        let stop = Stop::default();
        std::thread::scope(|scope| {
            let work = scope.spawn(|| {
                let waiting = tokio::runtime::Builder::new_current_thread()
                    .build()
                    .unwrap();
                waiting.block_on(stop.asked());
                output.say("    Stopped at your request");
            });
            assert_eq!(heard_first(&stop, &output, Interrupt::CtrlC), Heard::Stop);
            work.join().unwrap();
        });
        assert_eq!(
            output.said(),
            [
                "   Stopping (press ctrl-c again to quit at once)",
                "    Stopped at your request",
            ]
        );
    }

    #[test]
    fn a_key_kept_out_of_files_still_serves_the_command() {
        let context = quiet(false);
        context
            .unsaved
            .lock()
            .unwrap()
            .push(crate::auth::Credential {
                host: "unsaved.example.org".to_owned(),
                header: "authorization",
                value: "Bearer k".to_owned(),
                every_hop: false,
                every_port: false,
            });
        assert!(
            context
                .net()
                .credential_hosts()
                .contains(&"unsaved.example.org")
        );
    }

    /// with a key here, a refusal never says to sign in, and offers sign-in only for terms to
    /// accept; with no key, it stays as it was.
    #[test]
    fn a_refusal_with_a_key_here_says_to_check_the_key() {
        use crate::account::Account;
        let key = |name: &str| (name == "ZENODO_TOKEN").then(|| "z".into());
        let none = |_: &str| None;
        let refused = || Error::new(Kind::AuthRequired, "zenodo:1 is restricted").help("sign in");
        let page = "https://zenodo.org/records/1".to_owned();
        let check = "`fetchloom auth` shows where it comes from and whose it is";
        let cases = [
            (
                refused().needs(Account::Zenodo, None),
                format!("the key in ZENODO_TOKEN was refused, or has no access to it: {check}"),
                false,
            ),
            (
                refused().needs(Account::Zenodo, Some(page.clone())),
                format!(
                    "accept the terms at {page} with the account the key in ZENODO_TOKEN belongs to: {check}"
                ),
                true,
            ),
            (
                refused()
                    .detail("the key in ZENODO_TOKEN went with the request")
                    .needs_or_missing(Account::Zenodo, page.clone()),
                format!(
                    "check the name at {page}. if it is right, the key has no access to it: {check}"
                ),
                false,
            ),
        ];
        for (error, help, offered) in cases {
            let told = with_key_here(error.clone(), &key);
            assert_eq!(told.help.as_deref(), Some(help.as_str()));
            assert_eq!(told.need.is_some(), offered, "{help}");
            let alone = with_key_here(error, &none);
            assert_eq!(alone.help.as_deref(), Some("sign in"));
            assert!(alone.need.is_some());
        }
    }

    /// an unreadable value is a usage error naming the variable, never a run that goes online.
    #[test]
    fn the_offline_variable_takes_true_or_false_and_refuses_the_rest() {
        let read = |value: Option<&str>| offline(value.map(std::ffi::OsStr::new));
        for (value, expected) in [
            (None, false),
            (Some(""), false),
            (Some("1"), true),
            (Some("true"), true),
            (Some(" TRUE "), true),
            (Some("0"), false),
            (Some("false"), false),
            (Some("False"), false),
        ] {
            assert_eq!(read(value).ok(), Some(expected), "{value:?}");
        }
        for value in ["yes", "2", "on", "1.0"] {
            let error = read(Some(value)).unwrap_err();
            assert_eq!(error.kind, Kind::Usage, "{value}");
            assert_eq!(
                error.to_string(),
                format!("FETCHLOOM_OFFLINE is \"{value}\", which is not true or false")
            );
        }
    }

    #[test]
    fn downloads_split_once_one_stream_is_slow_unless_told_otherwise() {
        use net::Splitting::{Always, Never, WhenSlow};
        let read = |value: Option<&str>| splits(value.map(std::ffi::OsStr::new));
        for (value, expected) in [
            (None, WhenSlow),
            (Some(""), WhenSlow),
            (Some("0"), Never),
            (Some(" False "), Never),
            (Some("1"), Always),
            (Some("TRUE"), Always),
        ] {
            assert_eq!(read(value).ok(), Some(expected), "{value:?}");
        }
        for value in ["yes", "2", "when_slow"] {
            let error = read(Some(value)).unwrap_err();
            assert_eq!(error.kind, Kind::Usage, "{value}");
            assert_eq!(
                error.to_string(),
                format!("FETCHLOOM_SPLIT is \"{value}\", which is not true or false")
            );
        }
    }

    #[test]
    fn retries_get_one_line_per_host_every_half_minute_at_most() {
        let lines = RetryLines::default();
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        assert!(lines.tell("huggingface.co", at(0)));
        assert!(
            !lines.tell("huggingface.co", at(3)),
            "a second download's retry"
        );
        assert!(
            lines.tell("zenodo.org", at(3)),
            "another host has its own line"
        );
        assert!(!lines.tell("huggingface.co", at(29)));
        assert!(
            lines.tell("huggingface.co", at(30)),
            "a long outage is told again"
        );
    }

    /// a host that takes one request at a time retries one request alone, a few seconds apart,
    /// so each retry gets its line rather than a long silence.
    #[test]
    fn each_retry_to_a_host_taking_one_request_at_a_time_gets_a_line() {
        let lines = RetryLines::default();
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        for host in ["api.semanticscholar.org", "export.arxiv.org"] {
            assert!(lines.tell(host, at(0)), "{host}");
            assert!(lines.tell(host, at(5)), "{host}");
        }
    }

    #[test]
    fn list_obeys_an_existing_stop() {
        const CHILD: &str = "FETCHLOOM_TEST_CLI_STOPPED_LIST";
        if let Some(root) = std::env::var_os(CHILD) {
            std::env::set_current_dir(root).unwrap();
            let context = Arc::new(quiet(true));
            let runtime = command_runtime(&context).unwrap();
            let entered = runtime.enter();
            context.stop.ask();
            let code = dispatch(
                &context,
                args::Command::List(args::List { name: None }),
                Instant::now(),
            );
            assert_eq!(code, ExitCode::from(130));
            drop(entered);
            end_runtime(runtime, EXIT_WAIT);
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("data.toml"), "[datasets]\n").unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "cli::tests::list_obeys_an_existing_stop"])
            .env(CHILD, folder.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn a_help_reaches_the_project_from_the_folder_fetchloom_ran_in() {
        let root = std::path::Path::new("/work/project");
        assert_eq!(up_to(root, root), "");
        assert_eq!(up_to(root, &root.join("data").join("sample")), "../../");
        assert_eq!(
            up_to(root, std::path::Path::new("/elsewhere")),
            "",
            "from a folder not inside it, paths start at the project"
        );
    }
}
