//! the response headers downloads read: lengths, ranges, validators and the file name a server
//! gives in `Content-Disposition`, as RFC 6266 describes it.

use percent_encoding::percent_decode_str;
use reqwest::StatusCode;
use reqwest::header::{self, HeaderMap};

use crate::cache::Validators;

/// the name a response asks to be saved under, decoded but not yet made safe.
pub(super) fn file_name(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::CONTENT_DISPOSITION)?;
    // servers often send raw UTF-8 here, which a strict header parser would reject
    disposition(&String::from_utf8_lossy(value.as_bytes()))
}

pub(super) fn is_xml(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "application/xml" | "text/xml"
            )
        })
}

pub(super) fn is_html(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            let value = value.trim_start().to_ascii_lowercase();
            value.starts_with("text/html") || value.starts_with("application/xhtml+xml")
        })
}

/// how the server compressed the body on its way, lowercased, unless it says it did not.
pub(super) fn encoding(headers: &HeaderMap) -> Option<String> {
    let value = headers
        .get(header::CONTENT_ENCODING)?
        .to_str()
        .ok()?
        .trim()
        .to_ascii_lowercase();
    (!value.is_empty() && value != "identity").then_some(value)
}

/// the validator `If-Range` may send: a strong `ETag`, else a modification date at least a minute
/// older than the `Date` its response came with. RFC 9110 section 13.1.5 allows no weak date, and
/// the minute allows for clock uncertainty.
pub(super) fn if_range(validators: &Validators) -> Option<&str> {
    version(validators).ok()
}

/// why validators name no version a request for part of a file may name, as [`if_range`] finds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoVersion {
    /// no `ETag` or `Last-Modified`.
    Unsent,
    /// a weak `ETag`, which RFC 9110 keeps out of `If-Range`, and a date beside it too.
    WeakTag,
    /// an `ETag` that is not a quoted tag.
    BadTag,
    /// a `Last-Modified` less than a minute before the `Date` it came with.
    FreshDate,
    /// a `Last-Modified` with no `Date` to tell its age, or one of them that cannot be read.
    Undated,
}

/// what [`if_range`] sends, or why it sends nothing.
pub(super) fn version(validators: &Validators) -> Result<&str, NoVersion> {
    if let Some(tag) = &validators.etag {
        if tag.starts_with("W/") {
            return Err(NoVersion::WeakTag);
        }
        let quoted = tag
            .strip_prefix('"')
            .and_then(|tag| tag.strip_suffix('"'))
            .is_some_and(|opaque| {
                opaque
                    .bytes()
                    .all(|byte| matches!(byte, b'!' | b'#'..=b'~' | 0x80..=0xff))
            });
        return if quoted {
            Ok(tag.as_str())
        } else {
            Err(NoVersion::BadTag)
        };
    }
    let modified = validators
        .last_modified
        .as_deref()
        .ok_or(NoVersion::Unsent)?;
    let read = |date: Option<&str>| {
        date.and_then(|date| httpdate::parse_http_date(date).ok())
            .ok_or(NoVersion::Undated)
    };
    let age = read(validators.date.as_deref())?
        .duration_since(read(Some(modified))?)
        .unwrap_or_default();
    if age >= std::time::Duration::from_secs(60) {
        Ok(modified)
    } else {
        Err(NoVersion::FreshDate)
    }
}

/// whether a response states an `ETag` or `Last-Modified` other than the one `recorded`, so its
/// bytes may belong to another version of the file.
pub(super) fn changed(recorded: &Validators, stated: &Validators) -> bool {
    let differs = |stated: Option<&str>, recorded: Option<&str>| {
        stated.is_some_and(|stated| recorded != Some(stated))
    };
    differs(stated.etag.as_deref(), recorded.etag.as_deref())
        || differs(
            stated.last_modified.as_deref(),
            recorded.last_modified.as_deref(),
        )
}

/// whether a response names the version `recorded` names: it states a validator, and none that
/// differs.
pub(super) fn same_version(recorded: &Validators, stated: &Validators) -> bool {
    (stated.etag.is_some() || stated.last_modified.is_some()) && !changed(recorded, stated)
}

pub(super) fn validators(headers: &HeaderMap) -> Validators {
    let text = |name| {
        headers
            .get(name)
            .and_then(|value: &header::HeaderValue| value.to_str().ok())
            .map(str::to_owned)
    };
    Validators {
        etag: text(header::ETAG),
        last_modified: text(header::LAST_MODIFIED),
        date: text(header::DATE),
        version: text(header::HeaderName::from_static("x-amz-version-id"))
            .filter(|version| is_version(version)),
    }
}

