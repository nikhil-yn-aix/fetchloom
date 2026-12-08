# get

`get` downloads a dataset once and leaves it in a folder, with no project, no `data.toml` and no `data.lock`.

Use it for data you want to look at, or to fetch a single file for a notebook. If the data belongs to a project, use [add](add.md), which pins it so others get the same bytes. `get` takes the same links, DOIs and ids.

```text
$ fetchloom get https://huggingface.co/datasets/scikit-learn/iris -d out --select "*.csv"
  Resolving hf:datasets/scikit-learn/iris
   Resolved hf:datasets/scikit-learn/iris@0bda0ce · 1 of 4 files · 5.0 KiB · license cc0-1.0
    Checked Iris.csv · huggingface.co still serves the bytes downloaded last time
    Fetched Iris.csv into out · linked to the cache
/home/you/getdir/out
```

The last line is the answer on stdout: the folder, or the file with `-o`. Without `-d`, the files go in a folder named after the download. For one file in the name you choose:

```text
$ fetchloom get https://huggingface.co/datasets/scikit-learn/iris/resolve/main/Iris.csv -o iris.csv
      Saved iris.csv
/home/you/getdir/iris.csv
```

## Gotchas

- Downloads go through the cache, and bytes a project needs stay there until [cache gc](cache.md#gc). Bytes no project needs may not stay: `get -o` can move them into your file, and unpacking can drop the packed archive. A second `get` may download again.
- `-o` needs one link that gives one file. A file already at that name with other bytes is kept unless you add `--force`. The same bytes are left as they are.
- `--sha256 <hex>` checks the one file before it takes its name.
- Search words work, but go alone and in quotes: `fetchloom get "fashion mnist"`.
- Supported archives are unpacked into the folder unless you pass `--no-extract`. A RAR stays packed, with a warning. With `-o`, an archive is saved as it came, under exactly the name you give. If that name doesn't say it's an archive, a warning says so: `-o uci` for `iris.zip` writes a zip called `uci`, and the warning suggests `--dir iris` to unpack it or `-o uci.zip` to keep the ending.
- Python and R do this too: `fetchloom.get(...)` and `fetchloom::download(...)`, in [Python and R](../reference/python-and-r.md).

## Where next

[Add data](../guides/add-data.md) covers links and archives. [Sources](../reference/sources.md) lists what a reference can be. [search](search.md) finds the reference to give it. [Quick download](../workflows/quick-download.md) shows it in a full run.
