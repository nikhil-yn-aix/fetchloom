//! small answers read whole, such as the listings and metadata that sources ask for.

use std::borrow::Cow;
use std::future::Future;
use std::sync::{Arc, PoisonError};

mod memo;
pub(super) use memo::{Memo, Sent};

use reqwest::header;
use serde::de::DeserializeOwned;
use url::Url;

use super::failure::{self, Failure, Retry};
use super::{Net, host};
use crate::error::{Error, Kind};
use crate::work::Work;

/// the largest answer read whole, so a hostile server cannot fill the memory.
const LARGEST: usize = 64 * 1024 * 1024;

/// the error for an answer from `url` longer than [`LARGEST`], which no setting raises.
pub(crate) fn too_large(url: &Url) -> Error {
    Error::new(
        Kind::SourceInvalid,
        format!(
            "{} sent more than 64 MiB where a short answer was expected",
            host(url)
        ),
    )
    .help(format!(
        "no setting raises this limit, which keeps one answer from filling the memory. if this source really sends that much about one dataset, please report it at {}",
        crate::error::ISSUES
    ))
}

/// what data.lock pins of a dataset it pins whole, for a source that may list it in one query: how
/// many files, and a sum of their paths' hashes, which the same paths give in any order. a
/// listing that leaves a file out, or lists another in its place, gives another pin, but for a
/// chance of about one in 2^64.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pin {
    pub(crate) files: usize,
    paths: u64,
}

impl Pin {
    pub(crate) fn of<'a>(paths: impl IntoIterator<Item = &'a str>) -> Pin {
        use std::hash::Hasher as _;
        let mut pin = Pin { files: 0, paths: 0 };
        for path in paths {
            let mut hasher = std::hash::DefaultHasher::new();
            hasher.write(path.as_bytes());
            pin.files += 1;
            pin.paths = pin.paths.wrapping_add(hasher.finish());
        }
        pin
    }
}

/// the most files one dataset lists when a run says nothing else, and the least it ever allows.
/// a run sizes its own from its memory, which its network carries to every listing.
pub(crate) const MOST_FILES: usize = 100_000;

/// the network as a source sees it: one GET at a time. the network layer retries while a server
/// says to try again, and every other answer comes back for the source to read.
pub(crate) trait Api: Sync {
    fn get(&self, url: &Url) -> impl Future<Output = Result<Response, Error>> + Send;

    /// a GET that also carries `headers`, as a GraphQL server's guard against cross-site requests
    /// asks. a header the network sets too, as `accept`, is replaced by the one given. its answer
    /// is kept by the link and every header, so one query never gets another's. a test's network
    /// that answers by link alone may answer as [`Api::get`] does.
    fn get_with(
        &self,
        url: &Url,
        headers: Extra,
    ) -> impl Future<Output = Result<Response, Error>> + Send {
        let _ = headers;
        self.get(url)
    }

    /// one try at a GET, for a hint a person can do without: an answer a retry or a wait for a
    /// rate limit would get past fails at once instead.
    fn get_once(&self, url: &Url) -> impl Future<Output = Result<Response, Error>> + Send {
        self.get(url)
    }

    /// a GET whose answer, when it is a success, goes through `through` a piece at a time as it
    /// comes, never held whole, and comes back without its body. any other answer comes back
    /// whole. a test's network may give the whole body as one piece.
    fn get_through(
        &self,
        url: &Url,
        through: &mut impl Through,
    ) -> impl Future<Output = Result<Response, Error>> + Send {
        async move {
            let response = self.get(url).await?;
            if (200..300).contains(&response.status) {
                through.restart();
                through.piece(&response.body)?;
            }
            Ok(response)
        }
    }

    /// the most files one dataset may list in this run, so memory stays bounded.
    fn most_files(&self) -> usize {
        MOST_FILES
    }

    /// how many listings a folder's walk may ask `url`'s host for at once.
    fn listing_window(&self, url: &Url) -> usize {
        let _ = url;
        1
    }

    /// how many folders a source's walk of folders may ask `url`'s host for at once, openneuro's,
    /// drive's or mendeley's. it is as many as the network lets the host take requests at once,
    /// and one where it says nothing.
    fn walk_window(&self, url: &Url) -> usize {
        let _ = url;
        1
    }

    /// how many numbered pages of a listing that counts its entries may be asked of `url`'s
    /// host at once. it is as many as the network lets the host take requests at once, and one
    /// where it says nothing.
    fn pages_window(&self, url: &Url) -> usize {
        let _ = url;
        1
    }

    /// what data.lock pins of the dataset at `resolved`, as its `resolved` names it. there is a
    /// pin where data.lock pins every file its source lists, with no select or exclude patterns,
    /// and its source may list it in one query. there is none for any other, and for one whose
    /// one query this run could not use.
    fn pinned(&self, resolved: &str) -> Option<Pin> {
        let _ = resolved;
        None
    }

    /// that this run could not use the one query of the dataset at `resolved`, so its other
    /// listings of that dataset walk at once.
    fn forget_pinned(&self, resolved: &str) {
        let _ = resolved;
    }

    /// tells the network that drive refused item `id` without a token, and asks whether drive's
    /// api may be asked about it with one. a network that sends no google credentials says no.
    fn drive_refused<'a>(
        &'a self,
        _id: &'a str,
    ) -> impl Future<Output = Result<super::Private, Error>> + Send + 'a {
        std::future::ready(Ok(super::Private::Unlisted))
    }
}

/// what reads an answer a piece at a time, for [`Api::get_through`].
pub(crate) trait Through: Send {
    /// forgets every piece so far, as a try that broke partway sends the answer again from its
    /// start.
    fn restart(&mut self);

