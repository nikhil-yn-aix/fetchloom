//! what a revision points at: its commit, whether the repository is gated, and what its tags say.

use serde::Deserialize;

use super::{Repo, RepoKind, is_id};
use crate::account::Account;
use crate::auth::Origin;
use crate::error::{Error, Kind};
use crate::net::{Api, Endpoint, Response};
use crate::source::Access;

/// what the revision endpoint says about a repository.
#[derive(Deserialize)]
pub(super) struct Info {
    pub(super) id: String,
    pub(super) sha: String,
    /// `false`, or `auto` or `manual` for a repository whose terms must be accepted.
    #[serde(default)]
    gated: serde_json::Value,
    /// whether only accounts the owner allows may read the repository.
    #[serde(default)]
    private: Option<bool>,
    #[serde(default)]
    tags: Vec<String>,
    /// the front matter of the repository's card, asked for datasets only.
    #[serde(default, rename = "cardData")]
    card: Option<Card>,
}

/// the one part of a card fetchloom reads: the dataset's name for people.
#[derive(Deserialize)]
struct Card {
    #[serde(default)]
    pretty_name: serde_json::Value,
}

/// a card's name longer than this is a description, not a title.
const LONGEST_TITLE: usize = 100;

#[derive(Deserialize)]
struct Refusal {
    error: String,
}