/// whether `text` can name an S3 object version in a link: 1 to 1,024 printable characters
/// without spaces. `null` is what S3 says for an object stored before its bucket kept versions.
fn is_version(text: &str) -> bool {
    (1..=1024).contains(&text.len())
        && text != "null"
        && text.bytes().all(|byte| byte.is_ascii_graphic())
}

/// the first byte of a `Content-Range: bytes 100-199/200` answer.
pub(super) fn range_start(headers: &HeaderMap) -> Option<u64> {
    range_bounds(headers)?.0.trim().parse().ok()
}

/// the last byte of a `Content-Range: bytes 100-199/200` answer.
pub(super) fn range_end(headers: &HeaderMap) -> Option<u64> {
    range_bounds(headers)?.1.trim().parse().ok()
}

fn range_bounds(headers: &HeaderMap) -> Option<(&str, &str)> {
    let value = headers.get(header::CONTENT_RANGE)?.to_str().ok()?;
    let (range, _) = value.strip_prefix("bytes ")?.split_once('/')?;
    range.split_once('-')
}

/// whether a range answer says its server does not know the whole file's length, as
/// `Content-Range: bytes 100-199/*` does.
pub(super) fn length_unknown(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_RANGE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.rsplit_once('/'))
        .is_some_and(|(_, total)| total.trim() == "*")
}

/// whether a server says it answers requests for byte ranges.
pub(super) fn accepts_ranges(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT_RANGES)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|unit| unit.trim().eq_ignore_ascii_case("bytes"))
}

/// the size of the whole file, from a range answer or from the length of a full one. a chunked
/// answer ends where its chunks do, whatever length it also states, as RFC 9112 section 6.3 says.
pub(super) fn total_length(headers: &HeaderMap, status: StatusCode) -> Option<u64> {
    if status == StatusCode::PARTIAL_CONTENT {
        let value = headers.get(header::CONTENT_RANGE)?.to_str().ok()?;
        value.rsplit_once('/')?.1.trim().parse().ok()
    } else if headers.contains_key(header::TRANSFER_ENCODING) {
        None
    } else {
        headers
            .get(header::CONTENT_LENGTH)?
            .to_str()
            .ok()?
            .trim()
            .parse()
            .ok()
    }
}

fn disposition(value: &str) -> Option<String> {
    let mut plain = None;
    let mut extended = None;
    for (key, raw) in parameters(value) {
        if key.eq_ignore_ascii_case("filename*") {
            extended = extended.or_else(|| decode_extended(&raw));
        } else if key.eq_ignore_ascii_case("filename") {
            plain = plain.or(Some(raw));
        }
    }
    extended.or(plain).filter(|name| !name.trim().is_empty())
}

/// the `key=value` pairs after the disposition type, with quoted values unescaped.
fn parameters(value: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut rest = value.find(';').map_or("", |at| &value[at + 1..]);
    while !rest.trim().is_empty() {
        let end = rest.find([';', '=']).unwrap_or(rest.len());
        let key = rest[..end].trim().to_owned();
        if !rest[end..].starts_with('=') {
            rest = rest.get(end + 1..).unwrap_or_default();
            continue;
        }
        let after = rest[end + 1..].trim_start();
        let (raw, remaining) = if let Some(quoted) = after.strip_prefix('"') {
            unquote(quoted)
        } else {
            let end = after.find(';').unwrap_or(after.len());
            (after[..end].trim().to_owned(), &after[end..])
        };
        found.push((key, raw));
        rest = remaining.find(';').map_or("", |at| &remaining[at + 1..]);
    }
    found
}

/// a quoted string's text with its escapes undone, and whatever follows the closing quote.
fn unquote(quoted: &str) -> (String, &str) {
    let mut text = String::new();
    let mut chars = quoted.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            '"' => return (text, &quoted[index + 1..]),
            '\\' => {
                if let Some((_, escaped)) = chars.next() {
                    text.push(escaped);
                }
            }
            c => text.push(c),
        }
    }
    (text, "")
}