    /// reads the next piece of the answer.
    ///
    /// # Errors
    ///
    /// what the answer holds so far cannot be read, which ends the request.
    fn piece(&mut self, bytes: &[u8]) -> Result<(), Error>;
}

/// headers a request carries besides those the network gives it, by name and value.
pub(crate) type Extra = &'static [(&'static str, &'static str)];

/// `request` with `extra`'s headers in place of any of the same name, since a server reading two
/// `accept` headers may answer the first: doi.org sends `application/json` to a landing page.
fn with_extra(request: reqwest::RequestBuilder, extra: Extra) -> reqwest::RequestBuilder {
    let mut headers = header::HeaderMap::new();
    for (name, value) in extra {
        if let (Ok(name), Ok(value)) = (
            header::HeaderName::try_from(*name),
            header::HeaderValue::try_from(*value),
        ) {
            headers.append(name, value);
        }
    }
    request.headers(headers)
}

/// what a server answered, with the few headers sources read.
#[derive(Clone, Debug)]
pub(crate) struct Response {
    pub(crate) status: u16,
    /// where the answer came from, after redirects.
    pub(crate) url: Url,
    /// the `rel="next"` target of a `Link` header, for listings sent in pages. it is the next page
    /// on the origin that answered, or the refusal of one named on another, which a listing never
    /// asks, since that host would get this one's request and its key.
    pub(crate) next: Option<Result<Url, Error>>,
    /// how many items a listing sent in parts holds in all, as a `Content-Range` header counts
    /// them: 47 for `items 0-46/47`.
    pub(crate) total: Option<u64>,
    /// the `x-amz-bucket-region` header, which names where an S3 bucket lives when a request
    /// reached the wrong region.
    pub(crate) region: Option<String>,
    /// how a request for an S3 bucket went out: signed with a key or not, and why.
    pub(crate) keyed: Option<super::s3::Keyed>,
    /// how a request for a cloud storage bucket went out: with a google token or not, and why.
    pub(crate) authorized: Option<super::Authorized>,
    /// how a request to google drive's api went out: with a google token or not, and whose.
    pub(crate) drive: Option<super::DriveAnswered>,
    /// what a saved credential or `.netrc` login sent with the request that answered, when one
    /// went, so a refusal can say it was refused.
    pub(crate) signed: Option<super::site::Sent>,
    /// the mirror `HF_ENDPOINT` names, when the request for huggingface.co went there.
    pub(crate) endpoint: Option<super::Endpoint>,
    /// the requests the host's rate limit allows before it starts over, as its
    /// `x-ratelimit-remaining` says.
    pub(crate) remaining: Option<u64>,
    pub(crate) body: Arc<Vec<u8>>,
}

impl Response {
    pub(crate) fn json<T: DeserializeOwned>(&self) -> Result<T, Error> {
        serde_json::from_slice(&self.body).map_err(|err| {
            Error::new(
                Kind::SourceInvalid,
                format!(
                    "{} sent an answer fetchloom could not read: {err}",
                    host(&self.url)
                ),
            )
            .detail(format!("from {}", crate::shown::Shown(&self.url)))
            .help(crate::error::report_answer())
        })
    }

    pub(crate) fn text(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.body)
    }

    /// the next page of a listing sent in pages, none after its last.
    ///
    /// # Errors
    ///
    /// the answer named its next page on another origin, which fetchloom never asks, so the
    /// listing stops rather than end short.
    pub(crate) fn next_page(&self) -> Result<Option<Url>, Error> {
        self.next.clone().transpose()
    }
}

impl Api for Net {
    fn most_files(&self) -> usize {
        self.most_files
    }

    /// as many as the host takes downloads at once.
    fn listing_window(&self, url: &Url) -> usize {
        let most = (self.rules.most_at_once)(&self.paced(url));
        most.map_or(self.host_jobs, |most| most.min(self.host_jobs))
    }

    fn walk_window(&self, url: &Url) -> usize {
        let most = (self.rules.most_at_once)(&self.paced(url));
        most.map_or(self.host_jobs, |most| most.min(self.host_jobs))
    }

    fn pages_window(&self, url: &Url) -> usize {
        let most = (self.rules.most_at_once)(&self.paced(url));
        most.map_or(self.host_jobs, |most| most.min(self.host_jobs))
    }

    fn pinned(&self, resolved: &str) -> Option<Pin> {
        self.pinned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(resolved)
            .copied()
    }

    fn forget_pinned(&self, resolved: &str) {
        self.pinned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(resolved);
    }

    async fn get(&self, url: &Url) -> Result<Response, Error> {
        Box::pin(self.get_for(url, false, &[])).await
    }

    async fn get_with(&self, url: &Url, headers: Extra) -> Result<Response, Error> {
        Box::pin(self.get_for(url, false, headers)).await
    }

    async fn get_through(&self, url: &Url, through: &mut impl Through) -> Result<Response, Error> {
        let url = self.asking(url)?;
        self.may_ask(&url, false, None)
            .map_err(|failure| failure.into_error(Kind::NetworkRefused))?;
        Box::pin(self.get_unmemoized(&url, false, false, &[], Some(through)))
            .await
            .map(|(response, _)| response)
    }

