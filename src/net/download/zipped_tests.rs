//! a file its server sends as a zip of only that file, as kaggle sends a large dataset file: the
//! file is taken out once the zip is in, through the archive limits, and checked as the file.

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::tests::{kept_whole, net, parts, pin, unrecorded_part};
use super::*;
use crate::archive::Limits;
use crate::net::scripted::{reply, serve};
use crate::stop::Stop;
use crate::test_support::block_on;

/// a csv of wine reviews, which deflates to about a third as kaggle's do.
fn csv() -> Vec<u8> {
    let mut csv = b"id,country,points,price\n".to_vec();
    for row in 0..3000_u64 {
        let country = ["Italy", "Portugal", "US", "Spain", "France"][(row % 5) as usize];
        let line = format!(
            "{row},{country},{},{}\n",
            80 + row * 7919 % 20,
            row * 104_729 % 997
        );
        csv.extend_from_slice(line.as_bytes());
    }
    csv
}

/// how a test zip is written.
#[derive(Clone, Copy, Default)]
struct Shape {
    /// zip64 sizes in both headers, as kaggle's zips have.
    large: bool,
    /// the sizes and the CRC after the bytes, in a data descriptor, as a zip written on the fly has.
    streamed: bool,
}

/// a zip of `members`, each deflated, written as `shape` says.
fn zip_of(members: &[(&str, &[u8])], shape: Shape) -> Vec<u8> {
    let options = ::zip::write::SimpleFileOptions::default()
        .compression_method(::zip::CompressionMethod::Deflated)
        .large_file(shape.large);
    if shape.streamed {
        let mut zip = ::zip::ZipWriter::new_stream(Vec::new());
        for (name, bytes) in members {
            zip.start_file(*name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        return zip.finish().unwrap().into_inner();
    }
    let mut zip = ::zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in members {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// a zip holding only `name`, as kaggle zips a large dataset file.
fn zipped(name: &str, bytes: &[u8]) -> Vec<u8> {
    zip_of(&[(name, bytes)], Shape::default())
}

/// a zip holding only `name`, its bytes stored as they are, so the zip is as long as they are.
pub(super) fn stored_zip(name: &str, bytes: &[u8]) -> Vec<u8> {
    let options = ::zip::write::SimpleFileOptions::default()
        .compression_method(::zip::CompressionMethod::Stored);
    let mut zip = ::zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file(name, options).unwrap();
    zip.write_all(bytes).unwrap();
    zip.finish().unwrap().into_inner()
}

/// a whole answer of `body` that names its version `etag`.
fn tagged(body: &[u8], etag: &str) -> Vec<u8> {
    reply("200 OK", &[("ETag", etag)], body)
}

/// an answer that states all of `body` and its version `etag`, then breaks after `sent` bytes.
fn cut(body: &[u8], sent: usize, etag: &str) -> Vec<u8> {
    let mut answer = format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\nETag: {etag}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    answer.extend_from_slice(&body[..sent]);
    answer
}

/// the part of `body` from `from` to its end, of the version `etag`.
fn rest(body: &[u8], from: usize, etag: &str) -> Vec<u8> {
    let range = format!("bytes {from}-{}/{}", body.len() - 1, body.len());
    reply(
        "206 Partial Content",
        &[("Content-Range", &range), ("ETag", etag)],
        &body[from..],
    )
}

/// a cache in a folder of its own, with a link to a server of `answers`.
struct Served {
    url: Url,
    asked: Arc<Mutex<Vec<String>>>,
    cache: Cache,
    folder: tempfile::TempDir,
}

fn served(answers: Vec<Vec<u8>>) -> Served {
    let (url, asked) = serve(answers);
    let url = url.join("download").unwrap();
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    Served {
        url,
        asked,
        cache,
        folder,
    }
}

impl Served {
    /// the download of the file at `path` in its dataset, which the server may send zipped.
    fn fetch(&self, path: &str, expect: Expect) -> Fetch {
        Fetch {
            expect,
            member: Some(path.to_owned()),
            ..Fetch::new(self.url.clone())
        }
    }

    fn download(&self, net: &Net, fetch: &Fetch) -> Result<Fetched, Error> {
        block_on(net.download(fetch, &self.cache, &|_| Ok(())))
    }

    /// the heads of the requests the server took.
    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    /// the bytes of every object the cache holds, by size.
    fn kept(&self) -> Vec<Vec<u8>> {
        let mut kept: Vec<Vec<u8>> = self
            .cache
            .objects()
            .iter()
            .map(|object| fs::read(self.cache.object_path(&object.digest)).unwrap())
            .collect();
        kept.sort_by_key(Vec::len);
        kept
    }

    /// the bytes and records of unfinished downloads left in the cache.
    fn partials(&self) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut folders = vec![self.cache.root().join("partial")];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if path
                    .extension()
                    .is_some_and(|extension| extension == "part" || extension == "json")
                {
                    found.push(path);
                }
            }
        }
        found
    }

    /// asserts the download left nothing: no object and no unfinished bytes.
    fn left_nothing(&self, case: &str) {
        assert!(self.kept().is_empty(), "{case}: an object was kept");
        self.left_no_partials(case);
    }

    /// asserts the cache holds `file` and nothing else, not even unfinished bytes.
    fn holds_only(&self, file: &[u8], case: &str) {
        assert_eq!(self.kept(), [file], "{case}");
        self.left_no_partials(case);
    }

    fn left_no_partials(&self, case: &str) {
        assert_eq!(self.partials(), Vec::<PathBuf>::new(), "{case}");
    }
}

/// a zip of the one file asked for is the file once taken out: the pin or the listed size checks
/// the file, the zip never takes a cache name, and the summary counts the zip's bytes as moved. a
/// file kaggle sends whole, as it sends a small one, is checked as it came.
#[test]
fn a_zip_of_the_file_asked_for_is_checked_once_taken_out() {
    let csv = csv();
    assert!(zipped("wine.csv", &csv).len() < csv.len() / 2);
    let listed = Expect {
        size: Some(csv.len() as u64),
        ..Expect::default()
    };
    // kaggle names the member by the file's name, so a file in a folder is found by it too
    for (path, member, expect) in [
        ("wine.csv", "wine.csv", pin(&csv)),
        ("wine.csv", "wine.csv", listed),
        ("reviews/wine.csv", "wine.csv", pin(&csv)),
        ("reviews/wine.csv", "reviews/wine.csv", pin(&csv)),
    ] {
        let zip = zipped(member, &csv);
        let served = served(vec![tagged(&zip, "\"z1\"")]);
        let fetched = served
            .download(&net(&served.url), &served.fetch(path, expect))
            .unwrap();
        assert_eq!(fetched.digest, crate::digest::sha256(&csv), "{path}");
        assert_eq!(fetched.size, csv.len() as u64);
        assert_eq!(fetched.moved, zip.len() as u64);
        assert_eq!(fetched.kept, 0);
        served.holds_only(&csv, path);
    }
    let served = served(vec![tagged(&csv, "\"w1\"")]);
    let fetched = served
        .download(&net(&served.url), &served.fetch("wine.csv", pin(&csv)))
        .unwrap();
    assert_eq!(fetched.digest, crate::digest::sha256(&csv));
}

/// the bytes of `zip` with the 4 at `at` set to `value`.
fn patched(zip: &[u8], at: usize, value: u32) -> Vec<u8> {
    let mut zip = zip.to_vec();
    zip[at..at + 4].copy_from_slice(&value.to_le_bytes());
    zip
}

/// where the central directory's record of a zip of one file starts.
fn central(zip: &[u8]) -> usize {
    zip.windows(4)
        .rposition(|window| window == b"PK\x01\x02")
        .unwrap()
}

/// a zip that holds another file, more than the file, a file damaged or larger than pinned, or
/// headers that disagree is refused, and nothing it held is kept, not even the zip.
#[test]
fn a_zip_that_is_not_the_file_asked_for_is_refused() {
    let csv = csv();
    let zip = zipped("wine.csv", &csv);
    let mut damaged = zip.clone();
    // a byte in the middle of the deflated bytes
    damaged[zip.len() / 3] ^= 0x55;
    let crc = u32::from_le_bytes(
        zip[central(&zip) + 16..central(&zip) + 20]
            .try_into()
            .unwrap(),
    );
    let larger = [csv.as_slice(), b"Spain,90,20\n"].concat();
    let listed = Expect {
        size: Some(csv.len() as u64),
        ..Expect::default()
    };
    for (case, answer, expect, kind) in [
        (
            "another file",
            zipped("other.csv", &csv),
            pin(&csv),
            Kind::IntegrityMismatch,
        ),
        (
            "two files",
            zip_of(&[("wine.csv", &csv), ("other.csv", b"x")], Shape::default()),
            pin(&csv),
            Kind::IntegrityMismatch,
        ),
        (
            "headers that disagree",
            patched(&zip, central(&zip) + 16, crc ^ 1),
            pin(&csv),
            Kind::SourceInvalid,
        ),
        ("damaged", damaged, pin(&csv), Kind::SourceInvalid),
        (
            "larger than pinned",
            zipped("wine.csv", &larger),
            pin(&csv),
            Kind::IntegrityMismatch,
        ),
        (
            "larger than listed",
            zipped("wine.csv", &larger),
            listed,
            Kind::IntegrityMismatch,
        ),
    ] {
        let served = served(vec![tagged(&answer, "\"z1\"")]);
        let error = served
            .download(&net(&served.url), &served.fetch("wine.csv", expect))
            .unwrap_err();
        assert_eq!(error.kind, kind, "{case}: {error:?}");
        served.left_nothing(case);
    }
}

/// a zip cut short goes on from the zip's own bytes, asked for as long as they are still the
/// version that came, and the file is taken out of the joined zip once it is whole.
#[test]
fn a_zip_cut_short_resumes_as_a_zip() {
    let csv = csv();
    let zip = zipped("wine.csv", &csv);
    let half = zip.len() / 2;
    let served = served(vec![cut(&zip, half, "\"z1\""), rest(&zip, half, "\"z1\"")]);
    let fetched = served
        .download(&net(&served.url), &served.fetch("wine.csv", pin(&csv)))
        .unwrap();
    assert_eq!(fetched.digest, crate::digest::sha256(&csv));
    let asked = served.asked();
    assert_eq!(asked.len(), 2);
    let resumed = asked[1].to_ascii_lowercase();
    assert!(
        resumed.contains(&format!("range: bytes={half}-")),
        "{resumed}"
    );
    assert!(resumed.contains("if-range: \"z1\""), "{resumed}");
    served.holds_only(&csv, "resumed");
}

/// a joined zip that does not take out, as when the rest came from other bytes the server calls
/// the same version, starts over once as one stream. a second zip that does not take out either
/// fails, and nothing of either is kept.
#[test]
fn a_zip_that_changes_on_resume_restarts_once_and_keeps_nothing() {
    let csv = csv();
    let zip = zipped("wine.csv", &csv);
    let half = zip.len() / 2;
    let mut other = zip.clone();
    // a byte of the deflated bytes past the half the first answer brought
    other[half + 16] ^= 0x55;
    for (last, works) in [(zip.clone(), true), (other.clone(), false)] {
        let served = served(vec![
            cut(&zip, half, "\"z1\""),
            rest(&other, half, "\"z1\""),
            tagged(&last, "\"z1\""),
        ]);
        let restarts = Mutex::new(Vec::new());
        let on = |event: Event| {
            if let Event::Restart(why) = event {
                restarts.lock().unwrap().push(why);
            }
            Ok(())
        };
        let fetch = served.fetch("wine.csv", pin(&csv));
        let fetched = block_on(net(&served.url).download(&fetch, &served.cache, &on));
        assert_eq!(*restarts.lock().unwrap(), [Restart::Mismatched]);
        let asked = served.asked();
        assert_eq!(asked.len(), 3);
        assert!(
            !asked[2].to_ascii_lowercase().contains("range:"),
            "{asked:?}"
        );
        if works {
            assert_eq!(fetched.unwrap().digest, crate::digest::sha256(&csv));
            served.holds_only(&csv, "started over");
        } else {
            assert_eq!(fetched.unwrap_err().kind, Kind::SourceInvalid);
            served.left_nothing("a second damaged zip");
        }
    }
}

/// the archive limits the settings give bound what a zip may unpack to, whatever size its listing
/// states, and a zip past them is refused with nothing kept.
#[test]
fn a_zip_over_the_archive_limits_is_refused() {
    let csv = csv();
    let zeros = vec![0; 8 << 20];
    let small = Limits {
        bytes: 1000,
        ..Limits::default()
    };
    let steep = Limits {
        ratio: 100,
        ..Limits::default()
    };
    for (case, bytes, limits, variable) in [
        ("size", &csv, small, "FETCHLOOM_ARCHIVE_SIZE"),
        ("ratio", &zeros, steep, "FETCHLOOM_ARCHIVE_RATIO"),
    ] {
        let served = served(vec![tagged(&zipped("wine.csv", bytes), "\"z1\"")]);
        let net = net(&served.url).with_archive_limits(limits);
        let error = served
            .download(&net, &served.fetch("wine.csv", pin(bytes)))
            .unwrap_err();
        assert_eq!(error.kind, Kind::SourceInvalid, "{case}: {error:?}");
        assert!(format!("{error:?}").contains(variable), "{case}: {error:?}");
        served.left_nothing(case);
    }
}

/// what a file of `bytes` takes on a disk of 4 KiB blocks.
fn blocks(bytes: usize) -> u64 {
    (bytes as u64).div_ceil(4096) * 4096
}

/// the file and the zip it comes out of are both on the disk until the zip goes. a room measured
/// as the file starts coming out already leaves the zip out, so the file alone must fit in it; a
/// room another unpack measured before the zip came must hold both. a zip that would take more is
/// refused with nothing kept.
#[test]
fn a_zip_with_no_room_left_is_refused() {
    let csv = csv();
    let zip = zipped("wine.csv", &csv);
    for (free, measured_before, fits) in [
        (blocks(csv.len()) - 4096, false, false),
        (blocks(csv.len()), false, true),
        (blocks(csv.len()), true, false),
        (blocks(csv.len()) + blocks(zip.len()), true, true),
    ] {
        let mut served = served(vec![tagged(&zip, "\"z1\"")]);
        served.cache = served.cache.clone().with_free_room(free);
        let before = measured_before.then(|| served.cache.share_room());
        let fetched = served.download(&net(&served.url), &served.fetch("wine.csv", pin(&csv)));
        drop(before);
        let case = format!("{free} free, measured before: {measured_before}");
        if fits {
            assert_eq!(
                fetched.unwrap().digest,
                crate::digest::sha256(&csv),
                "{case}"
            );
        } else {
            let error = fetched.unwrap_err();
            assert_eq!(error.kind, Kind::LocalIo, "{case}: {error:?}");
            assert!(error.message.contains("had free"), "{case}: {error:?}");
            served.left_nothing(&case);
        }
    }
}

/// a stop asked while the file is taken out stops it there, with no file kept. the zip stays, so
/// the next run takes the file out of it again from its start, asking the server nothing.
#[test]
fn a_zip_extraction_stops_when_cancelled() {
    let csv = csv();
    let zip = zipped("wine.csv", &csv);
    let served = served(vec![tagged(&zip, "\"z1\"")]);
    let stop = Arc::new(Stop::default());
    let mut stopping = net(&served.url);
    stopping.stop = Arc::clone(&stop);
    let on = |event: Event| {
        if matches!(event, Event::Arrived) {
            stop.ask();
        }
        Ok(())
    };
    let fetch = served.fetch("wine.csv", pin(&csv));
    let error = block_on(stopping.download(&fetch, &served.cache, &on)).unwrap_err();
    assert_eq!(error.kind, Kind::Interrupted, "{error:?}");
    assert!(served.kept().is_empty(), "no file is kept");
    assert!(
        !served.partials().is_empty(),
        "the zip stays for the next run"
    );
    let fetched = served.download(&net(&served.url), &fetch).unwrap();
    assert_eq!(fetched.digest, crate::digest::sha256(&csv));
    assert_eq!((fetched.moved, fetched.kept), (0, zip.len() as u64));
    assert_eq!(served.asked().len(), 1);
    served.left_no_partials("taken out again");
}

/// a zip written on the fly gives the file's sizes and CRC only after its bytes, which the
/// central directory then states too, so the file is taken out once the zip is whole.
#[test]
fn a_zip_with_a_data_descriptor_is_taken_out_after() {
    let csv = csv();
    let zip = zip_of(
        &[("wine.csv", &csv)],
        Shape {
            streamed: true,
            ..Shape::default()
        },
    );
    assert_eq!(zip[6] & 0b1000, 0b1000, "the local header defers the sizes");
    let served = served(vec![tagged(&zip, "\"z1\"")]);
    let fetched = served
        .download(&net(&served.url), &served.fetch("wine.csv", pin(&csv)))
        .unwrap();
    assert_eq!(fetched.digest, crate::digest::sha256(&csv));
    served.holds_only(&csv, "taken out");
}

/// kaggle's zips give the file's sizes in zip64 fields, as a file past 4 GiB needs.
#[test]
fn a_zip64_member_is_taken_out() {
    let csv = csv();
    let zip = zip_of(
        &[("wine.csv", &csv)],
        Shape {
            large: true,
            ..Shape::default()
        },
    );
    assert_eq!(
        zip[18..26],
        [0xff; 8],
        "the local header's sizes are in zip64 fields"
    );
    let served = served(vec![tagged(&zip, "\"z1\"")]);
    let fetched = served
        .download(&net(&served.url), &served.fetch("wine.csv", pin(&csv)))
        .unwrap();
    assert_eq!(fetched.digest, crate::digest::sha256(&csv));
    served.holds_only(&csv, "taken out");
}

/// a dataset file that is itself a zip comes whole and stays whole, even a zip of only a file of
/// its own name, once the pin or the listed size says the zip is the file.
#[test]
fn a_real_zip_file_sent_whole_is_kept_whole() {
    let two = zip_of(&[("a.csv", b"a"), ("b.csv", b"b")], Shape::default());
    let itself = zipped("data.zip", b"an older copy");
    let listed = |bytes: &[u8]| Expect {
        size: Some(bytes.len() as u64),
        ..Expect::default()
    };
    for (case, zip, expect) in [
        ("pinned", &two, pin(&two)),
        ("listed", &two, listed(&two)),
        ("of itself", &itself, pin(&itself)),
    ] {
        let served = served(vec![tagged(zip, "\"z1\"")]);
        let fetched = served
            .download(&net(&served.url), &served.fetch("data.zip", expect))
            .unwrap();
        assert_eq!(fetched.digest, crate::digest::sha256(zip), "{case}");
        served.holds_only(zip, case);
    }
}

/// a check of where a file can be had asks for the file as it is, since a zip of it would state
/// the zip's size, not the one data.lock pins.
#[test]
fn a_file_its_server_may_zip_is_checked_as_it_is() {
    let csv = csv();
    let zip = zipped("wine.csv", &csv);
    let (csv_len, zip_len) = (csv.len(), zip.len());
    let (base, _) = crate::net::scripted::route(move |target| {
        let total = if target.contains("raw=true") {
            csv_len
        } else {
            zip_len
        };
        let range = format!("bytes 0-0/{total}");
        reply("206 Partial Content", &[("Content-Range", &range)], b"P")
    });
    let url = base.join("download/wine.csv?raw=true").unwrap();
    let fetch = Fetch {
        from: base.join("download/wine.csv").unwrap(),
        member: Some("wine.csv".to_owned()),
        ..Fetch::new(url.clone())
    };
    let probed = block_on(net(&url).probe(&fetch)).unwrap();
    assert!(
        matches!(probed, Probed::File { total: Some(total), .. } if total == csv_len as u64),
        "{probed:?}"
    );
}

/// bytes kept with no version their server named, or kept by a fetchloom that asked for the file
/// whole, are no part of the zip: the download asks for the zip from its first byte, or the
/// server's answer to the old version starts it over. an older fetchloom's whole file still checks
/// against the pin, so it needs no request.
#[test]
fn a_part_kept_with_no_version_or_of_the_file_whole_starts_over() {
    let csv = csv();
    let zip = zipped("wine.csv", &csv);
    let half = csv.len() / 2;
    let pinned = crate::digest::sha256(&csv);
    for (case, length, sealed) in [
        ("no version", None, false),
        ("older", Some(csv.len() as u64), false),
    ] {
        let served = served(vec![tagged(&zip, "\"z1\""), rest(&zip, 10, "\"z1\"")]);
        if length.is_some() {
            kept_whole(
                &served.cache,
                &served.url,
                Some(&pinned),
                &csv[..half],
                length,
                sealed,
            );
        } else {
            unrecorded_part(
                &served.cache,
                &served.url,
                Some(&pinned),
                &csv[..half],
                sealed,
            );
        }
        let restarts = Mutex::new(0);
        let on = |event: Event| {
            if matches!(event, Event::Restart(Restart::Mismatched)) {
                *restarts.lock().unwrap() += 1;
            }
            Ok(())
        };
        let fetch = served.fetch("wine.csv", pin(&csv));
        let fetched = block_on(net(&served.url).download(&fetch, &served.cache, &on)).unwrap();
        assert_eq!(fetched.digest, pinned, "{case}");
        let asked = served.asked();
        assert_eq!(asked.len(), 1, "{case}: {asked:?}");
        let first = asked[0].to_ascii_lowercase();
        assert_eq!(
            first.contains("range:"),
            length.is_some(),
            "{case}: {first}"
        );
        assert_eq!(*restarts.lock().unwrap(), 0, "{case}");
    }
    // a part too small for a record names no version, so this one is larger
    let large = csv.repeat(32);
    let served = served(Vec::new());
    let pinned = crate::digest::sha256(&large);
    kept_whole(
        &served.cache,
        &served.url,
        Some(&pinned),
        &large,
        Some(large.len() as u64),
        false,
    );
    let fetched = served
        .download(&net(&served.url), &served.fetch("wine.csv", pin(&large)))
        .unwrap();
    assert_eq!(fetched.digest, pinned);
    assert_eq!(served.asked(), Vec::<String>::new());
}

/// a zip small enough to be read whole in memory takes the one step a small body takes, opening
/// no partial file until all of it came, and the file is still taken out of it.
#[test]
fn a_small_zipped_file_takes_the_one_hop_path_and_is_still_taken_out() {
    let csv = csv();
    let zip = zipped("wine.csv", &csv);
    assert!(zip.len() as u64 <= super::SMALL_BODY);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!(
        "http://{}/download",
        listener.local_addr().unwrap()
    ))
    .unwrap();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let answer = tagged(&zip, "\"z1\"");
    let (first, rest) = answer.split_at(answer.len() - zip.len() / 2);
    let (first, rest) = (first.to_vec(), rest.to_vec());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        crate::net::scripted::head(&mut stream);
        stream.write_all(&first).unwrap();
        stream.flush().unwrap();
        released.recv().unwrap();
        stream.write_all(&rest).unwrap();
    });
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(folder.path().join("cache")).unwrap();
    let fetch = Fetch {
        expect: pin(&csv),
        member: Some("wine.csv".to_owned()),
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
    assert_eq!(
        *parts_while_reading.lock().unwrap(),
        Some(0),
        "the one step"
    );
    assert_eq!(fetched.digest, crate::digest::sha256(&csv));
    assert_eq!(fetched.moved, zip.len() as u64);
    let kept: Vec<_> = cache.objects().iter().map(|object| object.digest).collect();
    assert_eq!(
        kept,
        [crate::digest::sha256(&csv)],
        "the file alone, not the zip"
    );
    assert_eq!(parts(folder.path()), 0);
}

