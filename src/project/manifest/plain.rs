//! data.toml read without a TOML parser, for a settled sync whose file holds only what `add`
//! writes, and the memory each way of reading it takes, which a container's room is checked against.

use std::collections::BTreeMap;
use std::ops::Range;

use toml_edit::{Item, Table, TableLike};

use super::{DATA_DIR, Entry, FILE, Lines, Manifest, Members, Source, required};
use crate::glob::Glob;
use crate::name;

/// data.toml as a settled sync reads it, when it holds only what `add` writes for a dataset of
/// one ref: `[datasets.<name>]` tables of a `ref`, blank lines and comments, below a
/// `required_version` this fetchloom is in. it reads them without a TOML parser, and only where
/// [`Manifest::parse`] would read the same. none for anything else. an entry keeps no select its
/// link implies and cites no line, so a sync that finds anything to do parses data.toml whole.
pub(crate) fn read_plain(text: &str) -> Option<Manifest> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut datasets = BTreeMap::new();
    let mut open: Option<(String, Option<String>)> = None;
    let mut required = false;
    for line in plain_lines(text) {
        match plain_line(line)? {
            Plain::Nothing => {}
            Plain::Table(name) => {
                put_plain(&mut datasets, open.take())?;
                if datasets.contains_key(name) {
                    return None;
                }
                open = Some((name.to_owned(), None));
            }
            Plain::Ref(value) => {
                let (_, reference) = open.as_mut()?;
                if reference.is_some() {
                    return None;
                }
                *reference = Some(value.to_owned());
            }
            // above the tables, only a range the parser lets this fetchloom through
            Plain::Required(range) => {
                if open.is_some() || required || !allowed(range) {
                    return None;
                }
                required = true;
            }
        }
    }
    put_plain(&mut datasets, open)?;
    Some(Manifest {
        data_dir: DATA_DIR.to_owned(),
        datasets,
    })
}

/// adds a dataset [`read_plain`] read, its name and ref, to `datasets`; none when it has no ref,
/// which only the parser's error answers.
fn put_plain(
    datasets: &mut BTreeMap<String, Entry>,
    read: Option<(String, Option<String>)>,
) -> Option<()> {
    let Some((name, reference)) = read else {
        return Some(());
    };
    let source = Source {
        reference: reference?,
        select: Vec::new(),
        exclude: Vec::new(),
        extract: true,
        decompress: false,
        members: Members::new(),
        web_page: false,
    };
    datasets.insert(
        name,
        Entry {
            source,
            copy: false,
            path: None,
            at: None,
            place: true,
            lines: Lines::default(),
        },
    );
    Some(())
}

/// one line of data.toml of a kind `add` writes, as [`plain_line`] reads it.
enum Plain<'t> {
    /// a blank line or a comment.
    Nothing,
    /// `[datasets.<name>]`, of a bare name that is a valid dataset name.
    Table(&'t str),
    /// `ref = "<reference>"`, a string with no escape, quote or control character, trimmed.
    Ref(&'t str),
    /// `required_version = "<range>"`, a string of the same kind, untrimmed.
    Required(&'t str),
}

/// the lines of data.toml's `text` without their endings: a carriage return ends a line only
/// before a line feed, as the parser reads it.
fn plain_lines(text: &str) -> impl Iterator<Item = &str> {
    text.split_inclusive('\n').map(|line| {
        line.strip_suffix('\n')
            .map_or(line, |line| line.strip_suffix('\r').unwrap_or(line))
    })
}

/// `line` as one of the kinds `add` writes, which the parser reads alike; none for any other.
fn plain_line(line: &str) -> Option<Plain<'_>> {
    let line = line.trim_matches([' ', '\t']);
    if line.is_empty() {
        return Some(Plain::Nothing);
    }
    if line.starts_with('#') {
        return (!line.contains(|c: char| c.is_control() && c != '\t')).then_some(Plain::Nothing);
    }
    if let Some(name) = line
        .strip_prefix("[datasets.")
        .and_then(|rest| rest.strip_suffix(']'))
    {
        // a bare key of valid name characters, so no quote, dot or space can nest a table
        let bare = name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
        return (bare && name::dataset_name_problem(name).is_none()).then_some(Plain::Table(name));
    }
    if let Some(reference) = plain_string(line, "ref") {
        let reference = reference.trim();
        return (!reference.is_empty()).then_some(Plain::Ref(reference));
    }
    plain_string(line, required::KEY).map(Plain::Required)
}

/// whether `range`, a `required_version`, is a range of versions this fetchloom is in.
fn allowed(range: &str) -> bool {
    required::Range::parse(range)
        .is_ok_and(|range| range.verdict(required::RUNNING) == required::Verdict::Allowed)
}

/// the text of `line` when it is `key = "<text>"`, a string with no escape, quote or control
/// character, which is its own text.
fn plain_string<'t>(line: &'t str, key: &str) -> Option<&'t str> {
    let value = line
        .strip_prefix(key)?
        .strip_prefix(" = \"")?
        .strip_suffix('"')?;
    (!value.contains(['"', '\\']) && !value.contains(char::is_control)).then_some(value)
}

