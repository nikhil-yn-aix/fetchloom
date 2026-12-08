//! resuming a download, what an earlier run left behind, and one process per download.

use super::super::tests::{cache, fat};
use super::*;
use crate::test_support::{hardlinks, owned, seal, store};
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom};

#[test]
fn a_saved_partial_resumes_and_hashes_the_whole_file() {
    let (_dir, cache) = cache();
    let url = "https://example.org/big";
    let validators = Validators {
        etag: Some("\"v1\"".to_owned()),
        last_modified: None,
        ..Validators::default()
    };
    let partial = owned(&cache, url);
    let mut writer = partial
        .writer(0, Some(6), validators.clone(), true, false)
        .unwrap();
    writer.write_all(b"abc").unwrap();
    writer.save().unwrap();
    // bytes written after the last save are lost on a crash, so the record must win
    writer.write_all(b"XYZ").unwrap();
    drop(writer);
    let (received, seen) = partial.resumable().unwrap();
    assert_eq!(received, 3);
    assert_eq!(seen, validators);

    let mut resumed = partial
        .writer(received, Some(6), seen, true, false)
        .unwrap();
    assert_eq!(resumed.written(), 3);
    resumed.write_all(b"def").unwrap();
    let stored = resumed.finish().unwrap();
    assert_eq!(
        fs::read(cache.object_path(&stored.digest)).unwrap(),
        b"abcdef"
    );
    assert_eq!(stored.size, 6);
    assert_eq!(
        stored.md5.map(|md5| md5.hex()).as_deref(),
        Some("e80b5017098950fc58aad83c8c14978e"),
        "md5 covers the resumed prefix too"
    );
    assert!(
        partial.resumable().is_none(),
        "a finished download leaves nothing to resume"
    );
}

/// bytes a mirror or a dead link sent of a pinned file are the same file's from any link, so
/// another link goes on from them. it does so without the first server's version, which it never
/// stated. an unpinned download of another link starts over.
#[test]
fn another_link_to_a_pinned_file_goes_on_from_its_bytes() {
    let (_dir, cache) = cache();
    let pinned = crate::digest::sha256(b"abcdef");
    let owned_pinned = |url: &str| match cache.claim_pinned(url, Some(&pinned)).unwrap() {
        Claim::Owned(partial) => partial,
        Claim::Busy => panic!("nothing else holds {url}"),
    };
    let mirror = owned_pinned("https://mirror.example.org/objects/ab/cdef");
    let validators = Validators {
        etag: Some("\"mirror\"".to_owned()),
        ..Validators::default()
    };
    let mut writer = mirror.writer(0, Some(6), validators, true, false).unwrap();
    writer.write_all(b"abc").unwrap();
    writer.save().unwrap();
    drop(writer);
    drop(mirror);
    let source = owned_pinned("https://data.example.org/big");
    assert_eq!(source.resumable(), Some((3, Validators::default())));
    let mut resumed = source
        .writer(3, Some(6), Validators::default(), true, false)
        .unwrap();
    resumed.write_all(b"def").unwrap();
    assert_eq!(resumed.finish().unwrap().digest, pinned);
    let unpinned = owned(&cache, "https://data.example.org/other");
    assert_eq!(unpinned.resumable(), None);
}

#[test]
fn bytes_that_differ_from_their_record_are_never_continued() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/big");
    let mut writer = partial
        .writer(0, Some(6), Validators::default(), false, false)
        .unwrap();
    writer.write_all(b"abc").unwrap();
    writer.save().unwrap();
    drop(writer);
    // a power cut can keep the record and lose the bytes it counts
    fs::write(&partial.bytes, b"\0\0\0").unwrap();
    let (received, validators) = partial.resumable().unwrap();
    let Err(error) = partial.writer(received, Some(6), validators, false, false) else {
        panic!("zeros were continued as if they were abc");
    };
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
}

#[test]
fn a_sealed_download_is_dropped_and_its_object_stays_read_only() {
    let (dir, cache) = cache();
    // FAT32 and exFAT cannot hardlink, so there a sealed download is never a second name of its
    // object, and a_sealed_download_is_dropped_on_fat covers them
    if !hardlinks(dir.path()) {
        return crate::test_skips::skip("hardlinks", "this disk makes no hardlinks");
    }
    let url = "https://example.org/sealed";
    let object = store(&cache, b"abc");
    let partial = owned(&cache, url);
    let mut writer = partial
        .writer(0, Some(3), Validators::default(), false, false)
        .unwrap();
    writer.write_all(b"abc").unwrap();
    writer.save().unwrap();
    drop(writer);
    // a run that died while publishing leaves its record and, sealed, a second name of the
    // object it was publishing
    fs::remove_file(&partial.bytes).unwrap();
    fs::hard_link(cache.object_path(&object.digest), &partial.bytes).unwrap();
    assert!(partial.resumable().is_none());
    let mut writer = partial
        .writer(0, None, Validators::default(), false, false)
        .unwrap();
    writer.write_all(b"xyz").unwrap();
    assert_eq!(
        fs::read(cache.object_path(&writer.finish().unwrap().digest)).unwrap(),
        b"xyz"
    );
    assert_eq!(fs::read(cache.object_path(&object.digest)).unwrap(), b"abc");
    assert!(
        fs::metadata(cache.object_path(&object.digest))
            .unwrap()
            .permissions()
            .readonly()
    );
}

