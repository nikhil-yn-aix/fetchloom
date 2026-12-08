//! one large file over several streams at once. a stream out of work takes half of the largest
//! range left. a stream is added only while each one made the whole download faster, and the last
//! verdict is checked once more over a long, late window.

use std::future::{Future, poll_fn};
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::Poll;
use std::time::{Duration, Instant};

use bytes::Bytes;
use reqwest::StatusCode;
use reqwest::header;
use tokio::sync::OwnedSemaphorePermit;
use url::Url;

use super::{Event, Listener, Restart, local};
use crate::cache::{PartialWriter, Validators};
use crate::error::Kind;
use crate::net::failure::{self, Failure};
use crate::net::headers::{self, if_range};
use crate::net::{Net, Split, Splitting, host};
use crate::shown::Shown;
use crate::work::Work;

/// the smallest file split across streams.
pub(crate) const SPLIT_ABOVE: u64 = 64 * 1024 * 1024;

/// the smallest half of a range that a stream takes from another.
const SMALLEST_PIECE: u64 = 8 * 1024 * 1024;
/// how long a rate is measured before and after a stream is added.
pub(crate) const WINDOW: Duration = Duration::from_secs(2);
/// bytes a second below which one stream, over a window, hands its download over to be split.
/// a live server that gave one stream 5.6 MB/s finished a third later when split, while a lossy
/// link at 0.25 MB/s finished in half the time.
pub(crate) const SLOW: u64 = 1_000_000;
/// how much faster the whole download must get with each added stream before another is added.
const GAIN: f64 = 1.15;
/// failed streams after which a download asks for no more ranges.
const FAILURES: u32 = 3;
/// how many windows to wait after a split settles before its streams are measured again. on a
/// lossy link a stream's first seconds can read twice the rate it sustains, and the window that
/// settled the split may be such a burst.
const LATE: u32 = 5;
/// how many windows that second measurement takes.
const LONG: u32 = 10;
/// how long the rest of a file must take one slow stream before it hands over by time.
const HORIZON: Duration = Duration::from_secs(10);
/// the smallest piece a stream takes from another after a hand over by time.
const LEAST_PIECE: u64 = 512 * 1024;
/// how much faster a stream must get from one window to the next to count as still opening up.
/// a new connection at least doubles each round trip, so over a window it more than doubles,
/// while a slow stream's noise seldom does.
const OPENING: f64 = 2.0;

/// the split settings a run starts with. tests set `FETCHLOOM_TEST_SPLIT` for small, quick
/// splits, so a test of a slow download needs neither 64 MiB nor seconds.
pub(crate) fn starting(when: Splitting) -> Split {
    #[cfg(debug_assertions)]
    if std::env::var_os("FETCHLOOM_TEST_SPLIT").is_some() {
        return Split {
            when,
            above: 4 << 20,
            piece: 512 << 10,
            window: Duration::from_millis(200),
            slow: SLOW,
            horizon: HORIZON,
            least: LEAST_PIECE,
            opening: OPENING,
        };
    }
    Split {
        when,
        above: SPLIT_ABOVE,
        piece: SMALLEST_PIECE,
        window: WINDOW,
        slow: SLOW,
        horizon: HORIZON,
        least: LEAST_PIECE,
        opening: OPENING,
    }
}

/// the file being split: where to ask, what identifies its version, and who hears of progress.
pub(super) struct Job<'a> {
    pub(super) from: &'a Url,
    /// the URL whose host the download's slots belong to.
    pub(super) key: &'a Url,
    pub(super) validators: &'a Validators,
    /// the file's hash pins it, so a part another server labels differently is kept and the
    /// check at the end decides, instead of the download starting over.
    pub(super) pinned: bool,
    /// the parts are a mirror's, which mirror-only mode lets a request ask for.
    pub(super) mirror: bool,
    /// streams may be added. without, one stream fetches the gaps a resume left, in order.
    pub(super) grow: bool,
    pub(super) total: u64,
    pub(super) on: Listener<'a>,
    /// the stream's measured rate before handover, in bytes a second.
    pub(super) measured: Option<f64>,
    /// the smallest piece a stream takes from another.
    pub(super) piece: u64,
}

pub(super) enum Streamed {
    /// every byte arrived. `pieced` says more than one answer brought them.
    Whole {
        writer: Box<PartialWriter>,
        pieced: bool,
    },
    /// a range came from another version of the file, so the download starts over.
    StartOver,
}

