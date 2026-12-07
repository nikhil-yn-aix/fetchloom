use std::io::Write;
use std::sync::{Arc, Mutex};

use super::split::SPLIT_ABOVE;
use super::*;
use crate::net::Options;
use crate::net::address::Reach;
use crate::net::scripted::{head, lines, reply, route, serve};
use crate::test_support::block_on;

impl Chunks for tokio::sync::mpsc::Receiver<Bytes> {
    async fn chunk(&mut self) -> Result<Option<Bytes>, reqwest::Error> {
        Ok(self.recv().await)
    }
}

fn poll<F: std::future::Future>(future: std::pin::Pin<&mut F>) -> std::task::Poll<F::Output> {
    future.poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
}

#[tokio::test(start_paused = true)]
async fn a_stalled_adaptive_stream_keeps_its_idle_deadline() {
    let url = Url::parse("https://example.org/file").unwrap();
    let mut net = net(&url);
    net.split.piece = 1024;
    net.split.window = std::time::Duration::from_millis(20);
    net.idle = std::time::Duration::from_millis(250);
    let (source, mut chunks) = tokio::sync::mpsc::channel(16);
    source.send(Bytes::from(vec![b'x'; 3072])).await.unwrap();
    let (sender, mut written) = tokio::sync::mpsc::channel(16);
    let listener = |_| Ok(());
    let mut reading =
        std::pin::pin!(net.read_stream(&url, &mut chunks, &sender, 0, &listener, Some(4096)));
    assert!(poll(reading.as_mut()).is_pending());
    // with 1024 bytes left, under two pieces, no window hands the body over
    for _ in 0..12 {
        tokio::time::advance(std::time::Duration::from_millis(20)).await;
        assert!(poll(reading.as_mut()).is_pending());
    }
    tokio::time::advance(std::time::Duration::from_millis(10)).await;
    let std::task::Poll::Ready(Err(Failure::Transient { reason, .. })) = poll(reading.as_mut())
    else {
        panic!("the unchanged idle deadline must end the stalled body");
    };
    assert!(reason.contains("sent nothing for 0 s"), "{reason}");
    assert_eq!(net.work.counts().bytes_down, 3072);
    assert_eq!(
        written.try_recv().unwrap().chunks,
        vec![Bytes::from(vec![b'x'; 3072])]
    );
}

/// a server that goes quiet in the middle of a file leaves what it sent with the stream, in a
/// batch smaller than the writer takes at once. once the quiet lasts a second, the stream hands
/// every byte to the writer, so a run killed while it waits loses none of them.
#[tokio::test(start_paused = true)]
async fn a_quiet_servers_bytes_go_to_the_writer_within_a_second() {
    let url = Url::parse("https://example.org/file").unwrap();
    let mut net = net(&url);
    net.idle = std::time::Duration::from_secs(30);
    let (source, mut chunks) = tokio::sync::mpsc::channel(16);
    source.send(Bytes::from(vec![b'x'; 4096])).await.unwrap();
    let (sender, mut written) = tokio::sync::mpsc::channel(16);
    let listener = |_| Ok(());
    let mut reading =
        std::pin::pin!(net.read_stream(&url, &mut chunks, &sender, 0, &listener, None));
    assert!(poll(reading.as_mut()).is_pending());
    let moment = std::time::Duration::from_millis(1);
    tokio::time::advance(SAVE_EVERY.saturating_sub(moment)).await;
    assert!(poll(reading.as_mut()).is_pending());
    assert!(written.try_recv().is_err(), "a moment's quiet is no stall");
    tokio::time::advance(moment).await;
    assert!(poll(reading.as_mut()).is_pending());
    let handed = written
        .try_recv()
        .expect("a second's quiet hands the bytes to the writer");
    assert_eq!(handed.chunks, vec![Bytes::from(vec![b'x'; 4096])]);
    assert!(handed.record, "the writer records them at once");
    tokio::time::advance(5 * SAVE_EVERY).await;
    assert!(poll(reading.as_mut()).is_pending());
    assert!(written.try_recv().is_err(), "nothing new came to hand over");
}

/// a slow server, never quiet for a second, fills a batch only after many seconds, so the bytes
/// of a batch go to the writer once the first of them waited a second.
#[tokio::test(start_paused = true)]
async fn a_slow_servers_bytes_go_to_the_writer_a_second_after_they_came() {
    let url = Url::parse("https://example.org/file").unwrap();
    let mut net = net(&url);
    net.idle = std::time::Duration::from_secs(30);
    let (source, mut chunks) = tokio::sync::mpsc::channel(16);
    let (sender, mut written) = tokio::sync::mpsc::channel(16);
    let listener = |_| Ok(());
    let mut reading =
        std::pin::pin!(net.read_stream(&url, &mut chunks, &sender, 0, &listener, None));
    source.send(Bytes::from(vec![b'x'; 4096])).await.unwrap();
    assert!(poll(reading.as_mut()).is_pending());
    let gap = SAVE_EVERY * 2 / 5;
    for _ in 0..2 {
        tokio::time::advance(gap).await;
        source.send(Bytes::from(vec![b'x'; 4096])).await.unwrap();
        assert!(poll(reading.as_mut()).is_pending());
        assert!(written.try_recv().is_err(), "the first bytes waited less");
    }
    tokio::time::advance(gap).await;
    source.send(Bytes::from(vec![b'x'; 4096])).await.unwrap();
    assert!(poll(reading.as_mut()).is_pending());
    let handed = written
        .try_recv()
        .expect("bytes that waited a second go to the writer");
    assert_eq!(handed.chunks, vec![Bytes::from(vec![b'x'; 4096]); 4]);
    assert!(handed.record, "the writer records them at once");
}

