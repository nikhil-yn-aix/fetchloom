//! what can go wrong with a request, which failures deserve another try, and how long to wait.

use std::time::{Duration, SystemTime};

use reqwest::StatusCode;
use reqwest::header::{self, HeaderMap};
use url::Url;

use super::download::{Event, Fetch, Listener};
use super::{Net, Notice, Offline, address, host, pace};
use crate::error::{Error, Kind, site};
use crate::shown::Shown;
use crate::units;
use crate::work::Work;

/// tries after the first that a request gets once it stops making progress, when
/// `FETCHLOOM_RETRIES` says nothing.
pub(crate) const RETRIES: u32 = 4;
/// the most retries `FETCHLOOM_RETRIES` may ask for. each wait is a random part of a ceiling
/// that doubles up to a minute, so this many ride out about eight minutes without network.
pub(crate) const MOST_RETRIES: u32 = 20;
/// tries one request gets that each moved its file on by less than [`MOVING`], however often
/// progress earned tries back, so a server that sends a few bytes before every break still ends.
const MOST_TRIES: u32 = 50;
/// how much further than any try before a try must take its file to count toward no limit, so a
/// download that keeps moving keeps going. on a 2 Mbit/s link a connection that lasts five
/// seconds moves this much, while a server that breaks after a few kilobytes never does. a server
/// that breaks after just this much costs one request a MiB, as aria2's 1 MiB pieces do.
pub(super) const MOVING: u64 = 1 << 20;
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// the most the wait before a first retry takes. each retry after it may wait twice as long.
pub(super) const FIRST_WAIT: Duration = Duration::from_secs(1);
/// how many times a request waits for a rate limit to reset before those waits spend retries.
const LIMITED: u32 = 10;

pub(super) enum Failure {
    Final(Error),
    Transient {
        reason: String,
        retry_after: Option<Duration>,
        /// no answer came, for a reason this machine gave, as when its network is gone.
        unreachable: Option<Cut>,
    },
    /// the host's rate limit is used up and resets within [`pace::LONGEST`], after `wait`. the
    /// next try waits for the reset before it is sent, and spends none of the request's retries.
    Limited {
        reason: String,
        wait: Duration,
    },
}

/// a reason this machine gave for a try that got no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cut {
    /// no route to the host's network, or no network up, as on a machine without one.
    Route,
    /// no route to the proxy that carries the request, which says nothing of the host's network.
    Proxy,
    /// a lookup DNS could not answer for now.
    Lookup,
    /// no way to this one host, or an address this machine no longer has.
    Host,
}

/// what a cut shows this machine cannot reach. waiting does not bring it back where nobody
/// watches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unreached {
    /// anything: it has no route out of itself.
    Anything,
    /// the host's network, which it has no route to.
    Host,
}

impl Cut {
    /// what the cut shows this machine cannot reach. `routed` tells whether it has a route out of
    /// itself, if it can tell. no route to the host's network is the kernel's own verdict on the
    /// host. a failed lookup, or a proxy out of reach, shows nothing unless this machine has no
    /// route at all, since a lookup fails for now on a network too, as on a lab's own.
    fn unreached(self, routed: fn() -> Option<bool>) -> Option<Unreached> {
        match self {
            Cut::Host => None,
            _ if routed() == Some(false) => Some(Unreached::Anything),
            Cut::Route => Some(Unreached::Host),
            Cut::Proxy | Cut::Lookup => None,
        }
    }
}

impl Failure {
    /// the error a request ends with when it is tried no more: a retryable failure's reason as
    /// `kind`.
    pub(super) fn into_error(self, kind: Kind) -> Error {
        match self {
            Failure::Final(error) => error,
            Failure::Transient { reason, .. } | Failure::Limited { reason, .. } => {
                Error::new(kind, reason)
            }
        }
    }
}

/// counts the tries of one request and waits between them, as politely as the server asks.
pub(super) struct Retry<'a> {
    net: &'a Net,
    url: &'a Url,
    /// tries since the last one that made progress.
    attempt: u32,
    /// tries in all.
    tries: u32,
    /// tries that moved the file on by less than [`MOVING`], of which it gets [`MOST_TRIES`].
    spent: u32,
    /// the last try moved the file on by [`MOVING`] or more.
    moving: bool,
    /// a try moved the file on, which earned the tries back, so the count has no last try while
    /// the file keeps coming.
    earned: bool,
    limited: u32,
    /// what the run had heard from any host when this request's last try ended, or it began.
    heard: u64,
    /// waits in a row for the network to come back, which set how long the next one takes.
    lost: u32,
    /// told of each wait for another try, as a download's bar shows it.
    on: Option<Listener<'a>>,
    /// what retry lines call the request, when its caller names it.
    named: Option<&'a str>,
}

impl<'a> Retry<'a> {
    pub(super) fn new(net: &'a Net, url: &'a Url) -> Retry<'a> {
        Retry {
            net,
            url,
            attempt: 1,
            tries: 1,
            spent: 0,
            moving: false,
            earned: false,
            limited: 0,
            heard: net.heard(),
            lost: 0,
            on: None,
            named: None,
        }
    }

    /// tells `on` of each wait for another try.
    pub(super) fn telling(mut self, on: Listener<'a>) -> Retry<'a> {
        self.on = Some(on);
        self
    }

    /// the tries of the download `fetch`, told to `on`, whose retry lines name the file by its
    /// label, as its progress line does.
    pub(super) fn downloading(net: &'a Net, fetch: &'a Fetch, on: Listener<'a>) -> Retry<'a> {
        Retry::named(net, fetch).telling(on)
    }

    /// the tries of the request for `fetch`, whose retry lines name the file by its label when it
    /// has one.
    pub(super) fn named(net: &'a Net, fetch: &'a Fetch) -> Retry<'a> {
        Retry {
            named: fetch.label.as_deref(),
            ..Retry::new(net, &fetch.url)
        }
    }

    /// which try comes next, of how many it may get while none makes progress. the count is the
    /// retries left and, once it waited for the host's rate limit, the waits for it left too, so
    /// it never drops between a wait and a broken try. a host refusing for load is asked nothing
    /// more after a few refusals in a row, which caps it.
    fn numbered(&self) -> (u32, u32) {
        let retries = (self.net.retries + 1).saturating_sub(self.attempt);
        let waits = if self.limited > 0 {
            LIMITED.saturating_sub(self.limited)
        } else {
            0
        };
        let capped = self.tries + MOST_TRIES.saturating_sub(self.spent + 1);
        let mut most = (self.tries + retries + waits).min(capped);
        if let Some(left) = self.net.paces.refusals_left(&self.net.paced(self.url)) {
            most = most.min(self.tries + left.saturating_sub(1));
        }
        (self.tries, most.max(self.tries))
    }

    /// tells the bar that the next try goes out after `wait`, for the rate limit of `limit`'s
    /// host when it names one.
    fn tell(&self, wait: Duration, limit: Option<String>) {
        if let Some(on) = self.on {
            let (next, of) = self.numbered();
            let _ = on(Event::Retrying {
                next,
                of,
                wait,
                limit,
                open: self.earned,
            });
        }
    }

    /// the last try took the download `gained` bytes further than any before. any gain makes the
    /// tries count again from the first, and [`MOVING`] or more counts the try toward no limit.
    pub(super) fn moved(&mut self, gained: u64) {
        if gained > 0 {
            self.attempt = 1;
            self.earned = true;
        }
        self.moving = gained >= self.net.moving;
    }

    /// counts the try that just ended, which moved little unless [`Retry::moved`] said so, and
    /// notes what the run had heard by then.
    fn ended(&mut self) {
        if !std::mem::take(&mut self.moving) {
            self.spent += 1;
        }
        self.heard = self.net.heard();
        self.lost = 0;
    }

    /// a try got no answer for a reason this machine gave, `cut`, as [`Failure::Transient`] marks
    /// it. when [`Outage`]'s rule finds the network gone, the request waits for it and spends no
    /// try. otherwise the try is spent as [`Retry::wait`] spends any other. a machine that cannot
    /// reach the host, as [`Cut::unreached`] tells, ends with an error that names offline mode.
    /// where nobody watches and nothing answered this run, that happens at once, since a job's
    /// node that has no route there gets none by waiting.
    pub(super) async fn unreachable(
        &mut self,
        cut: Cut,
        reason: String,
        has_copy: bool,
    ) -> Result<(), Error> {
        let heard = self.net.heard();
        if heard != self.heard {
            return self.waiting(reason, None, (has_copy, false)).await;
        }
        let unreached = cut.unreached(self.net.routed);
        if let Some(unreached) = unreached
            && heard == 0
            && !self.net.watched
        {
            if unreached == Unreached::Anything {
                self.net.outage.found_none();
            }
            return Err(cut_off_from(self.url, unreached, &reason));
        }
        let lost = self.net.outage.lost(heard, tokio::time::Instant::now());
        // no retries asks for no waiting either
        if self.net.retries == 0 || lost.gone >= self.net.outage_wait {
            let waited = self.waiting(reason, None, (has_copy, false)).await;
            return waited.map_err(|error| match unreached {
                Some(unreached) if error.kind == Kind::NetworkUnreachable => {
                    let help = offline_help(self.url, unreached);
                    error.help(help)
                }
                _ => error,
            });
        }
        self.moving = false;
        self.lost += 1;
        let wait = outage_wait(self.net.first_wait, self.lost);
        tracing::debug!(%reason, ?wait, gone = ?lost.gone, "the network is gone, waiting for it");
        Work::add(&self.net.work.retries, 1);
        if lost.tell {
            (self.net.notify)(Notice::NetworkGone {
                longest: self.net.outage_wait,
            });
        }
        self.tell(wait, None);
        tokio::select! {
            () = self.net.outage.wait(wait, heard, || self.net.heard()) => Ok(()),
            () = self.net.stop.asked() => Err(interrupted(self.url)),
        }
    }

    /// counts a try a rate limit refused. the next one waits for the limit to reset and does not
    /// spend a retry, unless the host keeps refusing, but it is still one of the tries.
    pub(super) async fn limited(
        &mut self,
        reason: String,
        wait: Duration,
        has_copy: bool,
    ) -> Result<(), Error> {
        if self.limited >= LIMITED {
            // never sooner than the limit resets, which a try sent earlier would wait for
            return self.wait(reason, Some(wait), has_copy).await;
        }
        self.ended();
        self.limited += 1;
        self.tries += 1;
        tracing::debug!(%reason, ?wait, "rate limited, trying again once the limit resets");
        Work::add(&self.net.work.retries, 1);
        if self.on.is_none() {
            // the next try's request waits for the reset, and tells of it
            return Ok(());
        }
        // a download's bar tells of each wait, so a log hears of the first alone
        if self.limited == 1 {
            (self.net.notify)(Notice::Waiting {
                host: host(self.url).to_owned(),
                quota: None,
                window: None,
                wait,
            });
        }
        self.tell(wait, Some(host(self.url).to_owned()));
        tokio::select! {
            () = tokio::time::sleep(wait) => Ok(()),
            () = self.net.stop.asked() => Err(interrupted(self.url)),
        }
    }

    /// waits before the next try, or says why there is none. `has_copy` says the cache holds an
    /// earlier download, which `--offline` would use.
    pub(super) async fn wait(
        &mut self,
        reason: String,
        asked: Option<Duration>,
        has_copy: bool,
    ) -> Result<(), Error> {
        let silent = self.net.heard() == 0;
        self.waiting(reason, asked, (has_copy, silent)).await
    }

    /// [`Retry::wait`], whose error once no try is left says, when `silent`, that no host
    /// answered this run. a try [`Retry::unreachable`] waits after has a help of its own.
    async fn waiting(
        &mut self,
        reason: String,
        asked: Option<Duration>,
        (has_copy, silent): (bool, bool),
    ) -> Result<(), Error> {
        self.ended();
        if self.attempt > self.net.retries || self.spent >= MOST_TRIES {
            let through = self
                .net
                .wire()
                .ok()
                .and_then(|wire| wire.proxies.carrier(self.url));
            let error = gave_up(
                self.url,
                (self.tries, self.net.retries, self.net.idle),
                &reason,
                (has_copy, silent),
                through.as_ref(),
            );
            if self.limited == 0 {
                return Err(self.limit_said(error));
            }
            return Err(self.limit_said(error.detail(format!(
                "{} of them waited for {}'s rate limit to reset",
                self.limited,
                host(self.url)
            ))));
        }
        // a host that refused for load pauses its next request, and the wait says how long
        let paced = self.net.paced(self.url);
        if self.net.paces.busy(&paced) {
            return Err(self.limit_said(busy(self.url)));
        }
        let now = tokio::time::Instant::now().into_std();
        let asked = asked.max(self.net.paces.pause(&paced, now));
        let wait = backoff(self.net.first_wait, self.attempt, asked)
            .map_err(|asked| self.limit_said(rate_limited(self.url, asked)))?;
        self.attempt += 1;
        self.tries += 1;
        tracing::debug!(attempt = self.attempt, ?wait, %reason, "retrying");
        Work::add(&self.net.work.retries, 1);
        let (next, of) = self.numbered();
        (self.net.notify)(Notice::Retrying {
            host: host(self.url).to_owned(),
            what: self.named.map_or_else(|| tried(self.url), str::to_owned),
            reason,
            wait,
            next,
            of,
            waited: self.limited,
            open: self.earned,
        });
        self.tell(wait, None);
        tokio::select! {
            () = tokio::time::sleep(wait) => Ok(()),
            () = self.net.stop.asked() => Err(interrupted(self.url)),
        }
    }

    /// `error`, in its source's words when it is a rate limit that stopped a request no key went
    /// with. those words may name the key that lifts it.
    fn limit_said(&self, error: Error) -> Error {
        if error.kind != Kind::NetworkRateLimited || self.net.sends_key(self.url) {
            return error;
        }
        (self.net.rules.keyless_limit)(self.url, error)
    }

    /// waits before the next try after `failure`, as [`Retry::limited`], [`Retry::unreachable`]
    /// or [`Retry::wait`] does for its kind, or ends with its error when it is final.
    pub(super) async fn after(&mut self, failure: Failure, has_copy: bool) -> Result<(), Error> {
        match failure {
            Failure::Final(error) => Err(error),
            Failure::Limited { reason, wait } => self.limited(reason, wait, has_copy).await,
            Failure::Transient {
                reason,
                unreachable: Some(cut),
                ..
            } => self.unreachable(cut, reason, has_copy).await,
            Failure::Transient {
                reason,
                retry_after,
                ..
            } => self.wait(reason, retry_after, has_copy).await,
        }
    }
}