#[test]
fn a_sealed_download_is_dropped_on_fat() {
    let (_dir, cache) = fat();
    let url = "https://example.org/sealed";
    let partial = owned(&cache, url);
    let mut writer = partial
        .writer(0, Some(3), Validators::default(), false, false)
        .unwrap();
    writer.write_all(b"abc").unwrap();
    writer.save().unwrap();
    drop(writer);
    // a run that died while publishing leaves its record and the bytes it sealed
    seal(&partial.bytes);
    assert!(partial.resumable().is_none());
    let mut writer = partial
        .writer(0, None, Validators::default(), false, false)
        .unwrap();
    writer.write_all(b"xyz").unwrap();
    assert_eq!(
        fs::read(cache.object_path(&writer.finish().unwrap().digest)).unwrap(),
        b"xyz"
    );
}

#[test]
fn a_download_belongs_to_one_process_at_a_time() {
    let (_dir, cache) = cache();
    let url = "https://example.org/shared";
    let first = owned(&cache, url);
    assert!(matches!(cache.claim(url).unwrap(), Claim::Busy));
    assert!(matches!(
        cache.claim("https://example.org/other").unwrap(),
        Claim::Owned(_)
    ));
    let held = Arc::downgrade(first.lock.as_ref().unwrap());
    drop(first);
    assert!(held.upgrade().is_none());
}

#[test]
fn a_writer_keeps_its_download_claimed_until_it_stops() {
    let (_dir, cache) = cache();
    let url = "https://example.org/held";
    let partial = owned(&cache, url);
    let writer = partial
        .writer(0, None, Validators::default(), false, false)
        .unwrap();
    let held = Arc::downgrade(partial.lock.as_ref().unwrap());
    // a stopped run drops its claim while a writer thread may still be writing
    drop(partial);
    assert!(matches!(cache.claim(url).unwrap(), Claim::Busy));
    drop(writer);
    assert!(held.upgrade().is_none());
}

#[test]
fn a_published_object_can_be_read_while_its_download_is_still_claimed() {
    let (_dir, cache) = cache();
    let url = "https://example.org/a";
    let partial = owned(&cache, url);
    let mut writer = partial
        .writer(0, None, Validators::default(), false, false)
        .unwrap();
    writer.write_all(b"abc").unwrap();
    let stored = writer.finish().unwrap();
    assert_eq!(fs::read(cache.object_path(&stored.digest)).unwrap(), b"abc");
    drop(partial);
    assert_eq!(store(&cache, b"abc").digest, stored.digest);
}

/// a stopped download keeps its lock file beside its bytes, where gc finds them, and once a later
/// run finishes it, nothing of it stays in `partial/`.
#[test]
fn a_finished_download_leaves_no_lock_file() {
    let (_dir, cache) = cache();
    let url = "https://example.org/resumed";
    let partial = owned(&cache, url);
    let lock = partial.bytes.with_extension("lock");
    let mut writer = partial
        .writer(0, Some(6), Validators::default(), false, false)
        .unwrap();
    writer.write_all(b"abc").unwrap();
    writer.save().unwrap();
    drop(writer);
    drop(partial);
    assert!(lock.is_file(), "a stopped download keeps its lock");
    let partial = owned(&cache, url);
    let (received, validators) = partial.resumable().unwrap();
    let mut writer = partial
        .writer(received, Some(6), validators, false, false)
        .unwrap();
    writer.write_all(b"def").unwrap();
    writer.finish().unwrap();
    assert!(lock.is_file(), "a download still claimed keeps its lock");
    drop(partial);
    let left: Vec<_> = fs::read_dir(lock.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(left.is_empty(), "{left:?}");
    let again = owned(&cache, url);
    assert!(lock.is_file(), "the next claim makes the lock file again");
    drop(again);
}

/// the run that finishes a download removes the lock file only while the name is still its own:
/// once another run holds a new file under that name, the name stays with it.
#[test]
fn a_finished_download_leaves_a_lock_file_another_run_holds() {
    let (_dir, cache) = cache();
    let url = "https://example.org/raced";
    let first = owned(&cache, url);
    let lock = first.bytes.with_extension("lock");
    let mut writer = first
        .writer(0, Some(3), Validators::default(), false, false)
        .unwrap();
    writer.write_all(b"abc").unwrap();
    writer.finish().unwrap();
    fs::remove_file(&lock).unwrap();
    // fat and exfat on windows keep a removed file's name until its last handle closes
    if lock.exists() {
        return crate::test_skips::skip(
            "freed-names",
            "this disk keeps a removed file's name while it is open",
        );
    }
    let second = owned(&cache, url);
    drop(first);
    assert!(lock.is_file());
    assert!(matches!(cache.claim(url).unwrap(), Claim::Busy));
    drop(second);
}

/// a lock file that lost its name to another run's new file is nobody's, and the name stays with
/// that run.
#[test]
fn a_sweep_takes_only_a_lock_file_nobody_holds_under_its_own_name() {
    let (_dir, cache) = cache();
    let url = "https://example.org/swept";
    let first = owned(&cache, url);
    let lock = first.bytes.with_extension("lock");
    let opened = || open_unfollowed(&lock, false).unwrap();
    assert!(unheld(&lock, opened()).is_none(), "a download holds it");
    drop(first);
    fs::write(&lock, b"").unwrap();
    assert!(unheld(&lock, opened()).is_some(), "a killed run left it");
    let held = owned(&cache, url);
    let stale = opened();
    drop(held);
    // fat and exfat on windows keep a removed file's name until its last handle closes
    if lock.exists() {
        return crate::test_skips::skip(
            "freed-names",
            "this disk keeps a removed file's name while it is open",
        );
    }
    let second = owned(&cache, url);
    assert!(unheld(&lock, stale).is_none(), "the name moved on");
    drop(second);
}

/// a writer for a 12 byte file, for streams that each write their own part of it.
fn split_writer(partial: &Partial) -> PartialWriter {
    partial
        .writer(0, Some(12), Validators::default(), true, true)
        .unwrap()
}

#[test]
fn bytes_written_out_of_order_hash_as_the_whole_file() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/split");
    let mut writer = split_writer(&partial);
    writer.write_at(8, b"ijkl").unwrap();
    writer.write_at(4, b"efgh").unwrap();
    assert_eq!(
        writer.written(),
        0,
        "nothing is hashed before the first byte"
    );
    writer.write_at(0, b"abcd").unwrap();
    assert_eq!(writer.written(), 12);
    assert_eq!(
        writer.read_back(),
        8,
        "the prefix reads back what other streams wrote"
    );
    let stored = writer.finish().unwrap();
    assert_eq!(stored.digest, crate::digest::sha256(b"abcdefghijkl"));
    assert_eq!(
        stored.md5.map(|md5| md5.hex()).as_deref(),
        Some("9fc9d606912030dca86582ed62595cf7")
    );
    assert_eq!(
        fs::read(cache.object_path(&stored.digest)).unwrap(),
        b"abcdefghijkl"
    );
}