/// a server that sends a byte every 2 s is never silent for the 5 s timeout. yet a window as
/// long as the timeout that moves less than 1 KiB fails the try as a silence does, keeping the
/// bytes it counted. a slow body that moves more goes on.
#[tokio::test(start_paused = true)]
async fn a_body_that_trickles_in_fails_the_try_as_a_silence_does() {
    let url = Url::parse("https://example.org/file").unwrap();
    let mut net = net(&url);
    net.idle = std::time::Duration::from_secs(5);
    for (chunk, trickles) in [(1, true), (512, false)] {
        let (source, mut chunks) = tokio::sync::mpsc::channel(16);
        let (sender, mut written) = tokio::sync::mpsc::channel(16);
        let listener = |_| Ok(());
        let mut reading =
            std::pin::pin!(net.read_stream(&url, &mut chunks, &sender, 0, &listener, None));
        assert!(poll(reading.as_mut()).is_pending());
        for _ in 0..2 {
            tokio::time::advance(std::time::Duration::from_secs(2)).await;
            source.send(Bytes::from(vec![b'x'; chunk])).await.unwrap();
            assert!(poll(reading.as_mut()).is_pending());
        }
        tokio::time::advance(std::time::Duration::from_secs(2)).await;
        source.send(Bytes::from(vec![b'x'; chunk])).await.unwrap();
        let read = poll(reading.as_mut());
        if trickles {
            let std::task::Poll::Ready(Err(Failure::Transient { reason, .. })) = read else {
                panic!("a body trickling in went on");
            };
            assert_eq!(reason, "example.org sent only 3 B in 5 s");
            let mut kept = 0;
            while let Ok(handed) = written.try_recv() {
                kept += handed.chunks.iter().map(Bytes::len).sum::<usize>();
            }
            assert_eq!(kept, 3, "the bytes the reason counts are kept");
        } else {
            assert!(read.is_pending(), "1.5 KiB in 6 s is slow, not stalled");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn bytes_waiting_when_the_idle_deadline_is_found_passed_are_no_silence() {
    let url = Url::parse("https://example.org/file").unwrap();
    let mut net = net(&url);
    net.idle = std::time::Duration::from_secs(30);
    // a stopped process, as a closed laptop's, wakes with its deadline gone and bytes waiting;
    // a select picks either first at random, so the stop is tried many times
    for _ in 0..32 {
        let (source, mut chunks) = tokio::sync::mpsc::channel(16);
        let (sender, _written) = tokio::sync::mpsc::channel(16);
        let listener = |_| Ok(());
        let mut reading =
            std::pin::pin!(net.read_stream(&url, &mut chunks, &sender, 0, &listener, None));
        assert!(poll(reading.as_mut()).is_pending());
        tokio::time::advance(std::time::Duration::from_mins(2)).await;
        source.send(Bytes::from_static(b"abcd")).await.unwrap();
        drop(source);
        let std::task::Poll::Ready(read) = poll(reading.as_mut()) else {
            panic!("the bytes and the end were both waiting");
        };
        assert!(
            matches!(read, Ok(None)),
            "the waiting bytes were taken for silence"
        );
    }
}

#[tokio::test]
async fn an_uncontended_claim_rechecks_bytes_published_after_the_cache_miss() {
    let bytes = b"data";
    let digest = crate::digest::sha256(bytes);
    let md5 = Md5::from_hex("8d777f385d3dfec8815d20f7496026dc").unwrap();
    for expect in [
        Expect {
            sha256: Some(digest),
            size: Some(4),
            ..Expect::default()
        },
        Expect {
            md5: Some(md5),
            size: Some(4),
            ..Expect::default()
        },
    ] {
        let directory = tempfile::tempdir().unwrap();
        let cache = Cache::open(directory.path().join("cache")).unwrap();
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!(
            "http://{}/published",
            server.local_addr().unwrap()
        ))
        .unwrap();
        let net = net(&url);
        let fetch = Fetch {
            expect,
            ..Fetch::new(url.clone())
        };
        assert!(net.in_cache(&fetch, &cache).is_none());

        crate::test_support::store(&cache, bytes);
        cache
            .save_stated_md5(
                &md5,
                url.as_str(),
                &crate::cache::Stated {
                    digest,
                    size: 4,
                    version: None,
                },
            )
            .unwrap();
        // the bytes were published before the claim, so the claim finds them and asks nothing
        let fetched = tokio::select! {
            result = net.claim_and_download(&fetch, &cache, None, &|_| Ok(())) => result.unwrap(),
            _ = server.accept() => panic!("a newly claimed download fetched bytes already published after its cache miss"),
        };
        assert_eq!(fetched.origin, Origin::Cache);
        assert_eq!(fetched.digest, digest);
        assert_eq!(fetched.size, 4);
        assert_eq!(net.work.counts().requests, 0);
        assert_eq!(net.work.counts().bytes_down, 0);
        assert_eq!(net.work.counts().downloads_skipped, 1);
    }
}

#[test]
fn a_pinned_sha256_leaves_no_md5_to_compute() {
    let md5 = Md5::from_hex("8d777f385d3dfec8815d20f7496026dc");
    let sha256 = Some(crate::digest::sha256(b"data"));
    assert!(
        !Expect {
            sha256,
            md5,
            size: None,
        }
        .needs_md5(),
        "bytes matching the pinned sha256 match the md5 recorded beside it"
    );
    assert!(
        Expect {
            md5,
            ..Expect::default()
        }
        .needs_md5()
    );
    assert!(!Expect::default().needs_md5());
}

#[test]
fn integrity_errors_mask_query_secrets() {
    let url = Url::parse("https://example.org/data?token=abc&download=1").unwrap();
    let stored = Stored {
        digest: crate::digest::sha256(b"data"),
        size: 4,
        md5: Md5::from_hex("8d777f385d3dfec8815d20f7496026dc"),
        new: true,
    };
    for expect in [
        Expect {
            size: Some(5),
            ..Expect::default()
        },
        Expect {
            sha256: Some(crate::digest::sha256(b"other")),
            ..Expect::default()
        },
        Expect {
            md5: Md5::from_hex("00000000000000000000000000000000"),
            ..Expect::default()
        },
    ] {
        let error = verify(&url, &expect, &stored).unwrap_err();
        assert_eq!(error.kind, Kind::IntegrityMismatch);
        assert!(
            error.message.contains("token=***"),
            "integrity error exposed its query: {}",
            error.message
        );
        assert!(!error.message.contains("abc"), "{}", error.message);
        assert!(error.message.contains("download=1"), "{}", error.message);
    }
}

#[test]
fn a_cache_write_the_disk_refuses_says_what_to_do() {
    let full = local(&io::ErrorKind::StorageFull.into());
    assert_eq!(
        full.help.as_deref(),
        Some("free some space on that disk, then run the command again")
    );
    // a lab's shared cache may be read-only for everyone but whoever keeps it
    let shared = "the cache is read-only for you, as a shared cache may be: set FETCHLOOM_CACHE to a folder you may write to, or ask whoever keeps the shared cache to add what you need";
    let mut refusals = vec![io::ErrorKind::ReadOnlyFilesystem];
    if cfg!(unix) {
        refusals.push(io::ErrorKind::PermissionDenied);
    }
    for kind in refusals {
        assert_eq!(
            local(&kind.into()).help.as_deref(),
            Some(shared),
            "{kind:?}"
        );
    }
}

pub(super) fn net(url: &Url) -> Net {
    let options = Options {
        offline: crate::net::Offline::No,
        jobs: 1,
        credentials: Vec::new(),
        split: crate::net::Splitting::WhenSlow,
    };
    let mut net = Net::new(options, Arc::default(), Arc::default(), Arc::new(|_| {}));
    // these tests break answers on purpose, and a wait between their tries only makes them slow
    net.first_wait = std::time::Duration::ZERO;
    net.typed(url);
    net
}

fn download(start: &Url, divert: Divert) -> Result<Fetched, Error> {
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let fetch = Fetch {
        divert: Some(divert),
        ..Fetch::new(start.clone())
    };
    block_on(net(start).download(&fetch, &cache, &|_| Ok(())))
}

/// follows the link a page holds, relative to where the page came from.
fn follow(page: &Url, _status: u16, text: &str) -> Result<Url, Error> {
    page.join(text.trim())
        .map_err(|err| Error::new(Kind::SourceInvalid, err.to_string()))
}

/// says what reached it.
fn refuse(page: &Url, status: u16, text: &str) -> Result<Url, Error> {
    Err(Error::new(
        Kind::NetworkRateLimited,
        format!("{} {status} {}", page.path(), text.trim()),
    ))
}

const HTML: (&str, &str) = ("Content-Type", "text/html; charset=utf-8");

#[test]
fn a_page_is_read_where_it_came_from_after_redirects() {
    let (url, asked) = serve(vec![
        reply("302 Found", &[("Location", "/pages/confirm")], b""),
        reply("200 OK", &[HTML], b"file"),
        reply(
            "200 OK",
            &[("Content-Type", "application/octet-stream")],
            b"bytes",
        ),
    ]);
    let fetched = download(&url.join("start").unwrap(), follow).unwrap();
    assert_eq!(fetched.size, 5);
    assert_eq!(
        lines(&asked),
        [
            "GET /start HTTP/1.1",
            "GET /pages/confirm HTTP/1.1",
            "GET /pages/file HTTP/1.1"
        ]
    );
}

#[test]
fn a_refusal_page_reaches_the_divert_with_its_status() {
    let (url, _) = serve(vec![reply("403 Forbidden", &[HTML], b"over quota")]);
    let err = download(&url.join("file").unwrap(), refuse).unwrap_err();
    assert_eq!(err.kind, Kind::NetworkRateLimited);
    assert_eq!(err.message, "/file 403 over quota");
}

/// a server cannot hand over an endless page instead of the file.
#[test]
fn a_page_of_4_mib_is_read_and_one_byte_more_is_refused() {
    for (size, read) in [(4 << 20, true), ((4 << 20) + 1, false)] {
        // a page whose only word, `file`, links to the file
        let mut page = b"file".to_vec();
        page.resize(size, b' ');
        let (url, asked) = serve(vec![
            reply("200 OK", &[HTML], &page),
            reply(
                "200 OK",
                &[("Content-Type", "application/octet-stream")],
                b"bytes",
            ),
        ]);
        let result = download(&url.join("start").unwrap(), follow);
        if read {
            assert_eq!(result.unwrap().size, 5);
            assert_eq!(lines(&asked), ["GET /start HTTP/1.1", "GET /file HTTP/1.1"]);
            continue;
        }
        let Err(error) = result else {
            panic!("a page of {size} bytes was read");
        };
        assert_eq!(error.kind, Kind::SourceInvalid);
        assert_eq!(
            error.message,
            "127.0.0.1 sent a page where the file was expected"
        );
        assert_eq!(lines(&asked), ["GET /start HTTP/1.1"]);
    }
}

/// a page whose connection breaks before its end says the page broke, on the last of its tries.
#[test]
fn a_page_cut_short_names_the_page() {
    let mut short = reply("200 OK", &[HTML], b"file and more");
    short.truncate(short.len() - 5);
    let (url, _) = serve(vec![short; 8]);
    let error = download(&url.join("start").unwrap(), follow).unwrap_err();
    assert!(
        error
            .message
            .ends_with("the connection to 127.0.0.1 broke partway through the page"),
        "{}",
        error.message
    );
}

/// pages, such as confirmation forms, that point on and on never become a download. both runs ask
/// for the same four links; only what the fourth answers differs.
#[test]
fn a_server_may_send_three_pages_before_the_file_but_not_four() {
    for (pages, followed) in [(3, true), (4, false)] {
        let mut answers: Vec<Vec<u8>> = (1..=pages)
            .map(|next| reply("200 OK", &[HTML], format!("p{next}").as_bytes()))
            .collect();
        answers.push(reply(
            "200 OK",
            &[("Content-Type", "application/octet-stream")],
            b"bytes",
        ));
        let (url, asked) = serve(answers);
        let result = download(&url.join("p0").unwrap(), follow);
        let four = [
            "GET /p0 HTTP/1.1",
            "GET /p1 HTTP/1.1",
            "GET /p2 HTTP/1.1",
            "GET /p3 HTTP/1.1",
        ];
        if followed {
            assert_eq!(result.unwrap().size, 5);
            assert_eq!(lines(&asked), four);
            continue;
        }
        let Err(error) = result else {
            panic!("the page after {pages} pages was followed");
        };
        assert_eq!(error.kind, Kind::SourceInvalid);
        assert_eq!(
            error.message,
            "127.0.0.1 kept sending pages instead of the file"
        );
        assert_eq!(lines(&asked), four);
    }
}

/// a server nobody typed cannot send a download on to a cloud's metadata service, which oracle
/// keeps at 192.0.0.192, or to a private address wrapped in IPv6.
#[test]
fn a_redirect_to_a_metadata_address_is_refused() {
    for target in [
        "http://192.0.0.192/opc/v2/instance/",
        "http://[::169.254.169.254]/latest/",
        "http://[2002:a9fe:a9fe::1]/latest/",
    ] {
        let (url, _) = serve(vec![reply("302 Found", &[("Location", target)], b"")]);
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let net = net(&url);
        let fetch = Fetch::new(url.join("file").unwrap());
        // ends a followed redirect, whose connection may hang, with room for a busy disk that
        // has held the cache's files for 15 s
        let result = block_on(async {
            tokio::time::timeout(
                std::time::Duration::from_secs(120),
                net.download(&fetch, &cache, &|_| Ok(())),
            )
            .await
        });
        let Ok(Err(error)) = result else {
            panic!("the redirect to {target} was followed");
        };
        assert_eq!(
            error.kind,
            Kind::NetworkRefused,
            "{target}: {}",
            error.message
        );
        assert!(
            error.message.contains("private address"),
            "{}",
            error.message
        );
    }
}

#[test]
fn an_html_file_the_server_names_is_the_file() {
    let (url, _) = serve(vec![reply(
        "200 OK",
        &[
            HTML,
            ("Content-Disposition", "attachment; filename=\"index.html\""),
        ],
        b"<html></html>",
    )]);
    let fetched = download(&url.join("file").unwrap(), refuse).unwrap();
    assert_eq!(fetched.name.as_deref(), Some("index.html"));
    assert_eq!(fetched.size, 13);
}

/// a server that ignores `If-Range` answers a resume with the rest of whatever it holds now. a
/// range answer naming another version than the bytes kept must not be appended to them.
#[test]
fn a_resume_answered_from_another_version_starts_over() {
    for (old, new) in [
        (("ETag", "\"v1\""), ("ETag", "\"v2\"")),
        (
            ("Last-Modified", "Tue, 01 Oct 2024 10:00:00 GMT"),
            ("Last-Modified", "Wed, 02 Oct 2024 10:00:00 GMT"),
        ),
    ] {
        // the first answer promises 8 bytes and breaks after 4
        let cut = format!(
            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 8\r\nDate: Thu, 03 Oct 2024 10:00:00 GMT\r\n{}: {}\r\n\r\naaaa",
            old.0, old.1
        );
        let (url, _) = serve(vec![
            cut.into_bytes(),
            reply(
                "206 Partial Content",
                &[("Content-Range", "bytes 4-7/8"), new],
                b"BBBB",
            ),
            reply("200 OK", &[new], b"BBBBBBBB"),
        ]);
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let fetch = Fetch::new(url.clone());
        let fetched = block_on(net(&url).download(&fetch, &cache, &|_| Ok(()))).unwrap();
        let stored = fs::read(cache.object_path(&fetched.digest)).unwrap();
        assert_eq!(String::from_utf8(stored).unwrap(), "BBBBBBBB", "{}", old.0);
    }
}

/// a server that ignores `If-Range` and names no version on its part answers a resume with the
/// rest of whatever it holds now. a part of a file of another length than the one kept came from
/// another version, so it is never appended to them.
#[test]
fn a_part_of_a_file_of_another_length_never_joins_the_bytes_kept() {
    // the first answer promises 8 bytes and breaks after 4
    let cut =
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 8\r\nETag: \"v1\"\r\n\r\naaaa";
    let (url, asked) = serve(vec![
        cut.as_bytes().to_vec(),
        reply(
            "206 Partial Content",
            &[("Content-Range", "bytes 4-9/10")],
            b"BBBBBB",
        ),
        reply("200 OK", &[("ETag", "\"v2\"")], b"BBBBBBBBBB"),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let fetch = Fetch::new(url.clone());
    let fetched = block_on(net(&url).download(&fetch, &cache, &|_| Ok(()))).unwrap();
    let stored = fs::read(cache.object_path(&fetched.digest)).unwrap();
    assert_eq!(String::from_utf8(stored).unwrap(), "BBBBBBBBBB");
    assert_eq!(lines(&asked).len(), 3);
}

/// a server that stated a length its body never reached, then answers the request for the rest
/// with a 416 saying the bytes kept are all of the file, contradicts itself. no answer it gives
/// can tell which length is the file's. so the download fails at once, saying so, and drops the
/// bytes no later run could finish, instead of fetching them again try after try.
#[test]
fn a_server_that_states_two_lengths_fails_the_download_at_once() {
    let lie = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 12\r\nETag: \"v1\"\r\n\r\naaaabbbb";
    let all = reply(
        "416 Range Not Satisfiable",
        &[("Content-Range", "bytes */8"), ("ETag", "\"v1\"")],
        b"",
    );
    let (url, asked) = serve(
        std::iter::repeat_n([lie.as_bytes().to_vec(), all], 5)
            .flatten()
            .collect(),
    );
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let fetch = Fetch::new(url.clone());
    let error = block_on(net(&url).download(&fetch, &cache, &|_| Ok(()))).unwrap_err();
    assert_eq!(
        (error.kind, lines(&asked).len()),
        (Kind::IntegrityMismatch, 2),
        "{error:?}"
    );
    assert!(
        error.message.contains("said the file is 12 B"),
        "{}",
        error.message
    );
    let Claim::Owned(partial) = cache.claim(url.as_str()).unwrap() else {
        panic!("nothing else holds the download");
    };
    assert_eq!(partial.resumable(), None);
}

/// a resume the server cannot serve from the kept bytes, answered 416, starts the file over from
/// its first byte rather than failing.
#[test]
fn a_resume_answered_416_starts_over() {
    // the first answer promises 8 bytes and breaks after 4
    let cut =
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 8\r\nETag: \"v1\"\r\n\r\naaaa";
    let (url, asked) = serve(vec![
        cut.as_bytes().to_vec(),
        reply(
            "416 Range Not Satisfiable",
            &[("Content-Range", "bytes */8")],
            b"",
        ),
        reply("200 OK", &[("ETag", "\"v1\"")], b"aaaabbbb"),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let fetch = Fetch::new(url.clone());
    let fetched = block_on(net(&url).download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(
        fs::read(cache.object_path(&fetched.digest)).unwrap(),
        b"aaaabbbb"
    );
    let asked: Vec<String> = asked
        .lock()
        .unwrap()
        .iter()
        .map(|head| head.to_ascii_lowercase())
        .collect();
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert!(asked[1].contains("range: bytes=4-"), "{}", asked[1]);
    assert!(!asked[2].contains("range:"), "{}", asked[2]);
}

/// a 416 to a request that asked for no range is the server's fault, so the download is refused
/// rather than asked for again from the start.
#[test]
fn a_fresh_request_answered_416_is_refused() {
    let (url, asked) = serve(vec![
        reply("416 Range Not Satisfiable", &[], b""),
        reply("200 OK", &[], b"abcd"),
    ]);
    let error = download(&url.join("file").unwrap(), refuse).unwrap_err();
    assert_eq!(error.kind, Kind::NetworkStatus, "{}", error.message);
    assert!(error.message.contains("416"), "{}", error.message);
    assert_eq!(asked.lock().unwrap().len(), 1);
}

/// leaves in the cache what a run killed after every byte of `body` from `url` arrived, and before
/// the file took its name, would leave. that is the bytes and a record naming them all, of a file
/// `length` long, sealed for publication when `sealed`.
pub(super) fn kept_whole(
    cache: &Cache,
    url: &Url,
    pinned: Option<&Sha256>,
    body: &[u8],
    length: Option<u64>,
    sealed: bool,
) {
    let Claim::Owned(partial) = cache.claim_pinned(url.as_str(), pinned).unwrap() else {
        panic!("nothing else holds the download");
    };
    let validators = Validators {
        etag: Some("\"v1\"".to_owned()),
        ..Validators::default()
    };
    let mut writer = partial.writer(0, length, validators, false, false).unwrap();
    writer.write_all(body).unwrap();
    writer.save().unwrap();
    drop(writer);
    if sealed {
        let key = crate::cache::partial_key(url.as_str(), pinned);
        let part = cache.root().join("partial").join(&key[..1]);
        crate::test_support::seal(&part.join(format!("{key}.part")));
    }
}

/// when a part is kept whole and the server ignores the range and sends the whole file, a whole
/// file of the same version and the same length proves the part is all of it. a pin that checks
/// the file once it is in proves it with no request at all when it states the size. either way
/// the part is put in place with no byte fetched again. a whole file of another version is the
/// file now.
#[test]
fn a_whole_answer_as_long_as_a_part_kept_whole_finishes_it() {
    let body = pattern(0, (1 << 20) + 7);
    let other = pattern(1, (1 << 20) + 7);
    let total = body.len() as u64;
    let digest = crate::digest::sha256(&body);
    let sized = Expect {
        sha256: Some(digest),
        size: Some(total),
        ..Expect::default()
    };
    let hashed = Expect {
        sha256: Some(digest),
        ..Expect::default()
    };
    let tagged = [("ETag", "\"v1\"")];
    for (expect, length, answer, stored, requests) in [
        (Expect::default(), Some(total), &tagged[..], &body, 1),
        (Expect::default(), None, &tagged[..], &body, 1),
        (hashed, None, &[][..], &body, 1),
        (sized, None, &[][..], &body, 0),
        (
            Expect::default(),
            Some(total),
            &[("ETag", "\"v2\"")][..],
            &other,
            1,
        ),
    ] {
        for sealed in [false, true] {
            let sent = if *stored == body { &body } else { &other };
            let (url, asked) = serve(vec![reply("200 OK", answer, sent)]);
            let folder = tempfile::tempdir().unwrap();
            let cache = Cache::open(folder.path().join("cache")).unwrap();
            kept_whole(&cache, &url, expect.sha256.as_ref(), &body, length, sealed);
            let mut fetch = Fetch::new(url.clone());
            fetch.expect = expect;
            let fetched = block_on(net(&url).download(&fetch, &cache, &|_| Ok(()))).unwrap();
            let case = format!("{expect:?}, length {length:?}, {answer:?}, sealed: {sealed}");
            assert_eq!(fetched.digest, crate::digest::sha256(stored), "{case}");
            let moved = if *stored == body { 0 } else { total };
            assert_eq!(
                (fetched.moved, lines(&asked).len()),
                (moved, requests),
                "{case}"
            );
        }
    }
}

/// leaves in the cache what a run killed before it recorded any of `bytes` from `url` would
/// leave. a run does this for a small file whose bytes all came, or for any file in its first
/// second. that is the bytes and no record of them, sealed for publication when `sealed`.
pub(super) fn unrecorded_part(
    cache: &Cache,
    url: &Url,
    pinned: Option<&Sha256>,
    bytes: &[u8],
    sealed: bool,
) {
    let Claim::Owned(partial) = cache.claim_pinned(url.as_str(), pinned).unwrap() else {
        panic!("nothing else holds the download");
    };
    drop(partial);
    let key = crate::cache::partial_key(url.as_str(), pinned);
    let part = cache
        .root()
        .join("partial")
        .join(&key[..1])
        .join(format!("{key}.part"));
    fs::write(&part, bytes).unwrap();
    if sealed {
        crate::test_support::seal(&part);
    }
}

/// what a download of `bytes` pinned by its SHA-256 and size expects.
pub(super) fn pin(bytes: &[u8]) -> Expect {
    Expect {
        sha256: Some(crate::digest::sha256(bytes)),
        size: Some(bytes.len() as u64),
        ..Expect::default()
    }
}

/// what a download of `bytes` whose source states its MD5 and size expects.
fn stated(bytes: &[u8]) -> Expect {
    let mut hasher = crate::digest::Hasher::with_md5();
    hasher.update(bytes);
    Expect {
        md5: hasher.finish().1,
        size: Some(bytes.len() as u64),
        ..Expect::default()
    }
}

/// bytes a killed run never recorded are kept when the file's pin, or the MD5 its source states,
/// can check them: all of such a file, whatever its size and sealed or not, are put in place with
/// no request; part of it goes on from where it ends, and the hash checks the joined bytes. bytes
/// that are not the file, or no hash to check them, start the file over.
#[test]
fn bytes_no_record_names_are_kept_when_a_pin_checks_them() {
    let body = pattern(0, (3 << 20) + 5);
    let small = pattern(7, 300_000);
    let half = body.len() / 2;
    let rest = format!("bytes {half}-{}/{}", body.len() - 1, body.len());
    let whole = |bytes: &[u8]| reply("200 OK", &[("ETag", "\"v1\"")], bytes);
    let mut damaged = body.clone();
    damaged[10] ^= 1;
    for (expect, kept, file, answer, asked, moved) in [
        (pin(&body), &body[..], &body, whole(&body), None, 0),
        (pin(&small), &small[..], &small, whole(&small), None, 0),
        (
            pin(&body),
            &body[..half],
            &body,
            reply(
                "206 Partial Content",
                &[("Content-Range", &rest), ("ETag", "\"v1\"")],
                &body[half..],
            ),
            Some(format!("range: bytes={half}-")),
            body.len() - half,
        ),
        (stated(&body), &body[..], &body, whole(&body), None, 0),
        (
            stated(&body),
            &body[..half],
            &body,
            reply(
                "206 Partial Content",
                &[("Content-Range", &rest), ("ETag", "\"v1\"")],
                &body[half..],
            ),
            Some(format!("range: bytes={half}-")),
            body.len() - half,
        ),
        (
            pin(&body),
            &damaged[..],
            &body,
            whole(&body),
            Some("accept:".to_owned()),
            body.len(),
        ),
        (
            Expect::default(),
            &body[..half],
            &body,
            whole(&body),
            Some("accept:".to_owned()),
            body.len(),
        ),
    ] {
        for sealed in [false, true] {
            let whole_part = kept.len() == file.len();
            if sealed && !whole_part {
                continue;
            }
            let (url, heads) = serve(vec![answer.clone()]);
            let folder = tempfile::tempdir().unwrap();
            let cache = Cache::open(folder.path().join("cache")).unwrap();
            unrecorded_part(&cache, &url, expect.sha256.as_ref(), kept, sealed);
            let mut fetch = Fetch::new(url.clone());
            fetch.expect = expect;
            let case = format!(
                "{} of {} kept, {expect:?}, sealed: {sealed}",
                kept.len(),
                file.len()
            );
            let fetched = block_on(net(&url).download(&fetch, &cache, &|_| Ok(())))
                .unwrap_or_else(|err| panic!("{case}: {err:?}"));
            assert_eq!(fetched.digest, crate::digest::sha256(file), "{case}");
            assert_eq!(fetched.moved, moved as u64, "{case}");
            let heads: Vec<String> = heads
                .lock()
                .unwrap()
                .iter()
                .map(|head| head.to_ascii_lowercase())
                .collect();
            match &asked {
                None => assert!(heads.is_empty(), "{case}: {heads:?}"),
                Some(asked) => {
                    assert_eq!(heads.len(), 1, "{case}: {heads:?}");
                    let ranged = heads[0].contains("range:");
                    assert!(
                        heads[0].contains(asked.as_str()) && ranged == asked.starts_with("range"),
                        "{case}: {heads:?}"
                    );
                }
            }
        }
    }
}

/// a pinned file whose every byte an earlier run kept is checked and put in place with no
/// request, whether that run was killed before or after it sealed the file to publish it.
#[test]
fn a_pinned_file_kept_whole_needs_no_request() {
    // past the size whose closing checkpoint is skipped, so the record names every byte
    let body = pattern(0, (1 << 20) + 7);
    for sealed in [false, true] {
        let (url, asked) = serve(vec![reply("200 OK", &[("ETag", "\"v1\"")], &body)]);
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let pinned = crate::digest::sha256(&body);
        kept_whole(
            &cache,
            &url,
            Some(&pinned),
            &body,
            Some(body.len() as u64),
            sealed,
        );
        let mut fetch = Fetch::new(url.clone());
        fetch.expect.sha256 = Some(crate::digest::sha256(&body));
        fetch.expect.size = Some(body.len() as u64);
        let fetched = block_on(net(&url).download(&fetch, &cache, &|_| Ok(()))).unwrap();
        assert_eq!(
            fetched.digest,
            crate::digest::sha256(&body),
            "sealed: {sealed}"
        );
        assert!(cache.object_path(&fetched.digest).exists());
        assert_eq!(
            (fetched.moved, lines(&asked).len()),
            (0, 0),
            "sealed: {sealed}"
        );
    }
}

/// a small body is read whole before it touches the disk, so its download opens the partial file
/// once all of it came, on the one blocking thread that writes and publishes it. the server holds
/// back the second half until the test has looked for a partial file.
#[test]
fn a_small_body_opens_no_partial_file_until_it_has_all_arrived() {
    let body = pattern(0, 4096);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/f", listener.local_addr().unwrap())).unwrap();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let answer = reply("200 OK", &[], &body);
    let (first, rest) = answer.split_at(answer.len() - body.len() / 2);
    let (first, rest) = (first.to_vec(), rest.to_vec());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        head(&mut stream);
        stream.write_all(&first).unwrap();
        stream.flush().unwrap();
        released.recv().unwrap();
        stream.write_all(&rest).unwrap();
    });
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let fetch = Fetch {
        expect: pin(&body),
        ..Fetch::new(url.clone())
    };
    let parts_while_reading = Mutex::new(None);
    let release = Mutex::new(Some(release));
    let on = |event: Event| {
        if let Event::Bytes(_) = event
            && let Some(release) = release.lock().unwrap().take()
        {
            *parts_while_reading.lock().unwrap() = Some(parts(folder.path()));
            release.send(()).unwrap();
        }
        Ok(())
    };
    let fetched = block_on(net(&url).download(&fetch, &cache, &on)).unwrap();
    server.join().unwrap();
    assert_eq!(fetched.digest, crate::digest::sha256(&body));
    assert!(cache.object_path(&fetched.digest).exists());
    assert_eq!(
        parts_while_reading.into_inner().unwrap(),
        Some(0),
        "no partial file while half the body is on its way"
    );
    assert_eq!(
        parts(folder.path()),
        0,
        "the published download leaves none"
    );
}

/// the partial files under `root`, at any depth.
pub(super) fn parts(root: &std::path::Path) -> usize {
    let mut count = 0;
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if path
                .extension()
                .is_some_and(|extension| extension == "part")
            {
                count += 1;
            }
        }
    }
    count
}

/// a small body is held in memory until it ends, unless its server goes quiet. once the quiet
/// lasts as long as saves are apart, what came is written and recorded, its writer set up as any
/// other, so a run killed while it waits keeps those bytes.
#[tokio::test(start_paused = true)]
async fn a_quiet_small_body_is_recorded_before_it_ends() {
    let body = pattern(0, 4096);
    let url = Url::parse("https://example.org/quiet.bin").unwrap();
    let mut net = net(&url);
    net.idle = std::time::Duration::from_secs(30);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let Claim::Owned(partial) = cache.claim(url.as_str()).unwrap() else {
        panic!("nothing else holds the download");
    };
    let opening = Opening {
        partial: partial.clone(),
        body: Body {
            offset: 0,
            total: Some(4096),
            validators: Validators::default(),
            md5: false,
            keep: false,
            unrecorded: false,
            hashing: crate::cache::Hashing::default(),
        },
        setup: Setup {
            name: Some("quiet.bin".to_owned()),
            keyed: true,
            unzip: None,
        },
    };
    let said = Said {
        total: 4096,
        told: Told::default(),
        validators: Validators::default(),
        answer_at: Instant::now(),
    };
    let (source, chunks) = tokio::sync::mpsc::channel(16);
    source
        .send(Bytes::from(body[..2048].to_vec()))
        .await
        .unwrap();
    let fetch = Fetch::new(url.clone());
    let (listener, mut permits) = (|_| Ok(()), None);
    let mut downloading = std::pin::pin!(net.whole_small(
        &url,
        &fetch,
        opening,
        chunks,
        said,
        &listener,
        &mut permits
    ));
    assert!(poll(downloading.as_mut()).is_pending());
    let moment = std::time::Duration::from_millis(1);
    tokio::time::advance(SAVE_EVERY.saturating_sub(moment)).await;
    assert!(poll(downloading.as_mut()).is_pending());
    assert_eq!(parts(folder.path()), 0, "a moment's quiet writes nothing");
    assert_eq!(net.small_bodies.now(), 2048);
    tokio::time::advance(moment).await;
    let recorded = settled("the quiet body's record", || {
        assert!(poll(downloading.as_mut()).is_pending());
        partial.resumable().map(|(received, _)| received)
    });
    assert_eq!(recorded, 2048);
    assert_eq!(partial.named().as_deref(), Some("quiet.bin"));
    settled("the written bytes given back", || {
        assert!(poll(downloading.as_mut()).is_pending());
        (net.small_bodies.now() == 0).then_some(())
    });
    source
        .send(Bytes::from(body[2048..].to_vec()))
        .await
        .unwrap();
    drop(source);
    let answer = settled("the end of the download", || {
        match poll(downloading.as_mut()) {
            std::task::Poll::Ready(answer) => Some(answer),
            std::task::Poll::Pending => None,
        }
    });
    let Ok(Answer::Stored {
        received: Received {
            stored: Ok(stored), ..
        },
        ..
    }) = answer
    else {
        panic!("the body that came back is stored");
    };
    assert_eq!(stored.digest, crate::digest::sha256(&body));
    assert!(cache.is_keyed(&stored.digest));
    assert_eq!(net.small_bodies.now(), 0);
}

/// what `ready` gives once it gives something, asked again while a blocking thread works, which a
/// paused clock does not hold. panics naming `what` if it never comes.
fn settled<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    for _ in 0..10_000 {
        if let Some(value) = ready() {
            return value;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("{what} never came");
}

/// small bodies wait in memory only until one blocking hop writes them, so they hold at most one
/// small body for each download running at once. four downloads of the largest small body each
/// hold half of it at the same time, and nothing once they are in.
#[test]
fn small_bodies_hold_at_most_one_small_body_per_download() {
    const RUNNING: u64 = 4;
    let half = SMALL_BODY / 2;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let released = Arc::new(AtomicBool::new(false));
    let releasing = released.clone();
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let released = releasing.clone();
            std::thread::spawn(move || {
                let asked = head(&mut stream);
                let at: u64 = asked.split(['/', ' ']).nth(2).unwrap().parse().unwrap();
                let answer = reply("200 OK", &[], &pattern(at, SMALL_BODY));
                let (first, rest) = answer.split_at(answer.len() - usize::try_from(half).unwrap());
                stream.write_all(first).unwrap();
                stream.flush().unwrap();
                while !released.load(Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                let _ = stream.write_all(rest);
            });
        }
    });
    let options = Options {
        offline: crate::net::Offline::No,
        jobs: usize::try_from(RUNNING).unwrap(),
        credentials: Vec::new(),
        split: crate::net::Splitting::WhenSlow,
    };
    let net = Net::new(options, Arc::default(), Arc::default(), Arc::new(|_| {}));
    net.typed(&url);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let asked: Vec<Fetch> = (0..RUNNING)
        .map(|at| Fetch {
            expect: pin(&pattern(at, SMALL_BODY)),
            ..Fetch::new(url.join(&format!("/{at}")).unwrap())
        })
        .collect();
    let seen = AtomicU64::new(0);
    let on = |event: Event| {
        if let Event::Bytes(bytes) = event
            && seen.fetch_add(bytes, Ordering::SeqCst) + bytes >= RUNNING * half
        {
            released.store(true, Ordering::SeqCst);
        }
        Ok(())
    };
    let [first, second, third, fourth] = &asked[..] else {
        unreachable!();
    };
    let came = block_on(async {
        tokio::join!(
            net.download(first, &cache, &on),
            net.download(second, &cache, &on),
            net.download(third, &cache, &on),
            net.download(fourth, &cache, &on),
        )
    });
    for (at, fetched) in [came.0, came.1, came.2, came.3].into_iter().enumerate() {
        let digest = crate::digest::sha256(&pattern(at as u64, SMALL_BODY));
        assert_eq!(fetched.unwrap().digest, digest);
    }
    let most = net.small_bodies.most();
    assert!(most >= RUNNING * half, "they were held at once: {most}");
    assert!(most <= RUNNING * SMALL_BODY, "{most}");
    assert_eq!(net.small_bodies.now(), 0, "all given back");
}

/// every path that writes an answer's bytes sets its writer up the same way, so a step added to
/// the setup reaches them all. a key that went with the request marks the object, and a file its
/// server may send zipped is taken out of the zip, whichever way the bytes came: a small body, a
/// larger one, bytes an earlier run kept whole, and pieces.
#[test]
fn every_writer_path_gets_the_same_setup() {
    let login = |url: &Url| crate::auth::Credential {
        host: format!("127.0.0.1:{}", url.port().unwrap()),
        header: "authorization",
        value: "Basic bGFiOnB3".to_owned(),
        every_hop: false,
        every_port: false,
    };
    let paths = ["small", "whole", "kept whole", "pieces"];
    for (path, zipped) in paths
        .into_iter()
        .flat_map(|path| [(path, false), (path, true)])
    {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let length = match path {
            "small" => 4096,
            "whole" => SMALL_BODY + 1,
            "kept whole" => (1 << 20) + 7,
            _ => 1 << 20,
        };
        let file = pattern(0, length);
        // stored, so the zip is as long as the file and takes the same path
        let body = if zipped {
            super::zipped_tests::stored_zip("f.bin", &file)
        } else {
            file.clone()
        };
        let (url, ranges) = match path {
            "small" | "whole" => (serve(vec![reply("200 OK", &[], &body)]).0, None),
            "kept whole" => {
                // a part as small as a small body keeps no record once it holds all of it
                let total = body.len();
                let last = format!("bytes {}-{}/{total}", total - 1, total - 1);
                let (url, _) = serve(vec![reply(
                    "206 Partial Content",
                    &[("Content-Range", &last), ("ETag", "\"v1\"")],
                    &body[total - 1..],
                )]);
                kept_whole(&cache, &url, None, &body, Some(total as u64), false);
                (url, None)
            }
            _ => {
                let (url, ranges) = held_for_pieces(body.clone());
                (url, Some(ranges))
            }
        };
        let logins = vec![login(&url)];
        let mut net = if path == "pieces" {
            let options = Options {
                offline: crate::net::Offline::No,
                jobs: 2,
                credentials: Vec::new(),
                split: crate::net::Splitting::Always,
            };
            let mut net = Net::new(options, Arc::default(), Arc::default(), Arc::new(|_| {}));
            net.typed(&url);
            net.split.above = SMALL_BODY;
            net.split.piece = 64 * 1024;
            net.split.window = std::time::Duration::from_millis(20);
            net
        } else {
            net(&url)
        }
        .finding_credentials(move || logins);
        net.idle = std::time::Duration::from_secs(10);
        let fetch = Fetch {
            member: zipped.then(|| "f.bin".to_owned()),
            ..Fetch::new(url.clone())
        };
        let fetched = block_on(net.download(&fetch, &cache, &|_| Ok(()))).unwrap();
        assert_eq!(
            fetched.digest,
            crate::digest::sha256(&file),
            "{path} {zipped}"
        );
        assert!(cache.is_keyed(&fetched.digest), "{path} {zipped}");
        let moved = if path == "kept whole" {
            0
        } else {
            body.len() as u64
        };
        assert_eq!(fetched.moved, moved, "{path}");
        if let Some(ranges) = ranges {
            assert!(ranges.load(Ordering::SeqCst) > 0, "{path}");
        }
    }
}

/// a download whose request carried a key of this machine marks its object in the cache before
/// the object takes its name, and one that carried none marks nothing. bytes a run kept after such
/// an answer carry the mark in their record to whichever link finishes them, with no request.
#[test]
fn a_download_a_key_went_with_marks_its_object() {
    let body = pattern(0, 4096);
    for keyed in [false, true] {
        let (url, asked) = serve(vec![reply("200 OK", &[], &body)]);
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let login = crate::auth::Credential {
            host: format!("127.0.0.1:{}", url.port().unwrap()),
            header: "authorization",
            value: "Basic bGFiOnB3".to_owned(),
            every_hop: false,
            every_port: false,
        };
        let logins = if keyed { vec![login] } else { Vec::new() };
        let net = net(&url).finding_credentials(move || logins);
        let fetched =
            block_on(net.download(&Fetch::new(url.clone()), &cache, &|_| Ok(()))).unwrap();
        let heads = asked.lock().unwrap().join("\n").to_ascii_lowercase();
        assert_eq!(heads.contains("authorization: basic"), keyed, "{heads}");
        assert_eq!(cache.is_keyed(&fetched.digest), keyed);
    }
    let body = pattern(1, (1 << 20) + 7);
    let digest = crate::digest::sha256(&body);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let (gone, asked) = serve(Vec::new());
    let Claim::Owned(partial) = cache
        .claim_pinned("https://keyed.example/file", Some(&digest))
        .unwrap()
    else {
        panic!("nothing else holds the download");
    };
    let mut writer = partial
        .writer(
            0,
            Some(body.len() as u64),
            Validators::default(),
            false,
            false,
        )
        .unwrap();
    writer.keyed();
    writer.write_all(&body).unwrap();
    writer.save().unwrap();
    drop((writer, partial));
    let mut fetch = Fetch::new(gone.join("elsewhere").unwrap());
    fetch.expect.sha256 = Some(digest);
    fetch.expect.size = Some(body.len() as u64);
    let fetched = block_on(net(&gone).download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!((fetched.digest, lines(&asked).len()), (digest, 0));
    assert!(cache.is_keyed(&digest));
}

/// a file no pin checks, kept whole, asks for its last byte alone: an answer of the same version
/// says the bytes are still the file and names it as the whole answer did, so none comes again.
#[test]
fn a_file_kept_whole_asks_only_for_its_last_byte() {
    let body = pattern(0, (1 << 20) + 7);
    let total = body.len();
    let last = format!("bytes {}-{}/{total}", total - 1, total - 1);
    for sealed in [false, true] {
        let (url, asked) = serve(vec![
            reply(
                "206 Partial Content",
                &[
                    ("Content-Range", &last),
                    ("ETag", "\"v1\""),
                    ("Content-Disposition", "attachment; filename=\"named.bin\""),
                ],
                &body[total - 1..],
            ),
            reply("200 OK", &[("ETag", "\"v2\"")], b"another file"),
        ]);
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        kept_whole(&cache, &url, None, &body, Some(total as u64), sealed);
        let fetch = Fetch::new(url.clone());
        let fetched = block_on(net(&url).download(&fetch, &cache, &|_| Ok(()))).unwrap();
        assert_eq!(
            fetched.digest,
            crate::digest::sha256(&body),
            "sealed: {sealed}"
        );
        assert!(cache.object_path(&fetched.digest).exists());
        assert_eq!(
            fetched.name.as_deref(),
            Some("named.bin"),
            "sealed: {sealed}"
        );
        let asked = asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 1, "sealed: {sealed}: {asked:?}");
        let head = asked[0].to_ascii_lowercase();
        assert!(
            head.contains(&format!("range: bytes={}-\r\n", total - 1)),
            "{head}"
        );
        assert!(head.contains("if-range: \"v1\""), "{head}");
    }
}

/// a server may answer the request for the last byte of a part kept whole with `Content-Range:
/// bytes N-N/*`, a length it does not know: a part that names the kept version itself still says
/// the bytes kept are the file, since one version has one length. one that names none proves
/// nothing, so the file starts over.
#[test]
fn a_last_byte_of_no_stated_length_finishes_a_part_of_the_same_version() {
    let body = pattern(0, (1 << 20) + 7);
    let total = body.len();
    let last = format!("bytes {}-{}/*", total - 1, total - 1);
    for (tag, moved) in [(Some("\"v1\""), 0), (None, total)] {
        let mut head = vec![("Content-Range", last.as_str())];
        head.extend(tag.map(|tag| ("ETag", tag)));
        let (url, asked) = serve(vec![
            reply("206 Partial Content", &head, &body[total - 1..]),
            reply("200 OK", &[("ETag", "\"v1\"")], &body),
        ]);
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        kept_whole(&cache, &url, None, &body, Some(total as u64), false);
        let fetch = Fetch::new(url.clone());
        let fetched = block_on(net(&url).download(&fetch, &cache, &|_| Ok(()))).unwrap();
        assert_eq!(fetched.digest, crate::digest::sha256(&body), "{tag:?}");
        assert_eq!(
            (fetched.moved, lines(&asked).len()),
            (moved as u64, if moved == 0 { 1 } else { 2 }),
            "{tag:?}"
        );
    }
}

/// a file its server named, whose every byte came before the run died, keeps that name when a
/// later run finishes it with no byte more: the bytes' record keeps it, as no answer to a request
/// past them, a 416, names the file.
#[test]
fn a_file_finished_from_bytes_kept_keeps_the_name_its_server_gave() {
    let body = b"every byte of a file sent without a length".to_vec();
    let mut first = b"HTTP/1.1 200 OK\r\nConnection: close\r\nETag: \"v1\"\r\nContent-Disposition: attachment; filename=\"named.bin\"\r\n\r\n".to_vec();
    first.extend_from_slice(&body);
    let refused = format!("bytes */{}", body.len());
    let (url, asked) = serve(vec![
        first,
        reply(
            "416 Range Not Satisfiable",
            &[("Content-Range", &refused), ("ETag", "\"v1\"")],
            b"",
        ),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let fetch = Fetch {
        named: true,
        ..Fetch::new(url.clone())
    };
    // the run dies once every byte is in, before the file takes its name
    let dies = |event: Event| match event {
        Event::Arrived => Err(Error::new(Kind::Interrupted, "killed")),
        _ => Ok(()),
    };
    let killed = block_on(net(&url).download(&fetch, &cache, &dies)).unwrap_err();
    assert_eq!(killed.kind, Kind::Interrupted);
    let fetched = block_on(net(&url).download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(fetched.digest, crate::digest::sha256(&body));
    assert_eq!(
        (fetched.name.as_deref(), fetched.moved, lines(&asked).len()),
        (Some("named.bin"), 0, 2)
    );
}

/// a server that says nothing lies past the bytes kept, and that the file is that long, says
/// they are all of it, even where no earlier answer stated the length.
#[test]
fn a_416_at_the_end_of_the_bytes_kept_finishes_them() {
    let body = b"every byte of a file sent without a length".to_vec();
    let refused = format!("bytes */{}", body.len());
    for sealed in [false, true] {
        let (url, asked) = serve(vec![
            reply(
                "416 Range Not Satisfiable",
                &[("Content-Range", &refused), ("Content-Type", "text/html")],
                b"<html>416</html>",
            ),
            reply("200 OK", &[("ETag", "\"v2\"")], b"another file"),
        ]);
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        kept_whole(&cache, &url, None, &body, None, sealed);
        let fetch = Fetch::new(url.clone());
        let fetched = block_on(net(&url).download(&fetch, &cache, &|_| Ok(()))).unwrap();
        assert_eq!(
            fetched.digest,
            crate::digest::sha256(&body),
            "sealed: {sealed}"
        );
        assert!(cache.object_path(&fetched.digest).exists());
        let asked = lines(&asked);
        assert_eq!(asked.len(), 1, "sealed: {sealed}: {asked:?}");
    }
}

/// a long download over a connection that drops every few minutes still finishes.
#[test]
fn tries_that_move_the_file_on_earn_the_tries_back() {
    let body = "abcdefg";
    let total = body.len();
    // every answer brings one byte and breaks, more times than a request has tries
    let mut responses = vec![
        format!(
            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {total}\r\nETag: \"v1\"\r\n\r\na"
        )
        .into_bytes(),
    ];
    for at in 1..total {
        responses.push(
            format!(
                "HTTP/1.1 206 Partial Content\r\nConnection: close\r\nContent-Length: {}\r\n\
                 Content-Range: bytes {at}-{}/{total}\r\nETag: \"v1\"\r\n\r\n{}",
                total - at,
                total - 1,
                &body[at..=at]
            )
            .into_bytes(),
        );
    }
    assert!(responses.len() > crate::net::RETRIES as usize + 1);
    let (url, asked) = serve(responses);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let net = net(&url);
    let fetched = block_on(net.download(&Fetch::new(url), &cache, &|_| Ok(()))).unwrap();
    let stored = fs::read(cache.object_path(&fetched.digest)).unwrap();
    assert_eq!(stored, body.as_bytes());
    assert_eq!(asked.lock().unwrap().len(), total);
    assert_eq!(net.work.counts().retries, total as u64 - 1);
}

/// the bytes at `at` of the file [`breaking`] serves.
fn pattern(at: u64, length: u64) -> Vec<u8> {
    (at..at + length)
        .map(|index| u8::try_from(index % 251).unwrap())
        .collect()
}

/// serves a file of `total` bytes with ranges, each answer breaking after `step` bytes of it,
/// and counts the requests.
fn breaking(total: u64, step: u64) -> (Url, Arc<std::sync::atomic::AtomicU32>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!(
        "http://{}/big.bin",
        listener.local_addr().unwrap()
    ))
    .unwrap();
    let asked = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let counted = asked.clone();
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            counted.fetch_add(1, Ordering::SeqCst);
            let head = head(&mut stream).to_ascii_lowercase();
            let start: u64 = head
                .lines()
                .find_map(|line| line.strip_prefix("range: bytes="))
                .and_then(|range| range.trim_end_matches('-').parse().ok())
                .unwrap_or(0);
            let answer = if start == 0 {
                format!("HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nAccept-Ranges: bytes\r\n")
            } else {
                format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{}/{total}\r\n",
                    total - start,
                    total - 1
                )
            };
            let sent = format!("{answer}ETag: \"v1\"\r\nConnection: close\r\n\r\n");
            let _ = stream.write_all(sent.as_bytes());
            let _ = stream.write_all(&pattern(start, step.min(total - start)));
        }
    });
    (url, asked)
}

