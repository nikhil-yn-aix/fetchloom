# Decisions

These are the choices a newcomer asks about first, each with a concrete case, the reason, what it costs, and what would make us look again. The headings are stable: other pages link to them, and a decision that is replaced stays here, with a line under its heading that reads `Replaced by` and links its successor.

- Data: [identity by SHA-256](#files-are-identified-by-sha-256-and-size), [three files](#the-wish-the-finding-and-the-local-facts-are-three-files), [resolve only what drifted](#resolve-only-what-drifted), [archive trees](#an-archive-is-pinned-by-one-tree-hash), [exclude in data.toml](#exclude-is-a-pattern-in-datatoml-not-a-deletion)
- Disk: [placing order](#place-by-reflink-then-hardlink-then-copy), [no-clobber publishing](#publish-by-a-name-that-refuses-a-taken-name), [birth-time dating](#date-each-object-by-its-birth), [batched flushing](#flush-a-group-of-small-files-once), [unflushed XFS clones](#name-a-clone-without-a-flush-only-on-xfs), [keep your edit](#keep-an-edited-file-and-move-it-aside-before-replacing)
- Network: [split when slow](#split-a-download-only-after-it-proves-slow), [waiting for the network](#wait-for-a-lost-network-without-spending-tries), [silence, not total time](#limit-silence-not-total-time)
- Trust: [mirrors from settings](#mirrors-come-from-settings-never-from-datatoml), [ask without a key first](#ask-without-a-key-first), [one host, one key](#a-key-goes-to-its-own-host-and-port-only), [never follow links](#never-follow-a-link-below-a-root), [reuse reads, never links](#reuse-other-caches-by-copying-never-linking)
- Interface: [answer and story](#stdout-is-the-answer-stderr-is-the-story), [stable kinds and a harmless fix](#stable-error-kinds-and-a-fix-that-cant-hurt), [settings read once](#settings-are-read-once-in-one-order)
- Build: [rar stays packed](#rar-stays-packed), [own S3 signing](#sign-s3-requests-in-the-crate), [TLS through ring](#tls-through-ring-for-now), [releases start as drafts](#releases-start-as-drafts)

## Files are identified by SHA-256 and size

**Context.** A paper's `data.csv` sits at three URLs today: Zenodo, a mirror, and a lab share. Tomorrow one of them serves different bytes under the same name.

**Choice.** A file *is* its SHA-256 and size. URLs are only ways to fetch it. The cache stores objects by hash; `data.lock` pins hashes; every byte from any route (network, mirror, other tools' caches) must hash to the pin before it is kept. A source that states no hash gets its file downloaded once to learn one.

**Cost.** A first pin of a hashless source costs a full download. A lock can't say "latest" for a moving link; it says "these bytes".

**Revisit if.** A source offers a stronger identity cheaper than a full read, such as a signed manifest.

## The wish, the finding and the local facts are three files

**Context.** You edit `data.toml` by hand, a teammate pulls and syncs, and your laptop's disk timestamps differ from theirs.

**Choice.** `data.toml` says what you want, `data.lock` records what was found, and `.fetchloom/state` records what this machine did. Each answers a different question and changes for a different reason. Mixing the wish with the finding would make every edit look like a fresh resolution; putting local facts in the lock would put your timestamps in git.

**Cost.** Three files to explain, and `.fetchloom/state` can be lost. It's treated as observations: missing state is recovered by hashing, while a broken pin can't be guessed.

**Revisit if.** Lost or broken state shows up in more than a few bug reports.

## Resolve only what drifted

**Context.** A clone's `sync` should not ask Hugging Face anything. Adding one dataset to a project of 50 should not re-resolve the other 49 and risk pinning newer data.

**Choice.** Each lock entry carries a `spec`, a hash of `ref`, `select`, `exclude` and `web_page` when it is set (`lock::spec`). `Locked::drift` compares it. A match keeps the entry with no request. Only changed entries resolve again, and an upgrade is explicit.

**Cost.** The spec's inputs are a contract. Add an input that decides what is downloaded and old locks resolve again.

**Revisit if.** A new `data.toml` key changes what is fetched. That key joins the spec in the same change.

## An archive is pinned by one tree hash

**Context.** A zip holds 100,000 members. Listing each in `data.lock` would make the lock huge and every merge a conflict.

**Choice.** The lock pins the archive file and one `unpacks_to` hash over the sorted member paths, sizes and digests. The cache keeps the full member list under `unpacked/`. Member filters in `data.toml` don't touch the spec, so every project unpacks the whole archive and the tree stays one hash for everyone.

**Cost.** Unpacking is all-or-nothing, and a lone missing record means unpacking again.

**Revisit if.** Partial extraction of huge archives becomes common.

## Exclude is a pattern in data.toml, not a deletion

**Context.** A person deletes a bad sample file. The next `sync` puts it back, and their teammate never knew.

**Choice.** `exclude` writes a pattern into `data.toml`. It travels with the project, so every clone leaves the file out, and deleting the line brings it back. It asks no server. It refuses patterns that would leave a dataset empty or move a kept file.

**Cost.** One more key to learn, and a dataset can't be excluded down to nothing.

**Revisit if.** People want per-machine exclusions.

## Place by reflink, then hardlink, then copy

**Context.** Ten projects use the same 20 GB dataset. Ten copies cost 200 GB.

**Choice.** Try a reflink (shares blocks until one side changes: safe), then a hardlink (a second name: free, but an in-place edit reaches the cache), then a copy. [Cache internals](cache-and-placement.md#placing) gives the one exception, for Windows. `Placer` remembers what a disk refused. Symlinks are never used: they dangle after gc and Windows needs privilege for them. Hardlinks are skipped for writable placements, in folders a sync client owns, and on volumes that can't remove a read-only file.

**Cost.** On FAT and across drives, a copy. Hardlinks need sealing and `changed/` marks to catch edits through them.

**Revisit if.** A platform gains cheap, safe sharing with isolation.

## Publish by a name that refuses a taken name

**Context.** Two runs finish the same file at once.

**Choice.** An object takes its hash name by a hardlink that fails if the name exists. Disks without hardlinks (FAT, exFAT) use a rename that refuses to replace. Only a disk with neither uses a plain rename, which is safe there because the name is the verified hash: replacing swaps identical bytes. Never check and then rename; the object published in between would lose its name. A person's files never get a replacing rename.

**Cost.** A few platform-specific syscalls.

**Revisit if.** All supported platforms get a no-replace rename.

## Date each object by its birth

**Context.** A script saves into a placed hardlink with `df.to_csv`. The cache's copy changes, and every project sharing it holds the edit.

**Choice.** Sealing sets an object's modification time just past its birth time. A time more than two seconds past birth (FAT rounds up by that much) is a sign of "written since sealing", and one `stat` finds it with no per-object record. It triggers a rehash and is not proof of an edit. NFS 4.2 servers with delegated timestamps may stamp the file later; the "just past" margin lets those servers keep the sealed time.

**Cost.** On filesystems without birth time, only the other checks remain: an object with no birth time never triggers the rehash.

**Revisit if.** Filesystems stop reporting birth time.

## Flush a group of small files once

**Context.** Ten thousand 4 KiB files. An `fsync` each costs more than the download.

**Choice.** For a run of more than `MOST_FLUSHED_ALONE` downloads on Linux, finished files wait under their partial names and one `syncfs` flushes each group, then they take their names. Up to that many, each flushes alone. [Cache internals](cache-and-placement.md#flushing-a-thousand-small-files) has the numbers.

**Cost.** Complexity in `src/cache/deferred.rs`, and a power cut loses unnamed partials.

**Revisit if.** A cheaper per-file durability primitive appears.

## Name a clone without a flush only on XFS

**Context.** A new project takes 1,000 cached files as reflinks on XFS. A Linux clone waited for a flush before it took its name, since a crash can empty a clone whose blocks the filesystem hasn't committed. That flush was one `syncfs` of the whole filesystem, on the critical path of every such sync.

**Choice.** A clone of a cache object on XFS takes its name without a flush, as a hardlink does. It writes no block of its own, since the object's blocks were flushed before the object took its name. XFS commits the clone and the rename that names it through one ordered log, and recovery replays a prefix of that log, so a recovered name means a recovered clone. Every other filesystem keeps the flush: btrfs, whose tree log doesn't promise that order, and NFS, overlayfs, OCFS2, bcachefs and any filesystem fetchloom can't identify, where it isn't proven. `Placer::copy_file` keeps the flush everywhere, because it clones a project file that may hold unflushed bytes. [Cache internals](cache-and-placement.md#placing) has the mechanism.

**Cost.** A `statfs` per clone, and trust in XFS's log order. A crash test on Linux 7.0 backs it: XFS on a loop image under `dm-log-writes`, a cache of 1,000 objects, six of them 64 to 256 MiB in up to 162 extents. They were placed as reflinks into a new project, then 8,000 of them into another, then 8,000 more while another program forced the log every 100 ms. The log was replayed to 1,609 points, every entry across each placement and its state flush, and at each point every named file hashed to its pin, including nine states with only some files named. Seventeen shutdowns of XFS without a log flush, during and right after placing, gave the same.

**Revisit if.** A crash test shows another filesystem recovers a clone before its name, or XFS stops logging a clone before the rename that follows it.

## Keep an edited file and move it aside before replacing

**Context.** You added a column to `data/iris/Iris.csv`. A teammate bumps the pin and you sync.

**Choice.** Sync keeps a file whose bytes no longer match, and says so. `--force` moves it aside under a hidden name (`move_aside_to`), puts the pinned file in place, then deletes the aside only after every replacement is in. If placing fails, it moves it back. State is written before any removal (`write_ahead`).

**Cost.** A hidden `.old` name can linger after a killed run. If the run placed nothing yet, the next sync moves it back; if it already placed the new pin, the next sync keeps the `.old` and warns, so nothing is lost.

**Revisit if.** People report losing an edit that `--force` moved aside, or ask for a backup folder.

## Split a download only after it proves slow

**Context.** A 2 GB file on a lossy link crawls on one connection. On a fast link, extra connections only add overhead.

**Choice.** Start with one stream. Split only when it stays slow, and only with proof the pieces are one version. A large file splits once it is slow. A small one splits once it is slow and the rest would still take 10 s, which a few more streams cut short on a lossy link. A stream still speeding up isn't slow yet: a connection far from its server starts slow for seconds, and splitting it then makes every new stream start slow too. [Network](network.md#splitting) has the thresholds.

**Cost.** The first seconds of a slow file run on one stream, at least two windows of them, and a slow small file can use all of its host's slots, so a server sees up to four range requests for a file of a few MiB.

**Revisit if.** Servers commonly sign range requests so version proof is cheaper.

## Wait for a lost network without spending tries

**Context.** Your wifi drops for 40 seconds mid-download. Five retries burn in seconds and the download fails.

**Choice.** A try that failed for a reason *this machine* gave, while no host has answered, doesn't spend a try. The request waits, longer for a person at a terminal than for a script. [Network](network.md#when-the-network-goes-away) has the rest.

**Cost.** A real long outage delays failure by minutes at a terminal.

**Revisit if.** Waiting hides outages from people who want fast failure.

## Limit silence, not total time

**Context.** A 50 GB download legitimately takes hours.

**Choice.** The only timeout on a body is idle time between chunks (30 s by default). There's no total deadline. A transfer that keeps producing bytes can finish.

**Cost.** A trickle that never quite stalls can run for a very long time.

**Revisit if.** A minimum-rate rule proves more useful than an idle one.

## Mirrors come from settings, never from data.toml

**Context.** You clone a stranger's project. Its `data.toml` could name a mirror at a host of its choosing.

**Choice.** Mirrors come from settings, `FETCHLOOM_MIRRORS` or `--mirror`. A mirror is asked by SHA-256 alone and can withhold bytes but never change them, because every file is checked against its pin.

**Cost.** A team has to share its mirror setting by hand or in a settings file.

**Revisit if.** A signed way to recommend a mirror appears.

## Ask without a key first

**Context.** A cloned `data.toml` names `s3://attacker-bucket/`. Its owner can log the key id of any signed request.

**Choice.** A bucket, container or Drive folder is asked without credentials first. Only buckets *you* listed (`s3_buckets`, `gcs_buckets`, `azure_containers`, `drive_folders`) get a key, and only after a refusal. A public bucket never sees one.

**Cost.** One extra refused request before a private bucket works, once per run.

**Revisit if.** Providers offer a safe way to prove a bucket belongs to you.

## A key goes to its own host and port only

**Context.** A download redirects from `github.com` to a storage host.

**Choice.** A key goes over https to its host and port, never after a redirect leaves it. Plain http goes only to loopback or an `allowed_origins` origin. [Security](security.md#credentials) has the exceptions. Binding to the port avoids the bug behind curl's CVE-2022-27776.

**Cost.** Some sites that sign in across hosts need their exceptions written in.

**Revisit if.** A site's sign-in flow needs an exception of its own.

## Never follow a link below a root

**Context.** Someone with write access to a folder plants a symlink where fetchloom is about to write.

**Choice.** Every open goes through `src/volume.rs`: no link followed, no placed or published file replaced, handles held from the root down. Only the writer of `data.toml` and `data.lock` replaces a file, in one step. [Security](security.md#paths-and-quoting) says how placement does it.

**Cost.** More code than `fs::write`, and different code per platform.

**Revisit if.** The standard library offers the same guarantees.

## Reuse other caches by copying, never linking

**Context.** You already have 40 GB in Hugging Face's cache.

**Choice.** `reuse` reads Hugging Face's and kagglehub's caches and any folder the `reuse` setting names, clones or copies a file into the cache, and keeps it only if it hashes to the pin. A link would let a later edit of the other tool's file reach the cache.

**Cost.** A copy where the disk can't clone.

**Revisit if.** Other tools' stores become immutable by contract.

## Stdout is the answer, stderr is the story

**Context.** `data=$(fetchloom path iris)` must work while progress bars draw.

**Choice.** stdout carries the answer and nothing else: a path, a table, one `--json` document. Progress, steps, hints, warnings and errors go to stderr, drawn by one renderer in `src/output.rs`.

**Cost.** Everything printable has to pick a stream.

**Revisit if.** A command has to print a second thing on stdout. That is a `schema` bump, and [Stability](../user/stability.md) says what one promises.

## Stable error kinds and a fix that can't hurt

**Context.** A coding agent ran a failed command's suggested `fix` unread, and the fix was `fetchloom remove notes`.

**Choice.** Errors have stable kinds (`network.unreachable`) with fixed exit codes. JSON's `fix` holds only commands `Command::harmless` allows: nothing that deletes, overwrites, repins or says `--yes`. A `--locked` run offers no fix that writes `data.lock`.

**Cost.** Some useful commands never appear as a fix.

**Revisit if.** A command's harm profile changes.

## Settings are read once, in one order

**Context.** A shared server needs settings that last without exported variables, and a run mustn't change its mind halfway.

**Choice.** One precedence: a `FETCHLOOM_*` variable, then the settings file, then the `resources` level, then the machine, then the default. `fetchloom settings` shows where each value came from. Everything is read into `Settings` at the start.

**Cost.** Adding a setting touches several places.

**Revisit if.** Reading late becomes necessary for a feature.

## Rar stays packed

**Context.** A dataset ships `data.rar`.

**Choice.** fetchloom unpacks zip, tar and 7z in-process. For rar it warns, and names `unrar`, `unar` or 7-Zip for the system. The one pure-Rust decoder tried missed the bar, and the C++ unRAR stays out of the process.

**Cost.** A manual step for rar users.

**Revisit if.** A decoder passes the same review as the others.

## Sign S3 requests in the crate

**Context.** Private S3 buckets need request signing, and the AWS SDK brings its own HTTP stack and many crates.

**Choice.** A small signer of AWS signature v4 (`src/net/sign.rs`) on `hmac` and `sha2`, tested against AWS's published examples. When no variable or profile gives keys, it asks the AWS CLI (`aws configure export-credentials`), so the CLI's own sign-in rules apply.

**Cost.** We own the signing code and its edge cases.

**Revisit if.** An SDK appears that's light and passes cargo-deny's allow list (`.config/deny.toml`).

## TLS through ring, for now

**Context.** rustls offers two crypto providers. ring is pure Rust and assembly; aws-lc-rs wraps a C library. Since rustls 0.23.48, ring's provider is deprecated because it has no post-quantum key exchange (X25519MLKEM768), which aws-lc-rs has and browsers use.

**Choice.** Every client takes its provider from `tls_provider()` in `src/net.rs`, which is ring's. Switching means a C and assembly build on every release target, musl and Windows arm64 included, and a release is no time to debug those.

**Cost.** Key exchange is classical. Someone who records a download today could read it once a large enough quantum computer exists. Most of what fetchloom fetches is public, but tokens travel in those connections too.

**Revisit if.** Right after 0.1.0: try aws-lc-rs on every target in CI and measure the binary and handshake cost. Sooner if ring gains ML-KEM.

## Releases start as drafts

**Context.** A tag could publish broken packages to PyPI and crates.io, which can't be unpublished.

**Choice.** A tag builds everything, attests it, and creates a draft. A person downloads each file, checks the checksums and every attestation against the release workflow and tag, then publishes the draft. Only then does `publish.yml` send anything to a package index, and each index environment waits for approval.

**Cost.** A manual step per release.

**Revisit if.** The checks become fully automatic and reliable enough to trust unattended.

## Where next

[Architecture](architecture.md) shows the rules in the code's flow. [Security](security.md) and [Cache internals](cache-and-placement.md) carry the reasoning at length. [Testing and releasing](testing-and-releasing.md) has the release steps.
