//! search of public catalogs for datasets and papers that match some words. it downloads nothing
//! and picks nothing.

use std::collections::HashMap;
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::task::Poll;
use std::time::Duration;

use serde::{Deserialize, Serialize, Serializer};
use tokio::time::Instant;
use url::Url;

use super::Reference;
use crate::error::{Error, Kind};
use crate::net::Api;

/// one public catalog match, named by a canonical reference rather than the search words.
#[derive(Debug)]
pub(crate) struct Candidate {
    pub(crate) reference: Reference,
    pub(crate) title: String,
    pub(crate) source: &'static str,
    pub(crate) size: Option<u64>,
    pub(crate) downloads: Option<u64>,
    /// a paper's first author and year, `Vaswani et al. 2017`.
    pub(crate) byline: Option<String>,
    /// what to know before adding it, as `needs access`.
    pub(crate) note: Option<String>,
    /// about how long its listed size takes to download here, from what this machine remembers
    /// of its source's hosts; none without grounds.
    pub(crate) time: Option<crate::net::estimate::Time>,
    /// how many files its size is in, and the largest's bytes, when its catalog says.
    pub(crate) files: Option<u64>,
    pub(crate) largest: Option<u64>,
}

impl Candidate {
    /// the byline and the note as one, `Vaswani et al. 2017, no open-access pdf`, as `--json`
    /// gives it and a wide terminal shows it.
    pub(crate) fn told(&self) -> Option<String> {
        match (&self.byline, &self.note) {
            (Some(byline), Some(note)) => Some(format!("{byline}, {note}")),
            (byline, note) => byline.clone().or_else(|| note.clone()),
        }
    }
}

impl Serialize for Candidate {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct as _;
        let mut record = serializer.serialize_struct("Candidate", 7)?;
        record.serialize_field("reference", &self.reference.to_string())?;
        record.serialize_field("title", &self.title)?;
        record.serialize_field("source", self.source)?;
        record.serialize_field("size", &self.size)?;
        record.serialize_field("downloads", &self.downloads)?;
        record.serialize_field("note", &self.told())?;
        record.serialize_field("time", &self.time)?;
        record.end()
    }
}

/// successful matches and any catalogs that could not answer.
#[derive(Debug, Default)]
pub(crate) struct Search {
    pub(crate) candidates: Vec<Candidate>,
    pub(crate) warnings: Vec<Short>,
    /// the matches found but not shown, since a search without a limit shows at most [`MOST`].
    pub(crate) left_out: usize,
}

/// a site whose search came back short, as a warning tells it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Short {
    /// the site, and that its search failed or did not answer in time.
    pub(crate) message: String,
    /// for a site that did not answer in time, the command that waits for it.
    pub(crate) help: Option<String>,
}

/// the warning for `catalog`, which did not answer a search for `words` within `grace` of the
/// other sites.
fn unanswered(catalog: Catalog, words: &str, grace: Duration) -> Short {
    Short {
        message: format!(
            "{} did not answer within {} s of the others",
            catalog.label(),
            grace.as_secs()
        ),
        help: Some(format!(
            "`{}` waits for it",
            crate::suggested::anywhere(&format!(
                "search {} --source {}",
                crate::suggested::shell_word(words),
                catalog.name()
            ))
        )),
    }
}

/// a catalog that answers keyword searches, named as references name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum Catalog {
    Hf,
    Kaggle,
    Zenodo,
    Ena,
    Geo,
    Dandi,
    #[value(name = "openneuro")]
    OpenNeuro,
    Arxiv,
    S2,
}

impl Catalog {
    pub(crate) const ALL: [Catalog; 9] = [
        Catalog::Hf,
        Catalog::Kaggle,
        Catalog::Zenodo,
        Catalog::Ena,
        Catalog::Geo,
        Catalog::Dandi,
        Catalog::OpenNeuro,
        Catalog::Arxiv,
        Catalog::S2,
    ];

    /// the sites a search asks, in turn order: those `named` with `--source`, else all but ENA,
    /// dandi, arXiv and semantic scholar. ENA and dandi are specialist archives slow to answer,
    /// so a search without `--source` stays quick. arXiv and semantic scholar have papers, no
    /// datasets.
    pub(crate) fn asked(named: &[Catalog]) -> Vec<Catalog> {
        Catalog::ALL
            .into_iter()
            .filter(|catalog| {
                if named.is_empty() {
                    !matches!(
                        catalog,
                        Catalog::Ena | Catalog::Dandi | Catalog::Arxiv | Catalog::S2
                    )
                } else {
                    named.contains(catalog)
                }
            })
            .collect()
    }

    /// whether the catalog finds papers, not datasets.
    pub(crate) fn finds_papers(self) -> bool {
        matches!(self, Catalog::Arxiv | Catalog::S2)
    }

