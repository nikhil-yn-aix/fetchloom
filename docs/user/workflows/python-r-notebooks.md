# Use datasets from Python, R and notebooks

This page shows how to read a project's data from Python, R or a notebook without writing a path into your code, and what the helpers do when something is missing.

## What you have and what you want

You have a project with data pinned in it, and analysis code that has to run on your laptop, a teammate's and a server. You want code that asks where the data is, and fetches it if it isn't there yet.

## Install the helper

For Python 3.10 or later, `pip install fetchloom` adds the helper and the program. For R 4.1 or later, with `jsonlite` installed:

```r
remotes::install_github("nikhil-yn-aix/fetchloom", subdir = "r")
```

The R package needs the `fetchloom` program on `PATH`, or where the installers put it ([install](../start/install.md)). Both helpers run the program with `--json` and turn its answer into a path or an error.

## Ask for a path

Save this as `look.py`, in the project folder:

```python
import csv

import fetchloom

folder = fetchloom.path("iris")
with open(folder / "Iris.csv", newline="") as f:
    rows = list(csv.DictReader(f))
print(len(rows), "rows, first is", rows[0]["Species"])
```

```text
$ python3 look.py
150 rows, first is Iris-setosa
```

`fetchloom.path` returns a `pathlib.Path`. If the dataset's files aren't in place, it syncs that dataset first, so a fresh clone works on its first run. `fetchloom.path("iris/Iris.csv")` names a file instead of a folder. In R:

```r
iris <- read.csv(fetchloom::path("iris/Iris.csv"))
```

Other languages can run `fetchloom path iris`, which prints the same folder as its one line of output ([path](../commands/path.md)).

## Run from anywhere

The helper looks for the project in the current folder, then in each folder above it. A script run from another folder needs to be told where the project is:

```python
from pathlib import Path

import fetchloom

folder = fetchloom.path("iris", project=Path(__file__).parent)
```

In R, `fetchloom::path("iris", project = "path/to/project")`.

## Fill the folder up front

`fetchloom.sync()` fills everything, or only the names you give, and returns the project's root. `strict=True` raises an error if the data isn't ready, and `locked=True` raises if the lock is out of date, as in [CI](ci-and-scripts.md):

```python
project = fetchloom.sync(names=["iris"], strict=True)
```

For one file with no project, `fetchloom.get(link, path)` downloads it, and R calls it `download`. [Quick download](quick-download.md) shows the command it wraps.

## In a notebook

Where Python's scripts folder, the one `pip` puts programs in, isn't on `PATH`, `python -m fetchloom` runs the program. Run a cell again and nothing is downloaded twice: `path` returns at once when the files are in place, and `get` returns a file whose bytes already match. To watch a long download, the helper prints its progress lines to `sys.stderr`.

## Check it worked

The helper returned a path and your code read it. `fetchloom status` from a terminal confirms the folder still matches the lock. Pass `offline=True` to be sure a function makes no request.

## If something goes wrong

A failure raises `fetchloom.Error`, with `kind`, `message`, `help` and the exit `code`. Branch on `kind`, never on the message:

```python
try:
    fetchloom.path("irs")
except fetchloom.Error as error:
    print(error.kind, "-", error.help)
```

```text
usage - did you mean `fetchloom.path("iris")`?
```

**No project.** Run from elsewhere with no `project=`, and it raises `project.not_found` (code 50). Pass `project=`, as above.

**A missing program.** `FileNotFoundError` means the `fetchloom` program isn't installed or isn't on `PATH`. In R, it's a plain `error`, so keep a general handler beside `fetchloom_error`.

**The network.** `network.unreachable` has code 20. Pass `offline=True` to fail at once, or see [poor connection](poor-connection.md).

## Where next

[Python and R](../reference/python-and-r.md) lists every function and keyword. [Pipeline outputs](pipeline-outputs.md) pins what your own code writes. [Exit codes](../reference/exit-codes.md) says what each `kind` means.
