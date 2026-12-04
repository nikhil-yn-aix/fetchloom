//! file and folder names that windows and linux can both store.

use std::borrow::Cow;

use icu_normalizer::properties::CanonicalCombiningClassMapBorrowed;
use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};
use percent_encoding::percent_decode_str;
use url::Url;

/// the longest name kept, in bytes. most filesystems stop at 255.
const LONGEST: usize = 200;

/// the longest path a file may have, in bytes, as an archive's member, a listed file, an imported
/// file or a folder's entry: linux takes no longer one. data.lock keeps no more either.
pub(crate) const LONGEST_PATH: usize = 4096;

/// the longest link a listed file may have, in bytes, far past what servers take in a request.
/// with [`LONGEST_PATH`] it keeps a cloned data.lock part of long rows, a few bytes each once
/// compressed, from asking for gigabytes.
pub(crate) const LONGEST_URL: usize = 64 << 10;

/// the most characters a dataset name has.
pub(crate) const DATASET_NAME_MOST: usize = 64;

/// a name a server or a link suggested, made safe to create anywhere. only its last path part is
/// kept, the characters windows refuses are replaced, and the names windows reserves and those of
/// a repository's metadata, which no project holds, are avoided.
pub(crate) fn sanitize(raw: &str) -> Option<String> {
    if raw.contains(is_bidi_control) {
        return None;
    }
    let last = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    let replaced: String = last
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    // windows drops trailing dots and spaces, so two different names could become one. cutting a
    // long name can leave new ones at its end, so they go again once it is short
    let trimmed = replaced.trim().trim_end_matches(['.', ' ']);
    let name = shorten(trimmed);
    let name = name.trim_end_matches(['.', ' ']);
    if name.is_empty() {
        return None;
    }
    Some(
        if is_reserved_on_windows(name) || metadata(name).is_some() {
            format!("_{name}")
        } else {
            name.to_owned()
        },
    )
}

/// the name of the file a URL points at: its last path segment, decoded.
pub(crate) fn from_url(url: &Url) -> Option<String> {
    let segment = url.path_segments()?.rfind(|segment| !segment.is_empty())?;
    sanitize(&percent_decode_str(segment).decode_utf8_lossy())
}

/// a dataset name made from free text: lowercase letters, digits, `-` and `_`, at most 40, cut at
/// a near word break, accents dropped as `ï` becomes `i`, and `-data` after a windows device name.
pub(crate) fn dataset_name(text: &str) -> Option<String> {
    let mut name = String::with_capacity(text.len());
    for c in plain_letters(text).chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' {
            name.push(c);
        } else if !name.ends_with('-') {
            name.push('-');
        }
    }
    // a name may not start with `_`, as a hidden `_data.csv` would make it
    let mut name = name
        .trim_start_matches(['-', '_'])
        .trim_end_matches('-')
        .to_owned();
    if name.len() > 40 {
        // names are ascii here, so byte offsets are character offsets
        let cut = name[..=40].rfind('-').filter(|&at| at >= 20).unwrap_or(40);
        name.truncate(cut);
        let kept = name.trim_end_matches('-').len();
        name.truncate(kept);
    }
    (!name.is_empty()).then(|| unreserved(name))
}

/// `name`, with `-data` after it where windows keeps it for a device.
fn unreserved(name: String) -> String {
    if is_reserved_on_windows(&name) {
        format!("{name}-data")
    } else {
        name
    }
}

/// words a cut title should not end on.
const DANGLING: [&str; 13] = [
    "a", "an", "and", "at", "by", "for", "from", "in", "of", "on", "the", "to", "with",
];

/// a dataset name made from a title: its first four words at most, 32 characters, no dangling
/// "and" or "of"; a longer first word is cut as [`dataset_name`] cuts any text.
pub(crate) fn title_name(title: &str) -> Option<String> {
    let lower = plain_letters(title);
    let words = lower
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
        .map(|word| word.trim_start_matches('_'))
        .filter(|word| !word.is_empty());
    let mut kept: Vec<&str> = Vec::new();
    let mut length = 0;
    for word in words {
        let grown = length + usize::from(!kept.is_empty()) + word.len();
        if kept.len() == 4 || grown > 32 {
            break;
        }
        kept.push(word);
        length = grown;
    }
    while kept.len() > 1 && kept.last().is_some_and(|word| DANGLING.contains(word)) {
        kept.pop();
    }
    if kept.is_empty() {
        return dataset_name(title);
    }
    Some(unreserved(kept.join("-")))
}

/// a dataset name made from a reference without its version: its last part, as iris for
/// hf:datasets/scikit-learn/iris, with the parts before it taken one at a time until the name
/// holds a letter, as pdf-2401 for `gs://arxiv-dataset/arxiv/arxiv/pdf/2401/`.
pub(crate) fn reference_name(reference: &str) -> Option<String> {
    let bare = reference.split('@').next().unwrap_or(reference);
    let parts: Vec<&str> = bare
        .split(['/', ':'])
        .filter(|part| !part.is_empty())
        .collect();
    for start in (0..parts.len()).rev() {
        if parts[start].chars().any(|c| c.is_ascii_alphabetic())
            && let Some(name) = dataset_name(&parts[start..].join("-"))
        {
            return Some(name);
        }
    }
    dataset_name(bare)
}

pub(crate) fn is_dataset_name(text: &str) -> bool {
    dataset_name_problem(text).is_none()
}