#[test]
fn a_single_stream_reads_nothing_back() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/one");
    let mut writer = split_writer(&partial);
    writer.write_all(b"abcdef").unwrap();
    writer.write_all(b"ghijkl").unwrap();
    assert_eq!(writer.read_back(), 0);
    assert_eq!(
        writer.finish().unwrap().digest,
        crate::digest::sha256(b"abcdefghijkl")
    );
}

#[test]
fn a_stream_the_prefix_reaches_is_hashed_as_it_writes() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/caught");
    let mut writer = split_writer(&partial);
    writer.write_at(4, b"ef").unwrap();
    writer.write_at(0, b"abcd").unwrap();
    assert_eq!(writer.read_back(), 2);
    writer.write_at(6, b"ghijkl").unwrap();
    assert_eq!(writer.read_back(), 2, "bytes at the prefix need no read");
    assert_eq!(
        writer.finish().unwrap().digest,
        crate::digest::sha256(b"abcdefghijkl")
    );
}

/// writes `abc` at the start and `ghi` in the middle of a 12 byte file, saves, and stops.
fn two_parts(partial: &Partial) {
    let mut writer = split_writer(partial);
    writer.write_at(0, b"abc").unwrap();
    writer.write_at(6, b"ghi").unwrap();
    writer.save().unwrap();
}

#[test]
fn a_resume_keeps_the_ranges_other_streams_finished() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/parts");
    two_parts(&partial);
    let (received, seen) = partial.resumable().unwrap();
    assert_eq!(received, 3, "the prefix is what a plain resume continues");
    let mut resumed = partial
        .writer(received, Some(12), seen, true, true)
        .unwrap();
    assert_eq!(resumed.gaps(12), [(3, 6), (9, 12)]);
    assert_eq!(resumed.kept(), 3);
    resumed.write_at(9, b"jkl").unwrap();
    resumed.write_at(3, b"def").unwrap();
    let stored = resumed.finish().unwrap();
    assert_eq!(
        fs::read(cache.object_path(&stored.digest)).unwrap(),
        b"abcdefghijkl"
    );
}

#[test]
fn a_kept_range_whose_bytes_changed_is_fetched_again() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/changed");
    two_parts(&partial);
    // a power cut can keep the record and lose the bytes it counts
    let mut file = OpenOptions::new().write(true).open(&partial.bytes).unwrap();
    file.seek(SeekFrom::Start(6)).unwrap();
    file.write_all(b"\0\0\0").unwrap();
    drop(file);
    let (received, seen) = partial.resumable().unwrap();
    let resumed = partial
        .writer(received, Some(12), seen, true, true)
        .unwrap();
    assert_eq!(resumed.gaps(12), [(3, 12)]);
}

