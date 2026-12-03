//! `auth login <host>` with a website's own credential: a token, a header or cookies, kept for
//! that host alone, as `auth` lists it and `auth logout` removes it.

use std::collections::BTreeMap;
use std::io::{IsTerminal as _, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use super::{Outcome, Report, State, agree, answered_no};
use crate::account::Account;
use crate::auth::cookies::{self, Picked, Why};
use crate::auth::site::{self, Saved, Taken, moment};
use crate::auth::{self, Origin, store};
use crate::cli::Context;
use crate::cli::args::{Login, Logout};
use crate::error::{Error, Kind};
use crate::output::{Output, Warning};

/// whether `login` saves a website's own credential rather than an account's key.
pub(super) fn wanted(login: &Login) -> bool {
    login.token || login.header.is_some() || login.cookies.is_some() || login.browser.is_some()
}

/// the most of a cookies.txt file read: a browser's whole jar takes a few MiB.
const LARGEST_FILE: u64 = 64 << 20;

/// the key a website's sign-in asks for: a token, or the value of a header the site names.
enum Asked {
    Token,
    Header(String),
}

impl Asked {
    /// how the key is asked for, and the option that names it in a command.
    fn named(&self) -> (&str, String) {
        match self {
            Asked::Token => ("token", "--token".to_owned()),
            Asked::Header(name) => (
                name.as_str(),
                format!("--header {}", crate::suggested::shell_word(name)),
            ),
        }
    }

    /// what is saved, once the key is in hand.
    fn saved(&self, key: String) -> Saved {
        match self {
            Asked::Token => Saved::Token { token: key },
            Asked::Header(name) => Saved::Header {
                name: name.clone(),
                value: key,
            },
        }
    }
}

/// the host that `typed` names for a website's credential. it is a host name, with its port when
/// that is not 443, or what a login's name stands for, as earthdata does. an account that takes a
/// key of its own, such as hf, names no host, and neither does a typo of its name, such as `hff`.
fn site_host(typed: &str) -> Result<String, Error> {
    match Account::parse(typed) {
        Ok(Account::Login(host)) => Ok(host),
        Ok(account) => Err(Error::new(
            Kind::Usage,
            format!("{typed} has an account of its own, which takes its own kind of key"),
        )
        .help(format!(
            "run `{}`. --token, --header, --cookies and --browser are for websites fetchloom has no account for",
            account.command()
        ))),
        Err(error) if crate::auth::meant_account(typed).is_some() => Err(error),
        Err(error) => site::host(typed).ok_or(error),
    }
}

/// signs in to the website `login` names with its own credential, saved for its host alone. a
/// key in the header that a source names for its installations, as dataverse's `x-dataverse-key`,
/// is first checked as that source checks one. `chosen` says the person typed the host, rather
/// than a refusal naming it, so the check may reach it on a private network. with `rerun` the
/// command runs again afterwards, and a key the person would rather not save still serves that
/// run.
pub(super) async fn sign_in(
    context: &Arc<Context>,
    login: &Login,
    (chosen, rerun): (bool, bool),
) -> Result<Outcome, Error> {
    let host = site_host(&login.account)?;
    let asked = match &login.header {
        Some(typed) => {
            site::header_name(typed)?;
            Asked::Header(typed.trim().to_owned())
        }
        None => Asked::Token,
    };
    let key = match &asked {
        Asked::Header(name) => crate::account::per_host_key(name),
        Asked::Token => None,
    };
    let cancelled = format!("signing in to {host}, so nothing changed");
    let told = login.with_token;
    let run = async {
        let saved = if let Some(path) = &login.cookies {
            let saved = from_file(context, &host, path)?;
            replacing(context, &host)?;
            saved
        } else if let Some(typed) = &login.browser {
            let saved = from_browser(context, &host, typed)?;
            replacing(context, &host)?;
            saved
        } else {
            if !told {
                replacing(context, &host)?;
            }
            let secret = secret(context, login, &host, &asked, key)?;
            if let Some(key) = key {
                checked(context, &host, key, &secret, chosen).await?;
            }
            asked.saved(secret)
        };
        // the key is in hand, so a ctrl-c at the question below cancels it and any other stop
        // lets it finish
        context.stop.finish();
        let Some(origin) = keep(context, &host, &saved, told)? else {
            if !rerun {
                return Err(answered_no().help(
                    "nothing was saved. a command that needs the key asks for it when refused, and a no to saving it there uses it for that run alone",
                ));
            }
            context.output.done(
                "Signed in",
                &format!(
                    "to {host} with {} for this run alone, not saved",
                    described(&saved)
                ),
            );
            context
                .unsaved_sites
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((host.clone(), saved));
            return Ok(None);
        };
        let when = expiring(&saved, SystemTime::now());
        context.output.done(
            "Signed in",
            &format!(
                "to {host} with {}{when} \u{b7} saved to {}",
                described(&saved),
                origin.shown()
            ),
        );
        Ok::<Option<Origin>, Error>(Some(origin))
    };
    let origin = run.await.map_err(|error| error.cancelling(&cancelled))?;
    Ok(Outcome {
        account: format!("site:{host}"),
        user: None,
        saved_to: origin.map(|origin| origin.to_string()),
    })
}

/// signs in to `host` with the key of one installation that `key` shapes, after a refusal from
/// that host offered it. a file may have named the host, so the check never reaches a private
/// network.
pub(super) async fn sign_in_key(
    context: &Arc<Context>,
    host: &str,
    key: &'static crate::account::KeyShape,
) -> Result<(), Error> {
    let login = Login {
        account: host.to_owned(),
        header: Some(key.header.to_owned()),
        ..Login::default()
    };
    sign_in(context, &login, (false, true)).await.map(drop)
}

/// asks `host` whether `secret` works as the key of one installation that `key` shapes, as its
/// source checks one. a refused key is an error, and an accepted one says whose it is. offline,
/// with mirrors alone, or with no answer, the key is kept unchecked.
async fn checked(
    context: &Arc<Context>,
    host: &str,
    key: &'static crate::account::KeyShape,
    secret: &str,
    chosen: bool,
) -> Result<(), Error> {
    let output = &context.output;
    match asked(context, host, key, secret, chosen).await {
        None => Ok(()),
        Some((_, Some(false))) => Err(Error::new(
            Kind::AuthRequired,
            format!("{} at {host} did not accept this key", key.name),
        )
        .help("check that you copied all of it and that it has not expired, then sign in again")),
        Some((user, Some(true))) => {
            let who = user.map_or_else(String::new, |user| format!(" for {user}"));
            output.step("Checked", &format!("the key works{who}"));
            Ok(())
        }
        Some((_, None)) => {
            output.hint(&format!(
                "{host} gave no answer, so the key was not checked"
            ));
            Ok(())
        }
    }
}

/// what `host` answers when asked whether `secret` works as the key of one installation that
/// `key` shapes: whose it is and whether it was accepted, each none without an answer. nothing
/// is asked offline, with mirrors alone, or of a source without a check. `chosen` says the
/// person typed `host`, which may then be on a private network.
async fn asked(
    context: &Arc<Context>,
    host: &str,
    key: &'static crate::account::KeyShape,
    secret: &str,
    chosen: bool,
) -> Option<(Option<String>, Option<bool>)> {
    if context.offline.enabled() || context.mirrors.mirrors.only {
        return None;
    }
    let url = key
        .check
        .and_then(|path| url::Url::parse(&format!("https://{host}{path}")).ok())?;
    let check = auth::Check { url, who: key.who };
    let credential = auth::Credential {
        host: host.to_owned(),
        header: key.header,
        value: (key.value)(secret),
        every_hop: false,
        every_port: false,
    };
    let access = crate::source::access::of_key(key);
    let origin = chosen.then(|| check.url.origin());
    Some(super::asked_check(context, &check, credential, access, origin).await)
}

/// the ways a website may let a person in, as a refusal's sign-in offers them: the word a
/// picker shows first, then what it means.
const WAYS: [(&str, &str); 5] = [
    ("browser", "the cookies of a browser signed in there"),
    ("cookies", "a cookies.txt file a browser extension saved"),
    ("token", "a token the site gave you"),
    ("header", "a key the site sends in a header of its own"),
    ("login", "a username and password"),
];

/// asks a person at the terminal how they sign in to the website `account` names, after it
/// refused a request without naming a way in, then signs them in that way. false when they
/// would rather not, or nobody can be asked.
pub(super) async fn offered(context: &Arc<Context>, account: &Account) -> Result<bool, Error> {
    let Account::Login(host) = account else {
        return Ok(false);
    };
    let output = &context.output;
    let ways = WAYS.map(|(word, meaning)| format!("{word:<7}  {meaning}"));
    let chosen = match output.choose(&format!("how do you sign in to {host}?"), &ways, "") {
        Err(error) if error.kind == Kind::Interrupted => return Err(error),
        Err(_) => None,
        Ok(chosen) => chosen,
    };
    let mut login = Login {
        account: host.clone(),
        ..Login::default()
    };
    let typed = |prompt: &str, hint: &str| -> Result<Option<String>, Error> {
        output.item(hint);
        Ok(output
            .ask_text(prompt, false)?
            .filter(|text| !text.is_empty()))
    };
    match chosen {
        None => return Ok(false),
        Some(0) => {
            login.browser = typed(
                "browser",
                &format!(
                    "{}, with :<profile> for another profile than the newest",
                    cookies::BROWSERS
                ),
            )?;
        }
        Some(1) => match asked_file(output)? {
            Some(path) => login.cookies = Some(path),
            None => return Ok(false),
        },
        Some(2) => login.token = true,
        Some(3) => {
            login.header = typed(
                "header",
                "the header's name, such as X-API-Key; its value is asked next",
            )?;
        }
        Some(_) => {
            super::sign_in(context, account, &login, true).await?;
            return Ok(true);
        }
    }
    if !wanted(&login) {
        return Ok(false);
    }
    sign_in(context, &login, (false, true)).await?;
    Ok(true)
}

/// the path a person typed at a prompt, or dragged in: the quotes a terminal puts around a
/// dragged file taken off, and `~` read as the `home` folder. where no file is at the path as
/// typed, the backslashes a mac terminal escapes a dragged path's spaces with are taken out.
fn typed_path(typed: &str, home: Option<&Path>) -> PathBuf {
    let text = typed.trim();
    let text = ['\'', '"']
        .into_iter()
        .find_map(|quote| text.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(text);
    let read = |text: &str| {
        let rest = text
            .strip_prefix('~')
            .filter(|rest| rest.is_empty() || rest.starts_with(std::path::is_separator));
        match (rest, home) {
            (Some(rest), Some(home)) => home.join(rest.trim_start_matches(std::path::is_separator)),
            _ => PathBuf::from(text),
        }
    };
    let path = read(text);
    if cfg!(windows) || !text.contains('\\') || path.exists() {
        return path;
    }
    let mut unescaped = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        unescaped.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    read(&unescaped)
}

/// the cookies.txt file a person names at the prompt, as [`typed_path`] reads it, asked for
/// again while no file is at the path, three times at most. none when they answer nothing.
fn asked_file(output: &Output) -> Result<Option<PathBuf>, Error> {
    output.item("the cookies.txt file's path");
    let home = crate::machine::home(&crate::machine::env);
    let mut path = PathBuf::new();
    for asked in 1..=3 {
        let Some(typed) = output
            .ask_text("file", false)?
            .filter(|text| !text.is_empty())
        else {
            return Ok(None);
        };
        path = typed_path(&typed, home.as_deref());
        if path.is_file() {
            return Ok(Some(path));
        }
        // the last answer's error says what is there, with nothing more asked
        if asked == 3 {
            break;
        }
        let shown = crate::units::path(&path);
        output.item(&if path.is_dir() {
            format!("{shown} is a folder; type the path of the file in it")
        } else {
            format!("there is no file at {shown}; type its path again")
        });
    }
    let kind = if path.is_dir() {
        std::io::ErrorKind::IsADirectory
    } else {
        std::io::ErrorKind::NotFound
    };
    Err(unreadable(
        &crate::units::path(&path),
        &std::io::Error::from(kind),
    ))
}

/// asks before a sign-in replaces what is saved for `host`, as a person at the terminal may
/// not know it is there.
fn replacing(context: &Context, host: &str) -> Result<(), Error> {
    let Some((before, origin)) = site::find(&crate::machine::env, host) else {
        return Ok(());
    };
    context.output.step(
        "Found",
        &format!("{} for {host} in {}", described(&before), origin.shown()),
    );
    if agrees(context, host, &before, "replace it?", false)? {
        Ok(())
    } else {
        Err(answered_no())
    }
}

/// the cookies for `host` in the cookies.txt file at `path`, once they are shown, by name,
/// domain and expiry, with those left out.
fn from_file(context: &Context, host: &str, path: &Path) -> Result<Saved, Error> {
    let shown = crate::units::path(path);
    let failed = |err: &std::io::Error| unreadable(&shown, err);
    if path.is_dir() {
        return Err(failed(&std::io::Error::from(
            std::io::ErrorKind::IsADirectory,
        )));
    }
    let file = std::fs::File::open(path).map_err(|err| failed(&err))?;
    let mut text = String::new();
    file.take(LARGEST_FILE + 1)
        .read_to_string(&mut text)
        .map_err(|err| failed(&err))?;
    if text.len() as u64 > LARGEST_FILE {
        return Err(Error::new(
            Kind::Usage,
            format!("{shown} is larger than a cookies file of one browser"),
        )
        .help("export the cookies of the site alone"));
    }
    let (found, _) = cookies::netscape(&text);
    if found.is_empty() {
        return Err(Error::new(
            Kind::Usage,
            format!("{shown} holds no cookies in the cookies.txt format curl and yt-dlp read"),
        )
        .help(EXPORT));
    }
    let picked = cookies::pick(found, host, SystemTime::now());
    tell(&context.output, host, &picked, &format!("in {shown}"));
    if picked.kept.is_empty() {
        let bare = site::without_port(host);
        let again = format!(
            "sign in at {bare} in your browser again and export its cookies, then run the same command again"
        );
        let error = none_kept(host, &picked, &shown, &again);
        return Err(if error.kind == Kind::Usage {
            error.help(format!(
                "export the cookies while you are signed in at {bare}, or name the host they were set for"
            ))
        } else {
            error
        });
    }
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    Ok(Saved::Cookies {
        from: Taken::File(path),
        cookies: picked.kept,
    })
}

/// how to make a file of cookies fetchloom reads, as the error for one that holds none says it.
const EXPORT: &str = "export them again as cookies.txt, the netscape format: a cookie a line, seven fields apart by tabs";

/// the error for the cookies.txt file `shown`, which `err` kept from being read. a path typed
/// wrong, a folder or a file that is not text is the person's to fix, so it is a `usage` error.
/// anything else is the disk's.
fn unreadable(shown: &str, err: &std::io::Error) -> Error {
    match err.kind() {
        std::io::ErrorKind::NotFound => {
            Error::new(Kind::Usage, format!("there is no file at {shown}"))
                .help("check the path of the cookies.txt file the browser extension saved")
        }
        std::io::ErrorKind::IsADirectory => Error::new(
            Kind::Usage,
            format!("{shown} is a folder, not a cookies.txt file"),
        )
        .help("give the path of the cookies.txt file in it"),
        std::io::ErrorKind::InvalidData => Error::new(
            Kind::Usage,
            format!("{shown} is not a text file, so it holds no cookies in the cookies.txt format curl and yt-dlp read"),
        )
        .help(EXPORT),
        _ => Error::io(format!("could not read {shown}"), err),
    }
}

/// the error for cookies of which `host` takes none, from `place`: expired ones, with `again`
/// for help, or none at all, whose domains it names.
fn none_kept(host: &str, picked: &Picked, place: &str, again: &str) -> Error {
    let expired = picked
        .left
        .iter()
        .any(|left| left.why == Why::Expired && cookies::covers(&left.domain, host));
    if expired {
        return Error::new(
            Kind::AuthRequired,
            format!("the cookies for {host} in {place} have expired"),
        )
        .help(again);
    }
    if picked.left.iter().any(|left| left.why == Why::Locked) {
        let help = if cfg!(target_os = "macos") {
            "when macos asks whether fetchloom may use the browser's safe storage key in your keychain, allow it, then run the same command again"
        } else {
            "unlock your keyring, which the browser keeps its key in, then run the same command again; fetchloom asks the secret service, which gnome keyring and KDE wallet 5.97 and later answer"
        };
        return Error::new(
            Kind::AuthRequired,
            format!("the cookies for {host} in {place} are encrypted, and fetchloom could not read the key that opens them"),
        )
        .help(format!("{help}. or export the site's cookies as cookies.txt with a browser extension and use --cookies <file>"));
    }
    let mut domains: Vec<&str> = Vec::new();
    for left in &picked.left {
        if !domains.contains(&left.domain.as_str()) {
            domains.push(&left.domain);
        }
    }
    let error = Error::new(Kind::Usage, format!("{place} holds no cookies for {host}"));
    if domains.is_empty() {
        return error;
    }
    let named: Vec<&str> = domains.into_iter().take(10).collect();
    error.detail(format!("it holds cookies for {}", named.join(", ")))
}

/// the cookies for `host` in the profile of the browser `typed` names. they are shown first, by
/// name, domain and expiry, along with the left-out ones a person might have expected.
fn from_browser(context: &Context, host: &str, typed: &str) -> Result<Saved, Error> {
    let browser = cookies::Browser::parse(typed)?;
    let (mut picked, profile) = browser.cookies(&crate::machine::env, host, SystemTime::now())?;
    // a profile holds every site's cookies; only those of the host's own site are worth a word
    picked
        .left
        .retain(|left| left.why != Why::Elsewhere || same_site(&left.domain, host));
    let place = format!(
        "{}'s profile {}",
        browser.name(),
        crate::units::path(&profile)
    );
    tell(&context.output, host, &picked, &format!("in {place}"));
    let bare = site::without_port(host);
    if picked.kept.is_empty() {
        let name = browser.name();
        let again = format!("sign in to {bare} in {name} again, then run the same command again");
        let error = none_kept(host, &picked, &place, &again);
        return Err(if error.kind == Kind::Usage {
            error.help(format!(
                "sign in to {bare} in {name}, then run the same command again. a profile other than the one it used last is named as `--browser {name}:<profile>`"
            ))
        } else {
            error
        });
    }
    Ok(Saved::Cookies {
        from: Taken::Browser(typed.trim().to_owned()),
        cookies: picked.kept,
    })
}

/// whether a cookie for `domain` belongs to the same site as `host`: both end in its last two
/// labels, or three where the second to last is short, as in `example.co.uk`.
fn same_site(domain: &str, host: &str) -> bool {
    let host = site::without_port(host).to_ascii_lowercase();
    if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') {
        return domain.eq_ignore_ascii_case(&host);
    }
    let labels: Vec<&str> = host.split('.').collect();
    let keep = if labels.len() > 2 && labels[labels.len() - 2].len() <= 3 {
        3
    } else {
        2
    };
    let base = labels[labels.len().saturating_sub(keep)..].join(".");
    let domain = domain.trim_start_matches('.').to_ascii_lowercase();
    domain == base || domain.ends_with(&format!(".{base}"))
}

/// tells which cookies `from` holds for `host`, by name, domain and expiry, never by value, and
/// which were left out and why.
fn tell(output: &Output, host: &str, picked: &Picked, from: &str) {
    let count = |cookies: usize| crate::units::count(cookies as u64, "cookie", "cookies");
    if !picked.kept.is_empty() {
        output.step(
            "Found",
            &format!("{} for {host} {from}", count(picked.kept.len())),
        );
    }
    for cookie in &picked.kept {
        let ends = cookie.expires.map_or_else(
            || "ends with the browser's session".to_owned(),
            |expires| format!("expires {}", date(expires, SystemTime::now())),
        );
        output.item(&format!(
            "{} \u{b7} {} \u{b7} {ends}",
            cookie.name, cookie.domain
        ));
    }
    for (why, said) in [
        (Why::Elsewhere, "for other hosts"),
        (Why::Expired, "that expired"),
        (Why::Unsendable, "no request can carry"),
        (
            Why::Apart,
            "the browser keeps apart, for a container, a private window or another site's frames",
        ),
        (Why::Locked, "no key fetchloom could read opens"),
        (Why::Unsealed, "kept unsealed, which chromium never does"),
    ] {
        let mut domains: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut order: Vec<&str> = Vec::new();
        let mut left = 0;
        for cookie in picked.left.iter().filter(|left| left.why == why) {
            left += 1;
            if !domains.contains_key(cookie.domain.as_str()) {
                order.push(&cookie.domain);
            }
            domains
                .entry(&cookie.domain)
                .or_default()
                .push(&cookie.name);
        }
        if left == 0 {
            continue;
        }
        let mut named: Vec<String> = order
            .iter()
            .take(6)
            .map(|domain| format!("{} of {domain}", domains[domain].join(", ")))
            .collect();
        if order.len() > 6 {
            named.push(format!(
                "and {} more",
                crate::units::count((order.len() - 6) as u64, "host", "hosts")
            ));
        }
        output.step(
            "Left out",
            &format!("{} {said}: {}", count(left), named.join("; ")),
        );
    }
}

/// the key `asked` for `host`: read from stdin with `--with-token`, else typed at the terminal.
fn secret(
    context: &Context,
    login: &Login,
    host: &str,
    asked: &Asked,
    key: Option<&crate::account::KeyShape>,
) -> Result<String, Error> {
    let output = &context.output;
    let (prompt, option) = asked.named();
    let command = format!(
        "fetchloom auth login {} {option}",
        crate::suggested::shell_word(host)
    );
    let text = if login.with_token {
        read_stdin(output, prompt)?
    } else if output.can_ask() {
        guide(context, host, asked, key);
        output
            .ask_text(prompt, true)?
            .filter(|text| !text.trim().is_empty())
            .ok_or_else(super::nothing_pasted)?
    } else {
        return Err(Error::new(
            Kind::Usage,
            format!("signing in to {host} needs a terminal to paste the key into"),
        )
        .help(format!(
            "in your own terminal, run `{command}`. a script can pipe the key in, as in `{command} --with-token`"
        )));
    };
    // a file a windows editor saved as UTF-8 starts with a byte order mark, which no key holds
    let text = text.trim().trim_start_matches('\u{feff}').trim().to_owned();
    if text.is_empty() {
        return Err(
            Error::new(Kind::Usage, "--with-token read nothing from stdin").help(format!(
                "pipe the key in, as in `echo $KEY | {command} --with-token`"
            )),
        );
    }
    if !text.chars().all(|c| c.is_ascii_graphic() || c == ' ') {
        return Err(Error::new(
            Kind::Usage,
            "the key holds a character no request header can carry, such as a line break",
        )
        .help("copy the key alone, with nothing else around it"));
    }
    Ok(text)
}

/// what stdin brings: a line typed at a terminal after `prompt`, hidden, or what a pipe sends.
fn read_stdin(output: &Output, prompt: &str) -> Result<String, Error> {
    if std::io::stdin().is_terminal() {
        return output.read_hidden(prompt);
    }
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .map_err(|err| Error::io("could not read the key from stdin", &err))?;
    Ok(text)
}

/// the steps to a website's key, which each site words its own way, or for the key of one
/// installation that `key` shapes, its source's page for it.
fn guide(context: &Context, host: &str, asked: &Asked, key: Option<&crate::account::KeyShape>) {
    let output = &context.output;
    output.say(&format!("{:>11} {host}", "Sign in"));
    let sent = match asked {
        Asked::Token => "Authorization: Bearer".to_owned(),
        Asked::Header(name) => format!("the {name} header"),
    };
    let steps = match key.and_then(|key| Some((key.name, key.page?))) {
        Some((name, page)) => [
            format!("open {}", output.link(&format!("https://{host}{page}"))),
            format!(
                "sign in to {host}, then create or copy the {name} api token there; it works on that server only"
            ),
            format!("paste it below; it is sent in {sent}"),
        ],
        None => [
            format!("sign in at {host} in your browser"),
            "make a token or an api key where its settings or profile offer one".to_owned(),
            format!("paste it below; it is sent in {sent}"),
        ],
    };
    for (number, step) in steps.iter().enumerate() {
        output.say(&format!("{:>11} {step}", format!("{}.", number + 1)));
    }
}

/// whether the person agrees to `question` about saving `saved` for `host`: a yes, or `--yes`
/// where nobody can be asked. no answer at all needs `--yes`.
fn agrees(
    context: &Context,
    host: &str,
    saved: &Saved,
    question: &str,
    default: bool,
) -> Result<bool, Error> {
    match agree(context, question, default)? {
        Some(true) => Ok(true),
        None if context.yes => Ok(true),
        Some(false) => Ok(false),
        None => Err(Error::new(
            Kind::Unconfirmed,
            format!(
                "saving {} for {host} needs a yes, and fetchloom cannot ask you here",
                saved.what()
            ),
        )
        .help("run it again with --yes")),
    }
}

/// saves `saved` for `host` once the person agrees, or without asking when `told`: in the
/// system's credential store, or in fetchloom's own file where the machine has none. none when
/// the person would rather not save it.
fn keep(context: &Context, host: &str, saved: &Saved, told: bool) -> Result<Option<Origin>, Error> {
    let var = &crate::machine::env;
    let failed = |err: std::io::Error| {
        Error::io(format!("could not save {} for {host}", saved.what()), &err)
    };
    let (item, they) = if matches!(saved, Saved::Cookies { .. }) {
        ("them", "they")
    } else {
        ("it", "it")
    };
    if store::KEYRING.usable(var) {
        if !told {
            let question = format!("save {item} in {}?", auth::keyring_name());
            if !agrees(context, host, saved, &question, true)? {
                return Ok(None);
            }
        }
        return super::asking_store(&context.output, || {
            site::save(var, host, saved, store::Place::Keyring)
        })
        .map(Some)
        .map_err(|err| not_saved(host, saved, &err, item));
    }
    let file = crate::machine::settings_folder(var)
        .unwrap_or_default()
        .join("credentials.json");
    let privacy = super::Privacy::of(var, &file);
    let asked = !(told || context.yes);
    if asked {
        let why = if store::keyring_allowed(var) {
            "no credential store here"
        } else {
            "FETCHLOOM_KEYRING is off"
        };
        let question = format!(
            "{why}, so {they} would go in {}\nsave {item} to {}?",
            privacy.file(),
            crate::units::path(&file)
        );
        if !agrees(context, host, saved, &question, true)? {
            return Ok(None);
        }
    }
    let left = site::kept_out(var, host);
    let origin = site::save(var, host, saved, store::Place::File).map_err(failed)?;
    if left {
        super::tell_left_in_store(
            &context.output,
            &format!("what was saved for {host} before"),
        );
    }
    if !asked {
        context.output.warn(
            Warning::AuthNoKeyring,
            &format!(
                "{}, so {they} went in {}{}",
                super::no_store(var),
                crate::units::path(&file),
                privacy.saved()
            ),
        );
    }
    super::warn_if_shared(&context.output, &file, super::KEYRING_OR_PROFILE);
    Ok(Some(origin))
}

/// the error for `saved`, which the credential store would not keep for `host` because of `err`.
/// it says how to keep `item` elsewhere when the store is locked or `saved` outgrows windows'
/// entries.
fn not_saved(host: &str, saved: &Saved, err: &std::io::Error, item: &str) -> Error {
    let locked = store::locked(err);
    let too_long = err
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<keyring::Error>())
        .is_some_and(|inner| matches!(inner, keyring::Error::TooLong(..)));
    if too_long {
        let why = match site::windows_room(saved) {
            Some((has, room)) => format!(
                "it has {} characters, and windows credential manager keeps at most {}",
                crate::units::grouped(has as u64),
                crate::units::grouped(room as u64)
            ),
            None => format!(
                "they take more than the {} bytes windows credential manager keeps for one entry",
                crate::units::grouped(site::WINDOWS_ENTRY as u64)
            ),
        };
        return Error::new(
            Kind::LocalIo,
            format!("could not save {} for {host}: {why}", saved.what()),
        )
        .help(super::elsewhere(item, false));
    }
    let error = Error::io(format!("could not save {} for {host}", saved.what()), err);
    if locked || site::too_big_for_windows(saved) {
        error.help(super::elsewhere(item, locked))
    } else {
        error
    }
}