impl Repo {
    /// the commit the revision points at, with what the hub says about the repository.
    pub(super) async fn revision(&self, api: &impl Api) -> Result<Info, Error> {
        let revision = self.revision.as_deref().unwrap_or("main");
        let mut url = self.api(&["revision", revision])?;
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("expand", "sha");
            // spaces have no terms to accept, and the hub refuses to expand what a kind lacks
            if self.kind != RepoKind::Space {
                query.append_pair("expand", "gated");
            }
            query.append_pair("expand", "private");
            query.append_pair("expand", "tags");
            // a model's card has no dataset name, and can be large
            if self.kind == RepoKind::Dataset {
                query.append_pair("expand", "cardData");
            }
        }
        let response = api.get(&url).await?;
        if response.status == 404
            && let Some(requested) = &self.revision
        {
            return Err(self.missing_revision(requested, &response));
        }
        let info: Info = match crate::source::json(self, &response) {
            Ok(info) => info,
            // with a key it takes, the hub answers 404 for a repository it does not show
            Err(err) if matches!(err.kind, Kind::AuthRequired | Kind::ReferenceUnresolved) => {
                if let Some(other) = self.same_named_other(api).await {
                    return Err(self.other_kind(&other));
                }
                return Err(match (err.kind, &response.endpoint) {
                    (Kind::AuthRequired, Some(endpoint)) => {
                        self.unseen_by_mirror(&err, endpoint, response.signed.is_some())
                    }
                    (Kind::AuthRequired, None) => self.unseen(&err),
                    _ => err.unseen(),
                });
            }
            Err(err) => return Err(err),
        };
        if !is_commit(&info.sha) || !is_id(&info.id) {
            return Err(Error::new(
                Kind::SourceInvalid,
                format!(
                    "huggingface.co answered {self} with an id or commit fetchloom cannot read"
                ),
            )
            .detail(format!("id \"{}\", commit \"{}\"", info.id, info.sha))
            .help(crate::error::report_answer()));
        }
        if let Some(requested) = &self.revision
            && is_commit(requested)
            && !requested.eq_ignore_ascii_case(&info.sha)
        {
            return Err(Error::new(
                Kind::SourceInvalid,
                format!("huggingface.co answered {self} with a different commit"),
            )
            .detail(format!("expected {requested}, got {}", info.sha))
            .help(
                "run the same command again later. if it keeps happening, check the repository's commit history",
            ));
        }
        Ok(info)
    }

    /// the error for a revision the hub answered 404 for. the hub answers so for a repository a
    /// key went with but cannot read too, so the repository is not said to exist.
    fn missing_revision(&self, requested: &str, response: &Response) -> Error {
        let kind = kind_word(self.kind);
        let error = Error::new(
            Kind::ReferenceUnresolved,
            format!(
                "huggingface.co has no revision {requested} of {kind} {}, or the {kind} is private",
                self.id
            ),
        );
        let error = match response.json::<Refusal>() {
            Ok(refusal) => error.detail(format!("huggingface.co says: {}", refusal.error)),
            Err(_) => error,
        };
        error.help(format!(
            "check that {requested} is a branch, a tag or a commit of the {kind} at {}/tree/main, then fix it on the command line or as ref in data.toml",
            self.page()
        ))
    }

    /// the error for a repository the hub would not show while one of the other kind has its name:
    /// a link without `/datasets/` names a model, and `hf:org/name` a dataset.
    fn other_kind(&self, other: &Repo) -> Error {
        let (asked, found) = (kind_word(self.kind), kind_word(other.kind));
        // the dataset's link, as a pasted link names a model, and the model's id, as one is typed
        let instead = match other.kind {
            RepoKind::Dataset => other.page(),
            _ => other.to_string(),
        };
        Error::new(
            Kind::ReferenceUnresolved,
            format!(
                "huggingface.co has no public {asked} {}, but it has a {found} of that name",
                self.id
            ),
        )
        .help(format!("for the {found}, use {instead}"))
    }

    /// the error for a repository the hub refused to show, alike for a private one and a typo.
    /// asked without a key, the answer names no refusal of a key, so the reference is what is
    /// unresolved. a key that went may be the one refused.
    fn unseen(&self, refused: &Error) -> Error {
        let word = kind_word(self.kind);
        let sent = sent_key();
        let kind = if sent.is_some() {
            refused.kind
        } else {
            Kind::ReferenceUnresolved
        };
        let error = Error::new(
            kind,
            format!("huggingface.co has no {word} {}, or it is private", self.id),
        );
        let page = self.page();
        match sent {
            // a sign-in saves a key the variable would still win over
            Some(Origin::Variable(name)) => error
                .detail(format!("the key in {name} went with the request"))
                .help(format!(
                    "check the name at {page}. a private repository needs a key that can read it: if the key in {name} is old or wrong, set {name} to a current one from {TOKENS}"
                ))
                .unseen(),
            Some(origin) => error
                .detail(format!("{} went with the request", origin.named()))
                .help(format!(
                    "check the name at {page}. a private repository needs a key that can read it: sign in again with `fetchloom auth login hf`"
                ))
                .needs_or_missing(Account::HuggingFace, page),
            None => error
                .help(format!(
                    "check the name at {page}. a private repository needs an account that can read it: sign in with `fetchloom auth login hf`"
                ))
                .needs_or_missing(Account::HuggingFace, page),
        }
    }

    /// [`Repo::unseen`] for the mirror `endpoint` names, which no hugging face token went to,
    /// unless one was `signed` for its host.
    fn unseen_by_mirror(&self, refused: &Error, endpoint: &Endpoint, signed: bool) -> Error {
        let kind = if signed {
            refused.kind
        } else {
            Kind::ReferenceUnresolved
        };
        Error::new(
            kind,
            format!(
                "{} has no {} {}, or it is private",
                endpoint.host(),
                kind_word(self.kind),
                self.id
            ),
        )
        .help(format!(
            "check the name at {}. {}",
            self.page(),
            mirror_help(endpoint, signed)
        ))
        .unseen()
    }

    /// the dataset with this model's name, or the model with this dataset's, at the same revision,
    /// when the hub shows one.
    async fn same_named_other(&self, api: &impl Api) -> Option<Repo> {
        let kind = match self.kind {
            RepoKind::Dataset => RepoKind::Model,
            RepoKind::Model => RepoKind::Dataset,
            RepoKind::Space => return None,
        };
        let other = Repo {
            kind,
            id: self.id.clone(),
            revision: self.revision.clone(),
        };
        // a hint, so a rate limit the hub asked for fails it at once rather than waits
        let response = api.get_once(&other.api(&[]).ok()?).await.ok()?;
        (response.status == 200).then_some(other)
    }

    /// stops at a gated repository whose terms the token on this machine has not accepted.
    pub(super) async fn check_access(&self, api: &impl Api) -> Result<(), Error> {
        let response = api.get(&self.api(&["auth-check"])?).await?;
        match response.status {
            200..=299 => Ok(()),
            401 | 403 if response.endpoint.is_some() => {
                let endpoint = response
                    .endpoint
                    .as_ref()
                    .map(|endpoint| mirror_help(endpoint, response.signed.is_some()));
                Err(Error::new(
                    Kind::AuthRequired,
                    format!("{self} requires permission to download its files"),
                )
                .help(format!(
                    "accept the terms at {} while signed in to hugging face. {}",
                    self.page(),
                    endpoint.unwrap_or_default()
                )))
            }
            status @ (401 | 403) => {
                // a 401 says the hub took the request as from nobody, so a key that went with it
                // was refused
                let error = match sent_key().filter(|_| status == 401) {
                    Some(origin) => self.refused_key(&origin),
                    None => Error::new(
                        Kind::AuthRequired,
                        format!("{self} requires permission to download its files"),
                    )
                    .help(format!(
                        "request access and accept the terms at {} while signed in, then sign in here with `fetchloom auth login hf`",
                        self.page()
                    ))
                    .needs(Account::HuggingFace, Some(self.page())),
                };
                Err(match response.json::<Refusal>() {
                    Ok(refusal) => error.detail(format!("huggingface.co says: {}", refusal.error)),
                    Err(_) => error,
                })
            }
            _ => crate::source::json::<serde::de::IgnoredAny>(self, &response).map(|_| ()),
        }
    }

    /// the hub refused the key from `origin` as old or wrong. no sign-in is offered, since a
    /// variable would win over the key it saves: the help says how to check or replace the key.
    fn refused_key(&self, origin: &Origin) -> Error {
        let help = match origin {
            Origin::Variable(name) => format!(
                "the key may be old or wrong: set {name} to a current key from {TOKENS}, or unset {name} to use the key `fetchloom auth login hf` saves"
            ),
            _ => format!(
                "the key may be old or wrong: `{}` shows where it comes from and whose it is",
                crate::suggested::anywhere("auth")
            ),
        };
        Error::new(
            Kind::AuthRequired,
            format!("huggingface.co refused {} for {self}", origin.named()),
        )
        .help(help)
    }
}

