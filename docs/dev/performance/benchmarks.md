# Benchmarks

Measurements from the recorded commands and checked outputs. The conditions say which binary and machines they ran on.

## Conditions

- seed: `1729`
- fetchloom: `fetchloom 0.1.0`; repository: `70a3d9fc3ed876ae4a10752c4fa534940fe002df`
- versions: fetchloom `0.1.0`; curl `8.18.0`; aria2c `1.37.0`; pooch `1.8.2`; dvc `3.63.0`; datalad `1.7.2`; rsync `3.5.0-g41cb6b71`; sha256sum `9.10`; cp `9.10`
- disk: a local solid-state disk; ext4 on a loop image there
- measured commands pinned to 4 CPU threads; the lab's server had 2 CPU threads
- supplied executable SHA-256: `6d27d60eddaab5114d504c922a881516925794f4bdc18f441832b71e479510ba`
- politeness budget: at most 4 requests in flight to one host, for every tool
- recorded `2026-12-08T00:53:10.555175+00:00`: ext4/home/s1, ext4/home/s10, ext4/home/s12, ext4/home/s2r, ext4/home/s4, ext4/home/s7, ext4/home/s8, ext4/lan/s11, ext4/lan/s3, ext4/lan/s5, ext4/lan/s6, ext4/local/s13, ext4/poor/s1, ext4/poor/s14, ext4/poor/s2r on `{"ext4": "ext4 rw,relatime,seclabel"}`

- seed: `1729`
- fetchloom: `fetchloom 0.1.0`; repository: `70a3d9fc3ed876ae4a10752c4fa534940fe002df`
- versions: fetchloom `0.1.0`; curl `8.18.0`; aria2c `1.37.0`; pooch `1.8.2`; dvc `3.63.0`; datalad `1.7.2`; rsync `3.5.0-g41cb6b71`; sha256sum `9.10`; cp `9.10`
- disk: a local solid-state disk; xfs on a loop image there
- measured commands pinned to 4 CPU threads; the lab's server had 2 CPU threads
- supplied executable SHA-256: `6d27d60eddaab5114d504c922a881516925794f4bdc18f441832b71e479510ba`
- politeness budget: at most 4 requests in flight to one host, for every tool
- recorded `2026-12-08T09:18:45.257017+00:00`: xfs/lan/s5 on `{"xfs": "xfs rw,relatime,seclabel,inode64,logbufs=8,logbsize=32k,noquota"}`

- seed: `1729`
- fetchloom: `fetchloom 0.1.0`; repository: `70a3d9fc3ed876ae4a10752c4fa534940fe002df`
- versions: fetchloom `0.1.0`; curl `8.18.0`; aria2c `1.37.0`; pooch `1.8.2`; dvc `3.63.0`; datalad `1.7.2`
- disk: a local solid-state disk; ext4 on a loop image there
- supplied executable SHA-256: `6d27d60eddaab5114d504c922a881516925794f4bdc18f441832b71e479510ba`
- politeness budget: at most 4 requests in flight to one host, for every tool
- recorded `2026-12-08T09:21:55.380440+00:00`: capability run on `{"ext4": "ext4 rw,relatime,seclabel"}`

- seed: `1729`
- fetchloom: `fetchloom 0.1.0`; repository: `70a3d9fc3ed876ae4a10752c4fa534940fe002df`
- versions: fetchloom `0.1.0`; aws `2.43.3`; zenodo_get `3.1.0`; huggingface_hub `0.35.3`; hf_xet `1.8.0`; kagglehub `0.3.13`
- disk: a local solid-state disk; ext4 on a loop image there
- supplied executable SHA-256: `6d27d60eddaab5114d504c922a881516925794f4bdc18f441832b71e479510ba`
- politeness budget: at most 4 requests in flight to one host, for every tool
- recorded `2026-12-08T09:22:40.560772+00:00`: live run on `{"ext4": "ext4 rw,relatime,seclabel"}`

| profile | stands for | round trip | loss each way | server rate | queue at the server |
|---|---|---:|---:|---:|---:|
| home | home broadband | 20 ms | 0% | 100 Mbit/s | 0.5 s, 4,250 packets |
| poor | poor connection | 300 ms | 3% | 10 Mbit/s | 1 s, 959 packets |
| lan | local network | 0 ms | 0% | unlimited | none |

## How to read the tables

### What each column measures

- Each row is one tool in one case. Every figure is the median of the tool's passed runs, and warmups are left out. Failed is the failed runs out of all runs. A run past its deadline counts as timed out.
- Median and range are wall time. A command-line tool's clock runs from its start to its exit, including interpreter startup, resolution and verification.
- pooch is a library, so it's timed around its calls inside an interpreter that has already imported it, as a notebook makes them, and its CPU is its calls' own. Each case gives its import time and its whole process's time.
- CPU is user plus system time of every process a command started, from the cgroup each run has to itself, so helpers and workers count.
- Peak memory is the most anonymous memory those processes held at once, read from the cgroup every 20 ms. Largest process is the biggest single process's peak, as GNU time reports it.
- Written is what a run wrote to the measured disk, from the cgroup's io.stat after a flush. Disk use is the change in free space, so a link or reflink counts once.
- Requests, connections and most at once come from the server's log. Most at once is the most requests a run had in flight to one host, HTTP/2 streams included. A run over the politeness budget is counted beside the tool, not failed.
- Most at once is an estimate on every link. The lab's nginx can't see a request still outstanding at the client, before it arrives or once its answer has left. So each request counts from its arrival until nginx logged it, and for at least the link's round trip, since a client sends its next request on a slot only after the last answer reaches it.
- On a link with no round trip to wait for, a request counts only while nginx served it, less a floor for its log's millisecond clock. A request answered within the floor isn't counted, so a tool over the budget by such short requests can go unflagged. Each case on such a link gives its floor.
- Bytes served / dataset counts the body bytes of the server's whole and partial answers for the dataset's files, over the dataset's size, so it says what a tool asked for again. The server can't see packets the network sent twice.

### Ratios, intervals and verdicts

- Every tool runs 5 rounds. Vs fetchloom is the tool's time over fetchloom's in the same round: the median of those ratios, then its interval in parentheses. A tool with a failed run shows failed n of m instead.
- The interval is the sign test's exact, distribution-free interval for that median, from the ordered ratios: the k-th smallest to the k-th largest, with k the largest rank whose sign-test tail is at most half of 1 minus the level. It covers the true median at least at its level when the rounds are independent draws. With too few pairs for its level there's no interval and no verdict, never a narrower one.
- A frozen comparator's row carries a 99.583% interval. The 12 comparisons split a 5% error by Bonferroni, so when the rounds are independent the chance that any of these intervals misses its true median is at most 5%. With 15 pairs it runs from the 2nd smallest ratio to the 2nd largest, so a verdict tolerates 1 round on the wrong side.
- The fetchloom again row carries a 95% interval, from its 15 pairs.
- Every other row is described only. It rests on 5 rounds, which no 95% interval fits, so it carries a paired percentile bootstrap spread of its ratios, 20,000 resamples from seed 1729. The spread shows the rounds' scatter and claims no coverage.
- Only the 9 headline cases can make a claim: s1 and s2r at home, s1, s2r and s14 on the poor link, s5 on the local network, and s7, s10 and s12 at home. In them, fetchloom, fetchloom again and each frozen comparator run 10 rounds more, so each verdict rests on 15 pairs. The pilot's projection decided that number once, before any main-run result, and no round is added after one. The other tools there run 5 rounds and are described only.
- A case freezes the pilot's fastest other tool that passed every run within the budget, and the next fastest too when its time was within 5% of it. A flush control is never frozen.
- Only a frozen comparator's row in a headline case gets a verdict: fetchloom faster when the interval's lower end is above 1.05, the other tool faster when its upper end is below 0.95, even when the whole interval sits inside 0.95 to 1.05, and inconclusive otherwise. Every other row is described only and claims nothing.
- fetchloom again is the control arm: the same fetchloom, run again. It's never a rival, and nor is a fetchloom variant. On every link without loss, its 95% interval must sit inside 0.97 to 1.03. Otherwise fetchloom's runs varied too much against each other, from the machine or from its own waits on the disk, and the case has no verdict. On the poor link its width is the network's own.
- Withheld means the whole case has no verdict, and the line under its table says why. A case where fetchloom failed a run has no verdict either.