/// how many datasets data.toml's `text` holds when every line is one [`plain_line`] reads, in
/// the order `add` writes them: a `required_version` this fetchloom is in above the tables, once
/// at most, and a ref in each table, once, no name twice. none for any other text.
pub(super) fn plain_count(text: &str) -> Option<usize> {
    let mut count = 0;
    let mut open = false;
    let mut required = false;
    let mut last: Option<&str> = None;
    let mut ascending = true;
    for line in plain_lines(text) {
        match plain_line(line)? {
            Plain::Nothing => {}
            Plain::Table(name) => {
                if open {
                    return None;
                }
                ascending &= last.is_none_or(|last| last < name);
                last = Some(name);
                count += 1;
                open = true;
            }
            Plain::Ref(_) if open => open = false,
            Plain::Ref(_) => return None,
            Plain::Required(range) => {
                if count > 0 || required || !allowed(range) {
                    return None;
                }
                required = true;
            }
        }
    }
    if open {
        return None;
    }
    // names out of order are sorted to find one written twice, which only the parser refuses
    if !ascending {
        let mut names: Vec<&str> = plain_lines(text)
            .filter_map(|line| match plain_line(line) {
                Some(Plain::Table(name)) => Some(name),
                _ => None,
            })
            .collect();
        names.sort_unstable();
        if names.windows(2).any(|pair| pair[0] == pair[1]) {
            return None;
        }
    }
    Some(count)
}

/// [`read_counted`] of data.toml's `text` when [`plain_count`] reads it; none for any other text.
#[cfg(test)]
pub(crate) fn read_light(text: &str) -> Option<Manifest> {
    plain_count(text).map(|count| read_counted(text, count))
}

/// [`Manifest::parse`] of data.toml's `text`, with no byte-order mark, which holds only what `add`
/// writes, as [`plain_count`] found it with `count` datasets: the same manifest, each entry with
/// the select its link implies and its ref's line cited, read line by line with no TOML tree.
/// every line is checked before any is kept.
pub(super) fn read_counted(text: &str, count: usize) -> Manifest {
    let mut read = Vec::with_capacity(count);
    let mut open = None;
    for (at, line) in plain_lines(text).enumerate() {
        match plain_line(line) {
            Some(Plain::Table(name)) => open = Some(name),
            Some(Plain::Ref(reference)) => {
                if let Some(name) = open.take() {
                    read.push((name.to_owned(), light_entry(reference, at + 1)));
                }
            }
            _ => {}
        }
    }
    Manifest {
        data_dir: DATA_DIR.to_owned(),
        // made from the whole list, its nodes are full, not half full as one by one in order
        datasets: read.into_iter().collect(),
    }
}

