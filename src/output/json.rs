//! the JSON a command prints on stdout, kept in pieces so a large document is never one
//! allocation, with every non-ASCII character escaped.

use std::io::Write;

use serde::Serialize;

/// a JSON document in pieces of at most 1 MiB: one growing buffer copies itself at each doubling,
/// and the musl build's allocator keeps freed memory for a second, so the copies add to the peak.
#[derive(Default)]
pub(super) struct Pieces {
    pub(super) full: Vec<Vec<u8>>,
    pub(super) current: Vec<u8>,
}

impl Pieces {
    #[cold]
    fn spill(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let room = self.current.capacity() - self.current.len();
            if room == 0 {
                let size = if self.current.capacity() == 0 {
                    8 << 10
                } else {
                    1 << 20
                };
                let done = std::mem::replace(&mut self.current, Vec::with_capacity(size));
                if !done.is_empty() {
                    self.full.push(done);
                }
                continue;
            }
            let take = room.min(bytes.len());
            self.current.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
        }
    }

    pub(super) fn slices(&self) -> impl Iterator<Item = &[u8]> {
        self.full
            .iter()
            .chain(std::iter::once(&self.current))
            .map(Vec::as_slice)
    }
}

impl From<Vec<u8>> for Pieces {
    fn from(whole: Vec<u8>) -> Pieces {
        Pieces {
            full: Vec::new(),
            current: whole,
        }
    }
}

impl Write for Pieces {
    #[inline]
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.write_all(bytes)?;
        Ok(bytes.len())
    }

    #[inline]
    fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        if bytes.len() <= self.current.capacity() - self.current.len() {
            self.current.extend_from_slice(bytes);
        } else {
            self.spill(bytes);
        }
        Ok(())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `json` as it goes to a terminal, with c1 and bidi controls, which a terminal may act on or show
/// out of order, written as `\u` escapes, which json holds only in strings and reads back alike.
/// `document` as `--json` prints it, `indented` for a person at a terminal, in ASCII alone.
pub(super) fn encoded(document: &impl Serialize, indented: bool) -> serde_json::Result<Pieces> {
    let mut pieces = Pieces::default();
    if indented {
        let formatter = Ascii(serde_json::ser::PrettyFormatter::new());
        document.serialize(&mut serde_json::Serializer::with_formatter(
            &mut pieces,
            formatter,
        ))?;
    } else {
        let formatter = Ascii(serde_json::ser::CompactFormatter);
        document.serialize(&mut serde_json::Serializer::with_formatter(
            &mut pieces,
            formatter,
        ))?;
    }
    Ok(pieces)
}

/// the JSON a formatter writes, with each character past ASCII as `\uXXXX`, a surrogate pair past
/// U+FFFF: a reader that decodes stdout with another code page, as powershell 5.1 does with the
/// console's, reads the same document, and no control or bidi mark reaches a terminal raw.
struct Ascii<F>(F);

impl<F: serde_json::ser::Formatter> serde_json::ser::Formatter for Ascii<F> {
    fn write_string_fragment<W>(&mut self, writer: &mut W, fragment: &str) -> std::io::Result<()>
    where
        W: ?Sized + Write,
    {
        let mut plain = 0;
        for (at, c) in fragment.char_indices() {
            if c.is_ascii() {
                continue;
            }
            writer.write_all(&fragment.as_bytes()[plain..at])?;
            for unit in c.encode_utf16(&mut [0; 2]) {
                write!(writer, "\\u{unit:04x}")?;
            }
            plain = at + c.len_utf8();
        }
        writer.write_all(&fragment.as_bytes()[plain..])
    }

    fn begin_array<W: ?Sized + Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        self.0.begin_array(writer)
    }

    fn end_array<W: ?Sized + Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        self.0.end_array(writer)
    }

    fn begin_array_value<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> std::io::Result<()> {
        self.0.begin_array_value(writer, first)
    }

    fn end_array_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        self.0.end_array_value(writer)
    }

    fn begin_object<W: ?Sized + Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        self.0.begin_object(writer)
    }

    fn end_object<W: ?Sized + Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        self.0.end_object(writer)
    }

    fn begin_object_key<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> std::io::Result<()> {
        self.0.begin_object_key(writer, first)
    }

    fn end_object_key<W: ?Sized + Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        self.0.end_object_key(writer)
    }

    fn begin_object_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        self.0.begin_object_value(writer)
    }

    fn end_object_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        self.0.end_object_value(writer)
    }
}