/// an RFC 8187 value such as `UTF-8''na%C3%AFve.csv`.
fn decode_extended(raw: &str) -> Option<String> {
    let mut parts = raw.splitn(3, '\'');
    let charset = parts.next()?;
    let _language = parts.next()?;
    let bytes: Vec<u8> = percent_decode_str(parts.next()?).collect();
    if charset.eq_ignore_ascii_case("utf-8") {
        String::from_utf8(bytes).ok()
    } else if charset.eq_ignore_ascii_case("iso-8859-1") {
        Some(bytes.into_iter().map(char::from).collect())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_entity_tags_cannot_prove_a_version() {
        let invalid = ["", "v1", "w/\"v1\"", "\"v1\", \"v2\"", "\"unfinished"];
        let accepted: Vec<_> = invalid
            .into_iter()
            .filter(|etag| {
                let validators = Validators {
                    etag: Some((*etag).to_owned()),
                    ..Validators::default()
                };
                if_range(&validators).is_some()
            })
            .collect();
        assert!(
            accepted.is_empty(),
            "invalid entity tags were accepted as strong version proof: {accepted:?}"
        );
        for etag in ["\"\"", "\"v1\""] {
            let validators = Validators {
                etag: Some(etag.to_owned()),
                ..Validators::default()
            };
            assert_eq!(if_range(&validators), Some(etag));
        }
    }

    fn headers(pairs: &[(header::HeaderName, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(name.clone(), value.parse().unwrap());
        }
        map
    }

    #[test]
    fn an_s3_version_is_kept_with_the_validators_and_null_is_none() {
        let name = header::HeaderName::from_static("x-amz-version-id");
        let version = |value: &str| validators(&headers(&[(name.clone(), value)])).version;
        assert_eq!(
            version("3HL4kqtJlcpXroDTDmJ+rmSpXd3dIbrHY+MTRCxf3vjVBH40Nr8X8gdRQBpUMLUo").as_deref(),
            Some("3HL4kqtJlcpXroDTDmJ+rmSpXd3dIbrHY+MTRCxf3vjVBH40Nr8X8gdRQBpUMLUo")
        );
        assert_eq!(version("null"), None);
        assert_eq!(version("a b"), None);
        assert_eq!(version(&"v".repeat(1025)), None);
        assert_eq!(validators(&HeaderMap::new()).version, None);
    }

    #[test]
    fn plain_and_quoted_names() {
        assert_eq!(
            disposition("attachment; filename=\"iris.csv\"").as_deref(),
            Some("iris.csv")
        );
        assert_eq!(
            disposition("attachment;filename=images.zip").as_deref(),
            Some("images.zip")
        );
        assert_eq!(
            disposition("inline; size=12; filename=x.bin").as_deref(),
            Some("x.bin")
        );
        assert_eq!(
            disposition(r#"attachment; filename="a \"quoted\" name.txt""#).as_deref(),
            Some("a \"quoted\" name.txt")
        );
    }

    #[test]
    fn the_extended_name_wins_wherever_it_appears() {
        let value = "attachment; filename=\"naive.csv\"; filename*=UTF-8''na%C3%AFve%20data.csv";
        assert_eq!(disposition(value).as_deref(), Some("naïve data.csv"));
        assert_eq!(
            disposition("attachment; filename*=iso-8859-1'en'caf%E9.txt").as_deref(),
            Some("café.txt")
        );
    }

    #[test]
    fn no_name_is_none() {
        assert_eq!(disposition("attachment"), None);
        assert_eq!(disposition("attachment; filename=\"\""), None);
        assert_eq!(disposition("attachment; flag; other=1"), None);
    }

    #[test]
    fn a_part_names_its_bytes_and_the_size_of_the_whole_file() {
        let partial = headers(&[(header::CONTENT_RANGE, "bytes 100-199/200")]);
        assert_eq!(range_start(&partial), Some(100));
        assert_eq!(range_end(&partial), Some(199));
        assert_eq!(
            total_length(&partial, StatusCode::PARTIAL_CONTENT),
            Some(200)
        );
        let full = headers(&[(header::CONTENT_LENGTH, "4177")]);
        assert_eq!(total_length(&full, StatusCode::OK), Some(4177));
    }

    #[test]
    fn only_a_bytes_unit_in_any_case_means_ranges_are_accepted() {
        assert!(accepts_ranges(&headers(&[(
            header::ACCEPT_RANGES,
            "Bytes"
        )])));
        assert!(!accepts_ranges(&headers(&[(
            header::ACCEPT_RANGES,
            "none"
        )])));
        assert!(!accepts_ranges(&headers(&[(
            header::CONTENT_LENGTH,
            "4177"
        )])));
    }

    #[test]
    fn a_date_guards_a_resume_only_when_no_etag_was_recorded() {
        let date = "Tue, 01 Oct 2024 10:00:00 GMT";
        let later = Some("Tue, 01 Oct 2024 10:01:00 GMT");
        for (etag, last_modified, answered, sent) in [
            (Some("W/\"a\""), None, later, Err(NoVersion::WeakTag)),
            // RFC 9110 section 13.1.5: never a weak tag, and never a date beside an entity tag
            (Some("W/\"a\""), Some(date), later, Err(NoVersion::WeakTag)),
            (Some("\"a\""), Some(date), later, Ok("\"a\"")),
            (Some("a"), None, later, Err(NoVersion::BadTag)),
            (None, Some(date), later, Ok(date)),
            (
                None,
                Some(date),
                Some("Tue, 01 Oct 2024 10:00:30 GMT"),
                Err(NoVersion::FreshDate),
            ),
            (None, Some(date), None, Err(NoVersion::Undated)),
            (None, None, later, Err(NoVersion::Unsent)),
        ] {
            let validators = Validators {
                etag: etag.map(str::to_owned),
                last_modified: last_modified.map(str::to_owned),
                date: answered.map(str::to_owned),
                version: None,
            };
            assert_eq!(version(&validators), sent, "{validators:?}");
            assert_eq!(if_range(&validators), sent.ok(), "{validators:?}");
        }
    }

    #[test]
    fn pages_are_told_apart_from_files() {
        assert!(is_html(&headers(&[(
            header::CONTENT_TYPE,
            "text/html; charset=utf-8"
        )])));
        assert!(is_html(&headers(&[(
            header::CONTENT_TYPE,
            "application/xhtml+xml; charset=utf-8"
        )])));
        assert!(!is_html(&headers(&[(
            header::CONTENT_TYPE,
            "application/octet-stream"
        )])));
        assert!(!is_html(&headers(&[])));
    }

    /// with any header value nothing panics, and a file name a response asks for, once made safe,
    /// is one plain name that every disk can store.
    #[test]
    fn fuzz_response_headers() {
        bolero::check!().for_each(|bytes| {
            let Ok(value) = header::HeaderValue::from_bytes(bytes) else {
                return;
            };
            let mut map = HeaderMap::new();
            for name in [
                header::CONTENT_DISPOSITION,
                header::CONTENT_TYPE,
                header::CONTENT_RANGE,
                header::CONTENT_LENGTH,
                header::ETAG,
                header::LAST_MODIFIED,
            ] {
                map.insert(name, value.clone());
            }
            let _ = (is_xml(&map), is_html(&map), range_start(&map));
            for status in [StatusCode::OK, StatusCode::PARTIAL_CONTENT] {
                let _ = total_length(&map, status);
            }
            let stated = validators(&map);
            let _ = if_range(&stated);
            assert!(!changed(&stated, &stated));
            let Some(asked) = file_name(&map) else {
                return;
            };
            assert!(!asked.trim().is_empty(), "{asked:?}");
            let Some(safe) = crate::name::sanitize(&asked) else {
                return;
            };
            assert_eq!(
                crate::name::escapes(&safe),
                None,
                "{asked:?} became {safe:?}"
            );
            assert_eq!(crate::name::unstorable(&safe), None, "{asked:?}");
            assert_eq!(crate::name::metadata(&safe), None, "{asked:?}");
            assert!(!safe.contains(['/', '\\']), "{safe:?}");
            assert!(!safe.ends_with(['.', ' ']), "{asked:?} became {safe:?}");
        });
    }

    #[test]
    fn a_date_needs_a_saved_clock_before_it_can_guard_ranges() {
        let modified = "Tue, 01 Oct 2024 10:00:00 GMT";
        for (date, usable) in [
            (None, false),
            (Some(modified), false),
            (Some("Tue, 01 Oct 2024 09:59:59 GMT"), false),
            (Some("Tue, 01 Oct 2024 10:00:59 GMT"), false),
            (Some("Tue, 01 Oct 2024 10:01:00 GMT"), true),
            (Some("not a date"), false),
        ] {
            let mut head = headers(&[(header::LAST_MODIFIED, modified)]);
            if let Some(date) = date {
                head.insert(header::DATE, date.parse().unwrap());
            }
            let saved = validators(&head);
            assert_eq!(
                if_range(&saved),
                usable.then_some(modified),
                "date={date:?}"
            );
            assert_eq!(saved.last_modified.as_deref(), Some(modified));
        }
        let head = headers(&[
            (header::LAST_MODIFIED, "not a date"),
            (header::DATE, "Tue, 01 Oct 2024 10:01:00 GMT"),
        ]);
        assert_eq!(if_range(&validators(&head)), None);
    }
}
