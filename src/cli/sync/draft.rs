//! a dataset on its way into data.lock. it is resolved and filtered, and every hash that no source
//! states is filled in from earlier locks or from the bytes themselves.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io;

use url::Url;

use super::super::fetch::{self, Job};
use super::unpack::Unpack;
use crate::archive::{self, Packed, parts};
use crate::cache::{Cache, UrlRecord, decompressed_key, parts_key};
use crate::digest::Sha256;
use crate::error::{Error, Kind};
use crate::glob::{self, Glob};
use crate::name;
use crate::net::{Expect, Fetch, Fetched, Listed};
use crate::output::{Output, Warning};
use crate::plan::Patterns;
use crate::project::lock::{self, Locked, LockedFile};
use crate::project::manifest::{Entry, Source};
use crate::source::list::Checksum;
use crate::source::{self, Access, Blob, Listing, Remote};
use crate::stop::Stop;
use crate::threads::Threads;
use crate::units;

#[expect(
    clippy::struct_excessive_bools,
    reason = "each says one thing of the dataset apart from the others"
)]
pub(super) struct Draft {
    name: String,
    reference: String,
    spec: String,
    extract: bool,
    /// whether single compressed files decompress.
    decompress: bool,
    /// whether a web page is the data the entry asks for.
    web_page: bool,
    /// where the entry's patterns were written, for the help of an error.
    patterns: Patterns,
    /// what the listing resolved to and says about the dataset, as data.lock records them.
    resolved: String,
    title: Option<String>,
    license: Option<String>,
    doi: Option<String>,
    access: Access,
    /// whether file links pin the object version their bytes were, as S3's do.
    versions: bool,
    files: Vec<DraftFile>,
    /// the archives among the files, worked out once sync asks and kept while no path changes.
    kept_archives: Option<std::sync::OnceLock<Archives>>,
}

struct DraftFile {
    remote: Remote,
    path: String,
    /// the S3 version that the bytes were, once known. the file's link in data.lock pins it.
    version: Option<String>,
    /// the hash and size once known: stated, carried from data.lock, or learned from the bytes.
    known: Option<(Sha256, u64)>,
    /// for an archive, the tree hash of what it unpacks to, once known.
    unpacks_to: Option<Sha256>,
    /// the pin that data.lock had for a file that an upgrade asks about again, since no checksum
    /// tells whether its bytes changed. only a dry run, which cannot ask, plans with it.
    was: Option<LockedFile>,
    /// whether a members table of the dataset chooses files inside it.
    tabled: bool,
    /// what a folder listing says about the file's size. it alone plans the file's download.
    listed: Listed,
}

/// the files of `previous` by their link. with `versions`, a link pinned to an object version is
/// keyed by the link without the version.
fn by_link(previous: Option<&Locked>, versions: bool) -> HashMap<String, Vec<&LockedFile>> {
    let mut by_url: HashMap<String, Vec<&LockedFile>> = HashMap::new();
    for file in previous.iter().flat_map(|locked| &locked.files) {
        let link = Url::parse(&file.url)
            .ok()
            .filter(|_| versions)
            .and_then(|url| crate::net::s3::unversioned(&url))
            .map_or_else(|| file.url.clone(), |(url, _)| url.to_string());
        by_url.entry(link).or_default().push(file);
    }
    by_url
}

/// a file that a dry run stands a hash in for, as `<dataset>/<path>`, with the hash its source
/// states, such as a list that gives no size: its SHA-256, else its MD5.
pub(super) type Guess = (String, Option<Checksum>);

impl Draft {
    /// [`Draft::proving`] on the default threads, as tests draft a dataset.
    #[cfg(test)]
    pub(super) fn new(
        name: &str,
        entry: &Entry,
        source: &Source,
        listing: Listing,
        previous: Option<&Locked>,
        upgrading: bool,
        cache: &Cache,
    ) -> Result<Draft, Error> {
        Draft::proving(
            name,
            entry,
            source,
            listing,
            (previous, upgrading),
            cache,
            Threads::default(),
        )
    }

    /// a dataset's files with every hash that is known without a download: stated, carried from
    /// data.lock, or remembered from an earlier download. an upgrade carries no pin that no
    /// checksum backs, since only asking the server tells whether its bytes changed. the MD5
    /// records, in a cache that others may write, for the files it asks about one at a time are
    /// proved first, at once, on `threads`.
    pub(super) fn proving(
        name: &str,
        entry: &Entry,
        source: &Source,
        listing: Listing,
        (previous, upgrading): (Option<&Locked>, bool),
        cache: &Cache,
        threads: Threads,
    ) -> Result<Draft, Error> {
        let previous = previous.filter(|locked| !lock::page_no_longer_asked(locked, source));
        // data.lock's files by their link, so a dataset of many files needs no search for each. a
        // link pinned to an object version is keyed by the link without it, as the listing gives it
        let versions = listing.resolved.keeps_versions();
        let by_url = by_link(previous, versions);
        // when listed again at the revision data.lock pins, a revision nobody can change holds the
        // same bytes, so an upgrade has nothing to ask of its files
        let asks = upgrading
            && !(listing.resolved.fixes_bytes()
                && previous.is_some_and(|locked| locked.resolved == listing.resolved.to_string()));
        let remotes = filter(name, entry, &listing)?;
        prove_ahead(cache, threads, &remotes, &by_url, asks);
        let files = remotes
            .into_iter()
            .map(|remote| {
                let pinned = remote.sha256.is_some() || remote.md5.is_some();
                let found = carried(&by_url, &remote);
                let earlier = found.filter(|_| pinned || !asks);
                let was = found.filter(|_| earlier.is_none()).cloned();
                let stated = match (remote.sha256, remote.size) {
                    (Some(_), Some(_)) => None,
                    _ if earlier.is_some() => None,
                    _ => stated(cache, &remote),
                };
                let listed = match (remote.sha256, earlier, &stated) {
                    (None, None, None) => {
                        let was = was.as_ref().map(|was| &was.sha256);
                        unchanged(cache, &remote, was, source)
                    }
                    _ => None,
                };
                let known = match (remote.sha256, remote.size) {
                    (Some(sha256), Some(size)) => Some((sha256, size)),
                    _ => earlier
                        .map(|file| (file.sha256, file.size))
                        .or_else(|| stated.as_ref().map(|stated| (stated.digest, stated.size)))
                        .or_else(|| listed.as_ref().map(|record| (record.sha256, record.size))),
                };
                // a carried pin keeps its link as data.lock has it, version and all
                let version = stated
                    .and_then(|stated| stated.version)
                    .or_else(|| listed.and_then(|record| record.validators.version));
                // carried over, a file keeps the path data.lock gave it. that is either a name its
                // server gave or the zip its source wrapped it in
                let path = earlier.map_or_else(|| remote.path.clone(), |file| file.path.clone());
                // the same bytes unpack to the same files while the dataset unpacks and the name
                // says archive, or while it decompresses and the name says compressed. an upgrade
                // pins this machine's record of them instead, so a tree that another fetchloom
                // version pinned is replaced without downloading again
                let decompressed =
                    archive::decompressed_as(source.decompress, &path).and_then(Result::ok);
                let unpacks = decompressed.is_some()
                    || source.extract && archive::by_name(&path) == Some(Packed::Archive);
                let unpacks_to = earlier
                    .filter(|file| unpacks && known == Some((file.sha256, file.size)))
                    .and_then(|file| {
                        let recorded = if upgrading {
                            let key = record_key(file.sha256, decompressed.as_deref());
                            cache.unpacked_tree(&key)
                        } else {
                            None
                        };
                        recorded.or(file.unpacks_to)
                    });
                let remote = match earlier {
                    Some(file) if versions => Remote {
                        url: Url::parse(&file.url).unwrap_or(remote.url),
                        ..remote
                    },
                    _ => remote,
                };
                let tabled = source.members.get(&path).is_some();
                DraftFile {
                    listed: listing.listed(&remote),
                    remote,
                    path,
                    version,
                    known,
                    unpacks_to,
                    was,
                    tabled,
                }
            })
            .collect();
        let mut draft = Draft {
            name: name.to_owned(),
            reference: source.reference.clone(),
            spec: lock::spec(source),
            extract: source.extract,
            decompress: source.decompress,
            web_page: source.web_page,
            patterns: written(entry),
            resolved: listing.resolved.to_string(),
            title: listing.title,
            license: listing.license,
            doi: listing.doi,
            access: listing.access,
            versions,
            files,
            kept_archives: None,
        };
        draft.recall_split(cache);
        draft.carry_split(previous, upgrading, cache);
        Ok(draft)
    }