/// why `text` cannot be a dataset name, in plain words. a name is a folder on every machine, so
/// it keeps to characters every filesystem stores alike and avoids windows' device names.
pub(crate) fn dataset_name_problem(text: &str) -> Option<String> {
    let count = text.chars().count();
    if count == 0 {
        return Some("it is empty".to_owned());
    }
    if count > DATASET_NAME_MOST {
        return Some(format!(
            "it has {count} characters, and the most is {DATASET_NAME_MOST}"
        ));
    }
    let mut capitals = false;
    let mut spaces = 0;
    let mut others: Vec<char> = Vec::new();
    for c in text.chars() {
        match c {
            'a'..='z' | '0'..='9' | '-' | '_' => {}
            'A'..='Z' => capitals = true,
            ' ' => spaces += 1,
            other if !others.contains(&other) => others.push(other),
            _ => {}
        }
    }
    let mut held: Vec<String> = Vec::new();
    if capitals {
        held.push("capital letters".to_owned());
    }
    match spaces {
        0 => {}
        1 => held.push("a space".to_owned()),
        _ => held.push("spaces".to_owned()),
    }
    let shown = others.len().min(5);
    for &other in &others[..shown] {
        held.push(if is_control(other) {
            other.escape_unicode().to_string()
        } else {
            other.to_string()
        });
    }
    if others.len() > shown {
        held.push(format!(
            "{} more",
            crate::units::grouped((others.len() - shown) as u64)
        ));
    }
    if !held.is_empty() {
        return Some(format!("it holds {}", crate::units::listed(&held, "and")));
    }
    if text.starts_with(['-', '_']) {
        return Some("it does not start with a letter or a digit".to_owned());
    }
    is_reserved_on_windows(text)
        .then(|| "windows keeps it for a device, so it cannot be a folder there".to_owned())
}

/// `text` in lowercase with accents dropped, as `Ï` becomes `i`, and letters unicode does not
/// split spelled out, as `ß` becomes `ss`.
fn plain_letters(text: &str) -> String {
    let lower = text.to_lowercase();
    if lower.is_ascii() {
        return lower;
    }
    let marks = CanonicalCombiningClassMapBorrowed::new();
    let mut plain = String::with_capacity(lower.len());
    for c in DecomposingNormalizerBorrowed::new_nfd()
        .normalize(&lower)
        .chars()
        .filter(|&c| marks.get_u8(c) == 0)
    {
        match c {
            'ß' => plain.push_str("ss"),
            'æ' => plain.push_str("ae"),
            'œ' => plain.push_str("oe"),
            'þ' => plain.push_str("th"),
            'ø' => plain.push('o'),
            'đ' | 'ð' => plain.push('d'),
            'ł' => plain.push('l'),
            'ı' => plain.push('i'),
            other => plain.push(other),
        }
    }
    plain
}

/// the candidate closest to `word`, when it is close enough to be a likely typo.
pub(crate) fn closest<'a>(
    word: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let limit = (word.chars().count() / 3).max(1);
    candidates
        .into_iter()
        .map(|candidate| (distance(word, candidate), candidate))
        .filter(|(distance, _)| *distance <= limit)
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, candidate)| candidate)
}

/// the candidate closest to `word` when it is close enough to be a likely typo and no other is
/// as close. a candidate equal to `word` means `word` is no typo, so none is.
pub(crate) fn sole_closest<'a>(
    word: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let limit = (word.chars().count() / 3).max(1);
    let mut best: Option<(usize, &str)> = None;
    let mut tied = false;
    for candidate in candidates {
        let edits = distance(word, candidate);
        if edits == 0 {
            return None;
        }
        match best {
            _ if edits > limit => {}
            Some((nearest, _)) if edits > nearest => {}
            Some((nearest, _)) if edits == nearest => tied = true,
            _ => {
                best = Some((edits, candidate));
                tied = false;
            }
        }
    }
    best.filter(|_| !tied).map(|(_, candidate)| candidate)
}

/// the `most` candidates nearest to `word`, nearest first, however far that is.
pub(crate) fn nearest<'a>(
    word: &str,
    candidates: impl IntoIterator<Item = &'a str>,
    most: usize,
) -> Vec<&'a str> {
    let mut ranked: Vec<(usize, &str)> = candidates
        .into_iter()
        .map(|candidate| (distance(word, candidate), candidate))
        .collect();
    ranked.sort_unstable();
    ranked
        .into_iter()
        .take(most)
        .map(|(_, candidate)| candidate)
        .collect()
}

/// whether one typo, as [`distance`] counts them, turns `a` into `b`, found without its table since
/// every run asks it of each variable it starts with.
pub(crate) fn one_typo(a: &str, b: &str) -> bool {
    if a.chars().count().abs_diff(b.chars().count()) > 1 {
        return false;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[start..], &b[start..]);
    let end = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    match (&a[..a.len() - end], &b[..b.len() - end]) {
        ([_], [_] | []) | ([], [_]) => true,
        ([first, second], [other, another]) => first == another && second == other,
        _ => false,
    }
}

/// the number of edits that turn `a` into `b`: adding, dropping or changing a character, or
/// swapping two neighbours, the most common typo of all.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    // a swap of two neighbours reaches two rows back, so that row is kept as well
    let mut before = vec![0; b.len() + 1];
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut row = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        row[0] = i;
        for j in 1..=b.len() {
            let change = previous[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            row[j] = change.min(previous[j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                row[j] = row[j].min(before[j - 2] + 1);
            }
        }
        std::mem::swap(&mut before, &mut previous);
        std::mem::swap(&mut previous, &mut row);
    }
    previous[b.len()]
}

/// the file types a generated name leaves out, in lowercase: data, archives, documents, images,
/// sound, video and models. any other part after a dot stays, as the dots of `1706.03762v7` do.
const FILE_TYPES: &str = "7z arrow avi avro bam bdf bed bib bin bmp bz2 cel cif ckpt cram csv \
    czi dat data db dcm djvu doc docx dta edf eps epub fa faa fasta fastq fdt feather fif fits \
    flac fna fq geojson gff gguf gif gii gpkg grib grib2 gtf gz h5 h5ad hdf hdf5 htm html idat \
    ipynb joblib jpeg jpg json jsonl jsonld kml kmz las laz loom lz4 lzma m4a mat md mgz mkv mol \
    mol2 mov mp3 mp4 mrc msgpack mtx mzml nc nc4 ndjson nii npy npz nwb obj obo odp ods odt \
    ogg onnx orc owl parquet pdb pdf pickle pkl ply png por ppt pptx ps pt pth rar rda rdata rdf \
    rds root safetensors sam sas7bdat sav sdf shp snirf sql sqlite stl svg svs tab tar tex \
    tfrecord tfrecords tgz tif tiff tsv ttl txt txz vcf vhdr vmrk wav webm webp xls xlsx xml xpt \
    xyz xz yaml yml zip zst";