#[test]
fn a_writer_that_keeps_no_ranges_cuts_them() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/single");
    two_parts(&partial);
    let (received, seen) = partial.resumable().unwrap();
    let mut resumed = partial
        .writer(received, Some(12), seen, true, false)
        .unwrap();
    assert_eq!(resumed.gaps(12), [(3, 12)]);
    assert_eq!(fs::metadata(&partial.bytes).unwrap().len(), 3);
    resumed.write_all(b"defghijkl").unwrap();
    let stored = resumed.finish().unwrap();
    assert_eq!(
        fs::read(cache.object_path(&stored.digest)).unwrap(),
        b"abcdefghijkl"
    );
}

/// a part no record names goes on from its end, so a stream that writes past the prefix records
/// the prefix first: a run killed then leaves no gap a later run would take for kept bytes.
#[test]
fn a_part_records_its_prefix_before_a_byte_past_it() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/ahead");
    let mut writer = split_writer(&partial);
    writer.write_at(0, b"abc").unwrap();
    writer.write_at(6, b"ghi").unwrap();
    drop(writer);
    let record = partial
        .recorded()
        .expect("a part holding a gap has a record");
    assert_eq!((record.received, record.ranges.len()), (3, 0));
    assert_eq!(partial.unrecorded(), None);
    assert_eq!(fs::read(&partial.bytes).unwrap(), b"abc\0\0\0ghi");
}

#[test]
fn a_download_with_gaps_is_never_published() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/gaps");
    let mut writer = split_writer(&partial);
    writer.write_at(0, b"abc").unwrap();
    writer.write_at(6, b"ghi").unwrap();
    let error = writer.finish().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(cache.objects().is_empty());
}

#[test]
fn pipelined_checkpoints_hash_exactly_the_received_prefix() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/checkpoints");
    let mut writer = partial
        .writer(0, None, Validators::default(), false, false)
        .unwrap();
    let mut expected = Vec::new();
    for index in 0u8..48 {
        let chunk = Bytes::from(vec![index; 96 * 1024 + usize::from(index)]);
        writer.write_chunk(writer.written(), &chunk).unwrap();
        expected.extend_from_slice(&chunk);
        if index % 7 == 0 {
            writer.save().unwrap();
            let record = partial.recorded().unwrap();
            assert_eq!(record.received, u64::try_from(expected.len()).unwrap());
            let received = usize::try_from(record.received).unwrap();
            let on_disk = fs::read(&partial.bytes).unwrap();
            assert_eq!(record.sha256, digest::sha256(&on_disk[..received]));
            assert_eq!(record.sha256, digest::sha256(&expected));
            assert!(record.ranges.is_empty());
        }
    }
    assert_eq!(writer.finish().unwrap().digest, digest::sha256(&expected));
}

#[test]
fn pipelined_chunks_resume_with_sha256_and_md5() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/pipelined-resume");
    let mut writer = partial
        .writer(0, None, Validators::default(), true, false)
        .unwrap();
    let first = Bytes::from(vec![b'a'; 128 * 1024]);
    let last = Bytes::from(vec![b'b'; 128 * 1024]);
    let mut expected = Vec::new();
    for _ in 0..40 {
        writer.write_chunk(writer.written(), &first).unwrap();
        expected.extend_from_slice(&first);
    }
    writer.save().unwrap();
    writer.write_chunk(writer.written(), &last).unwrap();
    writer.flush().unwrap();
    drop(writer);

    let (received, validators) = partial.resumable().unwrap();
    assert_eq!(received, u64::try_from(expected.len()).unwrap());
    let mut writer = partial
        .writer(received, None, validators, true, false)
        .unwrap();
    for _ in 0..40 {
        writer.write_chunk(writer.written(), &last).unwrap();
        expected.extend_from_slice(&last);
    }
    let mut hashes = Hasher::with_md5();
    hashes.update(&expected);
    let stored = writer.finish().unwrap();
    assert_eq!((stored.digest, stored.md5), hashes.finish());
    assert_eq!(
        fs::read(cache.object_path(&stored.digest)).unwrap(),
        expected
    );
}

#[test]
fn a_split_checkpoint_waits_for_read_back_hashing() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/pipelined-split");
    let mut writer = split_writer(&partial);
    writer.write_chunk(8, &Bytes::from_static(b"ijkl")).unwrap();
    writer.write_chunk(4, &Bytes::from_static(b"efgh")).unwrap();
    writer.save().unwrap();
    let record = partial.recorded().unwrap();
    assert_eq!(record.received, 0);
    assert_eq!(record.sha256, digest::sha256(b""));
    assert_eq!(record.ranges.len(), 2);
    writer.write_chunk(0, &Bytes::from_static(b"abcd")).unwrap();
    writer.save().unwrap();
    let record = partial.recorded().unwrap();
    assert_eq!(record.received, 12);
    assert_eq!(record.sha256, digest::sha256(b"abcdefghijkl"));
    assert!(record.ranges.is_empty());
    assert_eq!(writer.read_back(), 8);
    assert_eq!(writer.finish().unwrap().digest, record.sha256);
}