    /// fills in the hash of each git repository file whose blob an earlier download here brought,
    /// without downloading it again. the cache's record of the blob names the object. failing
    /// that, `previous`, data.lock's pin of the same file at its earlier commit, names it, since a
    /// sync of data.lock brought those bytes. a pin whose link names the blob itself, as a private
    /// repository's link at github's api does, is the same file at any commit. the object's bytes
    /// must still be that blob. a cache that only this user writes takes this from its own record
    /// without reading the object, while nothing casts doubt on the object. the records are looked
    /// up first, then the bytes they name are checked at once. when `recording` is true, a pin's
    /// bytes found to be the blob are recorded, as a download's are, so a later commit that moves
    /// the file finds them.
    pub(super) fn recall_blobs(
        &mut self,
        cache: &Cache,
        (previous, recording): (Option<&Locked>, bool),
        threads: Threads,
        stop: &Stop,
    ) -> Result<(), Error> {
        let mut pins: Option<HashMap<String, &LockedFile>> = None;
        let recorded: Vec<Proof<'_>> = self
            .files
            .iter()
            .enumerate()
            .filter_map(|(index, file)| {
                let blob = file.remote.blob.as_ref().filter(|_| file.known.is_none())?;
                let (sha256, size, pinned) =
                    if let Some((sha256, size)) = cache.blob_record(&blob.repository, &blob.id) {
                        (sha256, size, false)
                    } else {
                        let pins = pins.get_or_insert_with(|| {
                            let files = previous.iter().flat_map(|locked| &locked.files);
                            files
                                .flat_map(|file| {
                                    [(file.url.clone(), file), (without_commit(&file.url), file)]
                                })
                                .collect()
                        });
                        let url = file.remote.url.as_str();
                        let pin = pins.get(url).or_else(|| pins.get(&without_commit(url)))?;
                        (pin.sha256, pin.size, true)
                    };
                let sized = file.remote.size.is_none_or(|listed| listed == size);
                sized.then_some((index, blob, sha256, size, pinned))
            })
            .collect();
        let held = prove_blobs(cache, &recorded, recording, threads, stop);
        let recorded: Vec<(usize, Sha256, u64)> = recorded
            .into_iter()
            .map(|(index, _, sha256, size, _)| (index, sha256, size))
            .collect();
        for ((index, sha256, size), held) in recorded.into_iter().zip(held) {
            match held {
                Ok(true) => self.files[index].known = Some((sha256, size)),
                Ok(false) => {
                    tracing::debug!(path = %self.files[index].path, "the cache holds no bytes of its blob");
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => return Err(Stop::stopped()),
                Err(err) => tracing::debug!(%err, "could not check the cached bytes of a blob"),
            }
        }
        Ok(())
    }

    /// the blob that file `index` of a git repository is, as its tree states.
    pub(super) fn blob(&self, index: usize) -> Option<&Blob> {
        self.files[index].remote.blob.as_ref()
    }

    /// fills in the parts of each split archive that no checksum pins, from the records of what
    /// their links served. this applies while the listing's strong `ETag`s and sizes match all the
    /// parts and the files those parts unpacked to are in the cache, as a lone archive is known
    /// once its own bytes are gone.
    fn recall_split(&mut self, cache: &Cache) {
        // a source that states a checksum for every file, as most do, leaves nothing to recall
        let unpinned = |file: &DraftFile| {
            file.known.is_none() && file.remote.sha256.is_none() && file.remote.md5.is_none()
        };
        if !self.files.iter().any(unpinned) {
            return;
        }
        for unit in self.archives().unpack {
            let Unit::Split(set) = unit else {
                continue;
            };
            let Some(records) = self.recalled(&set, cache, |file| {
                listed_record(
                    cache,
                    &file.remote,
                    file.was.as_ref().map(|was| &was.sha256),
                )
            }) else {
                continue;
            };
            for (index, record) in set.into_iter().zip(records) {
                let file = &mut self.files[index];
                file.known = Some((record.sha256, record.size));
                file.version = record.validators.version;
            }
        }
    }

    /// the records that `record` finds for the parts `set`, which no checksum pins and no other
    /// way knows. they apply when the parts they name unpacked here and the cache holds every file
    /// they made.
    fn recalled(
        &self,
        set: &[usize],
        cache: &Cache,
        record: impl Fn(&DraftFile) -> Option<UrlRecord>,
    ) -> Option<Vec<UrlRecord>> {
        let records = set
            .iter()
            .map(|index| {
                let file = &self.files[*index];
                let remote = &file.remote;
                let unknown =
                    file.known.is_none() && remote.sha256.is_none() && remote.md5.is_none();
                unknown.then(|| record(file)).flatten()
            })
            .collect::<Option<Vec<UrlRecord>>>()?;
        let key = parts_key(records.iter().map(|record| (record.sha256, record.size)));
        let was = set
            .first()
            .and_then(|first| self.files[*first].was.as_ref())
            .and_then(|was| was.unpacks_to);
        cache
            .holds_unpacked_as(&key, was.as_ref())
            .then_some(records)
    }

    /// gives each split archive's first part its pinned tree while every part is the one pinned,
    /// or for an upgrade the tree recorded here. a changed, new or gone part makes another
    /// archive.
    fn carry_split(&mut self, previous: Option<&Locked>, upgrading: bool, cache: &Cache) {
        let pinned = previous.map(|locked| lock::archives::pinned(&locked.files));
        let earlier: HashMap<&str, lock::archives::Archive<'_>> = pinned
            .into_iter()
            .flatten()
            .filter_map(|pinned| match pinned {
                lock::archives::Pinned::Archive(archive) if !archive.parts.is_empty() => {
                    Some((archive.file.path.as_str(), archive))
                }
                _ => None,
            })
            .collect();
        for unit in self.archives().unpack {
            let Unit::Split(set) = &unit else {
                continue;
            };
            let key = unit.key(&self.files, |file| file.known);
            let was = earlier
                .get(self.files[set[0]].path.as_str())
                .filter(|archive| Some(archive.key()) == key)
                .and_then(|archive| archive.file.unpacks_to);
            let recorded = key
                .filter(|_| upgrading)
                .and_then(|key| cache.unpacked_tree(&key));
            self.files[set[0]].unpacks_to = recorded.or(was);
        }
    }

    /// the archives among the dataset's files, by their names, while it unpacks, and the single
    /// compressed files while it decompresses.
    fn archives(&self) -> Archives {
        let worked_out = || {
            archives(
                self.files.iter().map(|file| file.path.as_str()),
                self.extract,
                self.decompress,
            )
        };
        match &self.kept_archives {
            Some(kept) => kept.get_or_init(worked_out).clone(),
            None => worked_out(),
        }
    }

    /// works the archives among the files out once and keeps them until a download renames a
    /// file, instead of working them out at each ask.
    pub(super) fn keep_archives(&mut self) {
        self.kept_archives = Some(std::sync::OnceLock::new());
    }

    /// refuses a single compressed file that the dataset decompresses when no file may take its
    /// name without the ending, such as `aux.gz`. [`filter`] refuses each name that a download
    /// cannot change before any byte moves. this one is for the names that downloads gave. `added`
    /// names the datasets an add brings, whose patterns came on its command line.
    pub(super) fn refuse_names(&self, added: &BTreeSet<String>) -> Result<(), Error> {
        let patterns = if added.contains(&self.name) {
            Patterns::OnCommandLine
        } else {
            self.patterns
        };
        match self.archives().refused.into_iter().next() {
            Some((_, why)) => Err(refused_name(&self.name, why, patterns)),
            None => Ok(()),
        }
    }

    /// what the parts `set` are, each part's SHA-256 and size in order, once every one is known.
    fn parts(&self, set: &[usize]) -> Option<Vec<(Sha256, u64)>> {
        set.iter().map(|index| self.files[*index].known).collect()
    }

    /// what this machine recorded the archive `unit` unpacks to, once its bytes are known. in a
    /// cache that others may write, only the tree that data.lock pinned it unpacking to counts.
    fn recorded(&self, unit: &Unit, cache: &Cache) -> Option<Sha256> {
        let was = self.files[unit.first()]
            .was
            .as_ref()
            .and_then(|was| was.unpacks_to);
        let key = unit.key(&self.files, |file| file.known)?;
        cache.unpacked_tree_as(&key, was.as_ref())
    }

    /// a dataset whose entry changed only in `extract`, drafted from the files data.lock pins with
    /// no listing. what each archive unpacks to is learned again, as for any draft.
    pub(super) fn switched(
        entry: &Entry,
        source: &Source,
        locked: &Locked,
    ) -> Result<Draft, Error> {
        let files = locked
            .files
            .iter()
            .map(|file| {
                let remote = Remote {
                    path: file.path.clone(),
                    size: Some(file.size),
                    sha256: Some(file.sha256),
                    md5: file.md5,
                    url: link(&locked.name, file)?,
                    named_by_server: false,
                    etag: None,
                    blob: None,
                };
                Ok(DraftFile {
                    remote,
                    path: file.path.clone(),
                    version: None,
                    known: Some((file.sha256, file.size)),
                    unpacks_to: None,
                    was: None,
                    tabled: source.members.get(&file.path).is_some(),
                    listed: Listed::No,
                })
            })
            .collect::<Result<_, Error>>()?;
        let draft = Draft {
            name: locked.name.clone(),
            reference: source.reference.clone(),
            spec: lock::spec(source),
            extract: source.extract,
            decompress: source.decompress,
            web_page: source.web_page,
            patterns: written(entry),
            resolved: locked.resolved.clone(),
            title: locked.title.clone(),
            license: locked.license.clone(),
            doi: locked.doi.clone(),
            access: locked.access,
            versions: false,
            files,
            kept_archives: None,
        };
        draft.refuse_names(&BTreeSet::new())?;
        Ok(draft)
    }

    /// the downloads this dataset needs, each with the index of the file whose hash it learns.
    /// they are files of unknown hash and archives to unpack, each part of a split archive
    /// included. a file that no checksum pins is asked about with what its URL served before, so
    /// held bytes are not sent again.
    pub(super) fn jobs(&self, cache: &Cache) -> Vec<(Option<usize>, Job)> {
        let mut unpacking = vec![false; self.files.len()];
        let mut whole = vec![false; self.files.len()];
        let mut held = vec![None; self.files.len()];
        for unit in self.archives().unpack {
            if let Unit::Whole(index) = unit {
                whole[index] = true;
            }
            // a part of an archive that this cache unpacked is asked whether it changed, as a lone
            // archive is, instead of being downloaded again
            if let Unit::Split(set) = &unit
                && let Some(records) = self.recalled(set, cache, |file| {
                    let was = file.was.as_ref().map(|was| &was.sha256);
                    cache
                        .vouched_url_record(file.remote.url.as_str(), was)
                        .filter(|record| !record.page)
                })
            {
                for (index, record) in set.iter().zip(records) {
                    held[*index] = Some(record.sha256);
                }
            }
            if self.files[unit.first()].unpacks_to.is_none()
                && self.recorded(&unit, cache).is_none()
            {
                for index in unit.files() {
                    unpacking[index] = true;
                }
            }
        }
        let mut jobs = Vec::new();
        for (index, file) in self.files.iter().enumerate() {
            let remote = &file.remote;
            let (expect, learn) = match file.known {
                None => (
                    Expect {
                        sha256: remote.sha256,
                        md5: remote.md5,
                        size: remote.expected_size(),
                    },
                    true,
                ),
                Some((sha256, size))
                    if unpacking[index] && cache.find(&sha256, Some(size)).is_none() =>
                {
                    let expect = Expect {
                        sha256: Some(sha256),
                        md5: remote.md5,
                        size: Some(size),
                    };
                    (expect, false)
                }
                Some(_) => continue,
            };

            let fetch = Fetch {
                expect,
                listed: if learn { file.listed } else { Listed::No },
                revalidate: learn && remote.sha256.is_none() && remote.md5.is_none(),
                record: vouched_by_server(&self.resolved, remote.url.as_str()),
                held: held[index],
                was: file.was.as_ref().map(|was| was.sha256),
                unpacked_was: file.was.as_ref().and_then(|was| was.unpacks_to),
                unpack: whole[index],
                page: self.web_page,
                named: learn && remote.named_by_server,
                ..source::fetch_plan(&remote.url)
            };
            let job = Job {
                fetch,
                label: format!("{}/{}", self.name, file.path),
                dataset: Some(self.name.clone()),
                named_by_caller: false,
                again: None,
            };
            jobs.push((learn.then_some(index), job));
        }
        jobs
    }

    /// the downloads that placing makes once the lock is done. they are the files whose hash is
    /// known, that unpack nothing and that the cache lacks, which [`Draft::jobs`] leaves for
    /// later.
    pub(super) fn ahead(&self, cache: &Cache) -> Vec<Job> {
        let mut unpacking = vec![false; self.files.len()];
        for unit in self.archives().unpack {
            for index in unit.files() {
                unpacking[index] = true;
            }
        }
        self.files
            .iter()
            .zip(unpacking)
            .filter_map(|(file, unpacking)| {
                let (sha256, size) = file.known?;
                if unpacking
                    || file.unpacks_to.is_some()
                    || cache.find(&sha256, Some(size)).is_some()
                {
                    return None;
                }
                let fetch = Fetch {
                    expect: Expect {
                        sha256: Some(sha256),
                        md5: file.remote.md5,
                        size: Some(size),
                    },
                    record: vouched_by_server(&self.resolved, file.remote.url.as_str()),
                    ..source::fetch_plan(&file.remote.url)
                };
                Some(Job {
                    fetch,
                    label: format!("{}/{}", self.name, file.path),
                    dataset: Some(self.name.clone()),
                    named_by_caller: false,
                    again: None,
                })
            })
            .collect()
    }

    /// records what the bytes of file `index` turned out to be, and the zip that a source wrapped
    /// it in.
    pub(super) fn learn(&mut self, index: usize, fetched: &Fetched, cache: &Cache) {
        let file = &mut self.files[index];
        file.known = Some((fetched.digest, fetched.size));
        file.version.clone_from(&fetched.version);
        let before = self.kept_archives.is_some().then(|| file.path.clone());
        if file.remote.named_by_server
            && let Some(given) = fetched.name.as_deref().and_then(name::sanitize)
        {
            file.path = given;
        }
        let path = std::mem::take(&mut file.path);
        file.path = fetch::wrapped(cache, &file.remote, path, &fetched.digest);
        if before.is_some_and(|before| before != file.path)
            && let Some(kept) = &mut self.kept_archives
        {
            kept.take();
        }
    }

    /// the entry as the clash check before any download sees it, with a stand-in for each hash
    /// that only a download learns. a file whose path [`Draft::learn`] may change, and an archive
    /// never unpacked here, stand as archives with no record, left to the check after the
    /// downloads.
    pub(super) fn foreseen(&self, cache: &Cache) -> Locked {
        let mut trees: Vec<Option<Sha256>> = self
            .files
            .iter()
            .map(|file| {
                renamed_by_download(file)
                    .then(|| stand_in(&format!("{}/{} unpacked", self.name, file.path)))
            })
            .collect();
        for unit in self.archives().unpack {
            let index = unit.first();
            let label = format!("{}/{} unpacked", self.name, self.files[index].path);
            trees[index] = trees[index]
                .or(self.files[index].unpacks_to)
                .or_else(|| self.recorded(&unit, cache))
                .or_else(|| Some(stand_in(&label)));
        }
        let mut files: Vec<LockedFile> = self
            .files
            .iter()
            .zip(trees)
            .map(|(file, unpacks_to)| {
                let label = format!("{}/{}", self.name, file.path);
                let (sha256, size) = file
                    .known
                    .unwrap_or_else(|| (stand_in(&label), file.remote.size.unwrap_or_default()));
                LockedFile {
                    path: file.path.clone(),
                    size,
                    sha256,
                    md5: file.remote.md5,
                    url: file.remote.url.to_string(),
                    unpacks_to,
                }
            })
            .collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Locked {
            name: self.name.clone(),
            reference: self.reference.clone(),
            spec: self.spec.clone(),
            at: None,
            extract: self.extract,
            decompress: self.decompress,
            web_page: self.web_page,
            resolved: self.resolved.clone(),
            title: None,
            license: None,
            doi: None,
            access: self.access,
            timestamp: String::new(),
            files,
        }
    }

    /// the archives to unpack to learn what they hold, each with the index of the file that
    /// carries its tree, which is a split archive's first part. an archive unpacked here before is
    /// known from its record.
    pub(super) fn unknown_archives(&mut self, cache: &Cache) -> Vec<(usize, Unpack)> {
        let mut todo = Vec::new();
        for unit in self.archives().unpack {
            let index = unit.first();
            if self.files[index].unpacks_to.is_some() {
                continue;
            }
            if let Some(tree) = self.recorded(&unit, cache) {
                self.files[index].unpacks_to = Some(tree);
                continue;
            }
            let label = format!("{}/{}", self.name, self.files[index].path);
            let unpack = match &unit {
                Unit::Whole(index) => self.files[*index]
                    .known
                    .map(|(archive, size)| Unpack::whole(archive, size, label, None)),
                Unit::Split(set) => self
                    .parts(set)
                    .map(|parts| Unpack::split(parts, label, None)),
                Unit::Decompressed(index, name) => {
                    self.files[*index].known.map(|(packed, size)| {
                        Unpack::decompressed(packed, size, name.clone(), label, None)
                    })
                }
            };
            todo.extend(unpack.map(|unpack| (index, unpack)));
        }
        todo
    }

    /// records what file `index` unpacked to, or that its bytes are no archive after all.
    pub(super) fn unpacked(&mut self, index: usize, tree: Option<Sha256>) {
        self.files[index].unpacks_to = tree;
    }

    /// the archives in this dataset that stay packed, each with the dataset, its path and why.
    pub(super) fn left_packed(&self) -> Vec<(&str, &str, Why)> {
        self.archives()
            .packed
            .into_iter()
            .map(|(index, why)| (self.name.as_str(), self.files[index].path.as_str(), why))
            .collect()
    }

    /// the numbered tar shards among the dataset's files while its archives unpack, when no
    /// members table covers one. such a table chooses to unpack them.
    pub(super) fn shards(&self) -> Option<archive::Shards<'_>> {
        if !self.extract {
            return None;
        }
        let shards = archive::shards(self.files.iter().map(|file| file.path.as_str()))?;
        let key = Glob::new(&shards.key()).ok();
        let tabled = self
            .files
            .iter()
            .any(|file| file.tabled && key.as_ref().is_some_and(|key| key.matches(&file.path)));
        (!tabled).then_some(shards)
    }

    /// the entry that a dry run plans with, never written. it is [`Draft::finish`] with a stand-in
    /// that matches no cached object for each hash that only a download or unpacking learns. it
    /// also returns the files, as `<dataset>/<path>`, whose hash is a stand-in, each with the
    /// SHA-256 its source states, as a list does with no size. a file that an upgrade asks about
    /// again keeps its pin.
    pub(super) fn stand_in(mut self, now: &str) -> Result<(Locked, Vec<Guess>), Error> {
        let mut guessed = Vec::new();
        for file in &mut self.files {
            if file.known.is_none() {
                if let Some(was) = &file.was {
                    file.known = Some((was.sha256, was.size));
                    file.unpacks_to = was.unpacks_to;
                } else {
                    let label = format!("{}/{}", self.name, file.path);
                    let size = file.remote.size.unwrap_or_default();
                    file.known = Some((stand_in(&label), size));
                    let stated = (file.remote.sha256.map(Checksum::Sha256))
                        .or(file.remote.md5.map(Checksum::Md5));
                    guessed.push((label, stated));
                }
            }
        }
        for unit in self.archives().unpack {
            let file = &mut self.files[unit.first()];
            if file.unpacks_to.is_none() {
                let label = format!("{}/{}", self.name, file.path);
                file.unpacks_to = Some(stand_in(&format!("{label} unpacked")));
            }
        }
        Ok((self.finish(now)?, guessed))
    }

