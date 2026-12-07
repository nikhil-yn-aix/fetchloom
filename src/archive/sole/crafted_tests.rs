//! crafted zips of one file against the checks of a zip a server sends of that file.

use super::crafted::{Sizes, Zip, crc_of, deflated, zip64_field};
use super::*;

/// what came of a zip: no zip of the file, refused as damaged or ended, or the file's bytes.
#[derive(Debug)]
enum Outcome {
    NotZip,
    Damaged(String),
    Ended(String),
    Out(Vec<u8>),
}

fn written(zip: &[u8]) -> (tempfile::TempDir, File) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("zip");
    std::fs::write(&path, zip).unwrap();
    let file = File::open(&path).unwrap();
    (folder, file)
}

fn message(error: &Error) -> String {
    format!("{} [{:?}] {:?}", error.message, error.kind, error.help)
}

/// the file `path` names taken out of `zip`, within `limits`, and the bytes written however it
/// ended.
fn taken(zip: &[u8], path: &str, limits: &Limits) -> (Outcome, usize) {
    let (_folder, file) = written(zip);
    let len = zip.len() as u64;
    let entry = match sole_entry(&file, len, path) {
        Ok(None) => return (Outcome::NotZip, 0),
        Ok(Some(entry)) => entry,
        Err(Failed::Damaged(error)) => return (Outcome::Damaged(message(&error)), 0),
        Err(Failed::Ended(error)) => return (Outcome::Ended(message(&error)), 0),
    };
    let (_cache_folder, cache) = crate::cache::tests::cache();
    let never = |_: u64| false;
    let mut out = Vec::new();
    let outcome = match take_out(&cache, (&file, len), &entry, limits, &never, &mut out) {
        Ok(()) => Outcome::Out(out.clone()),
        Err(Failed::Damaged(error)) => Outcome::Damaged(message(&error)),
        Err(Failed::Ended(error)) => Outcome::Ended(message(&error)),
    };
    (outcome, out.len())
}

