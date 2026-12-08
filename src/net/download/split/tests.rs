//! large downloads over several streams, against a server on this machine that serves ranges at
//! a set rate.

use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use super::*;
use crate::cache::{Cache, Validators};
use crate::digest::sha256;
use crate::net::download::{Expect, Fetch, Fetched};
use crate::net::scripted::head;
use crate::net::{Offline, Options, Rate, Split, Splitting};
use crate::test_support::block_on;

const KIB: u64 = 1024;
const MIB: u64 = 1024 * KIB;

#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is one way a server answers"
)]
struct Serving {
    etag: Option<&'static str>,
    /// the `ETag` every answer after the first gives, as another server behind the same name
    /// may label the same bytes.
    drift: Option<&'static str>,
    /// says `Accept-Ranges: bytes` and answers a range with 206.
    ranges: bool,
    /// answers a request for a closed range with the whole file.
    whole_for_parts: bool,
    /// bytes a second for each connection.
    rate: u64,
    /// the `x-amz-version-id` every answer gives, as an S3 bucket that keeps versions does.
    version: Option<&'static str>,
    /// answers a range with 206 and a `Content-Range` that says nothing readable.
    malformed: bool,
    /// answers a request for a closed range with another version's bytes, each one flipped, as
    /// servers behind one name holding two versions of a file of one size would.
    mixed: bool,
}

const SERVING: Serving = Serving {
    etag: Some("\"v1\""),
    drift: None,
    ranges: true,
    whole_for_parts: false,
    rate: MIB,
    version: None,
    malformed: false,
    mixed: false,
};

/// how far the first answer goes, when ranges get the whole file, before it waits for one such
/// answer to end. the client then knows ranges fail before its first stream needs another.
const HELD: usize = 256 * 1024;

struct Server {
    url: Url,
    site: Arc<Site>,
    serving: Option<std::thread::JoinHandle<()>>,
}

/// what every connection to the server shares.
struct Site {
    body: Arc<Vec<u8>>,
    serving: Serving,
    heads: Mutex<Vec<String>>,
    /// a request for a closed range was answered with the whole file.
    whole_sent: (Mutex<bool>, Condvar),
    stopped: AtomicBool,
    /// the connections being answered, each under the index of its request.
    open: Mutex<Vec<(usize, TcpStream)>>,
    most: AtomicUsize,
}

impl Server {
    /// every request so far, lowercased.
    fn heads(&self) -> Vec<String> {
        self.site.heads.lock().unwrap().clone()
    }

    /// the most requests the server answered at once.
    fn most(&self) -> usize {
        self.site.most.load(Ordering::SeqCst)
    }
}

/// a file whose every 4 bytes count up, so a byte in the wrong place changes its hash.
fn body(size: u64) -> Arc<Vec<u8>> {
    Arc::new(
        (0..u32::try_from(size / 4).unwrap())
            .flat_map(u32::to_le_bytes)
            .collect(),
    )
}

fn serve(body: Arc<Vec<u8>>, serving: Serving) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!(
        "http://{}/big.bin",
        listener.local_addr().unwrap()
    ))
    .unwrap();
    let site = Arc::new(Site {
        body,
        serving,
        heads: Mutex::default(),
        whole_sent: (Mutex::new(false), Condvar::new()),
        stopped: AtomicBool::new(false),
        open: Mutex::default(),
        most: AtomicUsize::new(0),
    });
    let shared = site.clone();
    let serving = std::thread::spawn(move || {
        let mut workers = Vec::new();
        for stream in listener.incoming().flatten() {
            if shared.stopped.load(Ordering::SeqCst) {
                break;
            }
            let site = shared.clone();
            workers.push(std::thread::spawn(move || answer(stream, &site)));
        }
        for worker in workers {
            worker.join().unwrap();
        }
    });
    Server {
        url,
        site,
        serving: Some(serving),
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.site.stopped.store(true, Ordering::SeqCst);
        *self.site.whole_sent.0.lock().unwrap() = true;
        self.site.whole_sent.1.notify_all();
        let _ = TcpStream::connect(("127.0.0.1", self.url.port().unwrap()));
        if let Some(serving) = self.serving.take() {
            let result = serving.join();
            if !std::thread::panicking() {
                result.unwrap();
            }
        }
    }
}

/// answers one request, counting how many the server answers at once.
fn answer(mut stream: TcpStream, site: &Site) {
    // macos refuses these on a socket the client already closed, which has nothing to answer
    let timeout = Some(Duration::from_secs(5));
    if stream.set_read_timeout(timeout).is_err() || stream.set_write_timeout(timeout).is_err() {
        return;
    }
    let head = head(&mut stream).to_ascii_lowercase();
    let index = {
        let mut heads = site.heads.lock().unwrap();
        heads.push(head.clone());
        heads.len() - 1
    };
    // a client frees a slot when it drops a connection, which the thread answering it sees only
    // at its next write, so the ones the client let go are dropped before this one is counted
    let now = {
        let mut open = site.open.lock().unwrap();
        open.retain(|(_, other)| held(other));
        open.push((index, stream.try_clone().unwrap()));
        open.len()
    };
    site.most.fetch_max(now, Ordering::SeqCst);
    respond(&mut stream, &head, site, index);
    site.open
        .lock()
        .unwrap()
        .retain(|(other, _)| *other != index);
    let closed = head
        .lines()
        .any(|line| line.starts_with("range: bytes=") && !line.ends_with('-'));
    if site.serving.whole_for_parts && closed {
        *site.whole_sent.0.lock().unwrap() = true;
        site.whole_sent.1.notify_all();
    }
}