### Flushing

- What each tool flushes to disk before it says done: fetchloom flushes each file before it takes its name in the cache; aria2c flushes each file as it finishes, though it writes the file under its final name from the start; curl + flush flushes the whole filesystem once curl is done; rsync + flush flushes each file it writes; dvc and datalad flush only their own records; cp, curl, pooch and rsync flush nothing. Flushing costs time, most where many small files are written, and no case here cuts the power.

### The cards

- On the cards, each bar is a tool's median and the thin line on it spans the fastest and slowest run. A tool with any failed or timed-out run has no bar.
- The `hero-*` cards repeat the headline verdicts that aren't inconclusive. The [speed page](../../user/speed.md) uses them.

## s1: One large file, home broadband (ext4)

Home broadband, about 100 Mbit and 20 ms: 1 file of 256 MiB, downloaded and checked, median of 5 or 15 runs.

| tool | median | range | vs fetchloom | verdict | failed |
|---|---:|---:|---:|---|---:|
| fetchloom | 22.88 s | 22.85–22.89 s |  |  | 0/15 |
| fetchloom again | 22.88 s | 22.85–22.93 s | 1.00 (1.00–1.00) | control | 0/15 |
| curl | 22.97 s | 22.93–22.97 s | 1.00 (1.00–1.01) | even | 0/15 |
| pooch | 23.36 s | 23.33–23.44 s | 1.02 (1.02–1.02) | even | 0/15 |
| aria2c | 24.00 s | 23.98–24.01 s | 1.05 (1.05–1.05) | described only | 0/5 |
| datalad | 24.16 s | 24.10–24.18 s | 1.06 (1.05–1.06) | described only | 0/5 |
| dvc | 25.73 s | 25.67–25.76 s | 1.12 (1.12–1.13) | described only | 0/5 |

| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| fetchloom | 3.67 s | 20.9 MiB | 33 MiB | 256.2 MiB | 256.1 MiB | 1 | 1 | 1 |
| fetchloom again | 3.69 s | 20.9 MiB | 33 MiB | 256.2 MiB | 256.1 MiB | 1 | 1 | 1 |
| curl | 3.78 s | 3 MiB | 14.3 MiB | 256 MiB | 256 MiB | 1 | 1 | 1 |
| pooch | 8.04 s | 25 MiB | 40.8 MiB | 256 MiB | 256 MiB | 1 | 1 | 1 |
| aria2c | 2.96 s | 9 MiB | 20 MiB | 256 MiB | 256 MiB | 6 | 6 | 4 |
| datalad | 7.13 s | 60.7 MiB | 84.1 MiB | 256.7 MiB | 256.2 MiB | 1 | 1 | 1 |
| dvc | 6.96 s | 49.7 MiB | 75.4 MiB | 257.6 MiB | 256.2 MiB | 11 | 1 | 1 |

Verdict (headline, 99.583% interval): fetchloom 22.88 s against 22.97 s for curl, a comparator frozen before these runs; curl's time over fetchloom's is 1.00, interval 1.00 to 1.01: even.

Verdict (headline, 99.583% interval): fetchloom 22.88 s against 23.36 s for pooch, a comparator frozen before these runs; pooch's time over fetchloom's is 1.02, interval 1.02 to 1.02: even.

The control arm, fetchloom again, came to 1.00, 95% interval 1.00 to 1.00.

Importing pooch took 125 ms more, and its whole process took 23.58 s.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s1-home-ext4-dark.svg">
  <img src="../../assets/bench/s1-home-ext4.svg" alt="one large file">
</picture>

## s10: The link drops for 10 s, home broadband (ext4)

Home broadband, about 100 Mbit and 20 ms: a 256 MiB download whose link drops at 10 s for 10 s, with nothing stopped, median of 5 or 15 runs.

| tool | median | range | vs fetchloom | verdict | failed |
|---|---:|---:|---:|---|---:|
| fetchloom again | 36.48 s | 36.40–36.75 s | 1.00 (1.00–1.00) | control | 0/15 |
| fetchloom | 36.54 s | 36.34–36.67 s |  |  | 0/15 |
| aria2c | 36.63 s | 36.33–36.91 s | 1.00 (0.99–1.01) | even | 0/15 |
| pooch | 38.02 s | 37.09–40.32 s | 1.04 (1.02–1.08) | inconclusive | 0/15 |
| curl | 39.46 s | 36.90–40.22 s | 1.08 (1.01–1.11) | described only | 0/5 |
| datalad | 39.84 s | 37.90–40.23 s | 1.09 (1.03–1.10) | described only | 0/5 |
| dvc | 41.56 s | 40.57–43.00 s | 1.13 (1.11–1.17) | described only | 0/5 |

| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| fetchloom again | 3.82 s | 27.6 MiB | 39.7 MiB | 256.4 MiB | 256.1 MiB | 5 | 4 | 3 |
| fetchloom | 3.80 s | 26.6 MiB | 38.3 MiB | 256.4 MiB | 256.1 MiB | 5 | 4 | 3 |
| aria2c | 2.86 s | 9 MiB | 19.8 MiB | 256 MiB | 256 MiB | 6 | 6 | 4 |
| pooch | 7.96 s | 25.5 MiB | 40.9 MiB | 256 MiB | 256 MiB | 1 | 1 | 1 |
| curl | 3.72 s | 3 MiB | 14.4 MiB | 256 MiB | 256 MiB | 1 | 1 | 1 |
| datalad | 7.57 s | 58.7 MiB | 82.3 MiB | 256.7 MiB | 256.2 MiB | 1 | 1 | 1 |
| dvc | 6.92 s | 50.7 MiB | 74.8 MiB | 257.6 MiB | 256.2 MiB | 11 | 1 | 1 |

Verdict (headline, 99.583% interval): fetchloom 36.54 s against 36.63 s for aria2c, a comparator frozen before these runs; aria2c's time over fetchloom's is 1.00, interval 0.99 to 1.01: even.

Verdict (headline, 99.583% interval): fetchloom 36.54 s against 38.02 s for pooch, a comparator frozen before these runs; pooch's time over fetchloom's is 1.04, interval 1.02 to 1.08: inconclusive.

The control arm, fetchloom again, came to 1.00, 95% interval 1.00 to 1.00.

Importing pooch took 126 ms more, and its whole process took 38.25 s.

| tool | with the drop | unbroken (s1) | added | idle after the link came back | bytes served / dataset |
|---|---:|---:|---:|---:|---:|
| fetchloom again | 36.48 s | 22.88 s | +13.60 s | 3.49 s | 1.034x |
| fetchloom | 36.54 s | 22.88 s | +13.66 s | 3.50 s | 1.031x |
| datalad | 39.84 s | 24.16 s | +15.68 s | 5.95 s | 1.000x |
| pooch | 38.02 s | 23.36 s | +14.66 s | 5.04 s | 1.000x |
| dvc | 41.56 s | 25.73 s | +15.83 s | 5.94 s | 1.000x |
| aria2c | 36.63 s | 24.00 s | +12.64 s | 3.19 s | 1.029x |
| curl | 39.46 s | 22.97 s | +16.50 s | 6.76 s | 1.000x |