/// the most memory the parser and the manifest made beside it took for one item of data.toml. an
/// item is a table, a key and its value, or a value in an array or an inline table. the figure is
/// the most among the shapes measured with `toml_edit` 0.25: 1,089 bytes for tables of dotted
/// keys and 1,066 for the tables `add` writes, with their manifest.
pub(super) const PER_ITEM: u64 = 1_100;

/// what the parser holds for each byte of the text while it reads it, items aside.
const PARSER_PER_BYTE: u64 = 8;

/// what [`read_counted`] takes a dataset at its peak: its entry in the list it makes and in the map
/// made from it, held together for a moment, its name, ref and cited line.
pub(super) const LIGHT_PER_DATASET: u64 = 1_100;

/// what the manifest holds of a dataset once read: its entry in the map, its name, ref and lines.
const HELD_PER_DATASET: u64 = 1_000;

/// what reading data.toml's `text` with the parser takes of memory at its peak, the text with it.
pub(crate) fn parse_weight(text: &str) -> u64 {
    let bytes = text.len() as u64;
    bytes
        .saturating_add(bytes.saturating_mul(PARSER_PER_BYTE))
        .saturating_add(items(text).saturating_mul(PER_ITEM))
}

/// what [`read_counted`] takes of memory at its peak for `count` datasets of data.toml's `text`.
pub(super) fn light_weight(text: &str, count: usize) -> u64 {
    (text.len() as u64).saturating_add((count as u64).saturating_mul(LIGHT_PER_DATASET))
}

/// what reading data.toml's `text` as [`read_plain`] reads it takes of memory at its peak: as
/// [`read_counted`], a dataset for each table it may hold.
pub(crate) fn plain_weight(text: &str) -> u64 {
    light_weight(text, text.matches("[datasets.").count())
}

/// what a merge keeps of data.toml's `text` once read, while it parses the next: its manifest
/// and each dataset's own text. that is about twice the text, plus [`HELD_PER_DATASET`] for each
/// dataset the text may hold. each dataset has an `=` of its own for its ref outside strings and
/// comments, so counting those bounds the datasets.
pub(crate) fn kept(text: &str) -> u64 {
    (text.len() as u64)
        .saturating_mul(2)
        .saturating_add(counted(text, b"=").saturating_mul(HELD_PER_DATASET))
}

/// what `manifest`, read from data.toml's `text`, holds with that text while the run goes on.
pub(crate) fn held(text: &str, manifest: &Manifest) -> u64 {
    (text.len() as u64)
        .saturating_add((manifest.datasets.len() as u64).saturating_mul(HELD_PER_DATASET))
}

/// an upper bound on how many items the parser builds from `text`. each table, key and value, and
/// each value in an array or inline table, takes a `=`, `[`, `{`, `,` or a dotted key's `.` of its
/// own outside strings and comments. counting those bounds the items.
pub(super) fn items(text: &str) -> u64 {
    counted(text, b"=[{,.")
}

/// how many bytes of `text` are one of `tokens`, outside strings and comments.
fn counted(text: &str, tokens: &[u8]) -> u64 {
    let bytes = text.as_bytes();
    let mut count = 0;
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        at = match byte {
            b'#' => bytes[at..]
                .iter()
                .position(|&byte| byte == b'\n')
                .map_or(bytes.len(), |end| at + end),
            b'"' | b'\'' => string_end(bytes, at),
            byte if tokens.contains(&byte) => {
                count += 1;
                at + 1
            }
            _ => at + 1,
        };
    }
    count
}

/// where the string that opens at `at` in `bytes` ends: past its closing quote, or at the end of
/// its line when a one-line string is left open. three quotes open and close a multi-line string,
/// and up to two more quotes beside the closing three belong to the string. a backslash escapes
/// the next byte in a string of `"`.
fn string_end(bytes: &[u8], at: usize) -> usize {
    let quote = bytes[at];
    let three = [quote; 3];
    let multi = bytes[at..].starts_with(&three);
    let mut next = at + if multi { 3 } else { 1 };
    while let Some(&byte) = bytes.get(next) {
        if quote == b'"' && byte == b'\\' {
            next += 2;
            continue;
        }
        if !multi && byte == b'\n' {
            return next;
        }
        if byte == quote && !multi {
            return next + 1;
        }
        if byte == quote && bytes[next..].starts_with(&three) {
            let mut end = next + 3;
            while end < next + 5 && bytes.get(end) == Some(&quote) {
                end += 1;
            }
            return end;
        }
        next += 1;
    }
    bytes.len()
}