fn respond(stream: &mut TcpStream, head: &str, site: &Site, index: usize) {
    let (body, serving) = (site.body.as_slice(), site.serving);
    let etag = if index > 0 {
        serving.drift.or(serving.etag)
    } else {
        serving.etag
    };
    let asked = head
        .lines()
        .find_map(|line| line.strip_prefix("range: bytes="))
        .and_then(|range| {
            let (start, end) = range.split_once('-')?;
            let start: usize = start.trim().parse().ok()?;
            let end = end.trim();
            let end: Option<usize> = if end.is_empty() {
                None
            } else {
                Some(end.parse().ok()?)
            };
            Some((start, end))
        });
    let current = head
        .lines()
        .find_map(|line| line.strip_prefix("if-range: "))
        .is_none_or(|tag| etag.is_some_and(|etag| etag.eq_ignore_ascii_case(tag.trim())));
    let part = asked.filter(|(_, end)| {
        serving.ranges && current && !(serving.whole_for_parts && end.is_some())
    });
    let (start, end) = part.map_or((0, body.len()), |(start, end)| {
        (
            start,
            end.map_or(body.len(), |end| (end + 1).min(body.len())),
        )
    });
    let status = if part.is_some() {
        "206 Partial Content"
    } else {
        "200 OK"
    };
    let mut text = format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n",
        end - start
    );
    if part.is_some() && serving.malformed {
        text.push_str("Content-Range: bytes garbage\r\n");
    } else if part.is_some() {
        write!(
            text,
            "Content-Range: bytes {start}-{}/{}\r\n",
            end - 1,
            body.len()
        )
        .unwrap();
    }
    if serving.ranges {
        text.push_str("Accept-Ranges: bytes\r\n");
    }
    if let Some(etag) = etag {
        write!(text, "ETag: {etag}\r\n").unwrap();
    }
    if let Some(version) = serving.version {
        write!(text, "x-amz-version-id: {version}\r\n").unwrap();
    }
    text.push_str("\r\n");
    if stream.write_all(text.as_bytes()).is_err() {
        return;
    }
    let begun = Instant::now();
    let mut sent = 0;
    let waits = serving.whole_for_parts && index == 0;
    let flipped = serving.mixed && part.is_some_and(|(_, end)| end.is_some());
    for chunk in body[start..end].chunks(16 * 1024) {
        if site.stopped.load(Ordering::SeqCst) || !present(stream) {
            return;
        }
        if waits && sent >= HELD as u64 {
            let sent = site.whole_sent.0.lock().unwrap();
            drop(site.whole_sent.1.wait_while(sent, |sent| !*sent).unwrap());
        }
        let length = u64::try_from(chunk.len()).unwrap();
        sent += length;
        let until = begun + Duration::from_nanos(sent * 1_000_000_000 / serving.rate);
        std::thread::sleep(until.saturating_duration_since(Instant::now()));
        let written = if flipped {
            stream.write_all(&chunk.iter().map(|byte| !byte).collect::<Vec<u8>>())
        } else {
            stream.write_all(chunk)
        };
        if written.is_err() {
            return;
        }
    }
}

/// whether the client still holds a connection another thread answers. it waits briefly for a
/// byte rather than switching to non-blocking, which would also switch the answering thread's
/// writes. macos refuses the wait on a socket the client closed.
fn held(stream: &TcpStream) -> bool {
    if stream
        .set_read_timeout(Some(Duration::from_millis(1)))
        .is_err()
    {
        return false;
    }
    match stream.peek(&mut [0u8; 1]) {
        Ok(read) => read > 0,
        Err(err) => matches!(
            err.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ),
    }
}

/// whether the client still holds the connection: one it closed reads as an end or an error,
/// while one it holds has nothing to read yet.
fn present(stream: &TcpStream) -> bool {
    let mut byte = [0u8; 1];
    stream.set_nonblocking(true).unwrap();
    let peeked = stream.peek(&mut byte);
    stream.set_nonblocking(false).unwrap();
    match peeked {
        Ok(read) => read > 0,
        Err(err) => err.kind() == std::io::ErrorKind::WouldBlock,
    }
}

/// the network with `jobs` downloads at once, and splitting from the first answer, scaled down
/// to small files and short windows.
fn net(url: &Url, jobs: usize) -> Net {
    let options = Options {
        offline: Offline::No,
        jobs,
        credentials: Vec::new(),
        split: Splitting::Always,
    };
    let mut net = Net::new(options, Arc::default(), Arc::default(), Arc::new(|_| {}));
    net.split = Split {
        when: Splitting::Always,
        above: MIB / 4,
        piece: 16 * KIB,
        window: Duration::from_millis(100),
        slow: 4 * MIB,
        horizon: HORIZON,
        least: LEAST_PIECE,
        opening: f64::INFINITY,
    };
    net.typed(url);
    net
}

/// [`net`] scaled down for splitting by time left: every file here is under the size that splits,
/// none holds two whole pieces, and a stream at the server's 1 MiB/s is slow with more than
/// 200 ms of its file to go. no stream counts as opening up, so on a busy machine a test server's
/// uneven windows never put the hand over past the second one.
fn by_time(url: &Url, jobs: usize) -> Net {
    let mut net = net(url, jobs);
    net.split = Split {
        when: Splitting::WhenSlow,
        above: 64 * MIB,
        piece: MIB,
        window: Duration::from_millis(100),
        slow: 4 * MIB,
        horizon: Duration::from_millis(200),
        least: 16 * KIB,
        opening: f64::INFINITY,
    };
    net
}

fn download(net: &Net, cache: &Cache, url: &Url, expect: Expect) -> Fetched {
    let fetch = Fetch {
        expect,
        ..Fetch::new(url.clone())
    };
    block_on(net.download(&fetch, cache, &|_| Ok(()))).unwrap()
}

fn cache() -> (tempfile::TempDir, Cache) {
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    (folder, cache)
}

/// keeps the first and last quarter of `body`, a MiB from `url` whose `ETag` is `"v1"`, as a
/// download stopped partway leaves them.
fn keep_both_ends(cache: &Cache, url: &Url, body: &[u8]) {
    let validators = Validators {
        etag: Some("\"v1\"".to_owned()),
        last_modified: None,
        ..Validators::default()
    };
    let crate::cache::Claim::Owned(partial) = cache.claim(url.as_str()).unwrap() else {
        panic!("nothing else holds the download");
    };
    let mut writer = partial
        .writer(0, Some(MIB), validators, false, true)
        .unwrap();
    let quarter = usize::try_from(MIB / 4).unwrap();
    writer.write_at(0, &body[..quarter]).unwrap();
    writer.write_at(3 * MIB / 4, &body[3 * quarter..]).unwrap();
    writer.save().unwrap();
}

/// the requests that asked for a closed range.
fn parts(server: &Server) -> Vec<String> {
    server
        .heads()
        .into_iter()
        .filter(|head| {
            head.lines()
                .any(|line| line.starts_with("range: bytes=") && !line.ends_with('-'))
        })
        .collect()
}

#[test]
fn a_large_file_arrives_over_several_streams_and_hashes_as_one() {
    let body = body(2 * MIB);
    let serving = Serving {
        version: Some("v1"),
        ..SERVING
    };
    let server = serve(body.clone(), serving);
    let net = net(&server.url, 8);
    let (_folder, cache) = cache();
    let fetched = download(&net, &cache, &server.url, Expect::default());
    assert_eq!(fetched.digest, sha256(&body));
    assert_eq!(fetched.version.as_deref(), Some("v1"));
    assert_eq!(fs::read(cache.object_path(&fetched.digest)).unwrap(), *body);
    assert!(server.most() >= 2, "{} streams at once", server.most());
    let parts = parts(&server);
    assert_ne!(parts, Vec::<String>::new());
    for head in &parts {
        assert!(head.contains("if-range: \"v1\""), "{head}");
    }
    assert_eq!(
        net.work.counts().requests,
        server.heads().len() as u64,
        "every range is a counted request"
    );
    assert_eq!(net.work.counts().resumes, 0);
}

