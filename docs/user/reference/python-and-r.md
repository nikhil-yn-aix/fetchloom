# Python and R

This page lists the Python and R helpers: the functions, their keywords, what they return and how they fail.

Both run the `fetchloom` program with `--json --progress` and turn its answer into a path, or into an error. For anything else, such as `status` or `list`, run the program and read its [JSON](json-output.md).

## Python

```sh
pip install fetchloom
```

The package installs the `fetchloom` program too, and `python -m fetchloom` runs it where the scripts folder isn't on `PATH`, as in a notebook. Python 3.10 or later.

```python
import fetchloom
import pandas

iris = fetchloom.path("iris/Iris.csv")
project = fetchloom.sync(names=["iris"], strict=True)
frame = pandas.read_csv(fetchloom.get("https://example.org/iris.csv", "data.csv"))
```

| Function | Returns |
|---|---|
| `fetchloom.sync(project='.', *, names=(), yes=False, offline=False, strict=False, locked=False, verify=False)` | The project's absolute root, as a `pathlib.Path` |
| `fetchloom.path(name, project='.', *, yes=False, offline=False, locked=False)` | The dataset's, file's or folder's path, as a `pathlib.Path` |
| `fetchloom.get(link, path=None, *, folder=None, sha256=None, decompress=False, force=False, yes=False, offline=False)` | With `path`, that file. Otherwise the folder: `folder`, or one named after the download |

| Keyword | Meaning |
|---|---|
| `project` | The project folder, or any folder inside it |
| `names` | A dataset name, or a list of names, to sync alone. A string is one name |
| `name` | A dataset, or a path inside one, as `iris/Iris.csv` |
| `link` | A link, a DOI or an id, as in [sources](sources.md) |
| `path`, `folder` | `get` writes one file at `path` or fills `folder`. Giving both raises `usage`. A leading `~` is your home folder |
| `sha256` | The SHA-256 the downloaded file must have |
| `decompress` | Decompress a single `.gz`, `.bz2`, `.xz` or `.zst` file |
| `force` | Replace a file at `path` that holds other bytes. Needs `path` |
| `yes` | Approve a download above `ask_above` |
| `offline` | Make no network request |
| `strict` | Raise `data.not_ready` when the data isn't ready, as `sync --strict` does |
| `locked` | Raise `lock.outdated` instead of updating `data.lock` |
| `verify` | Hash every placed file, as `sync --verify` does |

A script run from outside its project needs `project`, as `project=Path(__file__).parent`. No `data.toml` there or above raises `project.not_found`.

`path()` syncs the dataset first when it isn't in place. A file already at `get`'s `path` with the same bytes is returned as it is, so running a cell again is safe. Without `path`, a supported archive is unpacked into the folder; a RAR stays packed. The files there may be read-only links to the cache; the file at `path` is your own writable copy.

### Errors and warnings

A failed run raises `fetchloom.Error`:

| Attribute | Value |
|---|---|
| `kind` | The error's kind, such as `usage`, or `None` when no JSON came back |
| `message` | The summary. With no JSON it ends with the last lines fetchloom said |
| `details` | A list of supporting lines |
| `help` | Advice for a person, or `None` |
| `code` | The exit code, or `None` when the helper rejected the call itself |
| `result` | The partial result, or `None`. A `sync` that placed some datasets lists them in `datasets` and the waiting ones in `waiting` |

```text
usage: data.toml has no dataset called "irs"
  help: did you mean `fetchloom.path("iris")`?
```

Each warning goes on as a Python `warning`. Progress lines go to `sys.stderr` as they come. Interrupting Python interrupts the program, and the next call resumes. A missing program raises `FileNotFoundError`. Branch on `kind`; [exit codes](exit-codes.md) lists them.

## R

```r
remotes::install_github("nikhil-yn-aix/fetchloom", subdir = "r")
```

R 4.1 or later, the `jsonlite` package, and the `fetchloom` program on `PATH`, or where the installers put it.

```r
project <- fetchloom::sync(".", yes = TRUE)
iris <- read.csv(fetchloom::path("iris/Iris.csv"))
table <- read.csv(fetchloom::download("https://example.org/data.csv", "data.csv"))
```

| Function | Returns |
|---|---|
| `fetchloom::sync(project = ".", names = character(), yes = FALSE, offline = FALSE, strict = FALSE, locked = FALSE, verify = FALSE)` | The project's absolute root, as a string |
| `fetchloom::path(name, project = ".", yes = FALSE, offline = FALSE, locked = FALSE)` | The dataset's, file's or folder's path |
| `fetchloom::download(link, path = NULL, folder = NULL, sha256 = NULL, decompress = FALSE, force = FALSE, yes = FALSE, offline = FALSE)` | With `path`, that file. Otherwise the folder |

The arguments mean what the Python keywords mean. `download()` is Python's `get()`; a function named `get` would hide `base::get`.

A failure stops with a condition of class `fetchloom_error`, holding `kind` (`NA` when no JSON came back), `message`, `details`, `help`, `code` and `result`. When no JSON came back, the message only says the program exited with that code. R prints the program's stderr to the console as it runs and doesn't keep it in the condition. Each warning is an R warning of class `fetchloom_warning`. A missing `fetchloom` program is the exception: it raises a plain R error, so keep a general `error` handler beside the class one.

```r
tryCatch(
  fetchloom::path("irs"),
  fetchloom_error = function(error) message(error$kind, ": ", error$help),
  error = function(error) message(conditionMessage(error))
)
```

When fetchloom suggests another name to `path()` or `sync()`, `help` gives it as the R call that does it:

```text
usage: did you mean `fetchloom::path("iris")`?
```

## Where next

[Scripts and CI](../guides/scripts-and-ci.md) shows `--json` for work the helpers don't cover. [Exit codes](exit-codes.md) lists the kinds an error carries. [path](../commands/path.md), [sync](../commands/sync.md) and [get](../commands/get.md) are the commands behind them. [Use datasets from Python, R and notebooks](../workflows/python-r-notebooks.md) shows them in use.
