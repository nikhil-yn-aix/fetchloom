# Keep a paper's data reachable

This page shows how to make sure the data behind a paper can still be fetched in years, even if the sites it came from change or disappear.

## What you have and what you want

You have a project whose data came from other people's servers, and a paper about to go out. You want a reader in five years to get the same bytes, and a citation that says where they came from. It isn't urgent, and it's a few commands.

## Why a lock isn't enough

`data.lock` holds names and fingerprints, not bytes. It pins what each file *is*, not where it *lives*. If a host moves or deletes a file, the lock still names it and nobody can fetch it. So at submission you put a copy somewhere you control. [A locked project is not a backup](../concepts/how-it-works.md#a-locked-project-is-not-a-backup) says more.

## Push a copy at submission

A mirror is a folder, a web server or an S3 bucket that holds files by their SHA-256. A lab disk works. So does `s3://bucket/prefix`. Look first, then push:

```text
$ fetchloom push --to /mnt/lab/fetchloom --dry-run
      Would start a mirror in /mnt/lab/fetchloom
      Would push 1 file · 4.1 KiB to /mnt/lab/fetchloom
         Ok dry run, nothing was changed
$ fetchloom push --to /mnt/lab/fetchloom
    Started a mirror in /mnt/lab/fetchloom
     Pushed 1 file · 4.1 KiB to /mnt/lab/fetchloom
         Ok every file iris needs is on the mirror
```

`push` changes nothing in the project. It takes files from your cache or data folder, and downloads any it lacks. `fetchloom settings set push_to <target>` saves a target, so a later `push` needs no `--to`. [Private cloud storage](../guides/private-cloud-storage.md) covers S3 keys.

## Let anyone read it

Anyone with the folder, a web address or the bucket can use the mirror:

```text
$ fetchloom sync --mirror /mnt/lab/fetchloom
     Copied 1 file · 4.1 KiB from /mnt/lab/fetchloom
     Synced 1 dataset into data
```

A web server in front of the same folder works the same way, as `--mirror https://data.example.org/fetchloom`, and so does a USB stick. Put the address in your README, or in the settings file with `fetchloom settings set mirrors`. fetchloom asks mirrors before data sites, and hashes every file against its pin. A mirror can withhold a file but can't change one.

## Check it yearly

`audit` asks each source and mirror whether the pinned files are still served. It downloads nothing:

```text
$ fetchloom audit
     Served iris · 1 file
         Ok the file in data.lock is still served at its pinned size, and its source lists it as data.lock pins it
```

When a host has changed a file, `audit` says so, and says what's holding the pinned copy. Here a plain link's server serves a longer file than it did:

```text
$ fetchloom audit --mirror /mnt/lab/fetchloom --check
 Source lost labels · 1 of 1 file, which only a mirror serves now
            labels/labels.csv · changed: 127.0.0.1 serves 26 B where data.lock pins 17 B
         Ok the file in data.lock is still served at its pinned size, and its source lists it as data.lock pins it
```

`--check` makes it exit 1 for a file served nowhere, so a scheduled job can warn you first; [CI and scripts](ci-and-scripts.md) has one.

## The last resort

If a file is gone from every cache, mirror and site, fetchloom asks Software Heritage and the Wayback Machine, and keeps their bytes only if they hash to the pin. A capture may not exist, and fetchloom doesn't ask for files that needed a key. Treat this as luck, not a plan. `fetchloom settings set web_archives false` stops the asking.

## Cite it

```text
$ fetchloom export --format bibtex
@misc{iris,
  author = {Montero Loaiza, David},
  title = {DatasetIris},
  publisher = {Zenodo},
  year = {2020},
  doi = {10.5281/zenodo.3608990},
…
```

`csl`, `ris` and `statement` also work. `--format statement` writes a "Data availability" paragraph with every file's SHA-256, for the methods section.

## If something goes wrong

**Push asks for a yes.** When a source doesn't say who may read the data, or it needed a login or accepted terms, `push` stops:

```text
error: the source of labels did not say who may read it, so pushing it needs a yes
  help: answer yes at a terminal, or add --yes once everyone who can read /mnt/lab/fetchloom may have it
```

Everyone who can read the mirror can copy the data, so add `--yes` only if they may.

**The folder isn't empty.** A folder with other files and no `fetchloom-mirror` file is refused, so a mistyped path can't scatter files. Name an empty folder.

**A citation is incomplete.** A dataset with no DOI gets an entry built from the lock, marked incomplete, with a warning. Fill in the authors, year and title by hand.

## Where next

[Teams](../guides/teams.md#mirrors) shows a shared mirror. [push](../commands/push.md), [audit](../commands/audit.md) and [export](../commands/export.md) have the details. [Reproduce a paper](reproduce-a-paper.md) is what a reader does with the mirror.
