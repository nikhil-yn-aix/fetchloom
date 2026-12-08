# How the benchmark works

This page explains what the benchmark in `bench/` measures, the rules that keep it fair, and why each rule is there. To run it, use [bench/README.md](https://github.com/nikhil-yn-aix/fetchloom/blob/main/bench/README.md). The results are in [Benchmarks](benchmarks.md).

## The question

For the jobs researchers do with data, how does fetchloom compare with the tools they use today, with the same checked result and the same politeness to servers, on home broadband, a poor connection and a local network?

There is one fetchloom: the release build. The lab (`bench/run.py`) answers the question against a local nginx on shaped links. `bench/live.py` compares fetchloom with each service's own tool on the real services. Only nine *headline* cases (below) are allowed to make a claim. Everything else describes what happened.

## The cases

A case is a job plus a link, run only by tools built for that job.

| Case | The job | Link |
|---|---|---|
| s1 | Reproduce one pinned large file | home, poor |
| s2r | Reproduce a dataset in a fresh clone: many 100 KiB files, every link a redirect | home, poor |
| s3 | 10,000 tiny files | lan |
| s4, s8 | Download and unpack a zip of 10,000 members; a tar.gz of csv tables | home |
| s5, s6 | A second project from the same files; the same command with nothing to do | lan |
| s7, s10, s14 | s1 broken three ways: Ctrl-C at 10 s then rerun; the link drops for 10 s; SIGKILL at half the file then rerun | home, home, poor |
| s11 | One teammate pushes to a shared folder, another gets from it | lan |
| s12 | The next version of the dataset, where some files changed | home |
| s13 | Check every file is intact, from a cold disk cache | this machine's disk |
| live, offline | Real services against their own tools; restores with the network shut (pass or fail, never timed) | internet, lan |

The headline cases are s1 and s2r at home and on the poor link, s5 on ext4, s7, s10 and s12 at home, and s14 on the poor link: reproduce, reuse, resume, update.

Some tools sit cases out. DVC and datalad track files, not archives, so they skip s4 and s8. curl and aria2c keep nothing between runs, so s5 would only be a second download; `cp` stands in as a baseline that checks nothing, and the page says so.

## The tools, and why these

Each tool runs its normal, documented workflow: curl (`--parallel-max 4`) and aria2c (`-j 4 -x 4`), the commands people reach for; pooch, which notebooks use; DVC (`dvc pull -j 4`) and datalad (`datalad get -J 4`), the data-versioning tools; rsync, `cp` and `sha256sum` for the team-folder, reuse and integrity cases. fetchloom runs `fetchloom -q --yes sync` with `FETCHLOOM_HOST_JOBS=4`. The live runs use each service's own client.

## Fairness rules

1. **Same result.** Every tool must leave every expected file in place with the right SHA-256, checked by a checker outside the clock. *A wrong file is a failed run, never a fast one.*
2. **Same checking.** A tool that downloads checks the bytes inside its own timed command: curl runs `sha256sum -c`, aria2c gets a `checksum`, pooch a `known_hash`. `cp` checks nothing and says so; rule 1's checker still reads its output, after the clock. *Skipping the check is speed bought with the guarantee.*
3. **Same politeness: 4 requests in flight per host** (`BUDGET` in `bench/tools.py`). Each tool is held to it by its own flags, and the server's request log says whether it held. *More connections win by being ruder to a server. fetchloom's own default is 4, so every tool is held to the same limit.* A run over the budget keeps its numbers but gets no verdict.
4. **Same conditions.** One tool at a time on the same machine and link, in a seeded, reshuffled order every round, so warm-up effects don't favor whoever runs first or last. Cold runs empty every cache, flush the lab's filesystems and drop the page cache, then read the server's files back so the *server* is warm, like a real one. Work folders have paths of one length, because a longer path costs every lookup more kernel time.
5. **Same redirect hop.** In s2r every link answers with a 302 to a second host name, as Hugging Face and GitHub releases do, and every tool follows it.
6. **Durability disclosed, not hidden.** fetchloom flushes each file before it takes its name in the cache; curl, pooch and rsync flush nothing, and flushing costs time, most with many small files. So two control arms, `curl+sync` and `rsync+fsync` (curl + flush and rsync + flush in the results), add a flush to a tool already measured. They show the cost and are never a rival (`CONTROLS` in `fixtures.py`).
7. **Each tool's own clock boundary.** A command-line tool is timed from process start to exit; a library, around its calls.
8. **Rivals are frozen from a pilot.** A pilot runs every case once at full size. The fastest other tool that passed every pilot run within the budget becomes the case's rival, and the next fastest too if within 5%. They're recorded before the confirmatory runs, *because choosing the rival from the data that judges it would let a lucky draw pick its own opponent.* A rival that later fails leaves its comparison without a verdict; it is never replaced. Rounds never change once a result exists.
9. **A control arm measures the machine's own noise.** It runs the *same build* with a setting nothing reads (`FETCHLOOM_EXP_NONE=1`), shows in the results as fetchloom again, and is never a rival. On links without loss, its 95% interval must sit inside 0.97 to 1.03, or the case gets no verdict: if fetchloom "differs" from itself by more than that, no difference can be read. The spread can come from the machine, or from fetchloom's own waits, such as a disk flush that takes 10 ms one run and 80 ms the next. On the lossy poor link its width is the network's own randomness, and is reported as that.
10. **Pinned and recorded.** `meta.json` holds versions, flags, exact commands, the seed, the random orders, the filesystems, the network shaping and the planned rounds. It never names the machine: homes, people, the host, the kernel and the hardware models are placeholders in every record and log.

### Rounds and the sign test

Every arm runs one warm-up round (left out), then 5 measured rounds. In a headline case fetchloom, its control and each frozen rival go on to 10, or 15 if the pilot's projection fits the time budget, decided once before any main result exists.

A comparison is a **ratio**: the other tool's time over fetchloom's *in the same round*, so slow drift cancels. Each reports the median ratio with the exact, distribution-free interval of the sign test, taken from the ordered log ratios in `bench/ab.py`. It assumes nothing about the shape of the times. With too few pairs to reach the level there is no interval, never a narrower one. Rows that make no claim show a bootstrap spread of their ratios instead, which describes the rounds and claims no coverage.

The headline comparisons share one 5% error, split by Bonferroni. There are nine, plus one for each rival a case froze past its first, so with *N* comparisons every headline interval has level 1 − 0.05/*N*: 99.444% for nine, 99.5% for ten. With 10 pairs that interval runs from the smallest ratio to the largest, so a verdict needs every round to agree; with 15 pairs it runs from the second smallest to the second largest, so one stray round no longer blocks it. Without the split, nine tests at 95% would give about a 37% chance of a false win.

The verdict reads the interval and has four outcomes. Fetchloom is faster if the lower end is above 1.05, and the other tool is faster if the upper end is below 0.95. The two are *even* if the whole interval sits inside 0.95 to 1.05. Anything else is inconclusive. No case is run again to replace an inconclusive one, and the renderer refuses a case measured twice. A tool with a failed run shows "failed n of m" instead of a ratio, and a case where fetchloom failed a run gets no verdict.

## The simulated links

`tc netem` shapes the link between the client and the server's namespace: half the round trip and the loss at each end, the rate at the server's end.

| Link | Stands for | Round trip | Loss each way | Server rate | Queue at the server |
|---|---|---|---|---|---|
| lan | A local network | 0 ms | 0% | Unlimited | None |
| home | Home broadband | 20 ms | 0% | 100 Mbit/s | 0.5 s |
| poor | A poor connection | 300 ms | 3% | 10 Mbit/s | 1 s |

`local` is this machine's own disk, unshaped, for s13. The queue is set in *time*, then converted to a packet limit for netem, which is right only if no packet exceeds 1,500 bytes. So setup turns off TSO, GSO, GRO and LRO at both ends, and each run refuses to start unless they're off.

## Cgroups: what each run costs

Each measured run, and every process it starts, lives in its own cgroup v2 under `/sys/fs/cgroup/fl-bench`. The command waits at a gate until it's inside, so no helper escapes the count. The run reads CPU time from `cpu.stat`, peak anonymous memory from `memory.stat` every 20 ms, and bytes written from `io.stat`. *GNU time's peak of the largest process understates tools that spawn workers, such as datalad's git-annex children.* `--cpus` pins the measured commands and `--server-cpus` pins nginx, apart from them.

## Variants and ab.py

Two *builds* mean two compiles and a machine that changed between them. Instead, one *experiment build* carries runtime switches, and the lab runs its variants side by side. An experiment build is your branch plus a temporary patch that reads a variable named `FETCHLOOM_EXP_<NAME>` to turn your change on. Never commit the reads. Build it with `cargo build --release`, and give the binary to `--fetchloom`:

```sh
python3 bench/run.py --fetchloom "$benchmark_binary" --only-tools fetchloom --rounds 10 \
  --variant lean:FETCHLOOM_EXP_A=1 --control --out "$FL_BENCH_ROOT/results/ab"
python3 bench/ab.py "$FL_BENCH_ROOT/results/ab"
```

`--variant label:KEY=VALUE` takes any `FETCHLOOM_` setting except the cache. `--rounds 10` gives every arm the same count: without it a headline case runs fetchloom and its control for 10 rounds and a variant for 5, which `ab.py` can't pair. Rounds interleave, so each variant meets the same machine state. `ab.py` pairs rounds and prints each metric's ratio (wall, CPU, memory, disk, server bytes, requests) with its exact interval. A variant *wins* only if the interval's upper end is below 0.97 (`THRESHOLD`, a 3% gain), with at least 10 pairs and no failures or unmatched rounds. It does not correct for testing many variants. For two *different* builds on Windows or macOS, `bench/native.py` pairs them on loopback, without the lab.

## The island check

Pinning CPUs doesn't isolate the shared cache, memory bandwidth or disk. `island.py check` runs A/A rounds (the build against itself) quietly, then again with a release build compiling on disjoint cores. It judges each case against a noise file, an earlier quiet A/A run, and accepts the island only if all of these hold:

- the A/A interval stays within 0.97 to 1.03 in both runs;
- the paired spread is at most twice the noise file's (and never under 1%);
- the loaded interval is no wider than twice the wider of the quiet and noise-file intervals (and never under 1%);
- the median shifts by at most 3%.

A separate gate fails the case if the A/A median's bias moves by more than 1% between the runs. If it fails, keep builds off the machine during runs.

## Adding a client

Add one class in `bench/tools.py`, register it in `CLASSES`, and implement `version`, `supports`, `prepare`, `command` and `outputs` (and `offline` if it restores from a cache). Keep caches on the measured filesystem, time no preparation, return every expected output with its SHA-256 and use the client's documented workflow. Add tests in `bench/test_tools.py`.

## What the lab changes on the machine

The lab shares a machine, so it keeps host-wide changes small. It mounts two loop images under `FL_BENCH_ROOT/fs`, makes the namespace `flb-srv` with a veth pair, shapes the link and starts nginx inside. Runs also write `/proc/sys/vm/drop_caches`. `run.py` and `offline.py` run in a mount namespace whose `/etc/hosts` also names `lab.flb` and `store.flb`, with any name cache such as nscd out of reach so every client reads that file; the machine's own file is never written. On btrfs, setup turns off copy-on-write for `FL_BENCH_ROOT`, so the images skip the copies and compression. The lab's CA never enters the system store: setup writes a bundle and every command reads it through its own setting (`SSL_CERT_FILE`, `CURL_CA_BUNDLE`, `--ca-certificate` for aria2c and so on). SIGTERM counts as Ctrl-C, and however a run ends, the link goes back to `lan` and the work folders go.

`python3 bench/lab.py teardown` undoes setup step by step, then deletes `FL_BENCH_ROOT`, **results included**, so copy wanted results first. If a step fails, the folder and its logs stay and teardown exits 1, so you can run it again.

## Where next

[Performance](README.md) lists each optimization. [Benchmarks](benchmarks.md) holds the generated results. The commands to run the lab are in [bench/README.md](https://github.com/nikhil-yn-aix/fetchloom/blob/main/bench/README.md).