The link drops at 10 s for 10 s, both ways, and nothing is stopped: new packets are lost while those already queued still arrive. The unbroken time is the same tool's median in s1, the same file on the same link. Idle after the link came back is how long after that the client went on to receive another 64 KiB, the median of passed runs.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s10-home-ext4-dark.svg">
  <img src="../../assets/bench/s10-home-ext4.svg" alt="the link drops for 10 s">
</picture>

## s12: The next version, home broadband (ext4)

Home broadband, about 100 Mbit and 20 ms: 1,000 files of 100 KiB each already in place, brought to the dataset's next version, in which one file in ten changed, median of 5 or 15 runs.

| tool | median | range | vs fetchloom | verdict | failed |
|---|---:|---:|---:|---|---:|
| fetchloom again | 1.25 s | 1.23–1.28 s | 1.00 (0.99–1.01) | control | 0/15 |
| fetchloom | 1.25 s | 1.23–1.34 s |  |  | 0/15 |
| curl | 1.40 s | 1.35–1.48 s | 1.12 (1.06–1.13) | fetchloom faster | 0/15 |
| datalad | 3.14 s | 3.07–3.24 s | 2.48 (2.42–2.61) | described only | 0/5 |
| dvc | 6.87 s | 6.81–6.99 s | 5.48 (5.33–5.64) | described only | 0/5 |
| pooch | 15.65 s | 15.57–15.70 s | 12.56 (12.20–12.63) | described only | 0/5 |
| aria2c | 28.63 s | 28.18–29.12 s | 22.96 (22.08–23.43) | described only | 0/5 |

| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| fetchloom again | 322 ms | 34.6 MiB | 47.6 MiB | 10.2 MiB | 9.8 MiB | 100 | 4 | 4 |
| fetchloom | 327 ms | 35 MiB | 47.5 MiB | 10.2 MiB | 9.8 MiB | 100 | 4 | 4 |
| curl | 405 ms | 3.4 MiB | 14.8 MiB | 9.8 MiB | -188 KiB | 100 | 1 | 4 |
| datalad | 2.50 s | 136.2 MiB | 168.5 MiB | 15.2 MiB | 12.1 MiB | 100 | 16 | 4 |
| dvc | 2.48 s | 52.2 MiB | 78.1 MiB | 24.1 MiB | 10.5 MiB | 111 | 6 | 4 |
| pooch | 2.37 s | 25.6 MiB | 41.4 MiB | 9.8 MiB | -8 KiB | 100 | 100 | 1 |
| aria2c | 3.37 s | 16.7 MiB | 27.6 MiB | 10.2 MiB | 0 B | 1100 | 1000 | 4 |

Verdict (headline, 99.583% interval): fetchloom 1.25 s against 1.40 s for curl, the comparator frozen before these runs; curl's time over fetchloom's is 1.12, interval 1.06 to 1.13: fetchloom faster.

The control arm, fetchloom again, came to 1.00, 95% interval 0.99 to 1.01.

Importing pooch took 137 ms more, and its whole process took 15.89 s.

| tool | bytes served / dataset |
|---|---:|
| dvc | 0.100x |
| curl | 0.100x |
| fetchloom again | 0.100x |
| aria2c | 1.099x |
| pooch | 0.100x |
| datalad | 0.100x |
| fetchloom | 0.100x |

Each tool updates its own documented way: fetchloom and DVC sync and pull after a git pull brings the new data.lock or data.dvc, datalad gets after `datalad update`, pooch retrieves each file by its new hash, aria2c checks each file it has with `--check-integrity` and curl runs `sha256sum -c` over the files it has against the new list, then fetches only the files that are missing or wrong and checks those. The dataset is the new version, so a tool that fetches only what changed asks for about 0.1 of it.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s12-home-ext4-dark.svg">
  <img src="../../assets/bench/s12-home-ext4.svg" alt="the next version">
</picture>

## s2r: Many files through a redirect, home broadband (ext4)

Home broadband, about 100 Mbit and 20 ms: 1,000 files of 100 KiB each, each link sent on to a second host, downloaded and checked, median of 5 or 15 runs.

| tool | median | range | vs fetchloom | verdict | failed |
|---|---:|---:|---:|---|---:|
| fetchloom | 13.25 s | 13.05–13.60 s |  |  | 0/15 |
| fetchloom again | 13.27 s | 13.10–13.97 s | 1.00 (0.98–1.01) | control | 0/15 |
| curl | 15.21 s | 15.09–15.36 s | 1.14 (1.13–1.16) | fetchloom faster | 0/15 |
| curl + flush | 15.41 s | 15.31–15.60 s | 1.16 (1.15–1.17) | described only | 0/5 |
| datalad | 21.14 s | 20.20–21.27 s | 1.58 (1.51–1.61) | described only | 0/5 |
| dvc | 22.35 s | 22.18–22.50 s | 1.68 (1.66–1.70) | described only | 0/5 |
| aria2c | 32.93 s | 32.82–33.47 s | 2.47 (2.45–2.54) | described only | 0/5 |
| pooch | 3.59 min | 3.59–3.59 min | 16.14 (16.03–16.34) | described only | 0/5 |

| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| fetchloom | 2.83 s | 48.2 MiB | 60.8 MiB | 102 MiB | 99 MiB | 2000 | 8 | 4 |
| fetchloom again | 2.85 s | 47.8 MiB | 60.4 MiB | 102.6 MiB | 99 MiB | 2000 | 8 | 4 |
| curl | 2.88 s | 9.5 MiB | 19 MiB | 97.7 MiB | 97.7 MiB | 2000 | 2 | 4 |
| curl + flush | 2.89 s | 9.5 MiB | 19 MiB | 97.7 MiB | 97.7 MiB | 2000 | 2 | 4 |
| datalad | 14.36 s | 193.1 MiB | 215.5 MiB | 143.1 MiB | 117.2 MiB | 2000 | 32 | 4 |
| dvc | 7.24 s | 56.8 MiB | 79.9 MiB | 134.3 MiB | 100.4 MiB | 2019 | 9 | 4 |
| aria2c | 2.64 s | 16.8 MiB | 27.8 MiB | 101.7 MiB | 97.7 MiB | 2000 | 4 | 4 |
| pooch | 28.85 s | 26.7 MiB | 41.4 MiB | 97.7 MiB | 97.7 MiB | 2000 | 2000 | 1 |

Verdict (headline, 99.583% interval): fetchloom 13.25 s against 15.21 s for curl, the comparator frozen before these runs; curl's time over fetchloom's is 1.14, interval 1.13 to 1.16: fetchloom faster.

The control arm, fetchloom again, came to 1.00, 95% interval 0.98 to 1.01.

Importing pooch took 125 ms more, and its whole process took 3.59 min.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s2r-home-ext4-dark.svg">
  <img src="../../assets/bench/s2r-home-ext4.svg" alt="many files through a redirect">
</picture>

## s4: Download and unpack, home broadband (ext4)

Home broadband, about 100 Mbit and 20 ms: a zip of 10,000 files of 4 KiB each, downloaded, checked and unpacked, median of 5 runs.

