//! a file its server sends as a zip of only that file, as kaggle sends a large dataset file. the
//! zip's central directory must name exactly that one file and agree with its local header before
//! anything comes out, and the file comes out through the guard every archive unpacks through, so
//! the archive limits, the ratio against bombs, the room on the cache's disk and a stop all hold.
//! the file's CRC-32 and size are checked as it comes out.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};

use super::guard::{Guard, Meter};
use super::{BUFFER, Limits, ZIPPED_DAMAGED_HELP};
use crate::cache::Cache;
use crate::error::{Error, Kind};

const LOCAL: &[u8; 4] = b"PK\x03\x04";
const CENTRAL: &[u8; 4] = b"PK\x01\x02";
const END: &[u8; 4] = b"PK\x05\x06";
const END64: &[u8; 4] = b"PK\x06\x06";
const LOCATOR64: &[u8; 4] = b"PK\x06\x07";
const DESCRIPTOR: &[u8; 4] = b"PK\x07\x08";
/// the extra field that holds a zip64 file's sizes and offset.
const ZIP64: u16 = 1;
/// a field of 32 bits that says its value is in the zip64 extra field.
const IN_ZIP64: u32 = u32::MAX;
const STORED: u16 = 0;
const DEFLATED: u16 = 8;
/// the flag that says the file's bytes are encrypted.
const ENCRYPTED: u16 = 1;
/// the flag that says the sizes and CRC-32 come after the bytes, in a data descriptor.
const DEFERRED: u16 = 1 << 3;
/// the end record and the longest comment it may have.
const END_MOST: u64 = 22 + 0xffff;

/// the one file of a zip, as its central directory states it and its local header agrees.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    /// the file's name in the zip.
    pub(crate) name: String,
    /// where its packed bytes start, and how many there are.
    data: u64,
    compressed: u64,
    /// what they unpack to: the file's size and CRC-32.
    pub(crate) size: u64,
    crc: u32,
    deflated: bool,
}

/// why a file did not come out of its zip.
#[derive(Debug)]
pub(crate) enum Failed {
    /// the zip is damaged, or its parts disagree: bytes joined from several answers can be why.
    Damaged(Error),
    /// a limit, the room on the disk, a stop or the disk itself ended it.
    Ended(Error),
}

/// the largest central directory a record of one file can make: its fixed part and three fields
/// of at most 65,535 bytes each.
const MOST_DIRECTORY: u64 = 46 + 3 * 0xffff;