impl Net {
    /// [`refusal`], in the source's own words for a download it refused.
    pub(super) fn status_refusal(
        &self,
        url: &Url,
        status: StatusCode,
        headers: &HeaderMap,
    ) -> Failure {
        if status == StatusCode::NOT_FOUND
            && !self.sends_key(url)
            && let Some((repository, error)) = (self.rules.keyless)(url)
        {
            self.unkeyed.refused(&repository);
            return Failure::Final(error);
        }
        if matches!(
            status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
        ) && let Some(error) = (self.rules.refused_download)(url, status.as_u16())
        {
            return Failure::Final(error);
        }
        refusal(url, status, headers, self.rules.account_at)
    }

    /// how often a request that stops making progress is tried again, as `FETCHLOOM_RETRIES`
    /// sets it.
    pub(crate) fn with_retries(mut self, retries: u32) -> Net {
        self.retries = retries;
        self
    }

    /// how many requests go to one host at once, as `FETCHLOOM_HOST_JOBS` sets it.
    pub(crate) fn with_host_jobs(mut self, host_jobs: usize) -> Net {
        self.host_jobs = host_jobs.max(1);
        self
    }

    /// how long requests wait for a lost network before their tries count again: minutes when a
    /// person `watched`, as at a laptop joining wifi, and moments in a script or CI, where nobody
    /// watches. there a run that heard from no host on a machine with no route to it ends at
    /// once.
    pub(crate) fn with_watched(mut self, watched: bool) -> Net {
        self.watched = watched;
        self.outage_wait = if watched {
            LONGEST_OUTAGE
        } else {
            UNWATCHED_OUTAGE
        };
        self
    }

    /// how long a request waits for an answer and an answer may stay silent, as
    /// `FETCHLOOM_TIMEOUT` sets it. a connection gets at least the usual time to open.
    pub(crate) fn with_timeout(mut self, timeout: std::time::Duration) -> Net {
        self.idle = timeout;
        self.connect = super::CONNECT.max(timeout);
        self
    }
}

/// what a retry line names a request by when its caller names none: its link's last part, as a
/// file's name or an api's endpoint. lines for several requests to one host then tell their
/// counts apart.
fn tried(url: &Url) -> String {
    url.path_segments()
        .and_then(|mut segments| segments.rfind(|segment| !segment.is_empty()))
        .map_or_else(|| host(url).to_owned(), str::to_owned)
}

/// the error for a request to a host that asks its requests to start apart, and that refused so
/// many in a row for load that the run asks it nothing more.
pub(super) fn busy(url: &Url) -> Error {
    Error::new(
        Kind::NetworkRateLimited,
        format!(
            "{} refused one request after another because it is busy, so this run asks it nothing more",
            host(url)
        ),
    )
    .help("run the same command again later")
}

/// whether a status says the same request may succeed later.
pub(super) fn is_transient(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::REQUEST_TIMEOUT
            | StatusCode::TOO_EARLY
            | StatusCode::TOO_MANY_REQUESTS
            | StatusCode::INTERNAL_SERVER_ERROR
            | StatusCode::BAD_GATEWAY
            | StatusCode::SERVICE_UNAVAILABLE
            | StatusCode::GATEWAY_TIMEOUT
    )
}

pub(super) fn transient(reason: String) -> Failure {
    Failure::Transient {
        reason,
        retry_after: None,
        unreachable: None,
    }
}

/// a body from `url` that stopped short of `what` it held. reqwest calls every such break "error
/// decoding response body", which reads as a fault in the bytes, so the log alone keeps its words.
pub(super) fn broke(url: &Url, what: &str, err: &reqwest::Error) -> Failure {
    tracing::debug!(error = %super::with_causes(err), "the body stopped short");
    transient(format!(
        "the connection to {} broke partway through {what}",
        host(url)
    ))
}

/// a status that ends the download, or a transient failure to retry. a 429 whose limit resets
/// soon is waited out. one that resets later asks for that wait, which fails as a rate limit. a
/// 403 whose rate-limit headers say none remain is one too, as github answers a used-up limit.
pub(super) fn refusal(
    url: &Url,
    status: StatusCode,
    headers: &HeaderMap,
    account_at: fn(&str) -> Option<crate::account::Account>,
) -> Failure {
    let code = status.as_u16();
    let reason = || format!("{} answered {code}", host(url));
    if matches!(
        status,
        StatusCode::TOO_MANY_REQUESTS | StatusCode::FORBIDDEN
    ) {
        let wait = pace::used_up(&pace::limits(status, headers, SystemTime::now()));
        if let Some(wait) = wait.filter(|wait| *wait <= pace::LONGEST) {
            return Failure::Limited {
                reason: reason(),
                wait,
            };
        }
        if status == StatusCode::TOO_MANY_REQUESTS || wait.is_some() {
            return Failure::Transient {
                reason: reason(),
                retry_after: wait.or_else(|| retry_after(headers)),
                unreachable: None,
            };
        }
    }
    if is_transient(status) {
        return Failure::Transient {
            reason: reason(),
            retry_after: retry_after(headers),
            unreachable: None,
        };
    }
    let error = match status {
        StatusCode::NOT_FOUND | StatusCode::GONE => Error::new(
            Kind::ReferenceUnresolved,
            format!("{} has nothing at {} ({code})", host(url), Shown(url)),
        )
        .help(MOVED_HELP),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            let host = host(url).to_ascii_lowercase();
            let error = Error::new(
                Kind::AuthRequired,
                format!("{host} refused access to {} ({code})", Shown(url)),
            );
            // any other website is offered its own sign-in by `Net::refused` before this
            match account_at(&host) {
                Some(_) if url.scheme() != "https" => error.help(
                    "fetchloom sends a key only over https, so none goes with this http link: ask its owner for an https one",
                ),
                Some(account) => {
                    let command = account.command();
                    error
                        .help(format!("if it needs an account, sign in with `{command}`, then run the same command again"))
                        .needs(account, None)
                }
                None => error.help("check that the link opens in a browser. if it needs a login, ask its owner for a public link to pass to `fetchloom add` or `fetchloom get`"),
            }
        }
        StatusCode::PROXY_AUTHENTICATION_REQUIRED => proxy_login(
            url,
            address::carrier_of(url).as_ref(),
            headers
                .get(header::PROXY_AUTHENTICATE)
                .and_then(|value| value.to_str().ok()),
        ),
        // a redirect with an address fetchloom can go to was followed before this
        StatusCode::MOVED_PERMANENTLY
        | StatusCode::FOUND
        | StatusCode::SEE_OTHER
        | StatusCode::TEMPORARY_REDIRECT
        | StatusCode::PERMANENT_REDIRECT => Error::new(
            Kind::NetworkRefused,
            format!(
                "{} answered {code} for {}, a redirect that names no address fetchloom can follow",
                host(url),
                Shown(url)
            ),
        )
        .help("ask its owner for a direct download link"),
        _ => Error::new(
            Kind::NetworkStatus,
            format!("{} answered {code} for {}", host(url), Shown(url)),
        ),
    };
    Failure::Final(error)
}

/// the refusal of `answered`, which a redirect from `link` led to, on another host or port. it
/// names where the refusal came from and offers the sign-in for that host, with its own link to
/// ask for, since a website's key goes only with a request that starts at its host. `carried`
/// says a key saved for the link's host went with the request before the redirect.
pub(super) fn moved_refusal(
    link: &Url,
    answered: &Url,
    status: StatusCode,
    headers: &HeaderMap,
    carried: bool,
    account_at: fn(&str) -> Option<crate::account::Account>,
) -> Error {
    let named = |url: &Url| {
        let host = host(url).to_ascii_lowercase();
        match url.port_or_known_default() {
            Some(443) | None => host,
            Some(port) => format!("{host}:{port}"),
        }
    };
    let (first, refusing) = (named(link), named(answered));
    let error = Error::new(
        Kind::AuthRequired,
        format!(
            "{refusing} refused access to {} ({}) after {first} sent the request there",
            Shown(answered),
            status.as_u16()
        ),
    )
    .detail(format!("the link was {}", Shown(link)));
    let kept = if carried {
        format!(
            "the key saved for {first} went to it alone, since a website's key never follows a redirect to another host or port"
        )
    } else {
        "a website's key goes only with a request that starts at its host".to_owned()
    };
    let bearer = headers
        .get(header::WWW_AUTHENTICATE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_whitespace().next())
        .is_some_and(|scheme| scheme.trim_end_matches(',').eq_ignore_ascii_case("bearer"));
    let command = crate::account::Account::Login(refusing.clone()).command();
    let sign_in = if let Some(account) = account_at(host(answered)) {
        format!(
            "if it needs an account, sign in with `{}`",
            account.command()
        )
    } else if bearer {
        format!("if {refusing} needs a token, save it with `{command} --token`")
    } else {
        format!(
            "if {refusing} needs a sign-in, save it with `{command}` and --browser <name>, --cookies <file>, --token or --header <name>"
        )
    };
    error.help(format!(
        "{kept}. {sign_in}, then ask for {} itself",
        Shown(answered)
    ))
}

/// the error for a proxy on the way to `url`, `carrier` as this machine names it, that asked for
/// a login no other try would give it. a `scheme` other than basic most likely means a windows
/// sign-in. a tunnel's refusal names no scheme, so a relay for that sign-in is offered then on
/// windows alone.
fn proxy_login(url: &Url, carrier: Option<&address::Carrier>, scheme: Option<&str>) -> Error {
    const RELAY: &str = "it likely wants your windows sign-in, which fetchloom cannot send: run a local relay such as px or cntlm, and point HTTPS_PROXY and HTTP_PROXY at it";
    let given = carrier
        .filter(|carrier| carrier.login)
        .and_then(|carrier| carrier.variable);
    let message = match (carrier, given) {
        (Some(carrier), Some(variable)) => format!(
            "the proxy at {} refused the name and password in {variable} before it would reach {}",
            carrier.shown,
            host(url)
        ),
        (Some(carrier), None) => format!(
            "the proxy at {}, which {}, asked for a login before it would reach {}",
            carrier.shown,
            carrier.variable.map_or_else(
                || "the system's proxy settings name".to_owned(),
                |variable| format!("{variable} names")
            ),
            host(url)
        ),
        (None, _) => format!(
            "a proxy asked for a login before it would reach {}",
            host(url)
        ),
    };
    let basic = scheme.map(|scheme| {
        scheme
            .trim_start()
            .get(..5)
            .is_some_and(|word| word.eq_ignore_ascii_case("basic"))
    });
    let help = match (basic, given) {
        (Some(false), _) => RELAY.to_owned(),
        (_, Some(variable)) => format!("check the name and password in {variable}"),
        (None, None) if cfg!(windows) => format!(
            "{RELAY}. if it wants a name and password instead, give them in its address in both, as http://name:password@proxy.example.org:8080"
        ),
        (Some(true) | None, None) => "give it a name and password in its address, as http://name:password@proxy.example.org:8080, in HTTPS_PROXY and HTTP_PROXY".to_owned(),
    };
    Error::new(Kind::NetworkUnreachable, message).help(help)
}

/// the proxy that carries requests for `url` cannot be reached, for `reason`. no other try would
/// get further, and the site behind it is not to blame, so the help is about the proxy setting.
pub(super) fn proxy_down(url: &Url, carrier: &address::Carrier, reason: &str) -> Error {
    let (named, check) = if let Some(variable) = carrier.variable {
        (
            format!("which {variable} names"),
            format!("check {variable}, or unset {variable} to connect without a proxy"),
        )
    } else {
        let variable = if url.scheme() == "https" {
            "HTTPS_PROXY"
        } else {
            "HTTP_PROXY"
        };
        (
            "which the system's proxy settings name".to_owned(),
            format!(
                "check the system's proxy settings, or set {variable} to the proxy this network needs"
            ),
        )
    };
    Error::new(
        Kind::NetworkUnreachable,
        format!("{PROXY_DOWN}{}, {named}: {reason}", carrier.shown),
    )
    .help(format!(
        "{check}. `{}` lists the proxy settings",
        crate::suggested::anywhere("help environment")
    ))
}