| tool | median | range | vs fetchloom | verdict | failed |
|---|---:|---:|---:|---|---:|
| curl | 4.32 s | 4.32–4.33 s | 0.92 (0.91–0.93) | described only | 0/5 |
| curl + flush | 4.58 s | 4.57–4.67 s | 0.98 (0.97–0.99) | described only | 0/5 |
| aria2c | 4.61 s | 4.60–4.69 s | 0.99 (0.97–1.01) | described only | 0/5 |
| fetchloom | 4.68 s | 4.66–4.76 s |  |  | 0/5 |
| pooch | 4.95 s | 4.94–4.96 s | 1.06 (1.04–1.07) | described only | 0/5 |

| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| curl | 1.10 s | 3 MiB | 14.2 MiB | 79.1 MiB | 79.4 MiB | 1 | 1 | 1 |
| curl + flush | 1.11 s | 3 MiB | 14.3 MiB | 79.1 MiB | 79.4 MiB | 1 | 1 | 1 |
| aria2c | 1.07 s | 6.6 MiB | 17.3 MiB | 79.1 MiB | 79.4 MiB | 2 | 2 | 2 |
| fetchloom | 2.16 s | 83.4 MiB | 96.6 MiB | 82.3 MiB | 43.6 MiB | 1 | 1 | 1 |
| pooch | 2.06 s | 28.9 MiB | 44.6 MiB | 79.1 MiB | 79.4 MiB | 1 | 1 | 1 |

Described only, no verdict: fetchloom 4.68 s against 4.32 s for curl, the fastest other tool that passed every run; curl's time over fetchloom's is 0.92, bootstrap spread 0.91 to 0.93.

Importing pooch took 124 ms more, and its whole process took 5.17 s.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s4-home-ext4-dark.svg">
  <img src="../../assets/bench/s4-home-ext4.svg" alt="download and unpack">
</picture>

## s7: Resume after an interruption, home broadband (ext4)

Home broadband, about 100 Mbit and 20 ms: a 256 MiB download stopped at 10 s, then run again to finish, median of 5 or 15 runs.

| tool | median | range | vs fetchloom | verdict | failed |
|---|---:|---:|---:|---|---:|
| fetchloom | 13.16 s | 13.12–13.29 s |  |  | 0/15 |
| fetchloom again | 13.17 s | 13.11–13.24 s | 1.00 (1.00–1.00) | control | 0/15 |
| curl | 13.29 s | 13.24–13.36 s | 1.01 (1.00–1.01) | even | 0/15 |
| aria2c | 14.25 s | 14.03–14.29 s | 1.08 (1.06–1.09) | described only | 0/5 |
| datalad | 14.89 s | 14.85–14.93 s | 1.13 (1.12–1.14) | described only | 0/5 |
| pooch | 23.34 s | 23.31–23.37 s | 1.77 (1.76–1.78) | described only | 0/5 |
| dvc | 24.92 s | 24.87–24.98 s | 1.89 (1.87–1.90) | described only | 0/5 |

| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| fetchloom | 3.54 s | 20.9 MiB | 33.1 MiB | 256.2 MiB | 256.1 MiB | 2 | 2 | 1 |
| fetchloom again | 3.54 s | 20.9 MiB | 33.2 MiB | 256.2 MiB | 256.1 MiB | 2 | 2 | 1 |
| curl | 3.63 s | 3 MiB | 14.3 MiB | 256 MiB | 256 MiB | 2 | 2 | 1 |
| aria2c | 3.05 s | 9 MiB | 19.9 MiB | 256.1 MiB | 256 MiB | 13 | 12 | 4 |
| datalad | 7.54 s | 61.4 MiB | 85 MiB | 256.7 MiB | 256.2 MiB | 2 | 2 | 1 |
| pooch | 11.11 s | 26.2 MiB | 41.1 MiB | 364.5 MiB | 256 MiB | 2 | 2 | 1 |
| dvc | 9.86 s | 49.3 MiB | 74.9 MiB | 257.9 MiB | 256.2 MiB | 19 | 2 | 1 |

Verdict (headline, 99.583% interval): fetchloom 13.16 s against 13.29 s for curl, the comparator frozen before these runs; curl's time over fetchloom's is 1.01, interval 1.00 to 1.01: even.

The control arm, fetchloom again, came to 1.00, 95% interval 1.00 to 1.00.

Importing pooch took 80 ms more, and its whole process took 23.47 s.

| tool | bytes served / dataset |
|---|---:|
| fetchloom | 1.012x |
| pooch | 1.437x |
| datalad | 1.017x |
| fetchloom again | 1.012x |
| dvc | 1.357x |
| curl | 1.011x |
| aria2c | 1.082x |

Wall time is the second attempt. CPU adds both attempts, peak memory is the larger of the two and bytes cover both, written ones included.

The interruption is at 10 s, with a 5 s kill grace period.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s7-home-ext4-dark.svg">
  <img src="../../assets/bench/s7-home-ext4.svg" alt="resume after an interruption">
</picture>

## s8: A compressed archive, home broadband (ext4)

Home broadband, about 100 Mbit and 20 ms: a tar.gz of 100 files of csv, about 1 MiB each, downloaded, checked and unpacked, median of 5 runs.

| tool | median | range | vs fetchloom | verdict | failed |
|---|---:|---:|---:|---|---:|
| curl | 2.38 s | 2.38–2.44 s | 0.86 (0.85–0.89) | described only | 0/5 |
| aria2c | 2.50 s | 2.48–2.55 s | 0.91 (0.90–0.94) | described only | 0/5 |
| curl + flush | 2.78 s | 2.76–2.81 s | 1.00 (0.99–1.04) | described only | 0/5 |
| fetchloom | 2.78 s | 2.66–2.80 s |  |  | 0/5 |
| pooch | 3.10 s | 3.09–3.11 s | 1.11 (1.11–1.17) | described only | 0/5 |

| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| curl | 648 ms | 3 MiB | 14.3 MiB | 122 MiB | 122 MiB | 1 | 1 | 1 |
| aria2c | 641 ms | 5.5 MiB | 16.1 MiB | 122 MiB | 122 MiB | 1 | 1 | 1 |
| curl + flush | 638 ms | 3 MiB | 14.4 MiB | 122 MiB | 122 MiB | 1 | 1 | 1 |
| fetchloom | 600 ms | 57.6 MiB | 70.8 MiB | 122.2 MiB | 100.5 MiB | 1 | 1 | 1 |
| pooch | 1.46 s | 24.4 MiB | 41 MiB | 122 MiB | 122 MiB | 1 | 1 | 1 |

Described only, no verdict: fetchloom 2.78 s against 2.38 s for curl, the fastest other tool that passed every run; curl's time over fetchloom's is 0.86, bootstrap spread 0.85 to 0.89.

Importing pooch took 131 ms more, and its whole process took 3.33 s.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s8-home-ext4-dark.svg">
  <img src="../../assets/bench/s8-home-ext4.svg" alt="a compressed archive">
</picture>

## s1: One large file, poor connection (ext4)

Poor connection, about 10 Mbit, 300 ms and 3% loss: 1 file of 3 MiB, downloaded and checked, median of 5 or 15 runs.

| tool | median | range | vs fetchloom | verdict | failed |
|---|---:|---:|---:|---|---:|
| fetchloom again | 28.84 s | 16.46–38.92 s | 0.86 (0.73–1.19) | control | 0/15 |
| fetchloom | 30.15 s | 22.22–45.06 s |  |  | 0/15 |
| pooch | 1.01 min | 30.71 s–1.29 min | 2.05 (1.38–2.65) | fetchloom faster | 0/15 |
| datalad | 1.04 min | 11.28 s–1.42 min | 2.39 (0.28–2.66) | described only | 0/5 |
| aria2c | 1.04 min | 25.42 s–1.55 min | 2.12 (0.87–3.15) | inconclusive | 0/15 |
| curl | 1.07 min | 31.02 s–1.22 min | 1.81 (1.06–2.52) | described only | 0/5 |
| dvc | 1.23 min | 48.60 s–1.25 min | 2.25 (1.37–3.09) | described only | 0/5 |

| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| fetchloom again | 243 ms | 22.9 MiB | 35.5 MiB | 3.1 MiB | 3.1 MiB | 3 | 3 | 3 |
| fetchloom | 245 ms | 22.9 MiB | 34.8 MiB | 3.2 MiB | 3.1 MiB | 3 | 3 | 4 |
| pooch | 523 ms | 25.1 MiB | 40.8 MiB | 3 MiB | 3 MiB | 1 | 1 | 1 |
| datalad | 1.85 s | 55.7 MiB | 79.6 MiB | 3.7 MiB | 3.2 MiB | 1 | 1 | 1 |
| aria2c | 209 ms | 5.5 MiB | 16.1 MiB | 3 MiB | 3 MiB | 1 | 1 | 1 |
| curl | 322 ms | 3 MiB | 14.3 MiB | 3 MiB | 3 MiB | 1 | 1 | 1 |
| dvc | 1.94 s | 49.3 MiB | 75.1 MiB | 4.6 MiB | 3.2 MiB | 11 | 1 | 1 |

Verdict (headline, 99.583% interval): fetchloom 30.15 s against 1.04 min for aria2c, a comparator frozen before these runs; aria2c's time over fetchloom's is 2.12, interval 0.87 to 3.15: inconclusive.

Verdict (headline, 99.583% interval): fetchloom 30.15 s against 1.01 min for pooch, a comparator frozen before these runs; pooch's time over fetchloom's is 2.05, interval 1.38 to 2.65: fetchloom faster.

The control arm, fetchloom again, came to 0.86, 95% interval 0.73 to 1.19, on this lossy link the network's own randomness.

Importing pooch took 131 ms more, and its whole process took 1.01 min.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s1-poor-ext4-dark.svg">
  <img src="../../assets/bench/s1-poor-ext4.svg" alt="one large file">
</picture>

## s14: Resume after a hard kill, poor connection (ext4)

Poor connection, about 10 Mbit, 300 ms and 3% loss: a 3 MiB download killed with SIGKILL after about half of it has arrived, then run again to finish, median of 5 or 15 runs.

| tool | median | range | vs fetchloom | verdict | failed |
|---|---:|---:|---:|---|---:|
| curl | 29.73 s | 4.50–49.96 s | 0.85 (0.28–2.53) | inconclusive | 0/15 |
| datalad | 30.10 s | 6.29–42.44 s | 0.98 (0.12–2.15) | described only | 0/5 |
| fetchloom | 30.63 s | 11.76–50.59 s |  |  | 0/15 |
| fetchloom again | 34.95 s | 11.61–46.02 s | 0.96 (0.87–1.60) | control | 0/15 |
| aria2c | 1.00 min | 53.92 s–1.32 min | 1.85 (1.35–3.07) | described only | 0/5 |
| dvc | 1.14 min | 50.02 s–1.48 min | 2.21 (1.36–2.68) | described only | 0/5 |
| pooch | 1.21 min | 26.82 s–1.40 min | 1.66 (0.91–2.64) | described only | 0/5 |

| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| curl | 308 ms | 3 MiB | 14.4 MiB | 3 MiB | 3 MiB | 2 | 2 | 1 |
| datalad | 2.18 s | 53.9 MiB | 77.6 MiB | 3.7 MiB | 3.2 MiB | 2 | 2 | 1 |
| fetchloom | 267 ms | 24.9 MiB | 35.5 MiB | 3.3 MiB | 3.1 MiB | 4 | 3 | 3 |
| fetchloom again | 275 ms | 22.9 MiB | 35.6 MiB | 3.3 MiB | 3.1 MiB | 5 | 4 | 3 |
| aria2c | 306 ms | 5.5 MiB | 16.1 MiB | 4 MiB | 3 MiB | 2 | 2 | 1 |
| dvc | 3.27 s | 50.3 MiB | 75.4 MiB | 6.3 MiB | 4.6 MiB | 19 | 2 | 1 |
| pooch | 1.03 s | 25.2 MiB | 41.1 MiB | 4.4 MiB | 4.4 MiB | 2 | 2 | 1 |

Verdict (headline, 99.583% interval): fetchloom 30.63 s against 29.73 s for curl, the comparator frozen before these runs; curl's time over fetchloom's is 0.85, interval 0.28 to 2.53: inconclusive.

The control arm, fetchloom again, came to 0.96, 95% interval 0.87 to 1.60, on this lossy link the network's own randomness.

Importing pooch took 81 ms more, and its whole process took 1.22 min.

| tool | bytes served / dataset |
|---|---:|
| fetchloom again | 1.344x |
| pooch | 1.641x |
| aria2c | 1.552x |
| datalad | 1.062x |
| curl | 1.139x |
| dvc | 1.557x |
| fetchloom | 1.435x |

Wall time is the second attempt. CPU adds both attempts, peak memory is the larger of the two and bytes cover both, written ones included.

The first attempt's process group gets SIGKILL, with no grace period, once the client's end of the link has received about half the file, the same for every tool. The count includes handshakes, headers and retransmissions, so the file bytes behind it are somewhat fewer, and each row keeps the count at the kill. Neither the server's log nor the partial file could be the trigger: nginx logs a request only when it ends, and each tool keeps its partial file somewhere else. A round counts only if the first attempt's wait status says SIGKILL and the server log shows file bytes served to it. The same command then runs again: curl with `-C -`, aria2c from its control file, and fetchloom, pooch, DVC and datalad as they are. The killed answer counts as far as nginx wrote it, a little more than the client received, so a tool that asked for nothing again reads slightly above 1.

aria2c's second run found its control file for every file in 5 of 5 rounds and resumed from it; in the others it started again at the expected path, since it saves the file on its default interval and the page does not tune it.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s14-poor-ext4-dark.svg">
  <img src="../../assets/bench/s14-poor-ext4.svg" alt="resume after a hard kill">
</picture>

## s2r: Many files through a redirect, poor connection (ext4)

Poor connection, about 10 Mbit, 300 ms and 3% loss: 49 files of 100 KiB each, each link sent on to a second host, downloaded and checked, median of 5 or 15 runs.

| tool | median | range | vs fetchloom | verdict | failed |
|---|---:|---:|---:|---|---:|
| aria2c | 29.69 s | 25.15–35.13 s | 0.89 (0.65–1.06) | inconclusive | 0/15 |
| fetchloom again | 32.88 s | 27.74–39.01 s | 1.00 (0.86–1.06) | control | 0/15 |
| fetchloom | 33.46 s | 30.77–43.26 s |  |  | 0/15 |
| datalad | 37.12 s | 33.73–43.66 s | 1.15 (0.78–1.29) | described only | 0/5 |
| dvc | 49.38 s | 42.19–55.46 s | 1.46 (1.10–1.63) | described only | 0/5 |
| curl + flush | 1.74 min | 1.40–1.99 min | 2.76 (2.47–3.15) | described only | 0/5 |
| curl | 1.81 min | 1.07–1.90 min | 3.02 (1.93–3.39) | described only | 0/5 |
| pooch | 2.96 min | 2.90–3.11 min | 5.37 (4.04–5.53) | described only | 0/5 |

| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| aria2c | 356 ms | 5.7 MiB | 16.6 MiB | 5 MiB | 4.8 MiB | 98 | 4 | 4 |
| fetchloom again | 451 ms | 27 MiB | 39.1 MiB | 4.9 MiB | 5.1 MiB | 98 | 8 | 4 |
| fetchloom | 453 ms | 27 MiB | 39.6 MiB | 4.9 MiB | 5.1 MiB | 98 | 8 | 4 |
| datalad | 2.86 s | 138.6 MiB | 166.8 MiB | 7.5 MiB | 6.2 MiB | 98 | 32 | 4 |
| dvc | 2.43 s | 55.2 MiB | 77.4 MiB | 8.5 MiB | 5.2 MiB | 117 | 8 | 4 |
| curl + flush | 668 ms | 3.5 MiB | 14.7 MiB | 4.8 MiB | 4.8 MiB | 98 | 2 | 4 |
| curl | 672 ms | 3.5 MiB | 14.8 MiB | 4.8 MiB | 4.8 MiB | 98 | 2 | 4 |
| pooch | 1.85 s | 24.9 MiB | 40.9 MiB | 4.8 MiB | 4.8 MiB | 98 | 98 | 1 |

Verdict (headline, 99.583% interval): fetchloom 33.46 s against 29.69 s for aria2c, the comparator frozen before these runs; aria2c's time over fetchloom's is 0.89, interval 0.65 to 1.06: inconclusive.

The control arm, fetchloom again, came to 1.00, 95% interval 0.86 to 1.06, on this lossy link the network's own randomness.

Importing pooch took 136 ms more, and its whole process took 2.97 min.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s2r-poor-ext4-dark.svg">
  <img src="../../assets/bench/s2r-poor-ext4.svg" alt="many files through a redirect">
</picture>

## s11: The team's shared folder, local network (ext4)

Local network, no added delay or limit: 1,000 files of 100 KiB each, pushed by one teammate to a shared folder and got from it by another with an empty cache; the table times the get, median of 5 runs.

| tool | median | range | vs fetchloom | verdict | failed |
|---|---:|---:|---:|---|---:|
| rsync | 335 ms | 312–411 ms | 0.58 (0.54–0.72) | described only | 0/5 |
| fetchloom | 577 ms | 561–662 ms |  |  | 0/5 |
| datalad | 4.31 s | 4.29–4.40 s | 7.49 (6.65–7.68) | described only | 0/5 |
| dvc | 5.95 s | 5.92–5.99 s | 10.28 (8.95–10.63) | described only | 0/5 |
| rsync + flush | 11.35 s | 11.21–11.47 s | 19.80 (17.33–20.03) | described only | 0/5 |

| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| rsync | 305 ms | 2.2 MiB | 7.8 MiB | 97.7 MiB | 97.7 MiB | 0 | 0 | 0 |
| fetchloom | 430 ms | 40.7 MiB | 50.9 MiB | 97.9 MiB | 99 MiB | 0 | 0 | 0 |
| datalad | 8.69 s | 100 MiB | 119.8 MiB | 153.3 MiB | 116.8 MiB | 0 | 0 | 0 |
| dvc | 2.30 s | 49.9 MiB | 74.9 MiB | 111.4 MiB | 100.4 MiB | 0 | 0 | 0 |
| rsync + flush | 1.05 s | 2.2 MiB | 7.9 MiB | 97.7 MiB | 97.7 MiB | 0 | 0 | 0 |

Described only, no verdict: fetchloom 577 ms against 335 ms for rsync, the fastest other tool that passed every run; rsync's time over fetchloom's is 0.58, bootstrap spread 0.54 to 0.72.

| tool | push median | range | vs fetchloom | CPU | peak memory | written | disk use |
|---|---:|---|---:|---:|---:|---:|---:|
| fetchloom | 587 ms | 492–644 ms |  | 467 ms | 44.6 MiB | 97.7 MiB | 98.7 MiB |
| rsync + flush | 10.87 s | 10.80–11.03 s | 18.41 (17.11–21.94) | 1.04 s | 2.2 MiB | 97.7 MiB | 97.7 MiB |
| rsync | 379 ms | 305–406 ms | 0.62 (0.61–0.65) | 302 ms | 2.2 MiB | 97.7 MiB | 97.7 MiB |
| datalad | 14.18 s | 13.78–14.44 s | 23.58 (22.02–29.33) | 14.06 s | 60.2 MiB | 162.9 MiB | 130.8 MiB |
| dvc | 5.06 s | 5.03–5.16 s | 8.79 (7.82–10.22) | 1.85 s | 43.3 MiB | 108.3 MiB | 99.1 MiB |

The push copies the first teammate's files into the shared folder, fetchloom into a folder mirror, DVC to a local remote, datalad to a sibling and rsync as plain files. The get then fills the second teammate's project from that folder: fetchloom syncs with it as a mirror, DVC pulls from the remote, datalad gets from the sibling it cloned and rsync copies the files back. The lab's server answers neither, and the page cache is dropped before each. Each push is described only, so its vs fetchloom is a bootstrap spread.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s11-lan-ext4-dark.svg">
  <img src="../../assets/bench/s11-lan-ext4.svg" alt="the team&#x27;s shared folder">
</picture>

## s3: Tiny files, local network (ext4)

Local network, no added delay or limit: 10,000 files of 4 KiB each, downloaded and checked, median of 5 runs.

| tool | median | range | vs fetchloom | verdict | failed |
|---|---:|---:|---:|---|---:|
| curl | 2.16 s | 2.13–2.18 s | 0.73 (0.64–0.91) | described only | 0/5 |
| curl + flush | 2.36 s | 2.31–2.39 s | 0.78 (0.69–1.00) | described only | 0/5 |
| fetchloom | 2.99 s | 2.35–3.34 s |  |  | 0/5 |
| dvc | 19.91 s | 19.70–22.39 s | 6.60 (6.30–9.53) | described only | 0/5 |
| datalad | 34.00 s | 33.54–34.23 s | 11.40 (10.18–14.57) | described only | 0/5 |
| pooch | 1.64 min | 1.61–1.65 min | 32.26 (29.68–41.79) | described only | 0/5 |
| aria2c | 5.11 min | 5.07–5.34 min | 107.26 (92.18–130.62) | described only | 0/5 |

| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| curl | 2.11 s | 51.7 MiB | 46.9 MiB | 39.1 MiB | 39.4 MiB | 10000 | 10 | 0 |
| curl + flush | 2.11 s | 51.7 MiB | 47 MiB | 39.1 MiB | 39.4 MiB | 10000 | 10 | 0 |
| fetchloom | 4.92 s | 109.2 MiB | 121.1 MiB | 91.9 MiB | 43 MiB | 10000 | 12 | 0 |
| dvc | 14.96 s | 78.8 MiB | 103.4 MiB | 334.3 MiB | 55.6 MiB | 10010 | 13 | 0 |
| datalad | 1.37 min | 352.5 MiB | 344 MiB | 304.7 MiB | 189.5 MiB | 10000 | 16 | 0 |
| pooch | 1.36 min | 30.4 MiB | 45.3 MiB | 39.1 MiB | 39.4 MiB | 10000 | 10000 | 0 |
| aria2c | 14.51 s | 123.1 MiB | 133.9 MiB | 81.1 MiB | 39.4 MiB | 10000 | 12 | 0 |

Described only, no verdict: fetchloom 2.99 s against 2.16 s for curl, the fastest other tool that passed every run; curl's time over fetchloom's is 0.73, bootstrap spread 0.64 to 0.91.

On this link the in-flight estimate has a floor of 2 ms.