/// what is saved, as a line names it: "a token", "the X-API-Key header" or "3 cookies from
/// firefox".
fn described(saved: &Saved) -> String {
    match saved {
        Saved::Token { .. } => "a token".to_owned(),
        Saved::Header { name, .. } => format!("the {name} header"),
        Saved::Cookies { cookies, from } => format!(
            "{} from {}",
            crate::units::count(cookies.len() as u64, "cookie", "cookies"),
            match from {
                Taken::Browser(browser) => browser.clone(),
                Taken::File(_) => "a cookies file".to_owned(),
            }
        ),
    }
}

/// `seconds` after 1970 as a date, next to `now`: its date, as `2026-12-01`, or on the same day
/// its time, as `today at 14:30 UTC`.
fn date(seconds: i64, now: SystemTime) -> String {
    let stamp = crate::units::timestamp(moment(seconds));
    if stamp[..10] == crate::units::timestamp(now)[..10] {
        format!("today at {} UTC", &stamp[11..16])
    } else {
        stamp[..10].to_owned()
    }
}

/// when the soonest of `saved`'s cookies expires, past or still to come at `now`, as a line
/// tells it after what is saved. empty for a token, a header, or cookies that all end with the
/// browser's session.
fn expiring(saved: &Saved, now: SystemTime) -> String {
    saved.soonest().map_or_else(String::new, |soonest| {
        let verb = if moment(soonest) <= now {
            "expired"
        } else {
            "expiring"
        };
        format!(", the soonest {verb} {}", date(soonest, now))
    })
}

