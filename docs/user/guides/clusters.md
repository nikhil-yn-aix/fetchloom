# Clusters

This page covers fetchloom on shared machines: a small home folder, a big scratch disk, jobs on other nodes, quotas and file locks.

## Keep the project and the cache on one drive

A link only works inside one drive, as [cache and placement](../concepts/cache-and-placement.md#links-need-one-drive) explains. On most clusters home and scratch are different drives. A project in home with its cache on scratch still works, but every project gets its own full copy of the data, in home.

| the project is in | the cache is in | what you get |
|---|---|---|
| scratch | scratch | links and no copies. Best for big data |
| home | home | links and no copies, but the data counts against your home quota |
| home | scratch | a copy in each project. Fine for small data |

In a cache a group shares, the table holds for files you downloaded yourself. On most cluster disks (ext4, Lustre, GPFS, NFS), Linux won't let you link a file a teammate downloaded, so those come as copies. XFS and btrfs clone them instead, at no extra room. [Teams](teams.md#links-or-copies) explains why.

The simplest way is to put both on scratch. Clone the project there and point the cache at it:

```sh
export FETCHLOOM_CACHE=/scratch/$USER/fetchloom-cache
cd /scratch/$USER
git clone https://example.org/lab/project.git
cd project
fetchloom sync
```

To use that cache in every shell and job without `export`, save it with `fetchloom settings set cache /scratch/$USER/fetchloom-cache`.

If the project has to stay in home, make its `data` folder a link to a folder on scratch. fetchloom won't place files through a link it wasn't told about, because a cloned project's link could aim anywhere:

```text
$ ln -s /scratch/ada/study-data data
$ fetchloom sync
error: ~/study/data is a link to /scratch/ada/study-data, which no folder in data_links holds, so fetchloom places nothing through it
  help: check where it leads, since a cloned project's link can aim anywhere; if you made it to keep data on another disk, list that folder with `fetchloom settings set data_links /scratch/ada/study-data`
```

Do what the help says, with the cache on scratch too, and files are linked again. This scratch disk was XFS, so the files were cloned; a disk that can't clone says `linked to the cache` instead:

```text
$ fetchloom settings set data_links /scratch/ada/study-data
$ FETCHLOOM_CACHE=/scratch/ada/fetchloom-cache fetchloom sync
Downloading 3 files · 16.6 KiB
 Downloaded 3 files · 16.6 KiB in 109 ms
    Placing 3 files
     Placed data/iris · 3 files cloned from the cache
     Synced 1 dataset into data
```

## Many jobs at once

Jobs that share one `FETCHLOOM_CACHE` can run fetchloom at the same time. Each file downloads once; a second job that wants it waits, then finds it. Better still, download on the login node (the machine you sign in to) before you submit, so jobs only read. `FETCHLOOM_RESOURCES=lean` keeps a login-node sync to two requests at once and a small memory budget.

```sh
FETCHLOOM_RESOURCES=lean fetchloom sync --locked
sbatch --array=1-100 job.sh
```

`--locked` fails if `data.toml` and `data.lock` disagree, so every job sees the same files. In the job, ask fetchloom where the data is without touching the network:

```sh
export FETCHLOOM_CACHE=/scratch/$USER/fetchloom-cache
python train.py --data "$(fetchloom --offline path iris)"
```

## No internet on compute nodes

`--offline` (or `FETCHLOOM_OFFLINE=1`) makes a job use only what is already on the machine, and fail at once with exit code 20 when something is missing, rather than hang on a node with no route out. [Poor connections](poor-connections.md#work-with-no-connection) shows the error. A [mirror](teams.md#mirrors) on a shared disk still works offline.

## Quotas and many small files

Clusters often limit how many files you can keep, which `lfs quota` shows on Lustre. Every file in an unpacked archive counts. WebDataset shards are the worst case: a `.tar` holds thousands of samples, and unpacked, each one becomes a file. Keep them packed:

```sh
fetchloom add s3://bucket/shards/ --no-extract
```

When a dataset holds at least 8 numbered tar shards in a folder, `add`, `get` and `sync` hint at this before downloading. A disk that has hit its file limit but still has space stops an unpack with `local.io` and says the disk has no room for more files.

## Locks on shared disks

The cache uses file locks, so `cache gc` never deletes a file another run is about to use. On NFS the locks work between machines. On Lustre they do only when the disk is mounted with the `flock` option; with `localflock` each machine sees only its own locks, so run `fetchloom cache gc` when no job is using the cache.

On a disk that gives no locks at all (Lustre mounted `noflock`, or NFS whose lock manager isn't running), `add`, `sync` and `get` carry on without them, and an unfinished download starts over next time. `cache gc` refuses and says why. Ask your admins, or keep the cache on a disk that allows locks.

## Where next

[Teams](teams.md) shows one cache for a whole lab. [Poor connections](poor-connections.md) covers resuming. [Environment](../reference/environment.md) lists every setting named here. The [lab cluster workflow](../workflows/lab-cluster.md) sets up a shared cache and a mirror in order.