    /// the catalog's name in the story and in `source`.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Catalog::Hf => "hugging face",
            Catalog::Kaggle => "kaggle",
            Catalog::Zenodo => "zenodo",
            Catalog::Ena => "ENA",
            Catalog::Geo => "GEO",
            Catalog::Dandi => "dandi",
            Catalog::OpenNeuro => "openneuro",
            Catalog::Arxiv => "arXiv",
            Catalog::S2 => "semantic scholar",
        }
    }

    /// the catalog's name in `--source` and in references.
    fn name(self) -> &'static str {
        match self {
            Catalog::Hf => "hf",
            Catalog::Kaggle => "kaggle",
            Catalog::Zenodo => "zenodo",
            Catalog::Ena => "ena",
            Catalog::Geo => "geo",
            Catalog::Dandi => "dandi",
            Catalog::OpenNeuro => "openneuro",
            Catalog::Arxiv => "arxiv",
            Catalog::S2 => "s2",
        }
    }

    /// what the catalog's source may ask.
    fn access(self) -> &'static super::access::Access {
        use super::access;
        match self {
            Catalog::Hf => &access::HUGGING_FACE,
            Catalog::Kaggle => &access::KAGGLE,
            Catalog::Zenodo => &access::ZENODO,
            Catalog::Ena => &access::ENA,
            Catalog::Geo => &access::GEO,
            Catalog::Dandi => &access::DANDI,
            Catalog::OpenNeuro => &access::OPENNEURO,
            Catalog::Arxiv => &access::ARXIV,
            Catalog::S2 => &access::S2,
        }
    }

    /// the catalog's first `limit` matches for `words`, in its own order, asked only of its
    /// source's own origins.
    async fn find(
        self,
        api: &impl Api,
        words: &str,
        limit: usize,
    ) -> Result<Vec<Candidate>, Error> {
        let subject = format!("a search of {}", self.label());
        let api = &super::access::Scoped::new(api, self.access(), None, subject);
        match self {
            Catalog::Hf => hugging_face(api, words, limit).await,
            Catalog::Kaggle => kaggle(api, words, limit).await,
            Catalog::Zenodo => zenodo(api, words, limit).await,
            Catalog::Ena => ena(api, words, limit).await,
            Catalog::Geo => geo(api, words, limit).await,
            Catalog::Dandi => dandi(api, words, limit).await,
            Catalog::OpenNeuro => openneuro(api, words, limit).await,
            Catalog::Arxiv => arxiv(api, words, limit).await,
            Catalog::S2 => s2(api, words, limit).await,
        }
    }
}

/// a catalog's search under way, or a check of one of its matches, which ends with the catalog's
/// place among those asked.
type Asking<'a> = Pin<Box<dyn Future<Output = (usize, Asked)> + Send + 'a>>;

/// what a catalog's search, or a check of one of its matches, gave.
enum Asked {
    /// the catalog's matches.
    Found(Result<Vec<Candidate>, Error>),
    /// the reference to offer for the match at this place in the catalog's list, or none for one
    /// add would refuse. a check that fails leaves the match as found.
    Checked(usize, Result<Option<Reference>, Error>),
}

/// the matches each catalog keeps when nobody asks for another number.
pub(crate) const LIMIT: usize = 3;

/// the most matches a search shows when nobody asks for a number, so a picker of them fits a
/// terminal 24 rows high.
pub(crate) const MOST: usize = 12;

/// how long the other sites may take once one answered a search of every site, so the search ends
/// in about 3 s: of 24 search words, five sites answered within 3.1 s and dandi within 4.6 s,
/// while ENA missed even 10 s in 13 of 16 searches.
const GRACE: Duration = Duration::from_secs(3);

/// the grace of sites named with `--source`, asked for by name: a healthy zenodo answered in 0.7
/// to 7 s, and a failing one retried for 76 s.
const NAMED_GRACE: Duration = Duration::from_secs(10);

