//! zips laid out byte by byte, each header field set on its own, so a test can make the local
//! header, the central directory, the data descriptor and the end records disagree.

use std::io::Write;

use super::*;

/// the sizes a header states: in its fields of 32 bits, or in a zip64 extra field.
#[derive(Clone, Copy)]
pub(crate) enum Sizes {
    Narrow { size: u64, compressed: u64 },
    Wide { size: u64, compressed: u64 },
}

impl Sizes {
    fn fields(self) -> (u32, u32, Vec<u8>) {
        match self {
            Sizes::Narrow { size, compressed } => (low(compressed), low(size), Vec::new()),
            Sizes::Wide { size, compressed } => {
                let data = [size.to_le_bytes(), compressed.to_le_bytes()].concat();
                (u32::MAX, u32::MAX, zip64_field(&data))
            }
        }
    }
}

/// the low 32 bits of `value`, all a narrow field holds.
fn low(value: u64) -> u32 {
    u32::try_from(value & u64::from(u32::MAX)).unwrap()
}

pub(crate) fn zip64_field(data: &[u8]) -> Vec<u8> {
    [
        &ZIP64.to_le_bytes()[..],
        &u16::try_from(data.len()).unwrap().to_le_bytes(),
        data,
    ]
    .concat()
}

/// a zip of one file, every field of it on its own.
#[derive(Clone)]
pub(crate) struct Zip {
    pub(crate) local_name: Vec<u8>,
    pub(crate) central_name: Vec<u8>,
    pub(crate) local_flags: u16,
    pub(crate) central_flags: u16,
    pub(crate) local_method: u16,
    pub(crate) central_method: u16,
    pub(crate) local_crc: u32,
    pub(crate) central_crc: u32,
    pub(crate) local_sizes: Sizes,
    pub(crate) central_sizes: Sizes,
    /// a zip64 extra field the central record holds in place of the one its sizes make.
    pub(crate) central_extra: Option<Vec<u8>>,
    pub(crate) central_offset: u32,
    pub(crate) central_disk: u16,
    pub(crate) central_comment: Vec<u8>,
    pub(crate) packed: Vec<u8>,
    /// bytes after the packed ones, as a data descriptor.
    pub(crate) descriptor: Vec<u8>,
    /// bytes between those and the central directory.
    pub(crate) between: Vec<u8>,
    /// a zip64 end record and its locator before the end record.
    pub(crate) end64: bool,
    /// the end record's entries on this disk and in all.
    pub(crate) end_entries: (u16, u16),
    /// what the end record states of the directory, over what it is.
    pub(crate) end_size: Option<u32>,
    pub(crate) end_offset: Option<u32>,
    /// where the locator says the zip64 end record is, over where it is.
    pub(crate) end64_at: Option<u64>,
    /// what the zip64 end record states of the directory, over what it is.
    pub(crate) end64_size: Option<u64>,
    pub(crate) end64_offset: Option<u64>,
    pub(crate) comment: Vec<u8>,
    pub(crate) comment_len: Option<u16>,
    pub(crate) trailing: Vec<u8>,
}

pub(crate) fn deflated(bytes: &[u8]) -> Vec<u8> {
    let mut deflater =
        flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    deflater.write_all(bytes).unwrap();
    deflater.finish().unwrap()
}

pub(crate) fn crc_of(bytes: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(bytes);
    crc.sum()
}

impl Zip {
    /// a well-formed zip of `bytes` named `name`, deflated, its sizes narrow.
    pub(crate) fn of(name: &str, bytes: &[u8]) -> Zip {
        Zip::packed(name, bytes, DEFLATED, deflated(bytes))
    }

    /// a well-formed zip of `bytes` named `name`, stored as they are.
    pub(crate) fn stored(name: &str, bytes: &[u8]) -> Zip {
        Zip::packed(name, bytes, STORED, bytes.to_vec())
    }

    /// a zip whose file is `bytes`, packed with `method` to `packed`.
    pub(crate) fn packed(name: &str, bytes: &[u8], method: u16, packed: Vec<u8>) -> Zip {
        let sizes = Sizes::Narrow {
            size: bytes.len() as u64,
            compressed: packed.len() as u64,
        };
        Zip {
            local_name: name.as_bytes().to_vec(),
            central_name: name.as_bytes().to_vec(),
            local_flags: 0,
            central_flags: 0,
            local_method: method,
            central_method: method,
            local_crc: crc_of(bytes),
            central_crc: crc_of(bytes),
            local_sizes: sizes,
            central_sizes: sizes,
            central_extra: None,
            central_offset: 0,
            central_disk: 0,
            central_comment: Vec::new(),
            packed,
            descriptor: Vec::new(),
            between: Vec::new(),
            end64: false,
            end_entries: (1, 1),
            end_size: None,
            end_offset: None,
            end64_at: None,
            end64_size: None,
            end64_offset: None,
            comment: Vec::new(),
            comment_len: None,
            trailing: Vec::new(),
        }
    }

    /// this zip with the sizes in zip64 fields in both headers, and zip64 end records, as kaggle's.
    pub(crate) fn wide(mut self) -> Zip {
        let widen = |sizes: Sizes| match sizes {
            Sizes::Narrow { size, compressed } | Sizes::Wide { size, compressed } => {
                Sizes::Wide { size, compressed }
            }
        };
        self.local_sizes = widen(self.local_sizes);
        self.central_sizes = widen(self.central_sizes);
        self.end64 = true;
        self
    }