/// how the error of a proxy that cannot be reached starts.
const PROXY_DOWN: &str = "could not reach the proxy at ";

/// whether `error` says a proxy cannot be reached, as [`proxy_down`] words it.
pub(crate) fn is_proxy_down(error: &Error) -> bool {
    error.kind == Kind::NetworkUnreachable && error.message.starts_with(PROXY_DOWN)
}

/// whether `err` ended a request before the proxy carrying it answered. a tunnel it refused or
/// asked a login for was answered: hyper-util keeps those errors private, so their words tell.
pub(super) fn before_proxy(err: &reqwest::Error) -> bool {
    if !err.is_connect() {
        return false;
    }
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(current) = cause {
        let text = current.to_string();
        if text.starts_with("tunnel error: ") {
            return text == "tunnel error: failed to create underlying connection";
        }
        cause = current.source();
    }
    true
}

/// the certificate error inside `error`, however many `io::Error`s wrap it. a direct connection
/// gets two, from tokio-rustls and hyper-rustls, and std's `source()` steps over both.
fn untrusted<'e>(mut error: &'e (dyn std::error::Error + 'static)) -> Option<&'e rustls::Error> {
    loop {
        if let Some(tls) = error.downcast_ref::<rustls::Error>() {
            return matches!(tls, rustls::Error::InvalidCertificate(_)).then_some(tls);
        }
        error = error.downcast_ref::<std::io::Error>()?.get_ref()?;
    }
}

/// a request that failed before any answer came, sorted into what to retry and what not to.
/// `carrier` is the proxy that carried it, when one did.
pub(super) fn classify(
    url: &Url,
    carrier: Option<&address::Carrier>,
    err: &reqwest::Error,
    mode: Offline,
) -> Failure {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(current) = cause {
        if let Some(parse) = current
            .downcast_ref::<hyper::Error>()
            .filter(|err| err.is_parse())
        {
            let said = parse.to_string();
            // hyper tells this cause apart by its words alone, without its server feature
            if said == "message head is too large" && carrier.is_none() {
                return Failure::Final(oversized(url));
            }
            return garbled(url, carrier, &said);
        }
        if let Some(reason) = current.downcast_ref::<address::Refused>() {
            return Failure::Final(refused(url, reason));
        }
        if current.is::<address::Offline>() {
            return Failure::Final(offline(url, mode, true));
        }
        if let Some(unknown) = current.downcast_ref::<address::Unknown>() {
            return Failure::Final(
                Error::new(
                    Kind::NetworkUnreachable,
                    format!("could not find {}: {unknown}", Shown(url)),
                )
                .help("check the link for a typo, and that this machine is online"),
            );
        }
        // a proxy refuses a tunnel with no login or a wrong one on every try. hyper-util keeps that
        // error's type private, so its own words are matched, never the link's
        if current.to_string() == "tunnel error: proxy authorization required" {
            return Failure::Final(proxy_login(url, carrier, None));
        }
        // a certificate the system does not trust fails the same way on every try. matched by
        // type: the text of the outer error holds the link, which may well say "certificate"
        if let Some(tls) = untrusted(current) {
            return Failure::Final(distrusted(url, tls));
        }
        cause = current.source();
    }
    if err.is_timeout() {
        transient(format!("the request to {} timed out", host(url)))
    } else if err.is_connect() {
        Failure::Transient {
            reason: unconnected(url, err),
            retry_after: None,
            unreachable: cut_off(err, carrier.is_some()),
        }
    } else if closed_early(err) {
        transient(format!(
            "{} closed the connection before answering",
            host(url)
        ))
    } else {
        transient(format!(
            "the request to {} failed: {}",
            host(url),
            deepest(err)
        ))
    }
}

/// what to do about a certificate no authority this machine trusts signed.
const UNSIGNED_HELP: &str = "check the link. if you trust that server, add its certificate to this machine's certificate store; behind a company proxy that inspects https, the proxy's certificate belongs there";

/// what to do about a certificate whose dates exclude now.
const CLOCK_HELP: &str = "check this machine's clock. if it is right, the server's certificate is out of date, and only whoever runs the server can renew it";

/// a certificate no authority this machine trusts signed, in plain words.
const UNSIGNED: &str =
    "no authority this machine trusts signed it, as with one a server signs itself";

/// a certificate an authority uses to sign others, sent as a server's own, in plain words.
const AUTHORITY: &str =
    "it is a certificate authority's own, as one a server signs itself often is";

/// what to do about a certificate only its server can replace.
const REPLACE_HELP: &str = "only whoever runs the server can replace its certificate";

/// the refusal of the certificate `url`'s host sent, saying in plain words what rustls found
/// wrong with it, and what to check.
fn distrusted(url: &Url, tls: &rustls::Error) -> Error {
    use rustls::CertificateError as Bad;
    let host = host(url);
    let day = |time: &rustls::pki_types::UnixTime| {
        let time = std::time::UNIX_EPOCH + Duration::from_secs(time.as_secs());
        units::timestamp(time)
            .get(..10)
            .unwrap_or_default()
            .to_owned()
    };
    let (why, help) = match tls {
        rustls::Error::InvalidCertificate(bad) => match bad {
            Bad::UnknownIssuer => (UNSIGNED.to_owned(), UNSIGNED_HELP),
            // webpki's reason for a certificate a server signed itself as its own authority,
            // as openssl's own makes one, which rustls passes on only as text
            Bad::Other(other) if other.0.to_string().contains("CaUsedAsEndEntity") => {
                (AUTHORITY.to_owned(), UNSIGNED_HELP)
            }
            Bad::Other(other) if cfg!(target_os = "macos") => apple(&other.0.to_string()),
            Bad::ExpiredContext { not_after, .. } => {
                (format!("it expired on {}", day(not_after)), CLOCK_HELP)
            }
            Bad::Expired => ("it expired".to_owned(), CLOCK_HELP),
            Bad::NotValidYetContext { not_before, .. } => (
                format!("it is not valid until {}", day(not_before)),
                CLOCK_HELP,
            ),
            Bad::NotValidYet => ("it is not valid yet".to_owned(), CLOCK_HELP),
            Bad::NotValidForNameContext { presented, .. } => (
                format!(
                    "it is for {}, not {host}",
                    units::listed(
                        &presented
                            .iter()
                            .map(|name| presented_name(name))
                            .collect::<Vec<_>>(),
                        "or"
                    )
                ),
                "check the link's host. if it is right, the server sends another site's certificate, and only whoever runs it can fix that",
            ),
            Bad::NotValidForName => (
                format!("it is for another host than {host}"),
                "check the link's host. if it is right, the server sends another site's certificate, and only whoever runs it can fix that",
            ),
            Bad::Revoked => (
                "the authority that signed it revoked it".to_owned(),
                REPLACE_HELP,
            ),
            _ => (tls.to_string(), UNSIGNED_HELP),
        },
        _ => (tls.to_string(), UNSIGNED_HELP),
    };
    Error::new(
        Kind::NetworkUnreachable,
        format!("{host} sent a certificate this machine does not trust: {why}"),
    )
    .help(help)
}

/// apple's reason for refusing a certificate in plain words. macos's verifier passes on the
/// reasons it has no rustls name for only as text ending in apple's code, as
/// `“127.0.0.1” certificate is not standards compliant: -67901`.
fn apple(said: &str) -> (String, &'static str) {
    let (reason, code) = said
        .rsplit_once(": ")
        .and_then(|(reason, code)| Some((reason, code.parse::<i32>().ok()?)))
        .map_or((said, None), |(reason, code)| (reason, Some(code)));
    match code {
        // errSecNotTrusted, errSecInvalidCertAuthority and errSecInvalidRoot
        Some(-67843 | -67826 | -67612) => (UNSIGNED.to_owned(), UNSIGNED_HELP),
        // errSecCertificateIsCA
        Some(-67902) => (AUTHORITY.to_owned(), UNSIGNED_HELP),
        // errSecCertificateExpired and errSecCertificateNotValidYet
        Some(-67818) => ("it expired".to_owned(), CLOCK_HELP),
        Some(-67819) => ("it is not valid yet".to_owned(), CLOCK_HELP),
        // errSecCertificateValidityPeriodTooLong, which apple's verifier calls not standards
        // compliant, as it does a certificate a server signs itself for years
        Some(-67901) => (
            "it stays valid for longer than macos allows a server's certificate".to_owned(),
            REPLACE_HELP,
        ),
        _ => (format!("macos refused it: {reason}"), UNSIGNED_HELP),
    }
}

/// a name a certificate states, as webpki words it, `DnsName("example.org")`, made plain.
fn presented_name(name: &str) -> String {
    name.split_once('(')
        .and_then(|(_, inner)| inner.strip_suffix(')'))
        .map_or(name, |inner| inner.trim_matches('"'))
        .to_owned()
}

/// whether the server hung up once the request went, before its answer: it closed or reset the
/// connection, as one under load or a cut on the way does.
fn closed_early(err: &reqwest::Error) -> bool {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(current) = cause {
        if current
            .downcast_ref::<hyper::Error>()
            .is_some_and(hyper::Error::is_incomplete_message)
        {
            return true;
        }
        if let Some(io) = current.downcast_ref::<std::io::Error>()
            && matches!(
                io.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::UnexpectedEof
            )
        {
            return true;
        }
        cause = current.source();
    }
    false
}

/// what went wrong, in the words of the innermost cause: reqwest's own words only say a request
/// failed, and name its link.
fn deepest(err: &reqwest::Error) -> String {
    let Some(mut cause) = std::error::Error::source(err) else {
        return without_link(err);
    };
    while let Some(next) = cause.source() {
        cause = next;
    }
    match cause.downcast_ref::<std::io::Error>() {
        Some(io) => crate::error::said(io),
        None => cause.to_string(),
    }
}

/// the cut `err` shows when this machine has no network: no route or network, an address it no
/// longer has, or a lookup DNS could not answer for now. a refusal or a silence could be one
/// host's. a request a proxy `carried` connects to the proxy alone, so a route it lacks is the
/// proxy's.
fn cut_off(err: &reqwest::Error, carried: bool) -> Option<Cut> {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(current) = cause {
        if current.is::<address::Unanswered>() {
            return Some(Cut::Lookup);
        }
        if let Some(cut) = current
            .downcast_ref::<std::io::Error>()
            .and_then(|io| cut_by(io.kind(), carried))
        {
            return Some(cut);
        }
        cause = current.source();
    }
    None
}

/// the cut a connection that failed with `kind` shows, `carried` by a proxy or not.
fn cut_by(kind: std::io::ErrorKind, carried: bool) -> Option<Cut> {
    match kind {
        std::io::ErrorKind::NetworkUnreachable | std::io::ErrorKind::NetworkDown if carried => {
            Some(Cut::Proxy)
        }
        std::io::ErrorKind::NetworkUnreachable | std::io::ErrorKind::NetworkDown => {
            Some(Cut::Route)
        }
        std::io::ErrorKind::HostUnreachable | std::io::ErrorKind::AddrNotAvailable => {
            Some(Cut::Host)
        }
        _ => None,
    }
}

/// why no connection to `url`'s host and port was made, naming both, since the port is often the
/// clue. a refusal means nothing listens there, or a firewall turns the connection away.
fn unconnected(url: &Url, err: &reqwest::Error) -> String {
    let at = match url.port_or_known_default() {
        Some(port) => format!("{}:{port}", host(url)),
        None => host(url).to_owned(),
    };
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(current) = cause {
        if current
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::ConnectionRefused)
        {
            return format!("{at} refused the connection");
        }
        cause = current.source();
    }
    format!("could not connect to {at}")
}

/// a reply that is not valid HTTP, with what the parser `said` of it. it is final from a server,
/// which sends the same reply every time, but tried again through a proxy, which can recover.
fn garbled(url: &Url, carrier: Option<&address::Carrier>, said: &str) -> Failure {
    if let Some(carrier) = carrier {
        return transient(format!(
            "the reply for {} through the proxy at {} is not valid HTTP: {said}",
            host(url),
            carrier.shown
        ));
    }
    Failure::Final(
        Error::new(
            Kind::NetworkStatus,
            format!("{} sent a reply that is not valid HTTP", host(url)),
        )
        .detail(said.to_owned())
        .help("check the link, its http or https and its port too. if the link is right, the server is broken, and only whoever runs it can fix it"),
    )
}

/// a reply whose head is larger than the http client reads, which its server sends the same on
/// every try: valid http, though far past what servers send.
fn oversized(url: &Url) -> Error {
    Error::new(
        Kind::NetworkStatus,
        format!(
            "{} sent a reply whose head is larger than fetchloom reads",
            host(url)
        ),
    )
    .detail(format!(
        "more than {} header lines, or a head too long to hold",
        super::MOST_HEADERS
    ))
    .help("check the link and its port. if the link is right, the server sends far more than servers do before a file, and only whoever runs it can fix that")
}

