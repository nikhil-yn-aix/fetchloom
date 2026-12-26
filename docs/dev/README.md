# Developer guide

This page gets you from a fresh clone to a passing test and the full gate, then maps the repository so you can find the folder that owns what you want to change.

## Build

fetchloom is one Rust crate. `rust-toolchain.toml` pins the compiler, with rustfmt and clippy, and `rustup` installs it for you. You also need a C compiler and linker, because the compression and TLS crates build some C.

```sh
git clone https://github.com/nikhil-yn-aix/fetchloom.git
cd fetchloom
cargo build --locked
cargo run --locked -- --version
```

`--locked` keeps `Cargo.lock` as committed, so you build what CI builds. The first build is slow, since it compiles the dependencies.

To skip the setup, open the repository in a codespace or a dev container; `.devcontainer/` installs the compiler, `typos`, `ruff`, `uv`, ShellCheck, fish and GNU time.

## Run one test

Start with the smallest test that shows your change. A name that matches nothing runs zero tests and still passes, so check the count in the summary line.

```sh
cargo test --locked --lib threads::tests::archives_share_the_cap_between_readers_and_writers -- --exact
cargo test --locked --lib threads::
cargo test --locked --test cli caps::
```

The first runs one unit test. The second runs its whole module. The third runs one scenario file of the CLI suite, which drives the real binary against local servers; `cargo test --locked -- --ignored live_` runs the live service tests, which need the internet. Keep `live_`: `--ignored` alone also runs a test that rewrites fixtures. [Testing and releasing](testing-and-releasing.md#test-layout) explains the layers and how to choose.

For a bug, write a test that fails on the current code first, at the lowest layer that shows it. Then fix, rerun that test, then its module.

## The full gate

Before a pull request, or after a change that crosses modules, run the full gate:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo clippy --release --locked -- -D warnings
cargo test --locked
RUSTDOCFLAGS='-D warnings' cargo doc --locked --no-deps
RUSTDOCFLAGS='-D rustdoc::broken_intra_doc_links' cargo doc --locked --no-deps --document-private-items
python3 -m unittest discover -s python
python3 -m unittest discover -s bench
typos
```

The two Python test commands need Python 3.11 or later, because the tests use `tomllib` and `hashlib.file_digest`; CI uses 3.12 on Ubuntu 24.04. The Python package itself supports 3.10. `typos` is [typos-cli](https://github.com/crate-ci/typos), a spell checker for source; install it with `cargo install typos-cli --locked`. `.typos.toml` holds its word list. This is the one list of gate commands: [CONTRIBUTING.md](https://github.com/nikhil-yn-aix/fetchloom/blob/main/CONTRIBUTING.md) and [AGENTS.md](https://github.com/nikhil-yn-aix/fetchloom/blob/main/AGENTS.md) link here instead of copying it.

CI runs these checks too, plus what a laptop can't: Windows, macOS, extra filesystems and the installed packages. [Testing and releasing](testing-and-releasing.md#ci-lanes) lists the lanes. On Windows, the [WSL gate](testing-and-releasing.md#wsl-gate) runs the Linux half. To build the docs site, run `uv run --locked --project docs-site python python/build_site.py`; [uv](https://docs.astral.sh/uv/) is needed for that, not for the build and test gate. The [benchmark setup](https://github.com/nikhil-yn-aix/fetchloom/blob/main/bench/README.md#setup) uses it too, to provision the tools it measures.

## Repo map

### Top level

| Path | What it holds |
|---|---|
| `src/` | The crate. One module per job; the list is below. |
| `tests/` | `cli/` runs the binary against scripted servers; `fixtures/` holds recorded answers, archives and inputs for coverage, fuzzing and TLS; `support/` holds shared helpers. |
| `docs/` | These pages, the user guide and the manual page `man/fetchloom.1`. |
| `docs-site/` | The site's pinned toolchain, its theme and the home page's recorded run. `zensical.toml` configures the site. |
| `bench/` | The benchmark lab, `native.py` for comparing two builds on any filesystem, and the renderer of the results. |
| `python/` | The Python helper package `fetchloom/`, plus the scripts CI and releases use to build the site and check packages, each with its tests. |
| `r/` | The R helper package. |
| `skills/` | `fetchloom/SKILL.md`, the guide for coding agents. |
| `.github/` | Workflows, issue and pull request templates, the security policy and the scripts the workflows call. |
| `.devcontainer/` | The codespace and dev container: the Dockerfile and the settings VS Code reads. |
| `.config/` | Settings for cargo-deny (`deny.toml` holds the allowed licenses), cargo-about and nextest. |
| `.typos.toml`, `.clippy.toml`, `.gitattributes`, `.gitignore`, `.coderabbit.yaml` | Settings for typos, clippy, git and the CodeRabbit review app. |
| `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml` | The crate, its pinned dependencies, the release profile and the pinned compiler. |
| `build.rs` | Stamps the commit a build came from into `--version -v`. |
| `pyproject.toml` | Builds the Python wheels with maturin, which ships the executable inside them. |
| `action.yml`, `install.sh`, `install.ps1` | The GitHub Action, and the installers for Linux and macOS and for Windows. |
| `README.md`, `CONTRIBUTING.md`, `AGENTS.md`, `CHANGELOG.md`, `llms.txt`, `CITATION.cff`, `LICENSE` | The front door, the change loop, the rules a coding agent working on the repository needs, release notes, the index for language models, citation data and the Apache-2.0 license. |

### Modules in `src/`

Each module's `//!` comment is the detail; this is the one-line version. [Architecture](architecture.md) shows how they lean on each other.

| Module | Job |
|---|---|
| `lib`, `main` | `main` calls `lib::main`, which sets the crash message and runs `cli::run`. |
| `cli` | Reads arguments, runs a command, prints, returns the exit code. `sync/` holds the loop most commands share. |
| `project` | `data.toml`, `data.lock` and the `.fetchloom` folder of what was placed. |
| `plan` | Where every locked file lands, checked for clashes before anything is written. |
| `source` | Turns a name into a listing of files: one adapter per data site, plus links, lists and local folders. |
| `net` | Bounded HTTP, retries, resume, splitting, and rules about where a request may go and which credentials go with it. |
| `cache` | The content-addressed store: one read-only file per SHA-256, partial downloads, claims, publishing and gc. |
| `place` | Puts cached files into a project by reflink, else hardlink, else copy. |
| `volume` | Every open, rename and flush on a disk, never through a link and never over an existing name. |
| `archive` | Unpacks zip, tar and 7z member by member into the cache and refuses the whole archive if anything is unsafe. |
| `mirror` | Folder, web and S3 mirrors that hold pinned files by SHA-256. Never trusted: the cache keeps only what matches. |
| `reuse` | Read-only look at files other tools keep, such as Hugging Face's cache and kagglehub's. |
| `auth` | Accounts at the data sites: which key each takes, where it lives and how to check it. |
| `account` | An account at one source, or a login for one host: what a refusal names and a key belongs to. |
| `settings` | Every setting, read once at the start, with where each value came from. |
| `machine` | What the machine gives a run: processors, memory, open files, programs on `PATH`, the environment. |
| `threads` | The optional ceiling on local worker groups. |
| `space` | Free space on the download disk, and the largest file it can hold. |
| `output` | What gets printed: stdout carries the answer and stderr the story. |
| `error` | Failures as stable kinds with exit codes, for people and scripts. |
| `shown` | Links as messages show them, with secrets masked. |
| `suggested` | The commands that hints and `next:` lines name, and `shell_word` quoting. |
| `units` | One way to write sizes, rates, durations, counts, lists, paths and times. |
| `work` | Counts of the work a run did, for tests, `-v` and `--json`. |
| `stop` | Clean stopping: the first Ctrl-C, SIGTERM, or on Windows Ctrl-Break or a closing console window asks every task to wind down and keep what it has. |
| `digest` | SHA-256, MD5 and git blob ids. |
| `glob` | The patterns behind `select` and `exclude`. |
| `name` | File and folder names that Windows and Linux can both store. |
| `xml` | A small XML reader for S3, Azure and arXiv answers, built to refuse entity tricks. |
| `manual` | Test-only: renders the manual page from the command line's definition. |
| `test_support` | Test-only: helpers that unit tests of many modules share. |

## Where next

[Architecture](architecture.md) follows one sync through these modules. [Testing and releasing](testing-and-releasing.md) covers the test layers, CI and the release flow. [Style](style.md) covers code, comments, output and commits. [Decisions](decisions.md) records why things are the way they are.