/// `name` without its last part after a dot, when that is a known file type. a name whose only
/// dot starts it, as `.hidden`, has none.
fn without_type(name: &str) -> Option<&str> {
    let (stem, kind) = name.rsplit_once('.')?;
    let known = FILE_TYPES
        .split_whitespace()
        .any(|known| kind.eq_ignore_ascii_case(known));
    (known && !stem.trim_start_matches('.').is_empty()).then_some(stem)
}

/// whether `name` ends with a known file type, as `visits.csv` and `scans.tar.gz` do.
pub(crate) fn has_file_type(name: &str) -> bool {
    without_type(name).is_some()
}

/// the compression types a file may take after its own, as `.gz` after `.csv`.
const COMPRESSIONS: [&str; 6] = ["bz2", "gz", "lz4", "lzma", "xz", "zst"];

/// the folder `get` makes for a file: its name without a known file type. it also drops the known
/// type before a compression type, or a `.tar` before any type. so `iris.csv` gets `iris`,
/// `x.csv.gz` gets `x`, `data.tar.gz` gets `data` and `1706.03762v7` keeps its dots.
pub(crate) fn folder_for(file: &str) -> String {
    let stem = match without_type(file) {
        Some(stem) => {
            let compressed = COMPRESSIONS
                .iter()
                .any(|kind| file[stem.len() + 1..].eq_ignore_ascii_case(kind));
            without_type(stem)
                .filter(|inner| compressed || stem[inner.len() + 1..].eq_ignore_ascii_case("tar"))
                .unwrap_or(stem)
        }
        None => file,
    };
    let stem = stem.trim_start_matches('.');
    if stem.is_empty() {
        "download".to_owned()
    } else {
        stem.to_owned()
    }
}

/// whether a character is a control character, including unicode bidi controls.
pub(crate) fn is_control(character: char) -> bool {
    character.is_control() || is_bidi_control(character)
}

/// `text` with control characters, bidi controls among them, written as escapes, so text from a
/// server or a cloned project cannot move the cursor, recolor the terminal or reorder its words.
pub(crate) fn escaped(text: &str) -> Cow<'_, str> {
    if !text.contains(is_control) {
        return Cow::Borrowed(text);
    }
    let mut shown = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if is_control(c) {
            shown.extend(c.escape_default());
        } else {
            shown.push(c);
        }
    }
    Cow::Owned(shown)
}

/// whether a character changes the reading direction of the surrounding text.
pub(crate) fn is_bidi_control(character: char) -> bool {
    matches!(
        character,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}

/// `folder/name` as listings and data.lock write it, or `name` alone when `folder` is the top.
pub(crate) fn joined(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// why a path inside a dataset or an archive is refused on every machine: it could leave its folder
/// somewhere, spells a folder twice, as `a/./b` does, or holds a control character.
pub(crate) fn escapes(path: &str) -> Option<&'static str> {
    if path.is_empty() {
        return Some("it is empty");
    }
    if path.starts_with('/') {
        return Some("it starts at the root of the disk");
    }
    if path.contains('\\') {
        return Some("it has a \\, which windows reads as a folder separator");
    }
    if path.contains(is_control) {
        return Some("it holds a control character");
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Some("it names a windows drive");
    }
    for part in path.split('/') {
        if part.is_empty() {
            return Some("it has an empty folder name");
        }
        if part == ".." {
            return Some("it climbs out of its folder");
        }
        if part == "." {
            return Some("it has . as a folder name");
        }
    }
    None
}

/// why [`metadata`] refuses a path that names fetchloom's own folder.
pub(crate) const OWN_FOLDER: &str = "it names .fetchloom, fetchloom's own folder";

/// why a data path names repository metadata or fetchloom's own folder, including spellings
/// windows treats as aliases and spellings hfs+ reads as the same name.
pub(crate) fn metadata(path: &str) -> Option<&'static str> {
    for part in path.split('/') {
        let visible = visible_to_hfs(part);
        let part = visible
            .split(':')
            .next()
            .unwrap_or_default()
            .trim_end_matches(['.', ' ']);
        let named = |reserved: &[&str]| reserved.iter().any(|name| part.eq_ignore_ascii_case(name));
        if named(&[".git", ".hg", ".svn", "git~1", "hg~1", "svn~1"]) {
            return Some("it names repository metadata");
        }
        if named(&[".fetchloom", "fetchl~1"]) {
            return Some(OWN_FOLDER);
        }
    }
    None
}

/// `part` without the code points hfs+ ignores in names, so `.g\u{200c}it` names `.git` there.
fn visible_to_hfs(part: &str) -> std::borrow::Cow<'_, str> {
    if part.is_ascii() || !part.chars().any(ignored_by_hfs) {
        return std::borrow::Cow::Borrowed(part);
    }
    part.chars().filter(|c| !ignored_by_hfs(*c)).collect()
}

/// whether hfs+ ignores `character` in names, as the invisible joiners and format marks. the set
/// is the one git skips before its own `.git` check.
fn ignored_by_hfs(character: char) -> bool {
    matches!(
        character,
        '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}'
    )
}

/// where two names that [`same_to_hfs`] finds alike are one, for a message that names them.
pub(crate) const ON_HFS: &str =
    "a mac os extended (hfs+) disk, which ignores the invisible code point they differ in";

/// whether `a` and `b` differ at most in the code points hfs+ ignores in names and in how their
/// unicode is composed, as `ab.csv` and `a\u{200c}b.csv` do: one name on an hfs+ disk.
pub(crate) fn same_to_hfs(a: &str, b: &str) -> bool {
    same_composed(&visible_to_hfs(a), &visible_to_hfs(b))
}

