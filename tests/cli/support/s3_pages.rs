//! the pages an S3 listing answers with, for tests that script a public bucket's responses.

use std::fmt::Write as _;

use super::{Part, md5_hex, reply};

/// the listing query fetchloom sends S3 for `prefix`, escaped as it escapes it.
pub(crate) fn s3_listing(path: &str, prefix: &str, token: Option<&str>) -> String {
    let mut target = format!(
        "{path}?list-type=2&prefix={}&encoding-type=url",
        prefix.replace('/', "%2F")
    );
    if let Some(token) = token {
        let _ = write!(target, "&continuation-token={token}");
    }
    target
}

/// an S3 listing page of `(key, body)` objects, with each key escaped as `encoding-type=url` asks.
pub(crate) fn s3_page(objects: &[(&str, &[u8])], next: Option<&str>) -> Vec<Part> {
    let stated: Vec<(&str, String, u64)> = objects
        .iter()
        .map(|(key, body)| (*key, md5_hex(body), body.len() as u64))
        .collect();
    s3_stated(&stated, next)
}

/// an S3 listing page of `(key, md5, size)` objects, stating whatever the test asks.
pub(crate) fn s3_stated(objects: &[(&str, String, u64)], next: Option<&str>) -> Vec<Part> {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Name>b</Name><EncodingType>url</EncodingType>",
    );
    match next {
        Some(next) => {
            let _ = write!(
                xml,
                "<IsTruncated>true</IsTruncated><NextContinuationToken>{next}</NextContinuationToken>"
            );
        }
        None => xml.push_str("<IsTruncated>false</IsTruncated>"),
    }
    for (key, md5, size) in objects {
        let _ = write!(
            xml,
            "<Contents><Key>{}</Key><LastModified>2020-08-21T20:24:12.000Z</LastModified><ETag>&quot;{md5}&quot;</ETag><Size>{size}</Size></Contents>",
            key.replace('/', "%2F").replace(' ', "+"),
        );
    }
    xml.push_str("</ListBucketResult>");
    reply(
        "200 OK",
        &[("Content-Type", "application/xml")],
        xml.as_bytes(),
    )
}
