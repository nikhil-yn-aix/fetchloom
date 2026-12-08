# Sources

This page lists every kind of reference fetchloom reads, how to write each, and what each needs.

A reference is the `ref` of a dataset in `data.toml`, and what you give `add` or `get`. You can usually paste the link of a dataset's page instead of writing the id, and fetchloom recognizes it. Words that aren't a reference are searched for; see [search](../commands/search.md). A reference is never a path on this machine: `add ./flowers` imports the files and records `ref = "local"`, and `get` refuses a path.

fetchloom calls a place that holds research data and lists its files a data site (in the code, a source). Where a site states a file's checksum, the download is checked against it. [Add data](../guides/add-data.md) shows these in use, and [sign in](../commands/auth.md) says how to give fetchloom a key.

## Data sites

The `@` part pins a version; leave it out for the newest. "Account" means a key or login is needed for private, gated or restricted data. Public data needs none unless the row says so.

| Data site | Write it as | Account |
|---|---|---|
| Hugging Face | `hf:datasets/scikit-learn/iris`, `hf:datasets/org/name@main`; `hf:models/org/name` and `hf:spaces/org/name` too | Gated and private repositories |
| Kaggle | `kaggle:uciml/iris`, `kaggle:uciml/iris@2`, `kaggle:competitions/titanic` | Competitions need a key and accepted rules |
| Zenodo | `zenodo:3608990` | Restricted and embargoed records |
| InvenioRDM | `invenio:data.caltech.edu/dt797-nsy79` | Restricted records |
| Figshare | `figshare:34744689`, `figshare:34744689@2` | None for public articles |
| Dataverse | `dataverse:dataverse.harvard.edu/doi:10.7910/DVN/TJCLKP@2.0`, or `…/file:6867336` | Restricted files |
| Dryad | `dryad:10.5061/dryad.j1fd7@1` | Downloads need a Dryad key; listing doesn't |
| Mendeley Data | `mendeley:rscbjbr9sj@2` | None |
| OSF | `osf:3eunr` | Private projects |
| GitHub releases | `github:jqlang/jq@jq-1.8.2` | Private repositories; a key lifts GitHub's hourly limit |
| GitLab releases | `gitlab:gitlab-org/gitlab-runner@v19.3.6`, or `gitlab://host/group/project@tag` | Private projects |
| ENA | `ena:SRR390728`, `ena:submitted/SRR390728`, `ena:sra/SRR390728`; also study and sample accessions | None; controlled-access runs are left out |
| GEO | `geo:GSE1000`, or a `GSM` or `GPL` accession | None |
| Internet Archive | `ia:iris_20240626` | None; private files are left out |
| DANDI | `dandi:000027`, `dandi:000027@0.210831.2033` | None; embargoed dandisets are refused |
| OpenNeuro | `openneuro:ds000001@1.0.0` | None; private datasets are refused |
| arXiv | `arxiv:1706.03762`, `arxiv:1706.03762@v7`; a month, `arxiv:2401`; a category's month, `arxiv:cs.LG/2401` | None |
| Semantic Scholar | `s2:ARXIV:1706.03762`, `s2:DOI:10.1371/journal.pcbi.1003285`; a release's dataset, `s2:papers` or `s2:papers@2026-11-10` | A key, for a dataset's files |
| Google Drive | A shared link, `drive:<id>` or `drive:folders/<id>` | Items shared with only some people |
| Dropbox | A shared link, files or folders. A folder arrives as one zip | None |
| DOI | `doi:10.5281/zenodo.3608990`, or the bare DOI | Whatever the site it leads to asks |

A DOI leads to one of the sites above when fetchloom knows how to read that site's record.

## Cloud buckets

A folder in a cloud bucket is one dataset. Buckets call a file an object and its path a key. A path that ends in `/`, or no path at all, names a whole folder. A path without `/` at the end names one object if one exists, and is otherwise tried as a folder, so end it with `/` when you mean the folder. A pasted https link to a bucket's folder works too.