/// why this machine's disks cannot store a path, if they cannot. checked before anything is
/// written, since other platforms may store the same path fine.
pub(crate) fn unstorable(path: &str) -> Option<String> {
    for part in path.split('/') {
        // ntfs allows 255 utf-16 units in a name, ext4 255 bytes
        let length = if cfg!(windows) {
            part.encode_utf16().count()
        } else {
            part.len()
        };
        if length > 255 {
            return Some(too_long(path, part));
        }
        if cfg!(windows)
            && let Some(why) = windows_refuses(part)
        {
            return Some(why);
        }
    }
    None
}

/// why `path` cannot be stored when its name `part` is too long, shown beside the path, so a
/// folder's name is shown short and the path's own name not again.
fn too_long(path: &str, part: &str) -> String {
    if path.rsplit('/').next() == Some(part) {
        "its name is longer than disks allow".to_owned()
    } else {
        format!(
            "its folder \"{}\" has a name longer than disks allow",
            abridged(part)
        )
    }
}

/// `text` as a message shows a name or a path: whole up to 100 characters, else its first 60
/// and its last 30 around `…`, so a name near the most a disk allows does not fill the screen.
pub(crate) fn abridged(text: &str) -> Cow<'_, str> {
    let count = text.chars().count();
    if count <= 100 {
        return Cow::Borrowed(text);
    }
    let head: String = text.chars().take(60).collect();
    let tail: String = text.chars().skip(count - 30).collect();
    Cow::Owned(format!("{head}…{tail}"))
}

/// why some disk fetchloom supports cannot store `path`, whatever this machine is: a name past 255
/// bytes or one windows refuses, so a name taken on linux never stops a sync on windows.
pub(crate) fn unportable(path: &str) -> Option<String> {
    for part in path.split('/') {
        if part.len() > 255 {
            return Some(too_long(path, part));
        }
        if let Some(why) = windows_refuses(part) {
            return Some(why);
        }
    }
    None
}

/// why windows refuses `part` as a name, if it does.
fn windows_refuses(part: &str) -> Option<String> {
    if let Some(c) = part
        .chars()
        .find(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return Some(format!(
            "\"{part}\" has {c:?}, which windows does not allow in names"
        ));
    }
    if part.ends_with(['.', ' ']) {
        return Some(format!(
            "\"{part}\" ends with a dot or a space, which windows drops"
        ));
    }
    is_reserved_on_windows(part)
        .then(|| format!("\"{part}\" is a name windows reserves for devices"))
}

/// a key for portable collision checks and possible filesystem aliases: without the code points
/// hfs+ ignores, composed and lowercased, joining both sharp-s forms, then through uppercase and
/// back, joining the two greek sigmas. equal keys still need a filesystem check before two paths
/// count as one file.
pub(crate) fn fold(path: &str) -> String {
    if path.is_ascii() {
        return path.to_ascii_lowercase();
    }
    ComposingNormalizerBorrowed::new_nfc()
        .normalize(&visible_to_hfs(path))
        .to_lowercase()
        .to_uppercase()
        .to_lowercase()
}

/// whether `a` and `b` differ at most in how their unicode is composed, as `café` with one `é` or
/// `e` and an accent: apfs and hfs+ take both for one name, and hfs+ lists every name decomposed.
pub(crate) fn same_composed(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if a.is_ascii() && b.is_ascii() {
        return false;
    }
    let nfc = ComposingNormalizerBorrowed::new_nfc();
    nfc.normalize(a) == nfc.normalize(b)
}

/// `path` as it prints, but with its non-ascii characters written as code points when its unicode
/// is not composed, as `cafe\u{301}.csv`. a code point hfs+ ignores, which prints as nothing, is
/// written so too, as `a\u{200c}b.csv`. that way two names that print alike read apart.
pub(crate) fn spelled(path: &str) -> Cow<'_, str> {
    if path.is_ascii() {
        return Cow::Borrowed(path);
    }
    let composed = ComposingNormalizerBorrowed::new_nfc().is_normalized(path);
    if composed && !path.chars().any(ignored_by_hfs) {
        return Cow::Borrowed(path);
    }
    Cow::Owned(
        path.chars()
            .map(|c| {
                if c.is_ascii() || (composed && !ignored_by_hfs(c)) {
                    c.to_string()
                } else {
                    c.escape_unicode().to_string()
                }
            })
            .collect(),
    )
}

/// `path` in NFC, as an archive's member is kept, so a name written either way pins alike.
pub(crate) fn composed(path: &str) -> String {
    if path.is_ascii() {
        path.to_owned()
    } else {
        ComposingNormalizerBorrowed::new_nfc()
            .normalize(path)
            .into_owned()
    }
}

/// `name` as this machine's disks tell names apart: composed on macos, whose filesystems see
/// composed and decomposed unicode as one name, and unchanged elsewhere.
pub(crate) fn as_disk_sees(name: &str) -> std::borrow::Cow<'_, str> {
    if cfg!(target_os = "macos") && !name.is_ascii() {
        ComposingNormalizerBorrowed::new_nfc().normalize(name)
    } else {
        std::borrow::Cow::Borrowed(name)
    }
}

fn shorten(name: &str) -> String {
    if name.len() <= LONGEST {
        return name.to_owned();
    }
    let extension = name
        .rfind('.')
        .map(|at| &name[at..])
        .filter(|extension| extension.len() <= 20)
        .unwrap_or_default();
    let mut end = LONGEST - extension.len();
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{extension}", &name[..end])
}