/// the error's text, with the link reqwest puts in it shown the way messages show links.
fn without_link(err: &reqwest::Error) -> String {
    let text = err.to_string();
    match err.url() {
        Some(link) => text.replace(link.as_str(), &Shown(link).to_string()),
        None => text,
    }
}

/// what to do about a link with nothing at it, as a project or a command line gives links.
/// `get`, which keeps no project, words its own.
pub(crate) const MOVED_HELP: &str = "check the link in a browser. if it moved, give the new link on the command line or as ref in data.toml";

pub(crate) fn offline(url: &Url, mode: Offline, pinned: bool) -> Error {
    if !pinned {
        // a new link has no fingerprint yet, so no cached file can stand in for it
        return Error::new(
            Kind::OfflineMissing,
            format!(
                "offline, and a new link must be downloaded once to learn its SHA-256: {}",
                Shown(url)
            ),
        )
        .help(mode.unlearned_help());
    }
    Error::new(
        Kind::OfflineMissing,
        format!("offline, and {} is not in the cache", Shown(url)),
    )
    .help(mode.missing_help("it"))
}

/// the error offline for a link a cache others write holds only by a download that may be someone
/// else's. whoever writes that cache could have said any bytes came from the link.
pub(crate) fn offline_unvouched(url: &Url, mode: Offline) -> Error {
    Error::new(
        Kind::OfflineMissing,
        format!(
            "offline, and {} is in this cache only by a download that may not be yours",
            Shown(url)
        ),
    )
    .detail(
        "a cache others write holds for you only the links you downloaded, since anyone who writes it could say any bytes came from a link",
    )
    .help(format!("{} to download it yourself", mode.retry()))
}

pub(super) fn refused(url: &Url, reason: &address::Refused) -> Error {
    let error = Error::new(
        Kind::NetworkRefused,
        format!("fetchloom will not follow {}: {reason}", Shown(url)),
    );
    if !matches!(url.scheme(), "http" | "https") {
        return error.help(format!(
            "use the https link to the file, if {} serves one",
            host(url)
        ));
    }
    let Some(allowed) = &reason.allowed else {
        return error.help("open the link in a browser to see where it leads");
    };
    let trusted = &reason.trusted_on_host;
    let error = if trusted.is_empty() {
        error
    } else {
        let (are, covered) = if trusted.len() == 1 {
            ("is", "that origin")
        } else {
            ("are", "those origins")
        };
        error.detail(format!(
            "only {} {are} trusted on {}, and trust covers {covered} alone",
            units::listed(trusted, "and"),
            host(url)
        ))
    };
    match reason.no_command {
        Some(address::NoCommand::Metadata) => return error.help(METADATA_HELP),
        Some(address::NoCommand::Unseen) => return error.help(UNSEEN_HELP),
        None => {}
    }
    let remedy = allowed.remedy(&url.origin());
    if trusted.is_empty() {
        return error.help(format!("if you trust that server, {remedy}"));
    }
    error.help(format!("to reach it too, {remedy}"))
}

/// the help for a link-local or metadata address. a cloned project may have asked for it, so no
/// command a person could paste lists it.
pub(crate) const METADATA_HELP: &str = concat!(
    "that is a link-local or cloud metadata address, where a cloud machine gives out its own keys, never a dataset, so fetchloom offers no command to let it through. to reach your own server there, list its origin in allowed_origins yourself, as ",
    site!("user/reference/environment/"),
    " says"
);

/// the help for a name of a private network only the proxy can look up. it may lead to a cloud's
/// metadata service, so no command a person could paste lists it.
const UNSEEN_HELP: &str = concat!(
    "it may lead to a cloud's metadata service, where a cloud machine gives out its own keys, so fetchloom offers no command to let it through. to reach your own server there, list its origin in allowed_origins yourself, as ",
    site!("user/reference/environment/"),
    " says"
);

pub(super) fn interrupted(url: &Url) -> Error {
    Error::new(
        Kind::Interrupted,
        format!("stopped while talking to {}", host(url)),
    )
}

/// the stop of a request to `url` before any answer came: while its connection was still
/// `connecting`, or while the host it reached had yet to answer, as no talk began.
pub(super) fn interrupted_unanswered(url: &Url, connecting: bool) -> Error {
    let host = host(url);
    let doing = if connecting {
        format!("connecting to {host}")
    } else {
        format!("waiting for {host} to answer")
    };
    Error::new(Kind::Interrupted, format!("stopped while {doing}"))
}

/// the error for `url` once its `tries` used up the `retries` it may get. each try may last the
/// `timeout`. `through` is the proxy that carries the request, if one does. `silent` says no host
/// answered or sent a byte this run, as on a network that drops what it does not let out. there
/// more tries reach nothing and what the cache holds is all there is.
fn gave_up(
    url: &Url,
    (tries, retries, timeout): (u32, u32, Duration),
    reason: &str,
    (has_copy, silent): (bool, bool),
    through: Option<&address::Carrier>,
) -> Error {
    let message = format!(
        "gave up on {} after {}: {reason}",
        host(url),
        units::count(u64::from(tries), "try", "tries")
    );
    let later = if has_copy {
        "run the same command again later, or add --offline to use the copy downloaded earlier"
    } else {
        "run the same command again later"
    };
    // the last answer says whose side the trouble is on
    let status = reason
        .rsplit_once("answered ")
        .and_then(|(_, code)| code.parse::<u16>().ok());
    if let Some((at, _)) = reason.split_once(" refused the connection") {
        return Error::new(Kind::NetworkUnreachable, message).help(format!(
            "nothing is listening at {at}, or a firewall turned the connection away: check that the server runs and the link names its port, then {later}"
        ));
    }
    match status {
        Some(429) => {
            return Error::new(Kind::NetworkRateLimited, message)
                .help(format!("{} is limiting requests; {later}", host(url)));
        }
        Some(500..=599) => {
            return Error::new(Kind::NetworkStatus, message)
                .help(format!("{} is having trouble; {later}", host(url)));
        }
        _ => {}
    }
    let error = Error::new(Kind::NetworkUnreachable, message);
    let check = match through.map(|carrier| carrier.variable) {
        Some(Some(variable)) => format!("check the connection and the proxy {variable} names"),
        Some(None) => "check the connection and the system's proxy settings".to_owned(),
        None => "check the connection".to_owned(),
    };
    let more = if retries < 10 { 10 } else { MOST_RETRIES };
    let help = if has_copy {
        format!("{check}, or add --offline to use the copy downloaded earlier")
    } else if silent {
        format!(
            "nothing answered this run, as on a network that drops connections it does not let out: {check}, then run the same command again. what the cache already holds needs no network: add --offline, or set FETCHLOOM_OFFLINE=1, to use it"
        )
    } else if retries >= MOST_RETRIES {
        format!("{check} and run the same command again")
    } else {
        format!(
            "{check} and run the same command again, with FETCHLOOM_RETRIES={more} to keep trying for up to {}",
            units::about(keeps_trying(more, timeout))
        )
    };
    match through {
        Some(_) => error.help(format!(
            "{help}. `{}` lists the proxy settings",
            crate::suggested::anywhere("help environment")
        )),
        None => error.help(help),
    }
}

/// what to do on a machine that cannot reach `url`'s host, as `unreached` says: what the cache
/// holds needs no network, where more tries would reach nothing.
fn offline_help(url: &Url, unreached: Unreached) -> String {
    let network = match unreached {
        Unreached::Anything => "a network".to_owned(),
        Unreached::Host => format!("a network that reaches {}", host(url)),
    };
    format!(
        "connect this machine to {network}, then run the same command again. what the cache already holds needs no network: add --offline, or set FETCHLOOM_OFFLINE=1, to use it"
    )
}

/// the error for a request to `url` from a machine that cannot reach its host, as `unreached`
/// says and `reason` showed: no other try reaches it.
fn cut_off_from(url: &Url, unreached: Unreached, reason: &str) -> Error {
    let message = match unreached {
        Unreached::Anything => format!(
            "this machine has no network, so {} cannot be reached",
            host(url)
        ),
        Unreached::Host => format!("this machine has no route to {}", host(url)),
    };
    Error::new(Kind::NetworkUnreachable, message)
        .detail(reason.to_owned())
        .help(offline_help(url, unreached))
}

fn rate_limited(url: &Url, asked: Duration) -> Error {
    Error::new(
        Kind::NetworkRateLimited,
        format!(
            "{} asked to wait {} before the next request",
            host(url),
            units::duration(asked)
        ),
    )
    .help("run the same command again later")
}

/// how long `retries` may keep a request trying: the waits between them, as they take on
/// average, half of each ceiling [`backoff`] draws from, and each try, which may last the
/// `timeout` when its server stays silent.
fn keeps_trying(retries: u32, timeout: Duration) -> Duration {
    let waits: Duration = (1..=retries)
        .map(|attempt| {
            FIRST_WAIT
                .saturating_mul(1 << attempt.saturating_sub(1).min(6))
                .min(LONGEST_WAIT)
                / 2
        })
        .sum();
    waits.saturating_add(timeout.saturating_mul(retries))
}

/// how long to wait before the next try: a random share of a ceiling that doubles each try from
/// `first`, never less than the server asked. a server asking for over a minute is an error.
fn backoff(first: Duration, attempt: u32, asked: Option<Duration>) -> Result<Duration, Duration> {
    if let Some(asked) = asked
        && asked > LONGEST_WAIT
    {
        return Err(asked);
    }
    let ceiling = first
        .saturating_mul(1 << attempt.saturating_sub(1).min(6))
        .min(LONGEST_WAIT);
    let jitter = ceiling.mul_f64(fastrand::f64());
    Ok(jitter.max(asked.unwrap_or_default()))
}

pub(super) fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    retry_after_with(headers, SystemTime::now)
}

fn retry_after_with(headers: &HeaderMap, now: impl FnOnce() -> SystemTime) -> Option<Duration> {
    let value = headers.get(header::RETRY_AFTER)?.to_str().ok()?.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let when = httpdate::parse_http_date(value).ok()?;
    Some(when.duration_since(now()).unwrap_or_default())
}

/// how long requests wait for a lost network before their tries count again, while a person
/// watches. a laptop rejoins its wifi within seconds of waking and a vpn reconnects within a
/// minute, while a home router takes one to three minutes to restart; past five, a person is
/// better told than kept waiting.
pub(super) const LONGEST_OUTAGE: Duration = Duration::from_mins(5);
/// the same where nobody watches, as in a script or CI: long enough for a blip, short enough
/// that a job without a network fails soon.
const UNWATCHED_OUTAGE: Duration = Duration::from_secs(30);
/// the most one wait for the network takes before the request tries again, so a download goes
/// on within seconds of the network coming back even when nothing else is asking.
const LONGEST_OUTAGE_WAIT: Duration = Duration::from_secs(15);
/// how long the network stays silent before a person hears it is gone: long enough for another
/// host's first answer to show it works, as one does a moment into a run.
const TELL_OUTAGE_AFTER: Duration = Duration::from_secs(5);

/// what the run heard from the network, which tells a lost network from one host that is down.
///
/// the rule: a try that got no answer for a reason this machine gave finds the network gone when
/// no host answered or sent a byte since the request's last try ended. such reasons are no route,
/// no network, an address it no longer has, or a lookup DNS could not answer for now. that try
/// spends none of the request's tries. the request waits, each wait a random part of a ceiling
/// that doubles from a second up to 15 s, and goes on at once when any host answers. waiting
/// ends [`LONGEST_OUTAGE`] after the first such failure, or [`UNWATCHED_OUTAGE`] where nobody
/// watches, after which tries count as before. the person hears of the wait once the network
/// has been silent for [`TELL_OUTAGE_AFTER`]. a host that refused a connection answered, and a
/// host that cannot be reached while others answer is down alone, so both spend tries as before.
#[derive(Default)]
pub(super) struct Outage {
    /// answers from any host this run.
    answers: std::sync::atomic::AtomicU64,
    /// told of each answer, so requests waiting for the network go on as soon as one comes.
    back: tokio::sync::Notify,
    /// the outage under way, if one is.
    lost: std::sync::Mutex<Option<Gone>>,
    /// a request ended because this machine has no network, as [`Retry::unreachable`] found.
    none: std::sync::atomic::AtomicBool,
}

/// an outage: what the run had heard when it began, when that was, and whether a person heard
/// of it.
struct Gone {
    heard: u64,
    since: tokio::time::Instant,
    told: bool,
}

/// what a failure that found the network gone learned of the outage.
struct Lost {
    /// how long the network has been gone.
    gone: Duration,
    /// the network has been gone long enough to tell the person, who has not heard yet.
    tell: bool,
}

impl Outage {
    /// an answer came from some host, so the network works.
    pub(super) fn answered(&self) {
        self.answers
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.back.notify_waiters();
    }

