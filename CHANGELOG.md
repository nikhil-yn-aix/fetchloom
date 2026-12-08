# Changelog

## 0.1.1 (2026-12-09)

Fixes from testing the 0.1.0 release the way people install and use it.

- `sync` keeps your edit when you replace a placed file with one of the same size and time, as `cp -p` or `touch -r` leave it. 0.1.0 could put the original back without keeping your version.
- A shared cache on ext4, Lustre, GPFS or NFS gives links only to whoever downloaded a file; other members get copies. `sync`, `get` and `fetchloom cache` now say why, and the team guides say so plainly.
- `cache gc` names the folder that keeps it from reading a project, `cache.unshared` also shows on `fetchloom cache` and `status` with the folder's owner, and a user outside the cache's group is told they can't open it.
- A full disk names the cache's disk and says how to free what an unfinished download kept. An archive that needs more room than it had says how much more.
- With no network at all, a sync fails at once instead of asking web archives first.
- `audit --check` under `mirrors_only` says what it couldn't check once, with help that fits.
- Progress lines keep what was kept or what a file waits for and cut the name instead, show no time left until it is measured, say `Checking` while the cache may answer, and show `in N streams` when a download splits.
- A broken `data.toml` shows the line where it stops being TOML, with links masked.
- `search` says its `--limit` counts per site, and Hugging Face matches show their id as the title.
- The Debian package and the Python wheels no longer install `fl`, which could replace another program of that name. The one-line installers still make it when nothing else answers to `fl`.
- `install.sh` installs the manual page and shows download progress at a terminal.
- `cargo binstall fetchloom` installs the release's own program.
- The R helper's help suggests R calls, such as `fetchloom::path("iris")`.

## 0.1.0 (2026-12-08)

The first release. fetchloom puts the exact data a project needs onto any machine with one command.

- `fetchloom add` records a dataset in `data.toml` and pins its files by SHA-256 in `data.lock`, from a link, a DOI or a source such as Zenodo, Hugging Face, Kaggle or S3.
- `fetchloom sync` places the same bytes in `data/` on every machine from one shared cache, and never loses an edit you made to a placed file.
- `get` downloads one link without a project, and `search` finds datasets.
- Kaggle dataset files download as the zip Kaggle stores, about a third the bytes of a large text file, and are taken out and checked against the same pins. `data.lock` doesn't change.
- Installers for Linux, macOS and Windows, Python wheels, Debian packages and an apt repository. Release files carry a checksum and a build attestation, and the apt repository is signed.