pub(crate) fn is_reserved_on_windows(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix).is_some_and(|rest| {
            matches!(
                rest,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    };
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || numbered("COM")
        || numbered("LPT")
}

/// whether `name`, a file's or folder's own, is one an operating system writes by itself: finder's
/// `.DS_Store`, a mac's `._` files, a removable disk's system folders, explorer's thumbnails.
pub(crate) fn made_by_system(name: &str) -> bool {
    system_file(name)
        || name.starts_with(".Trash-")
        || [
            "__MACOSX",
            ".Spotlight-V100",
            ".Trashes",
            ".fseventsd",
            ".TemporaryItems",
            "$RECYCLE.BIN",
            "System Volume Information",
        ]
        .iter()
        .any(|made| name.eq_ignore_ascii_case(made))
}

/// whether `name`, a file's or folder's own, is one a tool keeps beside the files it works on and
/// never data: vim's and nano's swap files, the backups editors end with `~`, emacs' autosave and
/// lock files, libreoffice's and office's lock files, the names nfs and fuse give a file deleted
/// while still open, jupyter's checkpoints and python's bytecode cache.
pub(crate) fn made_by_tool(name: &str) -> bool {
    let swap = name
        .strip_prefix('.')
        .and_then(|rest| rest.rsplit_once('.'))
        .is_some_and(|(stem, ending)| {
            !stem.is_empty()
                && ending.len() == 3
                && ending.starts_with("sw")
                && matches!(ending.as_bytes()[2], b'a'..=b'p')
        });
    let open_deleted = name.strip_prefix(".nfs").is_some_and(|rest| {
        !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_hexdigit() || b == b'.')
    });
    swap || open_deleted
        || (name.len() > 1 && name.ends_with('~'))
        || (name.len() > 2 && name.starts_with('#') && name.ends_with('#'))
        || (name.len() > 2 && name.starts_with(".#"))
        || (name.starts_with(".~lock.") && name.ends_with('#'))
        || (name.len() > 2 && name.starts_with("~$"))
        || name.starts_with(".fuse_hidden")
        || name == ".ipynb_checkpoints"
        || name == "__pycache__"
}

/// whether `name`, a file's own, is git's placeholder that keeps an empty folder in a
/// repository, as a project template leaves in each data folder: never part of an output.
pub(crate) fn git_placeholder(name: &str) -> bool {
    name == ".gitkeep"
}

/// whether `name`, a file's own, is one of the files of [`made_by_system`] that a system writes
/// beside a person's and that hold nothing of theirs. it is unlike what its folders hold, as a
/// disk's trash holds what they may still restore.
pub(crate) fn system_file(name: &str) -> bool {
    (name.len() > 2 && name.starts_with("._"))
        || [".DS_Store", "Thumbs.db", "ehthumbs.db", "desktop.ini"]
            .iter()
            .any(|made| name.eq_ignore_ascii_case(made))
}

