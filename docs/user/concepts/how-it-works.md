# How it works

This page builds fetchloom up from a plain idea, a receipt of the files you used, and says when it's the wrong tool.

## Start with a receipt

A shop receipt says exactly what you bought, so nobody argues about it later. A data project can keep one too. Not "the iris data" but these three files, this many bytes each, each with its own fingerprint. Put the receipt in git next to your code. Anyone who has it can fetch the same files, and check each one against it.

Research data needs this more than most things. A file behind a link can change under you, and two machines asking on different days get different answers. A big download can die at 90%. Nobody tells you which of three copies of `train.csv` is the right one. fetchloom writes the receipt and fetches by it.

If you have used a lockfile (`uv.lock`, `package-lock.json`, `Cargo.lock`), this is the same trick. You write down what you want in a short file, the tool works out the exact versions, records them with a hash and checks every download against it. Commit both files, and every machine gets the same thing. fetchloom does that for data.

## Two files you commit

`data.toml` is your wish: a name and where the data lives. You write it, or `add` does.

```toml
[datasets.iris]
ref = "hf:datasets/scikit-learn/iris"
```

`data.lock` is what fetchloom found when it looked. This is its first file, with the long link left whole and two more files after it:

```toml
version = 1

[[dataset]]
name = "iris"
ref = "hf:datasets/scikit-learn/iris"
spec = "sha256:7b8f44bcd53566e24cae7ede363a6698e4370a908c8553d00e0467db7fdbbb4a"
resolved = "hf:datasets/scikit-learn/iris@0bda0ce801be0fa2f464ff845a9d5ceae99aad7d"
license = "cc0-1.0"
access = "public"
locked = "2026-12-04T06:09:10Z"
files = [
  { path = "Iris.csv", size = 5107, sha256 = "600ac44f23c2e6e0ae37daac8ceb2baba4df963efa580eb31b3b576b28e34c55", url = "https://huggingface.co/datasets/scikit-learn/iris/resolve/0bda0ce801be0fa2f464ff845a9d5ceae99aad7d/Iris.csv" },
```

What each part is for:

- `resolved` is the exact version, here a commit. "Latest" is a moving target; a commit isn't.
- `sha256`, a fingerprint of the file's bytes, is the file's identity. Same bytes, same fingerprint; change one bit and it differs. Because identity comes from the bytes and not from where they came from, a lab mirror, another tool's cache and the original site all answer to the same check. fetchloom takes the bytes from whichever is nearest and trusts none of them until their hash matches.
- `size` and `url` let fetchloom plan a download, show a progress bar and resume.
- `spec` is a hash of the parts of the `data.toml` entry that decide what's downloaded: `ref`, `select` and `exclude`, plus `web_page` when it's on. If it still matches, fetchloom keeps the entry without asking any server. That is why a fresh clone knows what to fetch with no network at all.

They're two files because they change for different reasons. You change the wish. A data site changes the finding. If they were one file, every edit would look like a fresh lookup and every lookup would look like an edit.

## A third file stays on your machine

`.fetchloom/state` records what fetchloom did here: each file it placed, and how that file looked right after (size and modified time). Its folder holds a `.gitignore` that keeps it out of git.

It's separate because it's about your disk, not the project. Timestamps in git would conflict for no reason. Locally it makes checking cheap: to see whether you edited a file, fetchloom compares its size and time with the record, one quick `stat` call to the disk per file, and hashes nothing.

## Sync makes the folder match the lock

`fetchloom sync` reads `data.lock` and makes the data folder match it:

1. If `data.toml` changed, it looks up only the datasets that changed.
2. It checks the cache for every file. What's missing is downloaded, resuming anything a dead run left, and hashed as it arrives.
3. A file that doesn't hash to its pin is refused and never placed.
4. Only then does it place files in the data folder and record how they look.

Steps 2 and 3 touch only the cache. Your data folder changes last, so a failed download leaves it as it was. Run `sync` again when nothing changed and it checks sizes and times, then says there's nothing to do:

```text
$ fetchloom sync
         Ok all pinned files are in place by size and time, nothing to do
```

A teammate who clones the project gets the same bytes, checked against the same fingerprints. [Cache and placement](cache-and-placement.md) says where the bytes live and how they get into your project without a second copy.

## Sync keeps your edits

Data folders get edited. Someone fixes a header, drops a bad row. fetchloom treats that as yours. Files it places are read-only, so a plain edit fails. If you replace one anyway, sync keeps it and says so:

```text
$ fetchloom sync
warning: data/iris/Iris.csv has changed, so it stays
  help: keep your version as a file or dataset of your own, or set copy = true for iris in data.toml to edit its files in place; `fetchloom sync --force` discards your edit
     Synced 1 dataset into data, 1 file left unchanged; see the warnings above
```

`--force` puts the pinned bytes back, which is how you throw an edit away on purpose. A kept edit still exits 0, so scripts that care use `--strict`; [scripts and CI](../guides/scripts-and-ci.md) shows how.

## A locked project is not a backup

`data.lock` holds names and fingerprints, not bytes. If the site deletes a file, the lock still names it. If the site changes a file, fetchloom refuses the changed bytes, since they aren't the pinned ones:

```text
error: labels/labels.csv is not the file data.lock records
  expected 13 bytes, got 17
  help: to keep the pinned bytes, someone who has them runs `fetchloom push --to <folder>`, then you run this command again with `--mirror <folder>`. if the new bytes are intended, run `fetchloom lock --upgrade labels`
```

Before giving up on a file, fetchloom asks your mirrors, then the site for a fresh link, then Software Heritage and the Wayback Machine, and takes only bytes that hash to the pin. (This example's host is on the same machine, so no archive was asked.) If you need the data to outlive its host, keep a copy: [teams](../guides/teams.md#mirrors) shows `push`, and [updating](../guides/updating.md) shows `audit`, which asks every source whether your pinned files are still there. [Keep data reachable](../workflows/keep-data-reachable.md) puts the steps in order, for a paper.

## When not to use fetchloom

- **Live data.** It pins files. A feed, an API or a database you query is not a file, and a pin on it would be stale at once.
- **Files your own code rewrites all day.** The point is data that holds still. A build tool is a better fit for outputs that change every run.
- **One file, once.** `fetchloom get <link>` does that with no project. For a throwaway file, `curl` and `sha256sum` are as good.
- **Data you must stream.** fetchloom downloads whole files to disk. If a model should read straight from a bucket without a local copy, a loader that streams fits better.

## Where next

[Cache and placement](cache-and-placement.md) goes into where the bytes live. [Add data](../guides/add-data.md) shows the kinds of links. [Poor connections](../guides/poor-connections.md) shows what a dying download looks like.