#[cfg(test)]
thread_local! {
    /// the most one read of [`sole_entry`] asked for on this thread.
    static LARGEST_READ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// the file a zip of `len` bytes in `zip` holds, when it holds only one, named `path` or its last
/// part, as kaggle names the file in its zip of it. none when the bytes are not such a zip, as when
/// they are the file itself. fails when the zip names that file but its headers disagree.
pub(crate) fn sole_entry(zip: &File, len: u64, path: &str) -> Result<Option<Entry>, Failed> {
    let mut reader = zip.try_clone().map_err(|err| unread(&err))?;
    let total = len;
    let mut read = |at: u64, len: u64| -> Result<Option<Vec<u8>>, Failed> {
        #[cfg(test)]
        LARGEST_READ.with(|largest| largest.set(largest.get().max(len)));
        // a place the zip states past its end is no part of it, even one no seek can reach
        if at.checked_add(len).is_none_or(|end| end > total) {
            return Ok(None);
        }
        let len = usize::try_from(len).map_err(|_| unread(&io::ErrorKind::OutOfMemory.into()))?;
        let mut bytes = vec![0; len];
        reader
            .seek(SeekFrom::Start(at))
            .and_then(|_| reader.read_exact(&mut bytes))
            .map(|()| Some(bytes))
            .or_else(|err| match err.kind() {
                io::ErrorKind::UnexpectedEof => Ok(None),
                _ => Err(unread(&err)),
            })
    };
    if len < 22 || read(0, 4)?.as_deref() != Some(LOCAL) {
        return Ok(None);
    }
    let Some(directory) = directory(&mut read, len)?
        .filter(|directory| (46..=MOST_DIRECTORY).contains(&directory.size))
    else {
        return Ok(None);
    };
    let Some(central) = read(directory.offset, directory.size)? else {
        return Ok(None);
    };
    let Some(stated) = central_entry(&central) else {
        return Ok(None);
    };
    let last = path.rsplit('/').next().unwrap_or(path);
    if stated.name != path.as_bytes() && stated.name != last.as_bytes() {
        return Ok(None);
    }
    // the zip names the file asked for, so from here on any fault is the zip's
    let name = String::from_utf8_lossy(&stated.name).into_owned();
    let damaged = |why: &str| Failed::Damaged(damaged(&name, why));
    let (size, compressed, offset) = stated
        .sizes()
        .ok_or_else(|| damaged("its zip64 sizes are missing"))?;
    if stated.disk != 0 {
        return Err(damaged("its file starts on another disk of a zip in parts"));
    }
    if offset != 0 {
        return Err(damaged("its file does not start the zip"));
    }
    if stated.flags & ENCRYPTED != 0 {
        return Err(damaged("its file is encrypted"));
    }
    if stated.method != STORED && stated.method != DEFLATED {
        return Err(damaged(&format!(
            "its file is packed with method {}, where fetchloom takes out only deflate",
            stated.method
        )));
    }
    let data = local_agrees(
        &mut read,
        len,
        &stated,
        (size, compressed),
        directory.offset,
    )?;
    Ok(Some(Entry {
        name,
        data,
        compressed,
        size,
        crc: stated.crc,
        deflated: stated.method == DEFLATED,
    }))
}

/// where the file's packed bytes start, once the local header of a zip of `len` bytes, which `read`
/// reads, agrees with what the central directory `stated` of it, its sizes included, and the
/// bytes, with any data descriptor after them, end where the central directory starts, at
/// `directory`. else why not.
fn local_agrees(
    read: &mut impl FnMut(u64, u64) -> Result<Option<Vec<u8>>, Failed>,
    len: u64,
    stated: &Stated,
    (size, compressed): (u64, u64),
    directory: u64,
) -> Result<u64, Failed> {
    let name = String::from_utf8_lossy(&stated.name);
    let damaged = |why: &str| Failed::Damaged(damaged(&name, why));
    let local = read(0, 30)?.ok_or_else(|| damaged("its local header is cut short"))?;
    let field = |at: usize| u16::from_le_bytes([local[at], local[at + 1]]);
    let word =
        |at: usize| u32::from_le_bytes([local[at], local[at + 1], local[at + 2], local[at + 3]]);
    let (named, extra) = (u64::from(field(26)), u64::from(field(28)));
    let local_name = read(30, named)?.ok_or_else(|| damaged("its local header is cut short"))?;
    let local_extra =
        read(30 + named, extra)?.ok_or_else(|| damaged("its local header is cut short"))?;
    if local_name != stated.name || field(6) != stated.flags || field(8) != stated.method {
        return Err(damaged("its local header and central directory disagree"));
    }
    let data = 30 + named + extra;
    let wide = word(18) == IN_ZIP64 || word(22) == IN_ZIP64;
    let end = data
        .checked_add(compressed)
        .ok_or_else(|| damaged("its sizes overflow"))?;
    let after = if stated.flags & DEFERRED == 0 {
        let sizes = if wide {
            let sizes = extra_field(&local_extra, ZIP64)
                .filter(|sizes| sizes.len() >= 16)
                .ok_or_else(|| damaged("its local header's zip64 sizes are missing"))?;
            (le64(&sizes[..8]), le64(&sizes[8..16]))
        } else {
            (u64::from(word(22)), u64::from(word(18)))
        };
        if word(14) != stated.crc || sizes != (size, compressed) {
            return Err(damaged("its local header and central directory disagree"));
        }
        end
    } else {
        // the descriptor's sizes take 8 bytes each when the file is a zip64 one
        let wide = wide || extra_field(&local_extra, ZIP64).is_some();
        let longest = if wide { 24 } else { 16 };
        let descriptor = read(end, longest.min(len.saturating_sub(end)))?
            .ok_or_else(|| damaged("its data descriptor is cut short"))?;
        let signed = usize::from(descriptor.starts_with(DESCRIPTOR)) * 4;
        let take = |at: usize, bytes: usize| descriptor.get(signed + at..signed + at + bytes);
        let (crc, packed, unpacked) = if wide {
            (take(0, 4), take(4, 8).map(le64), take(12, 8).map(le64))
        } else {
            (
                take(0, 4),
                take(4, 4).map(|bytes| u64::from(le32(bytes))),
                take(8, 4).map(|bytes| u64::from(le32(bytes))),
            )
        };
        let length = if wide { 20 } else { 12 };
        if crc.map(le32) != Some(stated.crc) || (packed, unpacked) != (Some(compressed), Some(size))
        {
            return Err(damaged(
                "its data descriptor and central directory disagree",
            ));
        }
        end + (signed + length) as u64
    };
    if after != directory {
        return Err(damaged(
            "its file's bytes and central directory overlap or leave a gap",
        ));
    }
    Ok(data)
}

/// where a zip's central directory is and how long, from its end record, when it holds one entry.
struct Directory {
    offset: u64,
    size: u64,
}

/// the central directory of a zip of `len` bytes, which `read` reads, when its end record says it
/// lists one entry on one disk and ends where the end records start.
fn directory(
    read: &mut impl FnMut(u64, u64) -> Result<Option<Vec<u8>>, Failed>,
    len: u64,
) -> Result<Option<Directory>, Failed> {
    let start = len.saturating_sub(END_MOST);
    let Some(tail) = read(start, len - start)? else {
        return Ok(None);
    };
    // the end record is the last one whose comment runs exactly to the end
    let Some(at) = (0..=tail.len() - 22).rev().find(|&at| {
        tail[at..].starts_with(END)
            && usize::from(u16::from_le_bytes([tail[at + 20], tail[at + 21]]))
                == tail.len() - at - 22
    }) else {
        return Ok(None);
    };
    let record = &tail[at..at + 22];
    let field = |at: usize| u16::from_le_bytes([record[at], record[at + 1]]);
    let (disk, first, here, entries) = (field(4), field(6), field(8), field(10));
    let (mut size, mut offset) = (
        u64::from(le32(&record[12..16])),
        u64::from(le32(&record[16..20])),
    );
    let mut ends = start + at as u64;
    let located = at
        .checked_sub(20)
        .map(|locator| &tail[locator..at])
        .filter(|locator| locator.starts_with(LOCATOR64));
    if let Some(locator) = located {
        let at64 = le64(&locator[8..16]);
        let Some(record) = read(at64, 56)? else {
            return Ok(None);
        };
        if !record.starts_with(END64)
            || le32(&record[16..20]) != 0
            || le32(&record[20..24]) != 0
            || le64(&record[24..32]) != 1
            || le64(&record[32..40]) != 1
        {
            return Ok(None);
        }
        (size, offset, ends) = (le64(&record[40..48]), le64(&record[48..56]), at64);
    } else if (disk, first, here, entries) != (0, 0, 1, 1) {
        return Ok(None);
    }
    Ok((offset.checked_add(size) == Some(ends)).then_some(Directory { offset, size }))
}

/// a central directory's record of its one file, as it states it.
struct Stated {
    flags: u16,
    method: u16,
    crc: u32,
    size: u32,
    compressed: u32,
    offset: u32,
    disk: u16,
    name: Vec<u8>,
    extra: Vec<u8>,
}

impl Stated {
    /// the file's size, its packed size and where its local header is, from the zip64 extra field
    /// for those its fields of 32 bits leave there.
    fn sizes(&self) -> Option<(u64, u64, u64)> {
        let (wide, _) = extra_field(&self.extra, ZIP64)
            .unwrap_or_default()
            .as_chunks::<8>();
        let mut wide = wide.iter();
        let mut widen = |narrow: u32| match narrow {
            IN_ZIP64 => wide.next().map(|bytes| u64::from_le_bytes(*bytes)),
            narrow => Some(u64::from(narrow)),
        };
        Some((
            widen(self.size)?,
            widen(self.compressed)?,
            widen(self.offset)?,
        ))
    }
}

/// the record of the one file a central directory of exactly that record lists.
fn central_entry(central: &[u8]) -> Option<Stated> {
    if central.len() < 46 || !central.starts_with(CENTRAL) {
        return None;
    }
    let field = |at: usize| u16::from_le_bytes([central[at], central[at + 1]]);
    let (named, extra, comment) = (
        usize::from(field(28)),
        usize::from(field(30)),
        usize::from(field(32)),
    );
    if 46 + named + extra + comment != central.len() {
        return None;
    }
    Some(Stated {
        flags: field(8),
        method: field(10),
        crc: le32(&central[16..20]),
        compressed: le32(&central[20..24]),
        size: le32(&central[24..28]),
        disk: field(34),
        offset: le32(&central[42..46]),
        name: central[46..46 + named].to_vec(),
        extra: central[46 + named..46 + named + extra].to_vec(),
    })
}

/// the data of the extra field `id` among `extra`'s fields.
fn extra_field(mut extra: &[u8], id: u16) -> Option<&[u8]> {
    while extra.len() >= 4 {
        let (field, len) = (
            u16::from_le_bytes([extra[0], extra[1]]),
            usize::from(u16::from_le_bytes([extra[2], extra[3]])),
        );
        let data = extra.get(4..4 + len)?;
        if field == id {
            return Some(data);
        }
        extra = &extra[4 + len..];
    }
    None
}

fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn le64(bytes: &[u8]) -> u64 {
    let mut wide = [0; 8];
    wide.copy_from_slice(&bytes[..8]);
    u64::from_le_bytes(wide)
}

fn damaged(name: &str, why: &str) -> Error {
    Error::new(
        Kind::SourceInvalid,
        format!("the zip the data site sent of \"{name}\" is damaged: {why}"),
    )
    .help(ZIPPED_DAMAGED_HELP)
}

fn unread(err: &io::Error) -> Failed {
    Failed::Ended(Error::io("could not read a download in the cache", err))
}

/// takes the file `entry` describes out of the zip of `len` bytes in `zip`, into `to`, within
/// `limits` and the room on the cache's disk beside the zip, until `watch` says to stop. the file
/// must unpack to the size and CRC-32 the zip states, from exactly the bytes it states.
pub(crate) fn take_out(
    cache: &Cache,
    (zip, len): (&File, u64),
    entry: &Entry,
    limits: &Limits,
    watch: &dyn Fn(u64) -> bool,
    to: &mut dyn Write,
) -> Result<(), Failed> {
    let meter = Meter::default();
    meter.cap_at(entry.compressed);
    let filesystem = crate::space::Filesystem::of(&cache.root().join("tmp"));
    let room = cache.share_room();
    // a room measured now already leaves out the zip, which is on the disk
    let beside = if room.measured_now() { 0 } else { len };
    let mut guard = Guard::new(limits, watch, &meter)
        .zipped()
        .writing_to(cache.root(), filesystem)
        .with_room(cache.root(), &room)
        .beside(beside);
    guard.entry().map_err(Failed::Ended)?;
    guard.fits(&entry.name, entry.size).map_err(Failed::Ended)?;
    let mut packed = zip.try_clone().map_err(|err| unread(&err))?;
    packed
        .seek(SeekFrom::Start(entry.data))
        .map_err(|err| unread(&err))?;
    let counted = Counted {
        inner: packed.take(entry.compressed),
        meter: &meter,
    };
    let mut reader = BufReader::with_capacity(BUFFER, counted);
    let decoded: Box<dyn Read + '_> = if entry.deflated {
        Box::new(flate2::bufread::DeflateDecoder::new(&mut reader))
    } else {
        Box::new(&mut reader)
    };
    let mut checked = Checked {
        // a byte past the stated size is enough to tell it is larger
        inner: decoded.take(entry.size.saturating_add(1)),
        crc: flate2::Crc::new(),
        amount: 0,
        failed: false,
    };
    let mut buffer = vec![0; 4 * BUFFER];
    let mut filled = Filled {
        inner: &mut checked,
        failure: None,
    };
    if let Err(error) = guard.copy(&entry.name, &mut filled, to, &mut buffer) {
        // a decoder's refusal is the zip's fault; the disk's and the limits' are not
        return Err(if checked.failed && error.kind == Kind::SourceInvalid {
            Failed::Damaged(error)
        } else {
            Failed::Ended(error)
        });
    }
    guard.check_stopped().map_err(Failed::Ended)?;
    let (crc, written) = (checked.crc.sum(), checked.amount);
    drop(checked);
    // bytes the buffer took but the decoder never read are left over as much as unread ones
    let left = reader.buffer().len() as u64 + reader.into_inner().inner.limit();
    let damaged = |why: &str| Failed::Damaged(damaged(&entry.name, why));
    if written != entry.size {
        return Err(damaged(&format!(
            "its file unpacks to more or fewer bytes than the {} it states",
            entry.size
        )));
    }
    if crc != entry.crc {
        return Err(damaged("its file's CRC-32 is not the one it states"));
    }
    if left != 0 {
        return Err(damaged("its file ends before its packed bytes do"));
    }
    meter.read_to_end();
    room.keep();
    Ok(())
}