/// one stream's place in the file: its next byte and where its share ends.
#[derive(Clone, Copy, Debug)]
struct Share {
    next: u64,
    end: u64,
    /// the stream's answer runs to the end of the file, so its share can grow back over a range
    /// another stream gave up.
    open: bool,
    /// the stream delivered bytes of this share.
    started: bool,
}

/// which stream fetches which bytes, and what nobody fetches yet.
#[derive(Debug, Default)]
struct Board {
    /// by stream, none once the stream stopped.
    shares: Vec<Option<Share>>,
    /// ranges nobody fetches, in order.
    free: Vec<(u64, u64)>,
    /// bytes the streams delivered, for the rate.
    delivered: u64,
    /// a range was asked for.
    pieced: bool,
    /// no more ranges are asked for.
    stopped: bool,
}

impl Board {
    /// the first gap goes to the stream with the answer in hand, and the rest wait.
    fn new(mut gaps: Vec<(u64, u64)>) -> Board {
        let first = (!gaps.is_empty()).then(|| gaps.remove(0));
        Board {
            shares: vec![first.map(|(next, end)| Share {
                next,
                end,
                open: true,
                started: false,
            })],
            free: gaps,
            ..Board::default()
        }
    }

    fn share(&self, id: usize) -> Option<Share> {
        self.shares.get(id).copied().flatten()
    }

    fn left(&self, id: usize) -> u64 {
        self.share(id).map_or(0, |share| share.end - share.next)
    }

    /// the next range for stream `id`: the first free one, else the upper half of the largest
    /// share left, when that half is at least `piece`.
    fn assign(&mut self, id: usize, piece: u64) -> Option<(u64, u64)> {
        let range = if self.free.is_empty() {
            let (victim, left) = self
                .shares
                .iter()
                .enumerate()
                .filter_map(|(index, share)| share.map(|share| (index, share.end - share.next)))
                .max_by_key(|(_, left)| *left)?;
            let half = left / 2;
            if half == 0 || half < piece {
                return None;
            }
            let share = self.shares[victim].as_mut()?;
            let end = share.end;
            share.end -= half;
            (share.end, end)
        } else {
            self.free.remove(0)
        };
        if self.shares.len() <= id {
            self.shares.resize(id + 1, None);
        }
        self.shares[id] = Some(Share {
            next: range.0,
            end: range.1,
            open: false,
            started: false,
        });
        self.pieced = true;
        Some(range)
    }

    /// takes up to `length` bytes that arrived for stream `id`: where they go and how many of
    /// them belong to its share.
    fn deliver(&mut self, id: usize, length: u64) -> (u64, u64) {
        let Some(Some(share)) = self.shares.get_mut(id) else {
            return (0, 0);
        };
        let at = share.next;
        let taken = length.min(share.end - share.next);
        share.next += taken;
        share.started = true;
        // the stream lets its answer go now, so the share cannot grow back
        if share.next == share.end {
            share.open = false;
        }
        self.delivered += taken;
        (at, taken)
    }

    /// stream `id` stopped, and what it did not fetch goes back.
    fn give_back(&mut self, id: usize) {
        let Some(share) = self.shares.get_mut(id).and_then(Option::take) else {
            return;
        };
        if share.next < share.end {
            self.release((share.next, share.end));
        }
    }

    /// a range nobody fetches: a stream whose answer runs on into it takes it, else it waits.
    fn release(&mut self, range: (u64, u64)) {
        if let Some(share) = self
            .shares
            .iter_mut()
            .flatten()
            .find(|share| share.open && share.end == range.0)
        {
            share.end = range.1;
            return;
        }
        let index = self.free.partition_point(|free| free.0 < range.0);
        self.free.insert(index, range);
    }

    /// the answer stream `id` has runs only up to `end`, so its share stops there and cannot
    /// grow back over a range given up past it, and the rest goes back.
    fn ends(&mut self, id: usize, end: u64) {
        if let Some(Some(share)) = self.shares.get_mut(id) {
            share.open = false;
        }
        self.trim(id, end);
    }