    /// answers this run, which with the bytes it received tell whether the network was heard
    /// from since.
    pub(super) fn answers(&self) -> u64 {
        self.answers.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// a request found this machine has no network.
    fn found_none(&self) {
        self.none.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// whether a request found this machine has no network.
    pub(super) fn found_no_network(&self) -> bool {
        self.none.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// a failure at `now` found the network gone, with `heard` answers and bytes heard in all:
    /// the outage began with the first such failure since anything was heard.
    fn lost(&self, heard: u64, now: tokio::time::Instant) -> Lost {
        let mut lost = self
            .lost
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let outage = match &mut *lost {
            Some(outage) if outage.heard == heard => outage,
            _ => lost.insert(Gone {
                heard,
                since: now,
                told: false,
            }),
        };
        let gone = now.saturating_duration_since(outage.since);
        let tell = gone >= TELL_OUTAGE_AFTER && !outage.told;
        outage.told |= tell;
        Lost { gone, tell }
    }

    /// waits `wait` for the network, or less once an answer comes from any host after `heard`
    /// was heard, as `now_heard` tells.
    pub(super) async fn wait(&self, wait: Duration, heard: u64, now_heard: impl Fn() -> u64) {
        let back = self.back.notified();
        tokio::pin!(back);
        back.as_mut().enable();
        if now_heard() != heard {
            return;
        }
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = back => {}
        }
    }
}

/// how long the `lost`th wait in a row for the network takes: a random part of a ceiling that
/// doubles from `first` up to [`LONGEST_OUTAGE_WAIT`].
fn outage_wait(first: Duration, lost: u32) -> Duration {
    let ceiling = first
        .saturating_mul(1 << lost.saturating_sub(1).min(6))
        .min(LONGEST_OUTAGE_WAIT);
    ceiling.mul_f64(fastrand::f64())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// a network of one job, without keys or split downloads, that tells `notify` what it waits
    /// for.
    fn telling(notify: crate::net::Notify) -> Net {
        let options = crate::net::Options {
            offline: Offline::No,
            jobs: 1,
            credentials: Vec::new(),
            split: crate::net::Splitting::Never,
        };
        Net::new(options, Arc::default(), Arc::default(), notify)
    }

    /// a refusal of a link-local or metadata address, as a cloned data.toml may ask for, offers no
    /// command to paste. it says only where to read how to list an origin, whatever origins are
    /// trusted on its host. any other private address keeps its command.
    #[test]
    fn a_refusal_of_a_metadata_address_offers_no_command() {
        let typed = address::Typed::default();
        for (link, metadata) in [
            ("http://169.254.169.254/latest/meta-data/", true),
            ("http://[fd00:ec2::254]/latest/", true),
            ("http://10.0.0.5:9001/a.zip", false),
        ] {
            let url = Url::parse(link).unwrap();
            let reason = typed.check(&url).unwrap_err();
            let help = refused(&url, &reason).help.unwrap_or_default();
            assert_eq!(&*help == METADATA_HELP, metadata, "{link}: {help}");
            assert_eq!(
                !help.contains("allowed_origins http"),
                metadata,
                "{link}: {help}"
            );
            assert_eq!(
                !help.contains("FETCHLOOM_ALLOWED_ORIGINS"),
                metadata,
                "{link}: {help}"
            );
        }
        let url = Url::parse("http://169.254.169.254:8080/latest/").unwrap();
        let mut reason = address::Refused::new("it points at the private address 169.254.169.254");
        reason.allowed = Some(address::Allowed::default());
        reason.trusted_on_host = vec!["http://169.254.169.254".to_owned()];
        reason.no_command = Some(address::NoCommand::Metadata);
        let error = refused(&url, &reason);
        assert_eq!(error.details.len(), 1, "{:?}", error.details);
        assert_eq!(error.help.as_deref(), Some(METADATA_HELP));
    }

    /// a refusal also says how to reach this origin.
    #[test]
    fn a_refusal_names_every_origin_trusted_on_its_host() {
        let url = Url::parse("http://lab.local:9090/a.zip").unwrap();
        let mut reason = address::Refused::new("lab.local resolves only to private addresses");
        reason.allowed = Some(address::Allowed::default());
        reason.trusted_on_host = vec![
            "http://lab.local".to_owned(),
            "http://lab.local:8080".to_owned(),
            "https://lab.local".to_owned(),
        ];
        let error = refused(&url, &reason);
        assert_eq!(
            error.details,
            [
                "only http://lab.local, http://lab.local:8080 and https://lab.local are trusted on lab.local, and trust covers those origins alone"
            ]
        );
        let one_run = if cfg!(windows) {
            "run `$env:FETCHLOOM_ALLOWED_ORIGINS = 'http://lab.local:9090'` first for this terminal alone"
        } else {
            "put `FETCHLOOM_ALLOWED_ORIGINS=http://lab.local:9090` before the command for that run alone"
        };
        assert_eq!(
            error.help.as_deref(),
            Some(
                format!(
                    "to reach it too, save it with `fetchloom settings set allowed_origins http://lab.local:9090`, or {one_run}"
                )
                .as_str()
            )
        );
    }

    /// a redirect that names no address fetchloom can go to, as one with no Location or an
    /// unreadable one, is a property of the link: no retry follows it, so it is refused as a
    /// link that leads nowhere fetchloom goes, never told to run again.
    #[test]
    fn a_redirect_without_a_usable_address_is_refused_not_retried() {
        let url = Url::parse("http://127.0.0.1:8731/b8.bin").unwrap();
        for status in [
            StatusCode::MOVED_PERMANENTLY,
            StatusCode::FOUND,
            StatusCode::SEE_OTHER,
            StatusCode::TEMPORARY_REDIRECT,
            StatusCode::PERMANENT_REDIRECT,
        ] {
            let Failure::Final(error) = refusal(
                &url,
                status,
                &HeaderMap::new(),
                crate::source::access::account_at,
            ) else {
                panic!("a {status} with no address must not be retried");
            };
            assert_eq!(error.kind, Kind::NetworkRefused, "{status}");
            assert_eq!(
                error.message,
                format!(
                    "127.0.0.1 answered {} for http://127.0.0.1:8731/b8.bin, a redirect that names no address fetchloom can follow",
                    status.as_u16()
                )
            );
            assert_eq!(
                error.help.as_deref(),
                Some("ask its owner for a direct download link")
            );
        }
        let Failure::Final(error) = refusal(
            &url,
            StatusCode::NOT_MODIFIED,
            &HeaderMap::new(),
            crate::source::access::account_at,
        ) else {
            panic!("a 304 is no redirect");
        };
        assert_eq!(error.kind, Kind::NetworkStatus);
    }

    /// a 401 or 403 from a known account's host over plain http says keys go only over https and
    /// offers no sign-in, since no key would go with that link; over https it offers the sign-in.
    #[test]
    fn a_known_hosts_refusal_offers_a_sign_in_only_over_https() {
        for status in [StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN] {
            let refused = |link: &str| {
                let url = Url::parse(link).unwrap();
                let Failure::Final(error) = refusal(
                    &url,
                    status,
                    &HeaderMap::new(),
                    crate::source::access::account_at,
                ) else {
                    panic!("a {status} to {link} must not be retried");
                };
                assert_eq!(error.kind, Kind::AuthRequired, "{link}");
                error
            };
            let plain = refused("http://huggingface.co/datasets/acme/notes/resolve/main/a.csv");
            assert_eq!(
                plain.help.as_deref(),
                Some(
                    "fetchloom sends a key only over https, so none goes with this http link: ask its owner for an https one"
                )
            );
            assert!(plain.need.is_none(), "{status}");
            let secure = refused("https://huggingface.co/datasets/acme/notes/resolve/main/a.csv");
            assert_eq!(
                secure.help.as_deref(),
                Some(
                    "if it needs an account, sign in with `fetchloom auth login hf`, then run the same command again"
                )
            );
            assert!(secure.need.is_some(), "{status}");
        }
    }

    /// once a try moved the file on, which earned the tries back, a retry line counts no last
    /// try, since more follow while the file keeps coming; before, it counts toward the last.
    #[tokio::test(start_paused = true)]
    async fn a_retry_after_progress_counts_no_last_try() {
        use std::sync::Mutex;

        let url = Url::parse("https://example.org/file").unwrap();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let kept = heard.clone();
        let net = telling(Arc::new(move |notice| {
            if let Notice::Retrying { next, of, open, .. } = notice {
                kept.lock().unwrap().push((next, of, open));
            }
        }))
        .with_retries(1);
        let mut retry = Retry::new(&net, &url);
        retry.wait("broke".to_owned(), None, false).await.unwrap();
        retry.moved(1);
        retry.wait("broke".to_owned(), None, false).await.unwrap();
        assert_eq!(*heard.lock().unwrap(), [(2, 2, false), (3, 3, true)]);
    }

    /// a try that moved the file on counts the tries from the first again; one that moved nothing
    /// leaves the count, so a stalled download stops at its retries.
    #[test]
    fn a_try_that_moved_nothing_keeps_counting() {
        let url = Url::parse("https://example.org/file").unwrap();
        let net = telling(Arc::new(|_| {}));
        let mut retry = Retry::new(&net, &url);
        retry.attempt = 3;
        retry.moved(0);
        assert_eq!(retry.attempt, 3);
        retry.moved(1);
        assert_eq!(retry.attempt, 1);
    }

    #[test]
    fn a_permanent_http_status_says_what_to_do_without_retrying() {
        let url = Url::parse("https://example.org/data.csv").unwrap();
        for code in [400, 402, 418, 422, 451] {
            let status = StatusCode::from_u16(code).unwrap();
            let Failure::Final(error) = refusal(
                &url,
                status,
                &HeaderMap::new(),
                crate::source::access::account_at,
            ) else {
                panic!("a permanent HTTP {code} must not be retried");
            };
            assert_eq!(error.kind, Kind::NetworkStatus);
            let help = error.help.as_deref();
            assert!(
                help.is_some_and(|text| text.contains("browser")),
                "HTTP {code} needs a next step, got {help:?}"
            );
            assert!(!help.unwrap().contains("retry"), "{help:?}");
        }
    }

    #[test]
    fn retry_after_reads_seconds_and_dates() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_hours(1);
        let mut headers = HeaderMap::new();
        assert_eq!(retry_after_with(&headers, || now), None);
        headers.insert(header::RETRY_AFTER, "7".parse().unwrap());
        assert_eq!(
            retry_after_with(&headers, || now),
            Some(Duration::from_secs(7))
        );
        headers.insert(
            header::RETRY_AFTER,
            "Thu, 01 Jan 1970 00:00:00 GMT".parse().unwrap(),
        );
        assert_eq!(
            retry_after_with(&headers, || now),
            Some(Duration::ZERO),
            "a date in the past means now"
        );
    }

    #[test]
    fn only_statuses_that_can_recover_are_retried() {
        let url = Url::parse("https://example.org/list").unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(header::RETRY_AFTER, "3".parse().unwrap());
        for code in [408, 425, 500, 502, 503, 504] {
            let status = StatusCode::from_u16(code).unwrap();
            assert!(is_transient(status), "{code}");
            let Failure::Transient {
                reason,
                retry_after,
                ..
            } = refusal(&url, status, &headers, crate::source::access::account_at)
            else {
                panic!("HTTP {code} must retry");
            };
            assert!(reason.contains(&code.to_string()));
            assert_eq!(retry_after, Some(Duration::from_secs(3)));
        }
        for (code, kind) in [
            (401, Kind::AuthRequired),
            (403, Kind::AuthRequired),
            (404, Kind::ReferenceUnresolved),
            (410, Kind::ReferenceUnresolved),
            (501, Kind::NetworkStatus),
            (505, Kind::NetworkStatus),
        ] {
            let status = StatusCode::from_u16(code).unwrap();
            assert!(!is_transient(status), "{code}");
            let Failure::Final(error) =
                refusal(&url, status, &headers, crate::source::access::account_at)
            else {
                panic!("HTTP {code} must not retry");
            };
            assert_eq!(error.kind, kind);
            assert!(error.message.contains(&code.to_string()));
            assert!(error.help.is_some());
        }
    }

    #[test]
    fn a_429_uses_the_reset_budget_or_falls_back_to_retry_after() {
        let url = Url::parse("https://example.org/list").unwrap();
        assert!(is_transient(StatusCode::TOO_MANY_REQUESTS));
        let mut headers = HeaderMap::new();
        assert!(matches!(
            refusal(
                &url,
                StatusCode::TOO_MANY_REQUESTS,
                &headers,
                crate::source::access::account_at
            ),
            Failure::Transient {
                retry_after: None,
                ..
            }
        ));
        headers.insert(header::RETRY_AFTER, "120".parse().unwrap());
        assert!(matches!(
            refusal(
                &url,
                StatusCode::TOO_MANY_REQUESTS,
                &headers,
                crate::source::access::account_at
            ),
            Failure::Limited { .. }
        ));
        headers.insert(header::RETRY_AFTER, "121".parse().unwrap());
        let Failure::Transient { retry_after, .. } = refusal(
            &url,
            StatusCode::TOO_MANY_REQUESTS,
            &headers,
            crate::source::access::account_at,
        ) else {
            panic!("a reset beyond the rate limit budget must not wait");
        };
        assert_eq!(retry_after, Some(Duration::from_secs(121)));
    }

    /// github answers a used-up limit with a 403 as well as a 429, its rate-limit headers saying
    /// so; a 403 with requests left is a refusal of access, as any other is.
    #[test]
    fn a_403_whose_limit_is_used_up_is_a_rate_limit() {
        let url = Url::parse("https://api.github.com/repos/lab/data/git/blobs/e69d").unwrap();
        let answered = |remaining: &str, reset: &str| {
            let mut headers = HeaderMap::new();
            headers.insert("x-ratelimit-remaining", remaining.parse().unwrap());
            headers.insert("x-ratelimit-reset", reset.parse().unwrap());
            refusal(
                &url,
                StatusCode::FORBIDDEN,
                &headers,
                crate::source::access::account_at,
            )
        };
        let Failure::Limited { wait, .. } = answered("0", "30") else {
            panic!("a limit that resets soon is waited out");
        };
        assert_eq!(wait, Duration::from_secs(30));
        let Failure::Transient { retry_after, .. } = answered("0", "3600") else {
            panic!("a limit that resets later asks for that wait");
        };
        assert_eq!(retry_after, Some(Duration::from_hours(1)));
        let Failure::Final(error) = answered("12", "3600") else {
            panic!("a 403 with requests left is final");
        };
        assert_eq!(error.kind, Kind::AuthRequired);
    }

    #[test]
    fn retry_after_ignores_invalid_values_and_reads_a_future_http_date() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_hours(1);
        let mut headers = HeaderMap::new();
        for value in ["nonsense", "-1", "1.5", "18446744073709551616", ""] {
            headers.insert(header::RETRY_AFTER, value.parse().unwrap());
            assert_eq!(retry_after_with(&headers, || now), None, "{value}");
        }
        headers.insert(
            header::RETRY_AFTER,
            header::HeaderValue::from_bytes(b"\xff").unwrap(),
        );
        assert_eq!(retry_after_with(&headers, || now), None);
        headers.insert(header::RETRY_AFTER, "  60  ".parse().unwrap());
        assert_eq!(
            retry_after_with(&headers, || now),
            Some(Duration::from_secs(60))
        );
        headers.insert(
            header::RETRY_AFTER,
            "Thu, 01 Jan 1970 01:02:00 GMT".parse().unwrap(),
        );
        assert_eq!(
            retry_after_with(&headers, || now),
            Some(Duration::from_mins(2))
        );
    }