/// the packed bytes read from the zip, counted against the ratio.
struct Counted<'m, R> {
    inner: R,
    meter: &'m Meter,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buffer)?;
        self.meter.count(read);
        Ok(read)
    }
}

/// the unpacked bytes, their CRC-32 taken as they pass, and whether the decoder failed.
struct Checked<'r> {
    inner: io::Take<Box<dyn Read + 'r>>,
    crc: flate2::Crc,
    amount: u64,
    failed: bool,
}

impl Read for Checked<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.inner.read(buffer) {
            Ok(read) => {
                self.crc.update(&buffer[..read]);
                self.amount += read as u64;
                Ok(read)
            }
            Err(err) => {
                self.failed |= err.kind() != io::ErrorKind::Interrupted;
                Err(err)
            }
        }
    }
}

/// reads until the buffer is full or the bytes end, so each write to the disk is a whole buffer,
/// not the few kilobytes a decoder hands out at a time. an error after some bytes waits for the
/// next read, so those bytes are counted first.
struct Filled<'r, R> {
    inner: &'r mut R,
    failure: Option<io::Error>,
}

impl<R: Read> Read for Filled<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if let Some(failure) = self.failure.take() {
            return Err(failure);
        }
        let mut filled = 0;
        while filled < buffer.len() {
            match self.inner.read(&mut buffer[filled..]) {
                Ok(0) => break,
                Ok(read) => filled += read,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) if filled == 0 => return Err(err),
                Err(err) => {
                    self.failure = Some(err);
                    break;
                }
            }
        }
        Ok(filled)
    }
}

