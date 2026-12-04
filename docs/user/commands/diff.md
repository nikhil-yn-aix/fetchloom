# diff

`diff` shows what `data.lock` changed between two commits, so a review can see which datasets and files moved.

Use it on a branch before merging, or after a pull. It reads `data.lock` and `data.lock.d` from git's objects and asks no server. It needs a project that git keeps. To compare the data folder with `data.lock`, use [status](status.md) instead.

```text
$ fetchloom diff HEAD~1 HEAD
flowers added: local; 1 file added, 4 B
A  flowers/f.csv  4 B
iris2 added: hf:datasets/scikit-learn/iris@0bda0ce801be0fa2f464ff845a9d5ceae99aad7d; 1 file added, 5.0 KiB
A  iris2/Iris.csv  5.0 KiB
         Ok 2 datasets differ between HEAD~1 and HEAD
```

With no arguments it compares `data.lock` against HEAD's, so you see your uncommitted work. With one commit, such as `main`, it compares that commit with the project folder as it is. `-q` leaves out the file lines and keeps one line per dataset.

A file line starts with `A` for added, `D` for removed or `M` for other bytes. Same bytes at another link is its own kind of change.

## Gotchas

- Outside a git repository, or before the first commit, it stops and says so.
- If `data.toml` renamed a dataset without changing its pin, diff shows one `changed` record under its renamed name.
- A dataset whose file list a commit lacks (a commit made with `git commit -a` leaves out `data.lock.d` files git hasn't seen) isn't compared; the output says which side lacks it.
- It compares pins, not bytes on disk. A merge conflict in `data.lock` is mended by [lock](lock.md) with `--ours` or `--theirs`.

## Where next

[Updating](../guides/updating.md) puts diff beside lock and audit. [Teams](../guides/teams.md) covers merges. [JSON output](../reference/json-output.md) lists diff's fields.