Importing pooch took 123 ms more, and its whole process took 1.64 min.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s3-lan-ext4-dark.svg">
  <img src="../../assets/bench/s3-lan-ext4.svg" alt="tiny files">
</picture>

## s5: Same data, new project, local network (ext4)

Local network, no added delay or limit: 1,000 files already in the cache, placed into a new project, median of 5 or 15 runs.

| tool | median | range | vs fetchloom | verdict | failed |
|---|---:|---:|---:|---|---:|
| cp | 95 ms | 94–96 ms | 0.79 (0.70–0.85) | withheld | 0/15 |
| fetchloom again | 117 ms | 113–165 ms | 1.00 (0.98–1.04) | control | 0/15 |
| fetchloom | 119 ms | 110–143 ms |  |  | 0/15 |
| datalad | 3.72 s | 3.62–3.81 s | 28.46 (25.26–33.88) | withheld | 0/5 |
| dvc | 4.74 s | 4.71–4.77 s | 36.43 (33.33–42.90) | withheld | 0/5 |

| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| cp | 95 ms | 368 KiB | 3 MiB | 97.7 MiB | 97.7 MiB | 0 | 0 | 0 |
| fetchloom again | 109 ms | 20.7 MiB | 30.9 MiB | 256 KiB | 292 KiB | 0 | 0 | 0 |
| fetchloom | 107 ms | 20.7 MiB | 30.9 MiB | 256 KiB | 292 KiB | 0 | 0 | 0 |
| datalad | 8.31 s | 98.9 MiB | 118.9 MiB | 150.5 MiB | 117.9 MiB | 0 | 0 | 0 |
| dvc | 1.79 s | 50.5 MiB | 76.4 MiB | 11.6 MiB | 960 KiB | 3 | 2 | 0 |

No verdict: the control arm's 95% interval, 0.98 to 1.04, is not inside 0.97 to 1.03, so fetchloom's own runs varied too much to read a difference. cp was the frozen comparator.

The control arm, fetchloom again, came to 1.00, 95% interval 0.98 to 1.04.

On this link the in-flight estimate has a floor of 2 ms.

These reuse local files: fetchloom from its cache; dvc from its cache; datalad from a clone of the first project; cp by copying the first project's files, a workflow baseline whose source is seeded from the fixture, not checked, and which it does not hash again. On ext4 cp copies independent bytes while fetchloom may hardlink, so disk use and a later write differ by design. On xfs, where reflinks work, both may clone. fetchloom's state file records its placement: 1,000 by hardlink in 15 of 15 runs.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s5-lan-ext4-dark.svg">
  <img src="../../assets/bench/s5-lan-ext4.svg" alt="same data, new project">
</picture>

## s5: Same data, new project, local network (xfs)

Local network, no added delay or limit: 1,000 files already in the cache, placed into a new project, median of 5 runs.

| tool | median | range | vs fetchloom | verdict | failed |
|---|---:|---:|---:|---|---:|
| cp | 81 ms | 79–85 ms | 0.61 (0.39–0.64) | described only | 0/5 |
| fetchloom | 141 ms | 129–206 ms |  |  | 0/5 |
| datalad | 4.70 s | 4.48–5.11 s | 34.63 (22.82–36.17) | described only | 0/5 |
| dvc | 4.81 s | 4.71–4.83 s | 34.21 (23.31–37.37) | described only | 0/5 |

| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| cp | 80 ms | 368 KiB | 3.1 MiB | 0 B | 528 KiB | 0 | 0 | 0 |
| fetchloom | 197 ms | 20.7 MiB | 30.8 MiB | 311.5 KiB | 752 KiB | 0 | 0 | 0 |
| datalad | 10.01 s | 95.4 MiB | 116 MiB | 10.6 MiB | 13 MiB | 0 | 0 | 0 |
| dvc | 1.85 s | 51.4 MiB | 76.4 MiB | 12.8 MiB | 1.4 MiB | 3 | 2 | 0 |

Described only, no verdict: fetchloom 141 ms against 81 ms for cp, the fastest other tool that passed every run; cp's time over fetchloom's is 0.61, bootstrap spread 0.39 to 0.64.

On this link the in-flight estimate has a floor of 2 ms.

These reuse local files: fetchloom from its cache; dvc from its cache; datalad from a clone of the first project; cp by copying the first project's files, a workflow baseline whose source is seeded from the fixture, not checked, and which it does not hash again. On ext4 cp copies independent bytes while fetchloom may hardlink, so disk use and a later write differ by design. On xfs, where reflinks work, both may clone. fetchloom's state file records its placement: 1,000 by reflink in 5 of 5 runs.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s5-lan-xfs-dark.svg">
  <img src="../../assets/bench/s5-lan-xfs.svg" alt="same data, new project">
</picture>

## s6: Sync again, nothing changed, local network (ext4)

Local network, no added delay or limit: 1,000 files already in place, each tool confirms nothing changed, median of 5 runs.

| tool | median | range | vs fetchloom | verdict | failed |
|---|---:|---:|---:|---|---:|
| fetchloom | 26 ms | 24–32 ms |  |  | 0/5 |
| pooch | 128 ms | 127–128 ms | 4.97 (4.00–5.26) | described only | 0/5 |
| curl | 341 ms | 340–345 ms | 13.33 (10.66–14.06) | described only | 0/5 |
| datalad | 471 ms | 467–472 ms | 18.42 (14.65–19.48) | described only | 0/5 |
| aria2c | 1.78 s | 1.76–1.78 s | 68.87 (55.71–73.46) | described only | 0/5 |
| dvc | 4.25 s | 4.21–4.29 s | 165.58 (132.15–176.96) | described only | 0/5 |

| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| fetchloom | 16 ms | 10.6 MiB | 20.8 MiB | 4 KiB | 0 B | 0 | 0 | 0 |
| pooch | 128 ms | 14.3 MiB | 25.8 MiB | 4 KiB | -8 KiB | 0 | 0 | 0 |
| curl | 340 ms | 9.4 MiB | 18.7 MiB | 0 B | 0 B | 2000 | 2 | 0 |
| datalad | 507 ms | 36.3 MiB | 58.1 MiB | 4 KiB | 0 B | 0 | 0 | 0 |
| aria2c | 1.65 s | 16.6 MiB | 27.5 MiB | 0 B | 0 B | 2000 | 1000 | 0 |
| dvc | 1.66 s | 48.6 MiB | 71 MiB | 9.4 MiB | 244 KiB | 3 | 2 | 0 |

Described only, no verdict: fetchloom 26 ms against 128 ms for pooch, the fastest other tool that passed every run; pooch's time over fetchloom's is 4.97, bootstrap spread 4.00 to 5.26.

On this link the in-flight estimate has a floor of 2 ms.

Importing pooch took 81 ms more, and its whole process took 249 ms.

Each tool checks something else when nothing changed: fetchloom trusts each file's size and modification time, hashing a file whose time is too recent to trust, DVC trusts its own record of each file, datalad that each file is in its store, curl asks the server with `-z` and then hashes every file with `sha256sum -c`, and aria2c and pooch hash every file again.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s6-lan-ext4-dark.svg">
  <img src="../../assets/bench/s6-lan-ext4.svg" alt="sync again, nothing changed">
</picture>

## s13: A full integrity check, this machine's disk (ext4)

This machine's disk, no network: 1,000 files of 2 MiB each already in place, every byte checked against its SHA-256 from a cold disk cache, median of 5 runs.