    fn drive_refused<'a>(
        &'a self,
        id: &'a str,
    ) -> impl Future<Output = Result<super::Private, Error>> + Send + 'a {
        Net::drive_refused(self, id)
    }

    async fn get_once(&self, url: &Url) -> Result<Response, Error> {
        let url = self.asking(url)?;
        if self
            .paces
            .holds(&self.paced(&url), tokio::time::Instant::now().into_std())
        {
            return Err(Error::new(
                Kind::NetworkStatus,
                format!("{} asked for a pause", host(&url)),
            ));
        }
        let mut permits = Some(self.permit(&url).await?);
        self.answer(
            &url,
            false,
            false,
            Some(super::Holding::new(&url, &mut permits)),
            &[],
            None,
        )
        .await
        .map(|(response, _)| response)
        .map_err(|failure| failure.into_error(Kind::NetworkStatus))
    }
}

impl Net {
    /// [`Api::get`] for what a mirror gives, its marker or a tree, which mirror-only mode lets a
    /// request ask a mirror for.
    pub(crate) async fn mirror_get(&self, url: &Url) -> Result<Response, Error> {
        let url = self.asking(url)?;
        self.get_unmemoized(&url, true, false, &[], None)
            .await
            .map(|(response, _)| response)
    }

    /// lets each dataset list at most `most` files, the run's own share of its memory.
    pub(crate) fn with_most_files(mut self, most: usize) -> Self {
        self.most_files = most.max(1);
        self
    }

    /// keeps what data.lock pins of the dataset at `resolved`, every file its source lists, for
    /// [`Api::pinned`].
    pub(crate) fn know_pinned(&self, resolved: &str, pin: Pin) {
        self.pinned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(resolved.to_owned(), pin);
    }

    pub(crate) fn with_memory(mut self, bytes: u64) -> Self {
        self.metadata = Memo::new(bytes / 16);
        self
    }

    async fn get_for(&self, url: &Url, mirror: bool, extra: Extra) -> Result<Response, Error> {
        let url = self.asking(url)?;
        self.may_ask(&url, mirror, None)
            .map_err(|failure| failure.into_error(Kind::NetworkRefused))?;
        loop {
            self.stop.check()?;
            let Some(key) = self.metadata_key(&url, mirror, extra).await? else {
                return self
                    .get_unmemoized(&url, mirror, false, extra, None)
                    .await
                    .map(|(response, _)| response);
            };
            match self.metadata.find(key.clone()) {
                memo::Found::Ready(response) => {
                    if key.sent.current(self.wire()?) {
                        return Ok(response);
                    }
                }
                memo::Found::Waiting(flight) => {
                    tokio::select! {
                        () = flight.finished() => {}
                        () = self.stop.asked() => return Err(failure::interrupted(&url)),
                    }
                    self.stop.check()?;
                    if let Some(key) = self.metadata_key(&url, mirror, extra).await?
                        && key.sent.current(self.wire()?)
                        && let Some(response) = flight.response(&key)
                    {
                        return Ok(response);
                    }
                }
                memo::Found::Fetching(claim) => {
                    let (response, sent) =
                        self.get_unmemoized(&url, mirror, true, extra, None).await?;
                    if let Some(sent) = sent
                        && sent.sent.current(self.wire()?)
                    {
                        claim.keep(sent, &response);
                    }
                    return Ok(response);
                }
                memo::Found::Unkept => {
                    return self
                        .get_unmemoized(&url, mirror, false, extra, None)
                        .await
                        .map(|(response, _)| response);
                }
            }
        }
    }

    async fn metadata_key(
        &self,
        url: &Url,
        mirror: bool,
        extra: Extra,
    ) -> Result<Option<memo::Key>, Error> {
        let bucket = self.signing.locate(url);
        let stored = self.google.locate(url);
        let container = self.azure.locate(url);
        let written = url;
        #[cfg(debug_assertions)]
        let local = stand_in(url).inspect(|local| self.typed(local));
        #[cfg(debug_assertions)]
        let url = local.as_ref().unwrap_or(url);
        let wire = self.wire()?;
        let client = wire.lane(super::Lane::Shared, url)?;
        let signer = self
            .signing
            .signer(bucket.as_ref(), std::time::SystemTime::now(), &self.stop)
            .await?;
        let tokened = self
            .google_bearer(stored.as_ref(), 0)
            .await
            .map_err(|failure| failure.into_error(Kind::NetworkStatus))?;
        let blobbed = self
            .azure_hop(container.as_ref(), 0)
            .await
            .map_err(|failure| failure.into_error(Kind::NetworkStatus))?;
        let request = match &signer {
            Some(signer) => super::signed(
                client.get(url.clone()),
                signer.headers(url, std::time::SystemTime::now()),
            )?,
            None => self
                .request(client, &blobbed.url(url), written, true)
                .0
                .headers(tokened.headers())
                .headers(blobbed.headers()),
        }
        .header(
            header::ACCEPT,
            "application/json, text/html;q=0.9, */*;q=0.8",
        );
        let request = with_extra(request, extra);
        let (authorized, drive) = tokened.metadata_scope();
        let authorized = authorized.or_else(|| blobbed.authorized());
        Ok(Sent::capture(wire, url, &request).map(|sent| memo::Key {
            sent,
            keyed: bucket
                .as_ref()
                .map(|located| located.keyed(signer.as_ref())),
            authorized,
            drive: drive.map(Arc::new),
            mirror,
        }))
    }

