//! shared folders, read from the page drive embeds folders with. the page lists every entry of
//! one folder, without sizes and without pages to follow, so each subfolder costs one request.

use std::collections::{HashSet, VecDeque};

use url::Url;

use super::{Item, ItemKind, file_url, html, trust};
use crate::error::{Error, Kind};
use crate::net::Api;
use crate::source::{Access, Listing, Reference, Remote, Unavailable, too_many};

/// a drive id, with the resource key drive asks for along with items shared before 2021.
#[derive(Debug, PartialEq, Eq)]
struct Key {
    id: String,
    resource: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
struct Entry {
    name: String,
    /// the file or folder it links to, or none for a google doc, sheet or slides, which drive
    /// keeps as no file at all.
    link: Option<(Key, bool)>,
}

#[derive(Debug, PartialEq, Eq)]
struct Page {
    name: String,
    entries: Vec<Entry>,
}

/// the files found so far, and the folders still to read.
#[derive(Default)]
struct Walk {
    files: Vec<Remote>,
    unavailable: Vec<Unavailable>,
    folders: VecDeque<(Key, String)>,
    seen: HashSet<String>,
    /// the most files, and the most folders, the walk takes in.
    most: usize,
}

/// lists every file in the folder and in its subfolders, each at its path inside the folder.
pub(super) async fn list(item: &Item, api: &impl Api) -> Result<Listing, Error> {
    list_at_most(item, api, api.most_files()).await
}

/// [`list`] of a folder that may hold at most `most` files and `most` folders.
pub(super) async fn list_at_most(
    item: &Item,
    api: &impl Api,
    most: usize,
) -> Result<Listing, Error> {
    let root = Key {
        id: item.id.clone(),
        resource: item.resource.clone(),
    };
    let page = read(item, api, &root, "").await?;
    let title = Some(page.name.clone()).filter(|name| !name.is_empty());
    let mut walk = Walk {
        most,
        ..Walk::default()
    };
    walk.seen.insert(root.id);
    walk.add(item, "", page)?;
    let window = Url::parse(EMBEDDED).map_or(1, |url| api.walk_window(&url));
    if window > 1 {
        walk_together(item, api, &mut walk, window).await?;
    }
    while let Some((key, path)) = walk.folders.pop_front() {
        let page = read(item, api, &key, &path).await?;
        walk.add(item, &path, page)?;
    }
    if walk.files.is_empty() && walk.unavailable.is_empty() {
        return Err(Error::new(
            Kind::ReferenceUnresolved,
            format!("{} holds no files", link(&item.id)),
        )
        .help("check the link in a browser. a link to one file looks like drive.google.com/file/d/..."));
    }
    Ok(Listing {
        within: Vec::new(),
        access: Access::Unknown,
        unavailable: walk.unavailable,
        warnings: Vec::new(),
        resolved: Reference::Drive(item.clone()),
        title,
        license: None,
        doi: None,
        files: walk.files,
        rounded: None,
    })
}

impl Walk {
    /// takes in the entries of the folder at `parent`, queueing its subfolders.
    fn add(&mut self, item: &Item, parent: &str, page: Page) -> Result<(), Error> {
        for entry in page.entries {
            let path = crate::name::joined(parent, &entry.name);
            if let Some(reason) = crate::name::escapes(&path) {
                return Err(unreadable(item, &format!("the path {path} {reason}")));
            }
            match entry.link {
                None => self.unavailable.push(Unavailable {
                    path,
                    reason: "google docs exports can change between downloads, so a lock cannot pin them".to_owned(),
                }),
                Some((key, true)) => {
                    if !self.seen.insert(key.id.clone()) {
                        return Err(unreadable(
                            item,
                            &format!("the folder {path} appears twice"),
                        ));
                    }
                    if self.seen.len() > self.most {
                        return Err(too_many(
                            link(&item.id),
                            self.most,
                            "pass the link of each subfolder you need to `fetchloom add`",
                        ));
                    }
                    self.folders.push_back((key, path));
                }
                Some((key, false)) => self.files.push(Remote {
                    path,
                    size: None,
                    sha256: None,
                    md5: None,
                    url: file_url(&key.id, key.resource.as_deref())?,
                    named_by_server: false,
                    etag: None,
                    blob: None,
                }),
            }
            if self.files.len() + self.unavailable.len() > self.most {
                return Err(too_many(
                    link(&item.id),
                    self.most,
                    "pass the link of each subfolder you need to `fetchloom add`",
                ));
            }
        }
        Ok(())
    }
}

/// whether drive shows folder `item` to anyone who has its link, by asking for its page.
pub(super) async fn read_root(item: &Item, api: &impl Api) -> Result<(), Error> {
    let root = Key {
        id: item.id.clone(),
        resource: item.resource.clone(),
    };
    read(item, api, &root, "").await.map(drop)
}

/// lists the folders `walk` queues, up to `window` at once. it reads each answer in the order the
/// walk queued its folder, so it finds, refuses and stops at what it would asking for one folder
/// at a time.
async fn walk_together(
    item: &Item,
    api: &impl Api,
    walk: &mut Walk,
    window: usize,
) -> Result<(), Error> {
    let mut ahead = crate::source::ahead::Ahead::new(window);
    let mut refused = false;
    loop {
        while !refused
            && ahead.has_room()
            && let Some((key, path)) = walk.folders.pop_front()
        {
            match page_url(item, &key) {
                Ok(url) => ahead.ask(path, async move { api.get(&url).await }),
                Err(error) => {
                    ahead.answered(path, Err(error));
                    refused = true;
                }
            }
        }
        let Some((path, answer)) = ahead.next().await else {
            return Ok(());
        };
        let page = page_of(item, &answer?, &path)?;
        walk.add(item, &path, page)?;
    }
}

/// where drive embeds the folder pages it shows anyone who has their link.
const EMBEDDED: &str = "https://drive.google.com/embeddedfolderview";

/// the link of the page of the folder `key` names.
fn page_url(item: &Item, key: &Key) -> Result<Url, Error> {
    let mut url = Url::parse(EMBEDDED).map_err(|err| unreadable(item, &err.to_string()))?;
    url.query_pairs_mut().append_pair("id", &key.id);
    if let Some(resource) = &key.resource {
        url.query_pairs_mut().append_pair("resourcekey", resource);
    }
    Ok(url)
}

/// asks drive for the page of the folder `key` names, found at `path` inside the folder `item`.
async fn read(item: &Item, api: &impl Api, key: &Key, path: &str) -> Result<Page, Error> {
    let url = page_url(item, key)?;
    let response = api.get(&url).await?;
    page_of(item, &response, path)
}

/// the folder page `response` holds, for the folder at `path` inside the folder `item`, or why
/// drive did not show it.
fn page_of(item: &Item, response: &crate::net::Response, path: &str) -> Result<Page, Error> {
    let what = if path.is_empty() {
        link(&item.id)
    } else {
        format!("the folder {path} in {}", link(&item.id))
    };
    let signing_in = response.url.host_str() == Some("accounts.google.com");
    match response.status {
        200 if !signing_in => {
            parse(&response.text()).ok_or_else(|| unreadable(item, "a folder page has no list"))
        }
        200 | 401 | 403 => Err(Error::new(
            Kind::AuthRequired,
            format!("{what} is not shared with anyone who has the link"),
        )
        .help(trust(&item.id))),
        404 | 410 => Err(
            Error::new(Kind::ReferenceUnresolved, format!("{what} does not exist"))
                .help("check the link in a browser. a folder that was deleted cannot be fetched"),
        ),
        status => Err(Error::new(
            Kind::NetworkStatus,
            format!("drive answered {status} for {what}"),
        )),
    }
}

/// reads a folder page: the folder's name, then the name and link of each entry. none when the
/// page holds no list of entries.
fn parse(text: &str) -> Option<Page> {
    let base = Url::parse("https://drive.google.com/").ok()?;
    let name = html::text(html::between(text, "<title>", "</title>")?);
    let list = &text[text.find("<div class=\"flip-entries\">")?..];
    let mut entries = Vec::new();
    for part in list.split("<div class=\"flip-entry\"").skip(1) {
        let href = html::attribute(part, "href")?;
        let name = html::text(html::between(
            part,
            "<div class=\"flip-entry-title\">",
            "</div>",
        )?);
        let link = base.join(&href).ok().and_then(|url| {
            let item = Item::from_link(&url)?;
            let folder = match item.kind {
                ItemKind::File => false,
                ItemKind::Folder => true,
                ItemKind::Open => return None,
            };
            Some((
                Key {
                    id: item.id,
                    resource: item.resource,
                },
                folder,
            ))
        });
        entries.push(Entry { name, link });
    }
    Some(Page { name, entries })
}

fn unreadable(item: &Item, reason: &str) -> Error {
    Error::new(
        Kind::SourceInvalid,
        format!(
            "drive sent a folder page for {} that fetchloom cannot read: {reason}",
            link(&item.id)
        ),
    )
    .help(crate::error::report_answer())
}

/// a folder's link as drive shares it.
pub(super) fn link(id: &str) -> String {
    format!("https://drive.google.com/drive/folders/{id}")
}

#[cfg(test)]
mod tests {
    use super::super::{is_id, page};
    use super::*;