/// asks the sites [`Catalog::asked`] picks for `catalogs` together for `limit` matches each,
/// taking turns in rank order, with exact names moved to the front. with no `limit`, each gives
/// [`LIMIT`] and [`MOST`] of them are shown. ENA's studies are checked within the same grace for
/// the files add would take.
pub(crate) async fn search(
    api: &impl Api,
    words: &str,
    catalogs: &[Catalog],
    limit: Option<usize>,
) -> Result<Search, Error> {
    let (limit, most) = limit.map_or((LIMIT, Some(MOST)), |limit| (limit, None));
    let asked = Catalog::asked(catalogs);
    let mut asking: Vec<Asking<'_>> = asked
        .iter()
        .enumerate()
        .map(|(place, &catalog)| -> Asking<'_> {
            Box::pin(async move { (place, Asked::Found(catalog.find(api, words, limit).await)) })
        })
        .collect();
    let mut answers: Vec<Option<Result<Vec<Candidate>, Error>>> =
        asked.iter().map(|_| None).collect();
    let mut offered = HashMap::new();
    let grace = if catalogs.is_empty() {
        GRACE
    } else {
        NAMED_GRACE
    };
    let mut late = None;
    while !asking.is_empty() {
        tokio::select! {
            (place, given) = poll_fn(|context| {
                for at in 0..asking.len() {
                    if let Poll::Ready(answered) = asking[at].as_mut().poll(context) {
                        drop(asking.swap_remove(at));
                        return Poll::Ready(answered);
                    }
                }
                Poll::Pending
            }) => match given {
                Asked::Found(answer) => {
                    if let Ok(found) = &answer {
                        asking.extend(checks(api, place, found));
                    }
                    answers[place] = Some(answer);
                    late.get_or_insert_with(|| Instant::now() + grace);
                }
                Asked::Checked(at, Ok(reference)) => {
                    offered.insert((place, at), reference);
                }
                Asked::Checked(_, Err(_)) => {}
            },
            () = tokio::time::sleep_until(late.unwrap_or_else(Instant::now)), if late.is_some() => {
                break;
            }
        }
    }
    let mut result = Search::default();
    let mut failed = Vec::new();
    let (mut failed_at, mut late) = (Vec::new(), Vec::new());
    let mut lists = Vec::new();
    for (place, (catalog, answer)) in asked.into_iter().zip(answers).enumerate() {
        let source = catalog.label();
        match answer {
            None => {
                late.push(catalog);
                result.warnings.push(unanswered(catalog, words, grace));
            }
            Some(Ok(candidates)) => lists.push(offer(candidates, place, &mut offered).into_iter()),
            Some(Err(error)) => {
                result.warnings.push(Short {
                    message: format!("{source} search failed: {error}"),
                    help: None,
                });
                failed_at.push(catalog);
                failed.push(error);
            }
        }
    }
    if lists.is_empty() && !failed.is_empty() {
        if !late.is_empty() {
            return Err(unfinished(
                &failed_at,
                &late,
                (words, grace),
                &failed,
                result.warnings,
            ));
        }
        return Err(everywhere(failed, result.warnings));
    }
    let mut ranked = Vec::new();
    for rank in 0..limit {
        for list in &mut lists {
            ranked.extend(list.next().map(|candidate| (rank, candidate)));
        }
    }
    let wanted = folded(words);
    if let Some(most) = most {
        result.left_out = keep(&mut ranked, most, |candidate| exact(candidate, &wanted));
    }
    result.candidates = ranked.into_iter().map(|(_, candidate)| candidate).collect();
    result
        .candidates
        .sort_by_key(|candidate| !exact(candidate, &wanted));
    Ok(result)
}

/// the error of a search that no site answered, from the errors of those that `failed` and a line
/// `told` for each site. it is the one site's own error when only one was asked, or when every
/// site met the same down proxy. otherwise it is one error naming every site, with their help when
/// they share it and the first account a sign-in could lift one with.
fn everywhere(mut failed: Vec<Error>, told: Vec<Short>) -> Error {
    if told.len() == 1 {
        return failed.swap_remove(0);
    }
    let first = &failed[0];
    // a proxy that is down ends every request alike, so it is said once
    if failed.iter().all(|error| {
        crate::net::is_proxy_down(error)
            && error.message == first.message
            && error.help == first.help
    }) {
        return failed.swap_remove(0);
    }
    let mut error = Error::new(first.kind, "the search failed at every site");
    error.help = if failed.iter().all(|error| error.help == first.help) {
        first.help.clone()
    } else {
        Some("fix the errors above, then run the same command again".into())
    };
    error.need = failed.iter().find_map(|error| error.need.clone());
    error.details = told.into_iter().map(|short| short.message).collect();
    error
}

/// the error of a search whose sites `failed_at` failed, with their `failed` errors, while those
/// `late` had not answered when the grace ended: no site failing everywhere, so the help names the
/// command that waits for the late ones, as their warnings would have.
fn unfinished(
    failed_at: &[Catalog],
    late: &[Catalog],
    (words, grace): (&str, Duration),
    failed: &[Error],
    told: Vec<Short>,
) -> Error {
    let labels = |catalogs: &[Catalog]| {
        let labels: Vec<&str> = catalogs.iter().map(|catalog| catalog.label()).collect();
        crate::units::listed(&labels, "and")
    };
    let names: Vec<&str> = late.iter().map(|catalog| catalog.name()).collect();
    let mut error = Error::new(
        Kind::NetworkUnreachable,
        format!(
            "no site gave a search result: the search failed at {}, and {} did not answer within {} s of it",
            labels(failed_at),
            labels(late),
            grace.as_secs()
        ),
    )
    .help(format!(
        "`fetchloom search {} --source {}` waits for {}",
        crate::suggested::shell_word(words),
        names.join(","),
        if late.len() == 1 { "it" } else { "them" }
    ));
    error.need = failed.iter().find_map(|error| error.need.clone());
    error.details = told.into_iter().map(|short| short.message).collect();
    error
}