| tool | median | range | vs fetchloom | verdict | failed |
|---|---:|---:|---:|---|---:|
| fetchloom | 2.02 s | 1.77–2.04 s |  |  | 0/5 |
| sha256sum | 2.60 s | 2.59–2.61 s | 1.29 (1.28–1.47) | described only | 0/5 |
| pooch | 2.72 s | 2.63–2.82 s | 1.40 (1.34–1.49) | described only | 0/5 |
| datalad | 6.41 s | 6.35–6.45 s | 3.19 (3.15–3.59) | described only | 0/5 |

| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| fetchloom | 2.84 s | 24.6 MiB | 31.6 MiB | 0 B | 0 B | 0 | 0 | 0 |
| sha256sum | 1.64 s | 1 MiB | 3.6 MiB | 0 B | 0 B | 0 | 0 | 0 |
| pooch | 1.85 s | 14.3 MiB | 25.6 MiB | 8 KiB | -8 KiB | 0 | 0 | 0 |
| datalad | 5.46 s | 28.6 MiB | 73.7 MiB | 1000 KiB | 176 KiB | 0 | 0 | 0 |

Described only, no verdict: fetchloom 2.02 s against 2.60 s for sha256sum, the fastest other tool that passed every run; sha256sum's time over fetchloom's is 1.29, bootstrap spread 1.28 to 1.47.

Importing pooch took 136 ms more, and its whole process took 2.93 s.

Each tool runs its documented check of every file: fetchloom `fetchloom status --verify`, sha256sum `sha256sum -c` over the files curl downloaded, pooch its `retrieve` of each file, which hashes the copy it has against its known hash, and datalad `git annex fsck`. aria2c's `--check-integrity` asks the server for each file before it checks it, so it isn't a local integrity check, and DVC has no command that hashes every file again; neither is here.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s13-local-ext4-dark.svg">
  <img src="../../assets/bench/s13-local-ext4.svg" alt="a full integrity check">
</picture>

## Offline checks

12 files of 100 KiB each. Each check ran with the network and name lookups shut: the command ran in a network namespace that holds only loopback and a mount namespace that hides the resolver's file and sockets. Before the checks, a public name had to fail at the resolver and the lab server, found by its hosts entry, at the connection inside it, while the lab server answered outside it. They're checks that pass or fail, not speeds. A cell reads n/a when the tool keeps no cache to restore from, or when only fetchloom is checked.

- Warm cache restore: a second project is restored from what the first one's run left, with fetchloom's `sync --offline`, DVC's `checkout`, pooch's `retrieve` from its cache and datalad's `get` from a clone of the first project; curl and aria2c keep no cache.
- Folder mirror restore: a teammate with an empty cache runs fetchloom's `sync --locked --mirror` on the folder the first teammate pushed to, as in s11.
- Missing pin: fetchloom's `--offline sync` of a project with a dataset that data.lock does not pin must fail with exit 20, saying it needs a new entry in data.lock.

| tool | warm cache restore | folder mirror restore | missing pin |
|---|---|---|---|
| fetchloom | pass | pass | pass |
| curl | n/a | n/a | n/a |
| aria2c | n/a | n/a | n/a |
| pooch | pass | n/a | n/a |
| dvc | pass | n/a | n/a |
| datalad | pass | n/a | n/a |

## Live services, over the internet

Absolute times depend on the connection, so only the paired ratios are compared.

Each service's own tool runs beside fetchloom in every round, in alternating order (ABBA), so a service's slow minute meets both alike, and its time over fetchloom's pairs the rounds. Vs fetchloom carries a 95% interval. The ratios hold for that run alone, so they get no verdict and confirm none of the lab's. File comparisons retain layout and content differences, and a content difference fails the run.

Dataverse's full dataset isn't in the real run: it holds a tabular file that Dataverse ingested, which fetchloom takes as the original TSV and datahugger as the ingested TAB, so no pair of runs could pass the shared check. The figshare article isn't in it either: the live budget of 1.3 hours has room for four services at 20 minutes each, and it would be a fifth.

### awsopendata

| tool | median | range | vs fetchloom | paired rounds | CPU | largest process | disk use | requests | failed |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
| aws | 20.50 s | 18.62–28.09 s | 1.06 (0.94–1.31) | 10 | 1.39 s | 94 MiB | 6.4 MiB | n/a | 0/10 |
| fetchloom | 19.34 s | 18.20–23.26 s |  |  | 367 ms | 54.5 MiB | 7.6 MiB | n/a | 0/10 |

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/live-awsopendata-dark.svg">
  <img src="../../assets/bench/live-awsopendata.svg" alt="awsopendata">
</picture>

### huggingface

| tool | median | range | vs fetchloom | paired rounds | CPU | largest process | disk use | requests | failed |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
| fetchloom | 11.91 s | 10.46–15.04 s |  |  | 1.63 s | 64.4 MiB | 79.7 MiB | n/a | 0/10 |
| hf | 14.23 s | 13.01–32.10 s | 1.23 (1.04–1.39) | 10 | 2.64 s | 129.6 MiB | 79.7 MiB | n/a | 0/10 |

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/live-huggingface-dark.svg">
  <img src="../../assets/bench/live-huggingface.svg" alt="huggingface">
</picture>

### kaggle

| tool | median | range | vs fetchloom | paired rounds | CPU | largest process | disk use | requests | failed |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
| fetchloom | 6.77 s | 5.72–8.92 s |  |  | 441 ms | 39.7 MiB | 50.6 MiB | n/a | 0/10 |
| kagglehub | 5.55 s | 4.80–6.69 s | 0.87 (0.72–1.04) | 10 | 1.13 s | 44.6 MiB | 50.5 MiB | n/a | 0/10 |

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/live-kaggle-dark.svg">
  <img src="../../assets/bench/live-kaggle.svg" alt="kaggle">
</picture>

### zenodo

| tool | median | range | vs fetchloom | paired rounds | CPU | largest process | disk use | requests | failed |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
| zenodo_get | 3.77 min | 2.68–6.74 min | 1.32 (1.02–1.58) | 10 | 2.28 s | 51.3 MiB | 102 MiB | n/a | 0/10 |
| fetchloom | 2.80 min | 2.39–3.99 min |  |  | 1.82 s | 49.2 MiB | 102.1 MiB | n/a | 0/10 |

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/live-zenodo-dark.svg">
  <img src="../../assets/bench/live-zenodo.svg" alt="zenodo">
</picture>

- zenodo round 1: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- zenodo round 2: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- zenodo round 3: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- zenodo round 4: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- zenodo round 5: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- zenodo round 6: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- zenodo round 7: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- zenodo round 8: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- zenodo round 9: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- zenodo round 10: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- huggingface round 1: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- huggingface round 2: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- huggingface round 3: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- huggingface round 4: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- huggingface round 5: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- huggingface round 6: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- huggingface round 7: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- huggingface round 8: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- huggingface round 9: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- huggingface round 10: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- kaggle round 1: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- kaggle round 2: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- kaggle round 3: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- kaggle round 4: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- kaggle round 5: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- kaggle round 6: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- kaggle round 7: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- kaggle round 8: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- kaggle round 9: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- kaggle round 10: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- awsopendata round 1: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- awsopendata round 2: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- awsopendata round 3: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- awsopendata round 4: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- awsopendata round 5: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- awsopendata round 6: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- awsopendata round 7: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- awsopendata round 8: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- awsopendata round 9: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`
- awsopendata round 10: `identical`; differences: `{"changed": [], "only_first": [], "only_second": [], "status": "identical"}`

Sources: `meta.json` and `runs.jsonl` in the supplied results directory.

## Where next

[Performance](README.md) says how to run the benchmark. [Method](method.md) defines the cases and the fairness rules.