| Store | Write it as |
|---|---|
| Amazon S3 | `s3://bucket/prefix/`, or `s3:https://host:port/bucket/prefix/` for another S3 service |
| Google Cloud Storage | `gs://bucket/prefix/` |
| Azure Blob Storage | `azure:account/container/prefix/` |

Public buckets need nothing. A private bucket must be named in `s3_buckets`, `gcs_buckets` or `azure_containers`, and fetchloom signs with the keys it finds. [Private cloud storage](../guides/private-cloud-storage.md) covers both, and [environment](environment.md) lists the variables.

## Links

Any `https://` or `http://` link works, for one file or for a page fetchloom recognizes as a dataset's. Other kinds of link need extra care:

| Link | What happens |
|---|---|
| A file | One file, named by the server |
| A folder a web server lists, ending in `/` | One dataset of every file in the folder and below. Apache, nginx, lighttpd, Caddy, rclone and Python's `http.server` listings are read |
| A page where a file was expected | Refused. `web_page = true` (or `--web-page`) keeps the page as the data |
| A link with a token or a signed query | `add` refuses it, since `data.toml` and `data.lock` would keep and share the secret. Sign in once instead. A one-off `get` can use it |
| A link to a private network address | Refused unless the server is in `allowed_origins`, or you typed its address in this `add` or `get`. |
| `ftp://host/path` | Asked once over https, as `https://host/path`, and taken as that link when it serves |
| `sftp:` | Refused. Copy the files with sftp or rclone, then `add` the copy |

A project's own links and redirects to a private address need `allowed_origins`; only an address you typed yourself skips it.

NASA Earthdata and PhysioNet links ask for a username and password, which `fetchloom auth login earthdata` and `fetchloom auth login physionet` save in `.netrc`.

## Git folders

The link a browser shows for a folder of a GitHub or GitLab repository is one dataset:

| Write it as | Meaning |
|---|---|
| `https://github.com/psf/requests/tree/main/docs` | The `docs` folder at the commit `main` names when you add it |
| `https://gitlab.com/group/project/-/tree/v1.0/data` | The same on GitLab, or another GitLab server |
| `https://github.com/owner/repo` | The top folder at the default branch |

The branch, tag or commit is read as a commit, and `data.lock` pins that commit and each file's SHA-256. Git's links, symbolic links and submodules are left out, and so are the repository's own `.gitattributes`, `.gitignore`, `.github/` and the like, unless you select them.

## Lists of files

A list is one dataset of the files it names. It can be a `SHA256SUMS` or `MD5SUMS` file, a pooch registry, or plain links, one per line, each optionally followed by `md5:<hex>` or `sha256:<hex>`.

| Write it as | Meaning |
|---|---|
| `list:https://example.org/data/SHA256SUMS` | A list at a link. A link named `SHA256SUMS` or `md5sums.txt` is read as one |
| `list:lists/files.txt` | A list inside the project, with `/` between folders. `fetchloom add -i links.txt` writes this |

A list is UTF-8 text too. Commit a project's list with `data.toml`. `data.lock` pins each file by its link, so a clone syncs without the list. A list path can't leave the project or use `~` or `$`.

## Local folders

| Write it as | Meaning |
|---|---|
| `fetchloom add ./flowers`, or a path to a file | Imports the files into the cache, pinned by their bytes, as `ref = "local"` |
| `fetchloom add data/processed` (a folder inside the project) | An output: the files stay where they are, yours and writable |

No data site can give imported files back, so keep the originals or [push](../commands/push.md) them to a mirror. [Files](files.md) shows the `local` entry and `at`.

## Where next

[Add data](../guides/add-data.md) shows links, sites and file picking in use. [Private cloud storage](../guides/private-cloud-storage.md) covers buckets and Drive. [Files](files.md) shows how a reference lands in `data.toml` and `data.lock`.