/// the entry of a dataset whose table holds only its `reference`, on line `line` of data.toml,
/// as the parser reads it.
fn light_entry(reference: &str, line: usize) -> Entry {
    let mut lines = Lines::default();
    // a ref's line may hold a key, so it is cited by its number alone
    lines.insert("ref", format!("{FILE}:{line}"));
    Entry {
        source: Source {
            reference: reference.to_owned(),
            select: implied(reference),
            exclude: Vec::new(),
            extract: true,
            decompress: false,
            members: Members::new(),
            web_page: false,
        },
        copy: false,
        path: None,
        at: None,
        place: true,
        lines,
    }
}

/// the select patterns a link to one file or folder implies, as `add` writes it: that file, or
/// every file in that folder.
pub(super) fn implied(reference: &str) -> Vec<Glob> {
    let Ok(parsed) = crate::source::Reference::parse(reference) else {
        return Vec::new();
    };
    parsed
        .select()
        .iter()
        .filter_map(|pattern| Glob::new(pattern).ok())
        .collect()
}

/// where data.toml may hold a secret, sorted and merged: each ref, whose query can carry a key.
/// a message cites such a line by number alone.
pub(super) fn private(root: &Table) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let datasets = root.get("datasets").and_then(Item::as_table_like);
    for (_, entry) in datasets.into_iter().flat_map(TableLike::iter) {
        let Some(entry) = entry.as_table_like() else {
            continue;
        };
        spans.extend(entry.get("ref").and_then(Item::span));
    }
    spans.sort_unstable_by_key(|span| span.start);
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(spans.len());
    for span in spans {
        match merged.last_mut() {
            Some(last) if span.start <= last.end => last.end = last.end.max(span.end),
            _ => merged.push(span),
        }
    }
    merged
}

/// the most columns a line of data.toml that is not valid TOML shows.
const CITED_LINE: usize = 80;

/// what ends a word of a TOML line that could be a link. a link may hold any other of TOML's
/// marks, as `=`, `,` or `[` in its query.
const BETWEEN_WORDS: [char; 4] = [' ', '\t', '"', '\''];

/// `line`, of a data.toml that is not valid TOML, as a message may show it: each word that could
/// be a link masked as a typed link is, and cut to [`CITED_LINE`] columns. none for a line with
/// an escape or a control character, which could spell a secret or rewrite the terminal, and for
/// one that is no table, comment or key, empty ones included.
pub(super) fn masked_line(line: &str) -> Option<String> {
    if line.contains('\\') || line.chars().any(|c| c.is_control() && c != '\t') {
        return None;
    }
    // a line that is no table, comment or key may be the rest of a link cut from its key, which
    // no mask would know as one
    let key = line.split_once('=').map(|(key, _)| key.trim());
    let shaped = line.starts_with(['[', '#'])
        || key.is_some_and(|key| {
            !key.is_empty()
                && key
                    .chars()
                    .all(|c| c.is_alphanumeric() || "_-. \"'".contains(c))
        });
    if !shaped {
        return None;
    }
    let mut shown = String::with_capacity(line.len());
    let mut rest = line;
    while !rest.is_empty() {
        let (word, after) = rest.split_at(rest.find(BETWEEN_WORDS).unwrap_or(rest.len()));
        if word.contains([':', '@', '?', '#', '%']) {
            shown.push_str(&crate::shown::mask_typed(word));
        } else {
            shown.push_str(word);
        }
        let between = after.chars().next().map_or(0, char::len_utf8);
        shown.push_str(&after[..between]);
        rest = &after[between..];
    }
    Some(crate::units::clip(&shown, CITED_LINE, "…"))
}