#[test]
fn a_file_is_split_only_when_it_is_large_and_its_ranges_are_safe_to_join() {
    let fast = Serving {
        rate: 8 * MIB,
        ..SERVING
    };
    for (serving, size, enabled, why) in [
        (
            Serving {
                ranges: false,
                ..fast
            },
            MIB,
            true,
            "no ranges",
        ),
        (Serving { etag: None, ..fast }, MIB, true, "no validator"),
        (
            Serving {
                etag: Some("W/\"weak\""),
                ..fast
            },
            MIB,
            true,
            "a weak validator",
        ),
        (fast, MIB / 8, true, "small"),
        (fast, MIB, false, "turned off"),
    ] {
        let body = body(size);
        let server = serve(body.clone(), serving);
        let mut net = net(&server.url, 8);
        net.split.when = if enabled {
            Splitting::Always
        } else {
            Splitting::Never
        };
        let (_folder, cache) = cache();
        let fetched = download(&net, &cache, &server.url, Expect::default());
        assert_eq!(fetched.digest, sha256(&body), "{why}");
        assert_eq!(server.heads().len(), 1, "{why}");
    }
}

#[test]
fn a_pinned_file_splits_without_validators() {
    let body = body(MIB);
    let server = serve(
        body.clone(),
        Serving {
            etag: None,
            ..SERVING
        },
    );
    let net = net(&server.url, 8);
    let (_folder, cache) = cache();
    let expect = Expect {
        sha256: Some(sha256(&body)),
        ..Expect::default()
    };
    let fetched = download(&net, &cache, &server.url, expect);
    assert_eq!(fetched.digest, sha256(&body));
    assert_ne!(parts(&server), Vec::<String>::new());
    assert!(server.heads().iter().all(|head| !head.contains("if-range")));
}

/// the requests that asked for the file from its first byte, so a count above one is a start
/// over.
fn from_the_start(server: &Server) -> usize {
    server
        .heads()
        .iter()
        .filter(|head| !head.contains("range:"))
        .count()
}

/// a pinned file's hash decides, while an unpinned file starts over.
#[test]
fn a_pinned_file_keeps_its_parts_when_another_server_labels_them_differently() {
    let body = body(MIB);
    let (sha256_pin, md5) = {
        let mut hasher = crate::digest::Hasher::with_md5();
        hasher.update(&body);
        hasher.finish()
    };
    let drifting = Serving {
        drift: Some("\"v2\""),
        ..SERVING
    };
    for (expect, why) in [
        (
            Expect {
                sha256: Some(sha256_pin),
                ..Expect::default()
            },
            "a pinned sha256",
        ),
        (
            Expect {
                md5,
                size: Some(MIB),
                ..Expect::default()
            },
            "a stated md5 and size",
        ),
    ] {
        let server = serve(body.clone(), drifting);
        let net = net(&server.url, 8);
        let (_folder, cache) = cache();
        let fetched = download(&net, &cache, &server.url, expect);
        assert_eq!(fetched.digest, sha256_pin, "{why}");
        assert_ne!(parts(&server), Vec::<String>::new(), "{why}");
        assert_eq!(from_the_start(&server), 1, "{why}: started over");
    }
    let server = serve(body, drifting);
    let net = net(&server.url, 8);
    let (_folder, cache) = cache();
    let fetched = download(&net, &cache, &server.url, Expect::default());
    assert_eq!(fetched.digest, sha256_pin);
    assert_eq!(
        from_the_start(&server),
        2,
        "nothing proves the unpinned parts"
    );
}

#[test]
fn a_whole_answer_to_a_range_stops_splitting() {
    for when in [Splitting::Always, Splitting::WhenSlow] {
        let body = body(MIB / 2);
        let server = serve(
            body.clone(),
            Serving {
                whole_for_parts: true,
                ..SERVING
            },
        );
        let mut net = net(&server.url, 8);
        net.split.when = when;
        let (_folder, cache) = cache();
        let fetched = download(&net, &cache, &server.url, Expect::default());
        assert_eq!(fetched.digest, sha256(&body), "{when:?}");
        assert_eq!(
            parts(&server).len(),
            1,
            "no range is asked for after a 200, {when:?}"
        );
        assert_eq!(
            net.work.counts().retries,
            0,
            "the first answer covers the rest, {when:?}"
        );
    }
}

#[test]
fn a_slow_stream_hands_its_answer_over_to_more_streams() {
    let body = body(2 * MIB);
    let server = serve(body.clone(), SERVING);
    let mut net = net(&server.url, 8);
    net.split.when = Splitting::WhenSlow;
    let (_folder, cache) = cache();
    let told = Mutex::new(Vec::new());
    let fetch = Fetch::new(server.url.clone());
    let fetched = block_on(net.download(&fetch, &cache, &|event| {
        if let Event::Streams(streams) = event {
            told.lock().unwrap().push(streams);
        }
        Ok(())
    }))
    .unwrap();
    assert_eq!(fetched.digest, sha256(&body));
    // the progress line says each stream added, from the second
    let told = told.into_inner().unwrap();
    let counted: Vec<usize> = (2..told.len() + 2).collect();
    assert_ne!(told, Vec::<usize>::new());
    assert_eq!(told, counted);
    let heads = server.heads();
    assert!(!heads[0].contains("range:"), "{}", heads[0]);
    assert_eq!(
        heads.len() - parts(&server).len(),
        1,
        "the first answer is read on from where the one stream stopped"
    );
    assert!(server.most() >= 2, "{} streams at once", server.most());
    for head in &parts(&server) {
        assert!(head.contains("if-range: \"v1\""), "{head}");
    }
    let counts = net.work.counts();
    assert_eq!(counts.requests, heads.len() as u64);
    assert_eq!(counts.resumes, 0);
}

#[test]
fn a_fast_stream_is_never_split_by_the_slow_rate_rule() {
    let split = starting(Splitting::WhenSlow);
    let piece = Some(SMALLEST_PIECE);
    for (rate, left, expected) in [
        (0.0, 2 * SMALLEST_PIECE, piece),
        (999_999.0, 2 * SMALLEST_PIECE, piece),
        (1_000_000.0, 2 * SMALLEST_PIECE, None),
        // a stalled stream has all the time in the world left, however little that is
        (0.0, 2 * SMALLEST_PIECE - 1, Some(LEAST_PIECE)),
        (f64::NAN, SPLIT_ABOVE, None),
        (f64::NAN, 3 * MIB, None),
    ] {
        assert_eq!(
            split.hand_over(rate, Some(rate), left),
            expected,
            "{rate} {left}"
        );
    }
}

