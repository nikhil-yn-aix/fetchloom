# Share data on a lab cluster

This page sets up one lab's cluster so every file downloads once, compute nodes need no internet, and a copy of the data sits on a disk the lab owns.

## What you have and what you want

Several people on one cluster, a big lab disk at `/scratch/lab`, a login node with internet and compute nodes without. You want each file fetched once, jobs that never wait on a network, and as few copies eating quota as the disk allows.

## Make a shared cache

Make the folder once, owned by the lab's group, so files added later keep the group:

```sh
mkdir -p /scratch/lab/cache
chgrp mylab /scratch/lab/cache
chmod 2770 /scratch/lab/cache
```

fetchloom gives the group write on what it makes there, whatever each member's umask. Each member points fetchloom at the folder and at a mirror, once:

```text
$ fetchloom settings set cache /scratch/lab/cache
      Saved cache · not set → /scratch/lab/cache · ~/.config/fetchloom/settings.toml
$ fetchloom settings set push_to /scratch/lab/fetchloom
      Saved push_to · not set → /scratch/lab/fetchloom · ~/.config/fetchloom/settings.toml
```

Share a cache only among people who trust each other, since anyone who can write it can change what every project reads. [Teams](../guides/teams.md#one-cache-for-a-team) says why, and what `cache.unshared` means if it warns. Keep each project on the same disk as the cache, or files are copied, not linked: [clusters](../guides/clusters.md) shows the table. Keep projects where the group can reach them, not in a home folder only you may enter, or `cache gc` stops for everyone. Even on one disk, a member gets links only to files they downloaded, unless the disk clones files as XFS and btrfs do. On ext4, Lustre, GPFS or NFS, files a teammate downloaded come as copies, as [teams](../guides/teams.md#links-or-copies) explains.

## Fill it from the login node

```text
$ cd /scratch/lab/project
$ FETCHLOOM_RESOURCES=lean fetchloom sync --locked
 Downloaded 2 files · 6.6 KiB in 90 ms
     Synced 1 dataset into data
```

`lean` limits fetchloom to two requests at once, which suits a shared login node. Anyone who syncs the same files later fetches nothing. `--locked` fails if `data.toml` and `data.lock` disagree, so every job sees the same files.

## Keep a copy on a mirror

The cache is the lab's working store. A mirror is a separate copy, stored by SHA-256. It survives when the cache is cleaned, and it serves machines that don't share the cache. With `push_to` saved, `push` needs no `--to`:

```text
$ fetchloom push
    Started a mirror in /scratch/lab/fetchloom
     Pushed 2 files · 6.6 KiB to /scratch/lab/fetchloom
         Ok every file iris needs is on the mirror
```

## Make the nodes ask nobody else

On a node whose cache is empty, or a different machine, name the mirror and ask only it:

```text
$ fetchloom settings set mirrors /scratch/lab/fetchloom
$ fetchloom settings set mirrors_only true
$ fetchloom sync
     Copied 2 files · 6.6 KiB from /scratch/lab/fetchloom
     Synced 1 dataset into data
```

`mirrors_only` stops fetchloom asking any data site, so a node with no route out fails at once with a reason instead of hanging. In a job script, ask for the path with no network at all:

```sh
python train.py --data "$(fetchloom --offline path iris)"
```

## Check it worked

```text
$ fetchloom cache
      Cache /scratch/lab/cache · 2 files · 6.6 KiB in files, 12.0 KiB on disk
     Needed 6.6 KiB by 1 project · all of it is linked outside the cache too, so deleting it would free nothing
         Ok every cached file is needed by a project
```

"Linked outside the cache" says the project's files share their bytes with the cache. They cost one copy, not two. A teammate on a disk that can't clone sees a `Copies` line too, which says linux kept them from linking files someone else downloaded.

## If something goes wrong

**A file isn't on the mirror.** Say a teammate's project pins a third file nobody pushed. With `mirrors_only`, fetchloom won't ask anyone else, and exits 10:

```text
error: 1 file data.lock names is on no mirror, and mirrors_only lets fetchloom ask its mirrors alone
  iris/database.sqlite: not there on /scratch/lab/fetchloom
  help: ask whoever keeps the mirrors to add what is missing, or unset FETCHLOOM_MIRRORS_ONLY to ask sources too
```

Push from a machine that has the file, then run again.

**The mirror isn't there.** `settings set mirrors` warns when the folder is missing, and a run skips it with a warning until it exists. Check the name and that the disk is mounted.

**A node has nothing and no mirror.** `--offline` stops with exit 20 and names the missing files, as [poor connection](poor-connection.md) shows.

**The disk is out of files, or won't lock.** Quotas, many small files and Lustre locks are in [clusters](../guides/clusters.md).

## Where next

[Keep data reachable](keep-data-reachable.md) uses the same mirror as an archive. [Free space](free-space.md) covers `drop` and `cache gc` for a full disk.
