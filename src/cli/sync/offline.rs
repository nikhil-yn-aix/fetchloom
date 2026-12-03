//! what a sync refuses before it asks anyone: a request that would be refused unsent, and the
//! files an offline run lacks.

use std::collections::{BTreeSet, HashMap};
use std::sync::PoisonError;

use url::Url;

use super::{Loop, NAMED, in_cache, split_lacking};
use crate::cli::fetch::{self, Job};
use crate::digest::Sha256;
use crate::error::{Error, Kind};
use crate::net::Expect;
use crate::project::lock::LockedFile;
use crate::project::manifest::Manifest;
use crate::source::local;
use crate::{plan, units};

impl Loop<'_> {
    /// refuses the first of `links` that a request would refuse before sending, such as a private
    /// address that `allowed_origins` does not list, so no line says it downloads.
    pub(in crate::cli) fn refuse_unasked<'u>(
        &self,
        links: impl IntoIterator<Item = &'u Url>,
    ) -> Result<(), Error> {
        match links.into_iter().find_map(|link| self.net.refusal(link)) {
            Some(refusal) => Err(refusal),
            None => Ok(()),
        }
    }

    /// refuses, when offline, the jobs whose bytes the cache lacks. a job that learns its hash
    /// counts as held when the cache has what its link served last, as after a `get` of it.
    pub(super) fn refuse_offline(&self, jobs: &[Job]) -> Result<(), Error> {
        self.refuse_offline_with(jobs, |job| {
            in_cache(&self.cache, &job.fetch)
                || (job.fetch.revalidate && job.fetch.remembered(&self.cache).is_some())
        })
    }

    pub(super) fn refuse_offline_with(
        &self,
        jobs: &[Job],
        available: impl Fn(&Job) -> bool,
    ) -> Result<(), Error> {
        if !self.net.offline().enabled() {
            return Ok(());
        }
        let lacking: Vec<&Job> = jobs.iter().filter(|job| !available(job)).collect();
        if lacking.is_empty() {
            return Ok(());
        }
        let unfilled = self.unfilled.lock().unwrap_or_else(PoisonError::into_inner);
        // a new link has no fingerprint yet, so the cache cannot be asked for it. a pin that
        // data.lock keeps by what its source states, an md5 or a size, is not a new link
        let new = |expect: &Expect| {
            expect.sha256.is_none() && expect.md5.is_none() && expect.size.is_none()
        };
        if lacking.iter().any(|job| new(&job.fetch.expect)) {
            let missing: Vec<&str> = lacking
                .iter()
                .map(|job| job.label.as_str())
                .chain(unfilled.iter().map(|file| file.label.as_str()))
                .collect();
            let said = "offline, and a new link must be downloaded once to learn its SHA-256";
            let error = Error::new(Kind::OfflineMissing, said).details_up_to(&missing, NAMED);
            return Err(error.help(self.net.offline().unlearned_help()));
        }
        let (unlearned, missing) = split_lacking(
            &unfilled,
            lacking
                .iter()
                .map(|job| (job.label.as_str(), job.fetch.expect.sha256.is_none())),
        );
        Err(self.offline_missing(&unlearned, &missing))
    }

    /// refuses, before any link is read, what `lacking` still lacks after the data folder and the
    /// mirrors, when no download may fetch it. offline or in mirror-only mode that is anything,
    /// and otherwise it is an import's files.
    pub(super) fn refuse_unfetchable(
        &self,
        manifest: &Manifest,
        lacking: &[(&str, &LockedFile)],
    ) -> Result<(), Error> {
        self.refuse_unreachable(manifest, lacking)?;
        self.unimported(manifest, lacking).map_or(Ok(()), Err)
    }

    /// refuses what `lacking` still lacks when no download may fetch any of it, which is the case
    /// offline, or for a source that only a mirror may stand in for.
    pub(super) fn refuse_unreachable(
        &self,
        manifest: &Manifest,
        lacking: &[(&str, &LockedFile)],
    ) -> Result<(), Error> {
        let named: Vec<(String, Option<Sha256>)> = lacking
            .iter()
            .filter(|(_, file)| {
                self.net.offline().enabled()
                    || !url::Url::parse(&file.url)
                        .is_ok_and(|url| fetch::mirrors::at_hf_endpoint(self.context, &url))
            })
            .map(|(dataset, file)| (format!("{dataset}/{}", file.path), Some(file.sha256)))
            .collect();
        let unfilled = self.unfilled.lock().unwrap_or_else(PoisonError::into_inner);
        if self.net.offline().enabled() && !(named.is_empty() && unfilled.is_empty()) {
            if let Some(import) = lacking
                .iter()
                .filter(|(_, file)| file.url.is_empty())
                .map(|(dataset, _)| *dataset)
                .min()
            {
                return Err(self.offline_imported(manifest, import, lacking));
            }
            let labels = named.iter().map(|(label, _)| (label.as_str(), false));
            let (unlearned, missing) = split_lacking(&unfilled, labels);
            return Err(self.offline_missing(&unlearned, &missing));
        }
        fetch::mirrors::sources_allowed(self.context, &named)
    }

    /// the error for the imports among `lacking`, whose files no link fetches. it names each
    /// import's files, and is none when `lacking` holds no import.
    pub(super) fn unimported(
        &self,
        manifest: &Manifest,
        lacking: &[(&str, &LockedFile)],
    ) -> Option<Error> {
        let imports: BTreeSet<&str> = lacking
            .iter()
            .filter(|(_, file)| file.url.is_empty())
            .map(|(dataset, _)| *dataset)
            .collect();
        let named: Vec<(String, Option<Sha256>)> = lacking
            .iter()
            .map(|(dataset, file)| (format!("{dataset}/{}", file.path), Some(file.sha256)))
            .collect();
        let mirrored = !self.context.mirrors.mirrors.list.is_empty();
        let error = match imports.iter().copied().collect::<Vec<_>>().as_slice() {
            [] => return None,
            [import] => {
                local::imported_elsewhere(import, &plan::folder(manifest, import), mirrored)
            }
            several => local::several_imported_elsewhere(several, mirrored),
        };
        // each import's first file comes before any import's second, so the details name every
        // import
        let mut seen: HashMap<&str, usize> = HashMap::new();
        let mut imported: Vec<_> = lacking
            .iter()
            .zip(named)
            .filter(|((_, file), _)| file.url.is_empty())
            .map(|((dataset, _), named)| {
                let rank = seen.entry(dataset).or_default();
                *rank += 1;
                ((*rank, *dataset), named)
            })
            .collect();
        imported.sort_by_key(|(order, _)| *order);
        let imported: Vec<_> = imported.into_iter().map(|(_, named)| named).collect();
        Some(
            fetch::mirrors::lacked(self.context, &imported)
                .into_iter()
                .fold(error, Error::detail),
        )
    }

    /// the error for files an offline run lacks, with the `unlearned` ones first. those are files
    /// pinned by what their sources state with no SHA-256, which only a download learns. then come
    /// `missing`, which data.lock names by their hash, with ways that need no network. offline asks
    /// no web mirror, so the help says so instead of leaving the mirror looking empty.
    pub(super) fn offline_missing(&self, unlearned: &[&str], missing: &[&str]) -> Error {
        let offline = self.net.offline();
        if missing.is_empty() {
            return Error::new(
                Kind::OfflineMissing,
                "offline, and a file pinned by what its source states, not by a SHA-256, must be downloaded once to learn it",
            )
            .details_up_to(unlearned, NAMED)
            .help(format!("{} to download it", offline.retry()));
        }
        let message = match unlearned.len() {
            0 => format!(
                "offline, and {} data.lock names {} not in the cache",
                units::count(missing.len() as u64, "file", "files"),
                if missing.len() == 1 { "is" } else { "are" }
            ),
            stated => {
                let (whose, their) = if stated == 1 {
                    ("its source states", "its")
                } else {
                    ("their sources state", "their")
                };
                format!(
                    "offline, and {} files are not in the cache: {} data.lock names, and {} pinned by what {whose}, which must be downloaded once to learn {their} SHA-256",
                    units::grouped((missing.len() + stated) as u64),
                    units::grouped(missing.len() as u64),
                    units::grouped(stated as u64)
                )
            }
        };
        let lacking: Vec<&str> = unlearned.iter().chain(missing).copied().collect();
        let error = Error::new(Kind::OfflineMissing, message).details_up_to(&lacking, NAMED);
        let them = if lacking.len() == 1 { "it" } else { "them" };
        // a folder mirror is read by SHA-256, which an unlearned file does not have yet
        let help = if unlearned.is_empty() {
            format!(
                "{}, or name a folder mirror that holds {them} with `--mirror <folder>`",
                offline.missing_help(them)
            )
        } else {
            offline.missing_help(them)
        };
        let remote: Vec<&crate::mirror::Location> = self
            .context
            .mirrors
            .mirrors
            .list
            .iter()
            .filter(|mirror| !matches!(mirror, crate::mirror::Location::Folder(_)))
            .collect();
        let buckets = remote
            .iter()
            .filter(|mirror| matches!(mirror, crate::mirror::Location::S3(_)))
            .count();
        let kind = match buckets {
            0 => "web mirror",
            all if all == remote.len() => "S3 mirror",
            _ => "web or S3 mirror",
        };
        let named: Vec<String> = remote.iter().map(ToString::to_string).collect();
        error.help(match named.as_slice() {
            [] => help,
            [mirror] => format!("offline asks no {kind}, so {mirror} was not asked: {help}"),
            many => format!(
                "offline asks no {kind}, so {} were not asked: {help}",
                many.join(", ")
            ),
        })
    }

    /// the error for the files of `import` that an offline run lacks. no link fetches an import,
    /// so it is the error an online run gives, and its help offers only the folder the files came
    /// from or a folder mirror.
    fn offline_imported(
        &self,
        manifest: &Manifest,
        import: &str,
        lacking: &[(&str, &LockedFile)],
    ) -> Error {
        let folder = plan::folder(manifest, import);
        let mirrored = !self.context.mirrors.mirrors.list.is_empty();
        let elsewhere = local::imported_elsewhere(import, &folder, mirrored);
        let labels: Vec<String> = lacking
            .iter()
            .filter(|(dataset, file)| *dataset == import && file.url.is_empty())
            .map(|(dataset, file)| format!("{dataset}/{}", file.path))
            .collect();
        let help = format!(
            "no link fetches an import, so going online does not help: copy its files from the folder they came from to {folder} by hand, then run `{}`, or sync with `--mirror <folder>` naming a folder mirror that holds them",
            crate::suggested::command("sync")
        );
        // going online supplies no import, so the run fails as it does online
        Error::new(elsewhere.kind, elsewhere.message)
            .details_up_to(&labels, NAMED)
            .help(help)
    }
}
