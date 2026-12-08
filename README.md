<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://nikhil-yn-aix.github.io/fetchloom/assets/images/pin-slate.svg">
    <img src="https://nikhil-yn-aix.github.io/fetchloom/assets/images/pin-default.svg" alt="" width="80">
  </picture>
</p>

<h1 align="center">fetchloom</h1>

<p align="center"><strong>Exact research data for every project, on every machine.</strong></p>

<p align="center">
  <a href="https://github.com/nikhil-yn-aix/fetchloom/actions/workflows/ci.yml?query=branch%3Amain"><img src="https://github.com/nikhil-yn-aix/fetchloom/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://nikhil-yn-aix.github.io/fetchloom/"><img src="https://img.shields.io/badge/docs-read-296a42" alt="Docs"></a>
  <a href="https://github.com/nikhil-yn-aix/fetchloom/blob/main/LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue" alt="License: Apache-2.0"></a>
</p>

<p align="center">
  <a href="https://nikhil-yn-aix.github.io/fetchloom/user/start/first-project/">Get started</a> ·
  <a href="https://nikhil-yn-aix.github.io/fetchloom/user/workflows/">Workflows</a> ·
  <a href="https://nikhil-yn-aix.github.io/fetchloom/">Docs</a> ·
  <a href="https://github.com/nikhil-yn-aix/fetchloom/blob/main/CHANGELOG.md">Changelog</a>
</p>

> [!NOTE]
> The first release, 0.1.0, is coming soon. Until it's out, build fetchloom from source with `cargo install --locked --git https://github.com/nikhil-yn-aix/fetchloom`.

fetchloom keeps a project's research data exact. A paper says "data from Zenodo", a script downloads a link that later moves, and a teammate quietly ends up with different files. fetchloom records exactly which files your project uses and puts those same bytes in place on every laptop, cluster and CI runner that clones it. Think of it as a lockfile for data, as `requirements.txt` or `package-lock.json` is for code.

It's for researchers, labs and machine learning teams who need their results to rest on the same data everywhere.

## Why fetchloom

- **The same bytes everywhere.** `data.lock` pins every file by size and SHA-256. A clone runs `fetchloom sync` and gets exactly those files, checked as they arrive.
- **Find data by name.** `fetchloom add iris` searches Hugging Face, Kaggle, Zenodo, GEO and OpenNeuro, and lets you pick the right one. `fetchloom search` lists matches with their size and downloads. Scripts name the exact id, so nothing is ever picked for them.
- **Every data site, one tool.** Hugging Face, Kaggle, Zenodo, figshare, Dataverse, Dryad, OSF, GEO, ENA, DANDI, OpenNeuro, GitHub, S3, Google Cloud Storage, Azure, Google Drive, plain links and DOIs. [All sources](https://nikhil-yn-aix.github.io/fetchloom/user/reference/sources/)
- **Each file stored once.** One shared cache holds every file, and projects get them by reflink or hardlink, so ten projects using a dataset cost one copy.
- **Built for slow and flaky internet.** A download that dies at 90% picks up where it stopped. Mirrors and offline mode keep work going when a site is slow or gone.
- **Ready for scripts and agents.** `--json` output, stable exit codes, Python and R helpers, a GitHub Action and an agent skill.
- **One small program.** A single binary for Linux, macOS and Windows, with nothing else to install.

## Quick start

```text
$ mkdir iris-study
$ cd iris-study
$ fetchloom add https://huggingface.co/datasets/scikit-learn/iris
   Resolved hf:datasets/scikit-learn/iris@0bda0ce · 3 of 4 files · 16.6 KiB · license cc0-1.0
 Downloaded 3 files · 16.6 KiB in 82 ms
    Started a project in ~/iris-study
      Added iris, its files are in data/iris
  hint: scripts can find it with `fetchloom path iris`
```

Commit `data.toml` and `data.lock` (and `data.lock.d` when it exists). Leave `data/` out; fetchloom writes its `.gitignore`. A teammate who clones the project runs `fetchloom sync` and gets the same bytes. Code asks for the folder instead of hardcoding it: `fetchloom path iris`, or `fetchloom.path("iris")` in Python.

Don't know the exact link? Give words instead. At a terminal they open a picker; here the first match is chosen:

```text
$ fetchloom add iris
  Searching hugging face, kaggle, zenodo, GEO and openneuro for "iris"
  which one?  ↑↓ move · 1-9 or enter choose · q cancel
  ›  1 kaggle:uciml/iris                    Iris Species      3.6 KiB  973k downloads
     2 hf:datasets/scikit-learn/iris                         18.1 KiB   19k downloads
     3 hf:datasets/Carraskito/IRIS                           71.6 GiB    7k downloads
     …
      Chose kaggle:uciml/iris
   Resolved kaggle:uciml/iris@2 · Iris Species · 2 files · 15.0 KiB · license CC0: Public Domain
 Downloaded 2 files · 15.0 KiB in 235 ms
      Added iris-species, its files are in data/iris-species
```

Scripts get no picker. They name the exact id, such as `kaggle:uciml/iris`, which `fetchloom search iris` lists.

## Install

```sh
# Linux and macOS
curl -LsSf https://github.com/nikhil-yn-aix/fetchloom/releases/latest/download/install.sh | sh
```

```powershell
# Windows
powershell -ExecutionPolicy ByPass -c "irm https://github.com/nikhil-yn-aix/fetchloom/releases/latest/download/install.ps1 | iex"
```

Or `pip install fetchloom`, which adds the Python helper, or `cargo install --locked fetchloom`. The installers check every download against the release's checksums and also add `fl` as a short name. [Install](https://nikhil-yn-aix.github.io/fetchloom/user/start/install/) covers each system and how to uninstall.

## Learn more

- **[First project](https://nikhil-yn-aix.github.io/fetchloom/user/start/first-project/)**: add a dataset, use it from code, get it back after deleting it
- **[How it works](https://nikhil-yn-aix.github.io/fetchloom/user/concepts/how-it-works/)**: why `data.toml`, `data.lock` and the cache are separate
- **[Workflows](https://nikhil-yn-aix.github.io/fetchloom/user/workflows/)**: complete paths for papers, labs, clusters, CI, machine learning and more
- **[Commands](https://nikhil-yn-aix.github.io/fetchloom/user/commands/) and [reference](https://nikhil-yn-aix.github.io/fetchloom/user/reference/)**: every command, setting, exit code and JSON field
- **[Speed](https://nikhil-yn-aix.github.io/fetchloom/user/speed/)**: what the benchmark measured, where fetchloom is faster and where it isn't
- **[Troubleshooting](https://nikhil-yn-aix.github.io/fetchloom/user/troubleshooting/)**: the errors people meet, each with its fix
- **[Developer guide](https://nikhil-yn-aix.github.io/fetchloom/dev/)**: build, test and find your way around the code

## Contributing and citing

Contributions are welcome: [CONTRIBUTING.md](https://github.com/nikhil-yn-aix/fetchloom/blob/main/CONTRIBUTING.md) has the loop. To report a security issue, see [SECURITY.md](https://github.com/nikhil-yn-aix/fetchloom/blob/main/.github/SECURITY.md). If fetchloom helps your research, cite it with [CITATION.cff](https://github.com/nikhil-yn-aix/fetchloom/blob/main/CITATION.cff).

<p align="center"><sub>Apache-2.0 · Made by Nikhil Y N</sub></p>
