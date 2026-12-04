# export

`export` writes down what `data.lock` knows, as SHA-256 sums, download links, an aria2 input file, citations or a data availability paragraph.

Use it to prove a copy of the data is the one you pinned, to fetch the files with another tool, or to cite datasets in a paper. It reads `data.toml` and `data.lock` and writes to stdout, or to the one file `-o` names. The default sums work with `sha256sum`, a tool that has never heard of fetchloom:

```text
$ fetchloom export | sha256sum -c
data/iris/Iris.csv: OK
data/iris/README.md: OK
data/iris/database.sqlite: OK
```

`--format links` gives each file's link and SHA-256:

```text
$ fetchloom export --format links
https://huggingface.co/datasets/scikit-learn/iris/resolve/0bda0ce801be0fa2f464ff845a9d5ceae99aad7d/Iris.csv 600ac44f23c2e6e0ae37daac8ceb2baba4df963efa580eb31b3b576b28e34c55
…
```

The other formats are `aria2`, `bibtex`, `csl`, `ris` and `statement`. `fetchloom export --help` explains each.

## Gotchas

- `-o` never replaces a file that exists, unless you add `--force`.
- Citations ask doi.org once per DOI. A dataset with no DOI gets an entry built from `data.lock` alone, marked incomplete, and a warning asks you to fill in the authors, year and title by hand. Imported datasets get none, since no source holds them.
- `sha256` lists files in the data folder, so a dropped dataset is left out. `links` and `aria2` leave out imported files, which have no link.
- `statement` writes a "Data availability" paragraph naming each dataset, its version and the SHA-256 of every file. For a dataset not downloaded yet, whose site states only an MD5, it gives that instead. It suits a methods section.
- Nothing here downloads data. It's a report of the pins.

## Where next

[Scripts and CI](../guides/scripts-and-ci.md) shows `export | sha256sum -c` as a check. [Teams](../guides/teams.md) covers sharing pins. [files](../reference/files.md) describes what `data.lock` holds.
