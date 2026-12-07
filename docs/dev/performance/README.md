# Performance

This page lists each optimization: what it does, why it's there, and what it costs. It ends with how to measure a change, so a speed claim comes with evidence.

Each entry gives its reason and its cost. The measured gains come from the 0.1.0 benchmark run, and they go into [Benchmarks](benchmarks.md). [How the benchmark works](method.md) explains how it is built and why its numbers can be believed. A few facts below come from comments in the code, and each names the file.

## The ground rules

- **Work first, time second.** The cheapest request, copy or hash is the one not made. Most wins below are about *not doing* something.
- **Never trade the check for speed.** Every optimization keeps the rule that a file is the pinned one only if it hashes to the pin. [Architecture](../architecture.md#rules-that-hold-everywhere) lists the rules.
- **A change stays only if it wins.** A/B it against the plain build (below). Keep it if the gain clears its threshold, with no regression elsewhere.
- **No timing assertions in tests.** Tests count work (requests, downloads, copies) so a slow runner can't fail one.

## Do nothing, quickly

**Settled sync.** When `data.toml`, `data.lock` and every placed file are as the last complete sync left them, `sync` stats each file and prints "nothing to do". `settled_plain` even skips parsing `data.toml` when its text hashes the same. *Why:* most `sync` calls change nothing, and a project of 100,000 files shouldn't pay to find out. *Cost:* a `.fetchloom/state` to keep right, and rules for when it may vouch (a file must look exactly as recorded, from before the state was written). <!-- number from the benchmark -->

**Resolve only what drifted.** A lock entry's `spec` hash lets an unchanged dataset skip resolving its source. *Why:* a fresh clone's sync needs no request to know what to fetch. Files the cache lacks still download. *Cost:* the spec's inputs are a contract. <!-- number from the benchmark -->

**Commands that name datasets read only those.** `path iris` reads iris's pins, records and folder, and plans the datasets whose folders meet it, so a clash is still found. *Why:* `path` is called in loops by scripts. *Cost:* one more way a command can read less than the whole project. <!-- number from the benchmark -->

**A per-run metadata memo.** `Api` keeps successful answers for the run, capped at a sixteenth of the memory setting and 4,096 entries. *Why:* many files in one dataset ask the same listing. *Cost:* memory, bounded; nothing is persisted. <!-- number from the benchmark -->

## Bytes in

**Hash as the bytes arrive.** `PartialWriter` feeds a `HashPipe` that hashes on its own thread (inline for a known size of 1 MiB or less). The prefix hash is saved at each checkpoint. *Why:* no second pass over a large file, and nothing is believed because of where it came from. *Cost:* a thread and a bounded queue (1 to 16 batches of 1 MiB, shared across downloads). When a source also needs MD5, a second lane takes it if a CPU slot is free. <!-- number from the benchmark -->

**SHA-256 through `ring`.** *Why:* `sha2` finds SHA instructions through `cpufeatures`, which can't see them on arm64 Windows, so it hashed in software there. *Cost:* a second hashing crate in the tree (`sha2` stays for S3 signing and tests). The comment on `Hasher` in `src/digest.rs` says why. <!-- number from the benchmark -->

**Hash buffers sized to the file, starting at a page.** A buffer up to 1 MiB, never more than the file needs. *Why:* zeroing 1 MiB for every small file cost more than hashing it, and a buffer that begins a page-plus-16 bytes in made kernel copies slow on some CPUs. *Cost:* a small buffer helper (`digest.rs`). <!-- number from the benchmark -->

**Several connections per host, and splitting a slow file.** A few to a host and more in all ([environment](../../user/reference/environment.md) has the defaults); a slow large file splits across streams, and so does a slow small one with 10 s or more left: on the lab's poor link (300 ms round trip, 3% loss) one stream of a 3 MiB file ran at about 50 KB/s, and splitting by time took s1 from 86.4 s to 38.4 s, 0.44x over 60 interleaved pairs (interval 0.40 to 0.52, faster in all 60) on a musl release build in this repository's lab. A resume after a hard kill (s14) and 49 small files (s2r) showed no clear difference either way. *Why:* one connection queues every body behind the slowest on a lossy link; extra connections only add overhead on a fast one, so splitting waits for proof of slowness. The comment on `SLOW` in `src/net/download/split.rs` records one case each way: a live server at 5.6 MB/s finished a third later when split, while a lossy 0.25 MB/s link finished in half the time. A stream is judged only once it stops speeding up: Kaggle's 17.2 MB zip over a 300 ms round trip took 15.9 s when its first 2 s, still opening up, decided to split, and 10.3 s when the stream was left to speed up (0.65x, 6 interleaved rounds, all faster). On the poor link that waits a window more: 1.16x the first-window rule by median over 8 rounds, which the link's noise leaves unsettled (interval 0.84 to 1.73), and still 0.44x of one stream, all 8 faster. *Cost:* connections the host sees, a few seconds on one stream first, and a retry rule when parts disagree. [Network](../network.md#splitting) has the mechanism. <!-- number from the benchmark -->

**Kaggle's stored zip.** A Kaggle dataset file is asked for as the zip Kaggle stores, and taken out once the zip is in, with write-back started every 8 MiB of the file ([Network](../network.md#a-file-sent-zipped)). *Why:* a large text file's zip is about a third of it, so a slow link moves a third of the bytes: the 52.9 MB wine-reviews csv comes as a 17.2 MB zip. On a musl release build against a local server of the real files (a loaded shared machine, 10 interleaved rounds each), it took 0.39x the wall time on a link capped at 4.3 MB/s (5.2 s against 13.0 s, all 10 faster) and 0.83x at 40 MB/s, this machine's rate to Kaggle's storage (7 of 10 faster). *Cost:* inflating and writing the file after the zip arrives. Over a link of about 1 GB/s it took 1.29x (0.97 s against 0.76 s), and on that link with a parallel writer flushing 1 GiB at a time to the same disk, 1.45x, which varied from 2 to 15 s a run. Inflating while the zip arrives won by median in every condition, 0.87x on the capped link, but beat inflating after in only 7 of 10 and 5 of 10 rounds under disk load, short of the 8 its A/B set, so it isn't built. A zip is never flushed, and a file Kaggle sends whole (a small one) costs nothing more.

**No closing resume record for a small download.** A download of 1 MiB or less from its first byte skips it. *Why:* it finishes before the record would help. *Cost:* it still checkpoints if it turns out slow. <!-- number from the benchmark -->

**A small body in one hop.** A body of `SMALL_BODY` (256 KiB) or less, sent whole from its first byte to a download that doesn't split, is read into memory. Then `Net::whole_small` opens, writes, records and finishes the partial in one blocking call, in place of a hop to open it, a writer thread and a hop to finish it. *Why:* for a few KiB those hops cost more than the body. On a musl release build, 10,000 files of 4 KiB over local nginx TLS to an ext4 RAM disk (4 pinned CPUs, a loaded shared machine, 12 interleaved pairs) took 0.82x the wall time and 0.89x the CPU, with futex calls per file down from 13.2 to 5.0. 1,000 files of 100 KiB took 0.87x the wall time and 0.91x the CPU. *Cost:* memory, at most 256 KiB for each download running at once, which a test holds it to. A body still arriving after a second is written and checkpointed as it comes, like any other.

**Spread files over 16 folders.** Partial downloads, URL records and archive staging each use 16 sub-folders by hash digit. *Why:* files made at once in one folder wait on its lock. *Cost:* a longer path to walk. <!-- number from the benchmark -->

## Bytes to disk

**Batched flushing.** More than `MOST_FLUSHED_ALONE` downloads on Linux publish in groups with one `syncfs`. *Why:* a flush per file costs more than downloading ten thousand small ones. *Cost:* complexity, and unnamed partials lost on a power cut. [Cache internals](../cache-and-placement.md#flushing-a-thousand-small-files) explains it. <!-- number from the benchmark -->

**Start write-back early.** On Linux the disk is asked to begin writing each 8 MiB a download has written (`WRITEBACK_STEP` in `src/cache/partial.rs`), unless those bytes took more than 10 s to arrive. *Why:* a big download that waited for the closing flush to start writing made the end of every run slow. *Cost:* advice only; the closing flush still decides durability. <!-- number from the benchmark -->

**Place by reflink, hardlink, then copy.** The cheapest way that works, in the order [cache and placement](../cache-and-placement.md#placing) gives. A hardlink, and on XFS a clone of a cached file, takes its name without a flush, as [decisions](../decisions.md#name-a-clone-without-a-flush-only-on-xfs) explains. *Why:* ten projects share one cached file at no bytes, and a flush there would wait on blocks already on disk. *Cost:* hardlinks need sealing and damage marks to catch edits through them. A `Placer` remembers what a disk refused. <!-- number from the benchmark -->

**Byte-aware verification workers.** Verification threads are sized by bytes as well as file count, so a few huge files don't leave CPUs idle. *Cost:* more scheduling code. <!-- number from the benchmark -->

## Archives

Each archive gets its own writer threads that hash and write members while the reader decodes the next. Members above 4 MiB hand their first MiB to a writer and reuse a few buffers, so a large member is never held whole. An xz file in several blocks decodes on several threads within the memory budget. One `syncfs` covers a batch of members on Linux; macOS and Windows flush per member. *Why:* decoding, hashing and writing are three costs that can overlap. *Cost:* threads, bounded buffers, and per-filesystem tuning. [Archives](../archives.md) has the safety side. <!-- number from the benchmark -->

## Process and build

**Release profile.** `Cargo.toml` sets fat LTO, one codegen unit, `panic = "abort"` and stripped symbols. *Cost:* slow release builds, and a panic ends the process instead of unwinding.

**mimalloc on static Linux builds.** `src/main.rs` replaces musl's allocator, which is slow under many threads. *Cost:* another dependency, and libc's own allocations move too. <!-- number from the benchmark -->

**inflate with runtime CPU detection.** The `flate2` entry in `Cargo.toml` notes that without `runtime_detection`, every gzip and zip member took a third longer to inflate. *Cost:* a build feature.

**Memory levels.** The `resources` setting picks how much a run spends; [environment](../../user/reference/environment.md) says what each level means. *Why:* a laptop, a cluster node and a workstation don't spend alike. *Cost:* more combinations to test.

## How to measure

Start with *work*, not time. `fetchloom -v sync` or `--json` shows counters: requests, bytes, files written, reflinks, hardlinks, copies. An extra request or copy explains most regressions without a profiler. `FETCHLOOM_TRACE=run.json` writes a timeline you can open in Perfetto.

| To answer | Use |
|---|---|
| Did my change win, on this machine? | `bench/native.py`: two builds, paired rounds, loopback, any filesystem |
| Did my change win under a slow or lossy link? | The lab: `bench/run.py` with `--variant`, then `bench/ab.py` |
| How does fetchloom compare with other tools? | The lab's full run, and `bench/live.py` for real services |
| Is the machine quiet enough? | `bench/island.py check` |

Rules that make a result believable:

- Use release builds, and write down the cache state, the filesystem, the load and the run count with each result.
- Interleave the builds you compare. Don't run one, then the other.
- Pair rounds and use the median ratio with an exact interval. `ab.py` does this and its default threshold is a 3% gain with at least 10 pairs.
- Keep a change only if it wins on one workload or link without a regression elsewhere.
- Never publish smoke data. `--quick` output is marked.

`bench/native.py` is the smallest route:

```sh
python3 bench/native.py --baseline /path/to/baseline --candidate /path/to/candidate \
  --root /path/to/fresh-run --scenarios small,zip --rounds 10 --out /path/to/results
```

Use a fresh `--root` for each run, never a shared cache, and close other heavy work. It measures loopback wall time only, not a real link. Setup, the lab's full commands and the checks are in [bench/README.md](https://github.com/nikhil-yn-aix/fetchloom/blob/main/bench/README.md).

## Where next

[How the benchmark works](method.md) explains how the lab is built and why its numbers can be trusted. [Benchmarks](benchmarks.md) has the results. [Network](../network.md) and [Cache internals](../cache-and-placement.md) have the mechanisms.
