# Source adapters

This page explains how a data site's adapter turns a name into a pinned list of files, what every adapter must keep true, and how to add one. Data sites are called sources in the code.

## From a name to a listing

A person types `hf:datasets/scikit-learn/iris`, `zenodo:3608990`, a DOI, or pastes a link. Three steps turn that into files:

1. **Parse.** `Reference::parse` (`src/source.rs`) reads the text once into a `Reference` variant: `HuggingFace`, `Invenio`, `Figshare`, `Url` and the rest. Pasted links of known sites are recognized by shape, and an unrecognized page on a known site is an error, not a download of its HTML. A DOI is never trusted to name a site: `doi.rs` asks `doi.org` where it points and routes by the *host* of the answer.
2. **Resolve.** `Reference::resolve_within` calls the adapter, which asks the site's API (through `Api`, so the network layer owns retries and credentials) and returns a `Listing`: the exact version (`resolved` is the reference pinned to it), license, title, and `files`, a list of `Remote` values.
3. **Pin.** A `Remote` has a path, a link, a size, and whatever hashes the site states (`sha256`, `md5`). Relock turns that into lock entries. A site that states no hash gets its file downloaded once to learn one, so every pin is a SHA-256.

File bodies are not the adapter's job. It says what to fetch and how to check it; `net` fetches. The one exception is Kaggle, which reads a competition's smallest file to learn whether you accepted its rules.

An adapter may also say how a file travels, as long as what it pins stays the same. Kaggle's `raw=true` link, which `data.lock` keeps, sends a dataset file whole. The same link without `raw` sends the zip Kaggle stores of it, about a third the size for a large text file, and a small file whole. So `source::fetch_plan` asks for the zip (`kaggle::zipped` in `src/source/kaggle/listing.rs`) and names the file in `Fetch.member`. `net` takes the file out and checks it against the same pin ([Network](network.md#a-file-sent-zipped)). Competition files keep their own path (`may_wrap`), where `data.lock` pins the zip itself.

Adapters must not be clever about time. A site can change what it lists behind the same name, and only the pins in `data.lock` hold the bytes still. Where a site offers an immutable version (a Hugging Face commit, a Kaggle dataset version, an OpenNeuro snapshot), the adapter pins to it.

## What every adapter keeps true

Each adapter has one `Access` descriptor in `src/source/access.rs`. It names the origins the resolver may ask (`api`), where file links may point (`files`), which key it takes, and how its hosts are paced. `Scoped` wraps `Api` so a resolver *can't* ask outside its descriptor, and `check` refuses a listed link that points elsewhere. That matters because a listing is data from a server, and a server (or a hostile record on one) can name any link.

Other rules, each there because of a way a listing can lie:

- **Keys have readers.** A key goes with every request to its host. So an answer fetched with a key may be turned into further requests only by reviewed adapter code, never by anything a project or a server's reply carries. A GitHub key goes to `api.github.com` alone, never to github.com where release files are.
- **Listings are bounded.** `Pages` refuses a page named twice, more pages than `most_files` needs, and 100 pages in a row with nothing new. The `most_files` setting caps a listing (at least 100,000, more with more memory; [environment](../user/reference/environment.md) has the rule), and the error names the setting. Each listed file costs about 2 KiB of memory (`PER_FILE`), which is why there's a cap at all.
- **Names are checked before placing.** A name like `../x`, `C:x`, `CON` or one with a control character is refused or listed as written for `plan` to refuse. It's never silently changed.
- **Digests are read as the site means them.** DANDI's `dandi-etag` is S3's multipart tag, not an MD5, so only its SHA-256 is checked. A size that is negative, fractional or past `u64` is refused.
- **An accession can name reads, not bytes.** ENA's FASTQ, a run's submitted files and its SRA file differ. A reference lists one kind, so a lock never presents one as a mirror of another.

`src/source/conformance.rs` runs every adapter through all of these, on recorded answers as they were and made hostile one at a time. It's the page's contract in executable form; read its property names as a list.

## Adding an adapter

1. **Module and variant.** Add `src/source/<name>.rs` and a `Reference` variant in `source.rs`. Write parsing, `Display` and `resolve` in the adapter. Wire `Reference::parse` (the `<name>:` prefix, and the pasted-link shape if it has one) and the `resolve_direct` match. `figshare.rs` and `osf.rs` are the smallest to copy from, and an adapter with no account is the right first one.
2. **Descriptor.** Add an `Access` in `access.rs`, put it in `ALL`, and return it from `Reference::access`. If the site has an account, add its key shape to `src/account.rs` and `src/auth.rs`.
3. **Listing.** Page through `Pages`, pin the version if the site offers one, keep entries you can't fetch as `Unavailable` rather than dropping them, and return a `Listing`. `resolve_within` runs `check` on it, so the adapter doesn't.
4. **Errors.** Use existing kinds (`src/error.rs`). A refusal goes through `source::refused` or `Error::needs`, so the message names `fetchloom auth login`. A malformed reply uses `error::report_answer`, which points at the issue tracker, since only a newer fetchloom can read a service that changed.
5. **Tests.** Record answers under `tests/fixtures/sources/` and replay them with `Recorded` (`src/source/recorded.rs`). Add a row to `rows()` in `conformance.rs`. A CLI test runs the real binary, so point it at a local server with `FETCHLOOM_TEST_HOSTS`, which a debug build uses to answer for every host but this machine's own.
6. **Live test.** Add one `#[ignore]` test against a small public record, naming the host in the ignore reason. It runs weekly, apart from the required checks.
7. **Search.** If the site has a public catalog, add its query and mapping in `src/source/search.rs`.
8. **Wire the names.** Some lists are written out by hand, and the compiler can't see them all. If the site has a prefix, add it to the prefix list in `source.rs`, and add the variant to the `matches!` that decides whether a reference with its version left out still names the same record. If the site has an account, add it to the list `auth` accepts (`auth::NAMES`, and the same words in `src/cli/args.rs` and `src/cli/usage.rs`), its token variable to the list in `src/cli/help.rs`, and the variable to [environment](../user/reference/environment.md) and [auth](../user/commands/auth.md). If it answers 401 or 403 in a special way, see `refused_download`. A CLI test for the site goes in `tests/cli/repositories.rs`; if its DOIs route there, add a case to `src/source/doi/tests.rs`.
9. **Follow the failures.** Run `cargo test --locked --lib source::` and `cargo test --locked --test cli docs::` and fix what they name. Dryad is a worked example of the whole list: run `git grep -i dryad` to see every place it touches.
10. **Docs.** The user-facing list is [Sources](../user/reference/sources.md). Update it, the README's list and `skills/fetchloom/SKILL.md`.

Adapters live in the crate, not behind a plugin protocol. Version, checksum and paging rules sit beside their tests, and nothing a project carries is ever run as a source.

## Where next

[Network](network.md) covers the request side. [Security](security.md) covers keys and where they go. [Archives](archives.md) covers what happens to files named like archives. Users reach this from [Sources](../user/reference/sources.md).