/// kaggle's 17 MB zip, 300 ms away: a new connection's first window reads 0.7 MB/s, so it is never
/// judged on it. 600 ms away its second window still reads far under 1 MB/s, but nine times its
/// first, so it is still opening up. a stream that holds its slow rate, as a lossy link's does,
/// with noise under double, or stops, hands over.
#[test]
fn a_stream_still_opening_up_is_not_slow() {
    let split = starting(Splitting::WhenSlow);
    let left = 15 * MIB;
    assert_eq!(split.hand_over(700_000.0, None, left), None);
    assert_eq!(split.hand_over(0.0, None, left), None);
    assert_eq!(split.hand_over(680_000.0, Some(75_000.0), left), None);
    assert_eq!(split.hand_over(601_000.0, Some(300_000.0), left), None);
    assert_eq!(
        split.hand_over(600_000.0, Some(300_000.0), left),
        Some(1_500_000)
    );
    assert_eq!(
        split.hand_over(520_000.0, Some(400_000.0), left),
        Some(1_300_000)
    );
    assert_eq!(
        split.hand_over(400_000.0, Some(900_000.0), left),
        Some(1_000_000)
    );
    assert_eq!(split.hand_over(0.0, Some(0.0), left), Some(LEAST_PIECE));
    assert_eq!(
        split.hand_over(0.0, Some(3_000_000.0), left),
        Some(LEAST_PIECE)
    );
    assert_eq!(
        split.hand_over(0.0, Some(0.0), 2 * SMALLEST_PIECE),
        Some(SMALLEST_PIECE)
    );
}

/// s1 on the poor link: one stream of a 3 MiB file at 50 KB/s has a minute left, so it hands
/// over by time, where by size it waited for 16 MiB left. a piece is what a stream fetches in a
/// quarter of the horizon, from 512 KiB up to 8 MiB.
#[test]
fn a_slow_small_file_hands_over_by_time_left() {
    let split = starting(Splitting::WhenSlow);
    assert_eq!(
        (split.horizon, split.least),
        (Duration::from_secs(10), 512 * KIB)
    );
    assert_eq!(
        split.hand_over(50_000.0, Some(50_000.0), 3 * MIB),
        Some(512 * KIB)
    );
    // 256 KiB at 50 KB/s is 5 s, under the horizon
    assert_eq!(split.hand_over(50_000.0, Some(50_000.0), 256 * KIB), None);
    // two of the smallest pieces, and not a byte fewer
    assert_eq!(
        split.hand_over(50_000.0, Some(50_000.0), MIB),
        Some(512 * KIB)
    );
    assert_eq!(split.hand_over(50_000.0, Some(50_000.0), MIB - 1), None);
    // 9 MB at 900 KB/s is 10 s exactly, and a piece is 2.5 s of it
    assert_eq!(
        split.hand_over(900_000.0, Some(900_000.0), 9_000_000),
        Some(2_250_000)
    );
    assert_eq!(split.hand_over(900_000.0, Some(900_000.0), 8_999_999), None);
    // just under `SLOW` a piece is still far under the 8 MiB of a large file's
    assert_eq!(
        split.hand_over(990_000.0, Some(990_000.0), 15 * MIB),
        Some(2_475_000)
    );
    // a stream at `SLOW` or faster keeps its file whatever is left
    assert_eq!(
        split.hand_over(1_000_000.0, Some(1_000_000.0), 3 * MIB),
        None
    );
    assert_eq!(
        split.hand_over(4_000_000.0, Some(4_000_000.0), 60 * MIB),
        None
    );
    // a file under the size that splits is measured, but never split from its first answer
    let net = {
        let mut net = net(&Url::parse("http://127.0.0.1/").unwrap(), 8);
        net.split = split;
        net
    };
    let mut ranges = header::HeaderMap::new();
    ranges.insert(header::ACCEPT_RANGES, "bytes".parse().unwrap());
    let ok = StatusCode::OK;
    assert!(net.may_measure(Some(3 * MIB), ok, &ranges, true));
    assert!(!net.may_split(Some(3 * MIB), ok, &ranges, true));
    assert!(net.may_measure(Some(MIB), ok, &ranges, true));
    assert!(!net.may_measure(Some(MIB - 1), ok, &ranges, true));
    assert!(
        !net.may_measure(Some(3 * MIB), ok, &ranges, false),
        "unproven"
    );
    assert!(!net.may_measure(Some(3 * MIB), ok, &header::HeaderMap::new(), true));
    assert!(!net.may_measure(None, ok, &ranges, true), "no length");
    let mut off = net;
    off.split.when = Splitting::Never;
    assert!(!off.may_measure(Some(3 * MIB), ok, &ranges, true));
}

/// a slow stream of a file under the size that splits hands its answer over by time left, and
/// more streams fetch the rest with the same version proof.
#[test]
fn a_slow_small_file_splits_by_time_left() {
    let body = body(MIB);
    let server = serve(body.clone(), SERVING);
    let net = by_time(&server.url, 8);
    let (_folder, cache) = cache();
    let fetched = download(&net, &cache, &server.url, Expect::default());
    assert_eq!(fetched.digest, sha256(&body));
    assert_eq!(fs::read(cache.object_path(&fetched.digest)).unwrap(), *body);
    let heads = server.heads();
    assert_eq!(net.work.counts().requests, heads.len() as u64);
    assert_eq!(net.work.counts().resumes, 0);
    assert!(!heads[0].contains("range:"), "{}", heads[0]);
    assert_eq!(
        heads.len() - parts(&server).len(),
        1,
        "the first answer is read on from where the one stream stopped"
    );
    assert!(server.most() >= 2, "{} streams at once", server.most());
    assert!(server.most() <= crate::net::HOST_JOBS, "{}", server.most());
    for head in &parts(&server) {
        assert!(head.contains("if-range: \"v1\""), "{head}");
    }
}