    /// this zip as a zip streamed on the fly writes it: sizes and CRC-32 after the bytes.
    pub(crate) fn streamed(mut self) -> Zip {
        let (size, compressed) = match self.central_sizes {
            Sizes::Narrow { size, compressed } | Sizes::Wide { size, compressed } => {
                (size, compressed)
            }
        };
        self.local_flags |= DEFERRED;
        self.central_flags |= DEFERRED;
        self.local_crc = 0;
        self.local_sizes = Sizes::Narrow {
            size: 0,
            compressed: 0,
        };
        let mut descriptor = DESCRIPTOR.to_vec();
        descriptor.extend_from_slice(&self.central_crc.to_le_bytes());
        descriptor.extend_from_slice(&low(compressed).to_le_bytes());
        descriptor.extend_from_slice(&low(size).to_le_bytes());
        self.descriptor = descriptor;
        self
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut zip = Vec::new();
        let (compressed, size, extra) = self.local_sizes.fields();
        zip.extend_from_slice(LOCAL);
        zip.extend_from_slice(&45_u16.to_le_bytes());
        zip.extend_from_slice(&self.local_flags.to_le_bytes());
        zip.extend_from_slice(&self.local_method.to_le_bytes());
        zip.extend_from_slice(&[0; 4]);
        zip.extend_from_slice(&self.local_crc.to_le_bytes());
        zip.extend_from_slice(&compressed.to_le_bytes());
        zip.extend_from_slice(&size.to_le_bytes());
        zip.extend_from_slice(&u16::try_from(self.local_name.len()).unwrap().to_le_bytes());
        zip.extend_from_slice(&u16::try_from(extra.len()).unwrap().to_le_bytes());
        zip.extend_from_slice(&self.local_name);
        zip.extend_from_slice(&extra);
        zip.extend_from_slice(&self.packed);
        zip.extend_from_slice(&self.descriptor);
        zip.extend_from_slice(&self.between);
        let central = zip.len() as u64;
        let (compressed, size, extra) = self.central_sizes.fields();
        let extra = self.central_extra.clone().unwrap_or(extra);
        zip.extend_from_slice(CENTRAL);
        zip.extend_from_slice(&[45, 3, 45, 0]);
        zip.extend_from_slice(&self.central_flags.to_le_bytes());
        zip.extend_from_slice(&self.central_method.to_le_bytes());
        zip.extend_from_slice(&[0; 4]);
        zip.extend_from_slice(&self.central_crc.to_le_bytes());
        zip.extend_from_slice(&compressed.to_le_bytes());
        zip.extend_from_slice(&size.to_le_bytes());
        zip.extend_from_slice(
            &u16::try_from(self.central_name.len())
                .unwrap()
                .to_le_bytes(),
        );
        zip.extend_from_slice(&u16::try_from(extra.len()).unwrap().to_le_bytes());
        zip.extend_from_slice(
            &u16::try_from(self.central_comment.len())
                .unwrap()
                .to_le_bytes(),
        );
        zip.extend_from_slice(&self.central_disk.to_le_bytes());
        zip.extend_from_slice(&[0; 6]);
        zip.extend_from_slice(&self.central_offset.to_le_bytes());
        zip.extend_from_slice(&self.central_name);
        zip.extend_from_slice(&extra);
        zip.extend_from_slice(&self.central_comment);
        let listed = zip.len() as u64 - central;
        if self.end64 {
            let at64 = zip.len() as u64;
            zip.extend_from_slice(END64);
            zip.extend_from_slice(&44_u64.to_le_bytes());
            zip.extend_from_slice(&[45, 3, 45, 0]);
            zip.extend_from_slice(&[0; 8]);
            zip.extend_from_slice(&1_u64.to_le_bytes());
            zip.extend_from_slice(&1_u64.to_le_bytes());
            zip.extend_from_slice(&self.end64_size.unwrap_or(listed).to_le_bytes());
            zip.extend_from_slice(&self.end64_offset.unwrap_or(central).to_le_bytes());
            zip.extend_from_slice(LOCATOR64);
            zip.extend_from_slice(&[0; 4]);
            zip.extend_from_slice(&self.end64_at.unwrap_or(at64).to_le_bytes());
            zip.extend_from_slice(&1_u32.to_le_bytes());
        }
        zip.extend_from_slice(END);
        zip.extend_from_slice(&[0; 4]);
        zip.extend_from_slice(&self.end_entries.0.to_le_bytes());
        zip.extend_from_slice(&self.end_entries.1.to_le_bytes());
        let (narrow_size, narrow_offset) = if self.end64 {
            (u32::MAX, u32::MAX)
        } else {
            (low(listed), low(central))
        };
        zip.extend_from_slice(&self.end_size.unwrap_or(narrow_size).to_le_bytes());
        zip.extend_from_slice(&self.end_offset.unwrap_or(narrow_offset).to_le_bytes());
        let comment_len = self
            .comment_len
            .unwrap_or(u16::try_from(self.comment.len()).unwrap());
        zip.extend_from_slice(&comment_len.to_le_bytes());
        zip.extend_from_slice(&self.comment);
        zip.extend_from_slice(&self.trailing);
        zip
    }
}

/// the builder writes what the zip crate reads back as the same file, so the cases below start
/// from a zip other readers take.
#[test]
fn the_crafted_zips_are_read_by_another_reader() {
    let csv = b"id,points\n1,87\n2,90\n".repeat(50);
    for (case, zip) in [
        ("plain", Zip::of("wine.csv", &csv)),
        ("stored", Zip::stored("wine.csv", &csv)),
        ("wide", Zip::of("wine.csv", &csv).wide()),
        ("streamed", Zip::of("wine.csv", &csv).streamed()),
    ] {
        let bytes = zip.bytes();
        let mut archive = ::zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        assert_eq!(archive.len(), 1, "{case}");
        let mut out = Vec::new();
        std::io::copy(&mut archive.by_index(0).unwrap(), &mut out).unwrap();
        assert_eq!(out, csv, "{case}");
    }
}