impl Info {
    pub(super) fn is_gated(&self) -> bool {
        !matches!(
            self.gated,
            serde_json::Value::Null | serde_json::Value::Bool(false)
        )
    }

    /// who may read the repository, as the hub says: accepted terms for a gated one, an account
    /// for a private one, and anyone only when it says the repository is not private.
    pub(super) fn access(&self) -> Access {
        match self.private {
            _ if self.is_gated() => Access::Terms,
            Some(true) => Access::Login,
            Some(false) => Access::Public,
            None => Access::Unknown,
        }
    }

    /// the licenses the repository's card declares, which the hub copies into its tags.
    pub(super) fn license(&self) -> Option<String> {
        let licenses: Vec<&str> = self
            .tags
            .iter()
            .filter_map(|tag| tag.strip_prefix("license:"))
            .collect();
        (!licenses.is_empty()).then(|| licenses.join(", "))
    }

    /// the name the dataset's card gives it, such as `Wine Quality`, when it is one short line.
    pub(super) fn title(&self) -> Option<String> {
        let name = self.card.as_ref()?.pretty_name.as_str()?.trim();
        let fits = !name.is_empty()
            && !name.contains(char::is_control)
            && name.chars().count() <= LONGEST_TITLE;
        fits.then(|| name.to_owned())
    }

    /// the DOI the hub minted for the repository, when its owner asked for one.
    pub(super) fn doi(&self) -> Option<String> {
        self.tags
            .iter()
            .find_map(|tag| tag.strip_prefix("doi:"))
            .map(str::to_owned)
    }
}

/// where hugging face keys are made.
const TOKENS: &str = "https://huggingface.co/settings/tokens";

/// how a person lets the mirror `endpoint` read what hugging face keeps from those without a
/// token. hugging face's own token never goes to a mirror, so the mirror gets one only when the
/// person saves it for the mirror's host, over https alone. `signed` says one went and was
/// refused.
fn mirror_help(endpoint: &Endpoint, signed: bool) -> String {
    let host = endpoint.host();
    if !endpoint.is_https() {
        return format!(
            "HF_ENDPOINT sends requests to {host} over plain http, where no key ever goes: set HF_ENDPOINT to an https mirror, or unset it to ask huggingface.co"
        );
    }
    if signed {
        return format!(
            "{host}, the mirror HF_ENDPOINT names, refused the token saved for it: save a hugging face token that can read it with `fetchloom auth login {host} --token`"
        );
    }
    format!(
        "{host}, the mirror HF_ENDPOINT names, wants a hugging face token for it, and fetchloom never sends hugging face's own token to a mirror. saving one with `fetchloom auth login {host} --token` gives that host the token"
    )
}

/// what messages call a repository of `kind`.
fn kind_word(kind: RepoKind) -> &'static str {
    match kind {
        RepoKind::Dataset => "dataset",
        RepoKind::Model => "model",
        RepoKind::Space => "space",
    }
}

/// where the key requests to huggingface.co carry comes from, as the network that sends them
/// found it, when there is one a request can carry.
fn sent_key() -> Option<Origin> {
    let account = Account::HuggingFace;
    account
        .find(&crate::source::env)
        .filter(|found| account.sendable(found))
        .map(|found| found.origin)
}