/// a check of each of `found`, the matches of the catalog at `place`, that add might refuse as
/// they are: ENA's studies, whose files ENA's report tells. each asks once, as many at once as
/// the network lets one host take.
fn checks<'a>(api: &'a impl Api, place: usize, found: &[Candidate]) -> Vec<Asking<'a>> {
    found
        .iter()
        .enumerate()
        .filter_map(|(at, candidate)| match &candidate.reference {
            Reference::Ena(study) => {
                let study = study.clone();
                let checking: Asking<'a> = Box::pin(async move {
                    let offered = study.offered(api).await;
                    (
                        place,
                        Asked::Checked(at, offered.map(|offered| offered.map(Reference::Ena))),
                    )
                });
                Some(checking)
            }
            _ => None,
        })
        .collect()
}

/// the `found` matches of the catalog at `place` with the references their checks `offered`: one
/// whose check found nothing to add is left out, and one never checked, or whose check failed or
/// was not back when the grace ended, stays as found.
fn offer(
    found: Vec<Candidate>,
    place: usize,
    offered: &mut HashMap<(usize, usize), Option<Reference>>,
) -> Vec<Candidate> {
    found
        .into_iter()
        .enumerate()
        .filter_map(|(at, mut candidate)| match offered.remove(&(place, at)) {
            Some(Some(reference)) => {
                candidate.reference = reference;
                Some(candidate)
            }
            Some(None) => None,
            None => Some(candidate),
        })
        .collect()
}

/// keeps `most` of the `ranked` matches in their order, each with its rank in its catalog: every
/// catalog's best, then those `named` as the words, then the rest by rank. how many it left out.
fn keep(
    ranked: &mut Vec<(usize, Candidate)>,
    most: usize,
    named: impl Fn(&Candidate) -> bool,
) -> usize {
    let found = ranked.len();
    let mut order: Vec<usize> = (0..found).collect();
    order.sort_by_key(|&at| {
        let (rank, candidate) = &ranked[at];
        (*rank > 0, !named(candidate))
    });
    let mut kept = vec![false; found];
    for at in order.into_iter().take(most) {
        kept[at] = true;
    }
    let mut at = 0;
    ranked.retain(|_| {
        at += 1;
        kept[at - 1]
    });
    found - ranked.len()
}

/// text compared without case and with spaces, `-` and `_` alike.
fn folded(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| c.is_whitespace() || c == '-' || c == '_')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// whether a match's title or the last part of its id is the search words.
fn exact(candidate: &Candidate, wanted: &str) -> bool {
    let id = candidate.reference.to_string();
    let last = id.rsplit(['/', ':']).next().unwrap_or_default();
    folded(&candidate.title) == wanted || folded(last) == wanted
}

/// words without a reference prefix are a search. bare DOIs still belong to the DOI resolver, and
/// a path on this machine, or a word written as one, is never sent to a search site.
pub(crate) fn is_search(text: &str) -> bool {
    !text.contains(':')
        && text.chars().any(char::is_alphanumeric)
        && super::doi::Doi::bare(text.trim()).is_none()
        && !super::local::is_path(text)
        && !super::local::reads_as_path(text)
}

fn query(base: &str, pairs: &[(&str, &str)]) -> Result<Url, Error> {
    let mut url = Url::parse(base).map_err(|error| {
        Error::new(
            Kind::SourceInvalid,
            format!("could not make a search link: {error}"),
        )
    })?;
    url.query_pairs_mut().extend_pairs(pairs.iter().copied());
    Ok(url)
}

