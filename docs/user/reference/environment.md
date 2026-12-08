# Environment

This page lists every setting, every `FETCHLOOM_` variable, and the proxy and credential variables fetchloom reads, and says which one wins.

`fetchloom settings` shows each setting's value and where it came from. `fetchloom help environment` prints a shorter version of this page in the terminal.

## Which value wins

For each setting, fetchloom takes the first of these that holds a value:

1. A command-line option, where one exists. `--mirror` folders come before the `mirrors` setting's.
2. The `FETCHLOOM_` variable. An empty variable counts as unset, except for the settings marked "empty clears" below.
3. The settings file.
4. The `resources` level, for the values it sets.
5. A size worked out from this machine, such as memory.
6. fetchloom's default.

`--offline` and `FETCHLOOM_OFFLINE` each turn offline mode on. `--no-config` and `FETCHLOOM_NO_CONFIG` each skip the settings file.

A true-or-false value takes `true` or `1`, and `false` or `0`, in any letter case. Anything else is a `usage` error for the switches that change what a run does, such as `FETCHLOOM_OFFLINE`, `FETCHLOOM_SPLIT` and `FETCHLOOM_KEYRING`, since a run meant to be offline must never go online by accident. The display switches, `FETCHLOOM_ACCESSIBLE` and `FETCHLOOM_NO_HINTS`, read anything else as off.

## Settings

Each setting can live in the settings file, as `jobs = 16`, or in its variable. Lists are written as arrays in the file and separated by commas in a variable. `fetchloom settings set <key> <value>` writes the file for you.

| Setting | Variable | Takes | Default |
|---|---|---|---|
| `cache` | `FETCHLOOM_CACHE` | A folder | The system's cache folder |
| `resources` | `FETCHLOOM_RESOURCES` | `lean`, `default` or `max` | `default` |
| `jobs` | `FETCHLOOM_JOBS` | 1 to 256 files at once | 8 |
| `host_jobs` | `FETCHLOOM_HOST_JOBS` | 1 to 256 files at once to one site | 4 |
| `retries` | `FETCHLOOM_RETRIES` | 0 to 20 more tries | 4 |
| `timeout` | `FETCHLOOM_TIMEOUT` | `30s`, `2min`, up to `1h` | 30 s |
| `ask_above` | `FETCHLOOM_ASK_ABOVE` | A size, such as `20G` | 10 GiB |
| `memory` | `FETCHLOOM_MEMORY` | A size, such as `512M` | A quarter of free memory, from 256 MiB to 4 GiB |
| `most_files` | `FETCHLOOM_MOST_FILES` | 1 to 1,000,000,000 | 1 per 2 KiB of `memory`, at least 100,000 |
| `archive_files` | `FETCHLOOM_ARCHIVE_FILES` | Entries one archive may unpack to | 10,000,000 |
| `archive_size` | `FETCHLOOM_ARCHIVE_SIZE` | Bytes one archive may unpack to | 16 TiB |
| `archive_ratio` | `FETCHLOOM_ARCHIVE_RATIO` | Times an archive's size it may unpack to | 1,000 |
| `allowed_origins` | `FETCHLOOM_ALLOWED_ORIGINS` | Servers on your network, as `http://lab.local:8080` | None; empty clears |
| `s3_buckets` | `FETCHLOOM_S3_BUCKETS` | Buckets your AWS keys may sign for, as `s3://lab-data` | None; empty clears |
| `gcs_buckets` | `FETCHLOOM_GCS_BUCKETS` | Buckets, as `gs://lab-data` | None; empty clears |
| `azure_containers` | `FETCHLOOM_AZURE_CONTAINERS` | Containers, as `azure:lab/raw` | None; empty clears |
| `drive_folders` | `FETCHLOOM_DRIVE_FOLDERS` | Google Drive ids or sharing links | None; empty clears |
| `mirrors` | `FETCHLOOM_MIRRORS` | Folders, web addresses or `s3://bucket/prefix` | None; empty clears |
| `mirrors_only` | `FETCHLOOM_MIRRORS_ONLY` | true or false: ask mirrors alone | false; empty clears |
| `reuse` | `FETCHLOOM_REUSE` | Folders searched for pinned files before any mirror | The Hugging Face and kagglehub caches; empty means none |
| `data_links` | `FETCHLOOM_DATA_LINKS` | Folders a data folder may be a link into | None; empty clears |
| `web_archives` | `FETCHLOOM_WEB_ARCHIVES` | `false` stops asking Software Heritage and the Wayback Machine for a pinned file whose site is gone | true |
| `push_to` | `FETCHLOOM_PUSH_TO` | The folder or bucket `push` copies into | None; empty clears |
| `cache_budget` | `FETCHLOOM_CACHE_BUDGET` | A size, such as `200G`. A sync that would pass it asks first | No limit |
| `rate` | `FETCHLOOM_RATE` | Download speed cap in bytes a second, such as `2.5M` | No limit |

The `resources` level sets four values unless you set them by name. `lean` uses 2 jobs, 2 jobs to one site, at most 2 local workers and at most 128 MiB of buffers. `max` uses 32 jobs and 16 to one site.

## Variables with no setting