/// every file under `folder` that is not below the cache's root.
fn outside_the_cache(folder: &std::path::Path, cache: &std::path::Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if !path.starts_with(cache) {
                found.push(path);
            }
        }
    }
    found
}

/// a zip that is damaged in a way a reader of its records finds is refused as the data site's
/// fault, not the cache's disk, and nothing it held is kept or written outside the cache. a
/// name that climbs out of its folder is no more than a name.
#[test]
fn a_crafted_zip_is_refused_as_the_sites_fault_with_nothing_kept() {
    use crate::archive::crafted::{Sizes, Zip};
    let csv = csv();
    let mut far = Zip::of("wine.csv", &csv).wide();
    far.end64_at = Some((1 << 63) + 1);
    let mut streamed = Zip::of("wine.csv", &csv).wide().streamed();
    streamed.central_sizes = Sizes::Wide {
        size: csv.len() as u64,
        compressed: (1 << 63) + 1,
    };
    let climbing = Zip::of("../../wine.csv", &csv);
    for (case, zip, path) in [
        ("a locator past any file", far, "wine.csv"),
        ("packed bytes past any file", streamed, "wine.csv"),
        ("a climbing name", climbing.clone(), "wine.csv"),
        ("a climbing name asked for", climbing, "../../wine.csv"),
    ] {
        let zip = zip.bytes();
        let served = served(vec![tagged(&zip, "\"z1\""), tagged(&zip, "\"z1\"")]);
        let fetched = served.download(&net(&served.url), &served.fetch(path, pin(&csv)));
        let outside = outside_the_cache(served.folder.path(), served.cache.root());
        assert_eq!(outside, Vec::<PathBuf>::new(), "{case}");
        if path.starts_with("..") {
            assert_eq!(
                fetched.unwrap().digest,
                crate::digest::sha256(&csv),
                "{case}"
            );
            served.holds_only(&csv, case);
            continue;
        }
        let error = fetched.unwrap_err();
        assert_ne!(error.kind, Kind::LocalIo, "{case}: {error:?}");
        assert!(!error.message.contains("in the cache"), "{case}: {error:?}");
        served.left_nothing(case);
    }
}