    /// asks for `url` until it answers, a success's body through `through` when one is given.
    async fn get_unmemoized(
        &self,
        url: &Url,
        mirror: bool,
        memoized: bool,
        extra: Extra,
        mut through: Option<&mut dyn Through>,
    ) -> Result<(Response, Option<memo::Key>), Error> {
        let mut permits = Some(self.permit(url).await?);
        let mut retry = Retry::new(self, url);
        loop {
            self.keep_permit(url, &mut permits).await?;
            match self
                .answer(
                    url,
                    mirror,
                    memoized,
                    Some(super::Holding::new(url, &mut permits)),
                    extra,
                    through.as_deref_mut(),
                )
                .await
            {
                Ok(response) => return Ok(response),
                Err(Failure::Final(err)) => return Err(err),
                Err(failure) => {
                    Self::release_for_wait(&mut permits);
                    retry.after(failure, false).await?;
                }
            }
        }
    }

    /// where a request for `url` goes, once offline mode and the origins this run may reach let
    /// it: in debug builds, a test server that stands in for a source's API.
    fn asking(&self, url: &Url) -> Result<Url, Error> {
        if self.offline.enabled() {
            return Err(Error::new(
                Kind::OfflineMissing,
                format!("offline, and this needs an answer from {}", host(url)),
            )
            .help(self.offline.retry()));
        }
        let mirrored = self.through_endpoint(url);
        let url = mirrored.as_ref().unwrap_or(url);
        #[cfg(debug_assertions)]
        let url = match test_endpoint(url) {
            Some(local) => {
                self.typed(&local);
                local
            }
            None => url.clone(),
        };
        #[cfg(not(debug_assertions))]
        let url = url.clone();
        self.typed
            .check(&url)
            .map_err(|reason| failure::refused(&url, &reason))?;
        Ok(url)
    }

    async fn answer(
        &self,
        url: &Url,
        mirror: bool,
        memoized: bool,
        holding: Option<super::Holding<'_>>,
        extra: Extra,
        through: Option<&mut (dyn Through + '_)>,
    ) -> Result<(Response, Option<memo::Key>), Failure> {
        let mut response = self
            .send_on(
                if memoized {
                    super::Lane::Metadata
                } else {
                    super::Lane::Shared
                },
                url,
                mirror,
                |request| {
                    with_extra(
                        request.header(
                            header::ACCEPT,
                            "application/json, text/html;q=0.9, */*;q=0.8",
                        ),
                        extra,
                    )
                },
                holding,
            )
            .await?;
        let status = response.status();
        tracing::debug!(url = %crate::shown::Shown(url), status = status.as_u16(), "answer");
        if failure::is_transient(status) {
            return Err(failure::refusal(
                url,
                status,
                response.headers(),
                self.rules.account_at,
            ));
        }
        let text = |name| {
            response
                .headers()
                .get(name)
                .and_then(|value: &header::HeaderValue| value.to_str().ok())
                .map(str::to_owned)
        };
        let endpoint = self
            .hf_endpoint
            .as_ref()
            .filter(|endpoint| endpoint.holds(url))
            .cloned();
        let answered = super::answered(&response);
        let named = response
            .headers()
            .get_all(header::LINK)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .filter_map(next_link)
            .find_map(|link| answered.join(&link).ok());
        // a next page stays with the server that named it, so a listing cannot send the next
        // request, with that host's key, to another host. a page named elsewhere ends the listing
        // in an error, never short. a mirror's page is the hub's page it stands for, which goes to
        // the mirror again, as a hub's page it passed on does
        let next = named.map(|named| {
            let kept = match &endpoint {
                Some(endpoint) => endpoint
                    .written(&named)
                    .or_else(|| endpoint.rewrite(&named).map(|_| named.clone())),
                None => (named.origin() == answered.origin()).then(|| named.clone()),
            };
            kept.ok_or_else(|| elsewhere_next(&answered, &named))
        });
        let total = text(header::CONTENT_RANGE).as_deref().and_then(items_total);
        let region = text(header::HeaderName::from_static("x-amz-bucket-region"));
        let remaining = text(header::HeaderName::from_static("x-ratelimit-remaining"))
            .and_then(|value| value.trim().parse().ok());
        let keyed = response.extensions().get::<super::s3::Keyed>().cloned();
        let authorized = response.extensions().get::<super::Authorized>().cloned();
        let drive = response.extensions().get::<super::DriveAnswered>().cloned();
        let signed = response
            .extensions()
            .get::<super::site::Sent>()
            .filter(|sent| sent.answered())
            .cloned();
        let sent = response
            .extensions()
            .get::<Sent>()
            .cloned()
            .map(|sent| memo::Key {
                sent,
                keyed: keyed.clone(),
                authorized: authorized.clone(),
                drive: drive.clone().map(Arc::new),
                mirror,
            });
        let final_url = response.url().clone();
        let each = |bytes: usize| async move {
            self.throttle(url, bytes).await?;
            Work::add(&self.work.bytes_down, bytes as u64);
            Ok(())
        };
        let body = match through {
            Some(through) if status.is_success() => {
                through.restart();
                self.read_through(url, &mut response, "the answer", each, |piece| {
                    through.piece(piece).map_err(Failure::Final)
                })
                .await?;
                Vec::new()
            }
            _ => {
                self.read_body(
                    url,
                    &mut response,
                    "the answer",
                    LARGEST,
                    || too_large(url),
                    each,
                )
                .await?
            }
        };
        if let Some(answered) = &drive {
            self.drive_heard(answered, status.as_u16(), &body)?;
        }
        Ok((
            Response {
                status: status.as_u16(),
                url: final_url,
                next,
                total,
                region,
                keyed,
                authorized,
                drive,
                signed,
                endpoint,
                remaining,
                body: Arc::new(body),
            },
            sent,
        ))
    }

    /// the body of `response` from `url`, of at most `most` bytes, past which it fails with the
    /// error `too_large` gives. each piece goes through `each` as it comes and must come within the
    /// idle time, and the run's stop ends the read. a connection that breaks partway through
    /// names the body `what`, such as "the answer".
    pub(super) async fn read_body<Each: Future<Output = Result<(), Failure>>>(
        &self,
        url: &Url,
        response: &mut reqwest::Response,
        what: &str,
        most: usize,
        too_large: impl Fn() -> Error,
        each: impl Fn(usize) -> Each,
    ) -> Result<Vec<u8>, Failure> {
        let mut body = Vec::new();
        self.read_through(url, response, what, each, |piece| {
            if body.len() + piece.len() > most {
                return Err(Failure::Final(too_large()));
            }
            body.extend_from_slice(piece);
            Ok(())
        })
        .await?;
        Ok(body)
    }

    /// the body of `response` from `url`, each piece through `each`, then `keep`, as it comes. a
    /// piece must come within the idle time, and the run's stop ends the read. a connection that
    /// breaks partway names the body `what`, such as "the answer".
    async fn read_through<Each: Future<Output = Result<(), Failure>>>(
        &self,
        url: &Url,
        response: &mut reqwest::Response,
        what: &str,
        each: impl Fn(usize) -> Each,
        mut keep: impl FnMut(&[u8]) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        loop {
            let chunk = tokio::select! {
                chunk = tokio::time::timeout(self.idle, response.chunk()) => chunk,
                () = self.stop.asked() => return Err(Failure::Final(failure::interrupted(url))),
            };
            match chunk {
                Err(_) => {
                    return Err(failure::transient(format!(
                        "{} sent nothing for {} s",
                        host(url),
                        self.idle.as_secs()
                    )));
                }
                Ok(Err(err)) => return Err(failure::broke(url, what, &err)),
                Ok(Ok(None)) => return Ok(()),
                Ok(Ok(Some(chunk))) => {
                    each(chunk.len()).await?;
                    keep(&chunk)?;
                }
            }
        }
    }
}

/// where a CLI test's server stands in for a source's api, as a variable such as
/// `FETCHLOOM_TEST_HF_API` names it, at the same path and query. only debug builds read these.
#[cfg(debug_assertions)]
fn test_endpoint(url: &Url) -> Option<Url> {
    let variable = match url.host_str()? {
        "huggingface.co" => "FETCHLOOM_TEST_HF_API",
        "api.kaggle.com" => "FETCHLOOM_TEST_KAGGLE_API",
        "zenodo.org" => "FETCHLOOM_TEST_ZENODO_API",
        "www.ebi.ac.uk" => "FETCHLOOM_TEST_ENA_API",
        "eutils.ncbi.nlm.nih.gov" => "FETCHLOOM_TEST_GEO_API",
        "api.dandiarchive.org" => "FETCHLOOM_TEST_DANDI_API",
        "openneuro.org" => "FETCHLOOM_TEST_OPENNEURO_API",
        "export.arxiv.org" => "FETCHLOOM_TEST_ARXIV_API",
        _ => return None,
    };
    let mut local = local_test_server(variable)?;
    local.set_path(url.path());
    local.set_query(url.query());
    local.set_fragment(None);
    Some(local)
}

/// the server `FETCHLOOM_TEST_HOSTS` names, standing in for every host but this machine's own:
/// a link to `<host>[:<port>]/<path>` asks it for `/<host>[:<port>]/<path>`.
#[cfg(debug_assertions)]
pub(super) fn stand_in(url: &Url) -> Option<Url> {
    let here = match url.host()? {
        url::Host::Domain(name) => name.eq_ignore_ascii_case("localhost"),
        url::Host::Ipv4(address) => address.is_loopback(),
        url::Host::Ipv6(address) => address.is_loopback(),
    };
    if here {
        return None;
    }
    let mut local = local_test_server("FETCHLOOM_TEST_HOSTS")?;
    let host = url.host_str()?;
    let named = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    };
    local.set_path(&format!("/{named}{}", url.path()));
    local.set_query(url.query());
    local.set_fragment(None);
    Some(local)
}