/// what a case must come to: the file's bytes, no zip of the file, or a refusal whose message
/// holds the words given.
#[derive(Debug, Clone, Copy)]
enum Expected<'a> {
    Out(&'a [u8]),
    NotZip,
    Damaged(&'a str),
    Ended(&'a str),
}

fn check(case: &str, zip: &[u8], path: &str, limits: &Limits, expected: Expected<'_>) -> usize {
    let (outcome, wrote) = taken(zip, path, limits);
    let fits = match (&outcome, expected) {
        (Outcome::Out(out), Expected::Out(bytes)) => out == bytes,
        (Outcome::NotZip, Expected::NotZip) => true,
        (Outcome::Damaged(said), Expected::Damaged(words))
        | (Outcome::Ended(said), Expected::Ended(words)) => said.contains(words),
        _ => false,
    };
    let shown = match &outcome {
        Outcome::Out(out) => format!("Out({} bytes)", out.len()),
        other => format!("{other:?}"),
    };
    assert!(fits, "{case}: expected {expected:?}, got {shown}");
    wrote
}

fn csv() -> Vec<u8> {
    let mut csv = b"id,country,points\n".to_vec();
    for row in 0..2000_u64 {
        csv.extend_from_slice(format!("{row},Italy,{}\n", 80 + row * 7919 % 20).as_bytes());
    }
    csv
}

fn narrow(size: u64, compressed: u64) -> Sizes {
    Sizes::Narrow { size, compressed }
}

fn wide(size: u64, compressed: u64) -> Sizes {
    Sizes::Wide { size, compressed }
}

/// names: the zip must name the file by its path or its last part, nothing else, and both
/// headers must name it alike. a name is never a place to write, so one that climbs out is no
/// more than a name.
#[test]
fn a_zip_names_its_file_by_the_path_or_its_last_part_only() {
    let csv = csv();
    let limits = Limits::default();
    let named = |local: &str, central: &str| {
        let mut zip = Zip::of(central, &csv);
        zip.local_name = local.as_bytes().to_vec();
        zip.bytes()
    };
    for (case, zip, path, expected) in [
        (
            "the path",
            named("a/wine.csv", "a/wine.csv"),
            "a/wine.csv",
            Expected::Out(&csv),
        ),
        (
            "the last part",
            named("wine.csv", "wine.csv"),
            "a/wine.csv",
            Expected::Out(&csv),
        ),
        (
            "a climbing name",
            named("../wine.csv", "../wine.csv"),
            "wine.csv",
            Expected::NotZip,
        ),
        (
            "an absolute name",
            named("/wine.csv", "/wine.csv"),
            "wine.csv",
            Expected::NotZip,
        ),
        (
            "a longer name",
            named("a/wine.csv", "a/wine.csv"),
            "wine.csv",
            Expected::NotZip,
        ),
        (
            "other letters",
            named("WINE.CSV", "WINE.CSV"),
            "wine.csv",
            Expected::NotZip,
        ),
        (
            "a nul after",
            named("wine.csv\0", "wine.csv\0"),
            "wine.csv",
            Expected::NotZip,
        ),
        (
            "a climbing path",
            named("../x.csv", "../x.csv"),
            "../x.csv",
            Expected::Out(&csv),
        ),
        (
            "a local name of another",
            named("other.csv", "wine.csv"),
            "wine.csv",
            Expected::Damaged("local header and central directory disagree"),
        ),
    ] {
        check(case, &zip, path, &limits, expected);
    }
}

/// what a header says of the file's packing: only stored and deflated, never encrypted, and both
/// headers alike.
#[test]
fn a_zip_packed_another_way_or_encrypted_is_refused() {
    let csv = csv();
    let limits = Limits::default();
    let mut cases = Vec::new();
    for method in [1_u16, 9, 12, 14, 93, 95, 98, 99] {
        let mut zip = Zip::of("wine.csv", &csv);
        (zip.local_method, zip.central_method) = (method, method);
        cases.push((
            format!("method {method}"),
            zip.bytes(),
            "packed with method",
        ));
    }
    let mut encrypted = Zip::of("wine.csv", &csv);
    (encrypted.local_flags, encrypted.central_flags) = (ENCRYPTED, ENCRYPTED);
    cases.push(("encrypted".into(), encrypted.bytes(), "encrypted"));
    let mut local_only = Zip::of("wine.csv", &csv);
    local_only.local_flags = ENCRYPTED;
    cases.push(("encrypted locally".into(), local_only.bytes(), "disagree"));
    let mut stored_locally = Zip::of("wine.csv", &csv);
    stored_locally.local_method = STORED;
    cases.push(("stored locally".into(), stored_locally.bytes(), "disagree"));
    for (case, zip, words) in cases {
        check(&case, &zip, "wine.csv", &limits, Expected::Damaged(words));
    }
}

/// sizes and CRC-32: the bytes that come out must be exactly the size stated, with the CRC-32
/// stated, from exactly the packed bytes stated, and a bomb never writes past the size stated.
#[test]
fn a_zip_whose_file_is_not_as_stated_is_refused_as_it_comes_out() {
    let csv = csv();
    let limits = Limits::default();
    let packed = deflated(&csv);
    let (size, compressed) = (csv.len() as u64, packed.len() as u64);
    let sized = |stated: Sizes| {
        let mut zip = Zip::of("wine.csv", &csv);
        (zip.local_sizes, zip.central_sizes) = (stated, stated);
        zip
    };
    let mut wrong_crc = Zip::of("wine.csv", &csv);
    (wrong_crc.local_crc, wrong_crc.central_crc) = (crc_of(&csv) ^ 1, crc_of(&csv) ^ 1);
    let mut stored_longer = Zip::stored("wine.csv", &csv);
    stored_longer.packed.extend_from_slice(b"0123456789");
    let longer = narrow(size, size + 10);
    (stored_longer.local_sizes, stored_longer.central_sizes) = (longer, longer);
    let mut junk_after = Zip::of("wine.csv", &csv);
    junk_after.packed.extend_from_slice(b"junk!");
    let junked = narrow(size, compressed + 5);
    (junk_after.local_sizes, junk_after.central_sizes) = (junked, junked);
    let mut cut = Zip::of("wine.csv", &csv);
    cut.packed.truncate(packed.len() / 2);
    let halved = narrow(size, packed.len() as u64 / 2);
    (cut.local_sizes, cut.central_sizes) = (halved, halved);
    let mut garbled = Zip::of("wine.csv", &csv);
    garbled.packed[0] = 0xff;
    let fat = crate::space::Filesystem::of(&std::env::temp_dir()) == crate::space::Filesystem::Fat;
    for (case, zip, words) in [
        (
            "one byte more stated",
            sized(narrow(size + 1, compressed)),
            "more or fewer",
        ),
        (
            "one byte fewer stated",
            sized(narrow(size - 1, compressed)),
            "more or fewer",
        ),
        (
            "a huge size stated",
            sized(wide(u64::MAX / 2, compressed)),
            "more or fewer",
        ),
        ("another CRC-32", wrong_crc, "CRC-32"),
        ("stored, packed longer", stored_longer, "more or fewer"),
        (
            "bytes after the stream",
            junk_after,
            "ends before its packed bytes do",
        ),
        ("a stream cut short", cut, "damaged"),
        ("a stream that does not decode", garbled, "damaged"),
    ] {
        // a FAT disk holds no file of 4 GiB, so there the cache refuses the huge size first
        let expected = if fat && case == "a huge size stated" {
            Expected::Ended("FAT32")
        } else {
            Expected::Damaged(words)
        };
        check(case, &zip.bytes(), "wine.csv", &limits, expected);
    }
}

/// a bomb: a small stated size caps what is written at a byte past it, and a large one is
/// stopped by the ratio and the size limit before the disk fills.
#[test]
fn a_zip_bomb_writes_no_more_than_the_limits_let_it() {
    let zeros = vec![0_u8; 64 << 20];
    let packed = deflated(&zeros);
    let crc = crc_of(&zeros);
    let bomb = |stated: u64| {
        let mut zip = Zip::packed("wine.csv", &zeros, DEFLATED, packed.clone());
        let sizes = wide(stated, packed.len() as u64);
        (zip.local_sizes, zip.central_sizes) = (sizes, sizes);
        zip.local_crc = crc;
        zip.central_crc = crc;
        zip.end64 = true;
        zip.bytes()
    };
    let limits = Limits::default();
    let wrote = check(
        "stated small",
        &bomb(1000),
        "wine.csv",
        &limits,
        Expected::Damaged("more or fewer"),
    );
    assert!(wrote <= 1001, "stated small wrote {wrote}");
    let wrote = check(
        "stated as large",
        &bomb(zeros.len() as u64),
        "wine.csv",
        &limits,
        Expected::Ended("FETCHLOOM_ARCHIVE_RATIO"),
    );
    assert!(wrote < 64 << 20, "stated as large wrote {wrote}");
    let small = Limits {
        bytes: 1 << 20,
        ratio: u64::MAX,
        ..Limits::default()
    };
    let wrote = check(
        "past the size limit",
        &bomb(zeros.len() as u64),
        "wine.csv",
        &small,
        Expected::Ended("FETCHLOOM_ARCHIVE_SIZE"),
    );
    assert!(wrote <= 1 << 20, "past the size limit wrote {wrote}");
}

/// zip64: the sizes kaggle's zips give in zip64 fields must agree across both headers, the
/// directory and the end records.
#[test]
fn a_zip64_zip_whose_records_disagree_is_refused() {
    let csv = csv();
    let limits = Limits::default();
    let packed = deflated(&csv);
    let (size, compressed) = (csv.len() as u64, packed.len() as u64);
    let base = Zip::of("wine.csv", &csv).wide();
    let mut local_larger = base.clone();
    local_larger.local_sizes = wide(size + 1, compressed);
    let mut local_narrow = base.clone();
    local_narrow.local_sizes = narrow(size + 1, compressed);
    let mut missing = base.clone();
    missing.central_extra = Some(Vec::new());
    let mut short = base.clone();
    short.central_extra = Some(zip64_field(&size.to_le_bytes()));
    let mut offset = base.clone();
    offset.central_offset = 4;
    for (case, zip, words) in [
        ("a local size another", local_larger, "disagree"),
        ("a local narrow size another", local_narrow, "disagree"),
        ("no zip64 field", missing, "zip64 sizes are missing"),
        ("a zip64 field too short", short, "zip64 sizes are missing"),
        ("a file that starts later", offset, "does not start the zip"),
    ] {
        check(
            case,
            &zip.bytes(),
            "wine.csv",
            &limits,
            Expected::Damaged(words),
        );
    }
    let mut entries = base.clone();
    entries.end_entries = (2, 2);
    let mut end64_moved = base.clone();
    end64_moved.end64_at = Some(7);
    let mut end64_far = base.clone();
    end64_far.end64_at = Some((1 << 63) + 1);
    let mut end64_offset = base.clone();
    end64_offset.end64_offset = Some(3);
    for (case, zip) in [
        (
            "an end record of two entries beside a zip64 one of one",
            entries.clone(),
        ),
        ("a locator that points elsewhere", end64_moved),
        ("a locator past any file", end64_far),
        ("a zip64 directory that starts elsewhere", end64_offset),
    ] {
        let expected = if case.starts_with("an end record") {
            Expected::Out(&csv)
        } else {
            Expected::NotZip
        };
        check(case, &zip.bytes(), "wine.csv", &limits, expected);
    }
}

/// a zip whose file starts on another disk of a spanned zip says so, not that its sizes are
/// missing.
#[test]
fn a_zip_whose_file_is_on_another_disk_says_so() {
    let csv = csv();
    let mut zip = Zip::of("wine.csv", &csv).wide();
    zip.central_disk = 1;
    check(
        "a file on another disk",
        &zip.bytes(),
        "wine.csv",
        &Limits::default(),
        Expected::Damaged("disk"),
    );
}

/// layout: the file's bytes start the zip, and they, with any data descriptor, end where the
/// central directory starts, which ends where the end records start.
#[test]
fn a_zip_with_overlapping_or_gapped_parts_is_refused() {
    let csv = csv();
    let limits = Limits::default();
    let packed = deflated(&csv);
    let (size, compressed) = (csv.len() as u64, packed.len() as u64);
    let mut gap = Zip::of("wine.csv", &csv);
    gap.between = vec![0; 10];
    let mut overlap = Zip::of("wine.csv", &csv);
    let over = narrow(size, compressed + 10);
    (overlap.local_sizes, overlap.central_sizes) = (over, over);
    let mut descriptor_unflagged = Zip::of("wine.csv", &csv).streamed();
    (
        descriptor_unflagged.local_flags,
        descriptor_unflagged.central_flags,
    ) = (0, 0);
    descriptor_unflagged.local_crc = crc_of(&csv);
    descriptor_unflagged.local_sizes = narrow(size, compressed);
    let mut no_descriptor = Zip::of("wine.csv", &csv).streamed();
    no_descriptor.descriptor.clear();
    let mut descriptor_crc = Zip::of("wine.csv", &csv).streamed();
    descriptor_crc.descriptor[4] ^= 1;
    let mut descriptor_size = Zip::of("wine.csv", &csv).streamed();
    descriptor_size.descriptor[12] ^= 1;
    for (case, zip, words) in [
        ("a gap before the directory", gap, "gap"),
        ("bytes that run into the directory", overlap, "gap"),
        ("a descriptor not flagged", descriptor_unflagged, "gap"),
        ("a flag but no descriptor", no_descriptor, "data descriptor"),
        (
            "a descriptor of another CRC-32",
            descriptor_crc,
            "data descriptor",
        ),
        (
            "a descriptor of another size",
            descriptor_size,
            "data descriptor",
        ),
    ] {
        check(
            case,
            &zip.bytes(),
            "wine.csv",
            &limits,
            Expected::Damaged(words),
        );
    }
    let mut unsigned = Zip::of("wine.csv", &csv).streamed();
    unsigned.descriptor.drain(..4);
    check(
        "an unsigned descriptor",
        &unsigned.bytes(),
        "wine.csv",
        &limits,
        Expected::Out(&csv),
    );
}

/// a streamed zip64 file whose stated packed size runs past any file is damaged, not a disk that
/// could not be read.
#[test]
fn a_streamed_zip_stating_packed_bytes_past_any_file_is_damaged() {
    let csv = csv();
    let mut zip = Zip::of("wine.csv", &csv).wide().streamed();
    zip.central_sizes = wide(csv.len() as u64, (1 << 63) + 1);
    check(
        "packed past any file",
        &zip.bytes(),
        "wine.csv",
        &Limits::default(),
        Expected::Damaged("damaged"),
    );
}

/// the end of the zip: one end record whose comment runs to the zip's end.
#[test]
fn a_zip_with_other_ends_is_no_zip_of_the_file() {
    let csv = csv();
    let limits = Limits::default();
    let base = Zip::of("wine.csv", &csv);
    let plain = base.bytes();
    let mut trailing = base.clone();
    trailing.trailing = vec![0; 100];
    let mut wrong_length = base.clone();
    wrong_length.comment = b"a comment".to_vec();
    wrong_length.comment_len = Some(3);
    // a second end record after the first, pointing at the same directory
    let mut twice = base.clone();
    let ends = plain.len() - 22;
    twice.trailing = plain[ends..].to_vec();
    for (case, zip) in [
        ("bytes after the end", trailing),
        ("a comment of another length", wrong_length),
        ("two end records", twice),
    ] {
        check(case, &zip.bytes(), "wine.csv", &limits, Expected::NotZip);
    }
    // a comment that holds what reads as an end record of its own, pointing nowhere
    let mut fake = base.clone();
    let mut comment = plain[ends..].to_vec();
    comment[20..22].copy_from_slice(&0_u16.to_le_bytes());
    fake.comment = comment;
    check(
        "a comment holding an end record",
        &fake.bytes(),
        "wine.csv",
        &limits,
        Expected::NotZip,
    );
    let mut commented = base.clone();
    commented.comment = b"made by kaggle".to_vec();
    check(
        "a comment",
        &commented.bytes(),
        "wine.csv",
        &limits,
        Expected::Out(&csv),
    );
}

/// a zip cut short anywhere is never the file, and never fails as if the disk had.
#[test]
fn a_zip_cut_anywhere_is_never_taken_out() {
    let csv = csv();
    let limits = Limits::default();
    for (shape, zip) in [
        ("plain", Zip::of("wine.csv", &csv)),
        ("wide", Zip::of("wine.csv", &csv).wide()),
        ("streamed", Zip::of("wine.csv", &csv).streamed()),
        ("wide streamed", Zip::of("wine.csv", &csv).wide().streamed()),
    ] {
        let zip = zip.bytes();
        for cut in 0..zip.len() {
            let (outcome, _) = taken(&zip[..cut], "wine.csv", &limits);
            assert!(
                matches!(outcome, Outcome::NotZip | Outcome::Damaged(_)),
                "{shape} cut at {cut}: {outcome:?}"
            );
        }
    }
}

/// where `signature` starts in `zip`, which holds it once.
fn at(zip: &[u8], signature: &[u8]) -> usize {
    let found: Vec<usize> = zip
        .windows(signature.len())
        .enumerate()
        .filter(|(_, window)| *window == signature)
        .map(|(at, _)| at)
        .collect();
    assert_eq!(found.len(), 1, "{signature:?}");
    found[0]
}

/// layouts other zip writers make are read: a comment on the file's record as long as a comment
/// can be, a timestamp field before the zip64 one as Info-ZIP writes, one size alone marked as
/// zip64 in the local header, and a streamed zip64 file whose local sizes are zero.
#[test]
fn zips_other_writers_lay_out_are_read() {
    let csv = csv();
    let packed = deflated(&csv);
    let (size, compressed) = (csv.len() as u64, packed.len() as u64);
    let mut commented = Zip::of("wine.csv", &csv);
    commented.central_comment = vec![b'#'; 0xffff];
    let mut stamped = Zip::of("wine.csv", &csv).wide();
    let timestamp = [
        &0x5455_u16.to_le_bytes()[..],
        &5_u16.to_le_bytes(),
        &[1, 0, 0, 0, 0],
    ]
    .concat();
    stamped.central_extra = Some(
        [
            timestamp,
            zip64_field(&[size.to_le_bytes(), compressed.to_le_bytes()].concat()),
        ]
        .concat(),
    );
    // the local header marks only the packed size as zip64, its own size fitting 32 bits
    let mut one_marked = Zip::of("wine.csv", &csv).wide().bytes();
    one_marked[22..26].copy_from_slice(&u32::try_from(size).unwrap().to_le_bytes());
    // sizes after the bytes, in 8 bytes each since the local header holds a zip64 field
    let mut streamed = Zip::of("wine.csv", &csv);
    streamed.local_flags |= DEFERRED;
    streamed.central_flags |= DEFERRED;
    streamed.local_crc = 0;
    streamed.local_sizes = wide(0, 0);
    streamed.descriptor = [
        &DESCRIPTOR[..],
        &crc_of(&csv).to_le_bytes(),
        &compressed.to_le_bytes(),
        &size.to_le_bytes(),
    ]
    .concat();
    let mut streamed = streamed.bytes();
    streamed[18..26].fill(0);
    for (case, zip) in [
        ("a longest comment", commented.bytes()),
        ("a timestamp first", stamped.bytes()),
        ("one size marked", one_marked),
        ("streamed zip64", streamed),
    ] {
        check(
            case,
            &zip,
            "wine.csv",
            &Limits::default(),
            Expected::Out(&csv),
        );
    }
}

/// a zip64 end record of another disk or entry count, or a directory without its signature, is
/// no zip of the file, and packed bytes past where the file's stream ends, more than one read
/// takes, are refused.
#[test]
fn zips_whose_records_say_otherwise_are_not_taken() {
    let csv = csv();
    let wide = Zip::stored("wine.csv", &csv).wide().bytes();
    let end64 = at(&wide, END64);
    for (field, (from, to), value) in [
        ("its disk", (16, 20), 1_u64),
        ("the directory's disk", (20, 24), 1),
        ("entries on this disk", (24, 32), 2),
        ("entries in all", (32, 40), 2),
    ] {
        let mut zip = wide.clone();
        zip[end64 + from..end64 + to].copy_from_slice(&value.to_le_bytes()[..to - from]);
        check(
            field,
            &zip,
            "wine.csv",
            &Limits::default(),
            Expected::NotZip,
        );
    }
    let mut unsigned = Zip::stored("wine.csv", &csv).bytes();
    let central = at(&unsigned, CENTRAL);
    unsigned[central + 3] = 3;
    check(
        "no signature",
        &unsigned,
        "wine.csv",
        &Limits::default(),
        Expected::NotZip,
    );
    let mut packed = deflated(&csv);
    packed.extend(vec![0; 3 * BUFFER]);
    let padded = Zip::packed("wine.csv", &csv, DEFLATED, packed).bytes();
    check(
        "bytes past the stream",
        &padded,
        "wine.csv",
        &Limits::default(),
        Expected::Damaged("ends before its packed bytes do"),
    );
}