    /// the server sends stream `id` its share only up to `end`, and the rest goes back.
    fn trim(&mut self, id: usize, end: u64) {
        let Some(Some(share)) = self.shares.get_mut(id) else {
            return;
        };
        if share.next < end && end < share.end {
            let rest = (end, share.end);
            share.end = end;
            self.release(rest);
        }
    }

    /// whether every byte was delivered.
    #[cfg(test)]
    fn finished(&self) -> bool {
        self.free.is_empty()
            && self
                .shares
                .iter()
                .flatten()
                .all(|share| share.next == share.end)
    }
}

enum Ended {
    /// the board has no more work for it.
    Done,
    /// the server does not serve ranges as asked, such as by sending the whole file.
    NoRanges,
    /// a range came from another version of the file.
    Changed,
    /// the writer stopped, and its own error says why.
    WriterGone,
    Failed(Failure),
}

/// whether to add a stream, by the rate the download had before and after the last one.
#[derive(Clone, Copy)]
enum Probe {
    /// one stream was measured at this rate before the download split, so a stream is added at
    /// once.
    Measured { rate: f64 },
    /// measuring the rate of the streams running now.
    Measure { since: Instant, delivered: u64 },
    /// a stream was added and has delivered nothing yet.
    Wait { id: usize, before: f64 },
    /// measuring the rate with the added stream.
    Rise {
        before: f64,
        since: Instant,
        delivered: u64,
    },
    /// the last stream added made the download no faster than `stopped`, the rate of the window
    /// before it. the streams are measured once more, over [`LONG`] windows starting [`LATE`]
    /// windows after `settled`, and one more stream is wanted when they sustain less than
    /// `stopped`.
    Recheck {
        stopped: f64,
        settled: Instant,
        from: Option<(Instant, u64)>,
    },
    /// the last stream added made the download no faster.
    Settled,
}

impl Probe {
    /// moves the rule on by what the streams delivered by `now`: the rate a new stream must beat
    /// when one should be added, else none.
    fn step(
        &mut self,
        now: Instant,
        delivered: u64,
        started: bool,
        gone: bool,
        window: Duration,
    ) -> Option<f64> {
        let rate = |since: Instant, from: u64| {
            let seconds = now.duration_since(since).as_secs_f64();
            #[expect(clippy::cast_precision_loss, reason = "a rate needs no exact count")]
            let bytes = delivered.saturating_sub(from) as f64;
            bytes / seconds.max(f64::EPSILON)
        };
        match *self {
            Probe::Measured { rate } => Some(rate),
            Probe::Measure {
                since,
                delivered: from,
            } if now.duration_since(since) >= window => Some(rate(since, from)),
            Probe::Wait { before, .. } if started => {
                *self = Probe::Rise {
                    before,
                    since: now,
                    delivered,
                };
                None
            }
            Probe::Wait { .. } if gone => {
                *self = Probe::Measure {
                    since: now,
                    delivered,
                };
                None
            }
            Probe::Rise {
                before,
                since,
                delivered: from,
            } if now.duration_since(since) >= window => {
                let after = rate(since, from);
                if after < before * GAIN {
                    tracing::debug!("another stream made the download no faster");
                    *self = Probe::Recheck {
                        stopped: before,
                        settled: now,
                        from: None,
                    };
                    return None;
                }
                Some(after)
            }
            Probe::Recheck {
                stopped,
                settled,
                from: None,
            } if now.duration_since(settled) >= window * LATE => {
                *self = Probe::Recheck {
                    stopped,
                    settled,
                    from: Some((now, delivered)),
                };
                None
            }
            Probe::Recheck {
                stopped,
                from: Some((since, from)),
                ..
            } if now.duration_since(since) >= window * LONG => {
                *self = Probe::Settled;
                let sustained = rate(since, from);
                tracing::debug!(stopped, sustained, "a settled split measured again");
                (sustained < stopped).then_some(sustained)
            }
            _ => None,
        }
    }
}

fn keep_failure(outcome: &mut Option<Failure>, failure: Failure) {
    if !matches!(outcome, Some(Failure::Final(_))) {
        *outcome = Some(failure);
    }
}

struct Completion {
    interrupted: bool,
    start_over: bool,
    failure: Option<Failure>,
}

struct Streams<'a> {
    job: Job<'a>,
    board: Mutex<Board>,
    sender: tokio::sync::mpsc::Sender<(u64, Bytes)>,
    /// whether a credential of this machine went with the request of a part, as with the answer
    /// the split started from.
    keyed: AtomicBool,
}

