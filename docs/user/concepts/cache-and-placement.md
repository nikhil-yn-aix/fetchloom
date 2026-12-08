# Cache and placement

This page explains where fetchloom keeps downloaded files, how a file gets from there into your project, and why the two need to share a drive.

## The cache

The cache is one folder on your machine that holds every file fetchloom has fetched, once. Projects don't each keep a copy. They point at the cache's.

```text
$ fetchloom cache
      Cache ~/demo-cache · 3 files · 16.6 KiB in files, 24.0 KiB on disk
    Used by ~/dA
    Used by ~/dB
     Needed 16.6 KiB by 2 projects · all of it is linked outside the cache too, so deleting it would free nothing
         Ok every cached file is needed by a project
```

Two projects use iris, and the three files are stored once. Inside, a file is named by its SHA-256, so the name is its identity. `Iris.csv` from the earlier example lives at `objects/60/0ac44f23…`. Nothing gets that name unless its bytes hash to it, and every file in the cache is read-only.

The default folder is `~/.cache/fetchloom` on Linux (or under `$XDG_CACHE_HOME`), `~/Library/Caches/fetchloom` on macOS and `%LOCALAPPDATA%\fetchloom` on Windows. `FETCHLOOM_CACHE` or `fetchloom settings set cache <folder>` picks another. Moving it moves nothing; the old folder stays until you delete it. Each sync registers its project with the cache, so `cache gc` frees only files no registered project needs. [cache](../commands/cache.md) explains `gc`, `drop` and `remove`.

## Placing a file in a project

Placing is putting a cached file where the project expects it. fetchloom tries three ways and takes the first that works. On Windows it tries a hardlink first for a read-only file, and a reflink next. Elsewhere the order is:

1. **Reflink.** A separate file that shares the cached file's blocks on disk until one side changes. It costs no space. Btrfs, XFS, APFS and ReFS can do it.
2. **Hardlink.** A second name for the very same file. It costs no space either. NTFS, ext4 and most other disks can do it.
3. **Copy.** A file with its own bytes. It works anywhere and costs the full size.

The sync's closing lines say which one happened. Here are the same three files placed on Btrfs, on ext4 and onto a drive other than the cache's:

```text
     Placed data/iris · 3 files cloned from the cache
     Placed data/iris · 3 files linked to the cache
     Placed data/iris · 3 files copied, 16.6 KiB
```

On ext4 you can see the second name. The project's file and the cache's object are one file with a link count of three here, the cache plus two projects:

```sh
ls -li data/iris/Iris.csv ../demo-cache/objects/60/0ac44f*
```

```text
52010692 -r--r--r-- 3 you users 5107 Dec  4 06:19 ../demo-cache/objects/60/0ac44f23c2e6e0ae37daac8ceb2baba4df963efa580eb31b3b576b28e34c55
52010692 -r--r--r-- 3 you users 5107 Dec  4 06:19 data/iris/Iris.csv
```

Same inode number (the disk's id for a file), same bytes. fetchloom never makes symlinks, the shortcuts that point to another path.

### Why placed files are read-only

A hardlink has one set of bytes and two names. Edit the file through the project's name and you've edited the cache's file, and with it every other project that links to it. So placed files are read-only. Two things can still happen. If you make one writable and edit it in place, you've changed the cache's file too, so the next sync puts the right bytes back and saves your version beside it as `.changed`. If you replace the file with one of your own, sync keeps your replacement and warns, and `fetchloom sync --force` puts the pinned bytes back. `fetchloom cache verify` checks the cache itself ([cache](../commands/cache.md#verify)).

If your analysis writes into its inputs, say so in `data.toml`:

```toml
[datasets.iris]
ref = "hf:datasets/scikit-learn/iris"
copy = true
```

After `fetchloom sync`, that dataset's files are writable reflinks or copies, never hardlinks, so an edit can't reach the cache. Sync keeps files you edit, as [how it works](how-it-works.md#sync-keeps-your-edits) says. Take `copy` out again and the next sync turns unchanged copies back into read-only links; files you edited stay. Keep your own results outside the data folder, and use `fetchloom exclude <path>` to leave a bad sample out for good.

## Links need one drive

A hardlink is a second name for a file, and a name can't point across drives. A reflink needs the two files on one drive too. So links work only when the cache and the project's data folder are on the same drive. On a laptop they usually are. On a cluster, home and scratch often aren't.

When they differ, fetchloom copies every file and says why:

```text
    Placing 3 files
     Placed data/iris · 3 files copied, 16.6 KiB
warning: the cache is not on the drive that holds data, so files were copied
  help: to link files instead, set FETCHLOOM_CACHE to a folder on the drive that holds data. see https://nikhil-yn-aix.github.io/fetchloom/user/concepts/cache-and-placement/#links-need-one-drive
```

The files are right, but each project takes the full size of its data again. Fix it by putting the cache on the project's drive:

```sh
export FETCHLOOM_CACHE=/path/on/the/projects/drive/fetchloom-cache
```

In PowerShell that's `$env:FETCHLOOM_CACHE = 'D:\fetchloom-cache'`, for the session; a folder outside your profile may warn `cache.foreign`, as [platforms](../guides/platforms.md#windows) explains. Or save it once with `fetchloom settings set cache <folder>`. [Clusters](../guides/clusters.md#keep-the-project-and-the-cache-on-one-drive) compares the choices. Some places never get links, however you arrange them: FAT and exFAT drives and a read-only cache. Folders that OneDrive or Dropbox sync never get hardlinks, but may still get reflinks or copies. On Linux, neither do files a teammate downloaded into a cache you share; [teams](../guides/teams.md#links-or-copies) says why. [Platforms](../guides/platforms.md) lists them.

## Where next

[Clusters](../guides/clusters.md) covers shared disks and quotas. [Platforms](../guides/platforms.md) covers drives that can't link. [Cache](../commands/cache.md) covers freeing space.