/// `text` with the `\\?\` that starts a drive path and the `\\?\UNC\` that starts a share's written
/// as a person writes them, as [`crate::machine::plain`] does for a path. any other `\\?\` stays.
pub(crate) fn plain_text(text: &str) -> std::borrow::Cow<'_, str> {
    const VERBATIM: &str = r"\\?\";
    if !text.contains(VERBATIM) {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut shown = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(VERBATIM) {
        shown.push_str(&rest[..start]);
        let after = &rest[start + VERBATIM.len()..];
        let drive = after.as_bytes();
        if let Some(share) = after.strip_prefix(r"UNC\") {
            shown.push_str(r"\\");
            rest = share;
        } else if drive.len() >= 3
            && drive[0].is_ascii_alphabetic()
            && drive[1] == b':'
            && drive[2] == b'\\'
        {
            rest = after;
        } else {
            shown.push_str(VERBATIM);
            rest = after;
        }
    }
    shown.push_str(rest);
    std::borrow::Cow::Owned(shown)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn named(text: &str) -> Option<String> {
        from_url(&Url::parse(text).unwrap())
    }

    #[test]
    fn urls_are_named_by_their_last_segment() {
        assert_eq!(
            named("https://zenodo.org/records/1/files/iris.csv?download=1").as_deref(),
            Some("iris.csv")
        );
        assert_eq!(
            named("https://example.org/my%20data.csv").as_deref(),
            Some("my data.csv")
        );
        assert_eq!(named("https://example.org/dir/").as_deref(), Some("dir"));
        assert_eq!(named("https://example.org/"), None);
    }

    #[test]
    fn names_from_servers_cannot_escape_or_trip_up_windows() {
        assert_eq!(sanitize("../../.bashrc").as_deref(), Some(".bashrc"));
        assert_eq!(
            sanitize("C:\\Windows\\evil.dll").as_deref(),
            Some("evil.dll")
        );
        assert_eq!(sanitize("a:b*c?.txt").as_deref(), Some("a_b_c_.txt"));
        assert_eq!(sanitize("notes.txt. . ").as_deref(), Some("notes.txt"));
        assert_eq!(sanitize("con.csv").as_deref(), Some("_con.csv"));
        assert_eq!(sanitize("COM1").as_deref(), Some("_COM1"));
        assert_eq!(sanitize("com0").as_deref(), Some("com0"));
        for (given, safe) in [
            (".git", "_.git"),
            ("x/.HG", "_.HG"),
            (".fetchloom.", "_.fetchloom"),
            ("GIT~1", "_GIT~1"),
            (".g\u{200c}it", "_.g\u{200c}it"),
        ] {
            assert_eq!(sanitize(given).as_deref(), Some(safe), "{given}");
        }
        assert_eq!(sanitize(".."), None);
        assert_eq!(sanitize(" "), None);
    }

    #[test]
    fn bidi_controls_are_refused_in_names() {
        for control in [
            '\u{202e}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}',
            '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}', '\u{061c}',
        ] {
            let path = format!("report{control}txt.exe");
            assert!(escapes(&path).is_some(), "accepted bidi path: {path:?}");
            assert_eq!(
                sanitize(&path),
                None,
                "accepted bidi suggested name: {path:?}"
            );
        }
        assert_eq!(escapes("data/נתונים.csv"), None);
        assert_eq!(sanitize("נתונים.csv").as_deref(), Some("נתונים.csv"));
    }

    #[test]
    fn long_names_keep_their_extension() {
        let long = format!("{}.csv", "é".repeat(150));
        let short = sanitize(&long).unwrap();
        assert!(short.len() <= LONGEST);
        assert_eq!(Path::new(&short).extension(), Some("csv".as_ref()));
    }

    #[test]
    fn a_shortened_name_never_ends_with_a_dot_or_a_space() {
        for cut in [" ", ".", ". ", " ."] {
            let long = format!("{}{cut}{}", "a".repeat(LONGEST - cut.len()), "b".repeat(30));
            let short = sanitize(&long).unwrap();
            assert!(short.len() <= LONGEST, "{short}");
            assert!(!short.ends_with(['.', ' ']), "{short:?}");
        }
        assert_eq!(
            sanitize(&format!("{} {}", ".".repeat(199), "b".repeat(30))),
            None
        );
    }

    /// only a file type is dropped, so an id with dots, as an arXiv paper's, stays whole.
    #[test]
    fn folders_drop_a_known_file_type_alone() {
        for (file, folder, name) in [
            ("iris.csv", "iris", "iris"),
            ("data.tar.gz", "data", "data"),
            ("data.TAR.zst", "data", "data"),
            ("Model.SafeTensors", "Model", "model"),
            ("release-v1.2.zip", "release-v1.2", "release-v1-2"),
            ("1706.03762v7", "1706.03762v7", "1706-03762v7"),
            ("1706.03762v7.pdf", "1706.03762v7", "1706-03762v7"),
            ("2024.05.csv", "2024.05", "2024-05"),
            ("sub-RAT123.nwb", "sub-RAT123", "sub-rat123"),
            ("manifest.ttl", "manifest", "manifest"),
            ("events.root", "events", "events"),
            ("survey.sav", "survey", "survey"),
            ("report.final.pdf", "report.final", "report-final"),
            ("python3.11", "python3.11", "python3-11"),
            ("notes.tar", "notes", "notes"),
            ("README", "README", "readme"),
            (".hidden", "hidden", "hidden"),
            (".csv", "csv", "csv"),
        ] {
            assert_eq!(folder_for(file), folder, "{file}");
            assert_eq!(
                dataset_name(&folder_for(file)).as_deref(),
                Some(name),
                "{file}"
            );
        }
    }

    /// a compressed file keeps its own type before the compression's, which goes too, as `.tar`
    /// before `.gz` does; any other type, as an archive's, takes no second type with it but `.tar`.
    #[test]
    fn a_type_before_a_compression_type_goes_too() {
        for (file, folder, name) in [
            ("x.csv.gz", "x", "x"),
            ("sub-01_T1w.nii.gz", "sub-01_T1w", "sub-01_t1w"),
            ("reads.FASTQ.bz2", "reads", "reads"),
            ("2024.05.csv.zst", "2024.05", "2024-05"),
            ("1706.03762v7.pdf.xz", "1706.03762v7", "1706-03762v7"),
            ("ids.v2.gz", "ids.v2", "ids-v2"),
            ("x.csv.zip", "x.csv", "x-csv"),
            ("x.tar.zip", "x", "x"),
        ] {
            assert_eq!(folder_for(file), folder, "{file}");
            assert_eq!(
                dataset_name(&folder_for(file)).as_deref(),
                Some(name),
                "{file}"
            );
        }
    }

    #[test]
    fn paths_that_could_escape_are_caught_on_every_platform() {
        for safe in ["a.csv", "a/b/c.csv", "ünïcode/名前.txt", "con.csv", "ab:c"] {
            assert_eq!(escapes(safe), None, "{safe}");
        }
        // on windows `a:b` is a path on drive A, so it leaves the folder
        for unsafe_path in [
            "",
            "/etc/passwd",
            "../x",
            "a/../../x",
            "a//b",
            "a/./b",
            "a\\b",
            "C:x",
            "c:/x",
            "a:b",
            "a\0b",
            "\u{1b}[2Jcleared.csv",
            "two\nlines.csv",
            "a/",
        ] {
            assert!(escapes(unsafe_path).is_some(), "{unsafe_path:?}");
        }
        assert_eq!(escapes("a/../../x"), Some("it climbs out of its folder"));
        assert_eq!(escapes("./x"), Some("it has . as a folder name"));
    }

    #[test]
    fn storable_depends_on_the_platform() {
        assert_eq!(unstorable("data/train.csv"), None);
        assert!(unstorable(&"x".repeat(256)).is_some());
        assert_eq!(
            unstorable("2020-01-01T10:00:00.csv").is_some(),
            cfg!(windows)
        );
        assert_eq!(unstorable("data/CON.txt").is_some(), cfg!(windows));
        assert_eq!(unstorable("notes. ").is_some(), cfg!(windows));
    }

    /// a name refused on one system is refused on all, so a project that places on one places on
    /// all.
    #[test]
    fn unportable_names_are_refused_everywhere() {
        assert_eq!(unportable("data/train.csv"), None);
        assert_eq!(unportable(&format!("{}/x", "名".repeat(85))), None);
        for path in [
            "2020-01-01T10:00:00.csv",
            "data/CON.txt",
            "notes. ",
            "notes.",
            "a\u{7}b",
            "what?.csv",
        ] {
            assert!(unportable(path).is_some(), "{path:?}");
        }
        // 255 bytes is the most ext4 takes, though windows counts 86 units of utf-16 here
        assert!(unportable(&"名".repeat(86)).is_some());
        assert_eq!(
            unportable("a/b:c.csv").as_deref(),
            Some("\"b:c.csv\" has ':', which windows does not allow in names")
        );
    }

    #[test]
    fn windows_counts_name_length_in_utf_16_units() {
        // 100 characters, 300 bytes of utf-8 and 100 units of utf-16
        let wide = "名".repeat(100);
        assert_eq!(
            unstorable(&format!("data/{wide}.csv")).is_some(),
            !cfg!(windows)
        );
        // characters beyond the basic plane take two units each
        assert!(unstorable(&"😀".repeat(128)).is_some());
        assert_eq!(unstorable(&"😀".repeat(127)).is_some(), !cfg!(windows));
    }

    #[test]
    fn metadata_names_hide_no_code_points_hfs_plus_ignores() {
        for ignored in [
            '\u{200c}', '\u{200d}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}',
            '\u{202d}', '\u{202e}', '\u{206a}', '\u{206b}', '\u{206c}', '\u{206d}', '\u{206e}',
            '\u{206f}', '\u{feff}',
        ] {
            for path in [
                format!("data/x/.g{ignored}it/config"),
                format!("data/{ignored}.git"),
                format!("data/.git{ignored}/hooks/pre-commit"),
                format!("data/.H{ignored}g/hgrc"),
                format!("data/.git.{ignored}/config"),
            ] {
                assert!(metadata(&path).is_some(), "accepted {path:?}");
            }
        }
        assert_eq!(metadata("data/.g\u{200b}it/config"), None);
        assert_eq!(metadata("data/.github/workflows.yml"), None);
    }

    #[test]
    fn dataset_names_come_from_free_text() {
        assert_eq!(dataset_name("DatasetIris").as_deref(), Some("datasetiris"));
        assert_eq!(
            dataset_name("ImageNet 2012 (val)").as_deref(),
            Some("imagenet-2012-val")
        );
        assert_eq!(
            dataset_name("snake_case_name").as_deref(),
            Some("snake_case_name")
        );
        assert_eq!(dataset_name("  ---  "), None);
        assert_eq!(dataset_name("_data").as_deref(), Some("data"));
        assert_eq!(dataset_name("__"), None);
        assert!(
            dataset_name(&"long ".repeat(20))
                .is_some_and(|name| name.len() <= 40 && !name.ends_with('-'))
        );
        assert_eq!(
            dataset_name("Effects of xylooligosaccharide supplementation on methane").as_deref(),
            Some("effects-of-xylooligosaccharide"),
            "long names end at a word break"
        );
        assert_eq!(
            dataset_name(&"x".repeat(50)).map(|name| name.len()),
            Some(40),
            "one long word is cut where it must be"
        );
        assert!(is_dataset_name("eeg-2024_v2"));
        for bad in ["", "EEG", "a b", "-lead", "x.y"] {
            assert!(!is_dataset_name(bad), "{bad}");
        }
    }

    #[test]
    fn accented_letters_keep_their_letter_in_names() {
        assert_eq!(dataset_name("ïris-数据").as_deref(), Some("iris"));
        assert_eq!(
            dataset_name("Straße Øresund").as_deref(),
            Some("strasse-oresund")
        );
        assert_eq!(
            title_name("Données météo de Paris").as_deref(),
            Some("donnees-meteo-de-paris")
        );
        assert_eq!(dataset_name("数据"), None);
    }

    #[test]
    fn a_refused_dataset_name_says_why() {
        assert_eq!(dataset_name_problem("eeg-2024_v2"), None);
        for (name, problem) in [
            ("", "it is empty"),
            ("-lead", "it does not start with a letter or a digit"),
            ("My Data Set", "it holds capital letters and spaces"),
            ("a.b/c\u{202e}", "it holds ., / and \\u{202e}"),
            ("äöüõåé", "it holds ä, ö, ü, õ, å and 1 more"),
        ] {
            assert_eq!(
                dataset_name_problem(name).as_deref(),
                Some(problem),
                "{name}"
            );
        }
        assert_eq!(
            dataset_name_problem(&"a".repeat(65)).as_deref(),
            Some("it has 65 characters, and the most is 64")
        );
        assert_eq!(dataset_name_problem(&"a".repeat(64)), None);
    }

    #[test]
    fn windows_device_names_are_refused_and_never_generated() {
        for device in ["con", "aux", "nul", "prn", "com1", "lpt1", "lpt9"] {
            assert_eq!(
                dataset_name_problem(device).as_deref(),
                Some("windows keeps it for a device, so it cannot be a folder there"),
                "{device}"
            );
            let generated = format!("{device}-data");
            assert_eq!(dataset_name(device), Some(generated.clone()));
            assert_eq!(title_name(&device.to_uppercase()), Some(generated.clone()));
            assert_eq!(
                reference_name(&format!("hf:datasets/org/{device}")),
                Some(generated)
            );
        }
        for usable in ["console", "com10", "con-data", "auxiliary", "nul_set"] {
            assert_eq!(dataset_name_problem(usable), None, "{usable}");
        }
    }

    #[test]
    fn titles_give_short_names() {
        for (title, name) in [
            (
                "Pitch, yaw and roll (torsion) of left and right hands",
                "pitch-yaw-and-roll",
            ),
            (
                "Effects of xylooligosaccharide supplementation on methane",
                "effects-of-xylooligosaccharide",
            ),
            ("Data for the", "data"),
            ("Iris Species", "iris-species"),
            ("DatasetIris", "datasetiris"),
            ("The", "the"),
            ("_private notes", "private-notes"),
        ] {
            assert_eq!(title_name(title).as_deref(), Some(name), "{title}");
        }
        assert_eq!(title_name(&"x".repeat(50)).map(|name| name.len()), Some(40));
        assert_eq!(title_name(" -- "), None);
    }

    /// a last part without a letter takes the parts before it, one at a time, until one has.
    #[test]
    fn references_give_their_last_named_part() {
        for (reference, name) in [
            ("hf:datasets/scikit-learn/iris", "iris"),
            ("hf:datasets/org/name@main", "name"),
            ("kaggle:uciml/iris", "iris"),
            ("zenodo:3608990", "zenodo-3608990"),
            ("figshare:5616403@1", "figshare-5616403"),
            ("gs://arxiv-dataset/arxiv/arxiv/pdf/2401/", "pdf-2401"),
            ("https://example.org/files/2024/05/", "files-2024-05"),
            ("dryad:10.5061/dryad.j1fd7@2", "dryad-j1fd7"),
        ] {
            assert_eq!(
                reference_name(reference).as_deref(),
                Some(name),
                "{reference}"
            );
        }
    }

    #[test]
    fn typos_find_their_word() {
        assert_eq!(
            closest("selct", ["ref", "select", "exclude"]),
            Some("select")
        );
        assert_eq!(
            closest("exlcude", ["ref", "select", "exclude"]),
            Some("exclude")
        );
        assert_eq!(closest("banana", ["ref", "select", "exclude"]), None);
        assert_eq!(
            closest("irsi", ["cows", "iris"]),
            Some("iris"),
            "two neighbours swapped are one edit"
        );
        assert_eq!(distance("ab", "ba"), 1);
        assert_eq!(closest("sync", ["iris", "cows"]), None);
        assert_eq!(
            closest("irxy", ["iris"]),
            None,
            "two changed letters of four are not close"
        );
        assert_eq!(
            nearest("iris.csv", ["b.txt", "iris.tsv", "a.csv"], 2),
            ["iris.tsv", "a.csv"]
        );
    }

    /// a name at the top stands alone.
    #[test]
    fn a_name_joins_its_folder_with_one_slash() {
        let cases = [
            ("", "iris.csv", "iris.csv"),
            ("data", "iris.csv", "data/iris.csv"),
            ("data/raw", "iris.csv", "data/raw/iris.csv"),
        ];
        for (folder, name, path) in cases {
            assert_eq!(joined(folder, name), path, "{name} in {folder:?}");
        }
    }

    /// `one_typo` skips `distance`'s table, so the two must agree on every pair of words up to four
    /// letters long, from an alphabet with one two-byte letter.
    #[test]
    fn one_typo_is_a_distance_of_one() {
        let mut words = vec![String::new()];
        let mut longest = vec![String::new()];
        for _ in 0..4 {
            longest = longest
                .iter()
                .flat_map(|word| ['a', 'b', '\u{e9}'].map(|c| format!("{word}{c}")))
                .collect();
            words.extend(longest.iter().cloned());
        }
        for a in &words {
            for b in &words {
                assert_eq!(one_typo(a, b), distance(a, b) == 1, "{a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn compositions_of_one_name_are_the_same_name() {
        assert!(same_composed("caf\u{e9}", "cafe\u{301}"));
        assert!(
            same_composed("\u{212a}", "K"),
            "the kelvin sign composes to K"
        );
        assert!(same_composed("iris", "iris"));
        assert!(!same_composed("Caf\u{e9}", "cafe\u{301}"));
        assert!(!same_composed("a", "b"));
        let seen = as_disk_sees("cafe\u{301}");
        if cfg!(target_os = "macos") {
            assert_eq!(seen, "caf\u{e9}");
        } else {
            assert_eq!(seen, "cafe\u{301}");
        }
        assert_eq!(as_disk_sees("iris"), "iris");
    }

    #[test]
    fn capital_sharp_s_has_the_same_portable_key() {
        for (a, b) in [
            ("ß", "ẞ"),
            ("Straße", "STRAẞE"),
            ("σ", "ς"),
            ("café", "cafe\u{301}"),
        ] {
            assert_eq!(fold(a), fold(b), "{a} and {b}");
        }
    }

    /// hfs+ reads a name without the code points it ignores, so with one it is the name without
    /// it there; a zero width space is no such code point.
    #[test]
    fn code_points_hfs_ignores_have_the_same_portable_key() {
        for ignored in ['\u{200c}', '\u{200d}', '\u{206a}', '\u{206f}', '\u{feff}'] {
            assert_eq!(
                fold(&format!("A{ignored}b.csv")),
                fold("ab.csv"),
                "{ignored:?}"
            );
        }
        assert_ne!(fold("a\u{200b}b.csv"), fold("ab.csv"));
        assert_eq!(spelled("a\u{200c}b/\u{e9}.csv"), "a\\u{200c}b/\u{e9}.csv");
    }

    #[test]
    fn names_the_system_writes_by_itself_are_known_and_data_is_not() {
        for name in [
            ".DS_Store",
            ".ds_store",
            "._iris.csv",
            "__MACOSX",
            ".Spotlight-V100",
            ".Trashes",
            ".fseventsd",
            ".TemporaryItems",
            ".Trash-1000",
            "Thumbs.db",
            "thumbs.db",
            "ehthumbs.db",
            "desktop.ini",
            "$RECYCLE.BIN",
            "System Volume Information",
        ] {
            assert!(made_by_system(name), "{name}");
        }
        for name in [
            "._",
            "_iris.csv",
            "DS_Store",
            "iris.csv",
            ".git",
            "thumbs.csv",
            "Trashes",
        ] {
            assert!(!made_by_system(name), "{name}");
        }
    }

    /// what tools keep beside the files they work on is known by its exact shape, and a name that
    /// only looks alike, as data may, stays data.
    #[test]
    fn names_tools_keep_beside_files_are_known_and_data_is_not() {
        for name in [
            ".iris.csv.swp",
            ".iris.csv.swo",
            ".env.swa",
            "iris.csv~",
            "#iris.csv#",
            ".#iris.csv",
            ".~lock.iris.csv#",
            "~$book.xlsx",
            ".nfs0000000001a2b3c400000002",
            ".nfs.5f3a.4.4",
            ".fuse_hidden0000000a00000001",
            ".ipynb_checkpoints",
            "__pycache__",
        ] {
            assert!(made_by_tool(name), "{name}");
        }
        for name in [
            "iris.csv",
            "iris.swp",
            ".iris.csv.swq",
            ".swp",
            "~",
            "~$",
            "##",
            ".#",
            "#iris.csv",
            "iris~v2.csv",
            "~iris.csv",
            ".lock.iris.csv#",
            ".~lock.iris.csv",
            ".nfs",
            ".nfsconfig",
            ".gitkeep",
            ".RData",
            ".Rhistory",
            "ipynb_checkpoints",
            "__init__.py",
        ] {
            assert!(!made_by_tool(name), "{name}");
        }
    }

    /// only the `\\?\` of a drive path or a share's goes, wherever the text holds one.
    #[test]
    fn plain_text_drops_the_long_prefix_of_drive_and_share_paths_only() {
        for (text, shown) in [
            (r"copy \\?\C:\a\b.csv now", r"copy C:\a\b.csv now"),
            (
                r"copy \\?\UNC\lab\data\b.csv now",
                r"copy \\lab\data\b.csv now",
            ),
            (r"\\?\C:\a and \\?\d:\b", r"C:\a and d:\b"),
            (r"\\?\Volume{1}\a", r"\\?\Volume{1}\a"),
            (r"\\?\C:", r"\\?\C:"),
            (r"\\?\", r"\\?\"),
            (
                r"C:\plain\path and \\lab\share",
                r"C:\plain\path and \\lab\share",
            ),
            ("no paths", "no paths"),
        ] {
            assert_eq!(plain_text(text), shown, "{text}");
        }
    }
}