/// the name a server gives the zip, as `wine.csv.zip`, is the zip's, not the file's taken out of
/// it, so the file keeps the name its dataset gives it, and no progress line names the zip.
#[test]
fn a_zip_named_by_its_server_does_not_name_the_file_taken_out() {
    let csv = csv();
    let zip = zipped("wine.csv", &csv);
    let answer = reply(
        "200 OK",
        &[
            ("ETag", "\"z1\""),
            (
                "Content-Disposition",
                "attachment; filename=\"wine.csv.zip\"",
            ),
        ],
        &zip,
    );
    let served = served(vec![answer]);
    let named = Mutex::new(Vec::new());
    let on = |event: Event| {
        if let Event::Named(name) = event {
            named.lock().unwrap().push(name);
        }
        Ok(())
    };
    let fetch = served.fetch("reviews/wine.csv", pin(&csv));
    let fetched = block_on(net(&served.url).download(&fetch, &served.cache, &on)).unwrap();
    assert_eq!(fetched.digest, crate::digest::sha256(&csv));
    assert!(
        fetched
            .name
            .as_deref()
            .is_none_or(|name| name == "wine.csv"),
        "{:?}",
        fetched.name
    );
    assert!(
        named.lock().unwrap().iter().all(|name| name == "wine.csv"),
        "{:?}",
        named.lock().unwrap()
    );
}

/// an answer longer than any zip of the file could be is refused, and the refusal names the
/// file's pinned size and the zip, not the bound fetchloom allows a zip, which is neither.
#[test]
fn a_zip_too_long_for_the_file_names_the_pinned_size() {
    let csv = csv();
    let most = csv.len() as u64 + csv.len() as u64 / 1024 + (256 << 10);
    let long = vec![b'x'; usize::try_from(most).unwrap() + 1];
    let served = served(vec![tagged(&long, "\"z1\"")]);
    let error = served
        .download(&net(&served.url), &served.fetch("wine.csv", pin(&csv)))
        .unwrap_err();
    assert_eq!(error.kind, Kind::IntegrityMismatch, "{error:?}");
    let told = format!("{} {}", error.message, error.details.join(" "));
    assert!(!told.contains(&most.to_string()), "{told}");
    assert!(told.contains(&csv.len().to_string()), "{told}");
    served.left_nothing("too long");
}
