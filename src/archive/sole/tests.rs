use std::io::Write;

use super::*;

/// a zip of `bytes` named `name`, laid out byte for byte as kaggle's zip of a large csv is: both
/// headers give the sizes as zip64 fields, and the end record is the plain one.
fn as_kaggle_zips(name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut deflater =
        flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    deflater.write_all(bytes).unwrap();
    let packed = deflater.finish().unwrap();
    let mut crc = flate2::Crc::new();
    crc.update(bytes);
    let sizes = [
        (bytes.len() as u64).to_le_bytes(),
        (packed.len() as u64).to_le_bytes(),
    ]
    .concat();
    let extra = [&1_u16.to_le_bytes()[..], &16_u16.to_le_bytes(), &sizes].concat();
    let name_len = u16::try_from(name.len()).unwrap().to_le_bytes();
    let extra_len = u16::try_from(extra.len()).unwrap().to_le_bytes();
    let mut zip = Vec::new();
    zip.extend_from_slice(b"PK\x03\x04\x2d\x00\x00\x00\x08\x00\x93\x90\x34\x4f");
    zip.extend_from_slice(&crc.sum().to_le_bytes());
    zip.extend_from_slice(&[0xff; 8]);
    zip.extend_from_slice(&name_len);
    zip.extend_from_slice(&extra_len);
    zip.extend_from_slice(name.as_bytes());
    zip.extend_from_slice(&extra);
    zip.extend_from_slice(&packed);
    let central = u32::try_from(zip.len()).unwrap();
    zip.extend_from_slice(b"PK\x01\x02\x33\x00\x2d\x00\x00\x00\x08\x00\x93\x90\x34\x4f");
    zip.extend_from_slice(&crc.sum().to_le_bytes());
    zip.extend_from_slice(&[0xff; 8]);
    zip.extend_from_slice(&name_len);
    zip.extend_from_slice(&extra_len);
    zip.extend_from_slice(&[0; 14]);
    zip.extend_from_slice(name.as_bytes());
    zip.extend_from_slice(&extra);
    let listed = u32::try_from(zip.len()).unwrap() - central;
    zip.extend_from_slice(b"PK\x05\x06\x00\x00\x00\x00\x01\x00\x01\x00");
    zip.extend_from_slice(&listed.to_le_bytes());
    zip.extend_from_slice(&central.to_le_bytes());
    zip.extend_from_slice(&[0; 2]);
    zip
}

fn file_of(bytes: &[u8]) -> (tempfile::TempDir, File) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("zip");
    std::fs::write(&path, bytes).unwrap();
    let file = File::open(&path).unwrap();
    (folder, file)
}

/// kaggle's zip of a large file is read as the zip of that file, with its zip64 sizes, and the
/// file comes out as it went in.
#[test]
fn a_zip_shaped_as_kaggle_sends_it_is_read() {
    let csv = b"id,points\n1,87\n2,90\n".repeat(500);
    let zip = as_kaggle_zips("winemag.csv", &csv);
    let (_folder, file) = file_of(&zip);
    let entry = sole_entry(&file, zip.len() as u64, "reviews/winemag.csv")
        .unwrap()
        .unwrap();
    assert_eq!(
        (entry.name.as_str(), entry.size),
        ("winemag.csv", csv.len() as u64)
    );
    let (_cache_folder, cache) = crate::cache::tests::cache();
    let mut out = Vec::new();
    let never = |_: u64| false;
    take_out(
        &cache,
        (&file, zip.len() as u64),
        &entry,
        &Limits::default(),
        &never,
        &mut out,
    )
    .unwrap();
    assert_eq!(out, csv);
    assert!(
        sole_entry(&file, zip.len() as u64, "other.csv")
            .unwrap()
            .is_none(),
        "a zip of another file is no zip of this one"
    );
}