#[cfg(debug_assertions)]
pub(super) fn local_test_server(variable: &str) -> Option<Url> {
    let local = Url::parse(&std::env::var(variable).ok()?).ok()?;
    if local.scheme() != "http"
        || local.host_str() != Some("127.0.0.1")
        || !local.username().is_empty()
        || local.password().is_some()
    {
        return None;
    }
    Some(local)
}

/// the count after the slash of a `Content-Range` header that counts items, as a listing in parts
/// sends it.
fn items_total(value: &str) -> Option<u64> {
    let (_, total) = value.trim().strip_prefix("items ")?.rsplit_once('/')?;
    total.trim().parse().ok()
}

/// the refusal of `next`, the next page of a listing `answered` named on another origin.
fn elsewhere_next(answered: &Url, next: &Url) -> Error {
    let (here, there) = (
        answered.origin().ascii_serialization(),
        next.origin().ascii_serialization(),
    );
    Error::new(
        Kind::NetworkRefused,
        format!(
            "{here} named its next page on {there}; fetchloom follows a listing only on the host that answered, so it stops rather than pin part of it"
        ),
    )
    .help(format!(
        "a server behind a proxy may name its pages on another address than the one asked: if {there} is the server's own, use links on it; otherwise its owner can correct the address it writes"
    ))
}