/// what keeps a slow small file on its one stream: a server without ranges, no proof of the
/// version, splitting off, a rate cap that makes any stream look slow, no free slot, and a file
/// under two of the smallest pieces.
#[test]
fn a_slow_small_file_stays_one_stream_when_it_may_not_split() {
    type Row = (&'static str, Serving, u64, usize, fn(Net) -> Net);
    let same: fn(Net) -> Net = |net| net;
    let rows: [Row; 8] = [
        (
            "no ranges",
            Serving {
                ranges: false,
                ..SERVING
            },
            MIB,
            8,
            same,
        ),
        (
            "no validator",
            Serving {
                etag: None,
                ..SERVING
            },
            MIB,
            8,
            same,
        ),
        (
            "a weak validator",
            Serving {
                etag: Some("W/\"weak\""),
                ..SERVING
            },
            MIB,
            8,
            same,
        ),
        ("turned off", SERVING, MIB, 8, |mut net| {
            net.split.when = Splitting::Never;
            net
        }),
        (
            "a rate cap",
            Serving {
                rate: 64 * MIB,
                ..SERVING
            },
            MIB,
            8,
            |net| net.with_rate(Some(Arc::new(Rate::new(2 * MIB)))),
        ),
        ("one job", SERVING, MIB, 1, same),
        ("one slot at the host", SERVING, MIB, 8, |net| {
            net.with_host_jobs(1)
        }),
        (
            "under two pieces",
            Serving {
                rate: 64 * KIB,
                ..SERVING
            },
            32 * KIB - 4,
            8,
            same,
        ),
    ];
    for (why, serving, size, jobs, shape) in rows {
        let body = body(size);
        let server = serve(body.clone(), serving);
        let net = shape(by_time(&server.url, jobs));
        let (_folder, cache) = cache();
        let fetched = download(&net, &cache, &server.url, Expect::default());
        assert_eq!(fetched.digest, sha256(&body), "{why}");
        assert_eq!(server.heads().len(), 1, "{why}: {:?}", server.heads());
        assert_eq!(net.work.counts().retries, 0, "{why}");
    }
}

/// a range answered with the whole file stops the split, and the first answer brings the rest.
#[test]
fn a_whole_answer_to_a_range_of_a_small_file_stops_splitting() {
    let body = body(MIB);
    let server = serve(
        body.clone(),
        Serving {
            whole_for_parts: true,
            ..SERVING
        },
    );
    let net = by_time(&server.url, 8);
    let (_folder, cache) = cache();
    let fetched = download(&net, &cache, &server.url, Expect::default());
    assert_eq!(fetched.digest, sha256(&body));
    assert_eq!(parts(&server).len(), 1, "no range is asked for after a 200");
    assert_eq!(net.work.counts().retries, 0);
    assert_eq!(from_the_start(&server), 1);
}

/// another `ETag` on the parts starts an unpinned file over once, as one stream, while a pinned
/// file keeps its parts and its hash decides.
#[test]
fn a_small_file_whose_parts_change_version_starts_over_once_unless_pinned() {
    let body = body(MIB);
    let drifting = Serving {
        drift: Some("\"v2\""),
        ..SERVING
    };
    let server = serve(body.clone(), drifting);
    let net = by_time(&server.url, 8);
    let (_folder, unpinned) = cache();
    let fetched = download(&net, &unpinned, &server.url, Expect::default());
    assert_eq!(fetched.digest, sha256(&body));
    assert_eq!(from_the_start(&server), 2, "{:?}", server.heads());
    let heads = server.heads();
    assert!(!heads.last().unwrap().contains("range:"), "{heads:?}");
    let server = serve(body.clone(), drifting);
    let net = by_time(&server.url, 8);
    let (_other, cache) = cache();
    let expect = Expect {
        sha256: Some(sha256(&body)),
        ..Expect::default()
    };
    let fetched = download(&net, &cache, &server.url, expect);
    assert_eq!(fetched.digest, sha256(&body));
    assert_ne!(parts(&server), Vec::<String>::new());
    assert_eq!(from_the_start(&server), 1, "{:?}", server.heads());
    assert!(server.heads().iter().all(|head| !head.contains("if-range")));
}

/// a part whose `Content-Range` says nothing readable cannot be joined, so the file starts over
/// once, as one stream.
#[test]
fn a_malformed_range_starts_a_small_file_over_as_one_stream() {
    let body = body(MIB);
    let server = serve(
        body.clone(),
        Serving {
            malformed: true,
            ..SERVING
        },
    );
    let net = by_time(&server.url, 8);
    let (_folder, cache) = cache();
    let fetched = download(&net, &cache, &server.url, Expect::default());
    assert_eq!(fetched.digest, sha256(&body));
    assert_eq!(from_the_start(&server), 2, "{:?}", server.heads());
    assert!(!server.heads().last().unwrap().contains("range:"));
}

/// parts from another version of a pinned file of the same size miss the pin, so the download
/// starts over once, as one stream, and takes its name only with the pinned bytes.
#[test]
fn a_pinned_small_file_of_two_versions_starts_over_once_as_one_stream() {
    let body = body(MIB);
    let server = serve(
        body.clone(),
        Serving {
            mixed: true,
            ..SERVING
        },
    );
    let net = by_time(&server.url, 8);
    let (_folder, cache) = cache();
    let restarts = AtomicUsize::new(0);
    let fetch = Fetch {
        expect: Expect {
            sha256: Some(sha256(&body)),
            ..Expect::default()
        },
        ..Fetch::new(server.url.clone())
    };
    let heard = |event| {
        if matches!(event, Event::Restart(Restart::Mismatched)) {
            restarts.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    };
    let fetched = block_on(net.download(&fetch, &cache, &heard)).unwrap();
    assert_eq!(fetched.digest, sha256(&body));
    assert_eq!(fs::read(cache.object_path(&fetched.digest)).unwrap(), *body);
    assert_eq!(restarts.load(Ordering::SeqCst), 1);
    assert_ne!(parts(&server), Vec::<String>::new());
    assert_eq!(from_the_start(&server), 2, "{:?}", server.heads());
    assert!(!server.heads().last().unwrap().contains("range:"));
}

/// slow small files at once share the host's slots: they never hold more than the host allows,
/// and each arrives whole.
#[test]
fn several_slow_small_files_split_within_the_hosts_slots() {
    let body = body(MIB);
    let server = serve(body.clone(), SERVING);
    let net = by_time(&server.url, 8);
    let (_folder, cache) = cache();
    let fetches: Vec<Fetch> = ["a.bin", "b.bin", "c.bin"]
        .iter()
        .map(|name| Fetch::new(server.url.join(name).unwrap()))
        .collect();
    let (a, b, c) = block_on(async {
        tokio::join!(
            net.download(&fetches[0], &cache, &|_| Ok(())),
            net.download(&fetches[1], &cache, &|_| Ok(())),
            net.download(&fetches[2], &cache, &|_| Ok(())),
        )
    });
    for fetched in [a, b, c] {
        assert_eq!(fetched.unwrap().digest, sha256(&body));
    }
    assert!(server.most() <= crate::net::HOST_JOBS, "{}", server.most());
    assert_ne!(parts(&server), Vec::<String>::new());
    assert_eq!(net.work.counts().requests, server.heads().len() as u64);
}

/// a small file behind a redirect splits at the server it was sent to, each part asked of the
/// link it was given, under the slots of that link's host.
#[test]
fn a_slow_small_file_behind_a_redirect_splits_where_it_was_sent() {
    use crate::net::scripted::{reply, route};
    let body = body(MIB);
    let server = serve(body.clone(), SERVING);
    let target = server.url.to_string();
    let (origin, asked) = route(move |_| reply("302 Found", &[("Location", &target)], b""));
    let net = by_time(&server.url, 8);
    net.typed(&origin);
    let (_folder, cache) = cache();
    let fetched = download(&net, &cache, &origin, Expect::default());
    assert_eq!(fetched.digest, sha256(&body));
    assert_eq!(asked.lock().unwrap().len(), server.heads().len());
    assert_ne!(parts(&server), Vec::<String>::new());
    assert!(server.most() >= 2, "{} streams at once", server.most());
    assert!(server.most() <= crate::net::HOST_JOBS, "{}", server.most());
}

/// the small-body path and the time rule never meet as a run starts: a body read whole in one
/// step is under two of the smallest pieces, so it is never measured.
#[test]
fn a_body_read_whole_is_never_measured() {
    let split = starting(Splitting::WhenSlow);
    let net = {
        let mut net = net(&Url::parse("http://127.0.0.1/").unwrap(), 8);
        net.split = split;
        net
    };
    let mut ranges = header::HeaderMap::new();
    ranges.insert(header::ACCEPT_RANGES, "bytes".parse().unwrap());
    let ok = StatusCode::OK;
    assert!(!net.may_measure(Some(crate::net::download::SMALL_BODY), ok, &ranges, true));
    assert!(net.may_measure(Some(2 * split.least), ok, &ranges, true));
}

/// a slow body small enough to be read whole, but one that may split, streams instead: it is
/// recorded once a save is due, as any slow download is, then hands over at its second measure,
/// and arrives whole.
#[test]
fn a_slow_small_body_is_recorded_then_hands_over() {
    let body = body(200 * KIB);
    let server = serve(
        body.clone(),
        Serving {
            rate: 32 * KIB,
            ..SERVING
        },
    );
    let mut net = by_time(&server.url, 8);
    // a save is due a second before the first measure ends, as in a run
    net.split.window = WINDOW;
    let (_folder, cache) = cache();
    let crate::cache::Claim::Owned(partial) = cache.claim(server.url.as_str()).unwrap() else {
        panic!("nothing else holds the download");
    };
    let fetch = Fetch {
        claimed: Some(partial.clone()),
        ..Fetch::new(server.url.clone())
    };
    let recorded = AtomicBool::new(false);
    let heard = |event| {
        if matches!(event, Event::Bytes(_))
            && server.heads().len() == 1
            && partial
                .resumable()
                .is_some_and(|(received, _)| received > 0)
        {
            recorded.store(true, Ordering::SeqCst);
        }
        Ok(())
    };
    let fetched = block_on(net.download(&fetch, &cache, &heard)).unwrap();
    assert_eq!(fetched.digest, sha256(&body));
    assert_eq!(fs::read(cache.object_path(&fetched.digest)).unwrap(), *body);
    assert!(
        recorded.load(Ordering::SeqCst),
        "recorded before the hand over"
    );
    assert_ne!(parts(&server), Vec::<String>::new());
    assert_eq!(from_the_start(&server), 1);
}

/// a slow download its server may send as a zip of the file, as kaggle sends one, splits into
/// ranges of the zip with the zip's own version proof, and the file is taken out and checked
/// against its pin once the zip is whole. the zip never takes a cache name.
#[test]
fn a_slow_zipped_download_splits_and_is_taken_out_after() {
    let file = body(MIB);
    let zip = crate::net::download::zipped_tests::stored_zip("big.csv", &file);
    let server = serve(Arc::new(zip.clone()), SERVING);
    let net = by_time(&server.url, 8);
    let (_folder, cache) = cache();
    let fetch = Fetch {
        expect: Expect {
            sha256: Some(sha256(&file)),
            size: Some(MIB),
            ..Expect::default()
        },
        member: Some("data/big.csv".to_owned()),
        ..Fetch::new(server.url.clone())
    };
    let fetched = block_on(net.download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(fetched.digest, sha256(&file));
    assert_eq!(fetched.size, MIB);
    assert_eq!(
        fetched.moved,
        zip.len() as u64,
        "no byte of the zip came twice"
    );
    assert_eq!(fs::read(cache.object_path(&fetched.digest)).unwrap(), *file);
    assert!(cache.find(&sha256(&zip), None).is_none());
    let parts = parts(&server);
    assert_ne!(parts, Vec::<String>::new());
    for head in &parts {
        assert!(head.contains("if-range: \"v1\""), "{head}");
    }
    assert_eq!(from_the_start(&server), 1);
}

#[test]
fn a_stream_that_makes_the_download_no_faster_is_the_last() {
    let window = Duration::from_millis(100);
    let start = Instant::now();
    let at = |millis| start + Duration::from_millis(millis);
    // 1 MiB a window before the stream is added, then the same with it
    let mut probe = Probe::Measure {
        since: start,
        delivered: 0,
    };
    assert_eq!(probe.step(at(50), MIB / 2, false, false, window), None);
    let before = probe.step(at(100), MIB, false, false, window).unwrap();
    probe = Probe::Wait { id: 1, before };
    assert_eq!(probe.step(at(110), MIB, false, false, window), None);
    assert!(matches!(probe, Probe::Wait { .. }), "waits for the stream");
    assert_eq!(probe.step(at(120), MIB, true, false, window), None);
    assert_eq!(probe.step(at(200), 2 * MIB, true, false, window), None);
    assert_eq!(probe.step(at(220), 2 * MIB, true, false, window), None);
    assert!(matches!(probe, Probe::Recheck { from: None, .. }));
    // measured again from five windows on, over ten: 1.1 MiB a window, over the rate before, stands
    assert_eq!(probe.step(at(720), 7 * MIB, true, false, window), None);
    assert_eq!(probe.step(at(1720), 18 * MIB, true, false, window), None);
    assert!(matches!(probe, Probe::Settled));
    assert_eq!(probe.step(at(9000), 90 * MIB, true, false, window), None);
}

#[test]
fn a_stream_that_makes_the_download_faster_lets_another_in() {
    let window = Duration::from_millis(100);
    let start = Instant::now();
    let at = |millis| start + Duration::from_millis(millis);
    let mib = 1_048_576.0;
    let mut probe = Probe::Wait {
        id: 1,
        before: 10.0 * mib,
    };
    assert_eq!(probe.step(at(0), 0, true, false, window), None);
    // 2 MiB in a tenth of a second is twice the rate before
    let after = probe.step(at(100), 2 * MIB, true, false, window).unwrap();
    assert!((after - 20.0 * mib).abs() < mib, "{after}");
    // a stream that ended before it delivered anything measures again
    let mut probe = Probe::Wait { id: 1, before: 1.0 };
    assert_eq!(probe.step(at(10), 5, false, true, window), None);
    assert!(matches!(probe, Probe::Measure { delivered: 5, .. }));
}

/// two streams' first window read 256 KB/s, a burst on a lossy link; three then sustain 190 KB/s
/// late and long, under it, so one stream more is wanted, once.
#[test]
fn a_burst_that_settled_a_split_lets_one_more_stream_in() {
    let window = Duration::from_millis(100);
    let start = Instant::now();
    let at = |millis| start + Duration::from_millis(millis);
    let mut probe = Probe::Wait {
        id: 2,
        before: 256_000.0,
    };
    assert_eq!(probe.step(at(0), 0, true, false, window), None);
    // three streams read 250 KB/s, under 1.15 times the burst: settled, to be measured again
    assert_eq!(probe.step(at(100), 25_000, true, false, window), None);
    assert!(matches!(probe, Probe::Recheck { from: None, .. }));
    // nothing is measured in the first five windows after the settle
    assert_eq!(probe.step(at(500), 100_000, true, false, window), None);
    assert!(matches!(probe, Probe::Recheck { from: None, .. }));
    assert_eq!(probe.step(at(600), 120_000, true, false, window), None);
    assert_eq!(probe.step(at(1500), 290_000, true, false, window), None);
    // ten windows on: 190,000 bytes a second, under the 256,000 that settled it
    let sustained = probe.step(at(1600), 310_000, true, false, window).unwrap();
    assert!((sustained - 190_000.0).abs() < 1.0, "{sustained}");
    assert!(matches!(probe, Probe::Settled), "measured again once");
    assert_eq!(probe.step(at(9000), 9_000_000, true, false, window), None);
}

/// a settle on a steady window stands: three streams sustain 140 KB/s late and long, over the
/// 130 KB/s that settled it, or exactly 130.
#[test]
fn a_steady_window_that_settled_a_split_stands() {
    let window = Duration::from_millis(100);
    let start = Instant::now();
    let at = |millis| start + Duration::from_millis(millis);
    let mut probe = Probe::Wait {
        id: 2,
        before: 130_000.0,
    };
    assert_eq!(probe.step(at(0), 0, true, false, window), None);
    assert_eq!(probe.step(at(100), 14_000, true, false, window), None);
    assert!(matches!(probe, Probe::Recheck { .. }));
    assert_eq!(probe.step(at(600), 70_000, true, false, window), None);
    assert_eq!(probe.step(at(1600), 210_000, true, false, window), None);
    assert!(matches!(probe, Probe::Settled));
    // sustaining exactly the rate that settled it is no burst either
    let mut probe = Probe::Recheck {
        stopped: 130_000.0,
        settled: at(0),
        from: None,
    };
    assert_eq!(probe.step(at(500), 0, true, false, window), None);
    assert_eq!(probe.step(at(1500), 130_000, true, false, window), None);
    assert!(matches!(probe, Probe::Settled));
}

#[test]
fn a_stream_is_added_only_when_a_slot_is_free() {
    let body = body(MIB / 2);
    let server = serve(body.clone(), SERVING);
    let net = net(&server.url, 1);
    let (_folder, cache) = cache();
    let fetched = download(&net, &cache, &server.url, Expect::default());
    assert_eq!(fetched.digest, sha256(&body));
    assert_eq!(server.heads().len(), 1);
}

#[test]
fn a_resume_fetches_only_the_ranges_not_kept() {
    for when in [Splitting::Always, Splitting::WhenSlow] {
        let body = body(MIB);
        let server = serve(body.clone(), SERVING);
        let mut net = net(&server.url, 8);
        net.split.when = when;
        let (_folder, cache) = cache();
        keep_both_ends(&cache, &server.url, &body);
        let fetched = download(&net, &cache, &server.url, Expect::default());
        assert_eq!(fetched.digest, sha256(&body), "{when:?}");
        let first = &server.heads()[0];
        assert!(
            first.contains(&format!("range: bytes={}-", MIB / 4)),
            "{first}"
        );
        assert!(first.contains("if-range: \"v1\""), "{first}");
        let counts = net.work.counts();
        assert_eq!(counts.resumes, 1, "{when:?}");
        assert!(
            counts.bytes_down < 3 * MIB / 4,
            "the kept quarter at the end came again, {when:?}: {} bytes",
            counts.bytes_down
        );
    }
}

#[test]
fn a_rate_capped_resume_fetches_only_the_ranges_not_kept() {
    for when in [Splitting::Always, Splitting::WhenSlow] {
        let body = body(MIB);
        let server = serve(body.clone(), SERVING);
        let rate = Some(std::sync::Arc::new(Rate::new(1 << 20)));
        let mut net = net(&server.url, 8).with_rate(rate);
        net.split.when = when;
        let (_folder, cache) = cache();
        keep_both_ends(&cache, &server.url, &body);
        let fetch = Fetch::new(server.url.clone());
        // a hang guard only: a round takes about half a second, and a busy disk has held the
        // cache's writes for 15 s
        let fetched = block_on(async {
            tokio::time::timeout(
                Duration::from_secs(120),
                net.download(&fetch, &cache, &|_| Ok(())),
            )
            .await
            .unwrap()
        })
        .unwrap();
        assert_eq!(fetched.size, MIB, "{when:?}");
        assert_eq!(fetched.digest, sha256(&body), "{when:?}");
        assert_eq!(fs::read(cache.object_path(&fetched.digest)).unwrap(), *body);
        let first = &server.heads()[0];
        assert!(
            first.contains(&format!("range: bytes={}-", MIB / 4)),
            "{first}"
        );
        assert!(first.contains("if-range: \"v1\""), "{first}");
        let counts = net.work.counts();
        assert_eq!(counts.resumes, 1, "{when:?}");
        assert_eq!(counts.retries, 0, "{when:?}");
        assert!(
            counts.bytes_down < 3 * MIB / 4,
            "the kept quarter at the end came again, {when:?}: {} bytes",
            counts.bytes_down
        );
    }
}

/// a resume whose file may not split, as with splitting off, fills the gap its kept ranges leave
/// with the one answer it has, however free the slots and however long the gap takes.
#[test]
fn a_resume_that_may_not_split_adds_no_stream() {
    let body = body(MIB);
    let server = serve(
        body.clone(),
        Serving {
            rate: MIB,
            ..SERVING
        },
    );
    let mut net = net(&server.url, 8);
    net.split.when = Splitting::Never;
    let (_folder, cache) = cache();
    keep_both_ends(&cache, &server.url, &body);
    let fetched = download(&net, &cache, &server.url, Expect::default());
    assert_eq!(fetched.digest, sha256(&body));
    let heads = server.heads();
    assert_eq!((heads.len(), server.most()), (1, 1), "{heads:?}");
}

#[test]
fn a_finished_stream_takes_half_of_the_largest_range_left() {
    let mut board = Board::new(vec![(0, 100)]);
    assert_eq!(board.assign(1, 10), Some((50, 100)));
    assert_eq!(board.share(0).map(|share| share.end), Some(50));
    assert_eq!(board.deliver(1, 30), (50, 30));
    assert_eq!(
        board.assign(2, 10),
        Some((25, 50)),
        "stream 0 had the most left"
    );
    assert_eq!(board.assign(3, 15), None, "no half left is 15 bytes");
}

#[test]
fn a_range_given_up_goes_back_to_an_answer_that_runs_on() {
    let mut board = Board::new(vec![(0, 100)]);
    assert_eq!(board.assign(1, 10), Some((50, 100)));
    board.give_back(1);
    assert_eq!(board.share(0).map(|share| share.end), Some(100));
    assert_eq!(board.free, []);
    // a stream whose answer ends with its range cannot grow, so the rest waits for another
    assert_eq!(board.assign(2, 10), Some((50, 100)));
    assert_eq!(board.deliver(2, 10), (50, 10));
    board.give_back(2);
    assert_eq!(board.free, [(60, 100)]);
    assert_eq!(board.assign(3, 10), Some((60, 100)));
}

#[test]
fn kept_ranges_leave_gaps_for_the_streams() {
    let mut board = Board::new(vec![(3, 6), (9, 12)]);
    assert_eq!(
        board.share(0).map(|share| (share.next, share.end)),
        Some((3, 6))
    );
    assert_eq!(
        board.deliver(0, 5),
        (3, 3),
        "a stream takes only its own share"
    );
    assert!(!board.finished());
    assert_eq!(board.assign(0, 1), Some((9, 12)));
    assert_eq!(board.deliver(0, 3), (9, 3));
    assert!(board.finished());
}

#[test]
fn a_full_reply_replaces_saved_ranges_when_prefix_empty() {
    let body = body(4 * MIB);
    for pinned in [false, true] {
        let server = serve(
            body.clone(),
            Serving {
                etag: Some("\"v2\""),
                // one stream may run, so pacing it would only make the test slow
                rate: u64::MAX,
                ..SERVING
            },
        );
        let net = net(&server.url, 1);
        let (_folder, cache) = cache();
        let pin = pinned.then(|| sha256(&body));
        let claimed = cache
            .claim_pinned(server.url.as_str(), pin.as_ref())
            .unwrap();
        let crate::cache::Claim::Owned(partial) = claimed else {
            panic!("nothing else holds the download");
        };
        let validators = Validators {
            etag: Some("\"v1\"".to_owned()),
            last_modified: None,
            ..Validators::default()
        };
        let mut writer = partial
            .writer(0, Some(4 * MIB), validators, false, true)
            .unwrap();
        writer
            .write_at(3 * MIB, &vec![0xff; usize::try_from(MIB).unwrap()])
            .unwrap();
        writer.save().unwrap();
        drop(writer);
        assert_eq!(partial.resumable().unwrap().0, 0);
        drop(partial);
        let fetched = download(
            &net,
            &cache,
            &server.url,
            Expect {
                sha256: pinned.then(|| sha256(&body)),
                ..Expect::default()
            },
        );
        assert_eq!(fetched.digest, sha256(&body), "pinned={pinned}");
        assert_eq!(fs::read(cache.object_path(&fetched.digest)).unwrap(), *body);
        let heads = server.heads();
        assert!(heads[0].contains("range: bytes=0-"), "{}", heads[0]);
        assert!(heads[0].contains("if-range: \"v1\""), "{}", heads[0]);
        assert_eq!(
            heads.len(),
            1,
            "a full replacement needs no further request"
        );
    }
}

#[test]
fn terminal_stream_failures_win_in_either_arrival_order() {
    let url = Url::parse("https://example.org/file").unwrap();
    for terminal_first in [false, true] {
        let terminal = failure::refusal(
            &url,
            StatusCode::FORBIDDEN,
            &header::HeaderMap::new(),
            |_| None,
        );
        let transient = failure::transient("a connection broke".to_owned());
        let failures = if terminal_first {
            [terminal, transient]
        } else {
            [transient, terminal]
        };
        let mut outcome = None;
        for failure in failures {
            keep_failure(&mut outcome, failure);
        }
        assert!(matches!(outcome, Some(Failure::Final(error)) if error.kind == Kind::AuthRequired));
    }
}

/// the board hands out and takes back exact ranges: a half of exactly one piece is taken, every
/// byte taken is counted, a stream that fetched all of its share gives back no empty range,
/// ranges given back wait in order, and an answer that ends early gives back only what it skips.
#[test]
fn the_board_hands_out_and_takes_back_exact_ranges() {
    let mut board = Board::new(vec![(0, 100)]);
    assert_eq!(board.assign(1, 50), Some((50, 100)));
    assert_eq!(board.deliver(0, 20), (0, 20));
    assert_eq!(board.deliver(1, 30), (50, 30));
    assert_eq!(board.delivered, 50);
    assert_eq!(board.deliver(1, 20), (80, 20));
    board.give_back(1);
    assert_eq!(board.free, []);

    let mut waiting = Board::default();
    for range in [(60, 70), (20, 30), (40, 50)] {
        waiting.release(range);
    }
    assert_eq!(waiting.free, [(20, 30), (40, 50), (60, 70)]);

    for (end, share, free) in [
        (0, (0, 100), vec![]),
        (100, (0, 100), vec![]),
        (60, (0, 60), vec![(60, 100)]),
    ] {
        let mut board = Board::new(vec![(0, 100)]);
        board.ends(0, end);
        let left = board.share(0).map(|share| (share.next, share.end));
        assert_eq!(
            (left, board.free),
            (Some(share), free),
            "an answer to {end}"
        );
    }
}