/// a big file over a link that breaks every few minutes moves a lot each time, more times than
/// a request has tries in all, and still finishes in one run.
#[test]
fn a_download_that_keeps_moving_keeps_going() {
    let step = 4096;
    let total = 51 * step + 1000;
    let (url, asked) = breaking(total, step);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let mut net = net(&url);
    net.moving = step;
    let fetched = block_on(net.download(&Fetch::new(url), &cache, &|_| Ok(()))).unwrap();
    assert_eq!(fetched.size, total);
    assert_eq!(fetched.digest, crate::digest::sha256(&pattern(0, total)));
    assert_eq!(asked.load(Ordering::SeqCst), 52);
}

/// serves the file of `total` bytes [`pattern`] makes, and any range of it, as [`ranged`] does,
/// but holds its whole answer after the first 64 KiB until a range was asked for, so a download
/// ends only once it came in pieces. counts the ranges asked for.
fn held_for_pieces(body: Vec<u8>) -> (Url, Arc<AtomicU64>) {
    let total = body.len() as u64;
    let body = Arc::new(body);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!(
        "http://{}/big.bin",
        listener.local_addr().unwrap()
    ))
    .unwrap();
    let ranges = Arc::new(AtomicU64::new(0));
    let counted = ranges.clone();
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let (ranges, body) = (counted.clone(), Arc::clone(&body));
            std::thread::spawn(move || {
                let head = head(&mut stream).to_ascii_lowercase();
                let range = head
                    .lines()
                    .find_map(|line| line.strip_prefix("range: bytes="))
                    .and_then(|range| range.trim().split_once('-'))
                    .map(|(start, end)| (start.parse::<u64>().unwrap(), end.parse::<u64>().ok()));
                let Some((start, end)) = range else {
                    let sent = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nAccept-Ranges: bytes\r\nETag: \"v1\"\r\n\r\n"
                    );
                    let _ = stream.write_all(sent.as_bytes());
                    let _ = stream.write_all(&body[..64 * 1024]);
                    while ranges.load(Ordering::SeqCst) == 0 {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    let _ = stream.write_all(&body[64 * 1024..]);
                    return;
                };
                let last = end.unwrap_or(total - 1);
                let sent = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{last}/{total}\r\nContent-Length: {}\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n",
                    last + 1 - start
                );
                let _ = stream.write_all(sent.as_bytes());
                let range = usize::try_from(start).unwrap()..=usize::try_from(last).unwrap();
                let _ = stream.write_all(&body[range]);
                ranges.fetch_add(1, Ordering::SeqCst);
            });
        }
    });
    (url, ranges)
}