impl Streams<'_> {
    fn board(&self) -> MutexGuard<'_, Board> {
        self.board.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

type Running<'a> = Vec<Pin<Box<dyn Future<Output = (usize, Ended)> + Send + 'a>>>;

/// writes what the streams send, each piece at its place, on a blocking thread.
fn write_at_places(
    mut writer: PartialWriter,
    mut receiver: tokio::sync::mpsc::Receiver<(u64, Bytes)>,
) -> tokio::task::JoinHandle<io::Result<PartialWriter>> {
    tokio::task::spawn_blocking(move || {
        while let Some((at, bytes)) = receiver.blocking_recv() {
            if let Err(err) = writer.write_chunk(at, &bytes) {
                return Err(writer.failed(err));
            }
        }
        writer.save().map_err(|err| writer.failed(err))?;
        Ok(writer)
    })
}

impl Net {
    /// fetches the rest of the file over as many streams as make it faster, starting with the
    /// answer in hand. clears `allowed` when this file should not be split again.
    pub(super) async fn split(
        &self,
        job: Job<'_>,
        writer: PartialWriter,
        response: reqwest::Response,
        allowed: &mut bool,
        permits: &mut Option<crate::net::Permits>,
    ) -> Result<Streamed, Failure> {
        let (from, total) = (job.from, job.total);
        let probe = match job.measured {
            Some(rate) => Probe::Measured { rate },
            None => Probe::Measure {
                since: Instant::now(),
                delivered: 0,
            },
        };
        let mut board = Board::new(writer.gaps(total));
        // an answer that ends before the file, as one asked for the gap before a kept range
        // does, leaves the rest of that gap to another request
        if let Some(end) = headers::range_end(response.headers())
            .map(|last| last.saturating_add(1))
            .filter(|end| *end < total)
        {
            board.ends(0, end);
        }
        let (sender, receiver) = tokio::sync::mpsc::channel::<(u64, Bytes)>(16);
        let writing = write_at_places(writer, receiver);
        let streams = Streams {
            job,
            board: Mutex::new(board),
            sender,
            keyed: AtomicBool::new(false),
        };
        let Completion {
            interrupted,
            start_over,
            failure: outcome,
        } = self.run_split(&streams, response, probe, permits).await;
        let (stopped, pieced) = {
            let board = streams.board();
            (board.stopped, board.pieced)
        };
        let keyed = streams.keyed.load(Ordering::Relaxed);
        drop(streams);
        let mut writer = writing
            .await
            .map_err(|err| Failure::Final(local(&io::Error::other(err))))?
            .map_err(|err| Failure::Final(local(&err)))?;
        if keyed {
            writer.keyed();
        }
        if interrupted {
            return Err(Failure::Final(failure::interrupted(from)));
        }
        if start_over || stopped {
            *allowed = false;
        }
        if start_over {
            return Ok(Streamed::StartOver);
        }
        if writer.written() == total {
            return Ok(Streamed::Whole {
                writer: Box::new(writer),
                pieced,
            });
        }
        Err(outcome.unwrap_or_else(|| {
            failure::transient(format!("{} stopped sending parts of the file", host(from)))
        }))
    }