fn reference(text: &str) -> Result<Reference, Error> {
    Reference::parse(text)
        .map(|parsed| parsed.reference)
        .map_err(|error| {
            Error::new(
                Kind::SourceInvalid,
                format!("a search site returned an invalid dataset id: {error}"),
            )
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HubMatch {
    id: String,
    downloads: Option<u64>,
    main_size: Option<u64>,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    gated: serde_json::Value,
}

async fn hugging_face(api: &impl Api, words: &str, limit: usize) -> Result<Vec<Candidate>, Error> {
    let most = limit.to_string();
    let url = query(
        "https://huggingface.co/api/datasets",
        &[
            ("search", words),
            ("limit", &most),
            ("sort", "downloads"),
            ("direction", "-1"),
            // asking for any field returns only those asked; mainSize is what fetchloom downloads,
            // while card data, with titles some set, runs to hundreds of KB for popular words
            ("expand[]", "downloads"),
            ("expand[]", "mainSize"),
            ("expand[]", "gated"),
            ("expand[]", "private"),
        ],
    )?;
    let response = api.get(&url).await?;
    let matches: Vec<HubMatch> = super::json(&url, &response)?;
    matches
        .into_iter()
        .filter(|item| !item.private)
        .take(limit)
        .map(|item| {
            let gated = match item.gated {
                serde_json::Value::Bool(gated) => gated,
                serde_json::Value::String(mode) => !mode.is_empty() && mode != "false",
                _ => false,
            };
            Ok(Candidate {
                reference: reference(&format!("hf:datasets/{}", item.id))?,
                title: item.id,
                source: Catalog::Hf.label(),
                size: item.main_size,
                downloads: item.downloads,
                byline: None,
                note: gated.then(|| "needs access".to_owned()),
                time: None,
                files: None,
                largest: None,
            })
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KaggleMatch {
    #[serde(rename = "ref")]
    reference: String,
    title: String,
    total_bytes: Option<u64>,
    download_count: Option<u64>,
}

async fn kaggle(api: &impl Api, words: &str, limit: usize) -> Result<Vec<Candidate>, Error> {
    let url = query(
        "https://api.kaggle.com/v1/datasets/list",
        &[("search", words), ("page", "1")],
    )?;
    let response = api.get(&url).await?;
    let matches: Vec<KaggleMatch> = super::json(&url, &response)?;
    matches
        .into_iter()
        .take(limit)
        .map(|item| {
            // no bytes is how kaggle lists a dataset it does not serve as files, which says
            // nothing of its size or its downloads
            let unserved = item.total_bytes == Some(0);
            Ok(Candidate {
                reference: reference(&format!("kaggle:{}", item.reference))?,
                title: item.title,
                source: Catalog::Kaggle.label(),
                size: item.total_bytes.filter(|_| !unserved),
                downloads: item.download_count.filter(|_| !unserved),
                byline: None,
                note: None,
                time: None,
                files: None,
                largest: None,
            })
        })
        .collect()
}

/// a public dataset one typo from a dataset its source would not show, as the source lists the
/// datasets of the same owner.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Near {
    /// the id that was given, such as `scikit-learn/irsi`.
    pub(crate) given: String,
    /// the id one typo from it, such as `scikit-learn/iris`.
    pub(crate) id: String,
    /// the reference that names the dataset, such as `hf:datasets/scikit-learn/iris`.
    pub(crate) reference: Reference,
}

/// the request [`near`] makes for a reference: its owner's list of datasets.
pub(crate) struct OwnerList<'a> {
    owner: &'a str,
    name: &'a str,
    /// what a dataset's id is written after, as `hf:datasets/`.
    prefix: &'static str,
    url: Url,
}

impl Near {
    /// what [`near`] asks to look for a dataset one typo from `reference`: none for a source
    /// whose owners' datasets it does not list, which it then never searches.
    pub(crate) fn asks(reference: &Reference) -> Option<OwnerList<'_>> {
        let (owner, name, prefix, url) = match reference {
            Reference::HuggingFace(repo) => {
                let (owner, name) = repo.dataset_parts()?;
                let url = query(
                    "https://huggingface.co/api/datasets",
                    &[
                        ("author", owner),
                        ("sort", "downloads"),
                        ("direction", "-1"),
                        ("limit", "100"),
                        ("expand[]", "private"),
                    ],
                );
                (owner, name, "hf:datasets/", url)
            }
            Reference::Kaggle(dataset) => {
                let (owner, name) = dataset.parts();
                let url = query(
                    "https://api.kaggle.com/v1/datasets/list",
                    &[("user", owner), ("page", "1")],
                );
                (owner, name, "kaggle:", url)
            }
            _ => return None,
        };
        Some(OwnerList {
            owner,
            name,
            prefix,
            url: url.ok()?,
        })
    }
}

/// a dataset an owner publishes, as hugging face lists one.
#[derive(Deserialize)]
struct Owned {
    id: String,
    #[serde(default)]
    private: bool,
}

/// a dataset an owner publishes, as kaggle lists one.
#[derive(Deserialize)]
struct Published {
    #[serde(rename = "ref")]
    reference: String,
}

/// the public dataset one typo from `reference`, a hugging face or kaggle dataset its source would
/// not show, among its owner's others, the most downloaded first on hugging face. it makes the one
/// request [`Near::asks`] names, and a failed or rate-limited one finds none.
pub(crate) async fn near(api: &impl Api, reference: &Reference) -> Option<Near> {
    let OwnerList {
        owner,
        name,
        prefix,
        url,
    } = Near::asks(reference)?;
    let api = super::access::Scoped::new(api, reference.access(), None, reference.shown());
    let response = api.get_once(&url).await.ok()?;
    let ids: Vec<String> = match reference {
        Reference::HuggingFace(_) => super::json::<Vec<Owned>>(&url, &response)
            .ok()?
            .into_iter()
            .filter(|owned| !owned.private)
            .map(|owned| owned.id)
            .collect(),
        _ => super::json::<Vec<Published>>(&url, &response)
            .ok()?
            .into_iter()
            .map(|published| published.reference)
            .collect(),
    };
    let id = ids.into_iter().find(|id| {
        id.split_once('/').is_some_and(|(by, other)| {
            by.eq_ignore_ascii_case(owner) && crate::name::one_typo(name, other)
        })
    })?;
    let reference = Reference::parse(&format!("{prefix}{id}")).ok()?.reference;
    Some(Near {
        given: format!("{owner}/{name}"),
        id,
        reference,
    })
}

#[derive(Deserialize)]
struct ZenodoMatches {
    hits: Hits,
}

#[derive(Deserialize)]
struct Hits {
    hits: Vec<ZenodoMatch>,
}

#[derive(Deserialize)]
struct ZenodoMatch {
    id: u64,
    metadata: Metadata,
    files: Option<Vec<File>>,
    stats: Option<Stats>,
}

#[derive(Deserialize)]
struct Metadata {
    title: String,
    /// `open`, or `restricted`, `embargoed` or `closed` for a record only some accounts read.
    access_right: Option<String>,
}

#[derive(Deserialize)]
struct File {
    size: Option<u64>,
}

#[derive(Deserialize)]
struct Stats {
    unique_downloads: Option<u64>,
}

/// the words a catalog with a query language reads as words alone: letters, digits, `-` and `_`,
/// lowercase, so a word such as OR stays a word rather than an operator.
fn plain_words(words: &str) -> Vec<String> {
    let words: String = words
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace() || matches!(c, '-' | '_'))
        .collect();
    words.split_whitespace().map(str::to_lowercase).collect()
}

/// arXiv's papers whose titles hold the words, then those that hold them anywhere, as
/// `super::arxiv::search` asks.
async fn arxiv(api: &impl Api, words: &str, limit: usize) -> Result<Vec<Candidate>, Error> {
    let found = super::arxiv::search(api, &plain_words(words), limit).await?;
    Ok(papers(found, Catalog::Arxiv))
}

/// the papers semantic scholar's relevance search finds, as `super::s2::search` asks.
async fn s2(api: &impl Api, words: &str, limit: usize) -> Result<Vec<Candidate>, Error> {
    let found = super::s2::search(api, &plain_words(words), limit).await?;
    Ok(papers(found, Catalog::S2))
}

/// the papers `catalog` found, as matches. a catalog of papers states no size or downloads.
fn papers(found: Vec<super::Found>, catalog: Catalog) -> Vec<Candidate> {
    found
        .into_iter()
        .map(|found| Candidate {
            reference: found.reference,
            title: found.title,
            source: catalog.label(),
            size: None,
            downloads: None,
            byline: found.byline,
            note: found.note,
            time: None,
            files: None,
            largest: None,
        })
        .collect()
}

async fn zenodo(api: &impl Api, words: &str, limit: usize) -> Result<Vec<Candidate>, Error> {
    let words = plain_words(words);
    let mut matches = zenodo_titles(api, &words.join(" AND "), limit).await?;
    if matches.is_empty() && words.len() > 1 {
        matches = zenodo_titles(api, &words.join(" OR "), limit).await?;
    }
    matches
        .into_iter()
        .take(limit)
        .map(|item| {
            // zenodo lists a restricted record's files only to an account that may read them
            let sizes: Option<Vec<u64>> = item
                .files
                .filter(|files| !files.is_empty())
                .and_then(|files| files.iter().map(|file| file.size).collect());
            let open = item
                .metadata
                .access_right
                .as_deref()
                .is_none_or(|access| access == "open");
            Ok(Candidate {
                reference: reference(&format!("zenodo:{}", item.id))?,
                title: item.metadata.title,
                source: Catalog::Zenodo.label(),
                size: sizes.as_ref().and_then(|sizes| {
                    sizes
                        .iter()
                        .try_fold(0_u64, |sum, size| sum.checked_add(*size))
                }),
                downloads: item.stats.and_then(|stats| stats.unique_downloads),
                byline: None,
                note: (!open).then(|| "needs access".to_owned()),
                time: None,
                files: sizes.as_ref().map(|sizes| sizes.len() as u64),
                largest: sizes.as_ref().and_then(|sizes| sizes.iter().max().copied()),
            })
        })
        .collect()
}

/// the most viewed datasets whose titles match `terms`.
async fn zenodo_titles(
    api: &impl Api,
    terms: &str,
    limit: usize,
) -> Result<Vec<ZenodoMatch>, Error> {
    let url = query(
        "https://zenodo.org/api/records",
        &[
            ("q", &format!("title:({terms})")),
            ("type", "dataset"),
            ("sort", "mostviewed"),
            ("size", &limit.to_string()),
        ],
    )?;
    let response = api.get(&url).await?;
    let matches: ZenodoMatches = super::json(&url, &response)?;
    Ok(matches.hits.hits)
}

/// ENA's studies, as EBI's search lists them: by accession, with a title or a description.
#[derive(Deserialize)]
struct Studies {
    entries: Vec<Study>,
}

#[derive(Deserialize)]
struct Study {
    acc: String,
    #[serde(default)]
    fields: StudyFields,
}

#[derive(Default, Deserialize)]
struct StudyFields {
    #[serde(default)]
    name: Vec<String>,
    #[serde(default)]
    description: Vec<String>,
}

/// the studies EBI's search finds in ENA, the most relevant first, each naming every run in it.
/// EBI's search also finds studies of sequences or analyses alone, and names no runs, so
/// [`search`] checks each before it is offered. EBI's search gives no size or downloads.
async fn ena(api: &impl Api, words: &str, limit: usize) -> Result<Vec<Candidate>, Error> {
    let words = plain_words(words);
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let url = query(
        "https://www.ebi.ac.uk/ebisearch/ws/rest/sra-study",
        &[
            ("query", &words.join(" ")),
            ("size", &limit.to_string()),
            ("format", "json"),
            ("fields", "name,description"),
        ],
    )?;
    let response = api.get(&url).await?;
    let studies: Studies = super::json(&url, &response)?;
    studies
        .entries
        .into_iter()
        .take(limit)
        .map(|study| {
            let fields = study.fields;
            let title = fields
                .name
                .into_iter()
                .chain(fields.description)
                .find(|text| !text.trim().is_empty())
                .unwrap_or_else(|| study.acc.clone());
            Ok(Candidate {
                reference: reference(&format!("ena:{}", study.acc))?,
                title,
                source: Catalog::Ena.label(),
                size: None,
                downloads: None,
                byline: None,
                note: None,
                time: None,
                files: None,
                largest: None,
            })
        })
        .collect()
}

/// NCBI's E-utilities, which search GEO and summarize what they find.
const EUTILS: &str = "https://eutils.ncbi.nlm.nih.gov/entrez/eutils";

#[derive(Deserialize)]
struct Found {
    esearchresult: FoundIds,
}

#[derive(Deserialize)]
struct FoundIds {
    idlist: Vec<String>,
}

#[derive(Deserialize)]
struct Summaries {
    result: Summarized,
}

/// each summary by the id the search found, beside the list of those ids.
#[derive(Deserialize)]
struct Summarized {
    #[serde(default, rename = "uids")]
    _ids: serde::de::IgnoredAny,
    #[serde(flatten)]
    series: HashMap<String, Series>,
}

#[derive(Deserialize)]
struct Series {
    accession: String,
    title: String,
}

/// the GEO series NCBI's search finds, in its order, then their titles from a second request.
/// GEO gives no size or downloads.
async fn geo(api: &impl Api, words: &str, limit: usize) -> Result<Vec<Candidate>, Error> {
    let words = plain_words(words);
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let url = query(
        &format!("{EUTILS}/esearch.fcgi"),
        &[
            ("db", "gds"),
            ("term", &format!("{} AND gse[ETYP]", words.join(" "))),
            ("retmax", &limit.to_string()),
            ("retmode", "json"),
            ("tool", "fetchloom"),
        ],
    )?;
    let response = api.get(&url).await?;
    let found: Found = super::json(&url, &response)?;
    let ids: Vec<String> = found.esearchresult.idlist.into_iter().take(limit).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let url = query(
        &format!("{EUTILS}/esummary.fcgi"),
        &[
            ("db", "gds"),
            ("id", &ids.join(",")),
            ("retmode", "json"),
            ("tool", "fetchloom"),
        ],
    )?;
    let response = api.get(&url).await?;
    let mut summaries: Summaries = super::json(&url, &response)?;
    ids.iter()
        .filter_map(|id| summaries.result.series.remove(id))
        .map(|series| {
            Ok(Candidate {
                reference: reference(&format!("geo:{}", series.accession))?,
                title: series.title,
                source: Catalog::Geo.label(),
                size: None,
                downloads: None,
                byline: None,
                note: None,
                time: None,
                files: None,
                largest: None,
            })
        })
        .collect()
}

#[derive(Deserialize)]
struct Dandisets {
    results: Vec<Dandiset>,
}

#[derive(Deserialize)]
struct Dandiset {
    identifier: String,
    embargo_status: Option<String>,
    most_recent_published_version: Option<DandiVersion>,
    draft_version: Option<DandiVersion>,
}

#[derive(Deserialize)]
struct DandiVersion {
    name: String,
    size: Option<u64>,
    asset_count: Option<u64>,
}

/// the most starred dandisets whose text holds the words, as their newest version or draft
/// describes them, but for embargoed ones, which fetchloom cannot download, and empty ones.
async fn dandi(api: &impl Api, words: &str, limit: usize) -> Result<Vec<Candidate>, Error> {
    let url = query(
        "https://api.dandiarchive.org/api/dandisets/",
        &[
            ("search", words.trim()),
            ("page_size", &limit.to_string()),
            ("ordering", "-stars"),
        ],
    )?;
    let response = api.get(&url).await?;
    let found: Dandisets = super::json(&url, &response)?;
    found
        .results
        .into_iter()
        .filter(|dandiset| {
            dandiset
                .embargo_status
                .as_deref()
                .is_none_or(|status| status == "OPEN")
        })
        .filter_map(|dandiset| {
            let version = dandiset
                .most_recent_published_version
                .or(dandiset.draft_version)?;
            (version.asset_count != Some(0)).then_some((dandiset.identifier, version))
        })
        .take(limit)
        .map(|(identifier, version)| {
            Ok(Candidate {
                reference: reference(&format!("dandi:{identifier}"))?,
                title: version.name,
                source: Catalog::Dandi.label(),
                size: version.size,
                downloads: None,
                byline: None,
                note: None,
                time: None,
                files: version.asset_count,
                largest: None,
            })
        })
        .collect()
}

/// what openneuro's search asks of each dataset it finds.
// public datasets alone: private ones held places in the ranking, which openneuro answers with an
// error, and which of them came back near the end of a short list changed from search to search
const DATASETS: &str = "query($words:[String!],$first:Int){advancedSearch(query:{keywords:$words,publicOnly:true},first:$first){edges{node{id latestSnapshot{size summary{totalFiles} description{Name}} analytics{downloads}}}}}";

/// the words and the count of a search, sent apart from the query so no word can change it.
#[derive(Serialize)]
struct Variables<'a> {
    words: [&'a str; 1],
    first: usize,
}

#[derive(Deserialize)]
struct Searched {
    data: Option<SearchedData>,
    #[serde(default)]
    errors: Vec<Problem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchedData {
    advanced_search: Option<Datasets>,
}

#[derive(Deserialize)]
struct Datasets {
    edges: Vec<Option<Edge>>,
}

#[derive(Deserialize)]
struct Edge {
    node: Option<Node>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Node {
    id: String,
    latest_snapshot: Option<Snapshot>,
    analytics: Option<Analytics>,
}

#[derive(Deserialize)]
struct Snapshot {
    size: Option<u64>,
    summary: Option<Summary>,
    description: Option<Description>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    total_files: Option<u64>,
}

#[derive(Deserialize)]
struct Description {
    #[serde(rename = "Name")]
    name: Option<String>,
}

#[derive(Deserialize)]
struct Analytics {
    downloads: Option<u64>,
}

#[derive(Deserialize)]
struct Problem {
    message: String,
}

/// the datasets openneuro's search ranks first, at their newest snapshot, but for private ones,
/// answered with an error in their place, and ones with no snapshot to download.
async fn openneuro(api: &impl Api, words: &str, limit: usize) -> Result<Vec<Candidate>, Error> {
    let variables = serde_json::to_string(&Variables {
        words: [words.trim()],
        first: limit,
    })
    .map_err(|error| {
        Error::new(
            Kind::SourceInvalid,
            format!("could not make a search link: {error}"),
        )
    })?;
    let url = query(
        super::openneuro::API,
        &[("query", DATASETS), ("variables", &variables)],
    )?;
    let response = api.get_with(&url, super::openneuro::PREFLIGHT).await?;
    let searched: Searched = super::json(&url, &response)?;
    let Some(datasets) = searched.data.and_then(|data| data.advanced_search) else {
        let said = match searched.errors.first() {
            Some(problem) => format!(
                "an error: {}",
                problem.message.lines().next().unwrap_or_default()
            ),
            None => "no datasets".to_owned(),
        };
        return Err(Error::new(
            Kind::SourceInvalid,
            format!("openneuro.org answered the search with {said}"),
        )
        .help(crate::error::report_answer()));
    };
    datasets
        .edges
        .into_iter()
        .filter_map(|edge| {
            let node = edge?.node?;
            Some((node.id, node.latest_snapshot?, node.analytics))
        })
        .take(limit)
        .map(|(id, snapshot, analytics)| {
            let title = snapshot
                .description
                .and_then(|description| description.name)
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| id.clone());
            Ok(Candidate {
                reference: reference(&format!("openneuro:{id}"))?,
                title,
                source: Catalog::OpenNeuro.label(),
                size: snapshot.size,
                downloads: analytics.and_then(|analytics| analytics.downloads),
                byline: None,
                note: None,
                time: None,
                files: snapshot.summary.and_then(|summary| summary.total_files),
                largest: None,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