    #[test]
    fn backoff_accepts_sixty_seconds_but_never_exceeds_it() {
        for attempt in [0, 1, 7, 100, u32::MAX] {
            assert!(backoff(FIRST_WAIT, attempt, None).unwrap() <= Duration::from_secs(60));
            assert_eq!(
                backoff(FIRST_WAIT, attempt, Some(Duration::from_secs(60))),
                Ok(Duration::from_secs(60))
            );
            assert_eq!(
                backoff(FIRST_WAIT, attempt, Some(Duration::from_millis(60_001))),
                Err(Duration::from_millis(60_001))
            );
        }
        // a server's shorter wait is kept as it asked, also where tests wait nothing of their own
        for first in [FIRST_WAIT, Duration::ZERO] {
            assert_eq!(
                backoff(first, 1, Some(Duration::from_secs(5))),
                Ok(Duration::from_secs(5))
            );
        }
    }

    /// the error's help also says what a refusal means.
    #[test]
    fn a_refused_connection_names_its_host_and_port() {
        let refusing = crate::test_ports::Refusing::new().unwrap();
        let port = refusing.address.port();
        let url = Url::parse(&format!("http://127.0.0.1:{port}/x.csv")).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        // fetchloom installs the crypto provider only once it goes online, and a test may run
        // in a process of its own; no proxy, so the refusal is the port's own
        let _ = crate::net::tls_provider().install_default();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let err = runtime
            .block_on(client.get(url.clone()).send())
            .unwrap_err();
        let Failure::Transient { reason, .. } = classify(&url, None, &err, Offline::No) else {
            panic!("a refusal is tried again")
        };
        assert_eq!(reason, format!("127.0.0.1:{port} refused the connection"));
        let error = gave_up(
            &url,
            (5, RETRIES, crate::net::TIMEOUT),
            &reason,
            (false, false),
            None,
        );
        assert_eq!(
            error.help.as_deref(),
            Some(
                format!("nothing is listening at 127.0.0.1:{port}, or a firewall turned the connection away: check that the server runs and the link names its port, then run the same command again later")
                    .as_str()
            )
        );
    }