/// the `Range` of every request [`ranged`] took: `bytes=500-` as `(500, None)`, `bytes=500-999`
/// as `(500, Some(999))`.
type Ranges = Arc<Mutex<Vec<(u64, Option<u64>)>>>;

/// serves the file of `total` bytes [`pattern`] makes, any range of it as asked, and keeps the
/// `Range` of every request. its parts name the version as its whole answer does when `tagged`.
fn ranged(total: u64, tagged: bool) -> (Url, Ranges) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!(
        "http://{}/big.bin",
        listener.local_addr().unwrap()
    ))
    .unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let head = head(&mut stream).to_ascii_lowercase();
            let range = head
                .lines()
                .find_map(|line| line.strip_prefix("range: bytes="))
                .and_then(|range| range.trim().split_once('-'))
                .map(|(start, end)| (start.parse().unwrap(), end.parse().ok()));
            let (start, last) = range.map_or((0, total - 1), |(start, end)| {
                (start, end.unwrap_or(total - 1))
            });
            let status = if range.is_some() {
                format!("206 Partial Content\r\nContent-Range: bytes {start}-{last}/{total}")
            } else {
                "200 OK".to_owned()
            };
            seen.lock().unwrap().push(range.unwrap_or((0, None)));
            let tag = if tagged || range.is_none() {
                "ETag: \"v1\"\r\n"
            } else {
                ""
            };
            let sent = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n{tag}Connection: close\r\n\r\n",
                last + 1 - start
            );
            let _ = stream.write_all(sent.as_bytes());
            let _ = stream.write_all(&pattern(start, last + 1 - start));
        }
    });
    (url, asked)
}

/// a resume that does not split, here with splitting off as `FETCHLOOM_SPLIT=false` turns it,
/// still goes on past the ranges an earlier split kept. it asks only for the gaps between them,
/// in order and each up to where the next kept range starts, so no kept byte comes again. a kept
/// range that no longer hashes as recorded is asked for with the rest, in one more request.
#[test]
fn a_resume_that_does_not_split_fetches_only_the_gaps() {
    let total = 3000;
    let (prefix, kept) = (1000, (1500, 2200));
    for damaged in [false, true] {
        let (url, asked) = ranged(total, true);
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        kept_split(&cache, &url, total, prefix, kept);
        if damaged {
            let key = crate::digest::sha256(url.as_str().as_bytes()).hex();
            let part = cache
                .root()
                .join("partial")
                .join(&key[..1])
                .join(format!("{key}.part"));
            let mut bytes = fs::read(&part).unwrap();
            bytes[usize::try_from(kept.0).unwrap()] ^= 1;
            fs::write(&part, bytes).unwrap();
        }
        let mut net = net(&url);
        net.split.when = Splitting::Never;
        let fetched = block_on(net.download(&Fetch::new(url), &cache, &|_| Ok(()))).unwrap();
        assert_eq!(fetched.digest, crate::digest::sha256(&pattern(0, total)));
        let (ranges, moved) = if damaged {
            (
                vec![(prefix, Some(kept.0 - 1)), (kept.0, Some(total - 1))],
                total - prefix,
            )
        } else {
            (
                vec![(prefix, Some(kept.0 - 1)), (kept.1, Some(total - 1))],
                (kept.0 - prefix) + (total - kept.1),
            )
        };
        assert_eq!(*asked.lock().unwrap(), ranges, "damaged: {damaged}");
        assert_eq!(fetched.moved, moved, "damaged: {damaged}");
        assert_eq!(net.work.counts().retries, 0, "damaged: {damaged}");
    }
}

/// a record whose first kept range starts exactly where its prefix ends can only come from damage
/// or from another user of a shared cache, since no run writes one. the bytes the answer brings
/// for that range are never put anywhere else: the answer covers it, so it is not kept.
#[test]
fn a_kept_range_at_the_prefix_is_left_to_the_answer() {
    let total = 3000;
    let (prefix, kept) = (1000, (1500, 2200));
    let (url, asked) = ranged(total, true);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    kept_split(&cache, &url, total, prefix, kept);
    let key = crate::digest::sha256(url.as_str().as_bytes()).hex();
    let shard = cache.root().join("partial").join(&key[..1]);
    let mut bytes = fs::read(shard.join(format!("{key}.part"))).unwrap();
    let at = usize::try_from(prefix).unwrap();
    bytes[at..at + 200].copy_from_slice(&pattern(prefix, 200));
    fs::write(shard.join(format!("{key}.part")), bytes).unwrap();
    let record = shard.join(format!("{key}.json"));
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    let ranges = json["ranges"].as_array_mut().unwrap();
    ranges.insert(
        0,
        serde_json::json!({
            "start": prefix,
            "end": prefix + 200,
            "sha256": crate::digest::sha256(&pattern(prefix, 200)).hex(),
        }),
    );
    fs::write(&record, serde_json::to_vec(&json).unwrap()).unwrap();
    let mut net = net(&url);
    net.split.when = Splitting::Never;
    let fetched = block_on(net.download(&Fetch::new(url), &cache, &|_| Ok(()))).unwrap();
    assert_eq!(fetched.digest, crate::digest::sha256(&pattern(0, total)));
    assert_eq!(
        *asked.lock().unwrap(),
        [(prefix, Some(kept.0 - 1)), (kept.1, Some(total - 1))]
    );
}