    /// the entry for data.lock. two files pinned on one path would leave a data.lock that no run
    /// can read, as when a source wrapped a file in a zip named like another file it lists.
    pub(super) fn finish(self, now: &str) -> Result<Locked, Error> {
        let patterns = self.patterns;
        let versions = self.versions;
        let mut files: Vec<LockedFile> = self
            .files
            .into_iter()
            .filter_map(|file| {
                let (sha256, size) = file.known?;
                let url = match file.version.as_deref().filter(|_| versions) {
                    Some(version) => crate::net::s3::with_version(&file.remote.url, version),
                    None => file.remote.url,
                };
                Some(LockedFile {
                    path: file.path,
                    size,
                    sha256,
                    md5: file.remote.md5,
                    url: url.to_string(),
                    unpacks_to: file.unpacks_to,
                })
            })
            .collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        if let Some(pair) = files.windows(2).find(|pair| pair[0].path == pair[1].path) {
            let help = match patterns {
                Patterns::InDataToml => format!(
                    "leave one of them out with an exclude pattern in datasets.{} in data.toml",
                    self.name
                ),
                Patterns::OnCommandLine => "leave one of them out with --exclude".to_owned(),
            };
            return Err(Error::new(
                Kind::ProjectInvalid,
                format!(
                    "two files of {} would be pinned as {}",
                    self.name, pair[0].path
                ),
            )
            .help(help));
        }
        Ok(Locked {
            name: self.name,
            reference: self.reference,
            spec: self.spec,
            at: None,
            extract: self.extract,
            decompress: self.decompress,
            web_page: self.web_page,
            resolved: self.resolved,
            title: self.title,
            license: self.license,
            doi: self.doi,
            access: self.access,
            timestamp: now.to_owned(),
            files,
        })
    }
}

/// the pin of `locked`, an import, once data.toml switched its `extract` or its `at` to `entry`'s.
/// it has the same files, with what each archive unpacks to left to learn again.
pub(super) fn switched_import(entry: &Entry, locked: &Locked) -> Locked {
    let mut switched = locked.clone();
    switched.extract = entry.source.extract;
    switched.decompress = entry.source.decompress;
    switched.at.clone_from(&entry.at);
    for file in &mut switched.files {
        file.unpacks_to = None;
    }
    switched
}

/// the pin of `locked` once data.toml changed only its `at` to `entry`'s. it has the same files,
/// pinned for the folder that data.toml names.
pub(super) fn moved(entry: &Entry, locked: &Locked) -> Locked {
    let mut moved = locked.clone();
    moved.at.clone_from(&entry.at);
    moved
}

/// the pin of `locked` once `source`'s exclude leaves out the files at `paths`. it is made without
/// a listing, as relocking the same listing would pin it.
pub(in crate::cli) fn without_files(
    locked: &Locked,
    source: &Source,
    paths: &HashSet<&str>,
    now: &str,
) -> Locked {
    let mut kept = locked.clone();
    kept.files
        .retain(|file| !paths.contains(file.path.as_str()));
    // a page's pin that data.toml no longer asks for stays out of date, so a relock drops it
    if !lock::page_no_longer_asked(locked, source) {
        kept.spec = lock::spec(source);
    }
    now.clone_into(&mut kept.timestamp);
    kept
}

/// fills in, for a dry run, what each archive of `locked` unpacks to, or a stand-in. `locked` is
/// an import pinned whole. it returns the archives that a real run would unpack to learn it.
pub(super) fn stand_in_trees(locked: &mut Locked, cache: &Cache) -> Vec<String> {
    let mut unknown = Vec::new();
    let found = archives(
        locked.files.iter().map(|file| file.path.as_str()),
        locked.extract,
        locked.decompress,
    );
    for unit in found.unpack {
        let index = unit.first();
        if locked.files[index].unpacks_to.is_some() {
            continue;
        }
        let key = unit.key(&locked.files, |file| Some((file.sha256, file.size)));
        let label = format!("{}/{}", locked.name, locked.files[index].path);
        let recorded = key.and_then(|key| cache.unpacked_tree(&key));
        locked.files[index].unpacks_to = Some(recorded.unwrap_or_else(|| {
            let tree = stand_in(&format!("{label} unpacked"));
            unknown.push(label);
            tree
        }));
    }
    unknown
}

/// the archives among a dataset's files, by name: those that unpack, and those that stay packed,
/// with why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Archives {
    pub(super) unpack: Vec<Unit>,
    /// each archive that stays packed, by the index of the file a person's tools open first.
    pub(super) packed: Vec<(usize, Why)>,
    /// each single compressed file to decompress whose name without its ending no file may take,
    /// by its index, with why.
    pub(super) refused: Vec<(usize, String)>,
}

/// an archive that unpacks, by the index of each of its files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Unit {
    /// an archive in one file.
    Whole(usize),
    /// an archive split into parts, in order.
    Split(Vec<usize>),
    /// a single compressed file, and the name it decompresses to.
    Decompressed(usize, String),
}

impl Unit {
    /// the file to which data.lock gives what the archive unpacks to: the archive, or its first
    /// part.
    pub(super) fn first(&self) -> usize {
        match self {
            Unit::Whole(index) | Unit::Decompressed(index, _) => *index,
            Unit::Split(set) => set[0],
        }
    }

    /// every file of the archive, in order.
    pub(super) fn files(&self) -> Vec<usize> {
        match self {
            Unit::Whole(index) | Unit::Decompressed(index, _) => vec![*index],
            Unit::Split(set) => set.clone(),
        }
    }

    /// the key that the cache's record of what the archive unpacks to goes by. it is made from
    /// each of `files`' SHA-256 and size as `known` gives them, and is none while one is unknown.
    pub(super) fn key<T>(
        &self,
        files: &[T],
        known: impl Fn(&T) -> Option<(Sha256, u64)>,
    ) -> Option<Sha256> {
        Some(match self {
            Unit::Whole(index) => known(&files[*index])?.0,
            Unit::Split(set) => {
                let parts: Option<Vec<(Sha256, u64)>> =
                    set.iter().map(|index| known(&files[*index])).collect();
                parts_key(parts?)
            }
            Unit::Decompressed(index, name) => decompressed_key(&known(&files[*index])?.0, name),
        })
    }
}

/// why an archive stays packed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Why {
    /// fetchloom does not unpack its format, such as `rar`.
    Format(&'static str),
    /// its bytes are an archive of a format that fetchloom does not unpack, though its name is
    /// that of one it does, such as a rar named `.zip`.
    Bytes(&'static str),
    /// it spans several volumes that only its own tools join, such as rar's, or a zip's `.z01`
    /// and on.
    Volumes { format: &'static str, count: usize },
    /// it is split into parts, and the part at this path is missing.
    Missing(String),
}

/// the archives among `paths`, a dataset's files, by name. it finds none when `extract` is false,
/// and finds the single compressed files when `decompress` is true.
pub(super) fn archives<'a>(
    paths: impl Iterator<Item = &'a str>,
    extract: bool,
    decompress: bool,
) -> Archives {
    let mut found = Archives::default();
    if !extract && !decompress {
        return found;
    }
    let paths: Vec<&str> = paths.collect();
    let mut taken = vec![false; paths.len()];
    if extract {
        split_archives(&paths, &mut found, &mut taken);
    }
    for (index, path) in paths.iter().enumerate().filter(|(index, _)| !taken[*index]) {
        match archive::by_name(path) {
            Some(Packed::Archive) if extract => found.unpack.push(Unit::Whole(index)),
            Some(Packed::Unsupported(format)) if extract => {
                found.packed.push((index, Why::Format(format)));
            }
            None if decompress => match archive::decompressed_name(path) {
                Some(Ok(name)) => found.unpack.push(Unit::Decompressed(index, name)),
                Some(Err(why)) => found.refused.push((index, why)),
                None => {}
            },
            _ => {}
        }
    }
    found.unpack.sort_unstable_by_key(Unit::first);
    found.packed.sort_unstable_by_key(|(index, _)| *index);
    found
}

/// adds the split archives and spanned volumes among `paths` to `found`, marking each file of
/// them in `taken`.
fn split_archives(paths: &[&str], found: &mut Archives, taken: &mut [bool]) {
    let split = parts::split(paths.iter().copied());
    for set in split.sets {
        for index in &set {
            taken[*index] = true;
        }
        found.unpack.push(Unit::Split(set));
    }
    for (set, missing) in split.incomplete {
        for index in &set {
            taken[*index] = true;
        }
        found.packed.push((set[0], Why::Missing(missing)));
    }
    for volumes in split.volumes {
        for index in &volumes.files {
            taken[*index] = true;
        }
        let why = match volumes.files.len() {
            1 => Why::Format(volumes.format),
            count => Why::Volumes {
                format: volumes.format,
                count,
            },
        };
        found.packed.push((volumes.files[0], why));
    }
}

/// the key of the record of what the bytes `sha256` unpack to. for an archive it is their own
/// hash, and for a file that decompresses to `name` it is [`decompressed_key`] of both.
fn record_key(sha256: Sha256, decompressed: Option<&str>) -> Sha256 {
    decompressed.map_or(sha256, |name| decompressed_key(&sha256, name))
}

/// the refusal of a file that `dataset` decompresses, for `why` its name without the ending is not
/// a name a file may take.
pub(super) fn refused_name(dataset: &str, why: String, patterns: Patterns) -> Error {
    let help = match patterns {
        Patterns::OnCommandLine => {
            "leave it out with --exclude, or add it without --decompress".to_owned()
        }
        Patterns::InDataToml => format!(
            "leave it out with an exclude pattern in datasets.{dataset} in data.toml, or keep the file packed with decompress = false there"
        ),
    };
    Error::new(Kind::SourceInvalid, why).help(help)
}

pub(super) fn link(dataset: &str, file: &LockedFile) -> Result<Url, Error> {
    Url::parse(&file.url).map_err(|err| {
        Error::new(
            Kind::ProjectInvalid,
            format!(
                "data.lock has a broken link for {dataset}/{}: {err}",
                file.path
            ),
        )
        // `fetchloom lock` keeps a dataset whose entry did not change, link and all
        .help(format!(
            "restore data.lock from git, or run `{}`, which resolves it again and may pin newer data",
            crate::suggested::command(&format!("lock --upgrade {dataset}"))
        ))
    })
}

/// a git file's link with its commit left out, such as `…/lab/survey/*/data/rows.csv`. the links
/// of one file of one repository at two commits then read alike, and those of a fork's file do
/// not.
fn without_commit(url: &str) -> String {
    let commit = |segment: &str| {
        matches!(segment.len(), 40 | 64) && segment.bytes().all(|byte| byte.is_ascii_hexdigit())
    };
    url.split('/')
        .map(|segment| if commit(segment) { "*" } else { segment })
        .collect::<Vec<_>>()
        .join("/")
}

/// whether the file at `url` of the dataset resolved as `resolved` is one that only its server
/// vouches for. that is the dataset's own link, or a file below its folder's link, which no
/// source's checksum pins. a download of it keeps what the server sent, for an upgrade to ask
/// whether it changed.
pub(super) fn vouched_by_server(resolved: &str, url: &str) -> bool {
    url == resolved || (resolved.ends_with('/') && url.starts_with(resolved))
}

/// a hash that no bytes have, standing for one that only a download learns, for a dry run or the
/// clash check.
fn stand_in(what: &str) -> Sha256 {
    crate::digest::sha256(format!("fetchloom dry run stand-in for {what}").as_bytes())
}

/// whether downloading the file may still change its path, as [`Draft::learn`] does when a server
/// names the file or a source wraps it in a zip.
fn renamed_by_download(file: &DraftFile) -> bool {
    file.known.is_none() && source::may_rename(&file.remote, &file.path)
}

/// records each blob of `learned` as the object that a download brought for it, all at once,
/// where the object's bytes prove to be that blob. a record only spares a later download, so one
/// that cannot be written costs nothing more.
pub(super) fn remember_blobs(
    cache: &Cache,
    learned: &[(Blob, Sha256, u64)],
    threads: Threads,
    stop: &Stop,
) -> Result<(), Error> {
    let bytes = learned
        .iter()
        .fold(0_u64, |sum, (_, _, size)| sum.saturating_add(*size));
    let remembered =
        crate::place::run_hashes(learned, bytes, threads, None, |(blob, sha256, size)| {
            cache.remember_blob(&blob.repository, &blob.id, *sha256, *size, stop)
        });
    for (result, (blob, ..)) in remembered.into_iter().zip(learned) {
        match result {
            Ok(true) => {}
            Ok(false) => tracing::debug!(id = %blob.id, "the bytes downloaded are not the blob"),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => return Err(Stop::stopped()),
            Err(err) => tracing::debug!(%err, "could not record a downloaded blob"),
        }
    }
    Ok(())
}

/// the record of the bytes that an earlier download of this link proved to match the MD5 its
/// source states, with the S3 version they were.
fn stated(cache: &Cache, remote: &Remote) -> Option<crate::cache::Stated> {
    let stated = cache.stated(&remote.md5?, remote.url.as_str())?;
    if remote.sha256.is_some_and(|sha256| sha256 != stated.digest) {
        return None;
    }
    remote
        .size
        .is_none_or(|size| size == stated.size)
        .then_some(stated)
}

/// what the cache recorded the link served, while the listing's strong `ETag` and size match it
/// and the cache holds its bytes or files. `ETag`s are trusted to change, and a web page is asked
/// for again. `was` is data.lock's pin of the file, which alone a record in a cache that others
/// write may name.
fn unchanged(
    cache: &Cache,
    remote: &Remote,
    was: Option<&Sha256>,
    source: &Source,
) -> Option<UrlRecord> {
    let record = listed_record(cache, remote, was)?;
    let decompressed =
        archive::decompressed_as(source.decompress, &remote.path).and_then(Result::ok);
    let unpacks = decompressed.is_some()
        || source.extract && archive::by_name(&remote.path) == Some(Packed::Archive);
    let key = record_key(record.sha256, decompressed.as_deref());
    (cache.find(&record.sha256, Some(record.size)).is_some()
        || unpacks && cache.holds_unpacked(&key, None))
    .then_some(record)
}

/// what the cache recorded the link served, while the listing's strong `ETag` and size match it,
/// whether or not the cache still holds those bytes. a web page never counts. in a cache that
/// others may write, only a record naming `was`, data.lock's pin of the file, counts.
fn listed_record(cache: &Cache, remote: &Remote, was: Option<&Sha256>) -> Option<UrlRecord> {
    let etag = remote
        .etag
        .as_deref()
        .filter(|etag| etag.starts_with('"'))?;
    let size = remote.size?;
    let record = cache.vouched_url_record(remote.url.as_str(), was)?;
    (!record.page && record.size == size && record.validators.etag.as_deref() == Some(etag))
        .then_some(record)
}

/// proves at once, on `threads`, the MD5 records of the files of `remotes` that the draft asks the
/// cache about, as [`stated_ahead`] finds them. a cache that only this user writes proves nothing,
/// so its files are not gone through twice.
fn prove_ahead(
    cache: &Cache,
    threads: Threads,
    remotes: &[Remote],
    by_url: &HashMap<String, Vec<&LockedFile>>,
    asks: bool,
) {
    if cache.proves_md5_records() {
        cache.prove_md5s(&stated_ahead(remotes, by_url, asks), threads);
    }
}

/// the MD5 and link of each of `remotes` that the draft asks the cache about, as
/// [`Draft::proving`] decides. these are files with a stated MD5 that have neither a SHA-256 with
/// its size nor a pin that data.lock carries.
fn stated_ahead<'r>(
    remotes: &'r [Remote],
    by_url: &HashMap<String, Vec<&LockedFile>>,
    asks: bool,
) -> Vec<(crate::digest::Md5, &'r str)> {
    remotes
        .iter()
        .filter(|remote| {
            let pinned = remote.sha256.is_some() || remote.md5.is_some();
            let earlier = carried(by_url, remote).filter(|_| pinned || !asks);
            !matches!((remote.sha256, remote.size), (Some(_), Some(_))) && earlier.is_none()
        })
        .filter_map(|remote| Some((remote.md5?, remote.url.as_str())))
        .collect()
}