#[test]
fn pipelined_write_errors_preserve_the_last_checkpoint() {
    for size in [3, BUFFER] {
        let (_dir, cache) = cache();
        let partial = owned(&cache, "https://example.org/write-error");
        let mut writer = partial
            .writer(0, None, Validators::default(), false, false)
            .unwrap();
        writer.write_all(b"abc").unwrap();
        writer.save().unwrap();
        writer.file = Arc::new(File::open(&partial.bytes).unwrap());
        let refused = write_all_at(&writer.file, 3, b"x").unwrap_err();
        let chunk = Bytes::from(vec![b'x'; size]);
        let error = writer
            .write_chunk(3, &chunk)
            .and_then(|()| writer.save())
            .unwrap_err();
        assert_eq!(error.kind(), refused.kind());
        // windows refuses with access denied, which the cache explains around the system's cause
        assert_eq!(
            crate::error::io_cause(&error).and_then(io::Error::raw_os_error),
            refused.raw_os_error()
        );
        let record = partial.recorded().unwrap();
        assert_eq!(record.received, 3);
        assert_eq!(record.sha256, digest::sha256(b"abc"));
        assert!(cache.objects().is_empty());
    }
}

#[test]
fn read_back_hashing_errors_prevent_checkpoints_and_publication() {
    for checkpoint in [true, false] {
        let (_dir, cache) = cache();
        let partial = owned(&cache, "https://example.org/hash-error");
        let mut writer = split_writer(&partial);
        writer.write_chunk(0, &Bytes::from_static(b"abc")).unwrap();
        writer.save().unwrap();
        writer.write_chunk(6, &Bytes::from_static(b"ghi")).unwrap();
        writer.file.set_len(6).unwrap();
        let result = writer.write_chunk(3, &Bytes::from_static(b"def"));
        let error = result
            .and_then(|()| {
                if checkpoint {
                    writer.save()
                } else {
                    writer.finish().map(|_| ())
                }
            })
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
        let record = partial.recorded().unwrap();
        assert_eq!(record.received, 3);
        assert_eq!(record.sha256, digest::sha256(b"abc"));
        assert!(cache.objects().is_empty());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn pipelined_writes_preserve_full_disk_errors() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/full-disk");
    let mut writer = partial
        .writer(0, None, Validators::default(), false, false)
        .unwrap();
    writer.file = Arc::new(OpenOptions::new().write(true).open("/dev/full").unwrap());
    let error = writer
        .write_chunk(0, &Bytes::from(vec![0; BUFFER]))
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::StorageFull);
    assert_eq!(writer.written(), 0);
    assert!(partial.recorded().is_none());
    assert!(cache.objects().is_empty());
    assert_eq!(
        crate::error::advice(&error),
        Some("free some space on that disk, then run the command again")
    );
}

/// when a disk fills before a download first records its bytes, the part keeps everything that
/// reached it except its last [`RECORD_ROOM`] bytes. the kept bytes are recorded, hashed as read
/// back, so the next run goes on from there. the bytes waiting to be written were hashed already
/// and are fetched again, whether the write that failed was a batch of small chunks or one large
/// chunk. a download with a record keeps it.
#[cfg(debug_assertions)]
#[test]
fn a_full_disk_keeps_what_reached_the_part_before_its_first_record() {
    let body: Vec<u8> = (0..=250u8).cycle().take(4 * BUFFER).collect();
    let chunk = 64 * 1024;
    for (whole, failed_at) in [(false, 3 * BUFFER), (true, 2 * BUFFER)] {
        let (_dir, cache) = cache();
        let partial = owned(&cache, "https://example.org/full");
        let mut writer = partial
            .writer(
                0,
                Some(body.len() as u64),
                Validators::default(),
                false,
                false,
            )
            .unwrap();
        writer.full_at = Some(2 * BUFFER as u64 + BUFFER as u64 / 2);
        // no record comes on its own a second in, however slowly the test runs
        writer.saved = Instant::now() + Duration::from_secs(3600);
        let pieces: Vec<&[u8]> = if whole {
            vec![&body[..2 * BUFFER], &body[2 * BUFFER..3 * BUFFER]]
        } else {
            body.chunks(chunk).collect()
        };
        let mut at = 0u64;
        let error = pieces
            .iter()
            .find_map(|piece| {
                let written = writer.write_chunk(at, &Bytes::copy_from_slice(piece));
                at += piece.len() as u64;
                written.err()
            })
            .unwrap();
        let ended = failed_at + if whole { BUFFER } else { chunk };
        assert_eq!(at, ended as u64);
        assert!(partial.recorded().is_none(), "{whole}");
        let error = writer.failed(error);
        assert_eq!(error.kind(), io::ErrorKind::StorageFull);
        drop(writer);
        let kept = 2 * BUFFER - usize::try_from(RECORD_ROOM).unwrap();
        told_full(&cache, &error, kept as u64);
        let record = partial.recorded().unwrap();
        assert_eq!(record.received, kept as u64, "{whole}");
        assert_eq!(record.sha256, digest::sha256(&body[..kept]));
        assert_eq!(fs::metadata(&partial.bytes).unwrap().len(), kept as u64);
        let mut resumed = partial
            .writer(
                kept as u64,
                Some(body.len() as u64),
                Validators::default(),
                false,
                false,
            )
            .unwrap();
        resumed.write_all(&body[kept..]).unwrap();
        assert_eq!(
            resumed.finish().unwrap().digest,
            digest::sha256(&body),
            "{whole}"
        );
    }
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/recorded");
    let mut writer = partial
        .writer(0, None, Validators::default(), false, false)
        .unwrap();
    writer.write_all(&body[..2 * BUFFER]).unwrap();
    writer.save().unwrap();
    writer.full_at = Some(3 * BUFFER as u64);
    let error = writer
        .write_chunk(
            2 * BUFFER as u64,
            &Bytes::copy_from_slice(&body[2 * BUFFER..]),
        )
        .unwrap_err();
    told_full(&cache, &writer.failed(error), 2 * BUFFER as u64);
    assert_eq!(partial.recorded().unwrap().received, 2 * BUFFER as u64);
    // a disk full before anything could be kept has nothing to go on from
    let partial = owned(&cache, "https://example.org/nothing");
    let mut writer = partial
        .writer(0, None, Validators::default(), false, false)
        .unwrap();
    writer.full_at = Some(1000);
    let error = writer
        .write_chunk(0, &Bytes::copy_from_slice(&body[..BUFFER]))
        .unwrap_err();
    told_full(&cache, &writer.failed(error), 0);
}