/// a line for each website with a saved credential: its host, the kind, where it is kept and,
/// for cookies, when the soonest expires. cookies past that are marked expired, with how to save
/// new ones, and their row is not valid. an installation's key is checked there, as a source's
/// key is, and a refused one is marked with how to replace it.
pub(super) async fn listed(context: &Arc<Context>) -> Vec<State> {
    let var = &crate::machine::env;
    let output = &context.output;
    let now = SystemTime::now();
    let mut rows = Vec::new();
    for (host, saved, name) in site::from_variables(var) {
        let answer = answered(context, &host, &saved).await;
        // a variable wins over a saved key, as a source's does
        let fix = format!(
            "set {name} to a current key, or unset {name} to use the key `{}` saves",
            saved.command(&host)
        );
        let (user, valid) = told(output, &host, &saved, "", name, answer, &fix);
        rows.push(State {
            account: format!("site:{host}"),
            signed_in: true,
            from: Some(name.to_owned()),
            user,
            valid,
            kind: Some(saved.kind()),
            expires: None,
        });
    }
    for host in site::hosts(var) {
        let Some((saved, origin)) = site::find(var, &host) else {
            continue;
        };
        let soonest = saved.soonest();
        let when = expiring(&saved, now);
        let expired = soonest.is_some_and(|soonest| moment(soonest) <= now);
        let (user, valid) = if expired {
            output.mark(
                "Expired",
                &format!(
                    "{} for {host}{when}; {}",
                    described(&saved),
                    saved.again(&host)
                ),
            );
            // cookies past their expiry are refused without asking the site
            (None, Some(false))
        } else {
            let answer = answered(context, &host, &saved).await;
            let fix = saved.again(&host);
            told(output, &host, &saved, &when, &origin.shown(), answer, &fix)
        };
        rows.push(State {
            account: format!("site:{host}"),
            signed_in: true,
            from: Some(origin.to_string()),
            user,
            valid,
            kind: Some(saved.kind()),
            expires: soonest.map(|soonest| crate::units::timestamp(moment(soonest))),
        });
    }
    rows
}

