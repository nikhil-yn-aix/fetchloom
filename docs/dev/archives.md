# Archives

This page follows a zip, tar or 7z from the cache to its unpacked files, and explains the limits and checks that make unpacking a file someone else made safe.

## Why archives are special

fetchloom pins an archive at two levels. The archive file is pinned by SHA-256 like any file. Its *members* are pinned too, by one tree hash in `data.lock` (`unpacks_to`), so the lock stays small however many files are inside. The archive is a download; its members are what your code reads.

Unpacking is also where untrusted bytes meet your disk. An archive can claim `../../.ssh/config`, hold a link out of its folder, or expand kilobytes into terabytes. So one rule holds: **no member is published until the whole archive passes.**

## The flow

```text
by_name   the file's name says "archive?"   .tar.gz .tgz .zip .7z ...
detect    the bytes decide the decoder      a wrong extension can't pick one
reader    zip / tar / 7z, member by member
guard     names, entry kinds, byte counts   one Guard for every format
staging   locked folder, 16 sub-folders     Writers hash and seal each member
publish   only if the whole archive passed  then record the tree under unpacked/
```

`by_name` (`src/archive.rs`) chooses candidates by name alone, so every machine decides the same from a listing. `.xlsx` and `.npz` are zips inside but stay whole, because they're documents, not folders. `detect` then reads the bytes, and a misleading extension can't force a decoder.

Members stream through a `Guard` (`src/archive/guard.rs`) into `Writers` (`src/archive/store.rs`), which hash each member as it's written and seal it read-only in a locked staging folder. Only when the last entry has passed is anything published into `objects/`. A refused archive leaves nothing under a hash, though its packed bytes may stay in the cache.

The tree is every member's path, size and digest, sorted and hashed. The cache keeps the full list under `unpacked/`, and the lock keeps the hash. If a later sync finds a different tree for an intact archive, it fails rather than quietly changing the pin.

## Limits

The guard counts what is *written*, never what a header claims, because the header is the attacker's. The expansion ratio also counts bytes decoded and discarded. The defaults stop archive bombs but allow real datasets. Only a person's environment or settings file can change them, never a `data.toml`, since a cloned project is someone else's input.

| Limit | Setting |
|---|---|
| Entries, folders included | `FETCHLOOM_ARCHIVE_FILES` |
| Unpacked bytes | `FETCHLOOM_ARCHIVE_SIZE` |
| Expansion ratio | `FETCHLOOM_ARCHIVE_RATIO` |
| A path (4,096 bytes) | none |
| Free space | none: what the cache disk had at the start, shared by archives unpacking at once |

[Environment](../user/reference/environment.md) has the defaults.

The ratio is checked after 4 MiB, so a small file of zeros doesn't trip it. Deflate can't exceed about 1032 to 1, so 1000 admits nearly all zip data while still stopping bzip2, xz and zstd bombs. The room check refuses an archive that won't fit before the disk fills, and `-y` doesn't lift it. The refused archive is then read to its end without writing (`files_take` in `src/archive.rs`, `decompresses_to` for one compressed file), so the error can say what its files take. No source states that before the download, so the space check before it counts an archive's files as no larger than the archive and says so. Decoder memory is checked from the header before decoding starts.

## What is refused

- **Unsafe names.** Absolute paths, `..`, control characters, duplicates, and names that clash once case is folded or Unicode is normalized (NFC). The tree of names keeps memory growing with the bytes of the names, not with every folder above each path.
- **Entries that reach out.** Symlinks, devices, FIFOs, sparse tar entries, and hardlinks to anything but an earlier file in the same archive. That last case is legal in tar, so such a link unpacks to its target's bytes again at no extra cost.
- **Things that can't be checked.** Encrypted zip entries, encrypted 7z, unknown compression methods.

Names a system writes by itself, like `.DS_Store` and `__MACOSX/`, are dropped after passing the checks and reported in one `Skipped` line. They're never in the tree.

## Formats that stay packed

fetchloom leaves rar packed and warns, naming the right tool for each system (`unrar` on Linux, `unar` on macOS, 7-Zip on Windows) in `unpack_elsewhere`. [Decisions](decisions.md#rar-stays-packed) says why. Spanned zips and rar volumes also stay packed, with a hint. A 7z that uses PPMd is refused, because its crate's license isn't on cargo-deny's allow list (`.config/deny.toml`).

## Split archives

Some sites store one archive as `big.tar.gz.000`, `.001`, and so on. `parts::split` finds those sets by name, checks the numbering the way `split` and 7-Zip write it, and `Input::Joined` reads them in order as one stream. The lock pins each part as a file and puts `unpacks_to` on the first. The cache keys the unpacked record by *all* the parts (`parts_key`), so a changed later part can't inherit the old files. A lone first part that isn't an archive is left packed with a warning, since its other parts may sit in another dataset.

## Shards

A dataset of `shard-0000.tar` ... `shard-2999.tar` unpacks to a file per sample, and each takes an inode that a cluster's quota counts. `shards` spots such a set and hints `--no-extract` *before* anything downloads, while the choice still costs nothing. `members` tables in `data.toml` can name a glob such as `"shard-*.tar"` to keep some files from every shard; a filter never changes a pin, since every archive unpacks whole.

## A file sent zipped

Kaggle sends a large dataset file as a zip of only that file ([Network](network.md#a-file-sent-zipped)). `src/archive/sole.rs` takes it out, and checks the whole zip before anything comes out:

- The central directory lists exactly one entry, named as the file is (its path in the dataset, or its last part).
- The local header agrees with it on the name, flags, method, CRC-32 and sizes, the zip64 ones included, and the file's bytes start the zip and end where the directory starts. A zip with a data descriptor is checked against the descriptor.
- Only stored and deflated entries come out, and never an encrypted one.

The file then goes through the same `Guard` as any archive (`Unpacking::Zipped`), so these all hold:

- the archive limits from the settings;
- the room the cache's disk had free, with the zip counted once: room measured as the file starts coming out already leaves the zip out, while room another unpack measured earlier still includes it;
- a stop.

A size Kaggle lists only plans the download; a pinned size must be the one the zip states, which caps the file exactly. The CRC-32 and the exact size are checked as the bytes come out, and the pin once they're in.

## Where the speed comes from

Each archive has its own writer threads, so hashing and writing members overlap with decoding the next. [Performance](performance/README.md#archives) lists the details and their costs.

## Where next

[Cache internals](cache-and-placement.md) explains publishing and the tree record. [Security](security.md) puts the limits in the trust model. [Add data](../user/guides/add-data.md) covers archives from a user's side.