#[cfg(test)]
pub(crate) mod crafted;
#[cfg(test)]
mod crafted_tests;
#[cfg(test)]
mod tests;

/// the cache's way to take a file out of a zip of only it, within `limits`.
pub(crate) struct Zips {
    pub(crate) limits: Limits,
}

impl crate::cache::SoleFiles for Zips {
    fn sole<'z>(
        &'z self,
        file: &'z File,
        len: u64,
        path: &str,
    ) -> Result<Option<Box<dyn crate::cache::SoleFile + 'z>>, crate::cache::Refused> {
        Ok(sole_entry(file, len, path).map_err(refused)?.map(
            |entry| -> Box<dyn crate::cache::SoleFile + 'z> {
                Box::new(Found {
                    zips: self,
                    file,
                    len,
                    entry,
                })
            },
        ))
    }
}

struct Found<'z> {
    zips: &'z Zips,
    file: &'z File,
    len: u64,
    entry: Entry,
}

impl crate::cache::SoleFile for Found<'_> {
    fn size(&self) -> u64 {
        self.entry.size
    }

    fn write(
        &self,
        cache: &Cache,
        watch: &dyn Fn(u64) -> bool,
        to: &mut dyn Write,
    ) -> Result<(), crate::cache::Refused> {
        take_out(
            cache,
            (self.file, self.len),
            &self.entry,
            &self.zips.limits,
            watch,
            to,
        )
        .map_err(refused)
    }
}

fn refused(failed: Failed) -> crate::cache::Refused {
    match failed {
        Failed::Damaged(error) => crate::cache::Refused::Damaged(error),
        Failed::Ended(error) => crate::cache::Refused::Ended(error),
    }
}