/// what the installation at `host` answers about `saved` when it is the key of one installation,
/// sent in the header its source names. none for any other credential, or when nothing is asked.
async fn answered(
    context: &Arc<Context>,
    host: &str,
    saved: &Saved,
) -> Option<(Option<String>, Option<bool>)> {
    let Saved::Header { name, value } = saved else {
        return None;
    };
    let key = crate::account::per_host_key(name)?;
    // the person signed in to this host or set it in a variable, so it may be on a private network
    asked(context, host, key, value, true).await
}

/// tells how the credential `saved` for `host`, kept in `from`, stands, as `answer` says. it
/// gives whose it is and whether it was accepted: refused, with `fix`, or signed in.
fn told(
    output: &Output,
    host: &str,
    saved: &Saved,
    when: &str,
    from: &str,
    answer: Option<(Option<String>, Option<bool>)>,
    fix: &str,
) -> (Option<String>, Option<bool>) {
    let unanswered = matches!(answer, Some((_, None)));
    let (user, valid) = answer.unwrap_or_default();
    if valid == Some(false) {
        output.mark(
            "Refused",
            &format!("{} for {host}; {fix}", described(saved)),
        );
        return (user, valid);
    }
    let who = user
        .as_ref()
        .map_or_else(String::new, |user| format!(" as {user}"));
    let unchecked = if unanswered {
        format!(", not checked, as {host} gave no answer")
    } else {
        String::new()
    };
    output.step(
        "Signed in",
        &format!(
            "to {host}{who} with {}{when} \u{b7} {from}{unchecked}",
            described(saved)
        ),
    );
    (user, valid)
}