/// that `error`, from a disk that filled as a download wrote, names the cache's disk and tells
/// what the download `kept` there, and that the system's own error stays its cause.
#[cfg(debug_assertions)]
fn told_full(cache: &Cache, error: &io::Error, kept: u64) {
    let told = crate::error::Error::io("could not write to the cache", error);
    assert_eq!(
        told.message,
        format!(
            "could not write to the cache: the disk holding the cache at {} is full",
            crate::units::path(cache.root())
        )
    );
    let help = if kept > 0 {
        format!(
            "free some space on that disk, then run the command again to go on from the {} this download kept, if its server lets it. `fetchloom cache gc --now` frees unfinished downloads, this one too, though it then starts over",
            crate::units::size(kept)
        )
    } else {
        "free some space on that disk, then run the command again".to_owned()
    };
    assert_eq!(told.help.as_deref(), Some(help.as_str()));
    assert!(crate::error::io_cause(error).is_some_and(|cause| cause.raw_os_error().is_some()));
}

#[test]
fn complete_small_partials_skip_checkpoints_and_keep_their_bytes() {
    let (_dir, cache) = cache();
    for (index, bytes) in [Vec::new(), b"small".to_vec(), vec![7; BUFFER + 1]]
        .iter()
        .enumerate()
    {
        let partial = owned(&cache, &format!("https://example.org/lean/{index}"));
        let mut writer = partial
            .writer(
                0,
                Some(bytes.len() as u64),
                Validators::default(),
                true,
                false,
            )
            .unwrap();
        writer.write_all(bytes).unwrap();
        writer.save().unwrap();
        assert_eq!(partial.record.exists(), bytes.len() > BUFFER);
        let stored = writer.finish().unwrap();
        let mut expected = Hasher::with_md5();
        expected.update(bytes);
        assert_eq!((stored.digest, stored.md5), expected.finish());
        let object = cache.object_path(&stored.digest);
        assert_eq!(fs::read(&object).unwrap(), *bytes);
        assert!(fs::metadata(object).unwrap().permissions().readonly());
        assert!(!partial.bytes.exists());
        assert!(!partial.record.exists());
    }
}

#[test]
fn incomplete_small_partials_keep_resumable_checkpoints() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/incomplete");
    let mut writer = partial
        .writer(0, Some(6), Validators::default(), true, false)
        .unwrap();
    writer.write_all(b"abc").unwrap();
    writer.save().unwrap();
    drop(writer);
    let (offset, validators) = partial.resumable().unwrap();
    assert_eq!(offset, 3);
    let mut writer = partial
        .writer(offset, Some(6), validators, true, false)
        .unwrap();
    assert!(!writer.lean);
    writer.write_all(b"def").unwrap();
    assert_eq!(writer.finish().unwrap().digest, digest::sha256(b"abcdef"));
}

#[test]
fn small_partials_never_reopen_a_sealed_object_for_writing() {
    for ((dir, cache), links) in [(cache(), true), (fat(), false)] {
        let stored = store(&cache, b"old");
        let object = cache.object_path(&stored.digest);
        let partial = owned(&cache, "https://example.org/sealed");
        if links && hardlinks(dir.path()) {
            fs::hard_link(&object, &partial.bytes).unwrap();
        } else {
            fs::write(&partial.bytes, b"old").unwrap();
            seal(&partial.bytes);
        }
        let mut writer = partial
            .writer(0, Some(3), Validators::default(), false, false)
            .unwrap();
        writer.write_all(b"new").unwrap();
        let replacement = writer.finish().unwrap();
        assert_eq!(
            fs::read(cache.object_path(&replacement.digest)).unwrap(),
            b"new"
        );
        assert_eq!(fs::read(&object).unwrap(), b"old");
        assert!(fs::metadata(object).unwrap().permissions().readonly());
    }
}