    /// with any page drive could send nothing panics, undoing references never lengthens text, each
    /// folder entry links a drive id, and a download page leads on only after a 200, to https.
    #[test]
    fn fuzz_drive_pages() {
        let asked = [
            "https://drive.usercontent.google.com/download?id=1s52ek_4YTDRt_EOkx1FS53u-vJa0c4nu&export=download&confirm=t",
            "https://accounts.google.com/v3/signin/identifier?continue=https://drive.usercontent.google.com/download?id%3D15J0eCL77fHbItA249epT3i2iOx4VwJGI",
        ]
        .map(|link| Url::parse(link).unwrap());
        bolero::check!().for_each(|bytes| {
            let text = String::from_utf8_lossy(bytes);
            let plain = html::unescape(&text);
            assert!(plain.len() <= text.len(), "{text:?}");
            assert!(text.contains('&') || plain == text, "{text:?}");
            assert!(html::text(&text).len() <= text.len(), "{text:?}");
            if let Some(inside) = html::between(&text, "<p>", "</p>") {
                assert!(text.contains(&format!("<p>{inside}</p>")), "{text:?}");
            }
            if let Some(page) = parse(&text) {
                for entry in page.entries {
                    if let Some((key, _)) = entry.link {
                        assert!(is_id(&key.id), "{:?}", key.id);
                    }
                }
            }
            for asked in &asked {
                for status in [200, 401, 403, 404, 410, 429, 500] {
                    if let Ok(next) = page::divert(asked, status, &text) {
                        assert_eq!(status, 200, "{text:?}");
                        assert_eq!(next.scheme(), "https", "{next}");
                    }
                }
            }
        });
    }
}