    async fn run_split(
        &self,
        shared: &Streams<'_>,
        response: reqwest::Response,
        mut probe: Probe,
        permits: &mut Option<crate::net::Permits>,
    ) -> Completion {
        let mut running: Running<'_> = vec![Box::pin(async move {
            (
                0,
                self.split_stream(
                    shared,
                    0,
                    Some(response),
                    crate::net::Holding::new(shared.job.key, permits),
                )
                .await,
            )
        })];
        let mut tick = tokio::time::interval(self.split.window / 8);
        let (mut failures, mut outcome) = (0, None);
        let (mut interrupted, mut start_over) = (false, false);
        while !running.is_empty() {
            tokio::select! {
                (index, (id, ended)) = poll_fn(|cx| {
                    for (index, stream) in running.iter_mut().enumerate() {
                        if let Poll::Ready(ended) = stream.as_mut().poll(cx) {
                            return Poll::Ready((index, ended));
                        }
                    }
                    Poll::Pending
                }) => {
                    drop(running.swap_remove(index));
                    match ended {
                        Ended::Done => {}
                        Ended::NoRanges => shared.board().stopped = true,
                        Ended::Changed => {
                            start_over = true;
                            break;
                        }
                        Ended::WriterGone => break,
                        Ended::Failed(Failure::Final(error)) if error.kind == Kind::Interrupted => {
                            interrupted = true;
                            break;
                        }
                        Ended::Failed(failure) => {
                            failures += 1;
                            if failures >= FAILURES || matches!(failure, Failure::Final(_)) {
                                shared.board().stopped = true;
                            }
                            tracing::debug!(id, "a stream of a split download failed");
                            keep_failure(&mut outcome, failure);
                        }
                    }
                }
                _ = tick.tick() => {
                    if let Some((id, permits)) = self.consider(shared, &mut probe) {
                        running.push(Box::pin(async move {
                            let mut permits = Some(permits);
                            (id, self.split_stream(shared, id, None, crate::net::Holding::new(shared.job.key, &mut permits)).await)
                        }));
                    }
                }
                () = self.stop.asked() => {
                    interrupted = true;
                    break;
                }
            }
        }
        drop(running);
        Completion {
            interrupted,
            start_over,
            failure: outcome,
        }
    }

    /// fetches the shares the board gives stream `id`, starting with `answer` when the stream
    /// has one, until the board has nothing left for it.
    async fn split_stream(
        &self,
        shared: &Streams<'_>,
        id: usize,
        mut answer: Option<reqwest::Response>,
        mut holding: crate::net::Holding<'_>,
    ) -> Ended {
        loop {
            let Some(share) = shared.board().share(id) else {
                return Ended::Done;
            };
            let response = match answer.take() {
                Some(response) => response,
                None => match self
                    .part(shared, id, share.next, share.end, holding.borrow())
                    .await
                {
                    Ok(response) => response,
                    Err(ended) => {
                        shared.board().give_back(id);
                        return ended;
                    }
                },
            };
            if let Err(ended) = self.drain(shared, id, response).await {
                shared.board().give_back(id);
                return ended;
            }
            let mut board = shared.board();
            let next = if board.stopped {
                None
            } else {
                board.assign(id, shared.job.piece)
            };
            if next.is_none() {
                board.give_back(id);
                return Ended::Done;
            }
        }
    }

    /// asks for bytes `start` up to `end` with `If-Range`, so a server holding another version
    /// sends the whole file. a pinned file asks without, since servers behind one name may label
    /// the same bytes differently.
    async fn part(
        &self,
        shared: &Streams<'_>,
        id: usize,
        start: u64,
        end: u64,
        holding: crate::net::Holding<'_>,
    ) -> Result<reqwest::Response, Ended> {
        let job = &shared.job;
        let check = if job.pinned {
            None
        } else {
            if_range(job.validators).map(str::to_owned)
        };
        let shape = |request: reqwest::RequestBuilder| {
            let request = request.header(header::RANGE, format!("bytes={start}-{}", end - 1));
            match &check {
                Some(check) => request.header(header::IF_RANGE, check),
                None => request,
            }
        };
        let response = self
            .send_on(
                crate::net::Lane::Apart,
                job.from,
                job.mirror,
                shape,
                Some(holding),
            )
            .await
            .map_err(Ended::Failed)?;
        if super::carried(&response) {
            shared.keyed.store(true, Ordering::Relaxed);
        }
        let status = response.status();
        let head = response.headers();
        tracing::debug!(url = %Shown(job.from), status = status.as_u16(), start, end, "part");
        let changed = !job.pinned && headers::changed(job.validators, &headers::validators(head));
        let restart = |why| {
            // the split ends either way, and a stop asked meanwhile is heard there
            let _ = (job.on)(Event::Restart(why));
            Err(Ended::Changed)
        };
        match status {
            StatusCode::PARTIAL_CONTENT
                if changed || headers::total_length(head, status) != Some(job.total) =>
            {
                restart(Restart::Changed)
            }
            StatusCode::PARTIAL_CONTENT if headers::range_start(head) == Some(start) => {
                if let Some(last) = headers::range_end(head) {
                    shared.board().trim(id, last.saturating_add(1));
                }
                Ok(response)
            }
            StatusCode::OK if changed => restart(Restart::Changed),
            StatusCode::RANGE_NOT_SATISFIABLE => restart(Restart::Unjoinable),
            StatusCode::OK | StatusCode::PARTIAL_CONTENT => Err(Ended::NoRanges),
            status => Err(Ended::Failed(self.status_refusal(job.from, status, head))),
        }
    }

    /// moves an answer's bytes to the writer until the stream's share is done.
    async fn drain(
        &self,
        shared: &Streams<'_>,
        id: usize,
        mut response: reqwest::Response,
    ) -> Result<(), Ended> {
        let url = shared.job.from;
        let broke = |reason: String| Ended::Failed(failure::transient(reason));
        let mut trickle = super::Trickle::default();
        while shared.board().left(id) > 0 {
            let since = tokio::time::Instant::now();
            let next = tokio::select! {
                next = tokio::time::timeout(self.idle, response.chunk()) => next,
                () = self.stop.asked() => {
                    return Err(Ended::Failed(Failure::Final(failure::interrupted(url))));
                }
            };
            let chunk = match next {
                Err(_) => {
                    return Err(broke(format!(
                        "{} sent nothing for {} s",
                        host(url),
                        self.idle.as_secs()
                    )));
                }
                Ok(Err(err)) => {
                    return Err(Ended::Failed(failure::broke(url, "the file", &err)));
                }
                Ok(Ok(None)) => {
                    return Err(broke(format!(
                        "{} closed the connection before the end of a part",
                        host(url)
                    )));
                }
                Ok(Ok(Some(chunk))) => chunk,
            };
            if let Err(moved) = trickle.heard(chunk.len() as u64, since.elapsed(), self.idle) {
                return Err(Ended::Failed(super::trickled(url, moved, self.idle)));
            }
            self.throttle(url, chunk.len())
                .await
                .map_err(Ended::Failed)?;
            Work::add(&self.work.bytes_down, chunk.len() as u64);
            let (at, taken) = shared.board().deliver(id, chunk.len() as u64);
            // deliver never takes more than the chunk holds
            let length = chunk
                .len()
                .min(usize::try_from(taken).unwrap_or(usize::MAX));
            if length == 0 {
                continue;
            }
            (shared.job.on)(Event::Bytes(taken))
                .map_err(|err| Ended::Failed(Failure::Final(err)))?;
            if shared
                .sender
                .send((at, chunk.slice(..length)))
                .await
                .is_err()
            {
                return Err(Ended::WriterGone);
            }
        }
        Ok(())
    }

    /// adds a stream, with the slots and work it takes, while each added one made the download at
    /// least [`GAIN`] times faster. it adds one more when the late measure after a settle finds
    /// that the window that settled it was a burst. a stream is added only while the host has a
    /// free slot that no other file waits for.
    fn consider(
        &self,
        shared: &Streams<'_>,
        probe: &mut Probe,
    ) -> Option<(usize, (OwnedSemaphorePermit, OwnedSemaphorePermit))> {
        let now = Instant::now();
        let (delivered, started, gone) = {
            let board = shared.board();
            let id = match *probe {
                Probe::Wait { id, .. } => id,
                _ => 0,
            };
            (
                board.delivered,
                board.share(id).is_some_and(|share| share.started),
                board.share(id).is_none(),
            )
        };
        // a settle measured again adds one stream at most, and stays settled
        let rechecked = matches!(*probe, Probe::Recheck { .. });
        let before = probe.step(now, delivered, started, gone, self.split.window)?;
        let added = self.add_stream(shared);
        if !rechecked {
            *probe = match &added {
                Some((id, _)) => Probe::Wait { id: *id, before },
                None => Probe::Measure {
                    since: now,
                    delivered,
                },
            };
        }
        added
    }

    /// a new stream and its slots: none once the split stopped or may not grow, while the host has
    /// no free slot, or when the board has no range for it.
    fn add_stream(
        &self,
        shared: &Streams<'_>,
    ) -> Option<(usize, (OwnedSemaphorePermit, OwnedSemaphorePermit))> {
        let mut board = shared.board();
        if board.stopped || !shared.job.grow {
            return None;
        }
        let permits = self.try_permit(shared.job.key)?;
        let id = board.shares.len();
        board.assign(id, shared.job.piece)?;
        drop(board);
        tracing::debug!(id, "added a stream to a split download");
        let _ = (shared.job.on)(Event::Streams(id + 1));
        Some((id, permits))
    }
}

#[cfg(test)]
mod tests;