/// a blob that a relock checks the cache for. it holds the file's index, the blob, the object that
/// the cache's record or data.lock's pin names for it, the object's size, and whether data.lock's
/// pin named it.
type Proof<'a> = (usize, &'a Blob, Sha256, u64, bool);

/// the bytes that a pass over `proofs` reads, which size the workers it runs on. they are every
/// object's bytes, but only the pins' bytes when `marks` lets the cache's own records stand
/// unread, since a look tells those apart without reading them.
fn read_bytes(proofs: &[Proof<'_>], marks: Option<&HashMap<Sha256, u64>>) -> u64 {
    proofs
        .iter()
        .filter(|(.., pinned)| *pinned || marks.is_none())
        .fold(0_u64, |sum, (.., size, _)| sum.saturating_add(*size))
}

/// whether the cache holds each blob of `proofs` in the object named for it, in order. the pins
/// are read, and recorded when `recording` is true. the cache's own records are looked at where
/// [`Cache::blob_marks`] lets them stand unread, and those that a look finds in doubt are read in
/// a second pass, so each pass's workers are sized by the bytes it reads.
fn prove_blobs(
    cache: &Cache,
    proofs: &[Proof<'_>],
    recording: bool,
    threads: Threads,
    stop: &Stop,
) -> Vec<io::Result<bool>> {
    let read = |(_, blob, sha256, size, pinned): &Proof<'_>| {
        if *pinned && recording {
            cache.remember_blob(&blob.repository, &blob.id, *sha256, *size, stop)
        } else {
            cache.holds_blob(&blob.id, sha256, *size, stop)
        }
    };
    let marks = cache.blob_marks();
    let first = crate::place::run_hashes(
        proofs,
        read_bytes(proofs, marks.as_ref()),
        threads,
        None,
        |proof| {
            let (.., sha256, size, pinned) = *proof;
            match marks.as_ref().filter(|_| !pinned) {
                Some(marks) => cache.recorded_blob_stands(&sha256, size, marks).map(Ok),
                None => Some(read(proof)),
            }
        },
    );
    let doubted: Vec<Proof<'_>> = proofs
        .iter()
        .zip(&first)
        .filter_map(|(proof, first)| first.is_none().then_some(*proof))
        .collect();
    let mut second =
        crate::place::run_hashes(&doubted, read_bytes(&doubted, None), threads, None, read)
            .into_iter();
    first
        .into_iter()
        .map(|first| first.unwrap_or_else(|| second.next().unwrap_or(Ok(false))))
        .collect()
}

/// the file that data.lock pins for this remote file when it is the same file. that means the
/// same link, and the same path unless the server names it or its source zips it, when a listed
/// size says nothing. a pin made without an MD5 cannot vouch for an MD5 that is stated now,
/// unless the source states the SHA-256 too.
fn carried<'a>(
    by_url: &HashMap<String, Vec<&'a LockedFile>>,
    remote: &Remote,
) -> Option<&'a LockedFile> {
    let candidates = by_url.get(remote.url.as_str())?;
    candidates.iter().copied().find(|file| {
        let wrapped = source::may_wrap(&remote.url) && file.path == format!("{}.zip", remote.path);
        (remote.named_by_server || file.path == remote.path || wrapped)
            && (wrapped || remote.size.is_none_or(|size| size == file.size))
            && remote.sha256.is_none_or(|sha256| sha256 == file.sha256)
            && remote
                .md5
                .is_none_or(|md5| file.md5.map_or(remote.sha256.is_some(), |was| was == md5))
    })
}

/// the exclude patterns of `source` that match no path `listing` names, before select chooses.
/// they leave out no file that the listing has.
pub(super) fn unlisted(source: &Source, listing: &Listing) -> Vec<String> {
    source
        .exclude
        .iter()
        .filter(|glob| !listing.paths().any(|path| glob.matches(path)))
        .map(|glob| glob.as_str().to_owned())
        .collect()
}

/// the files that `select` keeps and `exclude` leaves. with no select, it keeps every file except
/// those that the listing keeps only if selected. a select pattern that matches nothing is a
/// mistake worth stopping for, with real paths to compare against.
pub(in crate::cli) fn filter(
    name: &str,
    entry: &Entry,
    listing: &Listing,
) -> Result<Vec<Remote>, Error> {
    let source = &entry.source;
    for glob in &source.select {
        if !listing.paths().any(|path| glob.matches(path)) {
            return Err(unmatched(name, entry, source, glob, listing));
        }
    }
    let (select, exclude) = (
        glob::Set::new(source.select.clone()),
        glob::Set::new(source.exclude.clone()),
    );
    let selected = |path: &str| {
        let chosen = if source.select.is_empty() {
            !listing.kept_only_if_selected(path)
        } else {
            select.matches(path)
        };
        chosen && !exclude.matches(path)
    };
    let unavailable: Vec<_> = listing
        .unavailable
        .iter()
        .filter(|item| selected(&item.path))
        .collect();
    if !unavailable.is_empty() {
        let has_files = listing.files.iter().any(|file| selected(&file.path));
        return Err(unavailable_selection(
            name,
            &unavailable,
            has_files,
            written(entry),
        ));
    }
    let kept: Vec<Remote> = listing
        .files
        .iter()
        .filter(|file| selected(&file.path))
        .cloned()
        .collect();
    if kept.is_empty() {
        let unselected: Vec<&str> = listing
            .files
            .iter()
            .map(|file| file.path.as_str())
            .filter(|path| listing.kept_only_if_selected(path) && !exclude.matches(path))
            .collect();
        if source.select.is_empty() && !unselected.is_empty() {
            return Err(only_unselected(name, written(entry), &unselected));
        }
        let mut error = Error::new(
            kind(entry),
            format!("select and exclude leave no file of {name}"),
        );
        if let Some(line) = entry.lines.get("exclude") {
            error = error.detail(line.clone());
        }
        return Err(error.help(match written(entry) {
            Patterns::InDataToml => "loosen the patterns in data.toml",
            Patterns::OnCommandLine => "loosen the patterns given to --select and --exclude",
        }));
    }
    // before any byte moves. a name that a download may still change is refused once the file
    // came
    if source.decompress
        && let Some(why) = kept
            .iter()
            .filter(|file| !source::may_rename(file, &file.path))
            .find_map(|file| archive::decompressed_name(&file.path)?.err())
    {
        return Err(refused_name(name, why, written(entry)));
    }
    Ok(kept)
}

/// the error for a dataset left with no file because every file that is not excluded, in
/// `unselected`, stays out unless selected, as in a hugging face repository that holds only
/// `.gitattributes`.
fn only_unselected(name: &str, patterns: Patterns, unselected: &[&str]) -> Error {
    let first = unselected[0];
    let pattern = glob::escape(first);
    let keep = match patterns {
        Patterns::OnCommandLine => format!("--select {}", crate::suggested::shell_word(&pattern)),
        Patterns::InDataToml => format!(
            "select = [{}] to datasets.{name} in data.toml",
            toml_edit::Value::from(pattern.as_str())
        ),
    };
    Error::new(
        Kind::SourceInvalid,
        format!(
            "{name} holds no file but git's own {}",
            units::listed(unselected, "and")
        ),
    )
    .detail("fetchloom leaves out git's own files unless a select pattern keeps them: they tell git or the repository's host how to store, ignore or build files and hold no data")
    .help(format!("to keep {first} anyway, add {keep}"))
}

fn unavailable_selection(
    name: &str,
    entries: &[&crate::source::Unavailable],
    has_files: bool,
    patterns: Patterns,
) -> Error {
    let mut error = Error::new(
        Kind::SourceInvalid,
        format!(
            "{name} has {} that fetchloom cannot download",
            units::count(entries.len() as u64, "selected entry", "selected entries")
        ),
    );
    for entry in entries {
        error = error.detail(entry.path.clone());
    }
    let mut reasons = HashSet::new();
    for entry in entries {
        if reasons.insert(entry.reason.as_str()) {
            error = error.detail(entry.reason.clone());
        }
    }
    let flags = if entries.len() <= 5 {
        entries
            .iter()
            .map(|entry| glob::exclusion_flag(&entry.path))
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        "an --exclude for each entry above".to_owned()
    };
    let purpose = if has_files {
        "to fetch the other files"
    } else {
        "to leave the selected entries out"
    };
    let copy = if entries.len() == 1 {
        "it as a file"
    } else {
        "them as files"
    };
    let change = match patterns {
        Patterns::InDataToml => {
            format!("add exclude patterns in datasets.{name} in data.toml for the entries above")
        }
        Patterns::OnCommandLine => format!("add {flags}"),
    };
    error.help(format!(
        "{change} {purpose}, or ask the owner to add {copy} such as pdf or csv"
    ))
}

/// where an entry's patterns were written. `add` and `get` clear the lines of an entry they make
/// from the command line, since no line of data.toml is to blame for it.
pub(super) fn written(entry: &Entry) -> Patterns {
    if entry.lines.is_empty() {
        Patterns::OnCommandLine
    } else {
        Patterns::InDataToml
    }
}

/// the kind of error a pattern that keeps no file is: a mistake on the command line, or in
/// data.toml.
fn kind(entry: &Entry) -> Kind {
    match written(entry) {
        Patterns::OnCommandLine => Kind::Usage,
        Patterns::InDataToml => Kind::ProjectInvalid,
    }
}

fn unmatched(name: &str, entry: &Entry, source: &Source, glob: &Glob, listing: &Listing) -> Error {
    let mut error = Error::new(
        kind(entry),
        format!(
            "the pattern \"{}\" matched no file in {name}",
            glob.as_str()
        ),
    );
    if let Some(line) = entry.lines.get("select") {
        error = error.detail(line.clone());
    }
    let deeper = Glob::new(&format!("**/{}", glob.as_str()))
        .ok()
        .filter(|deeper| {
            glob.is_top_level_only() && listing.paths().any(|path| deeper.matches(path))
        });
    let examples = match &deeper {
        Some(deeper) => examples(|| listing.paths().filter(|path| deeper.matches(path))),
        None => examples(|| listing.paths()),
    };
    if !examples.is_empty() {
        let considered = if listing.unavailable.is_empty() {
            units::count(listing.files.len() as u64, "file was", "files were")
        } else {
            units::count(
                (listing.files.len() + listing.unavailable.len()) as u64,
                "entry was",
                "entries were",
            )
        };
        error = error.detail(format!(
            "{considered} considered, for example {}",
            units::listed(&examples, "and")
        ));
    }
    // an archive is one file to select, so a pattern meant for what it holds matches nothing
    let archive = listing
        .paths()
        .find(|path| source.extract && archive::by_name(path) == Some(Packed::Archive));
    let shards = archive.and_then(|_| archive::shards(listing.paths()));
    match (deeper, archive) {
        (Some(deeper), _) => error.help(format!(
            "patterns match the whole path. try \"{}\"",
            deeper.as_str()
        )),
        (None, Some(archive)) => {
            error.help(inside(name, glob, archive, shards.as_ref(), written(entry)))
        }
        (None, None) => error.help(match written(entry) {
            Patterns::OnCommandLine => {
                "compare the pattern with the paths above, then fix --select"
            }
            Patterns::InDataToml => {
                "compare the pattern with the paths above, then fix select in data.toml"
            }
        }),
    }
}

/// warns of each pattern in `exclude`, written for `of` as `patterns` says, that matches no file
/// `listing` names, so it leaves nothing out. a `*` meant to reach into folders does this, since
/// it stops at `/`. a pattern that may name files inside an archive that unpacks is reported when
/// placing, and one that kept a web server's folder out of the listing matched it there, so
/// neither is reported here.
pub(in crate::cli) fn tell_unmatched_excludes(
    output: &Output,
    (of, patterns): (&str, Patterns),
    (exclude, extract): (&[Glob], bool),
    listing: &Listing,
) {
    let excluded = |path: &str| exclude.iter().any(|glob| glob.matches(path));
    let unpacks = |path: &str| archive::by_name(path) == Some(Packed::Archive) && !excluded(path);
    if extract && listing.paths().any(unpacks) {
        return;
    }
    let pruned = matches!(listing.resolved, source::Reference::Folder(_));
    for glob in exclude {
        if (pruned && glob.as_str().contains("**"))
            || listing.paths().any(|path| glob.matches(path))
        {
            continue;
        }
        let named = match patterns {
            Patterns::OnCommandLine => format!("--exclude \"{}\"", glob.as_str()),
            Patterns::InDataToml => {
                format!("the exclude pattern \"{}\" in data.toml", glob.as_str())
            }
        };
        let (message, help) = unmatched_exclude(&named, glob, of, || listing.paths());
        output.warn_with(Warning::SourceExcludeUnmatched, &message, &help);
    }
}

/// the warning for the exclude pattern `named`, as it was written, that matches no file of `of`.
pub(in crate::cli) fn unmatched_said(named: &str, of: &str) -> String {
    format!("{named} matched no file of {of}, so it leaves nothing out")
}

/// the warning, and its help, for the exclude pattern `glob`, written as `named`, that matches
/// none of `paths`, the files of `of`.
pub(in crate::cli) fn unmatched_exclude<'a, I: Iterator<Item = &'a str>>(
    named: &str,
    glob: &Glob,
    of: &str,
    paths: impl Fn() -> I,
) -> (String, String) {
    let message = unmatched_said(named, of);
    let deeper = Glob::new(&format!("**/{}", glob.as_str()))
        .ok()
        .filter(|deeper| glob.is_top_level_only() && paths().any(|path| deeper.matches(path)));
    let help = match deeper {
        Some(deeper) => format!(
            "patterns match the whole path, and * stops at /. try \"{}\"",
            deeper.as_str()
        ),
        None => match examples(&paths).as_slice() {
            [] => "check the pattern against the paths it should match".to_owned(),
            shown => format!(
                "patterns match the whole path, such as {}",
                units::listed(shown, "or")
            ),
        },
    };
    (message, help)
}

