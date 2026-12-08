# Teams

This page covers sharing a project through git: what to commit, reviewing a data change, resolving a merge conflict, and sharing files by mirror or a common cache.

## What to commit

Commit `data.toml` and `data.lock`, and `data.lock.d` when it exists. It holds the file lists of datasets with more than 50,000 files, and fetchloom creates it by itself. Leave `data/` out. Each dataset's folder carries a `.gitignore` that hides its files, in a git repository or not, and `.fetchloom/` hides itself.

A teammate clones, runs `fetchloom sync` and gets the same bytes, each checked against the lock. Nobody's cache has to hold the files already. Anyone's first sync downloads, and later syncs on the same machine, in any project that uses the same files, fetch nothing.

Deleting `data.lock` on one machine affects everyone. The next sync resolves every dataset again and may pin newer data, so what gets committed changes everyone's bytes. sync warns with `lock.repinned` when that happens; `git checkout data.lock` restores the team's pins.

## Review a data change

A change to `data.lock` is a change to the data. [Updating](updating.md#review-diff-and-status) shows how `fetchloom diff` reads it, file by file with sizes. Put its output in the pull request description, or run `fetchloom diff main` in review.

## Merge conflicts

Two branches that each add a dataset can both edit the end of `data.toml` and `data.lock`, and git stops with conflict markers. Until you deal with it, every command that reads those files refuses (`help`, `--version` and `completions` don't), and says what to run:

```text
$ fetchloom status
error: data.toml has an unfinished git merge conflict
  data.toml:4
  help: run `fetchloom lock`, which merges both sides without downloading
```

`fetchloom lock` merges the two files one dataset at a time, the way `pnpm install` merges its lockfile:

```text
$ fetchloom lock
     Merged data.toml and data.lock · samples from ours, pets from theirs, 1 the same
  hint: run `fetchloom sync` to update data/, then `git add data.toml data.lock` and `git commit` to finish the merge
```

A dataset only one side changed takes that side. If both sides changed the same dataset in different ways, fetchloom won't pick: it stops, names each one, and you choose with `fetchloom lock --ours <name>` or `--theirs <name>`. In a merge, ours is the branch you're on; in a rebase the two swap, since git replays your commits onto theirs.

## Mirrors

A mirror is a folder, a web server or an S3 bucket that holds pinned files under their SHA-256. A lab disk or a USB stick will do. fetchloom asks mirrors before the data site, so a clone works when the site is slow, far away or gone.

Whoever has the files fills one with `push`:

```text
$ fetchloom push --to /mnt/lab/fetchloom
    Started a mirror in /mnt/lab/fetchloom
     Pushed 3 files · 16.6 KiB to /mnt/lab/fetchloom
         Ok every file iris needs is on the mirror
```

Anyone else syncs from it:

```text
$ fetchloom sync --mirror /mnt/lab/fetchloom
     Copied 3 files · 16.6 KiB from /mnt/lab/fetchloom
    Placing 3 files
     Placed data/iris · 3 files linked to the cache
     Synced 1 dataset into data
```

Nothing was asked of the site. Every file a mirror gives is hashed against its pin before the cache keeps it, so a mirror can withhold a file but can't change one. `push` also takes `s3://bucket/prefix`, and a web mirror is the same layout behind any static file server.

To use one every time, put it in the settings file with `fetchloom settings set mirrors /mnt/lab/fetchloom` and `fetchloom settings set push_to /mnt/lab/fetchloom`. A mirror comes from you and never from `data.toml`, since a cloned project could otherwise point your requests at a server nobody chose. Data that needed a login or accepted terms, or whose source doesn't say who may read it, needs explicit approval before `push` (`--yes`), because everyone who can read the mirror can copy it. Run `push --dry-run` first, and approve only if everyone who can read the mirror is allowed to have the data.

## One cache for a team

On one machine, several accounts can share a cache and download each file once. Only do this among people who trust each other: anyone who can write the cache can change what every project reads. Make the folder first, owned by the group, so files added later keep the group:

```sh
mkdir -p /scratch/lab/fetchloom-cache
chgrp mylab /scratch/lab/fetchloom-cache
chmod 2770 /scratch/lab/fetchloom-cache
```

Each member sets `FETCHLOOM_CACHE=/scratch/lab/fetchloom-cache`. fetchloom gives the group write on every folder it makes there, whatever the member's umask. A folder made or changed some other way can still lock the group out. Then `sync`, `status` and `fetchloom cache` warn with `cache.unshared`, name the folder, and name who owns it, since only they can run the `chmod` that fixes it.

Someone outside the group can't open the cache at all. fetchloom says so and suggests asking to join the group, or setting `FETCHLOOM_CACHE` to a folder of their own.

`cache gc` reads every project that uses the cache, to keep what each one needs, so every project has to be reachable by the group: its `data.toml` and `data.lock` readable, and every folder above it one the group may enter. A project in a home folder only its owner may enter, as Ubuntu makes them, stops gc for everyone. gc then keeps every file and names the folder that blocks it. Keep projects on the shared disk, or let the group through that folder.

A team that would rather not share write access can share a mirror instead: everyone's cache stays private, and files move between them by SHA-256.

### Links or copies

Who gets links depends on the drive under the cache:

| the shared cache is on | files you downloaded | files a teammate downloaded |
|---|---|---|
| XFS or btrfs | linked | cloned, so they take no extra room |
| ext4, Lustre, GPFS, NFS and most others | linked | copied, at full size in each project |

Every cached file is read-only and belongs to whoever downloaded it. Linux's `fs.protected_hardlinks` setting, on by default, lets a user hardlink only files they own or may write, so on a drive that can't clone, a teammate's sync copies instead. The first sync that copies says why:

```text
$ fetchloom sync
    Placing 2 files
     Placed data/iris · 2 files copied, 36 B
warning: the cache's files are another user's, and linux lets only them link those files, so files were copied
  help: on a drive that clones files, as XFS and btrfs do, the copies take no extra room. see https://nikhil-yn-aix.github.io/fetchloom/user/guides/teams/#links-or-copies
     Synced 1 dataset into data
```

`fetchloom cache` gives the same reason on its `Copies` line. A copy is checked against `data.lock` like a link, so it costs room, never correctness. If the room matters, put the cache on XFS or btrfs.

## Where next

[Updating](updating.md) shows how to move a dataset forward. [Clusters](clusters.md) covers shared disks and quotas. [Scripts and CI](scripts-and-ci.md) runs sync in a pipeline. [Reproduce a paper](../workflows/reproduce-a-paper.md) is a teammate's first clone and sync.
