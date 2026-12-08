# Testing and releasing

This page covers the test layout, how to run the narrowest test, what each CI lane checks, how to reproduce other filesystems, the live tests, and how a release goes from a tag to a package.

## Test layout

| Where | What it checks | Run with |
|---|---|---|
| Inline tests in `src/` | Parsers, hashes, paths, limits, rendering, storage | `cargo test --locked --lib` |
| Source tests with recorded answers (`tests/fixtures/sources/`) | Each adapter's parsing, through `Recorded` | `cargo test --locked --lib source::` |
| Archive tests with sample archives (`tests/fixtures/archives/`) | Decoding, damaged input, unsafe entries | `cargo test --locked --lib archive::` |
| `tests/cli/` | The real binary against scripted local servers | `cargo test --locked --test cli` |
| `tests/cli/snapshots/` | Human output and chosen JSON, with insta | the owning CLI module |
| `python/test_*.py`, `bench/test_*.py` | The Python helper, release and site scripts, the benchmark harness | `python3 -m unittest discover -s python` (and `-s bench`) |
| Fuzz properties (bolero) | Parsers never panic | `cargo test --locked --lib fuzz_` |

Put a test at the lowest layer that shows the behavior. Use a CLI scenario when the exit status, files left on disk or recovery across commands is part of the contract. Tests never call `env::set_var`: they read settings once into a field the test sets, or set a variable on the child `Command`, because a variable set in one test leaks into the tests that run beside it. They assert decisions on fixed inputs and *work counters* (requests, downloads, copies), never wall-clock time, so a slow runner can't fail one.

### The narrowest test

