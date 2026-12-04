# Archives

This page follows a zip, tar or 7z from the cache to its unpacked files, and explains the limits and checks that make unpacking a file someone else made safe.

## Why archives are special

A dataset's archive is two things to fetchloom. The archive file is pinned by SHA-256 like any file. Its *members* are pinned too, by one tree hash in `data.lock` (`unpacks_to`), so the lock stays small however many files are inside. The archive is a download; its members are what your code reads.

Unpacking is also where untrusted bytes meet your disk. An archive can claim `../../.ssh/config`, hold a link out of its folder, or expand kilobytes into terabytes. So one rule rules: **no member is published until the whole archive passes.**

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

The guard counts what is *written*, never what a header claims, because the header is the attacker's. The defaults stop bombs and allow real datasets, and only a person's environment or settings file can change them, never a `data.toml`, since a cloned project is someone else's input.

| Limit | Default | Setting |
|---|---|---|
| Entries, folders included | 10,000,000 | `FETCHLOOM_ARCHIVE_FILES` |
| Unpacked bytes | 16 TiB | `FETCHLOOM_ARCHIVE_SIZE` |
| Expansion ratio | 1000 to 1 | `FETCHLOOM_ARCHIVE_RATIO` |
| A path | 4,096 bytes | none |
| Free space | what the cache disk had at the start, shared by archives unpacking at once | none |

The ratio is checked after 4 MiB, so a small file of zeros doesn't trip it. Deflate can't exceed about 1032 to 1, so 1000 admits nearly all zip data while still stopping bzip2, xz and zstd bombs. The room check refuses an archive that won't fit before the disk fills, and `-y` doesn't lift it. Decoder memory is checked from the header before decoding starts.

## What is refused

- **Unsafe names.** Absolute paths, `..`, control characters, duplicates, and names that clash once case is folded or Unicode is normalised (NFC). The tree of names keeps memory growing with the bytes of the names, not with every folder above each path.
- **Entries that reach out.** Symlinks, devices, FIFOs, sparse tar entries, and hardlinks to anything but an earlier file in the same archive. That last case is legal in tar, so such a link unpacks to its target's bytes again at no extra cost.
- **Things that can't be checked.** Encrypted zip entries, encrypted 7z, unknown compression methods.

Names a system writes by itself, like `.DS_Store` and `__MACOSX/`, are dropped after passing the checks and told in one `Skipped` line. They're never in the tree.

## Formats that stay packed

fetchloom leaves rar packed and warns, naming the right tool for each system (`unrar` on Linux, `unar` on macOS, 7-Zip on Windows) in `unpack_elsewhere`. The one pure-Rust rar decoder that was tried missed the bar, and the C++ unRAR stays out of the process. Spanned zips and rar volumes also stay packed, with a hint. A 7z that uses PPMd is refused, because its crate's license isn't one the dependency policy allows.

## Split archives

Some sites store one archive as `big.tar.gz.000`, `.001`, and so on. `parts::split` finds those sets by name, checks the numbering the way `split` and 7-Zip write it, and `Input::Joined` reads them in order as one stream. The lock pins each part as a file and puts `unpacks_to` on the first. The cache keys the unpacked record by *all* the parts (`parts_key`), so a changed later part can't inherit the old files. A lone first part that isn't an archive is left packed with a warning, since its other parts may sit in another dataset.

## Shards

A dataset of `shard-0000.tar` ... `shard-2999.tar` unpacks to a file per sample, and each takes an inode that a cluster's quota counts. `shards` spots such a set and hints `--no-extract` *before* anything downloads, while the choice is still free. `members` tables in `data.toml` can name a glob such as `"shard-*.tar"` to keep some files from every shard. A filter never changes a pin, because every archive unpacks whole. It only chooses what's placed.

## Where the speed comes from

Each archive has its own writer threads (up to eight) that hash and write members while the reader decodes the next, and a large member is never held whole. An xz file in several blocks decodes on several threads. [Performance](performance/README.md) lists these with their costs.

## Where next

[Cache and placement](cache-and-placement.md) explains publishing and the tree record. [Security](security.md) puts the limits in the trust model. [Add data](../user/guides/add-data.md) covers archives from a user's side.