/// the first few of `paths` to show as examples, leaving out hidden ones such as `.gitattributes`,
/// which a host keeps beside the data. when every path is hidden, it gives the first path.
fn examples<'a, I: Iterator<Item = &'a str>>(paths: impl Fn() -> I) -> Vec<&'a str> {
    const SHOWN: usize = 3;
    let hidden = |path: &str| path.split('/').any(|part| part.starts_with('.'));
    let shown: Vec<&str> = paths().filter(|path| !hidden(path)).take(SHOWN).collect();
    if shown.is_empty() {
        paths().take(1).collect()
    } else {
        shown
    }
}

/// how to keep only the files inside `archive` that `glob` was probably meant for. `glob` is a
/// select pattern of `name` that matches no listed file. the advice is a members table, one per
/// shard of `shards`, or exclude. advice for a command-line pattern also works for get, which
/// keeps no project.
fn inside(
    name: &str,
    glob: &Glob,
    archive: &str,
    shards: Option<&archive::Shards<'_>>,
    patterns: Patterns,
) -> String {
    let select = toml_edit::Value::from(glob.as_str());
    match (shards, patterns) {
        (None, Patterns::OnCommandLine) => format!(
            "--select chooses among the files the link lists, and {archive} is one of them, unpacked whole. to keep only some files inside it, leave --select out and keep what you need from the folder it unpacks to, which --dir names for get. in a project, a members table keeps them instead, as select = [{select}] under [datasets.<name>.members.{}] in data.toml, or `{}` leaves files out",
            archive::toml_key(archive),
            crate::suggested::command("exclude <path>")
        ),
        (None, Patterns::InDataToml) => format!(
            "select chooses among the files the source lists, and {archive} is one of them, unpacked whole. to keep only some files inside it, move the pattern to a members table, as select = [{select}] under [datasets.{name}.members.{}], or leave files out with `{}`",
            archive::toml_key(archive),
            crate::suggested::command("exclude <path>")
        ),
        (Some(shards), Patterns::OnCommandLine) => format!(
            "--select chooses among the files the link lists, and its {} are among them, each unpacked whole. to keep only some files inside them, leave --select out and keep what you need from the folders they unpack to, which --dir names for get. in a project, one members table keeps them for every shard instead, as select = [{select}] under [datasets.<name>.members.{}] in data.toml, or `{}` leaves files out",
            shards.told(),
            archive::toml_key(&shards.key()),
            crate::suggested::command("exclude <path>")
        ),
        (Some(shards), Patterns::InDataToml) => format!(
            "select chooses among the files the source lists, and its {} are among them, each unpacked whole. to keep only some files inside them, move the pattern to one members table for every shard, as select = [{select}] under [datasets.{name}.members.{}], or leave files out with `{}`",
            shards.told(),
            archive::toml_key(&shards.key()),
            crate::suggested::command("exclude <path>")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::Member;

    /// advice for a command-line pattern works for add and get alike, and offers the project's
    /// tools only in a project. a pattern in data.toml moves to the members table.
    #[test]
    fn a_pattern_meant_for_inside_an_archive_gets_advice_its_command_can_follow() {
        let glob = Glob::new("*.data").unwrap();
        assert_eq!(
            inside("new", &glob, "iris.zip", None, Patterns::OnCommandLine),
            "--select chooses among the files the link lists, and iris.zip is one of them, unpacked whole. to keep only some files inside it, leave --select out and keep what you need from the folder it unpacks to, which --dir names for get. in a project, a members table keeps them instead, as select = [\"*.data\"] under [datasets.<name>.members.\"iris.zip\"] in data.toml, or `fetchloom exclude <path>` leaves files out"
        );
        assert_eq!(
            inside("uci", &glob, "iris.zip", None, Patterns::InDataToml),
            "select chooses among the files the source lists, and iris.zip is one of them, unpacked whole. to keep only some files inside it, move the pattern to a members table, as select = [\"*.data\"] under [datasets.uci.members.\"iris.zip\"], or leave files out with `fetchloom exclude <path>`"
        );
        let paths: Vec<String> = (0..8).map(|n| format!("wds/shard-{n:06}.tar")).collect();
        let shards = archive::shards(paths.iter().map(String::as_str));
        assert_eq!(
            inside(
                "new",
                &glob,
                "wds/shard-000000.tar",
                shards.as_ref(),
                Patterns::OnCommandLine
            ),
            "--select chooses among the files the link lists, and its 8 numbered .tar shards in wds are among them, each unpacked whole. to keep only some files inside them, leave --select out and keep what you need from the folders they unpack to, which --dir names for get. in a project, one members table keeps them for every shard instead, as select = [\"*.data\"] under [datasets.<name>.members.\"wds/shard-*.tar\"] in data.toml, or `fetchloom exclude <path>` leaves files out"
        );
        // the table it names reads as TOML, with the archive's own name as its key
        let quoted = "v \"2\"\\iris.zip";
        let advice = inside("uci", &glob, quoted, None, Patterns::InDataToml);
        let table = advice
            .split_once(" under ")
            .and_then(|(_, rest)| rest.split_once("], ").map(|(table, _)| format!("{table}]")))
            .unwrap();
        let parsed: toml::Table =
            toml::from_str(&table).unwrap_or_else(|err| panic!("{table}: {err}"));
        let members = parsed
            .get("datasets")
            .and_then(|datasets| datasets.get("uci"))
            .and_then(|uci| uci.get("members"))
            .and_then(toml::Value::as_table)
            .unwrap();
        assert_eq!(members.keys().collect::<Vec<_>>(), [quoted], "{table}");
    }
    use crate::digest::{self, Md5};
    use crate::project::manifest::Manifest;
    use crate::source::Reference;
    use crate::test_support::store;

    #[test]
    fn an_upgrade_takes_the_tree_this_machine_unpacked() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let archive = store(&cache, b"the zip");
        let inside = store(&cache, b"a,b\n");
        let members = [Member {
            path: "a.csv".to_owned(),
            size: inside.size,
            sha256: inside.digest,
        }];
        let recorded = cache.record_unpacked(&archive.digest, &members).unwrap();
        let stale = digest::sha256(b"a tree another version of fetchloom made");
        let url = Url::parse("https://example.org/set.zip").unwrap();
        let manifest =
            Manifest::parse("[datasets.set]\nref = \"https://example.org/set.zip\"\n").unwrap();
        let listing = || Listing {
            within: Vec::new(),
            access: Access::Unknown,
            unavailable: Vec::new(),
            warnings: Vec::new(),
            resolved: Reference::Url(url.clone()),
            title: None,
            license: None,
            doi: None,
            files: vec![Remote {
                path: "set.zip".to_owned(),
                size: Some(archive.size),
                sha256: Some(archive.digest),
                md5: None,
                url: url.clone(),
                named_by_server: false,
                etag: None,
                blob: None,
            }],
            rounded: None,
        };
        let locked = Locked {
            name: "set".to_owned(),
            reference: url.to_string(),
            spec: String::new(),
            at: None,
            extract: true,
            decompress: false,
            web_page: false,
            resolved: url.to_string(),
            title: None,
            license: None,
            doi: None,
            access: Access::Unknown,
            timestamp: String::new(),
            files: vec![LockedFile {
                path: "set.zip".to_owned(),
                size: archive.size,
                sha256: archive.digest,
                md5: None,
                url: url.to_string(),
                unpacks_to: Some(stale),
            }],
        };
        let entry = &manifest.datasets["set"];
        let kept = Draft::new(
            "set",
            entry,
            &entry.source,
            listing(),
            Some(&locked),
            false,
            &cache,
        )
        .unwrap();
        assert_eq!(
            kept.files[0].unpacks_to,
            Some(stale),
            "a relock keeps the pin"
        );
        let upgraded = Draft::new(
            "set",
            entry,
            &entry.source,
            listing(),
            Some(&locked),
            true,
            &cache,
        )
        .unwrap();
        assert_eq!(
            upgraded.files[0].unpacks_to,
            Some(recorded),
            "an upgrade pins what this fetchloom unpacks"
        );
    }

    /// the names say what unpacks. an archive in one file, and a split archive whose parts are all
    /// there, count as one archive each. a missing part, rar and spanned zips stay packed, each
    /// said once.
    #[test]
    fn names_say_what_unpacks_and_why_the_rest_stays_packed() {
        let paths = [
            "a.zip",
            "b.zip.001",
            "b.zip.002",
            "c.zip.001",
            "c.zip.003",
            "d.part1.rar",
            "d.part2.rar",
            "e.rar",
            "f.z01",
            "f.zip",
            "g.csv",
        ];
        let found = archives(paths.into_iter(), true, false);
        assert_eq!(found.unpack, [Unit::Whole(0), Unit::Split(vec![1, 2])]);
        assert_eq!(
            found.packed,
            [
                (3, Why::Missing("c.zip.002".to_owned())),
                (
                    5,
                    Why::Volumes {
                        format: "rar",
                        count: 2
                    }
                ),
                (7, Why::Format("rar")),
                (
                    9,
                    Why::Volumes {
                        format: "zip",
                        count: 2
                    }
                ),
            ]
        );
        assert_eq!(
            archives(paths.into_iter(), false, false),
            Archives::default()
        );
    }

    /// with decompress, a single compressed file unpacks to its name without the ending, and one
    /// whose name would be no file's is refused. an archive's name stays extract's, so a `.tar.gz`
    /// stays packed when extract is off.
    #[test]
    fn decompress_takes_single_compressed_files_and_leaves_archives_to_extract() {
        let paths = [
            "a.csv.gz",
            "b.tar.gz",
            ".gz",
            "c.csv",
            "d.fastq.zst",
            "e.zip",
        ];
        let units = |extract| {
            let found = archives(paths.into_iter(), extract, true);
            (found.unpack, found.refused)
        };
        let refused = vec![(
            2,
            "\".gz\" would decompress to a file with no name".to_owned(),
        )];
        assert_eq!(
            units(true),
            (
                vec![
                    Unit::Decompressed(0, "a.csv".to_owned()),
                    Unit::Whole(1),
                    Unit::Decompressed(4, "d.fastq".to_owned()),
                    Unit::Whole(5),
                ],
                refused.clone()
            )
        );
        assert_eq!(
            units(false),
            (
                vec![
                    Unit::Decompressed(0, "a.csv".to_owned()),
                    Unit::Decompressed(4, "d.fastq".to_owned()),
                ],
                refused
            )
        );
        let files = [(digest::sha256(b"a"), 1)];
        let key = Unit::Decompressed(0, "a.csv".to_owned()).key(&files, |file| Some(*file));
        assert_eq!(key, Some(decompressed_key(&files[0].0, "a.csv")));
        assert_ne!(key, Unit::Whole(0).key(&files, |file| Some(*file)));
    }

    /// a file whose server names it keeps that name on its way down, so its progress line shows
    /// it once the server answers, as with --as, which skips the add's own naming download.
    #[test]
    fn a_download_of_a_file_its_server_names_says_so() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let link = "https://drive.google.com/uc?export=download&id=0B9P1L";
        let manifest = Manifest::parse(&format!("[datasets.notes]\nref = \"{link}\"\n")).unwrap();
        let entry = &manifest.datasets["notes"];
        for named_by_server in [true, false] {
            let listing = Listing {
                within: Vec::new(),
                access: Access::Public,
                unavailable: Vec::new(),
                warnings: Vec::new(),
                resolved: Reference::Url(Url::parse(link).unwrap()),
                title: None,
                license: None,
                doi: None,
                files: vec![Remote {
                    path: "download".to_owned(),
                    size: None,
                    sha256: None,
                    md5: None,
                    url: Url::parse(link).unwrap(),
                    named_by_server,
                    etag: None,
                    blob: None,
                }],
                rounded: None,
            };
            let draft =
                Draft::new("notes", entry, &entry.source, listing, None, false, &cache).unwrap();
            let jobs = draft.jobs(&cache);
            assert_eq!(jobs.len(), 1);
            assert_eq!(jobs[0].1.fetch.named, named_by_server);
        }
    }

    /// a split archive unpacks once from all of its parts, recorded at its first part. a part that
    /// changed, or one more part, makes another archive.
    #[test]
    fn a_split_archive_keeps_its_tree_only_while_every_part_is_unchanged() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let manifest = Manifest::parse("[datasets.scans]\nref = \"zenodo:1\"\n").unwrap();
        let entry = &manifest.datasets["scans"];
        let remote = |path: &str, bytes: &[u8]| Remote {
            path: path.to_owned(),
            size: Some(bytes.len() as u64),
            sha256: Some(digest::sha256(bytes)),
            md5: None,
            url: Url::parse(&format!("https://example.org/files/{path}")).unwrap(),
            named_by_server: false,
            etag: None,
            blob: None,
        };
        let drafted = |files: Vec<Remote>, previous: Option<&Locked>| {
            let listing = Listing {
                within: Vec::new(),
                access: Access::Public,
                unavailable: Vec::new(),
                warnings: Vec::new(),
                resolved: Reference::parse("zenodo:1").unwrap().reference,
                title: None,
                license: None,
                doi: None,
                files,
                rounded: None,
            };
            Draft::new(
                "scans",
                entry,
                &entry.source,
                listing,
                previous,
                false,
                &cache,
            )
            .unwrap()
        };
        let parts = vec![
            remote("scans.zip.001", b"first"),
            remote("scans.zip.002", b"second"),
        ];
        let mut draft = drafted(parts.clone(), None);
        let jobs: Vec<String> = draft
            .jobs(&cache)
            .into_iter()
            .map(|(_, job)| job.label)
            .collect();
        assert_eq!(jobs, ["scans/scans.zip.001", "scans/scans.zip.002"]);
        let todo = draft.unknown_archives(&cache);
        let sizes = [
            (digest::sha256(b"first"), 5),
            (digest::sha256(b"second"), 6),
        ];
        assert_eq!(todo.len(), 1, "one archive");
        assert_eq!((todo[0].0, &todo[0].1.parts), (0, &sizes.to_vec()));
        assert_eq!(todo[0].1.archive, parts_key(sizes));
        let tree = digest::sha256(b"tree");
        draft.unpacked(0, Some(tree));
        let locked = draft.finish("2026-11-11T00:00:00Z").unwrap();
        let trees: Vec<Option<Sha256>> = locked.files.iter().map(|file| file.unpacks_to).collect();
        assert_eq!(trees, [Some(tree), None], "the first part says it");
        let again = drafted(parts.clone(), Some(&locked));
        assert_eq!(again.files[0].unpacks_to, Some(tree));
        assert!(again.jobs(&cache).is_empty());
        let changed = drafted(
            vec![parts[0].clone(), remote("scans.zip.002", b"other")],
            Some(&locked),
        );
        let more = drafted(
            [parts, vec![remote("scans.zip.003", b"third")]].concat(),
            Some(&locked),
        );
        for other in [changed, more] {
            assert_eq!(other.files[0].unpacks_to, None);
        }
    }

    /// the parts of a split archive that no checksum pins are known again from the records of what
    /// their links served, while the files the parts unpacked to are in the cache, even though the
    /// parts' own bytes are gone. a listing's strong `ETag` and size decide it with no request,
    /// else the server is asked.
    #[test]
    fn a_split_archives_parts_are_known_by_their_links_records() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let manifest = Manifest::parse("[datasets.scans]\nref = \"zenodo:1\"\n").unwrap();
        let entry = &manifest.datasets["scans"];
        let parts: [(&str, &[u8]); 2] = [("scans.zip.001", b"first"), ("scans.zip.002", b"second")];
        let url = |path: &str| format!("https://bucket.example.org/{path}");
        let etag = |bytes: &[u8]| format!("\"{}-2\"", &digest::sha256(bytes).hex()[..32]);
        let inside = store(&cache, b"a,b\n");
        let member = Member {
            path: "a.csv".to_owned(),
            size: inside.size,
            sha256: inside.digest,
        };
        let key = parts_key(parts.map(|(_, bytes)| (digest::sha256(bytes), bytes.len() as u64)));
        cache.record_unpacked(&key, &[member]).unwrap();
        for (path, bytes) in parts {
            cache
                .save_url_record(&UrlRecord {
                    url: url(path),
                    sha256: digest::sha256(bytes),
                    size: bytes.len() as u64,
                    name: None,
                    validators: crate::cache::Validators {
                        etag: Some(etag(bytes)),
                        ..crate::cache::Validators::default()
                    },
                    page: false,
                })
                .unwrap();
        }
        let drafted = |listed: bool| {
            let files = parts
                .iter()
                .map(|(path, bytes)| Remote {
                    path: (*path).to_owned(),
                    size: Some(bytes.len() as u64),
                    sha256: None,
                    md5: None,
                    url: Url::parse(&url(path)).unwrap(),
                    named_by_server: false,
                    etag: listed.then(|| etag(bytes)),
                    blob: None,
                })
                .collect();
            let listing = Listing {
                within: Vec::new(),
                access: Access::Public,
                unavailable: Vec::new(),
                warnings: Vec::new(),
                resolved: Reference::parse("zenodo:1").unwrap().reference,
                title: None,
                license: None,
                doi: None,
                files,
                rounded: None,
            };
            Draft::new("scans", entry, &entry.source, listing, None, false, &cache).unwrap()
        };
        assert!(drafted(true).jobs(&cache).is_empty(), "the listing vouches");
        let held: Vec<Option<Sha256>> = drafted(false)
            .jobs(&cache)
            .into_iter()
            .map(|(_, job)| job.fetch.held)
            .collect();
        let digests = parts.map(|(_, bytes)| Some(digest::sha256(bytes)));
        assert_eq!(held, digests, "each part is asked about");
    }

    /// exclude rewrites a dataset's pin offline when it leaves out a file that its source lists.
    /// the pin is the same one that a relock of the same listing makes with the pattern that
    /// exclude writes.
    #[test]
    fn a_source_exclude_rewrites_the_lock_as_a_relock_would() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let remote = |path: &str| Remote {
            path: path.to_owned(),
            size: Some(path.len() as u64),
            sha256: Some(digest::sha256(path.as_bytes())),
            md5: None,
            url: Url::parse(&format!("https://example.org/files/{path}")).unwrap(),
            named_by_server: false,
            etag: None,
            blob: None,
        };
        let listing = || Listing {
            within: Vec::new(),
            access: Access::Public,
            unavailable: Vec::new(),
            warnings: Vec::new(),
            resolved: Reference::parse("zenodo:2").unwrap().reference,
            title: Some("eeg".to_owned()),
            license: None,
            doi: None,
            files: ["a.csv", "sub/b[1].csv", "c.csv"].map(remote).to_vec(),
            rounded: None,
        };
        let pinned = |text: &str, previous: Option<&Locked>| {
            let manifest = Manifest::parse(text).unwrap();
            let entry = &manifest.datasets["eeg"];
            let draft = Draft::new(
                "eeg",
                entry,
                &entry.source,
                listing(),
                previous,
                false,
                &cache,
            )
            .unwrap();
            draft.finish("2026-11-11T00:00:00Z").unwrap()
        };
        let text = "[datasets.eeg]\nref = \"zenodo:1\"\nexclude = \"*.tmp\"\n";
        let before = pinned(text, None);
        let left_out = "sub/b[1].csv";
        let excluded = crate::project::manifest::with_exclusions(
            text,
            "eeg",
            None,
            &[crate::glob::escape(left_out)],
        )
        .unwrap();
        let manifest = Manifest::parse(&excluded).unwrap();
        let rewritten = without_files(
            &before,
            &manifest.datasets["eeg"].source,
            &HashSet::from([left_out]),
            "2026-11-11T09:00:00Z",
        );
        let mut relocked = pinned(&excluded, Some(&before));
        relocked.timestamp = "2026-11-11T09:00:00Z".to_owned();
        assert_eq!(rewritten, relocked);
        assert_eq!(rewritten.files.len(), 2);
        assert_ne!(rewritten.spec, before.spec);
    }

    /// what archives unpack to comes from this machine's record, with nothing to download or
    /// unpack. nothing is learned when they stay packed.
    #[test]
    fn an_extract_switch_keeps_the_pins_and_learns_only_trees() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let archive = store(&cache, b"the zip");
        let inside = store(&cache, b"a,b\n");
        let members = [Member {
            path: "a.csv".to_owned(),
            size: inside.size,
            sha256: inside.digest,
        }];
        let recorded = cache.record_unpacked(&archive.digest, &members).unwrap();
        let entry = |extra: &str| {
            Manifest::parse(&format!(
                "[datasets.set]\nref = \"https://example.org/set.zip\"\n{extra}"
            ))
            .unwrap()
            .datasets["set"]
                .clone()
        };
        let packed = entry("extract = false\n");
        let file = |path: &str, sha256, size| LockedFile {
            path: path.to_owned(),
            size,
            sha256,
            md5: Md5::from_hex("900150983cd24fb0d6963f7d28e17f72"),
            url: format!("https://example.org/{path}"),
            unpacks_to: None,
        };
        let locked = Locked {
            name: "set".to_owned(),
            reference: packed.source.reference.clone(),
            spec: lock::spec(&packed.source),
            at: None,
            extract: false,
            decompress: false,
            web_page: false,
            resolved: "https://example.org/set.zip".to_owned(),
            title: Some("set".to_owned()),
            license: None,
            doi: None,
            access: Access::Unknown,
            timestamp: "2026-01-01T00:00:00Z".to_owned(),
            files: vec![
                file("notes.txt", digest::sha256(b"notes"), 5),
                file("set.zip", archive.digest, archive.size),
            ],
        };
        let unpacking = entry("");
        let mut draft = Draft::switched(&unpacking, &unpacking.source, &locked).unwrap();
        assert!(draft.jobs(&cache).is_empty());
        assert!(draft.unknown_archives(&cache).is_empty());
        let unpacked = draft.finish("2026-02-02T00:00:00Z").unwrap();
        assert!(unpacked.extract);
        assert_eq!(unpacked.files[1].unpacks_to, Some(recorded));
        assert_eq!(
            Locked {
                extract: false,
                decompress: false,
                web_page: false,
                timestamp: locked.timestamp.clone(),
                files: locked.files.clone(),
                ..unpacked.clone()
            },
            locked,
            "every other field is as data.lock had it"
        );
        let repacked = Draft::switched(&packed, &packed.source, &unpacked)
            .unwrap()
            .finish(&locked.timestamp)
            .unwrap();
        assert_eq!(repacked, locked);

        let mut broken = locked;
        broken.files[1].url = "not a link".to_owned();
        let Err(error) = Draft::switched(&unpacking, &unpacking.source, &broken) else {
            panic!("a broken link drafts nothing");
        };
        assert_eq!(error.kind, Kind::ProjectInvalid);
        assert!(
            error
                .message
                .starts_with("data.lock has a broken link for set/set.zip"),
            "{}",
            error.message
        );
    }

    #[test]
    fn a_file_whose_name_is_no_archive_never_unpacks() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        // the same bytes as a zip that was unpacked under another name
        let bytes = store(&cache, b"zip bytes inside an npz");
        let tree = cache.record_unpacked(&bytes.digest, &[]).unwrap();
        let url = Url::parse("https://example.org/weights.npz").unwrap();
        let manifest =
            Manifest::parse("[datasets.w]\nref = \"https://example.org/weights.npz\"\n").unwrap();
        let listing = || Listing {
            within: Vec::new(),
            access: Access::Unknown,
            unavailable: Vec::new(),
            warnings: Vec::new(),
            resolved: Reference::Url(url.clone()),
            title: None,
            license: None,
            doi: None,
            files: vec![Remote {
                path: "weights.npz".to_owned(),
                size: Some(bytes.size),
                sha256: Some(bytes.digest),
                md5: None,
                url: url.clone(),
                named_by_server: false,
                etag: None,
                blob: None,
            }],
            rounded: None,
        };
        let locked = |unpacks_to| Locked {
            name: "w".to_owned(),
            reference: url.to_string(),
            spec: String::new(),
            at: None,
            extract: true,
            decompress: false,
            web_page: false,
            resolved: url.to_string(),
            title: None,
            license: None,
            doi: None,
            access: Access::Unknown,
            timestamp: String::new(),
            files: vec![LockedFile {
                path: "weights.npz".to_owned(),
                size: bytes.size,
                sha256: bytes.digest,
                md5: None,
                url: url.to_string(),
                unpacks_to,
            }],
        };
        let entry = &manifest.datasets["w"];
        for (upgrading, before) in [(true, None), (false, Some(tree)), (true, Some(tree))] {
            let draft = Draft::new(
                "w",
                entry,
                &entry.source,
                listing(),
                Some(&locked(before)),
                upgrading,
                &cache,
            )
            .unwrap();
            assert_eq!(draft.files[0].unpacks_to, None, "{upgrading} {before:?}");
        }
    }

    #[test]
    fn a_pin_is_not_carried_once_the_source_states_another_md5() {
        let url = Url::parse("https://example.org/data.csv").unwrap();
        let file = |md5: &str| LockedFile {
            path: "data.csv".to_owned(),
            size: 4,
            sha256: digest::sha256(b"a,b\n"),
            md5: crate::digest::Md5::from_hex(md5),
            url: url.to_string(),
            unpacks_to: None,
        };
        let locked = Locked {
            name: "d".to_owned(),
            reference: url.to_string(),
            spec: String::new(),
            at: None,
            extract: true,
            decompress: false,
            web_page: false,
            resolved: url.to_string(),
            title: None,
            license: None,
            doi: None,
            access: Access::Unknown,
            timestamp: String::new(),
            files: vec![file("900150983cd24fb0d6963f7d28e17f72")],
        };
        let remote = |md5: &str| Remote {
            path: "data.csv".to_owned(),
            size: Some(4),
            sha256: None,
            md5: crate::digest::Md5::from_hex(md5),
            url: url.clone(),
            named_by_server: false,
            etag: None,
            blob: None,
        };
        let by_url = HashMap::from([(locked.files[0].url.clone(), vec![&locked.files[0]])]);
        assert!(carried(&by_url, &remote("900150983cd24fb0d6963f7d28e17f72")).is_some());
        assert!(
            carried(&by_url, &remote("e80b5017098950fc58aad83c8c14978e")).is_none(),
            "the bytes changed under the same link"
        );
    }

    /// a draft that keeps its archives once worked out answers as a draft that works them out at
    /// each ask. this holds before its downloads, and after one renames a file into an archive, as
    /// kaggle's zip of train.csv does.
    #[test]
    fn kept_archives_answer_as_archives_worked_out_at_each_ask() {
        use crate::source::recorded::fixture_bytes;

        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let manifest = Manifest::parse(
            "[datasets.titanic]\nref = \"kaggle:competitions/titanic\"\nselect = [\"t*.csv\"]\n",
        )
        .unwrap();
        let entry = &manifest.datasets["titanic"];
        let plain = store(&cache, &fixture_bytes("kaggle/test.csv"));
        let wrapped = store(&cache, &fixture_bytes("kaggle/train.csv.zip"));
        let asked = |kept: bool| {
            let mut draft = Draft::new(
                "titanic",
                entry,
                &entry.source,
                titanic(),
                None,
                false,
                &cache,
            )
            .unwrap();
            if kept {
                draft.keep_archives();
            }
            let before = draft.archives();
            let jobs = draft.jobs(&cache);
            for ((index, _), stored) in jobs.iter().zip([&plain, &wrapped]) {
                let fetched = Fetched {
                    digest: stored.digest,
                    size: stored.size,
                    moved: stored.size,
                    name: None,
                    origin: crate::net::Origin::Network,
                    version: None,
                    began: None,
                    arrived: None,
                    asked: std::time::Duration::ZERO,
                };
                draft.learn(index.unwrap(), &fetched, &cache);
            }
            let unknown: Vec<String> = draft
                .unknown_archives(&cache)
                .into_iter()
                .map(|(_, unpack)| unpack.label)
                .collect();
            (before, draft.archives(), unknown)
        };
        let worked_out = asked(false);
        assert_eq!(worked_out.0, Archives::default());
        assert_eq!(worked_out.1.unpack, [Unit::Whole(1)]);
        assert_eq!(worked_out.2, ["titanic/train.csv.zip"]);
        assert_eq!(asked(true), worked_out);
    }

    #[cfg(unix)]
    fn md5_of(bytes: &[u8]) -> crate::digest::Md5 {
        let mut hasher = crate::digest::Md5Hasher::default();
        hasher.update(bytes);
        hasher.finish()
    }

    /// three files of the dataset `d`, each in `cache` with the record of the MD5 its source
    /// states. one is only stated, one has its SHA-256 and size too, and one is pinned by
    /// data.lock. it returns what data.lock pins and the files as the source lists them.
    #[cfg(unix)]
    fn stated_three(cache: &Cache) -> (Locked, Vec<Remote>, Vec<crate::cache::Stored>) {
        let link = |name: &str| Url::parse(&format!("https://example.org/d/{name}")).unwrap();
        let names = ["asked.csv", "pinned.csv", "carried.csv"];
        let stored: Vec<crate::cache::Stored> = names
            .iter()
            .map(|name| {
                let stored = crate::test_support::store(cache, name.as_bytes());
                let stated = crate::cache::Stated {
                    digest: stored.digest,
                    size: stored.size,
                    version: None,
                };
                let md5 = md5_of(name.as_bytes());
                cache
                    .save_stated_md5(&md5, link(name).as_str(), &stated)
                    .unwrap();
                stored
            })
            .collect();
        let locked = Locked {
            name: "d".to_owned(),
            reference: "https://example.org/d/".to_owned(),
            spec: String::new(),
            extract: true,
            decompress: false,
            web_page: false,
            at: None,
            resolved: "https://example.org/d/".to_owned(),
            title: None,
            license: None,
            doi: None,
            access: Access::Unknown,
            timestamp: String::new(),
            files: vec![LockedFile {
                path: names[2].to_owned(),
                size: stored[2].size,
                sha256: stored[2].digest,
                md5: Some(md5_of(names[2].as_bytes())),
                url: link(names[2]).to_string(),
                unpacks_to: None,
            }],
        };
        let remotes = names
            .iter()
            .zip(&stored)
            .map(|(name, stored)| Remote {
                path: (*name).to_owned(),
                size: Some(stored.size),
                sha256: (*name == "pinned.csv").then_some(stored.digest),
                md5: Some(md5_of(name.as_bytes())),
                url: link(name),
                named_by_server: false,
                etag: None,
                blob: None,
            })
            .collect();
        (locked, remotes, stored)
    }

    /// in a cache that others may write, a draft proves ahead the MD5 records of exactly the files
    /// it asks about. those have a stated MD5 with neither a SHA-256 and its size nor a carried
    /// pin. it knows each file as its stated record, its listing or data.lock does.
    #[cfg(unix)]
    #[test]
    fn a_draft_proves_ahead_only_the_records_it_asks_about() {
        use std::os::unix::fs::PermissionsExt;
        let manifest = Manifest::parse("[datasets.d]\nref = \"https://example.org/d/\"\n").unwrap();
        let entry = &manifest.datasets["d"];
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("cache");
        let (locked, remotes, stored) = stated_three(&Cache::open(root.clone()).unwrap());
        let by_url = HashMap::from([(locked.files[0].url.clone(), vec![&locked.files[0]])]);
        let asked = stated_ahead(&remotes, &by_url, false);
        assert_eq!(asked, [(md5_of(b"asked.csv"), remotes[0].url.as_str())]);
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o770)).unwrap();
        let shared = Cache::open(root.clone()).unwrap();
        let proved = || {
            remotes
                .iter()
                .zip(&stored)
                .map(|(remote, stored)| shared.proved_md5(&remote.md5.unwrap(), &stored.digest))
                .collect::<Vec<_>>()
        };
        prove_ahead(&shared, Threads::default(), &remotes, &by_url, false);
        assert_eq!(proved(), [Some(true), None, None]);
        let listing = Listing {
            within: Vec::new(),
            access: Access::Unknown,
            unavailable: Vec::new(),
            warnings: Vec::new(),
            resolved: Reference::Url(Url::parse("https://example.org/d/").unwrap()),
            title: None,
            license: None,
            doi: None,
            files: remotes.clone(),
            rounded: None,
        };
        let draft = Draft::proving(
            "d",
            entry,
            &entry.source,
            listing,
            (Some(&locked), false),
            &shared,
            Threads::default(),
        )
        .unwrap();
        assert_eq!(proved(), [Some(true), None, None]);
        let mut known: Vec<_> = draft
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.known))
            .collect();
        known.sort_unstable();
        let mut expected: Vec<_> = remotes
            .iter()
            .zip(&stored)
            .map(|(remote, stored)| (remote.path.as_str(), Some((stored.digest, stored.size))))
            .collect();
        expected.sort_unstable();
        assert_eq!(known, expected);
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    /// the workers that read blob objects are sized by the bytes they read, as main sized them.
    /// in a cache that others may write, that is every record's bytes, since none stands unread
    /// and the cache's doubts cannot be read. in a cache that only this user writes, at first it
    /// is only the pins' bytes, since a look tells the cache's own records apart without reading
    /// them.
    #[cfg(unix)]
    #[test]
    fn blob_proofs_are_sized_by_the_bytes_they_read() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &std::path::Path, mode| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("cache");
        let private = Cache::open(root.clone()).unwrap();
        let blob = Blob {
            repository: std::sync::Arc::from("https://github.com/lab/survey"),
            id: crate::digest::BlobId::of_bytes(b"rows"),
        };
        let proofs: Vec<Proof<'_>> = (0_u8..16)
            .map(|n| {
                let digest = crate::digest::sha256(&[n]);
                (usize::from(n), &blob, digest, 8 << 20, n < 2)
            })
            .collect();
        let every = 16 * (8 << 20);
        assert_eq!(
            read_bytes(&proofs, private.blob_marks().as_ref()),
            2 * (8 << 20)
        );
        mode(&root, 0o770);
        let shared = Cache::open(root.clone()).unwrap();
        assert_eq!(read_bytes(&proofs, shared.blob_marks().as_ref()), every);
        mode(&root, 0o700);
        let changed = root.join("changed");
        std::fs::create_dir_all(&changed).unwrap();
        mode(&changed, 0o000);
        if private.doubts().is_ok() {
            mode(&changed, 0o700);
            return crate::test_skips::skip("unreadable files", "this user reads any folder");
        }
        assert_eq!(read_bytes(&proofs, private.blob_marks().as_ref()), every);
        mode(&changed, 0o700);
    }

    /// a relock looks at the cache's own blob records before it reads any. an intact object stands
    /// for its blob unread, even one that no one may read. an object that a look finds in doubt,
    /// such as one made writable, is read, so it is known only while its bytes are still the blob.
    #[cfg(unix)]
    #[test]
    fn a_relock_reads_only_the_blob_records_a_look_leaves_in_doubt() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &std::path::Path, mode| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let repository: std::sync::Arc<str> = std::sync::Arc::from("https://github.com/lab/survey");
        let stop = Stop::default();
        let files: [(&str, &[u8]); 3] = [
            ("intact.csv", b"intact,1\n"),
            ("doubted.csv", b"doubted,2\n"),
            ("changed.csv", b"changed,3\n"),
        ];
        let mut remotes = Vec::new();
        for (name, bytes) in files {
            let stored = store(&cache, bytes);
            let id = crate::digest::BlobId::of_bytes(bytes);
            let remembered =
                cache.remember_blob(&repository, &id, stored.digest, stored.size, &stop);
            assert!(remembered.unwrap(), "{name}");
            let object = cache.object_path(&stored.digest);
            match name {
                "intact.csv" => mode(&object, 0o000),
                "doubted.csv" => mode(&object, 0o644),
                _ => {
                    mode(&object, 0o644);
                    std::fs::write(&object, b"CHANGED,3\n").unwrap();
                }
            }
            remotes.push(Remote {
                path: name.to_owned(),
                size: Some(stored.size),
                sha256: None,
                md5: None,
                url: Url::parse(&format!(
                    "https://raw.githubusercontent.com/lab/survey/main/{name}"
                ))
                .unwrap(),
                named_by_server: false,
                etag: None,
                blob: Some(Blob {
                    repository: std::sync::Arc::clone(&repository),
                    id,
                }),
            });
        }
        let manifest =
            Manifest::parse("[datasets.d]\nref = \"https://github.com/lab/survey/tree/main\"\n")
                .unwrap();
        let entry = &manifest.datasets["d"];
        let listing = Listing {
            within: Vec::new(),
            access: Access::Public,
            unavailable: Vec::new(),
            warnings: Vec::new(),
            resolved: Reference::Url(
                Url::parse("https://github.com/lab/survey/tree/main").unwrap(),
            ),
            title: None,
            license: None,
            doi: None,
            files: remotes,
            rounded: None,
        };
        let mut draft =
            Draft::new("d", entry, &entry.source, listing, None, false, &cache).unwrap();
        draft
            .recall_blobs(&cache, (None, false), Threads::default(), &stop)
            .unwrap();
        let mut known: Vec<(&str, bool)> = draft
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.known.is_some()))
            .collect();
        known.sort_unstable();
        assert_eq!(
            known,
            [
                ("changed.csv", false),
                ("doubted.csv", true),
                ("intact.csv", true)
            ]
        );
    }

    #[test]
    fn an_unknown_md5_in_data_lock_never_vouches_for_a_stated_one() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let url = Url::parse("https://example.org/data.csv").unwrap();
        let manifest =
            Manifest::parse("[datasets.d]\nref = \"https://example.org/data.csv\"\n").unwrap();
        let locked = Locked {
            name: "d".to_owned(),
            reference: url.to_string(),
            spec: String::new(),
            at: None,
            extract: true,
            decompress: false,
            web_page: false,
            resolved: url.to_string(),
            title: None,
            license: None,
            doi: None,
            access: Access::Unknown,
            timestamp: String::new(),
            files: vec![LockedFile {
                path: "data.csv".to_owned(),
                size: 4,
                sha256: digest::sha256(b"a,b\n"),
                md5: None,
                url: url.to_string(),
                unpacks_to: None,
            }],
        };
        // the same link now states the MD5 of other bytes of the same size
        let stated = crate::digest::Md5::from_hex("e80b5017098950fc58aad83c8c14978e");
        let listing = || Listing {
            within: Vec::new(),
            access: Access::Unknown,
            unavailable: Vec::new(),
            warnings: Vec::new(),
            resolved: Reference::Url(url.clone()),
            title: None,
            license: None,
            doi: None,
            files: vec![Remote {
                path: "data.csv".to_owned(),
                size: Some(4),
                sha256: None,
                md5: stated,
                url: url.clone(),
                named_by_server: false,
                etag: None,
                blob: None,
            }],
            rounded: None,
        };
        let entry = &manifest.datasets["d"];
        for upgrading in [true, false] {
            let draft = Draft::new(
                "d",
                entry,
                &entry.source,
                listing(),
                Some(&locked),
                upgrading,
                &cache,
            )
            .unwrap();
            assert_eq!(draft.files[0].known, None, "upgrading {upgrading}");
            let jobs = draft.jobs(&cache);
            assert_eq!(jobs.len(), 1, "upgrading {upgrading}");
            assert_eq!(jobs[0].1.fetch.expect.md5, stated);
        }
        let by_url = HashMap::from([(locked.files[0].url.clone(), vec![&locked.files[0]])]);
        let mut remote = listing().files.remove(0);
        assert!(carried(&by_url, &remote).is_none());
        remote.sha256 = Some(locked.files[0].sha256);
        assert!(
            carried(&by_url, &remote).is_some(),
            "a stated SHA-256 vouches for the pinned bytes"
        );
    }

    #[test]
    fn a_stated_sha256_outweighs_an_md5_hint_without_a_size() {
        use crate::source::recorded::{Recorded, fixture_bytes};
        use crate::test_support::block_on;

        let mut body: serde_json::Value =
            serde_json::from_slice(&fixture_bytes("osf/root.json")).unwrap();
        let size = body["data"][0]["attributes"]["size"].as_u64().unwrap();
        body["data"][0]["attributes"]["size"] = serde_json::Value::Null;
        let recorded = Recorded::default()
            .fixture(
                "https://api.osf.io/v2/nodes/ezcuj/?embed=license&embed=identifiers&related_counts=children",
                "osf/embedded.json",
            )
            .on(
                "https://api.osf.io/v2/nodes/ezcuj/files/osfstorage/?page%5Bsize%5D=100",
                200,
                serde_json::to_vec(&body).unwrap(),
            );
        let reference = Reference::parse("osf:ezcuj").unwrap().reference;
        let listing = block_on(reference.resolve(&recorded)).unwrap();
        let remote = &listing.files[0];
        assert_eq!(remote.size, None);
        let previous = remote.sha256.unwrap();
        let md5 = remote.md5.unwrap();
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        cache
            .save_stated_md5(
                &md5,
                remote.url.as_str(),
                &crate::cache::Stated {
                    digest: previous,
                    size,
                    version: None,
                },
            )
            .unwrap();
        let manifest = Manifest::parse("[datasets.d]\nref = \"osf:ezcuj\"\n").unwrap();
        let changed = digest::sha256(b"changed bytes");
        for (sha256, listed_size, known) in [
            (Some(previous), None, Some((previous, size))),
            (None, None, Some((previous, size))),
            (Some(changed), Some(13), Some((changed, 13))),
            (Some(changed), None, None),
            (None, Some(13), None),
        ] {
            for upgrading in [false, true] {
                let mut listing = listing.clone();
                listing.files[0].sha256 = sha256;
                listing.files[0].size = listed_size;
                let draft = Draft::new(
                    "d",
                    &manifest.datasets["d"],
                    &manifest.datasets["d"].source,
                    listing,
                    None,
                    upgrading,
                    &cache,
                )
                .unwrap();
                assert_eq!(draft.files[0].known, known, "{sha256:?}, {listed_size:?}");
                let jobs = draft.jobs(&cache);
                assert_eq!(jobs.len(), usize::from(known.is_none()));
                if let Some((_, job)) = jobs.first() {
                    assert_eq!(job.fetch.expect.sha256, sha256);
                    assert_eq!(job.fetch.expect.md5, Some(md5));
                    assert_eq!(job.fetch.expect.size, listed_size);
                }
            }
        }
        assert_eq!(recorded.asked().len(), 2);
    }

    #[test]
    fn an_unknown_drive_size_is_pinned_from_downloaded_bytes() {
        use crate::source::recorded::Recorded;
        use crate::test_support::block_on;

        let url =
            "https://drive.google.com/embeddedfolderview?id=1-Z2wzjaaqqB1lBiPXNGfgkICA2Pc9q_U";
        let recorded = Recorded::default().fixture(url, "drive/folder-deep-1-1.html");
        let reference = Reference::parse("drive:folders/1-Z2wzjaaqqB1lBiPXNGfgkICA2Pc9q_U")
            .unwrap()
            .reference;
        let listing = block_on(reference.resolve(&recorded)).unwrap();
        assert_eq!(listing.files[0].size, None);
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let manifest = Manifest::parse(
            "[datasets.sample]\nref = \"drive:folders/1-Z2wzjaaqqB1lBiPXNGfgkICA2Pc9q_U\"\n",
        )
        .unwrap();
        let mut draft = Draft::new(
            "sample",
            &manifest.datasets["sample"],
            &manifest.datasets["sample"].source,
            listing,
            None,
            false,
            &cache,
        )
        .unwrap();
        let jobs = draft.jobs(&cache);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].1.fetch.expect.size, None);
        let stored = store(&cache, b"data");
        draft.learn(
            0,
            &Fetched {
                digest: stored.digest,
                size: stored.size,
                moved: stored.size,
                name: Some("other.txt".to_owned()),
                origin: crate::net::Origin::Network,
                version: None,
                began: None,
                arrived: None,
                asked: std::time::Duration::ZERO,
            },
            &cache,
        );
        let locked = draft.finish("2026-10-29T00:00:00Z").unwrap();
        assert_eq!(locked.files.len(), 1);
        assert_eq!(locked.files[0].path, "file.txt");
        assert_eq!(locked.files[0].size, 4);
        assert_eq!(locked.files[0].sha256, stored.digest);
    }

    /// an S3 object's version comes from its download or an earlier download's record and stays
    /// in a later lock, found by the listed link. a plain link stays whatever its server says.
    #[test]
    fn an_s3_object_is_pinned_at_the_version_its_bytes_were() {
        use md5::Digest as _;

        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let stored = store(&cache, b"a,b\n");
        let md5 = Md5::from_hex(&digest::hex(&md5::Md5::digest(b"a,b\n"))).unwrap();
        let now = "2026-11-11T00:00:00Z";
        let fetched = |version: &str| Fetched {
            digest: stored.digest,
            size: stored.size,
            moved: stored.size,
            name: None,
            origin: crate::net::Origin::Network,
            version: Some(version.to_owned()),
            began: None,
            arrived: None,
            asked: std::time::Duration::ZERO,
        };
        let listing = |reference: &str, link: &Url, md5: Option<Md5>| Listing {
            within: Vec::new(),
            access: Access::Unknown,
            unavailable: Vec::new(),
            warnings: Vec::new(),
            resolved: Reference::parse(reference).unwrap().reference,
            title: None,
            license: None,
            doi: None,
            files: vec![Remote {
                path: "a.csv".to_owned(),
                size: Some(stored.size),
                sha256: None,
                md5,
                url: link.clone(),
                named_by_server: false,
                etag: None,
                blob: None,
            }],
            rounded: None,
        };
        let manifest = Manifest::parse("[datasets.raw]\nref = \"s3://lab-raw/raw/\"\n").unwrap();
        let entry = &manifest.datasets["raw"];
        let link = Url::parse("https://lab-raw.s3.amazonaws.com/raw/a.csv").unwrap();
        let bucket = || listing("s3://lab-raw/raw/", &link, None);
        let raw = |listing: Listing, previous: Option<&Locked>| {
            Draft::new(
                "raw",
                entry,
                &entry.source,
                listing,
                previous,
                false,
                &cache,
            )
            .unwrap()
        };
        let mut draft = raw(bucket(), None);
        assert_eq!(draft.jobs(&cache).len(), 1);
        draft.learn(0, &fetched("v+1/2"), &cache);
        let locked = draft.finish(now).unwrap();
        assert_eq!(
            locked.files[0].url,
            "https://lab-raw.s3.amazonaws.com/raw/a.csv?versionId=v%2B1%2F2"
        );
        let again = raw(bucket(), Some(&locked));
        assert!(again.jobs(&cache).is_empty());
        assert_eq!(again.finish(now).unwrap().files[0].url, locked.files[0].url);

        let stated = crate::cache::Stated {
            digest: stored.digest,
            size: stored.size,
            version: Some("v2".to_owned()),
        };
        cache.save_stated_md5(&md5, link.as_str(), &stated).unwrap();
        let draft = raw(listing("s3://lab-raw/raw/", &link, Some(md5)), None);
        assert!(draft.jobs(&cache).is_empty());
        assert_eq!(
            draft.finish(now).unwrap().files[0].url,
            "https://lab-raw.s3.amazonaws.com/raw/a.csv?versionId=v2"
        );

        let plain = Url::parse("https://example.org/a.csv").unwrap();
        let manifest =
            Manifest::parse("[datasets.a]\nref = \"https://example.org/a.csv\"\n").unwrap();
        let listed = listing("https://example.org/a.csv", &plain, None);
        let mut draft = Draft::new(
            "a",
            &manifest.datasets["a"],
            &manifest.datasets["a"].source,
            listed,
            None,
            false,
            &cache,
        )
        .unwrap();
        draft.learn(0, &fetched("v3"), &cache);
        assert_eq!(draft.finish(now).unwrap().files[0].url, plain.as_str());
    }

    /// what kaggle's zip of train.csv in `kaggle/train.csv.zip` holds.
    const TRAIN: &[u8] = b"PassengerId,Survived,Pclass\n1,0,3\n2,1,1\n3,1,3\n";

    const KAGGLE: &str = "https://api.kaggle.com/v1/competitions";

    /// titanic listed for an account that accepted its rules, with the sizes of the files
    /// themselves for the bytes these tests use, as kaggle lists them.
    fn titanic() -> Listing {
        use crate::source::recorded::{Recorded, fixture_bytes};
        use crate::test_support::block_on;

        let json = |name: &str| -> serde_json::Value {
            serde_json::from_slice(&fixture_bytes(name)).unwrap()
        };
        let mut about = json("kaggle/titanic-competition.json");
        about["userHasEntered"] = true.into();
        let mut files = json("kaggle/titanic-files.json");
        files["files"][1]["totalBytes"] = fixture_bytes("kaggle/test.csv").len().into();
        files["files"][2]["totalBytes"] = TRAIN.len().into();
        let recorded = Recorded::default()
            .on(
                &format!("{KAGGLE}/get/titanic"),
                200,
                serde_json::to_vec(&about).unwrap(),
            )
            .on(
                &format!("{KAGGLE}/data/list/titanic?pageSize=200"),
                200,
                serde_json::to_vec(&files).unwrap(),
            );
        let reference = Reference::parse("kaggle:competitions/titanic")
            .unwrap()
            .reference;
        block_on(reference.resolve(&recorded)).unwrap()
    }

    /// where a dataset's locked files land, each as its path, hash and size.
    fn placed(cache: &Cache, files: &[LockedFile]) -> Vec<(String, Sha256, u64)> {
        let mut planned = crate::plan::Plan::default();
        let members =
            |archive: &crate::project::lock::archives::Archive<'_>| archive.recorded(cache);
        crate::plan::expand(
            &mut planned,
            "titanic",
            "data/titanic",
            false,
            files,
            &crate::project::manifest::Members::new(),
            &members,
        )
        .unwrap();
        assert_eq!(planned.unknown.len(), 0, "every archive's files are known");
        planned
            .targets
            .iter()
            .map(|target| (target.path.clone(), target.sha256, target.size))
            .collect()
    }

    #[test]
    fn a_competition_file_sent_wrapped_in_a_zip_unpacks_and_syncs_again_alike() {
        use crate::source::recorded::fixture_bytes;

        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let manifest = Manifest::parse(
            "[datasets.titanic]\nref = \"kaggle:competitions/titanic\"\nselect = [\"t*.csv\"]\n",
        )
        .unwrap();
        let entry = &manifest.datasets["titanic"];

        let mut draft = Draft::new(
            "titanic",
            entry,
            &entry.source,
            titanic(),
            None,
            false,
            &cache,
        )
        .unwrap();
        let jobs = draft.jobs(&cache);
        let labels: Vec<&str> = jobs.iter().map(|(_, job)| job.label.as_str()).collect();
        assert_eq!(labels, ["titanic/test.csv", "titanic/train.csv"]);
        assert!(
            jobs.iter().all(|(_, job)| job.fetch.expect.size.is_none()),
            "a listed size is no expectation for bytes kaggle may zip"
        );
        let indexes: Vec<usize> = jobs.iter().map(|(index, _)| index.unwrap()).collect();
        // kaggle sent test.csv as it is and train.csv as a zip of it
        let plain = store(&cache, &fixture_bytes("kaggle/test.csv"));
        let wrapped = store(&cache, &fixture_bytes("kaggle/train.csv.zip"));
        for (index, stored) in indexes.into_iter().zip([&plain, &wrapped]) {
            let fetched = Fetched {
                digest: stored.digest,
                size: stored.size,
                moved: stored.size,
                name: None,
                origin: crate::net::Origin::Network,
                version: None,
                began: None,
                arrived: None,
                asked: std::time::Duration::ZERO,
            };
            draft.learn(index, &fetched, &cache);
        }
        for (file, todo) in draft.unknown_archives(&cache) {
            let unpacked = archive::unpack_cached(
                &cache,
                &todo.archive,
                todo.size,
                None,
                &crate::archive::Limits::default(),
                &|_| false,
                None,
            )
            .unwrap()
            .unwrap();
            draft.unpacked(file, Some(unpacked.tree));
        }
        let locked = draft.finish("2026-11-01T00:00:00Z").unwrap();
        let pinned: Vec<(&str, Sha256, bool)> = locked
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.sha256, file.unpacks_to.is_some()))
            .collect();
        assert_eq!(
            pinned,
            [
                ("test.csv", plain.digest, false),
                ("train.csv.zip", wrapped.digest, true),
            ]
        );
        assert_eq!(
            locked.files[1].url,
            format!("{KAGGLE}/data/download/titanic/train.csv")
        );
        let expected = vec![
            ("data/titanic/test.csv".to_owned(), plain.digest, plain.size),
            (
                "data/titanic/train.csv".to_owned(),
                digest::sha256(TRAIN),
                TRAIN.len() as u64,
            ),
        ];
        assert_eq!(placed(&cache, &locked.files), expected);
        assert!(cache.find(&digest::sha256(TRAIN), None).is_some());

        // a sync once the zip's own bytes are dropped, and a relock from data.lock, need no
        // download and pin the same
        cache.drop_object(&wrapped.digest).unwrap();
        assert_eq!(placed(&cache, &locked.files), expected);
        let again = Draft::new(
            "titanic",
            entry,
            &entry.source,
            titanic(),
            Some(&locked),
            false,
            &cache,
        )
        .unwrap();
        assert_eq!(again.jobs(&cache).len(), 0, "nothing to download");
        assert_eq!(
            again.finish("2026-11-01T00:00:00Z").unwrap().files,
            locked.files
        );
    }

    /// a listing's strong `ETag` and size vouch for the bytes that the cache recorded its link
    /// served, unless those came as a web page. that file is asked for again, where the page rule
    /// decides.
    #[test]
    fn a_listings_etag_never_vouches_for_a_kept_web_page() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let stored = crate::test_support::store(&cache, b"<html>the report</html>");
        let link = "https://bucket.example.org/report";
        let etag = "\"5d41402abc4b2a76b9719d911017c592-2\"";
        let manifest = Manifest::parse(&format!("[datasets.report]\nref = \"{link}\"\n")).unwrap();
        let entry = &manifest.datasets["report"];
        for page in [false, true] {
            cache
                .save_url_record(&UrlRecord {
                    url: link.to_owned(),
                    sha256: stored.digest,
                    size: stored.size,
                    name: None,
                    validators: crate::cache::Validators {
                        etag: Some(etag.to_owned()),
                        ..crate::cache::Validators::default()
                    },
                    page,
                })
                .unwrap();
            let listing = Listing {
                within: Vec::new(),
                access: Access::Public,
                unavailable: Vec::new(),
                warnings: Vec::new(),
                resolved: Reference::parse(link).unwrap().reference,
                title: None,
                license: None,
                doi: None,
                files: vec![Remote {
                    path: "report".to_owned(),
                    size: Some(stored.size),
                    sha256: None,
                    md5: None,
                    url: Url::parse(link).unwrap(),
                    named_by_server: false,
                    etag: Some(etag.to_owned()),
                    blob: None,
                }],
                rounded: None,
            };
            let draft =
                Draft::new("report", entry, &entry.source, listing, None, false, &cache).unwrap();
            assert_eq!(draft.jobs(&cache).len(), usize::from(page), "page: {page}");
        }
    }

    /// what [`filter`] keeps of `paths`, listed by `reference`, for a dataset of that reference
    /// with `select` written in data.toml, or on the command line when `cli` is true.
    fn kept_of(
        reference: &str,
        paths: &[&str],
        select: &[&str],
        cli: bool,
    ) -> Result<Vec<String>, Error> {
        let select: Vec<String> = select.iter().map(|pattern| (*pattern).to_owned()).collect();
        let text =
            crate::project::manifest::with_dataset("", "rows", reference, &select, &[], true)?;
        let manifest = Manifest::parse(&text)?;
        let mut entry = manifest.datasets["rows"].clone();
        if cli {
            entry.lines.clear();
        }
        let listing = Listing {
            within: Vec::new(),
            access: Access::Public,
            unavailable: Vec::new(),
            warnings: Vec::new(),
            resolved: Reference::parse(reference)?.reference,
            title: None,
            license: None,
            doi: None,
            files: paths
                .iter()
                .map(|path| Remote {
                    path: (*path).to_owned(),
                    size: Some(1),
                    sha256: None,
                    md5: None,
                    url: Url::parse(&format!("https://example.org/{path}")).unwrap(),
                    named_by_server: false,
                    etag: None,
                    blob: None,
                })
                .collect(),
            rounded: None,
        };
        let kept = filter("rows", &entry, &listing)?;
        Ok(kept.into_iter().map(|file| file.path).collect())
    }

    /// a hugging face repository's `.gitattributes`, at any depth, tells git how to store its
    /// files, so it stays out until a select pattern keeps it. another source's is data.
    #[test]
    fn a_hugging_face_gitattributes_stays_out_unless_selected() {
        let paths = [
            ".gitattributes",
            "README.md",
            "data/.gitattributes",
            "data/train.csv",
        ];
        let hf = "hf:datasets/lab/rows";
        assert_eq!(
            kept_of(hf, &paths, &[], false).unwrap(),
            ["README.md", "data/train.csv"]
        );
        assert_eq!(
            kept_of(hf, &paths, &[".gitattributes", "data/*.csv"], true).unwrap(),
            [".gitattributes", "data/train.csv"]
        );
        assert_eq!(kept_of("zenodo:1", &paths, &[], false).unwrap(), paths);
    }

    /// a repository of git's files alone has no data to pin, and the help gives the select that
    /// keeps them where the patterns were written.
    #[test]
    fn a_repository_of_only_gitattributes_names_the_select_that_keeps_it() {
        let hf = "hf:datasets/lab/empty";
        for (cli, help) in [
            (
                true,
                "to keep .gitattributes anyway, add --select .gitattributes",
            ),
            (
                false,
                "to keep .gitattributes anyway, add select = [\".gitattributes\"] to datasets.rows in data.toml",
            ),
        ] {
            let error = kept_of(hf, &[".gitattributes"], &[], cli).unwrap_err();
            assert_eq!(error.kind, Kind::SourceInvalid);
            assert_eq!(
                error.message,
                "rows holds no file but git's own .gitattributes"
            );
            assert_eq!(
                error.details,
                [
                    "fetchloom leaves out git's own files unless a select pattern keeps them: they tell git or the repository's host how to store, ignore or build files and hold no data"
                ]
            );
            assert_eq!(error.help.as_deref(), Some(help));
        }
        assert_eq!(
            kept_of(hf, &[".gitattributes"], &["*"], false).unwrap(),
            [".gitattributes"]
        );
    }
}

#[cfg(test)]
mod drive_docs_tests;