/// a full git commit id: 40 hex digits.
pub(super) fn is_commit(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::recorded::{Recorded, fixture_bytes};
    use crate::test_support::block_on;

    /// the answer is refused before its commit becomes a pin, with both values shown as sent.
    #[test]
    fn an_answer_with_an_unreadable_id_or_commit_is_refused() {
        let commit = "e6281661ce1c48d982bc483cf8a173c1bbeb5d31";
        for (id, sha) in [("stanfordnlp/imdb", "not-a-commit"), ("../imdb", commit)] {
            let recorded = Recorded::default().on(
                "https://huggingface.co/api/datasets/stanfordnlp/imdb/revision/main?expand=sha&expand=gated&expand=private&expand=tags&expand=cardData",
                200,
                format!(r#"{{"id":"{id}","sha":"{sha}"}}"#),
            );
            let repo = Repo::parse("datasets/stanfordnlp/imdb").unwrap();
            let Err(error) = block_on(repo.revision(&recorded)) else {
                panic!("the hub's {id} at {sha} was taken");
            };
            assert_eq!(error.kind, Kind::SourceInvalid, "{id} {sha}");
            assert_eq!(
                error.message,
                "huggingface.co answered hf:datasets/stanfordnlp/imdb with an id or commit fetchloom cannot read"
            );
            assert_eq!(error.details, [format!("id \"{id}\", commit \"{sha}\"")]);
        }
    }

    /// a key is never named by its value: a variable, whose replacement the help names, or the file
    /// a sign-in saved it to, which `fetchloom auth` checks. no sign-in is offered for either.
    #[test]
    fn a_refused_key_is_named_by_where_it_comes_from() {
        let repo = Repo::parse("datasets/ILSVRC/imagenet-1k").unwrap();
        let variable = repo.refused_key(&Origin::Variable("HF_TOKEN"));
        assert_eq!(variable.kind, Kind::AuthRequired);
        assert_eq!(
            variable.message,
            "huggingface.co refused the key in HF_TOKEN for hf:datasets/ILSVRC/imagenet-1k"
        );
        assert_eq!(
            variable.help.as_deref(),
            Some(
                "the key may be old or wrong: set HF_TOKEN to a current key from https://huggingface.co/settings/tokens, or unset HF_TOKEN to use the key `fetchloom auth login hf` saves"
            )
        );
        assert!(variable.need.is_none());
        let token = std::path::PathBuf::from("/home/ada/.cache/huggingface/token");
        let saved = repo.refused_key(&Origin::File(token));
        assert_eq!(
            saved.message,
            "huggingface.co refused the key saved in /home/ada/.cache/huggingface/token for hf:datasets/ILSVRC/imagenet-1k"
        );
        assert_eq!(
            saved.help.as_deref(),
            Some(
                "the key may be old or wrong: `fetchloom auth` shows where it comes from and whose it is"
            )
        );
        assert!(saved.need.is_none());
    }

    #[test]
    fn the_doi_and_license_come_from_the_tags() {
        let info: Info =
            serde_json::from_slice(&fixture_bytes("hf/fineweb-edu-revision.json")).unwrap();
        assert_eq!(info.doi().as_deref(), Some("10.57967/hf/2497"));
        assert_eq!(info.license().as_deref(), Some("odc-by"));
    }

    #[test]
    fn the_title_is_the_name_the_card_gives() {
        let title = |card: &str| {
            let text = format!(
                r#"{{"id":"o/d","sha":"{}","cardData":{card}}}"#,
                "0".repeat(40)
            );
            serde_json::from_str::<Info>(&text).unwrap().title()
        };
        assert_eq!(
            title(r#"{"pretty_name":" Wine Quality ","license":"cc-by-4.0"}"#).as_deref(),
            Some("Wine Quality")
        );
        assert_eq!(title(r#"{"license":"cc0-1.0"}"#), None);
        assert_eq!(title("null"), None);
        assert_eq!(title(r#"{"pretty_name":["a","b"]}"#), None, "only a name");
        assert_eq!(title(r#"{"pretty_name":""}"#), None);
        assert_eq!(
            title(r#"{"pretty_name":"two\nlines"}"#),
            None,
            "a title is one line"
        );
        let paragraph = format!(r#"{{"pretty_name":"{}"}}"#, "word ".repeat(30));
        assert_eq!(title(&paragraph), None, "a description is no title");
        let info: Info =
            serde_json::from_slice(&fixture_bytes("hf/fineweb-edu-revision.json")).unwrap();
        assert_eq!(info.title(), None, "an answer without a card has no title");
    }
}