/// the target of the `rel="next"` link in a `Link` header.
fn next_link(value: &str) -> Option<String> {
    link_fields(value, ',').find_map(|link| {
        let (target, params) = link.trim().strip_prefix('<')?.split_once('>')?;
        let mut relation = None;
        for param in link_fields(params, ';').skip(1) {
            let Some((name, value)) = param.trim().split_once('=') else {
                continue;
            };
            if name.trim().eq_ignore_ascii_case("anchor") {
                return None;
            }
            // RFC 8288 ignores later rel parameters on the same link
            if name.trim().eq_ignore_ascii_case("rel") && relation.is_none() {
                relation = Some(link_value(value.trim())?);
            }
        }
        relation?
            .split_ascii_whitespace()
            .any(|value| value.eq_ignore_ascii_case("next"))
            .then(|| target.to_owned())
    })
}

fn link_fields(value: &str, separator: char) -> impl Iterator<Item = &str> {
    let (mut quoted, mut escaped, mut target) = (false, false, false);
    value.split(move |character| {
        if escaped {
            escaped = false;
        } else if quoted && character == '\\' {
            escaped = true;
        } else if character == '"' && !target {
            quoted = !quoted;
        } else if !quoted {
            match character {
                '<' => target = true,
                '>' => target = false,
                _ if character == separator && !target => return true,
                _ => {}
            }
        }
        false
    })
}