/// removes a website's saved credential for the host `logout` names. none when it names an
/// account, or a login's host with nothing saved for it here. `auth logout` then goes on to
/// those.
pub(super) fn sign_out(context: &Context, logout: &Logout) -> Result<Option<Report>, Error> {
    let (host, named) = match Account::parse(&logout.account) {
        Ok(Account::Login(host)) => (host, true),
        Ok(_) => return Ok(None),
        Err(error) => (site::host(&logout.account).ok_or(error)?, false),
    };
    let var = &crate::machine::env;
    let output = &context.output;
    if site::kept_out(var, &host) {
        let what = format!("what is saved for {host}");
        return Err(super::left_in_store(&what, &logout.account));
    }
    // a sign-out has nothing to stop, so a stop asked once it starts lets it finish
    context.stop.finish();
    let removed = super::asking_store(output, || site::forget(var, &host)).map_err(|err| {
        let doing = format!("could not remove what was saved for {host}");
        super::not_removed(&doing, &logout.account, &err)
    })?;
    // a login's host with nothing saved here may have a login in .netrc
    if removed.is_none() && named {
        return Ok(None);
    }
    let removed_from = removed.map(|origin| {
        output.done(
            "Signed out",
            &format!("of {host} \u{b7} removed from {}", origin.shown()),
        );
        origin.to_string()
    });
    if removed_from.is_none() {
        output.done("Ok", &format!("nothing was saved for {host}"));
    }
    if let Some(left) = Account::Login(host.clone()).find(var) {
        output.warn_with(
            Warning::AuthKeyRemains,
            &format!(
                "a login for {host} is still read from {}",
                left.origin.shown()
            ),
            &format!(
                "run `fetchloom auth logout {}` again to remove it too",
                crate::suggested::shell_word(&logout.account)
            ),
        );
    }
    Ok(Some(Report::Logout {
        account: format!("site:{host}"),
        removed_from,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a key longer than windows credential manager keeps is told plainly, with the most it keeps
    /// and how to keep the key in fetchloom's own file instead.
    #[test]
    fn a_key_past_what_windows_keeps_says_so_plainly() {
        let too_long = || {
            std::io::Error::other(keyring::Error::TooLong(
                "password encoded as UTF-16".to_owned(),
                2_560,
            ))
        };
        let token = Saved::Token {
            token: "t".repeat(1_254),
        };
        let error = not_saved("lab.example", &token, &too_long(), "it");
        assert_eq!(
            error.message,
            "could not save the token for lab.example: it has 1,254 characters, and windows credential manager keeps at most 1,253"
        );
        assert!(
            error
                .help
                .is_some_and(|help| help.contains("FETCHLOOM_KEYRING=false")),
        );
        let cookies = Saved::Cookies {
            from: Taken::Browser("firefox".to_owned()),
            cookies: Vec::new(),
        };
        let error = not_saved("lab.example", &cookies, &too_long(), "them");
        assert_eq!(
            error.message,
            "could not save the cookies for lab.example: they take more than the 2,560 bytes windows credential manager keeps for one entry"
        );
    }

    /// a typo of an account's name never becomes a website's host, which a token would then go
    /// to, while a host a person names stays one.
    #[test]
    fn a_typo_of_an_account_is_no_website() {
        for typed in ["hff", "s2x", "kagle"] {
            let error = site_host(typed).unwrap_err();
            assert_eq!(error.kind, Kind::Usage, "{typed}");
            assert!(
                error
                    .help
                    .as_deref()
                    .is_some_and(|help| help.starts_with("did you mean `fetchloom auth login")),
                "{typed}: {error:?}"
            );
        }
        for (typed, host) in [
            ("data.example.org", "data.example.org"),
            ("localhost:8080", "localhost:8080"),
            ("nas", "nas"),
        ] {
            assert_eq!(site_host(typed).unwrap(), host, "{typed}");
        }
    }

    /// a path typed at a prompt reads `~` as the home folder, as a shell would, and loses the
    /// quotes a terminal puts around a file dragged into it.
    #[test]
    fn a_typed_path_reads_the_home_folder_and_drops_a_drags_quotes() {
        let home = std::path::Path::new("/home/ada");
        for (typed, path) in [
            ("~/dl/cookies.txt", "/home/ada/dl/cookies.txt"),
            ("'~/my cookies.txt' ", "/home/ada/my cookies.txt"),
            ("\"/tmp/my cookies.txt\"", "/tmp/my cookies.txt"),
            ("  cookies.txt", "cookies.txt"),
            ("~bob/cookies.txt", "~bob/cookies.txt"),
            ("'", "'"),
        ] {
            assert_eq!(
                typed_path(typed, Some(home)),
                std::path::PathBuf::from(path),
                "{typed}"
            );
        }
        assert_eq!(
            typed_path("~/cookies.txt", None),
            std::path::PathBuf::from("~/cookies.txt")
        );
    }

    /// a mac terminal escapes the spaces of a path dragged into it, which reads as written only
    /// where a file has that very name.
    #[cfg(unix)]
    #[test]
    fn a_dragged_path_with_escaped_spaces_finds_its_file() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("my cookies (1).txt");
        std::fs::write(&file, "x").unwrap();
        let typed = format!("{}/my\\ cookies\\ \\(1\\).txt ", folder.path().display());
        assert_eq!(typed_path(&typed, None), file);
        let named = folder.path().join("a\\b.txt");
        std::fs::write(&named, "x").unwrap();
        assert_eq!(typed_path(&named.display().to_string(), None), named);
    }

    /// a cookie's expiry reads as past or still to come, with its time on the day it falls.
    #[test]
    fn an_expiry_reads_as_past_or_to_come_with_its_time_on_the_day() {
        // 2026-11-14T10:00:00Z
        let now = 1_794_650_400;
        let saved = |expires: i64| Saved::Cookies {
            from: Taken::Browser("firefox".to_owned()),
            cookies: vec![crate::auth::site::Cookie {
                name: "session".to_owned(),
                value: "s".to_owned(),
                domain: "data.example.org".to_owned(),
                path: "/".to_owned(),
                secure: true,
                expires: Some(expires),
            }],
        };
        for (expires, said) in [
            (now + 30 * 86_400, ", the soonest expiring 2026-12-14"),
            (
                now + 4 * 3_600 + 30 * 60,
                ", the soonest expiring today at 14:30 UTC",
            ),
            (now - 3_600, ", the soonest expired today at 09:00 UTC"),
            (now - 3 * 86_400, ", the soonest expired 2026-11-11"),
        ] {
            assert_eq!(expiring(&saved(expires), moment(now)), said, "{expires}");
        }
        assert_eq!(
            expiring(
                &Saved::Token {
                    token: "t".to_owned()
                },
                moment(now)
            ),
            ""
        );
    }

    /// a cookies file named wrong is the person's to fix, as `usage`: one that is not there, a
    /// folder, or a file that is not text.
    #[test]
    fn a_cookies_file_typed_wrong_is_a_usage_error() {
        let context = crate::cli::Context::new(crate::output::Output::new(
            crate::output::Style {
                color: false,
                unicode: false,
                interactive: false,
                watched: false,
                links: false,
                accessible: false,
            },
            crate::output::Level::Quiet,
            false,
            false,
        ));
        let folder = tempfile::tempdir().unwrap();
        let binary = folder.path().join("junk.txt");
        std::fs::write(&binary, [0x7f, b'E', b'L', b'F', 0xff, 0xfe, 0, 1]).unwrap();
        for (path, said) in [
            (folder.path().join("nope.txt"), "there is no file"),
            (
                folder.path().to_path_buf(),
                "is a folder, not a cookies.txt file",
            ),
            (binary, "is not a text file"),
        ] {
            let Err(error) = from_file(&context, "127.0.0.1:8080", &path) else {
                panic!("{} was read", path.display());
            };
            assert_eq!(error.kind, Kind::Usage, "{error:?}");
            assert!(error.message.contains(said), "{error:?}");
        }
    }
}