/// a stop asked while the file comes out ends it there.
#[test]
fn a_stop_ends_the_taking_out() {
    let csv = b"id,points\n1,87\n2,90\n".repeat(500);
    let zip = as_kaggle_zips("winemag.csv", &csv);
    let (_folder, file) = file_of(&zip);
    let entry = sole_entry(&file, zip.len() as u64, "winemag.csv")
        .unwrap()
        .unwrap();
    let (_cache_folder, cache) = crate::cache::tests::cache();
    let stopped = |_: u64| true;
    let failed = take_out(
        &cache,
        (&file, zip.len() as u64),
        &entry,
        &Limits::default(),
        &stopped,
        &mut Vec::new(),
    );
    assert!(matches!(failed, Err(Failed::Ended(error)) if error.kind == Kind::Interrupted));
}

#[test]
fn a_directory_no_sole_entry_could_fill_is_never_read() {
    // a stated directory of a mebibyte, which no record of one file could fill
    let mut bytes = LOCAL.to_vec();
    bytes.resize(1 << 20, 0);
    let ends = u32::try_from(bytes.len()).unwrap();
    bytes.extend_from_slice(END);
    bytes.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0]);
    bytes.extend_from_slice(&(ends - 30).to_le_bytes());
    bytes.extend_from_slice(&30u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    let (_folder, file) = file_of(&bytes);
    LARGEST_READ.with(|largest| largest.set(0));
    let len = u64::try_from(bytes.len()).unwrap();
    assert!(sole_entry(&file, len, "big.csv").unwrap().is_none());
    // a record of one file is at most 46 bytes and three fields of 65,535 each
    assert!(LARGEST_READ.with(std::cell::Cell::get) <= 196_651);
}

/// any bytes read as kaggle's zip of `data/file.csv`: nothing panics, no read is larger than a
/// directory of one file, a file found lies inside the zip, and a file taken out has exactly the
/// size and CRC-32 its zip states.
#[test]
fn fuzz_sole_zips() {
    let (_cache_folder, cache) = crate::cache::tests::cache();
    bolero::check!().for_each(|bytes: &[u8]| {
        let (_folder, file) = file_of(bytes);
        let len = bytes.len() as u64;
        LARGEST_READ.with(|largest| largest.set(0));
        let found = sole_entry(&file, len, "data/file.csv");
        assert!(LARGEST_READ.with(std::cell::Cell::get) <= END_MOST.max(MOST_DIRECTORY));
        let Ok(Some(entry)) = found else {
            return;
        };
        assert!(
            entry.data >= 30 && entry.data + entry.compressed <= len,
            "{entry:?}"
        );
        let mut out = Vec::new();
        let never = |_: u64| false;
        let limits = Limits::default();
        if take_out(&cache, (&file, len), &entry, &limits, &never, &mut out).is_ok() {
            let mut crc = flate2::Crc::new();
            crc.update(&out);
            assert_eq!((out.len() as u64, crc.sum()), (entry.size, entry.crc));
        }
    });
}

/// a reader that hands out its steps one read at a time.
struct Steps(std::collections::VecDeque<io::Result<Vec<u8>>>);

impl Read for Steps {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.0.pop_front() {
            None => Ok(0),
            Some(Err(err)) => Err(err),
            Some(Ok(bytes)) => {
                buffer[..bytes.len()].copy_from_slice(&bytes);
                Ok(bytes.len())
            }
        }
    }
}

/// filling a buffer reads past an interrupted read, hands out the bytes before a failure and the
/// failure on the next read, and a failure before any byte at once.
#[test]
fn a_filled_read_keeps_bytes_before_a_failure() {
    let broke = || io::Error::other("broke");
    let mut steps = Steps(
        [
            Ok(b"ab".to_vec()),
            Err(io::ErrorKind::Interrupted.into()),
            Ok(b"cd".to_vec()),
            Err(broke()),
        ]
        .into(),
    );
    let mut filled = Filled {
        inner: &mut steps,
        failure: None,
    };
    let mut buffer = [0; 8];
    assert_eq!(filled.read(&mut buffer).unwrap(), 4);
    assert_eq!(&buffer[..4], b"abcd");
    assert_eq!(filled.read(&mut buffer).unwrap_err().to_string(), "broke");
    let mut failing = Steps([Err(broke())].into());
    let mut filled = Filled {
        inner: &mut failing,
        failure: None,
    };
    assert_eq!(filled.read(&mut buffer).unwrap_err().to_string(), "broke");
}
