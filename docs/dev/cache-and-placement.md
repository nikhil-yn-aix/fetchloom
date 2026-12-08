# Cache internals

This page follows a verified file from `partial/` to its place in a project: how the cache keeps it, how several runs and machines share one cache, how gc decides what to free, and how `place` puts it where your code reads it.

## Layout

The cache is one folder (`FETCHLOOM_CACHE`, or the platform's default). The table is the map. The `//!` comment at the top of `src/cache.rs` has a shorter one.

| Folder | Holds |
|---|---|
| `objects/` | One read-only file per SHA-256, in folders named by the first two hex digits, so no folder holds millions of files. |
| `partial/` | Unfinished downloads: the bytes, a record of them and a lock. 16 sub-folders. |
| `tmp/` | Finished files waiting to be published, and archive staging. |
| `urls/`, `stated/` | What each link served, and which bytes an MD5 stood for. Hints: losing one costs a request. |
| `unpacked/` | What each archive unpacked to, as a tree. |
| `projects/` | The projects that use this cache, so gc knows what to keep. |
| `changed/`, `keyed/`, `imported/` | Marks: objects found damaged, objects a credential came with, and objects imported from files nobody else can give back. |

A folder counts as a cache only if it holds fetchloom's tag file (`Signature: …`). Anything else must be empty, or hold only what a system leaves, before fetchloom adopts it. gc clears old files from `tmp/`, and it must never do that in a folder of yours named by mistake. The tag also tells backup tools to skip the folder.

## One object's life

1. **Claim.** `claim_pinned` (`src/cache/partial.rs`) takes a lock on the partial, keyed by the pinned SHA-256 when there is one. That key means any link to the file continues the bytes another link left, such as a dead mirror's. An unpinned download claims by URL. After getting the claim the downloader looks in the cache *again*: another run may have published while it waited. A miss before the claim is not permission to fetch.
2. **Write.** `PartialWriter` hashes every byte as it arrives and checkpoints about once a second. A body of `SMALL_BODY` (256 KiB) or less, sent whole from its first byte, waits in memory until it has all arrived. Then `Net::whole_small` opens, writes and finishes the partial in one blocking call. A small body that is still arriving after a second is written and checkpointed like any other. [Network](network.md#resume) explains resume.
3. **Seal.** The finished file is made read-only and dated just past its *birth time*, so one `stat` later can tell that a file may have been edited through a hardlink. A modification time over two seconds past birth (FAT rounds up that far) makes fetchloom rehash the file. It's a trigger, not proof. [Decisions](decisions.md#date-each-object-by-its-birth) has the case.
4. **Publish.** The file is flushed, then given its hash name by a hardlink that fails if the name is taken. Disks without hardlinks (FAT, exFAT) use a rename that refuses a taken name. A disk with neither uses a plain rename, safe only because the name *is* the hash: replacing swaps identical bytes.
5. **Check.** `verify` compares size and SHA-256 with the pin. A mismatch is `integrity.mismatch` and the file is never placed.

From here the cache is trusted *by name*. `cache verify` rehashes everything and marks damage in `changed/` without deleting, so placed hardlinks to it get checked too.

### Flushing a thousand small files

A file must be on disk before it takes its name, because later runs trust names. Flushing each of ten thousand small files costs more than downloading them. So for a run of more than `MOST_FLUSHED_ALONE` downloads on Linux, `Cache::defer_downloads` holds finished files under their partial names. For every `GROUP` files (fewer if the process may hold fewer open), one `syncfs` flushes the group and `publish_downloads` names them. A slow group is published after a second anyway (`publish_due`), so another run isn't kept waiting. A power cut loses unnamed partials, never a named object with missing bytes. Up to `MOST_FLUSHED_ALONE` downloads flush each file alone, since `syncfs` also waits for every other program's writes on the disk.

## Sharing a cache

A lab cache is one folder many people write. Three rules make that safe:

- **No links, ever.** Every open goes through `src/volume.rs` (`open_unfollowed`, `read_unfollowed`), with folders held by handle from the cache root, so a planted link leads nowhere.
- **Records are vouched for.** When others may write the cache (`others_write`), a `urls/` record counts only for the bytes `data.lock` pins for its link (`vouched_url_record`). A `get` pins nothing, so it keeps records in `urls/user-<uid>/`, private to that user.
- **Permissions follow the group.** `src/cache/sharing.rs` gives the group what the owner has on every folder and file a run makes, whatever the umask.

## Taking bytes from elsewhere

Before any download, `fetch::mirrors::fill` looks for each missing pin in the project's data folder (a copied project brings its files), other tools' caches (`reuse`), then [mirrors](../user/guides/teams.md), then the source. Each copy goes through `Cache::copy_in`: a reflink where the disk has one, else a copy, hashed as it's made and kept only if it equals the pin. Nothing is *linked*: a link would let a later edit to the original file reach every project.

## What gc keeps

`cache gc` frees what no registered project needs. A project registers after its first sync. gc reads each registered `data.toml` and `data.lock` to find the needed objects, including the archive members a project's `members` tables keep. A project whose manifest is gone is stale and needs nothing. A project on a missing disk stops gc, since gc can't tell what it needs.

- **A day's grace.** Unneeded objects and partials wait out a grace period of a day (`GRACE`) unless `--now`. A run that finished a download a moment ago isn't racing gc.
- **One lock.** A command that opens the cache holds `gc.lock` shared, except dry runs and caches on a read-only root or a disk without locks, which go unlocked. gc takes it exclusive, so it never frees an object a run found and is about to place. If gc can't, it refuses.
- **Imports ask first.** An import's bytes exist nowhere else, so `--now` frees them only after a yes.

## Placing

`Placer` (`src/place.rs`) tries a reflink, then a hardlink, then a copy. On Windows, for a read-only file, `Placer::put` tries the hardlink first, since a ReFS clone costs a copy there. [Decisions](decisions.md#place-by-reflink-then-hardlink-then-copy) says why in that order, and why never a symlink: it dangles when gc frees an object.

A copy is flushed before it takes its name, in one `syncfs` for a placement of more than `MOST_FLUSHED_ALONE` files on Linux. A hardlink isn't: it writes no block. A Linux clone is flushed like a copy, since a crash can empty a clone whose blocks the filesystem hasn't committed. The one exception is a clone of a cache object on XFS, which takes its name at once: the object's blocks were flushed before it took its name, and XFS recovers the clone before the rename that names it. `Placer::names_clones_unflushed` asks `statfs` on the clone's own folder, so a nested mount answers for itself. `Placer::copy_file` clones a project file whose bytes may not be on disk yet, so that clone keeps the flush on every filesystem. [Decisions](decisions.md#name-a-clone-without-a-flush-only-on-xfs) says why only XFS.

A `Placer` remembers what a disk refused, and skips hardlinks where they'd do harm: for a writable file, in a folder a sync client owns (OneDrive, Dropbox, iCloud Drive, Google Drive), and on a volume that can't remove a read-only file, as ReFS 3.7 can't. Both links need the cache and the project on one drive; the user guide's [Links need one drive](../user/concepts/cache-and-placement.md#links-need-one-drive) says what people see when they aren't.

How `sync` decides per file is `decide` (`src/cli/sync/arrange.rs`), returning an `Action`. The main ones are `Keep`, `Place`, `Replace`, `Adopt` a file that already holds the pinned bytes and `Leave` one you edited; the enum lists the rest. Three habits keep a cut-short run recoverable:

- A copy is made as a hidden `.fetchloom-<hex>.copy` and named with a no-clobber rename, so nobody sees a half-written file.
- `--force` first moves what it replaces aside (`move_aside_to`), and moves it back (`move_back`) if placing fails.
- `write_ahead` records the state *before* removals, so a run killed midway doesn't look like someone deleted a file.

## NFS

An NFS client remembers that a name was missing for its attribute time, 30 s by default. When another machine made a folder a moment ago, `mkdir` says it exists while `lstat` says it doesn't. `src/volume/fresh.rs` *opens* the folder, which asks the server and drops the stale answer (a `stat` doesn't), and a run that waited on another run's download calls `Cache::ask_afresh` before looking for the object. gc refuses on a mount where its exclusive lock can't be taken. Users read the advice in [Clusters](../user/guides/clusters.md).

## Invariants

- An object is published only under the hash its bytes have.
- A hardlinked object is never made writable for an edit. Every name shares the bytes.
- A failed read of a damage mark is an error, never permission to place doubtful bytes.

## Where next

[Archives](archives.md) covers what unpacking adds to the cache. [Security](security.md) covers shared-cache trust. [Performance](performance/README.md) covers batch flushing and placement costs. [Decisions](decisions.md) has the reasons behind the three-way placing order and no-clobber publishing.