#[test]
fn split_and_unknown_lengths_keep_their_checkpoint_policy() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/kinds");
    for (length, keep) in [(None, false), (Some(SMALL + 1), false), (Some(12), true)] {
        let writer = partial
            .writer(0, length, Validators::default(), false, keep)
            .unwrap();
        assert!(!writer.lean);
    }
    fs::write(&partial.bytes, b"an earlier longer version").unwrap();
    let mut writer = partial
        .writer(0, Some(3), Validators::default(), false, false)
        .unwrap();
    writer.write_all(b"new").unwrap();
    let stored = writer.finish().unwrap();
    assert_eq!(fs::read(cache.object_path(&stored.digest)).unwrap(), b"new");
}

#[test]
fn partial_records_require_length_and_ranges() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/record-schema");
    let mut writer = partial
        .writer(0, None, Validators::default(), false, false)
        .unwrap();
    writer.write_all(b"abc").unwrap();
    writer.save().unwrap();
    let stored: serde_json::Value =
        serde_json::from_slice(&fs::read(&partial.record).unwrap()).unwrap();
    assert_eq!(stored["length"], serde_json::Value::Null);
    assert_eq!(stored["ranges"], serde_json::json!([]));
    for field in ["length", "ranges"] {
        let mut missing = stored.clone();
        missing.as_object_mut().unwrap().remove(field);
        fs::write(&partial.record, serde_json::to_vec(&missing).unwrap()).unwrap();
        assert!(partial.recorded().is_none(), "missing {field}");
    }
}

/// if someone with write access to the cache swaps a shard for a link after the claim, the link
/// leads nowhere. the download's files stay in the folder claimed, the download fails before it
/// takes its name, and nothing appears where the link points, such as a shell's folder of startup
/// files.
#[cfg(unix)]
#[test]
fn a_shard_swapped_for_a_link_after_the_claim_takes_no_file_out_of_the_cache() {
    let (dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/swapped");
    let shard = partial.bytes.parent().unwrap().to_path_buf();
    let outside = dir.path().join("bashrc.d");
    fs::create_dir(&outside).unwrap();
    fs::rename(&shard, dir.path().join("moved")).unwrap();
    std::os::unix::fs::symlink(&outside, &shard).unwrap();

    let mut writer = partial
        .writer(0, None, Validators::default(), false, false)
        .unwrap();
    writer.write_all(b"from a server").unwrap();
    writer.save().unwrap();
    let finished = writer.finish();

    let error = finished.unwrap_err();
    assert!(error.to_string().contains("is a link"), "{error}");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    assert!(
        dir.path()
            .join("moved")
            .join(partial.bytes.file_name().unwrap())
            .is_file()
    );
}

/// a claim file another run removed but still holds keeps its name on windows, and opening it
/// meanwhile is denied: the open is tried again until the name is gone.
#[test]
fn a_denied_claim_open_is_tried_again_until_it_works() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("claim.lock");
    let mut calls = 0;
    let opened = retry_denied(5, Duration::ZERO, || {
        calls += 1;
        if calls < 3 {
            Err(io::ErrorKind::PermissionDenied.into())
        } else {
            open_unfollowed(&path, true)
        }
    });
    assert!(opened.is_ok(), "{opened:?}");
    assert_eq!(calls, 3);
}

/// a denial that outlasts the tries is a real one, and one never tried again is told at once.
#[test]
fn a_lasting_denial_comes_back_as_it_was() {
    for (tries, expected) in [(4, 5), (0, 1)] {
        let mut calls = 0;
        let refused = retry_denied(tries, Duration::ZERO, || {
            calls += 1;
            Err(io::ErrorKind::PermissionDenied.into())
        })
        .unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(calls, expected, "tries {tries}");
    }
}

/// a download starts the disk writing once it has written its first bytes, then each time it
/// has written a few more, every range written meanwhile, one per stream.
#[test]
fn writeback_waits_for_the_first_bytes_then_starts_every_few() {
    let mut writeback = Writeback::new(64, 32);
    let started: Vec<_> = (0..160)
        .step_by(16)
        .map(|at| writeback.wrote(at, 16))
        .collect();
    let none = Vec::new;
    assert_eq!(
        started,
        [
            none(),
            none(),
            none(),
            vec![(0, 64)],
            none(),
            vec![(64, 96)],
            none(),
            vec![(96, 128)],
            none(),
            vec![(128, 160)],
        ]
    );
    let mut split = Writeback::new(64, 32);
    assert_eq!(split.wrote(1000, 40), none());
    assert_eq!(
        split.wrote(1040, 0),
        none(),
        "an empty write starts nothing"
    );
    assert_eq!(split.wrote(0, 30), [(1000, 1040), (0, 30)]);
    assert_eq!(split.wrote(30, 31), none());
    assert_eq!(split.wrote(1040, 1), [(30, 61), (1040, 1041)]);
}