/// leaves what a split download of the file [`pattern`] makes, `total` bytes long under the
/// `ETag` "v1", leaves when stopped: its first `prefix` bytes and the range `kept` past them.
fn kept_split(cache: &Cache, url: &Url, total: u64, prefix: u64, kept: (u64, u64)) {
    let Claim::Owned(partial) = cache.claim(url.as_str()).unwrap() else {
        panic!("nothing else holds the download");
    };
    let validators = Validators {
        etag: Some("\"v1\"".to_owned()),
        ..Validators::default()
    };
    let mut writer = partial
        .writer(0, Some(total), validators, false, true)
        .unwrap();
    writer.write_at(0, &pattern(0, prefix)).unwrap();
    writer
        .write_at(kept.0, &pattern(kept.0, kept.1 - kept.0))
        .unwrap();
    writer.save().unwrap();
}

/// a stop before the server answers a resume counts every byte an earlier run kept, the range a
/// split finished past the prefix too, as the stop that left them did: they all stay for the next
/// run.
#[test]
fn a_stop_before_an_answer_counts_the_ranges_kept_past_the_prefix() {
    let total = 3000;
    let (prefix, kept) = (1000, (1500, 2200));
    let (url, _) = ranged(total, true);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    kept_split(&cache, &url, total, prefix, kept);
    let heard = Mutex::new(Vec::new());
    let stop = |event: Event| match event {
        Event::Kept { bytes, resumable } => {
            heard.lock().unwrap().push((bytes, resumable));
            Err(Error::new(Kind::Interrupted, "stopped"))
        }
        _ => Ok(()),
    };
    let stopped = block_on(net(&url).download(&Fetch::new(url.clone()), &cache, &stop));
    assert_eq!(stopped.unwrap_err().kind, Kind::Interrupted);
    assert_eq!(
        *heard.lock().unwrap(),
        [(prefix + (kept.1 - kept.0), Resumable::Maybe)]
    );
    let fetched = block_on(net(&url).download(&Fetch::new(url), &cache, &|_| Ok(()))).unwrap();
    assert_eq!(fetched.moved, total - (prefix + (kept.1 - kept.0)));
}

/// a part answering an `If-Range` that leaves off the `ETag` its whole answer sent continues the
/// version the request named, as `starting_offset` takes it. so the range a split kept past the
/// prefix is kept too and only the gaps come.
#[test]
fn a_part_that_names_no_version_keeps_the_ranges_a_split_kept() {
    let total = 3000;
    let (prefix, kept) = (1000, (1500, 2200));
    let (url, _) = ranged(total, false);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    kept_split(&cache, &url, total, prefix, kept);
    let mut net = net(&url);
    net.split.when = Splitting::Never;
    let fetched = block_on(net.download(&Fetch::new(url), &cache, &|_| Ok(()))).unwrap();
    assert_eq!(fetched.digest, crate::digest::sha256(&pattern(0, total)));
    assert_eq!(fetched.moved, (kept.0 - prefix) + (total - kept.1));
}

/// a laptop whose wifi drops fails every lookup at once, more times than a request has tries;
/// the download waits for the network instead of spending them, and goes on once it is back.
#[test]
fn a_download_waits_for_a_lost_network_instead_of_spending_its_tries() {
    let (served, asked) = serve(vec![reply("200 OK", &[("ETag", "\"v1\"")], b"abcdefgh")]);
    let url = Url::parse(&format!("http://data.test:{}/file", served.port().unwrap())).unwrap();
    let mut net = net(&url);
    let lookups = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let looked = lookups.clone();
    let gone = crate::net::RETRIES + 3;
    net.lookups = Some(Arc::new(move |_| {
        if looked.fetch_add(1, Ordering::SeqCst) < gone {
            return Err(io::Error::other(
                "failed to lookup address information: Temporary failure in name resolution",
            ));
        }
        Ok(vec![std::net::SocketAddr::from(([127, 0, 0, 1], 0))])
    }));
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let fetched = block_on(net.download(&Fetch::new(url), &cache, &|_| Ok(()))).unwrap();
    assert_eq!(
        fs::read(cache.object_path(&fetched.digest)).unwrap(),
        b"abcdefgh"
    );
    assert_eq!(lookups.load(Ordering::SeqCst), gone + 1);
    assert_eq!(asked.lock().unwrap().len(), 1);
}

/// what a lookup of a name no DNS server knows fails with, as each system words it. a mac whose
/// network is gone is said to answer every lookup so.
fn no_such_host() -> io::Error {
    if cfg!(windows) {
        io::Error::from_raw_os_error(11001)
    } else {
        io::Error::other(
            "failed to lookup address information: nodename nor servname provided, or not known",
        )
    }
}

