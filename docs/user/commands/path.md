# path

`path` prints where a dataset, or a file inside it, lives on disk, and fills the data folder first if the files aren't there.

Use it in scripts, so no path is written into your code. For a person who wants to see the datasets, [list](list.md) is friendlier. For a bulk sync, use [sync](sync.md).

```text
$ fetchloom path iris
/home/you/iris-study/data/iris
$ fetchloom path iris/Iris.csv
/home/you/iris-study/data/iris/Iris.csv
```

The path is the only thing on stdout, so a shell can use it directly: `head "$(fetchloom path -q iris/Iris.csv)"`, or in PowerShell `Get-Content (fetchloom path -q iris/Iris.csv) -TotalCount 5`. `-q` also silences the progress on stderr. Python and R call this too, as `fetchloom.path("iris")` and `fetchloom::path("iris")`. [Python and R](../reference/python-and-r.md) has both.

If the dataset isn't ready, `path` syncs that one dataset alone, as `fetchloom sync iris` would. The progress goes to stderr. With `--locked` it fails rather than change `data.lock`, which is what CI wants.

## Gotchas

- A dataset that `drop` freed is restored, so `path` may download.
- A script that runs from another folder needs `-C <project>`, or it fails with `project.not_found`. Python's helper takes `project=`.
- A mistyped name fails with exit 2 and a guess: ``did you mean `fetchloom path iris`?``.
- A path inside a dataset is `name/file`, or `data/name/file` as it sits on disk.
- It prints a path and doesn't check the file is the one you expect. For that, use `sync --verify` or [status](status.md) `--verify`.

## Where next

[First project](../start/first-project.md) reads a dataset through `path`. [Scripts and CI](../guides/scripts-and-ci.md) shows `--locked` and exit codes. [sync](sync.md) does the placing.