/// a download starts the disk writing after 8 MiB and each 8 MiB after.
#[test]
fn a_download_starts_the_disk_after_each_eight_mib() {
    const MIB: u64 = 1 << 20;
    let now = Duration::ZERO;
    let none = Vec::new;
    let mut writeback = Writeback::download();
    assert_eq!(writeback.wrote_after(0, 8 * MIB - 1, now), none());
    assert_eq!(writeback.wrote_after(8 * MIB - 1, 1, now), [(0, 8 * MIB)]);
    assert_eq!(writeback.wrote_after(8 * MIB, 8 * MIB - 1, now), none());
    assert_eq!(
        writeback.wrote_after(16 * MIB - 1, 1, now),
        [(8 * MIB, 16 * MIB)]
    );
}

/// bytes that came slower than 8 MiB in 10 s are left to the kernel, which writes pages that old
/// back by itself, so the advice would only drop them from memory. a faster step after them is
/// started alone.
#[test]
fn a_download_leaves_slow_bytes_to_the_kernel() {
    const MIB: u64 = 1 << 20;
    let seconds = Duration::from_secs;
    let none = Vec::new;
    let mut writeback = Writeback::download();
    assert_eq!(writeback.wrote_after(0, 8 * MIB - 1, seconds(0)), none());
    assert_eq!(
        writeback.wrote_after(8 * MIB - 1, 1, seconds(10)),
        [(0, 8 * MIB)],
        "8 MiB in 10 s"
    );
    assert_eq!(
        writeback.wrote_after(8 * MIB, 8 * MIB - 1, seconds(11)),
        none()
    );
    assert_eq!(
        writeback.wrote_after(16 * MIB - 1, 1, seconds(21) + Duration::from_millis(1)),
        none(),
        "8 MiB in just over 10 s"
    );
    assert_eq!(
        writeback.wrote_after(16 * MIB, 8 * MIB - 1, seconds(22)),
        none()
    );
    assert_eq!(
        writeback.wrote_after(24 * MIB - 1, MIB + 1, seconds(33)),
        [(16 * MIB, 25 * MIB)],
        "9 MiB in 11 s, and not the slow 8 MiB before them"
    );
}

/// a download that starts the disk writing as it goes keeps the same bytes, through one stream
/// and when another stream wrote its second half first.
#[test]
fn starting_writeback_early_keeps_a_downloads_bytes() {
    let bytes: Vec<u8> = (0..=250).cycle().take(3 << 20).collect();
    let chunk = 48 << 10;
    for early in [false, true] {
        for split in [false, true] {
            let (_dir, cache) = cache();
            let partial = owned(&cache, "https://example.org/large");
            let length = Some(bytes.len() as u64);
            let mut writer = partial
                .writer(0, length, Validators::default(), false, split)
                .unwrap();
            writer.writeback = early.then(|| Writeback::new(64 << 10, 32 << 10));
            let half = if split { bytes.len() / 2 } else { bytes.len() };
            for (at, part) in bytes[half..].chunks(chunk).enumerate() {
                writer.write_at((half + at * chunk) as u64, part).unwrap();
            }
            for part in bytes[..half].chunks(chunk) {
                writer.write_all(part).unwrap();
            }
            let stored = writer.finish().unwrap();
            assert_eq!(
                stored.digest,
                crate::digest::sha256(&bytes),
                "{early} {split}"
            );
            let object = fs::read(cache.object_path(&stored.digest)).unwrap();
            assert!(object == bytes, "{early} {split}");
        }
    }
}

/// a download on linux starts writing to the disk as it goes; elsewhere it leaves that to the
/// system and its closing flush.
#[test]
fn only_linux_starts_writeback_early() {
    let (_dir, cache) = cache();
    let partial = owned(&cache, "https://example.org/large");
    let writer = partial
        .writer(0, None, Validators::default(), false, false)
        .unwrap();
    assert_eq!(writer.writeback.is_some(), cfg!(target_os = "linux"));
}

/// a range read ahead on a second thread hashes to what reading it in turn hashes to, from the
/// file's start or partway, and a range past the file's end fails both ways.
#[test]
fn a_range_read_ahead_hashes_as_a_range_read_in_turn() {
    let _alone = crate::digest::AloneInTests::set(true);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("part");
    let bytes: Vec<u8> = (0..=250).cycle().take(5 * BUFFER + 9).collect();
    fs::write(&path, &bytes).unwrap();
    let file = File::open(&path).unwrap();
    let size = bytes.len() as u64;
    for (start, end) in [(0, size), (7, size), (BUFFER as u64, 4 * BUFFER as u64 + 1)] {
        let mut digests = Vec::new();
        for ahead in [false, true] {
            let mut hasher = Hasher::default();
            hash_range_ahead(&file, &mut hasher, start, end, ahead).unwrap();
            digests.push(hasher.finish().0);
        }
        let range = &bytes[usize::try_from(start).unwrap()..usize::try_from(end).unwrap()];
        assert_eq!(digests, [crate::digest::sha256(range); 2], "{start}..{end}");
    }
    for ahead in [false, true] {
        let failed = hash_range_ahead(&file, &mut Hasher::default(), 0, size + 1, ahead);
        assert_eq!(
            failed.map_err(|err| err.kind()),
            Err(io::ErrorKind::UnexpectedEof),
            "{ahead}"
        );
    }
}