/// a host this run already reached that stops resolving, as on a mac whose wifi drops, waits for
/// the network like any lookup that failed for now. a name that never resolved fails at once.
#[test]
fn a_known_host_that_stops_resolving_waits_while_a_typo_fails_at_once() {
    let (served, asked) = serve(vec![
        reply("200 OK", &[], b"first"),
        reply("200 OK", &[], b"second"),
    ]);
    let port = served.port().unwrap();
    let first = Url::parse(&format!("http://data.test:{port}/first")).unwrap();
    let typo = Url::parse(&format!("http://dta.test:{port}/x")).unwrap();
    let mut net = net(&first);
    net.typed(&typo);
    let lookups = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let looked = lookups.clone();
    let gone = crate::net::RETRIES + 3;
    net.lookups = Some(Arc::new(move |host| {
        if host == "dta.test" {
            return Err(no_such_host());
        }
        // the first lookup finds the host, then the network goes for more lookups than tries
        let count = looked.fetch_add(1, Ordering::SeqCst);
        if count == 0 || count > gone {
            Ok(vec![std::net::SocketAddr::from(([127, 0, 0, 1], 0))])
        } else {
            Err(no_such_host())
        }
    }));
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    block_on(net.download(&Fetch::new(first.clone()), &cache, &|_| Ok(()))).unwrap();
    let second = Fetch::new(first.join("second").unwrap());
    let fetched = block_on(net.download(&second, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(
        fs::read(cache.object_path(&fetched.digest)).unwrap(),
        b"second"
    );
    assert_eq!(lookups.load(Ordering::SeqCst), gone + 2);
    let error = block_on(net.download(&Fetch::new(typo), &cache, &|_| Ok(()))).unwrap_err();
    assert_eq!(error.kind, Kind::NetworkUnreachable);
    assert!(
        error.message.contains("dta.test is not a known host"),
        "{}",
        error.message
    );
    assert_eq!(asked.lock().unwrap().len(), 2);
}

#[test]
fn a_range_nobody_asked_for_is_the_file_from_byte_zero_and_refused_otherwise() {
    let (url, asked) = serve(vec![reply(
        "206 Partial Content",
        &[("Content-Range", "bytes 0-3/4")],
        b"abcd",
    )]);
    let fetched = download(&url.join("file").unwrap(), refuse).unwrap();
    assert_eq!(fetched.size, 4);
    assert_eq!(asked.lock().unwrap().len(), 1);
    // answered again and again, this would start over forever, and a part with no stated total
    // or one short of it would be kept as if it were the whole file
    for range in ["bytes 2-3/4", "bytes 0-3/*", "bytes 0-3/8"] {
        let (url, asked) = serve(vec![
            reply(
                "206 Partial Content",
                &[("Content-Range", range)],
                b"abcd"
            );
            3
        ]);
        assert!(
            download(&url.join("file").unwrap(), refuse).is_err(),
            "{range}"
        );
        assert_eq!(asked.lock().unwrap().len(), 1, "{range}");
    }
}

/// zenodo serves files with neither an `ETag` nor a `Last-Modified`, but states each file's MD5,
/// which proves the joined bytes as a pinned SHA-256 does.
#[test]
fn a_stated_md5_lets_a_download_without_validators_resume() {
    let cut = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 8\r\n\r\naaaa";
    let (url, _) = serve(vec![
        cut.as_bytes().to_vec(),
        reply(
            "206 Partial Content",
            &[("Content-Range", "bytes 4-7/8")],
            b"bbbb",
        ),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let mut fetch = Fetch::new(url.clone());
    fetch.expect.md5 = Md5::from_hex("c622054d9e6f17b43814ad5d61cab239");
    let fetched = block_on(net(&url).download(&fetch, &cache, &|_| Ok(()))).unwrap();
    let stored = fs::read(cache.object_path(&fetched.digest)).unwrap();
    assert_eq!(stored, b"aaaabbbb");
}

/// a cap on the run's rate leaves retries as they are: a body cut short under the cap is tried
/// again from where it broke, and the file is whole.
#[test]
fn a_body_cut_short_under_a_rate_cap_resumes_on_its_retry() {
    let cut =
        "HTTP/1.1 200 OK\r\nConnection: close\r\nETag: \"v1\"\r\nContent-Length: 8\r\n\r\naaaa";
    let (url, asked) = serve(vec![
        cut.as_bytes().to_vec(),
        reply(
            "206 Partial Content",
            &[("Content-Range", "bytes 4-7/8"), ("ETag", "\"v1\"")],
            b"bbbb",
        ),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let net = net(&url).with_rate(Some(Arc::new(crate::net::Rate::new(1 << 20))));
    let fetched = block_on(net.download(&Fetch::new(url.clone()), &cache, &|_| Ok(()))).unwrap();
    assert_eq!(
        fs::read(cache.object_path(&fetched.digest)).unwrap(),
        b"aaaabbbb"
    );
    let heads = asked.lock().unwrap();
    assert!(heads[1].contains("range: bytes=4-"), "{heads:?}");
    assert_eq!(net.work.counts().retries, 1);
}

#[test]
fn bidi_controls_are_refused_in_server_names() {
    for disposition in [
        "attachment; filename=\"report\u{202e}txt.exe\"",
        "attachment; filename*=UTF-8''report%E2%80%AEtxt.exe",
    ] {
        let (url, _) = serve(vec![reply(
            "200 OK",
            &[("Content-Disposition", disposition)],
            b"bytes",
        )]);
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let fetch = Fetch::new(url.clone());
        let result = block_on(net(&url).download(&fetch, &cache, &|_| Ok(())));
        assert!(result.is_err(), "accepted bidi server filename");
        let error = result.unwrap_err();
        assert_eq!(error.kind, Kind::SourceInvalid);
        assert!(
            error.message.contains("control character"),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("report\\u{202e}txt.exe"),
            "{}",
            error.message
        );
        assert!(!error.message.contains('\u{202e}'), "{}", error.message);
        assert!(cache.objects().is_empty());
    }
}

#[test]
fn a_dropbox_page_never_enters_the_cache_as_a_file() {
    let shared = Url::parse("https://www.dropbox.com/s/abc/data.csv?dl=1").unwrap();
    let divert = crate::source::fetch_plan(&shared).divert;
    let divert = divert.unwrap();
    let body = crate::source::recorded::fixture_bytes("dropbox/download-page.html");
    let (url, _) = serve(vec![reply("200 OK", &[HTML], &body)]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let fetch = Fetch {
        from: url.clone(),
        divert: Some(divert),
        revalidate: true,
        ..Fetch::new(shared.clone())
    };
    let error = block_on(net(&url).download(&fetch, &cache, &|_| Ok(()))).unwrap_err();
    assert_eq!(error.kind, Kind::SourceInvalid);
    assert!(cache.objects().is_empty());
    assert!(cache.url_record(shared.as_str()).is_none());
}

/// a 304 says the copy a request named is still current, so one to a request that named no
/// copy says nothing about the file: it is refused, once, and nothing enters the cache.
#[test]
fn a_304_to_a_request_that_named_no_copy_is_refused() {
    let (url, asked) = serve(vec![reply("304 Not Modified", &[], b"")]);
    let file = url.join("file").unwrap();
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let fetch = Fetch::new(file.clone());
    let error = block_on(net(&url).download(&fetch, &cache, &|_| Ok(()))).unwrap_err();
    assert_eq!(error.kind, Kind::NetworkStatus);
    assert_eq!(error.message, format!("127.0.0.1 answered 304 for {file}"));
    assert_eq!(lines(&asked), ["GET /file HTTP/1.1"]);
    assert!(cache.objects().is_empty());
    assert!(cache.url_record(file.as_str()).is_none());
}

/// what a download stopped where it would wait for a claim says.
const WAITED: &str = "the download waited for a claim";

fn stop_at_wait(event: &Event) -> Result<(), Error> {
    match event {
        Event::Waiting => Err(Error::new(Kind::Interrupted, WAITED)),
        _ => Ok(()),
    }
}

/// a cache in `folder` holding a link fetched once under the `ETag` "e1", and the revalidation
/// that asks for it again.
fn fetched_once(url: &Url, folder: &std::path::Path) -> (Net, Cache, Fetch) {
    let cache = Cache::open(folder.join("cache")).unwrap();
    let asking = net(url);
    let fetch = Fetch {
        revalidate: true,
        ..Fetch::new(url.clone())
    };
    let first = block_on(asking.download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(first.digest, crate::digest::sha256(b"abcdefgh"));
    (asking, cache, fetch)
}

/// a revalidation asks before it claims, so a 304 never waits for a claim another run holds.
#[test]
fn a_304_asked_before_the_claim_never_waits_for_it() {
    let (url, asked) = serve(vec![
        reply("200 OK", &[("ETag", "\"e1\"")], b"abcdefgh"),
        reply("304 Not Modified", &[("ETag", "\"e1\"")], b""),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let (asking, cache, fetch) = fetched_once(&url, folder.path());
    let Claim::Owned(_other) = cache.claim(url.as_str()).unwrap() else {
        panic!("nothing else holds the download");
    };
    let again = block_on(asking.download(&fetch, &cache, &|event| stop_at_wait(&event))).unwrap();
    assert_eq!(again.origin, Origin::NotModified);
    assert_eq!(again.digest, crate::digest::sha256(b"abcdefgh"));
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 2);
    assert!(asked[1].contains("if-none-match: \"e1\""), "{}", asked[1]);
}

/// a revalidated file that changed takes one request: the answer asked for before the claim is
/// the download's.
#[test]
fn a_changed_file_asked_before_its_claim_downloads_in_one_request() {
    let (url, asked) = serve(vec![
        reply("200 OK", &[("ETag", "\"e1\"")], b"abcdefgh"),
        reply("200 OK", &[("ETag", "\"e2\"")], b"ijklmnop"),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let (asking, cache, fetch) = fetched_once(&url, folder.path());
    let again = block_on(asking.download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(again.digest, crate::digest::sha256(b"ijklmnop"));
    assert_eq!(
        fs::read(cache.object_path(&again.digest)).unwrap(),
        b"ijklmnop"
    );
    let record = cache.url_record(url.as_str()).unwrap();
    assert_eq!(record.validators.etag.as_deref(), Some("\"e2\""));
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 2);
    assert!(asked[1].contains("if-none-match: \"e1\""), "{}", asked[1]);
}

/// an answer with a body, asked for before the claim, waits for the claim before it writes. it
/// lets its slot go before the wait, since the run holding the claim may be this one and need it.
#[test]
fn a_changed_file_waits_for_the_claim_with_its_slot_free() {
    let (url, asked) = serve(vec![
        reply("200 OK", &[("ETag", "\"e1\"")], b"abcdefgh"),
        reply("200 OK", &[("ETag", "\"e2\"")], b"ijklmnop"),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let (asking, cache, fetch) = fetched_once(&url, folder.path());
    let Claim::Owned(_other) = cache.claim(url.as_str()).unwrap() else {
        panic!("nothing else holds the download");
    };
    let free = std::sync::atomic::AtomicUsize::new(usize::MAX);
    let again = block_on(asking.download(&fetch, &cache, &|event| {
        if matches!(event, Event::Waiting) {
            free.store(asking.jobs.available_permits(), Ordering::Relaxed);
        }
        stop_at_wait(&event)
    }));
    assert_eq!(again.unwrap_err().message, WAITED);
    assert_eq!(free.load(Ordering::Relaxed), 1);
    assert_eq!(lines(&asked).len(), 2);
    assert_eq!(cache.objects().len(), 1);
    let record = cache.url_record(url.as_str()).unwrap();
    assert_eq!(record.validators.etag.as_deref(), Some("\"e1\""));
}

/// bytes an earlier run kept are asked for from where they end: the answer asked for before the
/// claim asked from the first byte, so it is let go for one that asks for the rest.
#[test]
fn bytes_kept_before_a_revalidation_are_asked_for_from_their_end() {
    let (url, asked) = serve(vec![
        reply("200 OK", &[("ETag", "\"e1\"")], b"abcdefgh"),
        reply("200 OK", &[("ETag", "\"v1\"")], b"ijklmnop"),
        reply(
            "206 Partial Content",
            &[("Content-Range", "bytes 4-7/8"), ("ETag", "\"v1\"")],
            b"mnop",
        ),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let (asking, cache, fetch) = fetched_once(&url, folder.path());
    kept_part(&cache, &url, b"ijklmnop", 4);
    let again = block_on(asking.download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(again.digest, crate::digest::sha256(b"ijklmnop"));
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 3);
    let last = asked.last().unwrap();
    assert!(last.contains("range: bytes=4-"), "{last}");
}

/// a file its server dates and names by no `ETag`, as NCBI's file server dates every GEO file,
/// takes one request to check when the cache holds what it served: an answer for its first byte
/// states the date and the size, where a 304 on the date alone needs a second request for the
/// size. a file of another date downloads whole, asked without a condition.
#[test]
fn a_dated_file_the_cache_holds_takes_one_request_to_check() {
    let dated = |modified: &'static str| {
        [
            ("Last-Modified", modified),
            ("Date", "Tue, 10 Nov 2026 10:00:00 GMT"),
        ]
    };
    let first_byte = |modified: &'static str| {
        let mut headers = vec![("Content-Range", "bytes 0-0/8")];
        headers.extend(dated(modified));
        reply("206 Partial Content", &headers, b"a")
    };
    let (url, asked) = serve(vec![
        reply(
            "200 OK",
            &dated("Sun, 01 Nov 2026 10:00:00 GMT"),
            b"abcdefgh",
        ),
        first_byte("Sun, 01 Nov 2026 10:00:00 GMT"),
        first_byte("Mon, 02 Nov 2026 10:00:00 GMT"),
        reply(
            "200 OK",
            &dated("Mon, 02 Nov 2026 10:00:00 GMT"),
            b"ijklmnop",
        ),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let asking = net(&url);
    let fetch = Fetch {
        revalidate: true,
        ..Fetch::new(url.clone())
    };
    block_on(asking.download(&fetch, &cache, &|_| Ok(()))).unwrap();
    let same = block_on(asking.download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(same.origin, Origin::NotModified);
    assert_eq!(same.digest, crate::digest::sha256(b"abcdefgh"));
    let changed = block_on(asking.download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(changed.digest, crate::digest::sha256(b"ijklmnop"));
    let heads = asked.lock().unwrap();
    assert_eq!(heads.len(), 4, "{heads:?}");
    for checked in &heads[1..3] {
        assert!(checked.contains("range: bytes=0-0"), "{checked}");
        assert!(!checked.contains("if-modified-since"), "{checked}");
    }
    assert!(!heads[3].contains("if-modified-since"), "{}", heads[3]);
    assert!(!heads[3].contains("range:"), "{}", heads[3]);
}

/// a revalidation whose server hangs up before answering the request asked before the claim asks
/// again from the download's own try.
#[test]
fn a_revalidation_that_hears_nothing_asks_again() {
    let (url, asked) = serve(vec![
        reply("200 OK", &[("ETag", "\"e1\"")], b"abcdefgh"),
        Vec::new(),
        reply("304 Not Modified", &[("ETag", "\"e1\"")], b""),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let (asking, cache, fetch) = fetched_once(&url, folder.path());
    let again = block_on(asking.download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(again.origin, Origin::NotModified);
    assert_eq!(lines(&asked).len(), 3);
}

fn source_fetch(source: &str, from: &Url) -> Fetch {
    let source = Url::parse(source).unwrap();
    Fetch {
        from: from.clone(),
        ..crate::source::fetch_plan(&source)
    }
}

#[test]
fn an_expired_osf_storage_link_is_retried_from_its_stable_url() {
    let body = String::from_utf8(crate::source::recorded::fixture_bytes(
        "osf/expired-storage.xml",
    ))
    .unwrap();
    let (url, asked) = serve(vec![
        reply("302 Found", &[("Location", "/expired")], b""),
        reply(
            "403 Forbidden",
            &[("Content-Type", "application/xml; charset=utf-8")],
            body.as_bytes(),
        ),
        reply("302 Found", &[("Location", "/fresh")], b""),
        reply(
            "200 OK",
            &[("Content-Type", "application/octet-stream")],
            b"data",
        ),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let net = net(&url);
    let fetch = source_fetch(
        "https://osf.io/download/tfa5d/?version=1",
        &url.join("start").unwrap(),
    );
    let fetched = block_on(net.download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(fetched.size, 4);
    assert_eq!(
        fs::read(cache.find(&fetched.digest, Some(4)).unwrap()).unwrap(),
        b"data"
    );
    assert_eq!(net.work.counts().retries, 1);
    assert_eq!(
        lines(&asked),
        [
            "GET /start HTTP/1.1",
            "GET /expired HTTP/1.1",
            "GET /start HTTP/1.1",
            "GET /fresh HTTP/1.1"
        ]
    );
}

#[test]
fn a_plain_osf_403_stays_an_auth_error() {
    let (url, asked) = serve(vec![reply(
        "403 Forbidden",
        &[("Content-Type", "application/xml")],
        b"<Error><Message>Access to this resource is not authorized</Message><Code>AccessDenied</Code></Error>",
    )]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let net = net(&url);
    let fetch = source_fetch("https://osf.io/download/tfa5d/?version=1", &url);
    let error = block_on(net.download(&fetch, &cache, &|_| Ok(()))).unwrap_err();
    assert_eq!(error.kind, Kind::AuthRequired);
    assert_eq!(net.work.counts().retries, 0);
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert!(cache.objects().is_empty());
}

#[test]
fn expired_storage_responses_are_not_retried_for_other_sources() {
    let body = String::from_utf8(crate::source::recorded::fixture_bytes(
        "osf/expired-storage.xml",
    ))
    .unwrap();
    for source in [
        "https://example.org/file",
        "http://osf.io/download/tfa5d/",
        "https://osf.io:8443/download/tfa5d/",
        "https://osf.io.example.org/file",
    ] {
        let (url, _) = serve(vec![reply(
            "403 Forbidden",
            &[("Content-Type", "application/xml")],
            body.as_bytes(),
        )]);
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let net = net(&url);
        let fetch = source_fetch(source, &url);
        let error = block_on(net.download(&fetch, &cache, &|_| Ok(()))).unwrap_err();
        assert_eq!(error.kind, Kind::AuthRequired, "{source}");
        assert_eq!(net.work.counts().retries, 0);
    }
}

#[test]
fn an_interrupted_pipelined_download_resumes_with_the_right_digest() {
    let body = "abcdefgh".repeat(32 * 1024);
    let received = body.len() / 2;
    let cut = format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\nETag: \"v1\"\r\n\r\n{}",
        body.len(),
        &body[..received]
    );
    let range = format!("bytes {received}-{}/{}", body.len() - 1, body.len());
    let (url, asked) = serve(vec![
        cut.into_bytes(),
        reply(
            "206 Partial Content",
            &[("Content-Range", &range), ("ETag", "\"v1\"")],
            &body.as_bytes()[received..],
        ),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let Claim::Owned(partial) = cache.claim(url.as_str()).unwrap() else {
        panic!("nothing else holds the download");
    };
    let net = net(&url);
    let fetch = Fetch::new(url.clone());
    let mut split = Transfer {
        split: false,
        permits: None,
        sent_whole: false,
        sent: None,
    };
    let result = block_on(net.attempt(&url, &fetch, &partial, None, &|_| Ok(()), &mut split));
    assert!(matches!(result, Err(Failure::Transient { .. })));
    assert_eq!(
        partial.resumable().unwrap().0,
        u64::try_from(received).unwrap()
    );
    drop(partial);
    let fetched = block_on(net.download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(fetched.digest, crate::digest::sha256(body.as_bytes()));
    assert_eq!(
        fs::read(cache.object_path(&fetched.digest)).unwrap(),
        body.as_bytes()
    );
    assert_eq!(net.work.counts().resumes, 1);
    assert_eq!(asked.lock().unwrap().len(), 2);
    assert_eq!(
        fetched.moved,
        u64::try_from(body.len() - received).unwrap(),
        "the bytes the first run kept are not moved again"
    );
}

/// a part answering an `If-Range` is of the version that request named, though RFC 9110 lets a
/// 206 leave `Last-Modified` off, and some servers leave every validator off: the bytes stay
/// proven, so a stop keeps them and a cut after the part goes on from where it ended.
#[test]
fn a_part_that_names_no_version_continues_the_one_kept() {
    let first = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 8\r\nLast-Modified: Sun, 01 Nov 2026 10:00:00 GMT\r\nDate: Sun, 01 Nov 2026 11:00:00 GMT\r\n\r\naaaa";
    let bare = "HTTP/1.1 206 Partial Content\r\nConnection: close\r\nContent-Length: 4\r\nContent-Range: bytes 4-7/8\r\n\r\nbb";
    let (url, asked) = serve(vec![
        first.as_bytes().to_vec(),
        bare.as_bytes().to_vec(),
        reply(
            "206 Partial Content",
            &[("Content-Range", "bytes 6-7/8")],
            b"cc",
        ),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let heard = Mutex::new(Vec::new());
    let listen = |event: Event| {
        if let Event::Started {
            resumed, resumable, ..
        } = event
        {
            heard.lock().unwrap().push((resumed, resumable));
        }
        Ok(())
    };
    let fetched = block_on(net(&url).download(&Fetch::new(url.clone()), &cache, &listen));
    let asked: Vec<String> = asked
        .lock()
        .unwrap()
        .iter()
        .map(|head| head.to_ascii_lowercase())
        .collect();
    assert_eq!(
        *heard.lock().unwrap(),
        [
            (0, Resumable::Maybe),
            (4, Resumable::Yes),
            (6, Resumable::Yes)
        ],
        "{asked:?}"
    );
    assert!(
        asked[2].contains("range: bytes=6-")
            && asked[2].contains("if-range: sun, 01 nov 2026 10:00:00 gmt"),
        "{}",
        asked[2]
    );
    assert_eq!(fetched.unwrap().digest, crate::digest::sha256(b"aaaabbcc"));
}

/// leaves what a run stopped after `received` bytes of `body` from `url` leaves: the bytes and a
/// record of them, under the `ETag` "v1", of a file `body` long.
fn kept_part(cache: &Cache, url: &Url, body: &[u8], received: usize) {
    let Claim::Owned(partial) = cache.claim(url.as_str()).unwrap() else {
        panic!("nothing else holds the download");
    };
    let validators = Validators {
        etag: Some("\"v1\"".to_owned()),
        ..Validators::default()
    };
    let length = Some(body.len() as u64);
    let mut writer = partial.writer(0, length, validators, false, false).unwrap();
    writer.write_all(&body[..received]).unwrap();
    writer.save().unwrap();
}

/// a server that ignores the range answers a resume with the whole file, and starting over may
/// ask a question first, of its size or of room. a no, a stop at it or no one to ask leaves the
/// bytes an earlier run kept as they were, as "nothing changed" says. so the next run whose
/// server sends the rest goes on from them.
#[test]
fn a_start_over_refused_at_its_question_keeps_the_bytes_kept() {
    let body = pattern(0, 64 << 10);
    let received = body.len() / 4;
    let rest = format!("bytes {received}-{}/{}", body.len() - 1, body.len());
    let (url, asked) = serve(vec![
        reply("200 OK", &[("ETag", "\"v1\"")], &body),
        reply(
            "206 Partial Content",
            &[("Content-Range", &rest), ("ETag", "\"v1\"")],
            &body[received..],
        ),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    kept_part(&cache, &url, &body, received);
    let net = net(&url);
    let fetch = Fetch::new(url.clone());
    let refuse = |event: Event| match event {
        Event::Started { .. } => Err(Error::new(
            Kind::Unconfirmed,
            "did not finish downloading big.bin",
        )),
        _ => Ok(()),
    };
    let refused = block_on(net.download(&fetch, &cache, &refuse)).unwrap_err();
    assert_eq!(refused.kind, Kind::Unconfirmed);
    let Claim::Owned(partial) = cache.claim(url.as_str()).unwrap() else {
        panic!("nothing else holds the download");
    };
    assert_eq!(
        partial.resumable().map(|(kept, _)| kept),
        Some(received as u64),
        "the start refused at its question deleted the bytes kept"
    );
    drop(partial);
    let fetched = block_on(net.download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(fetched.digest, crate::digest::sha256(&body));
    assert_eq!(fetched.moved, (body.len() - received) as u64);
    let asked = asked.lock().unwrap().clone();
    assert!(
        asked[1]
            .to_ascii_lowercase()
            .contains(&format!("range: bytes={received}-")),
        "{asked:?}"
    );
}

/// on a disk that cannot lock files, a download keeps its bytes in a file of its own that no later
/// run can find: a stop deletes it rather than leave it in the cache for good, and the download
/// says so before any byte comes, so the stop's line can say they are not kept.
#[test]
fn a_stop_deletes_what_no_later_run_can_find() {
    let body = pattern(0, 4 << 20);
    let (url, _) = serve(vec![reply("200 OK", &[("ETag", "\"v1\"")], &body)]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache"))
        .unwrap()
        .without_locks();
    let told = Mutex::new(Vec::new());
    let chunks = std::sync::atomic::AtomicU32::new(0);
    let stop = |event: Event| {
        let what = match event {
            Event::Lockless => "lockless",
            Event::Started { .. } => "started",
            // the bytes of the first chunk are written once the stream stops
            Event::Bytes(_) if chunks.fetch_add(1, Ordering::Relaxed) > 0 => {
                return Err(Error::new(Kind::Interrupted, "stopped"));
            }
            _ => return Ok(()),
        };
        told.lock().unwrap().push(what);
        Ok(())
    };
    let stopped = block_on(net(&url).download(&Fetch::new(url.clone()), &cache, &stop));
    assert_eq!(stopped.unwrap_err().kind, Kind::Interrupted);
    assert_eq!(*told.lock().unwrap(), ["lockless", "started"]);
    let left: Vec<_> = fs::read_dir(cache.root().join("tmp"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(left.is_empty(), "{left:?}");
    let key = crate::digest::sha256(url.as_str().as_bytes()).hex();
    let lock = cache
        .root()
        .join("partial")
        .join(&key[..1])
        .join(format!("{key}.lock"));
    assert!(!lock.exists(), "a lock file that locks nothing stays");
}

/// a stop while the download waits for a slot or an answer still counts the kept bytes. their
/// `ETag` proves they may be continued, and once the server sends the rest, they can.
#[test]
fn a_resumed_download_tells_what_an_earlier_run_kept_before_the_server_answers() {
    let body = "abcdefgh".repeat(1024);
    let received = body.len() / 2;
    let cut = format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\nETag: \"v1\"\r\n\r\n{}",
        body.len(),
        &body[..received]
    );
    let range = format!("bytes {received}-{}/{}", body.len() - 1, body.len());
    let (url, _) = serve(vec![
        cut.into_bytes(),
        reply(
            "206 Partial Content",
            &[("Content-Range", &range), ("ETag", "\"v1\"")],
            &body.as_bytes()[received..],
        ),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let Claim::Owned(partial) = cache.claim(url.as_str()).unwrap() else {
        panic!("nothing else holds the download");
    };
    let net = net(&url);
    let fetch = Fetch::new(url.clone());
    let mut split = Transfer {
        split: false,
        permits: None,
        sent_whole: false,
        sent: None,
    };
    let result = block_on(net.attempt(&url, &fetch, &partial, None, &|_| Ok(()), &mut split));
    assert!(matches!(result, Err(Failure::Transient { .. })));
    drop(partial);
    let heard = Mutex::new(Vec::new());
    let listen = |event: Event| {
        let told = match event {
            Event::Kept { bytes, resumable } => format!("kept {bytes}, {resumable:?}"),
            Event::Started {
                resumed, resumable, ..
            } => format!("started at {resumed}, {resumable:?}"),
            _ => return Ok(()),
        };
        heard.lock().unwrap().push(told);
        Ok(())
    };
    block_on(net.download(&fetch, &cache, &listen)).unwrap();
    assert_eq!(
        *heard.lock().unwrap(),
        [
            format!("kept {received}, Maybe"),
            format!("started at {received}, Yes")
        ]
    );
}

/// a server that sent all of the same version when asked for the rest, as python's http.server
/// does, sends no parts, even one that says it does: the next run asks it the same and gets the
/// whole file again. one that never said whether it does may.
#[test]
fn an_answer_says_whether_a_later_run_can_go_on_from_its_bytes() {
    let head = |pairs: &[(&'static str, &'static str)]| {
        let mut head = header::HeaderMap::new();
        for (name, value) in pairs {
            head.insert(*name, header::HeaderValue::from_static(value));
        }
        head
    };
    let ranges = [("accept-ranges", "bytes")];
    let modified = "Mon, 02 Nov 2026 10:00:00 GMT";
    let kept = Validators {
        etag: None,
        last_modified: Some(modified.to_owned()),
        date: Some("Wed, 11 Nov 2026 19:00:00 GMT".to_owned()),
        version: None,
    };
    let same = [("last-modified", modified)];
    let tagged = Validators {
        etag: Some("\"v1\"".to_owned()),
        ..kept.clone()
    };
    for (status, pairs, proven, asked, resumable) in [
        (StatusCode::OK, &ranges[..], true, None, Resumable::Yes),
        (
            StatusCode::PARTIAL_CONTENT,
            &[][..],
            true,
            None,
            Resumable::Yes,
        ),
        (StatusCode::OK, &[][..], true, None, Resumable::Maybe),
        (
            StatusCode::OK,
            &[("accept-ranges", "none")][..],
            true,
            None,
            Resumable::No,
        ),
        (
            StatusCode::OK,
            &ranges[..],
            false,
            None,
            Resumable::Unproven(NoVersion::Unsent),
        ),
        (
            StatusCode::PARTIAL_CONTENT,
            &[][..],
            false,
            None,
            Resumable::Unproven(NoVersion::Unsent),
        ),
        // the rest of the same version was asked for, and all of it came
        (StatusCode::OK, &same[..], true, Some(&kept), Resumable::No),
        (
            StatusCode::OK,
            &[("etag", "\"v1\"")][..],
            true,
            Some(&tagged),
            Resumable::No,
        ),
        // another version came whole, as If-Range asks of a server that sends parts
        (
            StatusCode::OK,
            &[("last-modified", "Tue, 10 Nov 2026 10:00:00 GMT")][..],
            true,
            Some(&kept),
            Resumable::Maybe,
        ),
        // an answer naming no version says nothing either way
        (StatusCode::OK, &[][..], true, Some(&kept), Resumable::Maybe),
        (
            StatusCode::OK,
            &[("etag", "\"v1\""), ("accept-ranges", "bytes")][..],
            true,
            Some(&tagged),
            Resumable::No,
        ),
        (
            StatusCode::PARTIAL_CONTENT,
            &same[..],
            true,
            Some(&kept),
            Resumable::Yes,
        ),
    ] {
        assert_eq!(
            Resumable::answered(
                status,
                &head(pairs),
                (!proven).then_some(NoVersion::Unsent),
                asked
            ),
            resumable,
            "{status} {pairs:?} proven: {proven}, asked for the rest of {asked:?}"
        );
    }
    assert_eq!(Resumable::kept(None), Resumable::Maybe);
    assert_eq!(
        Resumable::kept(Some(NoVersion::WeakTag)),
        Resumable::Unproven(NoVersion::WeakTag)
    );
}

#[test]
fn a_download_moves_its_whole_size_and_a_cached_file_nothing() {
    let (url, _) = serve(vec![reply("200 OK", &[], b"abcd")]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let net = net(&url);
    let mut fetch = Fetch::new(url);
    let fetched = block_on(net.download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(
        (fetched.origin, fetched.size, fetched.moved),
        (Origin::Network, 4, 4)
    );
    assert!(fetched.arrived.is_some(), "it says when the bytes arrived");
    fetch.expect.sha256 = Some(fetched.digest);
    let found = block_on(net.download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(
        (found.origin, found.moved, found.arrived),
        (Origin::Cache, 0, None)
    );
}

/// a download stopped partway, as a refused question stops it, keeps its bytes only where a
/// later run can go on from them: here an `ETag` and ranges, not a body of no length or version.
#[test]
fn a_stopped_download_keeps_only_bytes_a_later_run_can_continue() {
    let body = pattern(0, 1 << 20);
    let endless = [
        b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".as_slice(),
        &body,
    ]
    .concat();
    let ranged = reply(
        "200 OK",
        &[("ETag", "\"v1\""), ("Accept-Ranges", "bytes")],
        &body,
    );
    for (answer, kept) in [(endless, false), (ranged, true)] {
        let (url, _) = serve(vec![answer]);
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let chunks = std::sync::atomic::AtomicU32::new(0);
        let refuse = |event: Event| match event {
            Event::Bytes(_) if chunks.fetch_add(1, Ordering::Relaxed) == 2 => {
                Err(Error::new(Kind::Unconfirmed, "did not download it"))
            }
            _ => Ok(()),
        };
        let error =
            block_on(net(&url).download(&Fetch::new(url.clone()), &cache, &refuse)).unwrap_err();
        assert_eq!(error.kind, Kind::Unconfirmed);
        let Claim::Owned(partial) = cache.claim(url.as_str()).unwrap() else {
            panic!("nothing else holds the download");
        };
        assert_eq!(
            partial.resumable().is_some_and(|(bytes, _)| bytes > 0),
            kept,
            "kept: {kept}"
        );
    }
}

fn md5(bytes: &[u8]) -> Md5 {
    let mut hasher = crate::digest::Hasher::with_md5();
    hasher.update(bytes);
    hasher.finish().1.unwrap()
}

/// a lock may pair a SHA-256 with the MD5 of other bytes. its download checks only the SHA-256,
/// so that MD5 must not come to stand for these bytes when a source states it for another file.
#[test]
fn an_md5_the_download_never_computed_stands_for_nothing() {
    // both downloads ask the same link, so only the check on what the first computed keeps its
    // stated MD5 from standing for the bytes it really served
    let (url, asked) = serve(vec![
        reply("200 OK", &[], b"aaaa"),
        reply("200 OK", &[], b"bbbb"),
    ]);
    let link = url.join("a").unwrap();
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let mut pin = Fetch::new(link.clone());
    pin.expect = Expect {
        sha256: Some(crate::digest::sha256(b"aaaa")),
        md5: Some(md5(b"bbbb")),
        size: Some(4),
    };
    block_on(net(&url).download(&pin, &cache, &|_| Ok(()))).unwrap();
    let mut list = Fetch::new(link);
    list.expect = Expect {
        md5: Some(md5(b"bbbb")),
        size: Some(4),
        ..Expect::default()
    };
    let fetched = block_on(net(&url).download(&list, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(fetched.digest, crate::digest::sha256(b"bbbb"));
    assert_eq!(
        asked.lock().unwrap().len(),
        2,
        "the listed file was asked for"
    );
}

/// two blocks of other bytes with one MD5, the collision Xiaoyun Wang and Hongbo Yu published.
const COLLIDING: [&str; 2] = [
    "d131dd02c5e6eec4693d9a0698aff95c2fcab58712467eab4004583eb8fb7f8955ad340609f4b30283e488832571415a085125e8f7cdc99fd91dbdf280373c5bd8823e3156348f5bae6dacd436c919c6dd53e2b487da03fd02396306d248cda0e99f33420f577ee8ce54b67080a80d1ec69821bcb6a8839396f9652b6ff72a70",
    "d131dd02c5e6eec4693d9a0698aff95c2fcab50712467eab4004583eb8fb7f8955ad340609f4b30283e4888325f1415a085125e8f7cdc99fd91dbd7280373c5bd8823e3156348f5bae6dacd436c919c6dd53e23487da03fd02396306d248cda0e99f33420f577ee8ce54b67080280d1ec69821bcb6a8839396f965ab6ff72a70",
];

#[test]
fn an_md5_checked_for_one_link_proves_nothing_for_another() {
    let [first, second] = COLLIDING.map(|hex| {
        (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
            .collect::<Vec<u8>>()
    });
    assert_ne!(first, second);
    assert_eq!(md5(&first), md5(&second));
    let (one, _) = serve(vec![reply("200 OK", &[], &first)]);
    let (other, asked) = serve(vec![reply("200 OK", &[], &second)]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let fetch = |url: &Url, bytes: &[u8]| {
        let mut fetch = Fetch::new(url.join("file").unwrap());
        fetch.expect.md5 = Some(md5(bytes));
        fetch.expect.size = Some(bytes.len() as u64);
        fetch
    };
    for (url, bytes) in [(&one, &first), (&other, &second)] {
        let fetched = block_on(net(url).download(&fetch(url, bytes), &cache, &|_| Ok(()))).unwrap();
        assert_eq!(fetched.digest, crate::digest::sha256(bytes));
    }
    assert_eq!(
        asked.lock().unwrap().len(),
        1,
        "the other link sent its bytes"
    );
    let again = block_on(net(&one).download(&fetch(&one, &first), &cache, &|_| Ok(()))).unwrap();
    assert_eq!(
        again.origin,
        Origin::Cache,
        "the same link needs no download"
    );
    assert_eq!(again.digest, crate::digest::sha256(&first));
}

#[tokio::test(start_paused = true)]
async fn waiting_for_the_rate_cap_is_no_network_silence() {
    let url = Url::parse("https://example.org/file").unwrap();
    let rate = Some(std::sync::Arc::new(crate::net::Rate::new(8 << 10)));
    let mut net = net(&url).with_rate(rate);
    net.idle = std::time::Duration::from_millis(100);
    let (source, mut chunks) = tokio::sync::mpsc::channel(16);
    source.send(Bytes::from(vec![b'x'; 2048])).await.unwrap();
    source.send(Bytes::from(vec![b'y'; 2048])).await.unwrap();
    let (sender, mut written) = tokio::sync::mpsc::channel(16);
    let listener = |_| Ok(());
    let mut reading =
        std::pin::pin!(net.read_stream(&url, &mut chunks, &sender, 0, &listener, None));
    // each chunk waits 250 ms for the cap, longer than the server may stay silent
    for _ in 0..2 {
        assert!(poll(reading.as_mut()).is_pending());
        tokio::time::advance(std::time::Duration::from_millis(250)).await;
    }
    drop(source);
    assert!(matches!(
        poll(reading.as_mut()),
        std::task::Poll::Ready(Ok(None))
    ));
    let lengths: Vec<usize> = written
        .try_recv()
        .unwrap()
        .chunks
        .iter()
        .map(Bytes::len)
        .collect();
    assert_eq!(lengths, [2048, 2048]);
}

#[tokio::test(start_paused = true)]
async fn waiting_for_an_answer_is_no_network_silence() {
    let url = Url::parse("https://example.org/file").unwrap();
    let mut net = net(&url);
    net.idle = std::time::Duration::from_millis(400);
    let (source, mut chunks) = tokio::sync::mpsc::channel(16);
    source.send(Bytes::from_static(b"da")).await.unwrap();
    let (sender, mut written) = tokio::sync::mpsc::channel(16);
    let first = std::sync::atomic::AtomicBool::new(true);
    let asking = |_: Event| {
        if first.swap(false, std::sync::atomic::Ordering::Relaxed) {
            // one poll of `advance` moves the paused clock, so the answer takes 800 ms
            let mut answer =
                std::pin::pin!(tokio::time::advance(std::time::Duration::from_millis(800)));
            let _ = poll(answer.as_mut());
        }
        Ok(())
    };
    let mut reading = std::pin::pin!(net.read_stream(&url, &mut chunks, &sender, 0, &asking, None));
    assert!(poll(reading.as_mut()).is_pending());
    tokio::time::advance(std::time::Duration::from_millis(100)).await;
    source.send(Bytes::from_static(b"ta")).await.unwrap();
    drop(source);
    assert!(matches!(
        poll(reading.as_mut()),
        std::task::Poll::Ready(Ok(None))
    ));
    assert_eq!(
        written.try_recv().unwrap().chunks,
        vec![Bytes::from_static(b"da"), Bytes::from_static(b"ta")]
    );
}

/// a pinned size bounds what a download takes, so a far larger answer never needs approval.
#[test]
fn an_answer_stating_another_length_than_the_pin_is_refused_unread() {
    let body = "x".repeat(256 * 1024);
    let (url, asked) = serve(vec![reply("200 OK", &[], body.as_bytes())]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let mut fetch = Fetch::new(url.clone());
    fetch.expect = Expect {
        sha256: Some(crate::digest::sha256(b"data")),
        size: Some(4),
        ..Expect::default()
    };
    let net = net(&url);
    let error = block_on(net.download(&fetch, &cache, &|_| Ok(()))).unwrap_err();
    assert_eq!(error.kind, Kind::IntegrityMismatch);
    assert_eq!(error.details, ["expected 4 bytes, got 262144"]);
    assert_eq!(net.work.counts().bytes_down, 0);
    assert_eq!(asked.lock().unwrap().len(), 1);
}

#[test]
fn a_body_of_unstated_length_stops_past_the_pinned_size() {
    let chunk = format!("1000\r\n{}\r\n", "x".repeat(4096));
    let chunks: String = std::iter::repeat_n(chunk, 64).collect();
    let answer = format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n{chunks}0\r\n\r\n"
    );
    let (url, _) = serve(vec![answer.into_bytes()]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let mut fetch = Fetch::new(url.clone());
    fetch.expect = Expect {
        sha256: Some(crate::digest::sha256(b"data")),
        size: Some(4),
        ..Expect::default()
    };
    let net = net(&url);
    let error = block_on(net.download(&fetch, &cache, &|_| Ok(()))).unwrap_err();
    assert_eq!(error.kind, Kind::IntegrityMismatch);
    assert!(
        net.work.counts().bytes_down < 64 * 4096,
        "read {} bytes",
        net.work.counts().bytes_down
    );
}

/// a body of no stated length ends where its connection does. one that ends before the size a
/// pin states was cut on its way, and goes on from there as any other cut body does.
#[test]
fn a_body_of_unstated_length_cut_before_the_pinned_size_resumes() {
    let cut = "HTTP/1.1 200 OK\r\nConnection: close\r\nETag: \"v1\"\r\n\r\naaaa";
    let (url, asked) = serve(vec![
        cut.as_bytes().to_vec(),
        reply(
            "206 Partial Content",
            &[("Content-Range", "bytes 4-7/8"), ("ETag", "\"v1\"")],
            b"bbbb",
        ),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let fetch = Fetch {
        expect: pin(b"aaaabbbb"),
        ..Fetch::new(url.clone())
    };
    let fetched = block_on(net(&url).download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(
        fs::read(cache.object_path(&fetched.digest)).unwrap(),
        b"aaaabbbb"
    );
    let heads = asked.lock().unwrap();
    assert!(heads[1].contains("range: bytes=4-"), "{heads:?}");
}

/// a chunked answer that also states a length is framed by its chunks, as RFC 9112 section 6.3
/// says and the http client reads it, so that length says nothing of the file.
#[test]
fn a_chunked_answer_is_judged_by_its_chunks_not_its_stated_length() {
    let answer = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 4\r\nTransfer-Encoding: chunked\r\n\r\n8\r\naaaabbbb\r\n0\r\n\r\n";
    let (url, asked) = serve(vec![answer.as_bytes().to_vec()]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let fetched =
        block_on(net(&url).download(&Fetch::new(url.clone()), &cache, &|_| Ok(()))).unwrap();
    assert_eq!(
        fs::read(cache.object_path(&fetched.digest)).unwrap(),
        b"aaaabbbb"
    );
    assert_eq!(asked.lock().unwrap().len(), 1);
}

#[test]
fn malformed_tags_do_not_enable_range_splitting() {
    let url = Url::parse("https://example.org/file").unwrap();
    let net = net(&url);
    for tag in ["", "v1", "w/\"v1\""] {
        let mut head = header::HeaderMap::new();
        head.insert(header::ACCEPT_RANGES, "bytes".parse().unwrap());
        head.insert(header::ETAG, tag.parse().unwrap());
        let proof = if_range(&headers::validators(&head)).is_some();
        assert!(
            !net.may_split(Some(SPLIT_ABOVE), StatusCode::OK, &head, proof),
            "{tag:?}"
        );
        assert!(net.may_split(Some(SPLIT_ABOVE), StatusCode::OK, &head, true));
    }
}

#[test]
fn file_bodies_use_the_separate_connection_pool() {
    let (url, asked) = serve(vec![reply("200 OK", &[], b"data")]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let net = net(&url);
    let fetched = block_on(net.download(&Fetch::new(url), &cache, &|_| Ok(()))).unwrap();
    assert_eq!(
        fs::read(cache.object_path(&fetched.digest)).unwrap(),
        b"data"
    );
    let wire = net.wire().unwrap();
    let made = |lane| wire.clients[crate::net::Wire::slot(lane, Reach::Trusted)].get();
    assert!(made(crate::net::Lane::Apart).is_some());
    assert!(made(crate::net::Lane::Shared).is_none());
    assert_eq!(asked.lock().unwrap().len(), 1);
}

#[test]
fn a_checksum_restart_reacquires_released_download_slots() {
    let (url, asked) = serve(vec![
        reply(
            "206 Partial Content",
            &[("Content-Range", "bytes 4-7/8"), ("ETag", "\"v1\"")],
            b"bbbb",
        ),
        reply("200 OK", &[("ETag", "\"v1\"")], b"bbbbbbbb"),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let pinned = crate::digest::sha256(b"bbbbbbbb");
    let Claim::Owned(partial) = cache.claim_pinned(url.as_str(), Some(&pinned)).unwrap() else {
        panic!("the fixture owns its partial")
    };
    let mut writer = partial
        .writer(
            0,
            Some(8),
            Validators {
                etag: Some("\"v1\"".to_owned()),
                ..Validators::default()
            },
            false,
            false,
        )
        .unwrap();
    writer.write_all(b"aaaa").unwrap();
    writer.save().unwrap();
    drop(writer);
    drop(partial);
    let net = net(&url);
    let mut fetch = Fetch::new(url);
    fetch.expect.sha256 = Some(pinned);
    let fetched = block_on(net.download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(
        fs::read(cache.object_path(&fetched.digest)).unwrap(),
        b"bbbbbbbb"
    );
    assert_eq!(asked.lock().unwrap().len(), 2);
}

/// the version comes from a whole answer, a resume whose range does not name it again, or the
/// record of a link asked again when the server says nothing changed.
#[test]
fn an_s3_version_comes_with_the_bytes_however_they_arrive() {
    let version = ("x-amz-version-id", "3HL4kqtJlcpXroDTDmJ+rmSpXd3dIbrHY");
    let (url, _) = serve(vec![
        reply("200 OK", &[("ETag", "\"e1\""), version], b"abcdefgh"),
        reply("304 Not Modified", &[("ETag", "\"e1\"")], b""),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let asking = net(&url);
    let fetch = Fetch {
        revalidate: true,
        ..Fetch::new(url)
    };
    let fetched = block_on(asking.download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(fetched.version.as_deref(), Some(version.1));
    let again = block_on(asking.download(&fetch, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(again.origin, Origin::NotModified);
    assert_eq!(again.version.as_deref(), Some(version.1));

    let cut = format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 8\r\nETag: \"e1\"\r\n{}: {}\r\n\r\nabcd",
        version.0, version.1
    );
    let (url, _) = serve(vec![
        cut.into_bytes(),
        reply(
            "206 Partial Content",
            &[("Content-Range", "bytes 4-7/8"), ("ETag", "\"e1\"")],
            b"efgh",
        ),
    ]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let fetched =
        block_on(net(&url).download(&Fetch::new(url.clone()), &cache, &|_| Ok(()))).unwrap();
    assert_eq!(fetched.version.as_deref(), Some(version.1));
    assert_eq!(fetched.size, 8);
}

/// the pinned hash decides: other bytes are a mismatch that says the version could not be read. a
/// file nothing pins keeps the refusal.
#[test]
fn an_unreadable_pinned_version_comes_from_the_object_there_now() {
    for (status, now, kind) in [
        ("403 Forbidden", b"abcd".as_slice(), None),
        ("404 Not Found", b"abcd", None),
        ("403 Forbidden", b"wxyz", Some(Kind::IntegrityMismatch)),
    ] {
        let (url, asked) = serve(vec![reply(status, &[], b""), reply("200 OK", &[], now)]);
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let versioned = url.join("raw/a.csv?versionId=v%2B1").unwrap();
        let fetch = Fetch {
            expect: Expect {
                sha256: Some(crate::digest::sha256(b"abcd")),
                md5: None,
                size: Some(4),
            },
            ..Fetch::new(versioned.clone())
        };
        let result = block_on(net(&url).download(&fetch, &cache, &|_| Ok(())));
        assert_eq!(
            lines(&asked),
            [
                "GET /raw/a.csv?versionId=v%2B1 HTTP/1.1",
                "GET /raw/a.csv HTTP/1.1"
            ],
            "{status}"
        );
        match kind {
            None => assert_eq!(result.unwrap().digest, crate::digest::sha256(b"abcd")),
            Some(kind) => {
                let error = result.unwrap_err();
                assert_eq!(error.kind, kind);
                assert!(
                    error
                        .details
                        .iter()
                        .any(|detail| detail.contains("its pinned version v+1 could not be read")),
                    "{:?}",
                    error.details
                );
            }
        }
    }
    let (url, asked) = serve(vec![reply("403 Forbidden", &[], b"")]);
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let fetch = Fetch::new(url.join("raw/a.csv?versionId=v1").unwrap());
    let error = block_on(net(&url).download(&fetch, &cache, &|_| Ok(()))).unwrap_err();
    assert_eq!(error.kind, Kind::AuthRequired);
    assert_eq!(asked.lock().unwrap().len(), 1);
}

/// pins `bytes` at `raw/<name>?versionId=v1` on `url`.
fn versioned(url: &Url, name: &str, bytes: &[u8]) -> Fetch {
    Fetch {
        expect: Expect {
            sha256: Some(crate::digest::sha256(bytes)),
            md5: None,
            size: Some(bytes.len() as u64),
        },
        ..Fetch::new(url.join(&format!("raw/{name}?versionId=v1")).unwrap())
    }
}

/// one 401 or 403 to a version, then the object there now matching its pin, is enough: three files
/// cost four requests, not six. a 404 is about one object and changes nothing for the others.
#[test]
fn a_bucket_that_refused_a_version_is_asked_for_its_objects_as_they_are_now() {
    for (refusal, expected) in [
        (
            "403 Forbidden",
            vec![
                "GET /raw/a.csv?versionId=v1 HTTP/1.1",
                "GET /raw/a.csv HTTP/1.1",
                "GET /raw/b.csv HTTP/1.1",
                "GET /raw/c.csv HTTP/1.1",
            ],
        ),
        (
            "404 Not Found",
            vec![
                "GET /raw/a.csv?versionId=v1 HTTP/1.1",
                "GET /raw/a.csv HTTP/1.1",
                "GET /raw/b.csv?versionId=v1 HTTP/1.1",
                "GET /raw/b.csv HTTP/1.1",
                "GET /raw/c.csv?versionId=v1 HTTP/1.1",
                "GET /raw/c.csv HTTP/1.1",
            ],
        ),
    ] {
        let (url, asked) = route(move |target| match target.split_once('?') {
            Some(_) => reply(refusal, &[], b""),
            None => reply("200 OK", &[], target.trim_start_matches("/raw/").as_bytes()),
        });
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let net = net(&url);
        for name in ["a.csv", "b.csv", "c.csv"] {
            let fetch = versioned(&url, name, name.as_bytes());
            let fetched = block_on(net.download(&fetch, &cache, &|_| Ok(()))).unwrap();
            assert_eq!(fetched.digest, crate::digest::sha256(name.as_bytes()));
        }
        assert_eq!(lines(&asked), expected, "{refusal}");
    }
}

/// a file whose object changed since it was pinned still comes from its pinned version when the
/// bucket lets that version be read, though the bucket refused another file's version before.
#[test]
fn a_changed_object_still_reaches_its_pinned_version() {
    let (url, asked) = route(|target| match target {
        "/raw/a.csv" => reply("200 OK", &[], b"a.csv"),
        "/raw/b.csv" => reply("200 OK", &[], b"new b"),
        "/raw/b.csv?versionId=v1" => reply("200 OK", &[], b"old b"),
        _ => reply("403 Forbidden", &[], b""),
    });
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let net = net(&url);
    let first = versioned(&url, "a.csv", b"a.csv");
    block_on(net.download(&first, &cache, &|_| Ok(()))).unwrap();
    let changed = versioned(&url, "b.csv", b"old b");
    let fetched = block_on(net.download(&changed, &cache, &|_| Ok(()))).unwrap();
    assert_eq!(fetched.digest, crate::digest::sha256(b"old b"));
    assert_eq!(
        lines(&asked),
        [
            "GET /raw/a.csv?versionId=v1 HTTP/1.1",
            "GET /raw/a.csv HTTP/1.1",
            "GET /raw/b.csv HTTP/1.1",
            "GET /raw/b.csv?versionId=v1 HTTP/1.1",
        ]
    );
}

/// a slow flush after the last byte does not make the link look slow.
#[test]
fn the_transfer_time_ends_with_the_last_byte() {
    let started = Instant::now();
    let fetched = |arrived: Option<u64>| Fetched {
        digest: crate::digest::sha256(b"iris"),
        size: 57,
        moved: 57,
        kept: 0,
        name: None,
        origin: Origin::Network,
        version: None,
        began: None,
        arrived: arrived.map(|seconds| started + Duration::from_secs(seconds)),
        asked: Duration::ZERO,
    };
    let files = [fetched(Some(3)), fetched(Some(1)), fetched(None)];
    assert_eq!(
        Fetched::transfer(&files, started).arrived,
        Duration::from_secs(3)
    );
}

/// a person's answer does not make the link look slow. a batch ends with its latest download once
/// each leaves out its own wait, and the time until now keeps what the disk took after.
#[test]
fn the_transfer_time_leaves_out_the_wait_for_an_answer() {
    let started = Instant::now();
    let at = |seconds: u64| started + Duration::from_secs(seconds);
    let fetched = |arrived: u64, asked: u64| Fetched {
        digest: crate::digest::sha256(b"iris"),
        size: 57,
        moved: 57,
        kept: 0,
        name: None,
        origin: Origin::Network,
        version: None,
        began: None,
        arrived: Some(at(arrived)),
        asked: Duration::from_secs(asked),
    };
    let took = |files: &[Fetched]| {
        let took = Fetched::transfer_until(files, started, at(10));
        (took.arrived.as_secs(), took.all.as_secs())
    };
    // its last byte came 6 s in, after 4 s of waiting for the answer
    assert_eq!(took(&[fetched(6, 4)]), (2, 6));
    // the download that did not wait ends later than the one that did, once that one leaves its
    // wait out
    assert_eq!(took(&[fetched(6, 4), fetched(3, 0)]), (3, 7));
    // one that waited is still the last to end when its own time is the longest
    assert_eq!(took(&[fetched(9, 1), fetched(3, 0)]), (8, 9));
}

/// a link that answered with a git-lfs pointer is told what its source says to do, when it says,
/// and the error never repeats the link's query.
#[test]
fn a_git_lfs_pointer_names_the_link_that_serves_its_file() {
    let raw = "https://raw.githubusercontent.com/lab/scans/main/data/model.bin";
    let help = "git-lfs keeps that file apart from the repository: use https://media.githubusercontent.com/media/lab/scans/main/data/model.bin instead";
    let served = lfs_pointer(
        &Url::parse(&format!("{raw}?token=abc")).unwrap(),
        Some(help.to_owned()),
    );
    assert_eq!(served.kind, Kind::SourceInvalid);
    assert_eq!(served.help.as_deref(), Some(help));
    assert!(!format!("{served:?}").contains("abc"));
    let unknown = lfs_pointer(&Url::parse("https://example.org/model.bin").unwrap(), None);
    assert_eq!(
        unknown.help.as_deref(),
        Some(
            "git-lfs keeps that file apart from the repository: use the link its site gives to download the file itself"
        )
    );
}

/// a page came from its link with a `/` added only where the server sent the link on to that,
/// on the same host and port, over https where asked over http.
#[test]
fn a_link_is_slashed_only_where_its_server_adds_the_slash() {
    let url = |link| Url::parse(link).unwrap();
    for (asked, answered, slashed) in [
        (
            "http://lab.example/shards",
            "http://lab.example/shards/",
            true,
        ),
        (
            "http://lab.example/shards",
            "https://lab.example/shards/",
            true,
        ),
        (
            "https://lab.example/shards",
            "http://lab.example/shards/",
            false,
        ),
        (
            "http://lab.example/shards",
            "http://other.example/shards/",
            false,
        ),
        (
            "http://lab.example:8080/shards",
            "http://lab.example/shards/",
            false,
        ),
        (
            "http://lab.example/shards?page=2",
            "http://lab.example/shards/",
            false,
        ),
        (
            "http://lab.example/shards?page=2",
            "http://lab.example/shards/?page=2",
            true,
        ),
        (
            "http://lab.example/shards",
            "http://lab.example/shards/index.html",
            false,
        ),
        (
            "http://lab.example/shards",
            "http://lab.example/shards",
            false,
        ),
        (
            "http://lab.example/shards/",
            "http://lab.example/shards//",
            false,
        ),
        (
            "http://lab.example/shards",
            "http://lab.example/other/",
            false,
        ),
    ] {
        assert_eq!(
            super::slashed(&url(asked), &url(answered)),
            slashed,
            "{asked} answered from {answered}"
        );
    }
}