| Variable | What it does |
|---|---|
| `FETCHLOOM_OFFLINE` | `true` works offline, as `--offline` does |
| `FETCHLOOM_NO_CONFIG` | `true` leaves the settings file unread, as `--no-config` does |
| `FETCHLOOM_SETTINGS` | The settings file to read, instead of `settings.toml` in fetchloom's folder. A missing file is a `usage` error |
| `FETCHLOOM_THREADS` | A cap on local worker threads, 1 to 256 |
| `FETCHLOOM_SPLIT` | `false` never splits a download into parts, `true` splits one of 64 MiB or more from the start. Unset splits one that proves slow |
| `FETCHLOOM_ACCESSIBLE` | `true` asks on plain lines, takes a choice by its number and draws no live progress, for screen readers |
| `FETCHLOOM_KEYRING` | `false` keeps keys out of the system's credential store |
| `FETCHLOOM_NO_HINTS` | `true` leaves out the `hint:` and `next:` lines |
| `FETCHLOOM_COLORS` | Other colors, as `done=blue:accent=#d787ff` |
| `FETCHLOOM_LOG` | A log filter such as `fetchloom=debug`, as `-vv` uses |
| `FETCHLOOM_TRACE` | A file to write a timeline of the run to, for profiling |

The settings file is `settings.toml` in `~/.config/fetchloom` on Linux (or under `XDG_CONFIG_HOME`), `~/Library/Application Support/fetchloom` on macOS and `%APPDATA%\fetchloom` on Windows. It can hold the settings above and no other key.

## Proxy and network

| Variable | What it does |
|---|---|
| `HTTPS_PROXY`, `HTTP_PROXY` | The proxy for https links and for http links, as `http://proxy.lab:8080`. Lowercase names work too |
| `ALL_PROXY` | The proxy for both, when those two are unset |
| `NO_PROXY` | Hosts reached without the proxy, separated by commas |
| `HF_ENDPOINT` | A mirror of huggingface.co, as `https://hf-mirror.com`, that every Hugging Face request goes to. Your Hugging Face token never goes there |
| `SSL_CERT_FILE`, `SSL_CERT_DIR` | On Linux, certificates to trust instead of the system's |

A host name this machine can't look up goes to the proxy, unless it looks like a private network's. List such a server in `allowed_origins`.

## Credentials

Keys are read as each data site's own tools read them. A variable wins over a key that `fetchloom auth login` saved. [Auth](../commands/auth.md) says where saved keys live.

| Account | Variables |
|---|---|
| Hugging Face | `HF_TOKEN`, `HF_TOKEN_PATH`, `HF_HOME`; else the token file `hf` saved |
| Kaggle | `KAGGLE_API_TOKEN`, `KAGGLE_USERNAME`, `KAGGLE_KEY`, `KAGGLE_CONFIG_DIR`; else `kaggle.json` |
| Zenodo, Figshare, OSF, Dryad | `ZENODO_TOKEN`, `FIGSHARE_TOKEN`, `OSF_TOKEN`, `DRYAD_TOKEN` |
| GitHub, GitLab | `GH_TOKEN`, `GITHUB_TOKEN`, `GITLAB_TOKEN` |
| Semantic Scholar | `S2_API_KEY` |
| Dataverse | `DATAVERSE_API_TOKEN`, for the installation `DATAVERSE_URL` names |
| Other websites | `NETRC`, the netrc file, instead of `~/.netrc` |
| S3 buckets and mirrors | The `AWS_*` variables [listed below](#aws-and-azure-variables) |
| Google Cloud Storage and Drive | `GOOGLE_APPLICATION_CREDENTIALS`, `CLOUDSDK_CONFIG`: the key file, else the login `gcloud auth application-default login` saved |
| Azure | The `AZURE_*` variables [listed below](#aws-and-azure-variables) |

### AWS and Azure variables

- **AWS:** `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN`, `AWS_PROFILE`, `AWS_DEFAULT_PROFILE`, `AWS_CONFIG_FILE`, `AWS_SHARED_CREDENTIALS_FILE`, `AWS_REGION`, `AWS_DEFAULT_REGION`, `AWS_ENDPOINT_URL`, `AWS_ENDPOINT_URL_S3` and `AWS_IGNORE_CONFIGURED_ENDPOINT_URLS`. With an endpoint set, `s3://bucket/prefix` is at that service.
- **Azure:** `AZURE_STORAGE_SAS_TOKEN`, `AZURE_STORAGE_KEY`, `AZURE_STORAGE_ACCOUNT`, `AZURE_TOKEN_CREDENTIALS`, `AZURE_CLIENT_ID` and `AZURE_CONFIG_DIR`. fetchloom uses a SAS first, then the key, then the `az` login or a managed identity.

fetchloom doesn't sign in with `AZURE_CLIENT_SECRET`, `AZURE_CLIENT_CERTIFICATE_PATH` or `AZURE_FEDERATED_TOKEN_FILE`. With `AZURE_TOKEN_CREDENTIALS=prod`, one of them set stops the command, since Azure's libraries would sign in with it first.

Drive needs a Google login made through an OAuth client of your own. [Private cloud storage](../guides/private-cloud-storage.md#private-google-drive-files) walks through it, and [S3 buckets](../guides/private-cloud-storage.md#private-s3-buckets) shows the bucket setup.

## Terminal and system

| Variable | What it does |
|---|---|
| `NO_COLOR`, `CLICOLOR`, `CLICOLOR_FORCE`, `TERM=dumb` | Color, as most tools read them |
| `CI`, `AI_AGENT`, and the variables coding agents set | No questions, color or animation |
| `HOME`, `USERPROFILE`, `APPDATA`, `LOCALAPPDATA`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME` | Where the home, settings, cache and state folders are |
| `TERM_PROGRAM`, `COLORTERM`, `LANG` | Unicode, links and the color theme |

## Where next

[settings](../commands/settings.md) shows and saves settings. [Clusters](../guides/clusters.md) and [Poor connections](../guides/poor-connections.md) say which to change and why. [Private cloud storage](../guides/private-cloud-storage.md) covers the bucket and Drive settings.
