# Speed

This page says what to expect from fetchloom on a home or a poor connection, and what the limits are.

fetchloom can't make your link faster, but it wastes less of it. A file already in the shared cache costs no download. A download that dies at 90% picks up where it stopped. A project with ten datasets that haven't changed checks sizes and times instead of asking the network. On a bad link that is most of the difference.

## What the benchmark found

The 0.1.0 benchmark ran fetchloom beside curl, aria2c, pooch, DVC, DataLad, rsync and cp on one machine, over a lab network shaped like home broadband (100 Mbit/s, 20 ms) and a poor connection (10 Mbit/s, 300 ms, 3% loss), then against four real services. Every tool's output was checked against the pinned hashes. [Benchmarks](../dev/performance/benchmarks.md) has every table, and [how the benchmark works](../dev/performance/method.md) says what a verdict needs.

Where fetchloom is ahead, it's because it skips work. A case gets a verdict only after 15 paired rounds, with a confidence interval clear of a 5% margin. The other cases ran 5 rounds, so they only describe what happened:

| case | fetchloom | fastest other tool | result |
|---|---:|---:|---|
| sync again, nothing changed | 26 ms | 128 ms, pooch | described |
| a full integrity check | 2.0 s | 2.6 s, sha256sum | described |
| the next version of a dataset, at home | 1.25 s | 1.40 s, curl | faster |
| many files through a redirect, at home | 13.3 s | 15.2 s, curl | faster |
| one large file on the poor link | 30 s | 1.0 min, pooch | faster than pooch; aria2c, also 1.0 min, too noisy to call |

Placing the same data in a second project took 119 ms and 292 KiB of disk. cp was quicker at 95 ms, but wrote a second 97.7 MiB copy.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../assets/bench/hero-s2r-home-ext4-dark.svg">
  <img src="../assets/bench/hero-s2r-home-ext4.svg" alt="many files through a redirect at home: fetchloom 1.1 times faster than curl">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../assets/bench/hero-s12-home-ext4-dark.svg">
  <img src="../assets/bench/hero-s12-home-ext4.svg" alt="the next version at home: fetchloom 1.1 times faster than curl">
</picture>

Where the link itself is the limit, fetchloom matches the best tool and no more. One large file at home, a link that drops for 10 s, and a resume after Ctrl-C all came out even with curl or aria2c:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../assets/bench/hero-s1-home-ext4-dark.svg">
  <img src="../assets/bench/hero-s1-home-ext4.svg" alt="one large file at home: even with curl">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../assets/bench/hero-s10-home-ext4-dark.svg">
  <img src="../assets/bench/hero-s10-home-ext4.svg" alt="the link drops for 10 s at home: even with aria2c">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../assets/bench/hero-s7-home-ext4-dark.svg">
  <img src="../assets/bench/hero-s7-home-ext4.svg" alt="resume after an interruption at home: even with curl">
</picture>

## Where it is slower, and why

Almost every slower case has one cause: fetchloom waits for each file to reach the disk.

When a program saves a file, your computer first holds the bytes in memory and writes them to the disk a moment later. That's fast, but if the power dies in that moment the file can end up with missing or garbage bytes. Waiting until the bytes are really on the disk is called a flush.

fetchloom flushes every file before it enters the cache, because the cache names each file by its fingerprint and every project trusts that name from then on. A file with the right name and the wrong bytes would break that promise for all of them. curl, pooch and plain rsync don't flush, so they finish sooner but leave the gap open. On Linux it keeps the cost down by flushing a large batch of small downloads in one go instead of one by one. There's no switch to turn it off, since one damaged file in a shared cache would reach every project that uses it.

The cost shows where many small files arrive quickly. The benchmark also ran curl and rsync with a flush added, to show what the same safety costs them:

- **10,000 tiny files, local network:** 3.0 s against 2.2 s for curl, and 2.4 s for curl followed by a flush.
- **A zip of 10,000 tiny files, at home:** 4.7 s against 4.3 s for curl, and 4.6 s for curl followed by a flush.
- **A tar.gz of 100 files, at home:** 2.8 s against 2.4 s for curl. curl followed by a flush also took 2.8 s.
- **A team's shared folder, local network:** 577 ms against 335 ms for rsync. rsync with a flush per file took 11.4 s.

On the poor link, many small files came out at 33.5 s against 29.7 s for aria2c. That link's 3% loss makes each run vary a lot, so the difference isn't settled either way.

## Real services

On the live services, fetchloom and each service's own tool took turns, 10 rounds each, and every pair of runs left identical files. One session on the live internet can't be repeated, so these get no verdict:

| service | fetchloom | its own tool |
|---|---:|---:|
| Zenodo | 2.8 min | 3.8 min, zenodo_get |
| Hugging Face | 11.9 s | 14.2 s, hf |
| AWS Open Data | 19.3 s | 20.5 s, aws |
| Kaggle | 6.8 s | 5.6 s, kagglehub |

## Where next

[Poor connections](guides/poor-connections.md) shows what a dying download looks like and how resume works. [Cache and placement](concepts/cache-and-placement.md) explains why a second project costs no second download. [Benchmarks](../dev/performance/benchmarks.md) has the full tables.
