# fetchloom

[![ci](https://github.com/nikhil-yn-aix/fetchloom/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/nikhil-yn-aix/fetchloom/actions/workflows/ci.yml?query=branch%3Amain) [![license](https://img.shields.io/badge/license-Apache--2.0-blue)](https://github.com/nikhil-yn-aix/fetchloom/blob/main/LICENSE)

fetchloom is uv for research data. Put plainly, it keeps a receipt of exactly which data files your project used, and puts those same files in place on every machine that clones it.

`data.toml` lists the datasets you want. `data.lock` is the receipt: what fetchloom found when it looked, and for every file its size and a checksum. Once downloaded, that is its SHA-256, a fingerprint of the file's bytes. (If you know a lockfile for Python packages, this is that, for datasets.) One shared cache keeps each file once, however many projects use it. It was built for home connections too: a download that dies at 90% picks up where it stopped.

## An example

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

Commit `data.toml`, `data.lock` and `data.lock.d` when it exists (see [Teams](https://nikhil-yn-aix.github.io/fetchloom/user/guides/teams/)), and leave `data/` out; fetchloom writes a `.gitignore` for it. A teammate who clones the project runs `fetchloom sync` and gets the same bytes, checked against the lock. Code asks for a path instead of hardcoding one: `fetchloom path iris` prints it, and so does `fetchloom.path("iris")` from Python.

fetchloom reads links and DOIs; Hugging Face, Kaggle, Zenodo, figshare, Dataverse, Dryad, Mendeley Data and OSF; ENA, GEO, DANDI and OpenNeuro; arXiv and Semantic Scholar; GitHub and GitLab releases; Google Drive and Dropbox; and S3, Google Cloud Storage and Azure Blob Storage. `fetchloom get <link>` downloads once, with no project. [Sources](https://nikhil-yn-aix.github.io/fetchloom/user/reference/sources/) shows how to write each.

## Install

On Linux and macOS:

```sh
curl -LsSf https://github.com/nikhil-yn-aix/fetchloom/releases/latest/download/install.sh | sh
```

On Windows, in PowerShell:

```powershell
powershell -ExecutionPolicy ByPass -c "irm https://github.com/nikhil-yn-aix/fetchloom/releases/latest/download/install.ps1 | iex"
```

The installers check the download against the release's `SHA256SUMS`, add the program's folder to your `PATH`, and make `fl`, a short name for `fetchloom`, unless another program already uses it. `FETCHLOOM_NO_MODIFY_PATH=1` keeps them out of your shell profiles.

Python 3.10 or later can use `pip install fetchloom`, which adds the Python helper. With Rust installed, `cargo install --locked --git https://github.com/nikhil-yn-aix/fetchloom` builds it from source. Check it with `fetchloom --version`. The [install page](https://nikhil-yn-aix.github.io/fetchloom/user/start/install/) covers each system and how to uninstall.

## Docs

| You want to | Read |
|---|---|
| Install it and make a first project | [Install](https://nikhil-yn-aix.github.io/fetchloom/user/start/install/), [First project](https://nikhil-yn-aix.github.io/fetchloom/user/start/first-project/) |
| Know why `data.toml`, `data.lock` and sync are separate | [How it works](https://nikhil-yn-aix.github.io/fetchloom/user/concepts/how-it-works/) |
| See the ways people use it | [Workflows](https://nikhil-yn-aix.github.io/fetchloom/user/workflows/) |
| Do one task: teams, clusters, a bad connection, CI | [User guide](https://nikhil-yn-aix.github.io/fetchloom/user/) |
| Look up a command, a setting, an exit code or a JSON field | [Commands](https://nikhil-yn-aix.github.io/fetchloom/user/commands/), [Reference](https://nikhil-yn-aix.github.io/fetchloom/user/reference/) |
| Fix an error | [Troubleshooting](https://nikhil-yn-aix.github.io/fetchloom/user/troubleshooting/) |
| Know what 0.x promises | [Stability](https://nikhil-yn-aix.github.io/fetchloom/user/stability/) |
| Change the code | [Developer guide](https://nikhil-yn-aix.github.io/fetchloom/dev/), [CONTRIBUTING.md](https://github.com/nikhil-yn-aix/fetchloom/blob/main/CONTRIBUTING.md) |
| See what changed in a release | [CHANGELOG.md](https://github.com/nikhil-yn-aix/fetchloom/blob/main/CHANGELOG.md) |
| Cite it | [CITATION.cff](https://github.com/nikhil-yn-aix/fetchloom/blob/main/CITATION.cff) |

`fetchloom --help` lists every command. Coding agents can start from [llms.txt](https://nikhil-yn-aix.github.io/fetchloom/llms.txt).

## License

Apache-2.0. See [LICENSE](https://github.com/nikhil-yn-aix/fetchloom/blob/main/LICENSE).