    /// a server that takes the request and hangs up before answering, as one under load or a
    /// cut through a middlebox does, is told in plain words, with no library text or link.
    #[test]
    fn a_connection_closed_before_the_answer_is_told_plainly() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!(
            "http://{}/flaky/s3.bin",
            listener.local_addr().unwrap()
        ))
        .unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut head = [0; 1024];
            let _ = std::io::Read::read(&mut stream, &mut head);
        });
        let _ = crate::net::tls_provider().install_default();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let err = crate::test_support::block_on(client.get(url.clone()).send()).unwrap_err();
        server.join().unwrap();
        let Failure::Transient { reason, .. } = classify(&url, None, &err, Offline::No) else {
            panic!("a connection closed before its answer is tried again: {err:?}");
        };
        assert_eq!(reason, "127.0.0.1 closed the connection before answering");
    }

    #[test]
    fn exhausting_retries_offers_the_copy_or_more_tries() {
        let url = Url::parse("https://example.org/list").unwrap();
        for has_copy in [false, true] {
            let error = gave_up(
                &url,
                (RETRIES + 1, RETRIES, crate::net::TIMEOUT),
                "connection broke",
                (has_copy, false),
                None,
            );
            assert_eq!(error.kind, Kind::NetworkUnreachable);
            assert!(error.message.contains("5 tries"));
            assert!(error.message.contains("connection broke"));
            let help = error.help.unwrap();
            assert_eq!(help.contains("--offline"), has_copy, "{help}");
            assert_eq!(help.contains("FETCHLOOM_RETRIES"), !has_copy, "{help}");
        }
    }

    #[test]
    fn a_rate_limited_request_that_gives_up_counts_every_try() {
        use crate::test_support::block_on;

        let url = Url::parse("https://example.org/file").unwrap();
        let net = telling(Arc::new(|_| {})).with_retries(0);
        let mut retry = Retry::new(&net, &url);
        // a server that answers every request with a 429 whose limit resets at once
        let mut sent = 1;
        let error = loop {
            match block_on(retry.limited(
                "example.org answered 429".to_owned(),
                Duration::ZERO,
                false,
            )) {
                Ok(()) => sent += 1,
                Err(error) => break error,
            }
        };
        assert_eq!(sent, LIMITED + 1);
        assert!(
            error.message.contains(&format!("after {sent} tries:")),
            "{}",
            error.message
        );
        assert_eq!(
            error.details,
            ["10 of them waited for example.org's rate limit to reset"]
        );
    }

    #[test]
    fn a_certificate_error_is_found_however_deep_io_errors_wrap_it() {
        use std::io;
        let tls = || rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer);
        // the shape of a direct https connection: tokio-rustls, then hyper-rustls
        let direct = io::Error::other(io::Error::new(io::ErrorKind::InvalidData, tls()));
        assert!(super::untrusted(&direct).is_some());
        let proxied = io::Error::new(io::ErrorKind::InvalidData, tls());
        assert!(super::untrusted(&proxied).is_some());
        let other = io::Error::other(io::Error::new(
            io::ErrorKind::InvalidData,
            rustls::Error::DecryptError,
        ));
        assert!(
            super::untrusted(&other).is_none(),
            "only certificates count"
        );
        let reset = io::Error::new(io::ErrorKind::ConnectionReset, "reset by peer");
        assert!(super::untrusted(&reset).is_none());
    }

    /// the request ends at once, with words for a person behind a proxy that inspects https. the
    /// server's certificate, from tests/fixtures/tls, signs itself, so no system trusts it.
    #[test]
    fn a_certificate_this_machine_does_not_trust_ends_the_request_and_says_why() {
        use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
        let _ = crate::net::tls_provider().install_default();
        let fixture = |name: &str| {
            let tls = crate::test_paths::workspace().join("tests/fixtures/tls");
            std::fs::read(tls.join(name)).unwrap()
        };
        let config = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(fixture("self-signed.der"))],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(fixture("self-signed.key.der"))),
            )
            .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!(
            "https://{}/data.csv",
            listener.local_addr().unwrap()
        ))
        .unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let connection = rustls::ServerConnection::new(std::sync::Arc::new(config)).unwrap();
            let mut tls = rustls::StreamOwned::new(connection, stream);
            // the handshake runs until the client refuses the certificate
            let _ = std::io::Read::read(&mut tls, &mut [0; 1]);
        });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let err = crate::test_support::block_on(client.get(url.clone()).send()).unwrap_err();
        server.join().unwrap();
        let Failure::Final(error) = classify(&url, None, &err, Offline::No) else {
            panic!("an untrusted certificate would be tried again: {err:?}");
        };
        assert_eq!(error.kind, Kind::NetworkUnreachable);
        // macos holds a server's certificate to apple's rules before it asks who signed it, and
        // the fixture, valid for a century, breaks them
        let (why, help) = if cfg!(target_os = "macos") {
            (
                "it stays valid for longer than macos allows a server's certificate",
                REPLACE_HELP,
            )
        } else {
            (UNSIGNED, UNSIGNED_HELP)
        };
        assert_eq!(
            error.message,
            format!("127.0.0.1 sent a certificate this machine does not trust: {why}")
        );
        assert_eq!(error.help.as_deref(), Some(help));
    }

    /// apple's reasons, which macos's verifier passes on as text ending in apple's code, are said
    /// in plain words, and one with a code fetchloom does not know as apple's own words alone.
    #[test]
    fn a_certificate_macos_refuses_is_told_in_plain_words() {
        let cases = [
            (
                "“127.0.0.1” certificate is not standards compliant: -67901",
                "it stays valid for longer than macos allows a server's certificate",
                REPLACE_HELP,
            ),
            (
                "“lab.example” certificate is not trusted: -67843",
                UNSIGNED,
                UNSIGNED_HELP,
            ),
            (
                "“lab.example” certificate is expired: -67818",
                "it expired",
                CLOCK_HELP,
            ),
            (
                "“lab.example” certificate is a CA: -67902",
                AUTHORITY,
                UNSIGNED_HELP,
            ),
            (
                "“lab.example” certificate name is not permitted: -67900",
                "macos refused it: “lab.example” certificate name is not permitted",
                UNSIGNED_HELP,
            ),
            (
                "certificate is not valid for server authentication",
                "macos refused it: certificate is not valid for server authentication",
                UNSIGNED_HELP,
            ),
        ];
        for (said, why, help) in cases {
            assert_eq!(apple(said), (why.to_owned(), help), "{said}");
        }
    }

    /// what rustls finds wrong with a certificate is said in plain words, with a date where it
    /// matters, never as rustls's own names for its reasons.
    #[test]
    fn a_refused_certificate_says_what_is_wrong_with_it_plainly() {
        use rustls::CertificateError as Bad;
        #[derive(Debug)]
        struct Webpki;
        impl std::fmt::Display for Webpki {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("CaUsedAsEndEntity")
            }
        }
        impl std::error::Error for Webpki {}
        let url = Url::parse("https://127.0.0.1:8443/data.csv").unwrap();
        let day = |secs| rustls::pki_types::UnixTime::since_unix_epoch(Duration::from_secs(secs));
        let cases = [
            (
                Bad::ExpiredContext {
                    time: day(1_795_206_835),
                    not_after: day(1_795_120_434),
                },
                "it expired on 2026-11-19",
                CLOCK_HELP,
            ),
            (
                Bad::NotValidForNameContext {
                    expected: rustls::pki_types::ServerName::try_from("127.0.0.1").unwrap(),
                    presented: vec!["DnsName(\"other.example\")".to_owned()],
                },
                "it is for other.example, not 127.0.0.1",
                "check the link's host. if it is right, the server sends another site's certificate, and only whoever runs it can fix that",
            ),
            (
                Bad::Other(rustls::OtherError(std::sync::Arc::new(Webpki))),
                "it is a certificate authority's own, as one a server signs itself often is",
                UNSIGNED_HELP,
            ),
        ];
        for (bad, why, help) in cases {
            let error = distrusted(&url, &rustls::Error::InvalidCertificate(bad));
            assert_eq!(
                error.message,
                format!("127.0.0.1 sent a certificate this machine does not trust: {why}")
            );
            assert_eq!(error.help.as_deref(), Some(help), "{why}");
        }
    }

    /// the error gives no retry advice, and a proxy from the system's settings comes with the
    /// variable that would replace them.
    #[test]
    fn a_proxy_that_cannot_be_reached_is_named_with_where_it_was_set() {
        let url = Url::parse("https://data.example.org/iris.csv").unwrap();
        let system = address::Proxies::with_lookup("http://system.lab:8080", |_, _| {
            Box::pin(async { None })
        });
        let carrier = system.carrier(&url).unwrap();
        let error = proxy_down(&url, &carrier, "it refused the connection");
        assert_eq!(error.kind, Kind::NetworkUnreachable);
        assert_eq!(
            error.message,
            "could not reach the proxy at http://system.lab:8080, which the system's proxy settings name: it refused the connection"
        );
        assert_eq!(
            error.help.as_deref(),
            Some(
                "check the system's proxy settings, or set HTTPS_PROXY to the proxy this network needs. `fetchloom help environment` lists the proxy settings"
            )
        );
    }

    /// the setting named is the one for the link's scheme, with where the proxy settings are
    /// listed. a link the proxy does not carry, as one `NO_PROXY` names, says nothing of a proxy.
    #[test]
    fn running_out_of_tries_through_a_proxy_names_its_setting() {
        let url = Url::parse("http://data.example.org/iris.csv").unwrap();
        let system = address::Proxies::with_lookup("http://system.lab:8080", |_, _| {
            Box::pin(async { None })
        });
        let carrier = system.carrier(&url);
        let help = |through| {
            gave_up(
                &url,
                (RETRIES + 1, RETRIES, crate::net::TIMEOUT),
                "connection broke",
                (false, false),
                through,
            )
            .help
            .unwrap_or_default()
        };
        let proxied = help(carrier.as_ref());
        assert!(
            proxied.starts_with("check the connection and the system's proxy settings and run the same command again")
                && proxied.ends_with("`fetchloom help environment` lists the proxy settings"),
            "{proxied}"
        );
        let direct = help(None);
        assert!(!direct.contains("proxy"), "{direct}");
    }

    /// the reply here is a status line with a control character, which a server sends the same
    /// every time. the error names the host and does not blame this machine's connection.
    #[test]
    fn a_reply_that_is_not_http_is_the_servers_and_is_asked_once() {
        use crate::net::api::Api;
        use crate::net::scripted::serve;

        let garbled = b"HTTP/1.1 200 \x01bad\r\nContent-Length: 2\r\n\r\nok".to_vec();
        let (url, asked) = serve(vec![garbled; (RETRIES + 1) as usize]);
        let net = telling(Arc::new(|_| {}));
        net.typed(&url);
        let error = crate::test_support::block_on(net.get(&url)).unwrap_err();
        assert_eq!(error.kind, Kind::NetworkStatus, "{}", error.message);
        assert_eq!(
            error.message,
            "127.0.0.1 sent a reply that is not valid HTTP"
        );
        let help = error.help.unwrap_or_default();
        assert!(!help.contains("connection"), "{help}");
        assert_eq!(asked.lock().unwrap().len(), 1);
    }

    /// a reply with more header lines than the client reads is valid http all the same: the error
    /// says its head is too large, not that it is no http, and asks once.
    #[test]
    fn a_reply_with_too_many_headers_says_its_head_is_too_large() {
        use std::fmt::Write as _;

        use crate::net::api::Api;
        use crate::net::scripted::serve;

        let mut head = String::from("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n");
        for line in 0..150 {
            let _ = write!(head, "X-Line-{line}: v\r\n");
        }
        let reply = format!("{head}\r\nok").into_bytes();
        let (url, asked) = serve(vec![reply; (RETRIES + 1) as usize]);
        let net = telling(Arc::new(|_| {}));
        net.typed(&url);
        let error = crate::test_support::block_on(net.get(&url)).unwrap_err();
        assert_eq!(error.kind, Kind::NetworkStatus, "{}", error.message);
        assert_eq!(
            error.message,
            "127.0.0.1 sent a reply whose head is larger than fetchloom reads"
        );
        assert_eq!(
            error.details,
            ["more than 100 header lines, or a head too long to hold"]
        );
        assert_eq!(asked.lock().unwrap().len(), 1);
    }

    /// the proxy may have sent the bad reply and can recover, and the retry names the proxy.
    #[test]
    fn a_reply_that_is_not_http_through_a_proxy_is_tried_again() {
        let url = Url::parse("http://data.example.org/iris.csv").unwrap();
        let system = address::Proxies::with_lookup("http://system.lab:8080", |_, _| {
            Box::pin(async { None })
        });
        let carrier = system.carrier(&url);
        let Failure::Transient { reason, .. } = garbled(&url, carrier.as_ref(), "bad status")
        else {
            panic!("a reply through a proxy must be tried again");
        };
        assert_eq!(
            reason,
            "the reply for data.example.org through the proxy at http://system.lab:8080 is not valid HTTP: bad status"
        );
    }

    #[test]
    fn running_out_of_tries_says_whose_side_the_trouble_is_on() {
        let url = Url::parse("https://example.org/list").unwrap();
        let limited = gave_up(
            &url,
            (RETRIES + 1, RETRIES, crate::net::TIMEOUT),
            "example.org answered 429",
            (false, false),
            None,
        );
        assert_eq!(limited.kind, Kind::NetworkRateLimited);
        assert!(limited.help.unwrap().contains("limiting requests"));
        let down = gave_up(
            &url,
            (RETRIES + 1, RETRIES, crate::net::TIMEOUT),
            "example.org answered 503",
            (true, false),
            None,
        );
        assert_eq!(down.kind, Kind::NetworkStatus);
        let help = down.help.unwrap();
        assert!(
            help.contains("having trouble") && help.contains("--offline"),
            "{help}"
        );
    }

    #[test]
    fn retry_waits_can_be_interrupted_without_waiting_for_the_deadline() {
        use crate::test_support::block_on;

        let url = Url::parse("https://example.org/list").unwrap();
        let net = telling(Arc::new(|_| {}));
        net.stop.ask();
        let mut retry = Retry::new(&net, &url);
        let error = block_on(retry.wait("busy".to_owned(), Some(Duration::from_secs(60)), false))
            .unwrap_err();
        assert_eq!(error.kind, Kind::Interrupted);
        assert_eq!(net.work.counts().retries, 1);
        retry.attempt = RETRIES + 1;
        let error = block_on(retry.wait("still busy".to_owned(), None, true)).unwrap_err();
        assert_eq!(error.kind, Kind::NetworkUnreachable);
        assert!(error.help.unwrap().contains("--offline"));
        assert_eq!(net.work.counts().retries, 1);
    }

    /// a try that moves the file a MiB further counts toward no limit, while one that moves it
    /// less, as a server that breaks after a few bytes does, still counts.
    #[test]
    fn only_tries_that_move_the_file_little_count_toward_the_most_in_all() {
        use crate::test_support::block_on;

        let url = Url::parse("https://example.org/file").unwrap();
        let net = telling(Arc::new(|_| {}));
        // a stop ends each wait at once, after the try is granted
        net.stop.ask();
        let mut retry = Retry::new(&net, &url);
        retry.attempt = RETRIES + 1;
        retry.spent = MOST_TRIES - 1;
        for _ in 0..3 {
            retry.moved(MOVING);
            let error = block_on(retry.wait("broke".to_owned(), None, false)).unwrap_err();
            assert_eq!(error.kind, Kind::Interrupted, "the try was not counted");
        }
        retry.moved(MOVING - 1);
        let error = block_on(retry.wait("broke".to_owned(), None, false)).unwrap_err();
        assert_eq!(error.kind, Kind::NetworkUnreachable);
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_gets_the_retries_the_setting_allows() {
        use std::sync::Mutex;

        let url = Url::parse("https://example.org/file").unwrap();
        for retries in [0, 2, MOST_RETRIES] {
            let heard = Arc::new(Mutex::new(Vec::new()));
            let kept = heard.clone();
            let net = telling(Arc::new(move |notice| {
                if let Notice::Retrying { host, next, of, .. } = notice {
                    kept.lock().unwrap().push((host, next, of));
                }
            }))
            .with_retries(retries);
            let mut retry = Retry::new(&net, &url);
            let error = loop {
                if let Err(error) = retry.wait("broke".to_owned(), None, false).await {
                    break error;
                }
            };
            let tries = retries + 1;
            let said = if tries == 1 {
                "after 1 try:".to_owned()
            } else {
                format!("after {tries} tries:")
            };
            assert!(error.message.contains(&said), "{}", error.message);
            let heard = heard.lock().unwrap();
            let expected: Vec<_> = (2..=tries)
                .map(|next| ("example.org".to_owned(), next, tries))
                .collect();
            assert_eq!(*heard, expected);
        }
    }

    /// arXiv answered 503 without a `Retry-After`, so the retry waits the pause the refusal set
    /// rather than a second, and says so; once it refuses four in a row, no request goes.
    #[tokio::test(start_paused = true)]
    async fn a_paced_host_refusing_for_load_is_waited_for_then_asked_nothing_more() {
        use std::sync::Mutex;

        let url = Url::parse("https://export.arxiv.org/api/query").unwrap();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let kept = heard.clone();
        let net = telling(Arc::new(move |notice| {
            if let Notice::Retrying { wait, .. } = notice {
                kept.lock().unwrap().push(wait);
            }
        }))
        .with_rules(crate::source::rules());
        let name = net.paced(&url);
        let now = || tokio::time::Instant::now().into_std();
        let answer = |status, sent, share| pace::Answered {
            status,
            sent,
            at: now(),
            share,
        };
        let sent = net.pace(&url).await.unwrap().sent;
        net.paces
            .answered(&name, &answer(StatusCode::SERVICE_UNAVAILABLE, sent, 1.0));
        let mut retry = Retry::new(&net, &url);
        retry
            .wait("export.arxiv.org answered 503".to_owned(), None, false)
            .await
            .unwrap();
        assert_eq!(*heard.lock().unwrap(), [Duration::from_secs(6)]);
        // each refused request is sent once the pause the last one set ends
        for _ in 0..3 {
            let sent = net.pace(&url).await.unwrap().sent;
            net.paces
                .answered(&name, &answer(StatusCode::TOO_MANY_REQUESTS, sent, 0.0));
        }
        let stopped = retry
            .wait("export.arxiv.org answered 429".to_owned(), None, false)
            .await
            .unwrap_err();
        assert_eq!(heard.lock().unwrap().len(), 1, "no wait before stopping");
        let refused = net.pace(&url).await.unwrap_err();
        for error in [stopped, refused] {
            assert_eq!(error.kind, Kind::NetworkRateLimited);
            assert_eq!(
                error.message,
                "export.arxiv.org refused one request after another because it is busy, so this run asks it nothing more"
            );
        }
    }

    /// a paced host refusing for load is asked nothing more after four refusals in a row, so each
    /// retry is numbered of four, whatever the retries would allow.
    #[tokio::test(start_paused = true)]
    async fn a_paced_host_refusing_for_load_numbers_its_tries_of_four() {
        use std::sync::Mutex;

        let url = Url::parse("https://export.arxiv.org/api/query").unwrap();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let kept = heard.clone();
        let net = telling(Arc::new(move |notice| {
            if let Notice::Retrying { next, of, .. } = notice {
                kept.lock().unwrap().push((next, of));
            }
        }))
        .with_retries(10)
        .with_rules(crate::source::rules());
        let name = net.paced(&url);
        let mut retry = Retry::new(&net, &url);
        let refused = loop {
            let sent = net.pace(&url).await.unwrap().sent;
            let answer = pace::Answered {
                status: StatusCode::TOO_MANY_REQUESTS,
                sent,
                at: tokio::time::Instant::now().into_std(),
                share: 0.0,
            };
            net.paces.answered(&name, &answer);
            if let Err(error) = retry.wait("429".to_owned(), None, false).await {
                break error;
            }
        };
        assert_eq!(refused.kind, Kind::NetworkRateLimited);
        assert_eq!(*heard.lock().unwrap(), [(2, 4), (3, 4), (4, 4)]);
    }

    /// a request that waited for a host's rate limit and then broke never shows fewer tries in
    /// all than it showed before: the waits it has left count until they are spent.
    #[tokio::test(start_paused = true)]
    async fn the_tries_a_request_shows_never_count_down() {
        use std::sync::Mutex;

        let url = Url::parse("https://example.org/file").unwrap();
        let net = telling(Arc::new(|_| {}));
        let shown = Mutex::new(Vec::new());
        let on = |event| {
            if let Event::Retrying { next, of, .. } = event {
                shown.lock().unwrap().push((next, of));
            }
            Ok(())
        };
        let mut retry = Retry::new(&net, &url).telling(&on);
        retry
            .limited("limited".to_owned(), Duration::from_secs(1), false)
            .await
            .unwrap();
        retry.wait("broke".to_owned(), None, false).await.unwrap();
        retry.wait("broke".to_owned(), None, false).await.unwrap();
        let shown = shown.lock().unwrap();
        assert_eq!(shown.len(), 3);
        assert_eq!(shown[0], (2, RETRIES + LIMITED + 1), "the waits left count");
        assert!(
            shown
                .windows(2)
                .all(|pair| pair[0].0 < pair[1].0 && pair[0].1 <= pair[1].1),
            "{shown:?}"
        );
    }

    /// a 429 that outlasts the waits for its limit says, in its first retry line, which request
    /// it is and that the tries before it waited, so a count that starts at 12 explains itself.
    #[tokio::test(start_paused = true)]
    async fn the_first_retry_after_rate_limit_waits_counts_them() {
        use std::sync::Mutex;

        let url = Url::parse("https://example.org/data/file.bin").unwrap();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let kept = heard.clone();
        let net = telling(Arc::new(move |notice| {
            if let Notice::Retrying {
                what,
                next,
                of,
                waited,
                ..
            } = notice
            {
                kept.lock().unwrap().push((what, next, of, waited));
            }
        }));
        let mut retry = Retry::new(&net, &url);
        for _ in 0..=LIMITED {
            retry
                .limited("example.org answered 429".to_owned(), Duration::ZERO, false)
                .await
                .unwrap();
        }
        assert_eq!(
            *heard.lock().unwrap(),
            [(
                "file.bin".to_owned(),
                LIMITED + 2,
                LIMITED + RETRIES + 1,
                LIMITED
            )]
        );
    }

    /// a network whose loss each request hears of, as a closure records it: `gone` for each
    /// line about a lost network, `retry` for each warning about another try.
    fn told() -> (Net, std::sync::Arc<std::sync::Mutex<Vec<&'static str>>>) {
        use std::sync::Mutex;

        let heard = Arc::new(Mutex::new(Vec::new()));
        let kept = heard.clone();
        let net = telling(Arc::new(move |notice| {
            let said = match notice {
                Notice::NetworkGone { .. } => "gone",
                Notice::Retrying { .. } => "retry",
                Notice::Waiting { .. } => "waiting",
            };
            kept.lock().unwrap().push(said);
        }));
        (net, heard)
    }

    /// a host this machine cannot reach while another host answers is down alone, so its tries
    /// are spent as before and nobody hears of a lost network.
    #[tokio::test(start_paused = true)]
    async fn a_host_unreachable_while_others_answer_spends_its_tries() {
        let url = Url::parse("https://example.org/file").unwrap();
        let (net, heard) = told();
        let mut retry = Retry::new(&net, &url);
        let mut ended = None;
        for _ in 0..1000 {
            net.outage.answered();
            let tried = retry.unreachable(
                Cut::Host,
                "could not connect to example.org:443".to_owned(),
                false,
            );
            if let Err(error) = tried.await {
                ended = Some(error);
                break;
            }
        }
        let error = ended.expect("the request never gave up");
        assert_eq!(error.kind, Kind::NetworkUnreachable);
        assert!(
            error
                .message
                .contains(&format!("after {} tries", RETRIES + 1)),
            "{}",
            error.message
        );
        assert!(!heard.lock().unwrap().contains(&"gone"));
    }

    /// with no host heard from, a request that cannot reach its host waits for the network
    /// without spending tries and says so once; its tries count again once the network has been
    /// gone for the longest wait.
    #[tokio::test(start_paused = true)]
    async fn a_lost_network_is_waited_for_until_the_longest_wait() {
        let url = Url::parse("https://example.org/file").unwrap();
        let (net, heard) = told();
        let mut retry = Retry::new(&net, &url);
        let began = tokio::time::Instant::now();
        let mut ended = None;
        for _ in 0..1000 {
            let tried = retry.unreachable(
                Cut::Route,
                "could not connect to example.org:443".to_owned(),
                false,
            );
            if let Err(error) = tried.await {
                ended = Some(error);
                break;
            }
        }
        let error = ended.expect("the request never gave up");
        assert!(began.elapsed() >= LONGEST_OUTAGE);
        assert!(
            error
                .message
                .contains(&format!("after {} tries", RETRIES + 1)),
            "{}",
            error.message
        );
        let heard = heard.lock().unwrap();
        assert_eq!(heard.iter().filter(|said| **said == "gone").count(), 1);
        assert_eq!(heard.first(), Some(&"gone"));
    }

    /// with no retries a lost network is not waited for either, and where nobody watches the
    /// wait for a network lost partway is short: the request gives up once it has passed, after
    /// its tries.
    #[tokio::test(start_paused = true)]
    async fn a_lost_network_waits_only_as_long_as_retries_and_watching_allow() {
        let url = Url::parse("https://example.org/file").unwrap();
        for (retries, watched, longest) in [
            (0, true, Duration::ZERO),
            (RETRIES, false, UNWATCHED_OUTAGE),
        ] {
            let (net, heard) = told();
            let net = net.with_retries(retries).with_watched(watched);
            net.outage.answered();
            let mut retry = Retry::new(&net, &url);
            let began = tokio::time::Instant::now();
            let error = loop {
                let tried = retry.unreachable(
                    Cut::Route,
                    "could not connect to example.org:443".to_owned(),
                    false,
                );
                if let Err(error) = tried.await {
                    break error;
                }
            };
            let waited = began.elapsed();
            assert!(waited >= longest, "{retries}: {waited:?}");
            assert!(
                waited < longest + Duration::from_mins(2),
                "{retries}: {waited:?}"
            );
            assert!(
                error.message.contains(&format!(
                    "after {}",
                    units::count(u64::from(retries) + 1, "try", "tries")
                )),
                "{}",
                error.message
            );
            assert_eq!(
                heard.lock().unwrap().contains(&"gone"),
                retries > 0,
                "{retries}"
            );
        }
    }

    /// a request that times out on every try while no host answered or sent a byte this run gives
    /// up naming offline use rather than more tries. this is the case behind a firewall that
    /// drops what it does not let out. one on a network some host answered on keeps offering
    /// more tries.
    #[tokio::test(start_paused = true)]
    async fn timing_out_with_nothing_heard_names_offline_use() {
        let url = Url::parse("https://example.org/file").unwrap();
        for heard in [false, true] {
            let (net, _) = told();
            if heard {
                net.outage.answered();
            }
            let mut retry = Retry::new(&net, &url);
            let error = loop {
                let tried = retry.wait(
                    "the request to example.org timed out".to_owned(),
                    None,
                    false,
                );
                if let Err(error) = tried.await {
                    break error;
                }
            };
            let help = error.help.unwrap_or_default().to_string();
            assert_eq!(help.contains("add --offline"), !heard, "{help}");
            assert_eq!(help.contains("FETCHLOOM_RETRIES="), heard, "{help}");
        }
    }

    /// the hint's promise of more tries is what the waits between them take on average.
    #[test]
    fn running_out_of_tries_offers_more_for_as_long_as_they_take() {
        let url = Url::parse("https://example.org/list").unwrap();
        let help = |retries, timeout| {
            gave_up(
                &url,
                (retries + 1, retries, timeout),
                "connection broke",
                (false, false),
                None,
            )
            .help
            .unwrap_or_default()
            .to_string()
        };
        // ten tries' waits average 151.5 s, and each try may take the timeout on top
        assert_eq!(
            keeps_trying(10, Duration::from_secs(30)),
            Duration::from_millis(451_500)
        );
        assert_eq!(
            help(RETRIES, crate::net::TIMEOUT),
            "check the connection and run the same command again, with FETCHLOOM_RETRIES=10 to keep trying for up to about 8 min"
        );
        assert_eq!(
            help(RETRIES, Duration::from_secs(1)),
            "check the connection and run the same command again, with FETCHLOOM_RETRIES=10 to keep trying for up to about 3 min"
        );
        assert_eq!(
            help(10, crate::net::TIMEOUT),
            "check the connection and run the same command again, with FETCHLOOM_RETRIES=20 to keep trying for up to about 20 min"
        );
        assert_eq!(
            help(MOST_RETRIES, crate::net::TIMEOUT),
            "check the connection and run the same command again"
        );
    }

    /// a try that fails before another host first answers tells nobody of a lost network, since
    /// that answer comes a moment later and shows the network works.
    #[tokio::test(start_paused = true)]
    async fn a_moment_without_answers_is_no_lost_network_to_tell_of() {
        let url = Url::parse("https://example.org/file").unwrap();
        let (net, heard) = told();
        let mut retry = Retry::new(&net, &url);
        let mut waiting =
            std::pin::pin!(retry.unreachable(Cut::Route, "no route".to_owned(), false));
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(waiting.as_mut().poll(&mut context).is_pending());
        net.outage.answered();
        assert!(waiting.as_mut().poll(&mut context).is_ready());
        assert!(heard.lock().unwrap().is_empty());
    }

    /// a job that heard from no host ends its request at once where this machine has no route to
    /// the host's network, or none out of itself: waiting brings no route to a node without one.
    /// the error says which, names offline mode, which uses what the cache holds, and offers no
    /// more tries. no network at all is noted, so the run's fallback hosts are not asked.
    #[tokio::test(start_paused = true)]
    async fn a_job_with_no_route_to_its_host_ends_at_once_and_names_offline() {
        let url = Url::parse("https://example.org/file").unwrap();
        let nowhere = "this machine has no network, so example.org cannot be reached";
        let no_route = "this machine has no route to example.org";
        for (cut, routed, said) in [
            (
                Cut::Route,
                (|| Some(true)) as fn() -> Option<bool>,
                no_route,
            ),
            (Cut::Route, || None, no_route),
            (Cut::Route, || Some(false), nowhere),
            (Cut::Lookup, || Some(false), nowhere),
            (Cut::Proxy, || Some(false), nowhere),
        ] {
            let (mut net, heard) = told();
            net.routed = routed;
            let net = net.with_watched(false);
            let mut retry = Retry::new(&net, &url);
            let began = tokio::time::Instant::now();
            let error = retry
                .unreachable(
                    cut,
                    "could not connect to example.org:443".to_owned(),
                    false,
                )
                .await
                .unwrap_err();
            assert_eq!(began.elapsed(), Duration::ZERO, "{cut:?}");
            assert_eq!(error.kind, Kind::NetworkUnreachable, "{cut:?}");
            assert_eq!(error.message, said, "{cut:?}");
            assert_eq!(error.details, ["could not connect to example.org:443"]);
            let help = error.help.unwrap_or_default();
            assert!(
                help.contains("add --offline, or set FETCHLOOM_OFFLINE=1"),
                "{help}"
            );
            assert!(!help.contains("FETCHLOOM_RETRIES"), "{help}");
            assert!(
                heard.lock().unwrap().is_empty(),
                "{cut:?}: no wait to tell of"
            );
            // the rest of the run's fallback hosts are skipped until any host answers
            assert_eq!(net.has_no_network(), said == nowhere, "{cut:?}");
            net.outage.answered();
            assert!(!net.has_no_network(), "{cut:?}");
        }
    }

    /// a lookup that failed for now, or a proxy out of reach, is a moment's trouble and is waited
    /// for, as is one host out of reach. this holds on a machine with a route out, as on a lab's
    /// own network, or where it cannot tell.
    #[tokio::test(start_paused = true)]
    async fn a_job_with_a_route_out_waits_for_a_lookup_that_failed() {
        let url = Url::parse("http://mirror.lab/file").unwrap();
        for (cut, routed) in [
            (Cut::Lookup, (|| Some(true)) as fn() -> Option<bool>),
            (Cut::Lookup, || None),
            (Cut::Proxy, || Some(true)),
            (Cut::Proxy, || None),
            (Cut::Host, || Some(false)),
        ] {
            let (mut net, _) = told();
            net.routed = routed;
            let net = net.with_watched(false);
            let mut retry = Retry::new(&net, &url);
            let mut waiting = std::pin::pin!(retry.unreachable(cut, "no answer".to_owned(), false));
            let mut context = std::task::Context::from_waker(std::task::Waker::noop());
            assert!(waiting.as_mut().poll(&mut context).is_pending(), "{cut:?}");
        }
    }

    /// a connection a proxy carries opens to the proxy alone, so a route it lacks is the proxy's.
    #[test]
    fn no_route_on_a_proxied_request_lies_with_the_proxy() {
        use std::io::ErrorKind;
        assert_eq!(
            cut_by(ErrorKind::NetworkUnreachable, false),
            Some(Cut::Route)
        );
        assert_eq!(
            cut_by(ErrorKind::NetworkUnreachable, true),
            Some(Cut::Proxy)
        );
        assert_eq!(cut_by(ErrorKind::NetworkDown, true), Some(Cut::Proxy));
        assert_eq!(cut_by(ErrorKind::HostUnreachable, true), Some(Cut::Host));
        assert_eq!(cut_by(ErrorKind::ConnectionRefused, false), None);
    }

    /// a person watching may bring the network back, so a run they watch waits for it; once its
    /// tries run out with no route to the host, the help names offline mode rather than more
    /// tries. a lookup that failed on a machine with a route keeps the help a lost connection gets.
    #[tokio::test(start_paused = true)]
    async fn a_watched_run_without_a_route_ends_naming_offline() {
        let url = Url::parse("https://example.org/file").unwrap();
        for (cut, routed, offline) in [
            (Cut::Route, (|| Some(true)) as fn() -> Option<bool>, true),
            (Cut::Lookup, || Some(false), true),
            (Cut::Lookup, || Some(true), false),
        ] {
            let (mut net, _) = told();
            net.routed = routed;
            let net = net.with_retries(0);
            let mut retry = Retry::new(&net, &url);
            let error = retry
                .unreachable(
                    cut,
                    "could not connect to example.org:443".to_owned(),
                    false,
                )
                .await
                .unwrap_err();
            assert!(
                error
                    .message
                    .starts_with("gave up on example.org after 1 try"),
                "{}",
                error.message
            );
            let help = error.help.unwrap_or_default();
            assert_eq!(help.contains("--offline"), offline, "{cut:?}: {help}");
        }
    }

    /// an answer from any host ends a wait for the network at once.
    #[tokio::test(start_paused = true)]
    async fn an_answer_ends_a_wait_for_the_network() {
        let url = Url::parse("https://example.org/file").unwrap();
        let (net, _) = told();
        let mut retry = Retry::new(&net, &url);
        retry.lost = 10;
        let mut waiting =
            std::pin::pin!(retry.unreachable(Cut::Route, "no route".to_owned(), false));
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(waiting.as_mut().poll(&mut context).is_pending());
        net.outage.answered();
        assert!(matches!(
            waiting.as_mut().poll(&mut context),
            std::task::Poll::Ready(Ok(()))
        ));
    }
}