fn link_value(value: &str) -> Option<Cow<'_, str>> {
    let Some(quoted) = value.strip_prefix('"') else {
        return Some(Cow::Borrowed(value));
    };
    let quoted = quoted.strip_suffix('"')?;
    if !quoted.contains('\\') {
        return Some(Cow::Borrowed(quoted));
    }
    let mut decoded = String::new();
    let mut characters = quoted.chars();
    while let Some(character) = characters.next() {
        decoded.push(if character == '\\' {
            characters.next()?
        } else {
            character
        });
    }
    Some(Cow::Owned(decoded))
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::net::scripted::{reply, serve};
    use crate::net::{Notice, Offline, Options, Splitting};
    use crate::test_support::block_on;

    fn net(url: &Url) -> Net {
        let net = Net::new(
            Options {
                offline: Offline::No,
                jobs: 1,
                credentials: Vec::new(),
                split: Splitting::Never,
            },
            Arc::default(),
            Arc::default(),
            Arc::new(|_| {}),
        );
        net.typed(url);
        net
    }

    /// a next page on another origin than the page that named it, by its scheme, its host or
    /// its port, is never asked. a listing that reads it stops with both origins named, rather
    /// than end short.
    #[test]
    fn a_next_page_on_another_origin_is_refused_and_never_asked() {
        for elsewhere in [
            "https://api.github.com/repos/org/private/contents/",
            "https://127.0.0.1/next",
            "http://127.0.0.1:1/next",
        ] {
            let (url, asked) = serve(vec![reply(
                "200 OK",
                &[("Link", &format!("<{elsewhere}>; rel=next"))],
                b"[]",
            )]);
            let net = net(&url);
            let response = block_on(net.get(&url)).unwrap();
            assert_eq!(response.status, 200);
            let error = response.next_page().unwrap_err();
            assert_eq!(error.kind, Kind::NetworkRefused, "{elsewhere}");
            let there = Url::parse(elsewhere)
                .unwrap()
                .origin()
                .ascii_serialization();
            assert_eq!(
                error.message,
                format!(
                    "{} named its next page on {there}; fetchloom follows a listing only on the host that answered, so it stops rather than pin part of it",
                    url.origin().ascii_serialization()
                )
            );
            assert_eq!(asked.lock().unwrap().len(), 1, "{elsewhere}");
        }
    }

    /// a listing through the hugging face mirror goes on with the hub's next page, whether the
    /// mirror names it at its own address or passes the hub's on, and stops at one elsewhere.
    /// hugging face's token stays home.
    #[test]
    fn a_mirrors_next_page_is_the_hubs_next_page() {
        let first =
            Url::parse("https://huggingface.co/api/datasets/x/y/tree/c?recursive=true").unwrap();
        for (link, next) in [
            (
                "</hf/api/datasets/x/y/tree/c?cursor=2>; rel=next",
                Some("https://huggingface.co/api/datasets/x/y/tree/c?cursor=2"),
            ),
            (
                "<https://huggingface.co/api/datasets/x/y/tree/c?cursor=2>; rel=next",
                Some("https://huggingface.co/api/datasets/x/y/tree/c?cursor=2"),
            ),
            ("<https://elsewhere.example/api?cursor=2>; rel=next", None),
            ("</other/api?cursor=2>; rel=next", None),
        ] {
            // a page named neither on the hub nor below the mirror stops the listing
            let (url, asked) = serve(vec![reply("200 OK", &[("Link", link)], b"[]")]);
            let endpoint = crate::net::Endpoint::at(&format!("{url}hf"));
            let hf = |name: &str| (name == "HF_TOKEN").then(|| "hf-test".into());
            let net = Net::new(
                Options {
                    offline: Offline::No,
                    jobs: 1,
                    credentials: crate::auth::credentials(&hf),
                    split: Splitting::Never,
                },
                Arc::default(),
                Arc::default(),
                Arc::new(|_| {}),
            )
            .with_hf_endpoint(Some(endpoint.clone()));
            let response = block_on(net.get(&first)).unwrap();
            assert_eq!(response.endpoint, Some(endpoint), "{link}");
            match next {
                Some(wanted) => assert_eq!(
                    response.next_page().unwrap().as_ref().map(Url::as_str),
                    Some(wanted),
                    "{link}"
                ),
                None => assert_eq!(
                    response.next_page().unwrap_err().kind,
                    Kind::NetworkRefused,
                    "{link}"
                ),
            }
            let heads = asked.lock().unwrap();
            assert!(
                heads[0].starts_with("GET /hf/api/datasets/x/y/tree/c?recursive=true "),
                "{heads:?}"
            );
            assert!(!heads[0].contains("authorization"), "{heads:?}");
        }
    }

    #[test]
    fn listing_redirects_resolve_next_pages_against_the_final_url() {
        let (url, asked) = serve(vec![
            reply("302 Found", &[("Location", "/listing/page1")], b""),
            reply(
                "200 OK",
                &[(
                    "Link",
                    "<../first>; rel=first, <page2?cursor=abc>; rel=next",
                )],
                br#"[{"path":"data.csv"}]"#,
            ),
        ]);
        let net = net(&url);
        let response = block_on(net.get(&url)).unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.url, url.join("listing/page1").unwrap());
        assert_eq!(
            response.next_page().unwrap(),
            Some(url.join("listing/page2?cursor=abc").unwrap())
        );
        let listing: serde_json::Value = response.json().unwrap();
        assert_eq!(listing[0]["path"], "data.csv");
        let requests = asked.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].starts_with("GET / HTTP/1.1"));
        assert!(requests[1].starts_with("GET /listing/page1 HTTP/1.1"));
        assert!(requests[1].contains("accept: application/json, text/html;q=0.9, */*;q=0.8"));
        assert_eq!(net.work.counts().bytes_down, 21);
    }

    /// a pin tells the paths it was made of from a listing that leaves one out, lists one twice
    /// or lists another in its place, whatever their order.
    #[test]
    fn a_pin_holds_its_paths_in_any_order() {
        let pin = Pin::of(["a", "b/c", "b/d"]);
        assert_eq!(pin.files, 3);
        assert_eq!(Pin::of(["b/d", "a", "b/c"]), pin);
        for other in [
            vec!["a", "b/c"],
            vec!["a", "b/c", "b/c"],
            vec!["a", "b/c", "b/e"],
            vec!["a", "b/c", "b/d", "e"],
        ] {
            assert_ne!(Pin::of(other.iter().copied()), pin, "{other:?}");
        }
    }

    #[test]
    fn permanent_listing_statuses_reach_the_source_without_retrying() {
        for (status, kind) in [
            ("401 Unauthorized", Kind::AuthRequired),
            ("403 Forbidden", Kind::AuthRequired),
            ("404 Not Found", Kind::ReferenceUnresolved),
            ("410 Gone", Kind::ReferenceUnresolved),
            ("418 Teapot", Kind::NetworkStatus),
        ] {
            let (url, asked) = serve(vec![reply(status, &[], b"not json")]);
            let net = net(&url);
            let response = block_on(net.get(&url)).unwrap();
            assert_eq!(response.text(), "not json");
            let error = crate::source::json::<serde_json::Value>(&url, &response).unwrap_err();
            assert_eq!(error.kind, kind, "{status}");
            assert_eq!(asked.lock().unwrap().len(), 1);
            assert_eq!(net.work.counts().retries, 0);
        }
    }

    #[test]
    fn invalid_listing_json_reports_the_source_and_masks_query_secrets() {
        for body in [b"{broken".as_slice(), b"[1,2]"] {
            let (mut url, _) = serve(vec![reply("200 OK", &[], body)]);
            url.set_query(Some("token=private-value&view=files"));
            let response = block_on(net(&url).get(&url)).unwrap();
            let error = response
                .json::<std::collections::BTreeMap<String, String>>()
                .unwrap_err();
            assert_eq!(error.kind, Kind::SourceInvalid);
            assert!(error.message.contains("127.0.0.1"));
            assert_eq!(error.details.len(), 1);
            assert!(error.details[0].contains("token=***&view=***"));
            assert!(!error.details[0].contains("private-value"));
            assert!(error.help.unwrap().contains("report"));
        }
    }

    #[test]
    fn a_listing_body_at_the_limit_is_accepted_but_one_extra_byte_is_refused() {
        const LIMIT: usize = 64 * 1024 * 1024;
        for size in [LIMIT, LIMIT + 1] {
            // no content length: the limit must be enforced while reading the body
            let mut answer = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec();
            answer.resize(answer.len() + size, b'x');
            let (url, _) = serve(vec![answer]);
            let net = net(&url);
            let result = block_on(net.get(&url));
            if size == LIMIT {
                let response = result.unwrap();
                assert_eq!(response.body.len(), LIMIT);
                assert!(response.body.iter().all(|byte| *byte == b'x'));
            } else {
                let error = result.unwrap_err();
                assert_eq!(error.kind, Kind::SourceInvalid);
                assert!(error.message.contains("64 MiB"));
                let help = error.help.unwrap_or_default();
                assert!(help.starts_with("no setting raises this limit"), "{help}");
                assert!(help.contains(crate::error::ISSUES), "{help}");
            }
            assert_eq!(net.work.counts().requests, 1);
            assert_eq!(net.work.counts().retries, 0);
        }
    }

    #[test]
    fn a_broken_listing_body_is_retried_without_reusing_its_prefix() {
        let (url, asked) = serve(vec![
            b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 100\r\n\r\npartial".to_vec(),
            reply("200 OK", &[], b"[42]"),
        ]);
        let net = net(&url);
        let response = block_on(net.get(&url)).unwrap();
        assert_eq!(response.json::<Vec<u32>>().unwrap(), [42]);
        assert_eq!(asked.lock().unwrap().len(), 2);
        assert_eq!(net.work.counts().retries, 1);
    }

    #[test]
    fn transient_listing_statuses_retry_before_decoding_the_body() {
        let (url, asked) = serve(vec![
            reply("503 Unavailable", &[("Retry-After", "0")], b"not json"),
            reply("200 OK", &[], b"[7]"),
        ]);
        let net = net(&url);
        let response = block_on(net.get(&url)).unwrap();
        assert_eq!(response.json::<Vec<u32>>().unwrap(), [7]);
        assert_eq!(asked.lock().unwrap().len(), 2);
        assert_eq!(net.work.counts().bytes_down, 3);
        assert_eq!(net.work.counts().retries, 1);
    }

    #[test]
    fn listing_rate_limits_get_a_grace_budget_before_spending_retries() {
        let mut responses = vec![reply("429 Too Many Requests", &[("Retry-After", "0")], b""); 11];
        responses.push(reply("200 OK", &[], b"[]"));
        let (url, asked) = serve(responses);
        let mut net = net(&url);
        let retries = Arc::new(Mutex::new(Vec::new()));
        let seen = retries.clone();
        net.notify = Arc::new(move |notice| {
            if let Notice::Retrying { next, of, .. } = notice {
                seen.lock().unwrap().push((next, of));
            }
        });
        let response = block_on(net.get(&url)).unwrap();
        assert_eq!(response.json::<Vec<u32>>().unwrap(), Vec::<u32>::new());
        assert_eq!(asked.lock().unwrap().len(), 12);
        assert_eq!(net.work.counts().retries, 11);
        // the ten waits for the limit count among the tries, so the first retry is the 12th of 15
        assert_eq!(*retries.lock().unwrap(), [(12, 15)]);
    }

    #[test]
    fn listing_waits_beyond_the_budget_fail_without_another_request() {
        for (status, wait) in [("503 Unavailable", "61"), ("429 Too Many Requests", "121")] {
            let (url, asked) = serve(vec![reply(status, &[("Retry-After", wait)], b"")]);
            let net = net(&url);
            let error = block_on(net.get(&url)).unwrap_err();
            assert_eq!(error.kind, Kind::NetworkRateLimited);
            assert!(error.help.unwrap().contains("later"));
            assert_eq!(asked.lock().unwrap().len(), 1);
            assert_eq!(net.work.counts().retries, 0);
        }
    }

    #[test]
    fn offline_listings_never_connect_and_explain_how_to_go_online() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        for mode in [Offline::Flag, Offline::Environment, Offline::Both] {
            let mut net = net(&url);
            net.offline = mode;
            let error = block_on(net.get(&url)).unwrap_err();
            assert_eq!(error.kind, Kind::OfflineMissing);
            let help = error.help.unwrap();
            assert_eq!(help.contains("--offline"), mode != Offline::Environment);
            assert_eq!(help.contains("FETCHLOOM_OFFLINE"), mode != Offline::Flag);
            assert_eq!(net.work.counts().requests, 0);
            assert!(net.wire.get().is_none());
        }
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn a_listing_cannot_contact_an_untrusted_local_address() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let net = net(&Url::parse("https://example.org/").unwrap());
        let error = block_on(net.get(&url)).unwrap_err();
        assert_eq!(error.kind, Kind::NetworkRefused);
        assert_eq!(net.work.counts().requests, 0);
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn the_next_page_comes_from_the_link_header() {
        let value = r#"<https://huggingface.co/api/datasets/x/tree/main?cursor=abc>; rel="next", <https://x/first>; rel="first""#;
        assert_eq!(
            next_link(value).as_deref(),
            Some("https://huggingface.co/api/datasets/x/tree/main?cursor=abc")
        );
        assert_eq!(next_link(r#"<https://x/first>; rel="first""#), None);
        assert_eq!(
            next_link("<https://x/2>; rel=next").as_deref(),
            Some("https://x/2")
        );
    }

    #[test]
    fn a_listings_total_comes_from_its_items_range() {
        for (value, wanted) in [
            ("items 0-46/47", Some(47)),
            ("items 2-2/3", Some(3)),
            ("items NaN-NaN/0", Some(0)),
            ("items 0-46/*", None),
            ("bytes 0-46/47", None),
            ("items 0-46", None),
        ] {
            assert_eq!(items_total(value), wanted, "{value}");
        }
    }

    #[test]
    fn pagination_keeps_bracketed_targets_and_relation_lists() {
        for (value, wanted) in [
            (
                r#"<https://example.org/items?cursor=a,b>; rel="next""#,
                Some("https://example.org/items?cursor=a,b"),
            ),
            (r#"<page2>; rel="next last""#, Some("page2")),
            (r#"<page2>; title="a,b;c"; rel="n\ext last""#, Some("page2")),
            (r"<page2>; rel=prev; rel=next", None),
            (r#"<page2>; anchor="/another"; rel=next"#, None),
        ] {
            assert_eq!(next_link(value).as_deref(), wanted, "{value}");
        }
    }

    #[test]
    fn pagination_reads_each_link_header_field() {
        let (url, _) = serve(vec![reply(
            "200 OK",
            &[("Link", "<page0>; rel=prev"), ("Link", "<page2>; rel=next")],
            b"[]",
        )]);
        let response = block_on(net(&url).get(&url)).unwrap();
        assert_eq!(
            response.next_page().unwrap(),
            Some(url.join("page2").unwrap())
        );
    }

    #[test]
    fn a_listings_total_is_read_from_the_answer() {
        let (url, _) = serve(vec![reply(
            "200 OK",
            &[("Content-Range", "items 0-46/47")],
            b"[]",
        )]);
        let response = block_on(net(&url).get(&url)).unwrap();
        assert_eq!(response.total, Some(47));
    }
}

#[cfg(test)]
mod memo_tests;