[The developer guide](README.md#run-one-test) shows the commands. A filter that matches nothing runs zero tests and passes, so check the count.

### Debug-only hooks

Debug builds read `FETCHLOOM_TEST_*` variables so a CLI test can stand a local server in for a host (`FETCHLOOM_TEST_HOSTS`), shrink splitting (`FETCHLOOM_TEST_SPLIT`) or hold a run at a moment that passes too fast to catch (`FETCHLOOM_TEST_HOLD_*`). A release build never reads one. `tests/cli/support/` holds the sandbox: private home, cache and work folders, no inherited settings.

### Snapshots and the manual page

Run the owning test first and read the diff, then `cargo insta review` ([cargo-insta](https://insta.rs/docs/cli/), installed with `cargo install cargo-insta --locked`). Never accept a changed snapshot just to make a test pass. The manual page `docs/man/fetchloom.1` is rendered from the command line's definition and compared by a test. After changing options or a one-line summary, write it again with `FETCHLOOM_TEST_WRITE_MANUAL=1 cargo test --locked --lib manual`.

## The full gate

[The developer guide](README.md#the-full-gate) lists the commands. CI adds what a laptop can't: installed-artifact journeys, Windows, macOS, extra filesystems, cargo-deny, ruff, zizmor and cargo-machete.

## CI lanes

`.github/workflows/ci.yml` runs on pushes to main, pull requests, merge groups and manual dispatch. The one required check is `ci`. It needs every job below to succeed, and a skipped job counts as a failure, with two exceptions: jobs skipped after `verified` finds a pull-request run of `ci` that already passed on the same commit (so main doesn't repeat it), and `artifacts`, `action` and `r` when the run's scope is `tests`.

| Lane | What it runs |
|---|---|
| `quality` | rustfmt, cargo-deny, zizmor, cargo-machete, typos, ruff, ShellCheck, PSScriptAnalyzer, `python3 -m unittest discover -s bench` |
| `clippy` | The two clippy commands of the [gate](README.md#the-full-gate), on Linux and Windows (release only on Linux) |
| `test` | The suite through [cargo-nextest](https://nexte.st) on four systems, with rustdoc and the Python tests |
| `windows` | The same on Windows x86_64 (NTFS) |
| `macos-fs`, `windows-fs` | The disk-touching tests again on HFS+ and exFAT (macOS), ReFS, exFAT and FAT32 (Windows) |
| `snapshots` | Every committed snapshot is used and none is pending |
| `docs` | Builds the site with `python/build_site.py`, then checks it and its links |
| `artifacts` | Builds the six packaged targets and runs the installed-artifact journeys |
| `action`, `r` | `action.yml` on three systems; `R CMD check` for `r/` |

[cargo-nextest](https://nexte.st) is a test runner; `cargo test` runs the same tests. The `test` lane covers Ubuntu x86_64 and arm64, Windows arm64 and macOS arm64. macOS Intel has no test lane: `artifacts` builds it and runs the installed-artifact journeys on an Intel runner. The `test` lane runs a failing test once more and still reports a pass-on-retry as failed (`flaky-result = "fail"`). A test that runs for six 30-second periods is killed (`slow-timeout` in `.config/nextest.toml`): a hang guard, not a speed assertion. `python/ci_tests.py` proves nextest ran exactly the tests Cargo lists. The weekly lanes (`deep.yml` on Tuesdays: coverage, fuzzing, links, workflow audits, mutation tests; `live.yml` on Mondays) are outside the required result.

## Filesystems

Every native runner runs the full suite on its default disk. Extra filesystems rerun the disk-touching tests: btrfs, XFS, FAT and an ext4 folder that ignores case on Linux; HFS+ and exFAT on macOS; ReFS, exFAT and FAT32 on Windows. A test that needs what a machine lacks prints `skipped: <reason>`. If `FETCHLOOM_TEST_REQUIRE` names that capability (`hardlinks`, `reflinks`, `aliases`), the test fails instead. Each CI runner lists what it has, so a skip can't hide a regression.

## Reproducing CI at home

Two recipes: the Linux half of the gate from Windows, and an XFS image that gives the placement tests reflinks.

## WSL gate

To run the Linux half of the gate from Windows, use a Linux clone whose `origin` is your Windows repository's local path, so you test without a push:

```sh
git -C ~/fetchloom fetch origin main
git -C ~/fetchloom worktree add --detach ~/fetchloom-gate origin/main
cd ~/fetchloom-gate
export CARGO_TARGET_DIR="$HOME/fetchloom-target"
```

Then run the [full gate](README.md#the-full-gate) there. Keep build output on the Linux filesystem, and remove the worktree afterwards.

## XFS loop mount

ext4 doesn't exercise reflinks. With `xfsprogs` installed, an image gives the placement tests an XFS destination. The mount needs root; run cargo as yourself, and keep the scratch folder outside any git repository.

```sh
scratch="$HOME/fetchloom-xfs-$$"
mkdir "$scratch" "$scratch/xfs"
truncate -s 4G "$scratch/xfs.img"
mkfs.xfs -q "$scratch/xfs.img"
sudo mount -o loop "$scratch/xfs.img" "$scratch/xfs"
sudo chown "$(id -u):$(id -g)" "$scratch/xfs"
TMPDIR="$scratch/xfs" cargo test --locked --test cli placing::
sudo umount "$scratch/xfs"
rm "$scratch/xfs.img"
rmdir "$scratch/xfs" "$scratch"
```

Unmount even if tests fail.

## Live tests

Tests marked `#[ignore]` talk to real services. Each is named `live_` and states its hosts in its ignore reason. A changed upstream record can fail one. Keep the `live_` filter: another ignored test writes fixtures into the repository.

```sh
cargo test --locked -- --list --ignored live_
cargo test --locked --lib source::invenio::tests::live_zenodo -- --ignored --exact
```

Most use no credentials; the few that do skip and say so without them. `live.yml` runs them weekly on Linux, Windows and macOS. A failure is classified as service, configuration or product, never retried until green.

## Releasing

`Cargo.toml` owns the version, and two files carry a copy by hand: `r/DESCRIPTION` and `CITATION.cff`. A tag `vX.Y.Z` starts `.github/workflows/release.yml`, which rejects a tag that disagrees with Cargo.

1. **Prepare.** Set the Cargo version and refresh `Cargo.lock`, then set the same version in `r/DESCRIPTION` and `CITATION.cff`. Update the install text and CHANGELOG in the same commit, since PyPI and crates.io freeze README.md as each version's description. Wait for `ci` on that commit.
2. **Tag.** `git tag vX.Y.Z && git push origin vX.Y.Z`, with the version `Cargo.toml` holds.
3. **Build.** The reusable `artifacts.yml` builds six targets (Linux, Windows and macOS, on x86_64 and arm64), runs the installed-artifact journeys, and checks linkage. Then `attest` writes `SHA256SUMS` and a build-provenance attestation. `release` creates a **draft** GitHub release with every file.
4. **Check the draft.** Download every file, check the sums, and check that `release.yml` built each from the tag on a GitHub-hosted runner:

    ```sh
    version=0.1.0
    gh release download "v$version" --repo nikhil-yn-aix/fetchloom --dir check
    (cd check && sha256sum --check SHA256SUMS)
    for file in check/*; do
        [ "$file" = check/SHA256SUMS ] && continue
        gh attestation verify "$file" --repo nikhil-yn-aix/fetchloom --source-ref refs/tags/v$version \
            --signer-workflow nikhil-yn-aix/fetchloom/.github/workflows/release.yml --deny-self-hosted-runners ||
            echo "not verified: $file"
    done
    ```

    Every file but `SHA256SUMS` must verify. It has no attestation of its own, since the attestation names each file it lists.
5. **Publish the draft.** Installers' `latest` URLs begin serving it. `publish.yml` and `pages.yml` start.
6. **Verify.** In a clean environment, install with `pip install fetchloom==X.Y.Z`, `cargo install fetchloom`, and both installers, and run `--version`.
7. **Winget.** Submit the Windows zips with `wingetcreate`.

To rehearse without a tag, dispatch `release.yml` against a branch. Only the read-only artifact workflow runs.

### Why the checks are shaped this way

Checksums come from the same release as the archive, so they show a download arrived whole, not who built it: whoever can replace an archive can replace `SHA256SUMS` too. The attestation is the stronger check. A bare `--repo` would accept an attestation any workflow of the repository made from any ref, so every instruction names the release workflow and the tag. A user who wants to check one archive before unpacking downloads it with `gh release download --pattern` and runs `gh attestation verify` on it with the same four flags. gh fetches the attestation only once it's logged in, with `gh auth login` or a `GH_TOKEN`. The header of `install.sh` has the full command.

### Publishing

Nothing reaches a package index until someone has looked at the draft. `publish.yml` runs when the draft is published. `pypi` uses a trusted publisher, after `python/check_release.py` checks the wheels against `SHA256SUMS` and their attestations. `crates` keeps the registry token in an environment that deploys only from release tags and waits for the owner's approval, and runs `cargo publish --locked --no-verify`, so no build script runs with the token. `pages.yml` alone deploys the site and the signed apt repository, and its signing key sits in a job that checks out no repository file.

### Artifacts

Six archives, two Debian packages, six wheels, a CycloneDX SBOM, the two installers and `SHA256SUMS`. Archives are packed so equal inputs give equal bytes: file times come from the tag commit and entries are sorted with owners zeroed. Each carries `THIRD-PARTY-LICENSES`, made with cargo-about. Each wheel holds the executable and the Python helper, and adds no other command, so neither it nor the `.deb` makes `fl`. The macOS and Windows binaries aren't signed or notarized.

## Where next

[Architecture](architecture.md) shows what the tests exercise. [Style](style.md) covers commits and the pull request. [Decisions](decisions.md) explains why releases are drafts first.
