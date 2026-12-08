# Benchmarks

Measurements from the recorded commands and checked outputs. The conditions say which binary and machines they ran on.

## Conditions

- seed: `1729`
- fetchloom: `fetchloom 0.1.0`; repository: `70a3d9fc3ed876ae4a10752c4fa534940fe002df`
- versions: fetchloom `fetchloom 0.1.0`; curl `curl 8.18.0 (x86_64-redhat-linux-gnu) libcurl/8.18.0 OpenSSL/3.5.8 zlib/1.3.1.zlib-ng brotli/1.2.0 libidn2/2.3.8 libpsl/0.21.5 libssh/0.12.2/openssl/zlib nghttp2/1.68.0 ngtcp2/1.22.1 nghttp3/1.18.0 mit-krb5/1.22.2 OpenLDAP/2.6.13`; curl+sync `curl 8.18.0 (x86_64-redhat-linux-gnu) libcurl/8.18.0 OpenSSL/3.5.8 zlib/1.3.1.zlib-ng brotli/1.2.0 libidn2/2.3.8 libpsl/0.21.5 libssh/0.12.2/openssl/zlib nghttp2/1.68.0 ngtcp2/1.22.1 nghttp3/1.18.0 mit-krb5/1.22.2 OpenLDAP/2.6.13`; aria2c `aria2 version 1.37.0`; pooch `v1.8.2`; dvc `3.63.0`; datalad `datalad 1.7.2`; rsync `rsync version 3.5.0-g41cb6b71 protocol version 32`; rsync+fsync `rsync version 3.5.0-g41cb6b71 protocol version 32`; sha256sum `sha256sum (GNU coreutils) 9.10`; cp `cp (GNU coreutils) 9.10`; fetchloom+control `fetchloom 0.1.0`
- disk: a local solid-state disk; ext4 on a loop image there
- measured commands pinned to 4 CPU threads; the lab's server had 2 CPU threads
- supplied executable SHA-256: `6d27d60eddaab5114d504c922a881516925794f4bdc18f441832b71e479510ba`
- politeness budget: at most 4 requests in flight to one host, for every tool
- recorded `2026-12-08T00:53:10.555175+00:00`: ext4/home/s1, ext4/home/s10, ext4/home/s12, ext4/home/s2r, ext4/home/s4, ext4/home/s7, ext4/home/s8, ext4/lan/s11, ext4/lan/s3, ext4/lan/s5, ext4/lan/s6, ext4/local/s13, ext4/poor/s1, ext4/poor/s14, ext4/poor/s2r on `{"ext4": "ext4 rw,relatime,seclabel"}`

- seed: `1729`
- fetchloom: `fetchloom 0.1.0`; repository: `70a3d9fc3ed876ae4a10752c4fa534940fe002df`
- versions: fetchloom `fetchloom 0.1.0`; curl `curl 8.18.0 (x86_64-redhat-linux-gnu) libcurl/8.18.0 OpenSSL/3.5.8 zlib/1.3.1.zlib-ng brotli/1.2.0 libidn2/2.3.8 libpsl/0.21.5 libssh/0.12.2/openssl/zlib nghttp2/1.68.0 ngtcp2/1.22.1 nghttp3/1.18.0 mit-krb5/1.22.2 OpenLDAP/2.6.13`; curl+sync `curl 8.18.0 (x86_64-redhat-linux-gnu) libcurl/8.18.0 OpenSSL/3.5.8 zlib/1.3.1.zlib-ng brotli/1.2.0 libidn2/2.3.8 libpsl/0.21.5 libssh/0.12.2/openssl/zlib nghttp2/1.68.0 ngtcp2/1.22.1 nghttp3/1.18.0 mit-krb5/1.22.2 OpenLDAP/2.6.13`; aria2c `aria2 version 1.37.0`; pooch `v1.8.2`; dvc `3.63.0`; datalad `datalad 1.7.2`; rsync `rsync version 3.5.0-g41cb6b71 protocol version 32`; rsync+fsync `rsync version 3.5.0-g41cb6b71 protocol version 32`; sha256sum `sha256sum (GNU coreutils) 9.10`; cp `cp (GNU coreutils) 9.10`; fetchloom+control `fetchloom 0.1.0`
- disk: a local solid-state disk; xfs on a loop image there
- measured commands pinned to 4 CPU threads; the lab's server had 2 CPU threads
- supplied executable SHA-256: `6d27d60eddaab5114d504c922a881516925794f4bdc18f441832b71e479510ba`
- politeness budget: at most 4 requests in flight to one host, for every tool
- recorded `2026-12-08T09:18:45.257017+00:00`: xfs/lan/s5 on `{"xfs": "xfs rw,relatime,seclabel,inode64,logbufs=8,logbsize=32k,noquota"}`

- seed: `1729`
- fetchloom: `fetchloom 0.1.0`; repository: `70a3d9fc3ed876ae4a10752c4fa534940fe002df`
- versions: fetchloom `fetchloom 0.1.0`; curl `curl 8.18.0 (x86_64-redhat-linux-gnu) libcurl/8.18.0 OpenSSL/3.5.8 zlib/1.3.1.zlib-ng brotli/1.2.0 libidn2/2.3.8 libpsl/0.21.5 libssh/0.12.2/openssl/zlib nghttp2/1.68.0 ngtcp2/1.22.1 nghttp3/1.18.0 mit-krb5/1.22.2 OpenLDAP/2.6.13`; aria2c `aria2 version 1.37.0`; pooch `v1.8.2`; dvc `3.63.0`; datalad `datalad 1.7.2`
- disk: a local solid-state disk; ext4 on a loop image there
- supplied executable SHA-256: `6d27d60eddaab5114d504c922a881516925794f4bdc18f441832b71e479510ba`
- politeness budget: at most 4 requests in flight to one host, for every tool
- recorded `2026-12-08T09:21:55.380440+00:00`: capability run on `{"ext4": "ext4 rw,relatime,seclabel"}`

- seed: `1729`
- fetchloom: `fetchloom 0.1.0`; repository: `70a3d9fc3ed876ae4a10752c4fa534940fe002df`
- versions: fetchloom `fetchloom 0.1.0`; aws `aws-cli/2.43.3 Python/3.14.10 exe/x86_64.fedora.44`; zenodo_get `3.1.0`; huggingface_hub `0.35.3`; hf_xet `1.8.0`; kagglehub `0.3.13`
- disk: a local solid-state disk; ext4 on a loop image there
- supplied executable SHA-256: `6d27d60eddaab5114d504c922a881516925794f4bdc18f441832b71e479510ba`
- politeness budget: at most 4 requests in flight to one host, for every tool
- recorded `2026-12-08T09:22:40.560772+00:00`: live run on `{"ext4": "ext4 rw,relatime,seclabel"}`

| profile | stands for | round-trip delay | loss per direction | server egress | queue at the server |
|---|---|---:|---:|---:|---:|
| home | home broadband | 20 ms | 0% | 100 Mbit/s | 0.5 s, 4,250 packets |
| poor | poor connection | 300 ms | 3% | 10 Mbit/s | 1 s, 959 packets |
| lan | local network | 0 ms | 0% | unlimited | none |

a command-line tool's clock runs from its start to its exit, including interpreter startup, resolution and verification. pooch, a library, is timed around its calls inside an interpreter that has already imported it, with the import beside it. warmups are excluded. the server's log gives each run's connections and the most requests it had in flight to one host, HTTP/2 streams included: a request counts from its arrival until it was logged, and for at least a round trip, since a client sends its next request on a slot only after the last answer reaches it; a run past the budget is counted beside the tool, not failed. tables use successful runs only; failures are counted, a run past its configured deadline counts as timed out, and a tool with any failed or timed-out run has no chart bar. CPU is user plus system time of every process a command started, from the cgroup each run has to itself, so helpers and workers count; for pooch it is its calls' own. peak memory is the most anonymous memory those processes held at once, read from the cgroup every 20 ms, and largest process is the biggest single process's peak, as GNU time reports it. written is what a run wrote to the measured disk, from the cgroup's io.stat after a flush, and disk is the free-space change, so a link or reflink counts once. each is the median of a tool's passed runs. bars show the median; the thin line on each spans the fastest and slowest run. every tool runs 5 rounds, and each other tool's time is set over fetchloom's round by round: the table gives the median of those ratios. an interval is the exact distribution-free interval for that median, from the ordered ratios, the sign test's: the k-th smallest to the k-th largest, with k the largest rank whose sign-test tail is at most half of 1 minus the level. it covers the true median at least at its level when the rounds are independent draws, and with too few pairs for its level there is no interval and no verdict, never a narrower one. a row that only describes rests on 5 rounds, which no 95% interval fits, so it shows a paired percentile bootstrap spread of its ratios, 20,000 resamples from seed 1729, marked spread: it shows the rounds' scatter and claims no coverage. in the 9 headline cases, s1 and s2r at home, s1, s2r and s14 on the poor link, s5 on the local network, and s7, s10 and s12 at home, fetchloom, its control and each comparator frozen from the pilot run 10 rounds more, so each verdict rests on 15 pairs, a number the pilot's projection decided once, before any main-run result, and no round is added after one. a case freezes the pilot's fastest other tool that passed every run within the budget, and the next fastest too when its time was within 5% of it; a flush control is never frozen. a frozen comparator's interval in a headline case is 99.583%, marked in its row: the 12 comparisons split a 5% error by bonferroni, so when the rounds are independent the chance that any of these intervals misses its true median is at most 5%. with 15 pairs it runs from the 2nd smallest ratio to the 2nd largest, so a verdict tolerates 1 round on the wrong side. the control arm's interval is 95%, from its 15 pairs, and the other tools in a headline case run 5 rounds and describe. only a frozen comparator's row in a headline case gets a verdict: fetchloom faster when the interval's lower end is above 1.05, the other tool faster when its upper end is below 0.95, even when the whole interval sits inside 0.95 to 1.05, and inconclusive otherwise. every other row describes and claims nothing. the control arm, fetchloom run again, is never a rival: on every link without loss its 95% interval must sit inside 0.97 to 1.03, or fetchloom's runs varied too much against each other, from the machine or from its own waits on the disk, and the case has no verdict; on the poor link its width is the network's own. a case where fetchloom failed a run has no verdict. `hero-*` cards repeat the headline verdicts that are not inconclusive, for the README.

## s1: One large file, home broadband (ext4)

home broadband, about 100 Mbit and 20 ms: 1 file of 256 MiB, downloaded and checked, median of 5 or 15 runs.

| tool | median | min to max | time over fetchloom's, 95% interval unless marked, or bootstrap spread | verdict | CPU | peak memory | largest process | written | disk | requests | connections | most in flight to a host, estimated | failures |
|---|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| fetchloom | 22.88 s | 22.85 s to 22.89 s |  |  | 3.67 s | 20.9 MiB | 33 MiB | 256.2 MiB | 256.1 MiB | 1 | 1 | 1 | 0/15 |
| fetchloom+control | 22.88 s | 22.85 s to 22.93 s | 1.00 [1.00, 1.00] | control arm, never a rival | 3.69 s | 20.9 MiB | 33 MiB | 256.2 MiB | 256.1 MiB | 1 | 1 | 1 | 0/15 |
| curl | 22.97 s | 22.93 s to 22.97 s | 1.00 [1.00, 1.01] at 99.583% | even | 3.78 s | 3 MiB | 14.3 MiB | 256 MiB | 256 MiB | 1 | 1 | 1 | 0/15 |
| pooch | 23.36 s | 23.33 s to 23.44 s | 1.02 [1.02, 1.02] at 99.583% | even | 8.04 s | 25 MiB | 40.8 MiB | 256 MiB | 256 MiB | 1 | 1 | 1 | 0/15 |
| aria2c | 24.00 s | 23.98 s to 24.01 s | 1.05 [1.05, 1.05] spread | descriptive | 2.96 s | 9 MiB | 20 MiB | 256 MiB | 256 MiB | 6 | 6 | 4 | 0/5 |
| datalad | 24.16 s | 24.10 s to 24.18 s | 1.06 [1.05, 1.06] spread | descriptive | 7.13 s | 60.7 MiB | 84.1 MiB | 256.7 MiB | 256.2 MiB | 1 | 1 | 1 | 0/5 |
| dvc | 25.73 s | 25.67 s to 25.76 s | 1.12 [1.12, 1.13] spread | descriptive | 6.96 s | 49.7 MiB | 75.4 MiB | 257.6 MiB | 256.2 MiB | 11 | 1 | 1 | 0/5 |

verdict (headline, 99.583% interval): fetchloom 22.88 s against 22.97 s for curl, a comparator frozen before these runs; curl's time over fetchloom's is 1.00, interval 1.00 to 1.01: even.

verdict (headline, 99.583% interval): fetchloom 22.88 s against 23.36 s for pooch, a comparator frozen before these runs; pooch's time over fetchloom's is 1.02, interval 1.02 to 1.02: even.
the control arm, fetchloom run again, came to 1.00, 95% interval 1.00 to 1.00.

what each tool flushed to disk before it said done: fetchloom flushes each file before it takes its name in the cache; aria2c flushes each file as it finishes, though it writes the file under its final name from the start; dvc and datalad flush only their own records; curl and pooch flush nothing. flushing costs time, most where many small files are written; no case here cuts the power.

the most in flight is an estimate on every link: nginx cannot see a request still outstanding at the client, before it arrives or once its answer has left, so each request counts from its arrival until nginx logged it, and for at least the link's round trip.

pooch's times are its calls inside a warm interpreter, as a notebook makes them, and its CPU is theirs: importing it took 125 ms more, and its whole process 23.58 s.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s1-home-ext4-dark.svg">
  <img src="../../assets/bench/s1-home-ext4.svg" alt="one large file">
</picture>

## s10: The link drops for 10 s, home broadband (ext4)

home broadband, about 100 Mbit and 20 ms: a 256 MiB download whose link drops at 10 s for 10 s, with nothing stopped, median of 5 or 15 runs.

| tool | median | min to max | time over fetchloom's, 95% interval unless marked, or bootstrap spread | verdict | CPU | peak memory | largest process | written | disk | requests | connections | most in flight to a host, estimated | failures |
|---|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| fetchloom+control | 36.48 s | 36.40 s to 36.75 s | 1.00 [1.00, 1.00] | control arm, never a rival | 3.82 s | 27.6 MiB | 39.7 MiB | 256.4 MiB | 256.1 MiB | 5 | 4 | 3 | 0/15 |
| fetchloom | 36.54 s | 36.34 s to 36.67 s |  |  | 3.80 s | 26.6 MiB | 38.3 MiB | 256.4 MiB | 256.1 MiB | 5 | 4 | 3 | 0/15 |
| aria2c | 36.63 s | 36.33 s to 36.91 s | 1.00 [0.99, 1.01] at 99.583% | even | 2.86 s | 9 MiB | 19.8 MiB | 256 MiB | 256 MiB | 6 | 6 | 4 | 0/15 |
| pooch | 38.02 s | 37.09 s to 40.32 s | 1.04 [1.02, 1.08] at 99.583% | inconclusive | 7.96 s | 25.5 MiB | 40.9 MiB | 256 MiB | 256 MiB | 1 | 1 | 1 | 0/15 |
| curl | 39.46 s | 36.90 s to 40.22 s | 1.08 [1.01, 1.11] spread | descriptive | 3.72 s | 3 MiB | 14.4 MiB | 256 MiB | 256 MiB | 1 | 1 | 1 | 0/5 |
| datalad | 39.84 s | 37.90 s to 40.23 s | 1.09 [1.03, 1.10] spread | descriptive | 7.57 s | 58.7 MiB | 82.3 MiB | 256.7 MiB | 256.2 MiB | 1 | 1 | 1 | 0/5 |
| dvc | 41.56 s | 40.57 s to 43.00 s | 1.13 [1.11, 1.17] spread | descriptive | 6.92 s | 50.7 MiB | 74.8 MiB | 257.6 MiB | 256.2 MiB | 11 | 1 | 1 | 0/5 |

verdict (headline, 99.583% interval): fetchloom 36.54 s against 36.63 s for aria2c, a comparator frozen before these runs; aria2c's time over fetchloom's is 1.00, interval 0.99 to 1.01: even.

verdict (headline, 99.583% interval): fetchloom 36.54 s against 38.02 s for pooch, a comparator frozen before these runs; pooch's time over fetchloom's is 1.04, interval 1.02 to 1.08: inconclusive.
the control arm, fetchloom run again, came to 1.00, 95% interval 1.00 to 1.00.

what each tool flushed to disk before it said done: fetchloom flushes each file before it takes its name in the cache; aria2c flushes each file as it finishes, though it writes the file under its final name from the start; dvc and datalad flush only their own records; curl and pooch flush nothing. flushing costs time, most where many small files are written; no case here cuts the power.

the most in flight is an estimate on every link: nginx cannot see a request still outstanding at the client, before it arrives or once its answer has left, so each request counts from its arrival until nginx logged it, and for at least the link's round trip.

pooch's times are its calls inside a warm interpreter, as a notebook makes them, and its CPU is theirs: importing it took 126 ms more, and its whole process 38.25 s.

| tool | with the drop | unbroken, s1 on this link | added | idle once the link was back | server body bytes / dataset size |
|---|---:|---:|---:|---:|---:|
| fetchloom+control | 36.48 s | 22.88 s | +13.60 s | 3.49 s | 1.034x |
| fetchloom | 36.54 s | 22.88 s | +13.66 s | 3.50 s | 1.031x |
| datalad | 39.84 s | 24.16 s | +15.68 s | 5.95 s | 1.000x |
| pooch | 38.02 s | 23.36 s | +14.66 s | 5.04 s | 1.000x |
| dvc | 41.56 s | 25.73 s | +15.83 s | 5.94 s | 1.000x |
| aria2c | 36.63 s | 24.00 s | +12.64 s | 3.19 s | 1.029x |
| curl | 39.46 s | 22.97 s | +16.50 s | 6.76 s | 1.000x |

the link drops at 10 s for 10 s, both ways, and nothing is stopped: new packets are lost while those already queued still arrive. the unbroken time is the same tool's median in s1, the same file on the same link. idle is how long after the link came back the client went on to receive another 64 KiB, the median of passed runs.

server body bytes / dataset size counts the body bytes of the server's whole and partial answers for the dataset's files, so it says what a tool asked for again; the server cannot see packets the network sent twice.


<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s10-home-ext4-dark.svg">
  <img src="../../assets/bench/s10-home-ext4.svg" alt="the link drops for 10 s">
</picture>

## s12: The next version, home broadband (ext4)

home broadband, about 100 Mbit and 20 ms: 1,000 files of 100 KiB each already in place, brought to the dataset's next version, in which one file in ten changed, median of 5 or 15 runs.

| tool | median | min to max | time over fetchloom's, 95% interval unless marked, or bootstrap spread | verdict | CPU | peak memory | largest process | written | disk | requests | connections | most in flight to a host, estimated | failures |
|---|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| fetchloom+control | 1.25 s | 1.23 s to 1.28 s | 1.00 [0.99, 1.01] | control arm, never a rival | 322 ms | 34.6 MiB | 47.6 MiB | 10.2 MiB | 9.8 MiB | 100 | 4 | 4 | 0/15 |
| fetchloom | 1.25 s | 1.23 s to 1.34 s |  |  | 327 ms | 35 MiB | 47.5 MiB | 10.2 MiB | 9.8 MiB | 100 | 4 | 4 | 0/15 |
| curl | 1.40 s | 1.35 s to 1.48 s | 1.12 [1.06, 1.13] at 99.583% | fetchloom faster | 405 ms | 3.4 MiB | 14.8 MiB | 9.8 MiB | -188 KiB | 100 | 1 | 4 | 0/15 |
| datalad | 3.14 s | 3.07 s to 3.24 s | 2.48 [2.42, 2.61] spread | descriptive | 2.50 s | 136.2 MiB | 168.5 MiB | 15.2 MiB | 12.1 MiB | 100 | 16 | 4 | 0/5 |
| dvc | 6.87 s | 6.81 s to 6.99 s | 5.48 [5.33, 5.64] spread | descriptive | 2.48 s | 52.2 MiB | 78.1 MiB | 24.1 MiB | 10.5 MiB | 111 | 6 | 4 | 0/5 |
| pooch | 15.65 s | 15.57 s to 15.70 s | 12.56 [12.20, 12.63] spread | descriptive | 2.37 s | 25.6 MiB | 41.4 MiB | 9.8 MiB | -8 KiB | 100 | 100 | 1 | 0/5 |
| aria2c | 28.63 s | 28.18 s to 29.12 s | 22.96 [22.08, 23.43] spread | descriptive | 3.37 s | 16.7 MiB | 27.6 MiB | 10.2 MiB | 0 B | 1100 | 1000 | 4 | 0/5 |

verdict (headline, 99.583% interval): fetchloom 1.25 s against 1.40 s for curl, the comparator frozen before these runs; curl's time over fetchloom's is 1.12, interval 1.06 to 1.13: fetchloom faster.
the control arm, fetchloom run again, came to 1.00, 95% interval 0.99 to 1.01.

what each tool flushed to disk before it said done: fetchloom flushes each file before it takes its name in the cache; aria2c flushes each file as it finishes, though it writes the file under its final name from the start; dvc and datalad flush only their own records; curl and pooch flush nothing. flushing costs time, most where many small files are written; no case here cuts the power.

the most in flight is an estimate on every link: nginx cannot see a request still outstanding at the client, before it arrives or once its answer has left, so each request counts from its arrival until nginx logged it, and for at least the link's round trip.

pooch's times are its calls inside a warm interpreter, as a notebook makes them, and its CPU is theirs: importing it took 137 ms more, and its whole process 15.89 s.

| tool | server body bytes / dataset size |
|---|---:|
| dvc | 0.100x |
| curl | 0.100x |
| fetchloom+control | 0.100x |
| aria2c | 1.099x |
| pooch | 0.100x |
| datalad | 0.100x |
| fetchloom | 0.100x |

each tool updates its own documented way: fetchloom and DVC sync and pull after a git pull brings the new data.lock or data.dvc, datalad gets after `datalad update`, pooch retrieves each file by its new hash, aria2c checks each file it has with `--check-integrity` and curl runs `sha256sum -c` over the files it has against the new list, then fetches only the files that are missing or wrong and checks those. the dataset is the new version, so a tool that fetches only what changed asks for about 0.1 of it.

server body bytes / dataset size counts the body bytes of the server's whole and partial answers for the dataset's files, so it says what a tool asked for again; the server cannot see packets the network sent twice.


<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s12-home-ext4-dark.svg">
  <img src="../../assets/bench/s12-home-ext4.svg" alt="the next version">
</picture>

## s2r: Many files through a redirect, home broadband (ext4)

home broadband, about 100 Mbit and 20 ms: 1,000 files of 100 KiB each, each link sent on to a second host, downloaded and checked, median of 5 or 15 runs.

| tool | median | min to max | time over fetchloom's, 95% interval unless marked, or bootstrap spread | verdict | CPU | peak memory | largest process | written | disk | requests | connections | most in flight to a host, estimated | failures |
|---|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| fetchloom | 13.25 s | 13.05 s to 13.60 s |  |  | 2.83 s | 48.2 MiB | 60.8 MiB | 102 MiB | 99 MiB | 2000 | 8 | 4 | 0/15 |
| fetchloom+control | 13.27 s | 13.10 s to 13.97 s | 1.00 [0.98, 1.01] | control arm, never a rival | 2.85 s | 47.8 MiB | 60.4 MiB | 102.6 MiB | 99 MiB | 2000 | 8 | 4 | 0/15 |
| curl | 15.21 s | 15.09 s to 15.36 s | 1.14 [1.13, 1.16] at 99.583% | fetchloom faster | 2.88 s | 9.5 MiB | 19 MiB | 97.7 MiB | 97.7 MiB | 2000 | 2 | 4 | 0/15 |
| curl+sync | 15.41 s | 15.31 s to 15.60 s | 1.16 [1.15, 1.17] spread | descriptive | 2.89 s | 9.5 MiB | 19 MiB | 97.7 MiB | 97.7 MiB | 2000 | 2 | 4 | 0/5 |
| datalad | 21.14 s | 20.20 s to 21.27 s | 1.58 [1.51, 1.61] spread | descriptive | 14.36 s | 193.1 MiB | 215.5 MiB | 143.1 MiB | 117.2 MiB | 2000 | 32 | 4 | 0/5 |
| dvc | 22.35 s | 22.18 s to 22.50 s | 1.68 [1.66, 1.70] spread | descriptive | 7.24 s | 56.8 MiB | 79.9 MiB | 134.3 MiB | 100.4 MiB | 2019 | 9 | 4 | 0/5 |
| aria2c | 32.93 s | 32.82 s to 33.47 s | 2.47 [2.45, 2.54] spread | descriptive | 2.64 s | 16.8 MiB | 27.8 MiB | 101.7 MiB | 97.7 MiB | 2000 | 4 | 4 | 0/5 |
| pooch | 3.59 min | 3.59 min to 3.59 min | 16.14 [16.03, 16.34] spread | descriptive | 28.85 s | 26.7 MiB | 41.4 MiB | 97.7 MiB | 97.7 MiB | 2000 | 2000 | 1 | 0/5 |

verdict (headline, 99.583% interval): fetchloom 13.25 s against 15.21 s for curl, the comparator frozen before these runs; curl's time over fetchloom's is 1.14, interval 1.13 to 1.16: fetchloom faster.
the control arm, fetchloom run again, came to 1.00, 95% interval 0.98 to 1.01.

what each tool flushed to disk before it said done: fetchloom flushes each file before it takes its name in the cache; aria2c flushes each file as it finishes, though it writes the file under its final name from the start; curl+sync flushes the whole filesystem once curl is done; dvc and datalad flush only their own records; curl and pooch flush nothing. flushing costs time, most where many small files are written; no case here cuts the power.

the most in flight is an estimate on every link: nginx cannot see a request still outstanding at the client, before it arrives or once its answer has left, so each request counts from its arrival until nginx logged it, and for at least the link's round trip.

pooch's times are its calls inside a warm interpreter, as a notebook makes them, and its CPU is theirs: importing it took 125 ms more, and its whole process 3.59 min.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s2r-home-ext4-dark.svg">
  <img src="../../assets/bench/s2r-home-ext4.svg" alt="many files through a redirect">
</picture>

## s4: Download and unpack, home broadband (ext4)

home broadband, about 100 Mbit and 20 ms: a zip of 10,000 files of 4 KiB each, downloaded, checked and unpacked, median of 5 runs.

| tool | median | min to max | time over fetchloom's, 95% interval unless marked, or bootstrap spread | verdict | CPU | peak memory | largest process | written | disk | requests | connections | most in flight to a host, estimated | failures |
|---|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| curl | 4.32 s | 4.32 s to 4.33 s | 0.92 [0.91, 0.93] spread | descriptive | 1.10 s | 3 MiB | 14.2 MiB | 79.1 MiB | 79.4 MiB | 1 | 1 | 1 | 0/5 |
| curl+sync | 4.58 s | 4.57 s to 4.67 s | 0.98 [0.97, 0.99] spread | descriptive | 1.11 s | 3 MiB | 14.3 MiB | 79.1 MiB | 79.4 MiB | 1 | 1 | 1 | 0/5 |
| aria2c | 4.61 s | 4.60 s to 4.69 s | 0.99 [0.97, 1.01] spread | descriptive | 1.07 s | 6.6 MiB | 17.3 MiB | 79.1 MiB | 79.4 MiB | 2 | 2 | 2 | 0/5 |
| fetchloom | 4.68 s | 4.66 s to 4.76 s |  |  | 2.16 s | 83.4 MiB | 96.6 MiB | 82.3 MiB | 43.6 MiB | 1 | 1 | 1 | 0/5 |
| pooch | 4.95 s | 4.94 s to 4.96 s | 1.06 [1.04, 1.07] spread | descriptive | 2.06 s | 28.9 MiB | 44.6 MiB | 79.1 MiB | 79.4 MiB | 1 | 1 | 1 | 0/5 |

descriptive, no verdict: fetchloom 4.68 s against 4.32 s for curl, the fastest other tool that passed every run; curl's time over fetchloom's is 0.92, bootstrap spread 0.91 to 0.93.

what each tool flushed to disk before it said done: fetchloom flushes each file before it takes its name in the cache; aria2c flushes each file as it finishes, though it writes the file under its final name from the start; curl+sync flushes the whole filesystem once curl is done; curl and pooch flush nothing. flushing costs time, most where many small files are written; no case here cuts the power.

the most in flight is an estimate on every link: nginx cannot see a request still outstanding at the client, before it arrives or once its answer has left, so each request counts from its arrival until nginx logged it, and for at least the link's round trip.

pooch's times are its calls inside a warm interpreter, as a notebook makes them, and its CPU is theirs: importing it took 124 ms more, and its whole process 5.17 s.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s4-home-ext4-dark.svg">
  <img src="../../assets/bench/s4-home-ext4.svg" alt="download and unpack">
</picture>

## s7: Resume after an interruption, home broadband (ext4)

home broadband, about 100 Mbit and 20 ms: a 256 MiB download stopped at 10 s, then run again to finish, median of 5 or 15 runs.

| tool | median | min to max | time over fetchloom's, 95% interval unless marked, or bootstrap spread | verdict | CPU | peak memory | largest process | written | disk | requests | connections | most in flight to a host, estimated | failures |
|---|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| fetchloom | 13.16 s | 13.12 s to 13.29 s |  |  | 3.54 s | 20.9 MiB | 33.1 MiB | 256.2 MiB | 256.1 MiB | 2 | 2 | 1 | 0/15 |
| fetchloom+control | 13.17 s | 13.11 s to 13.24 s | 1.00 [1.00, 1.00] | control arm, never a rival | 3.54 s | 20.9 MiB | 33.2 MiB | 256.2 MiB | 256.1 MiB | 2 | 2 | 1 | 0/15 |
| curl | 13.29 s | 13.24 s to 13.36 s | 1.01 [1.00, 1.01] at 99.583% | even | 3.63 s | 3 MiB | 14.3 MiB | 256 MiB | 256 MiB | 2 | 2 | 1 | 0/15 |
| aria2c | 14.25 s | 14.03 s to 14.29 s | 1.08 [1.06, 1.09] spread | descriptive | 3.05 s | 9 MiB | 19.9 MiB | 256.1 MiB | 256 MiB | 13 | 12 | 4 | 0/5 |
| datalad | 14.89 s | 14.85 s to 14.93 s | 1.13 [1.12, 1.14] spread | descriptive | 7.54 s | 61.4 MiB | 85 MiB | 256.7 MiB | 256.2 MiB | 2 | 2 | 1 | 0/5 |
| pooch | 23.34 s | 23.31 s to 23.37 s | 1.77 [1.76, 1.78] spread | descriptive | 11.11 s | 26.2 MiB | 41.1 MiB | 364.5 MiB | 256 MiB | 2 | 2 | 1 | 0/5 |
| dvc | 24.92 s | 24.87 s to 24.98 s | 1.89 [1.87, 1.90] spread | descriptive | 9.86 s | 49.3 MiB | 74.9 MiB | 257.9 MiB | 256.2 MiB | 19 | 2 | 1 | 0/5 |

verdict (headline, 99.583% interval): fetchloom 13.16 s against 13.29 s for curl, the comparator frozen before these runs; curl's time over fetchloom's is 1.01, interval 1.00 to 1.01: even.
the control arm, fetchloom run again, came to 1.00, 95% interval 1.00 to 1.00.

what each tool flushed to disk before it said done: fetchloom flushes each file before it takes its name in the cache; aria2c flushes each file as it finishes, though it writes the file under its final name from the start; dvc and datalad flush only their own records; curl and pooch flush nothing. flushing costs time, most where many small files are written; no case here cuts the power.

the most in flight is an estimate on every link: nginx cannot see a request still outstanding at the client, before it arrives or once its answer has left, so each request counts from its arrival until nginx logged it, and for at least the link's round trip.

pooch's times are its calls inside a warm interpreter, as a notebook makes them, and its CPU is theirs: importing it took 80 ms more, and its whole process 23.47 s.

| tool | server body bytes / dataset size |
|---|---:|
| fetchloom | 1.012x |
| pooch | 1.437x |
| datalad | 1.017x |
| fetchloom+control | 1.012x |
| dvc | 1.357x |
| curl | 1.011x |
| aria2c | 1.082x |

wall time is the second attempt. CPU adds both attempts, peak memory is the larger of the two and bytes cover both, written ones included.
the interruption is at 10 s, with a 5 s kill grace period.

server body bytes / dataset size counts the body bytes of the server's whole and partial answers for the dataset's files, so it says what a tool asked for again; the server cannot see packets the network sent twice.


<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s7-home-ext4-dark.svg">
  <img src="../../assets/bench/s7-home-ext4.svg" alt="resume after an interruption">
</picture>

## s8: A compressed archive, home broadband (ext4)

home broadband, about 100 Mbit and 20 ms: a tar.gz of 100 files of csv, about 1 MiB each, downloaded, checked and unpacked, median of 5 runs.

| tool | median | min to max | time over fetchloom's, 95% interval unless marked, or bootstrap spread | verdict | CPU | peak memory | largest process | written | disk | requests | connections | most in flight to a host, estimated | failures |
|---|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| curl | 2.38 s | 2.38 s to 2.44 s | 0.86 [0.85, 0.89] spread | descriptive | 648 ms | 3 MiB | 14.3 MiB | 122 MiB | 122 MiB | 1 | 1 | 1 | 0/5 |
| aria2c | 2.50 s | 2.48 s to 2.55 s | 0.91 [0.90, 0.94] spread | descriptive | 641 ms | 5.5 MiB | 16.1 MiB | 122 MiB | 122 MiB | 1 | 1 | 1 | 0/5 |
| curl+sync | 2.78 s | 2.76 s to 2.81 s | 1.00 [0.99, 1.04] spread | descriptive | 638 ms | 3 MiB | 14.4 MiB | 122 MiB | 122 MiB | 1 | 1 | 1 | 0/5 |
| fetchloom | 2.78 s | 2.66 s to 2.80 s |  |  | 600 ms | 57.6 MiB | 70.8 MiB | 122.2 MiB | 100.5 MiB | 1 | 1 | 1 | 0/5 |
| pooch | 3.10 s | 3.09 s to 3.11 s | 1.11 [1.11, 1.17] spread | descriptive | 1.46 s | 24.4 MiB | 41 MiB | 122 MiB | 122 MiB | 1 | 1 | 1 | 0/5 |

descriptive, no verdict: fetchloom 2.78 s against 2.38 s for curl, the fastest other tool that passed every run; curl's time over fetchloom's is 0.86, bootstrap spread 0.85 to 0.89.

what each tool flushed to disk before it said done: fetchloom flushes each file before it takes its name in the cache; aria2c flushes each file as it finishes, though it writes the file under its final name from the start; curl+sync flushes the whole filesystem once curl is done; curl and pooch flush nothing. flushing costs time, most where many small files are written; no case here cuts the power.

the most in flight is an estimate on every link: nginx cannot see a request still outstanding at the client, before it arrives or once its answer has left, so each request counts from its arrival until nginx logged it, and for at least the link's round trip.

pooch's times are its calls inside a warm interpreter, as a notebook makes them, and its CPU is theirs: importing it took 131 ms more, and its whole process 3.33 s.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s8-home-ext4-dark.svg">
  <img src="../../assets/bench/s8-home-ext4.svg" alt="a compressed archive">
</picture>

## s1: One large file, poor connection (ext4)

poor connection, about 10 Mbit, 300 ms and 3% loss: 1 file of 3 MiB, downloaded and checked, median of 5 or 15 runs.

| tool | median | min to max | time over fetchloom's, 95% interval unless marked, or bootstrap spread | verdict | CPU | peak memory | largest process | written | disk | requests | connections | most in flight to a host, estimated | failures |
|---|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| fetchloom+control | 28.84 s | 16.46 s to 38.92 s | 0.86 [0.73, 1.19] | control arm, never a rival | 243 ms | 22.9 MiB | 35.5 MiB | 3.1 MiB | 3.1 MiB | 3 | 3 | 3 | 0/15 |
| fetchloom | 30.15 s | 22.22 s to 45.06 s |  |  | 245 ms | 22.9 MiB | 34.8 MiB | 3.2 MiB | 3.1 MiB | 3 | 3 | 4 | 0/15 |
| pooch | 1.01 min | 30.71 s to 1.29 min | 2.05 [1.38, 2.65] at 99.583% | fetchloom faster | 523 ms | 25.1 MiB | 40.8 MiB | 3 MiB | 3 MiB | 1 | 1 | 1 | 0/15 |
| datalad | 1.04 min | 11.28 s to 1.42 min | 2.39 [0.28, 2.66] spread | descriptive | 1.85 s | 55.7 MiB | 79.6 MiB | 3.7 MiB | 3.2 MiB | 1 | 1 | 1 | 0/5 |
| aria2c | 1.04 min | 25.42 s to 1.55 min | 2.12 [0.87, 3.15] at 99.583% | inconclusive | 209 ms | 5.5 MiB | 16.1 MiB | 3 MiB | 3 MiB | 1 | 1 | 1 | 0/15 |
| curl | 1.07 min | 31.02 s to 1.22 min | 1.81 [1.06, 2.52] spread | descriptive | 322 ms | 3 MiB | 14.3 MiB | 3 MiB | 3 MiB | 1 | 1 | 1 | 0/5 |
| dvc | 1.23 min | 48.60 s to 1.25 min | 2.25 [1.37, 3.09] spread | descriptive | 1.94 s | 49.3 MiB | 75.1 MiB | 4.6 MiB | 3.2 MiB | 11 | 1 | 1 | 0/5 |

verdict (headline, 99.583% interval): fetchloom 30.15 s against 1.04 min for aria2c, a comparator frozen before these runs; aria2c's time over fetchloom's is 2.12, interval 0.87 to 3.15: inconclusive.

verdict (headline, 99.583% interval): fetchloom 30.15 s against 1.01 min for pooch, a comparator frozen before these runs; pooch's time over fetchloom's is 2.05, interval 1.38 to 2.65: fetchloom faster.
the control arm, fetchloom run again, came to 0.86, 95% interval 0.73 to 1.19, on this lossy link the network's own randomness.

what each tool flushed to disk before it said done: fetchloom flushes each file before it takes its name in the cache; aria2c flushes each file as it finishes, though it writes the file under its final name from the start; dvc and datalad flush only their own records; curl and pooch flush nothing. flushing costs time, most where many small files are written; no case here cuts the power.

the most in flight is an estimate on every link: nginx cannot see a request still outstanding at the client, before it arrives or once its answer has left, so each request counts from its arrival until nginx logged it, and for at least the link's round trip.

pooch's times are its calls inside a warm interpreter, as a notebook makes them, and its CPU is theirs: importing it took 131 ms more, and its whole process 1.01 min.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s1-poor-ext4-dark.svg">
  <img src="../../assets/bench/s1-poor-ext4.svg" alt="one large file">
</picture>

## s14: Resume after a hard kill, poor connection (ext4)

poor connection, about 10 Mbit, 300 ms and 3% loss: a 3 MiB download killed with SIGKILL after about half of it has arrived, then run again to finish, median of 5 or 15 runs.

| tool | median | min to max | time over fetchloom's, 95% interval unless marked, or bootstrap spread | verdict | CPU | peak memory | largest process | written | disk | requests | connections | most in flight to a host, estimated | failures |
|---|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| curl | 29.73 s | 4.50 s to 49.96 s | 0.85 [0.28, 2.53] at 99.583% | inconclusive | 308 ms | 3 MiB | 14.4 MiB | 3 MiB | 3 MiB | 2 | 2 | 1 | 0/15 |
| datalad | 30.10 s | 6.29 s to 42.44 s | 0.98 [0.12, 2.15] spread | descriptive | 2.18 s | 53.9 MiB | 77.6 MiB | 3.7 MiB | 3.2 MiB | 2 | 2 | 1 | 0/5 |
| fetchloom | 30.63 s | 11.76 s to 50.59 s |  |  | 267 ms | 24.9 MiB | 35.5 MiB | 3.3 MiB | 3.1 MiB | 4 | 3 | 3 | 0/15 |
| fetchloom+control | 34.95 s | 11.61 s to 46.02 s | 0.96 [0.87, 1.60] | control arm, never a rival | 275 ms | 22.9 MiB | 35.6 MiB | 3.3 MiB | 3.1 MiB | 5 | 4 | 3 | 0/15 |
| aria2c | 1.00 min | 53.92 s to 1.32 min | 1.85 [1.35, 3.07] spread | descriptive | 306 ms | 5.5 MiB | 16.1 MiB | 4 MiB | 3 MiB | 2 | 2 | 1 | 0/5 |
| dvc | 1.14 min | 50.02 s to 1.48 min | 2.21 [1.36, 2.68] spread | descriptive | 3.27 s | 50.3 MiB | 75.4 MiB | 6.3 MiB | 4.6 MiB | 19 | 2 | 1 | 0/5 |
| pooch | 1.21 min | 26.82 s to 1.40 min | 1.66 [0.91, 2.64] spread | descriptive | 1.03 s | 25.2 MiB | 41.1 MiB | 4.4 MiB | 4.4 MiB | 2 | 2 | 1 | 0/5 |

verdict (headline, 99.583% interval): fetchloom 30.63 s against 29.73 s for curl, the comparator frozen before these runs; curl's time over fetchloom's is 0.85, interval 0.28 to 2.53: inconclusive.
the control arm, fetchloom run again, came to 0.96, 95% interval 0.87 to 1.60, on this lossy link the network's own randomness.

what each tool flushed to disk before it said done: fetchloom flushes each file before it takes its name in the cache; aria2c flushes each file as it finishes, though it writes the file under its final name from the start; dvc and datalad flush only their own records; curl and pooch flush nothing. flushing costs time, most where many small files are written; no case here cuts the power.

the most in flight is an estimate on every link: nginx cannot see a request still outstanding at the client, before it arrives or once its answer has left, so each request counts from its arrival until nginx logged it, and for at least the link's round trip.

pooch's times are its calls inside a warm interpreter, as a notebook makes them, and its CPU is theirs: importing it took 81 ms more, and its whole process 1.22 min.

| tool | server body bytes / dataset size |
|---|---:|
| fetchloom+control | 1.344x |
| pooch | 1.641x |
| aria2c | 1.552x |
| datalad | 1.062x |
| curl | 1.139x |
| dvc | 1.557x |
| fetchloom | 1.435x |

wall time is the second attempt. CPU adds both attempts, peak memory is the larger of the two and bytes cover both, written ones included.
the first attempt's process group gets SIGKILL, with no grace period, once the client's end of the link has received about half the file, the same for every tool. the count includes handshakes, headers and retransmissions, so the file bytes behind it are somewhat fewer, and each row keeps the count at the kill. nginx logs a request only when it ends, and each tool keeps its partial file somewhere else, so neither could be the trigger. a round counts only if the first attempt's wait status says SIGKILL and the server log shows file bytes served to it. the same command then runs again: curl with `-C -`, aria2c from its control file, and fetchloom, pooch, DVC and datalad as they are. the killed answer counts as far as nginx wrote it, a little more than the client received, so a tool that asked for nothing again reads slightly above 1.

aria2c's second run found its control file for every file in 5 of 5 rounds and resumed from it; in the others it started again at the expected path, since it saves the file on its default interval and the page does not tune it.

server body bytes / dataset size counts the body bytes of the server's whole and partial answers for the dataset's files, so it says what a tool asked for again; the server cannot see packets the network sent twice.


<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s14-poor-ext4-dark.svg">
  <img src="../../assets/bench/s14-poor-ext4.svg" alt="resume after a hard kill">
</picture>

## s2r: Many files through a redirect, poor connection (ext4)

poor connection, about 10 Mbit, 300 ms and 3% loss: 49 files of 100 KiB each, each link sent on to a second host, downloaded and checked, median of 5 or 15 runs.

| tool | median | min to max | time over fetchloom's, 95% interval unless marked, or bootstrap spread | verdict | CPU | peak memory | largest process | written | disk | requests | connections | most in flight to a host, estimated | failures |
|---|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| aria2c | 29.69 s | 25.15 s to 35.13 s | 0.89 [0.65, 1.06] at 99.583% | inconclusive | 356 ms | 5.7 MiB | 16.6 MiB | 5 MiB | 4.8 MiB | 98 | 4 | 4 | 0/15 |
| fetchloom+control | 32.88 s | 27.74 s to 39.01 s | 1.00 [0.86, 1.06] | control arm, never a rival | 451 ms | 27 MiB | 39.1 MiB | 4.9 MiB | 5.1 MiB | 98 | 8 | 4 | 0/15 |
| fetchloom | 33.46 s | 30.77 s to 43.26 s |  |  | 453 ms | 27 MiB | 39.6 MiB | 4.9 MiB | 5.1 MiB | 98 | 8 | 4 | 0/15 |
| datalad | 37.12 s | 33.73 s to 43.66 s | 1.15 [0.78, 1.29] spread | descriptive | 2.86 s | 138.6 MiB | 166.8 MiB | 7.5 MiB | 6.2 MiB | 98 | 32 | 4 | 0/5 |
| dvc | 49.38 s | 42.19 s to 55.46 s | 1.46 [1.10, 1.63] spread | descriptive | 2.43 s | 55.2 MiB | 77.4 MiB | 8.5 MiB | 5.2 MiB | 117 | 8 | 4 | 0/5 |
| curl+sync | 1.74 min | 1.40 min to 1.99 min | 2.76 [2.47, 3.15] spread | descriptive | 668 ms | 3.5 MiB | 14.7 MiB | 4.8 MiB | 4.8 MiB | 98 | 2 | 4 | 0/5 |
| curl | 1.81 min | 1.07 min to 1.90 min | 3.02 [1.93, 3.39] spread | descriptive | 672 ms | 3.5 MiB | 14.8 MiB | 4.8 MiB | 4.8 MiB | 98 | 2 | 4 | 0/5 |
| pooch | 2.96 min | 2.90 min to 3.11 min | 5.37 [4.04, 5.53] spread | descriptive | 1.85 s | 24.9 MiB | 40.9 MiB | 4.8 MiB | 4.8 MiB | 98 | 98 | 1 | 0/5 |

verdict (headline, 99.583% interval): fetchloom 33.46 s against 29.69 s for aria2c, the comparator frozen before these runs; aria2c's time over fetchloom's is 0.89, interval 0.65 to 1.06: inconclusive.
the control arm, fetchloom run again, came to 1.00, 95% interval 0.86 to 1.06, on this lossy link the network's own randomness.

what each tool flushed to disk before it said done: fetchloom flushes each file before it takes its name in the cache; aria2c flushes each file as it finishes, though it writes the file under its final name from the start; curl+sync flushes the whole filesystem once curl is done; dvc and datalad flush only their own records; curl and pooch flush nothing. flushing costs time, most where many small files are written; no case here cuts the power.

the most in flight is an estimate on every link: nginx cannot see a request still outstanding at the client, before it arrives or once its answer has left, so each request counts from its arrival until nginx logged it, and for at least the link's round trip.

pooch's times are its calls inside a warm interpreter, as a notebook makes them, and its CPU is theirs: importing it took 136 ms more, and its whole process 2.97 min.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s2r-poor-ext4-dark.svg">
  <img src="../../assets/bench/s2r-poor-ext4.svg" alt="many files through a redirect">
</picture>

## s11: The team's shared folder, local network (ext4)

local network, no added delay or limit: 1,000 files of 100 KiB each, pushed by one teammate to a shared folder and got from it by another with an empty cache; the table times the get, median of 5 runs.

| tool | median | min to max | time over fetchloom's, 95% interval unless marked, or bootstrap spread | verdict | CPU | peak memory | largest process | written | disk | requests | connections | most in flight to a host | failures |
|---|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| rsync | 335 ms | 312 ms to 411 ms | 0.58 [0.54, 0.72] spread | descriptive | 305 ms | 2.2 MiB | 7.8 MiB | 97.7 MiB | 97.7 MiB | 0 | 0 | 0 | 0/5 |
| fetchloom | 577 ms | 561 ms to 662 ms |  |  | 430 ms | 40.7 MiB | 50.9 MiB | 97.9 MiB | 99 MiB | 0 | 0 | 0 | 0/5 |
| datalad | 4.31 s | 4.29 s to 4.40 s | 7.49 [6.65, 7.68] spread | descriptive | 8.69 s | 100 MiB | 119.8 MiB | 153.3 MiB | 116.8 MiB | 0 | 0 | 0 | 0/5 |
| dvc | 5.95 s | 5.92 s to 5.99 s | 10.28 [8.95, 10.63] spread | descriptive | 2.30 s | 49.9 MiB | 74.9 MiB | 111.4 MiB | 100.4 MiB | 0 | 0 | 0 | 0/5 |
| rsync+fsync | 11.35 s | 11.21 s to 11.47 s | 19.80 [17.33, 20.03] spread | descriptive | 1.05 s | 2.2 MiB | 7.9 MiB | 97.7 MiB | 97.7 MiB | 0 | 0 | 0 | 0/5 |

descriptive, no verdict: fetchloom 577 ms against 335 ms for rsync, the fastest other tool that passed every run; rsync's time over fetchloom's is 0.58, bootstrap spread 0.54 to 0.72.

what each tool flushed to disk before it said done: fetchloom flushes each file before it takes its name in the cache; rsync+fsync flushes each file it writes; dvc and datalad flush only their own records; rsync flushes nothing. flushing costs time, most where many small files are written; no case here cuts the power.

| tool | push, median | min to max | time over fetchloom's, bootstrap spread | CPU | peak memory | written | disk |
|---|---:|---|---:|---:|---:|---:|---:|
| fetchloom | 587 ms | 492 ms to 644 ms |  | 467 ms | 44.6 MiB | 97.7 MiB | 98.7 MiB |
| rsync+fsync | 10.87 s | 10.80 s to 11.03 s | 18.41 [17.11, 21.94] spread | 1.04 s | 2.2 MiB | 97.7 MiB | 97.7 MiB |
| rsync | 379 ms | 305 ms to 406 ms | 0.62 [0.61, 0.65] spread | 302 ms | 2.2 MiB | 97.7 MiB | 97.7 MiB |
| datalad | 14.18 s | 13.78 s to 14.44 s | 23.58 [22.02, 29.33] spread | 14.06 s | 60.2 MiB | 162.9 MiB | 130.8 MiB |
| dvc | 5.06 s | 5.03 s to 5.16 s | 8.79 [7.82, 10.22] spread | 1.85 s | 43.3 MiB | 108.3 MiB | 99.1 MiB |

the push copies the first teammate's files into the shared folder, fetchloom into a folder mirror, DVC to a local remote, datalad to a sibling and rsync as plain files. the get then fills the second teammate's project from that folder: fetchloom syncs with it as a mirror, DVC pulls from the remote, datalad gets from the sibling it cloned and rsync copies the files back. the lab's server answers neither, and the page cache is dropped before each.


<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s11-lan-ext4-dark.svg">
  <img src="../../assets/bench/s11-lan-ext4.svg" alt="the team&#x27;s shared folder">
</picture>

## s3: Tiny files, local network (ext4)

local network, no added delay or limit: 10,000 files of 4 KiB each, downloaded and checked, median of 5 runs.

| tool | median | min to max | time over fetchloom's, 95% interval unless marked, or bootstrap spread | verdict | CPU | peak memory | largest process | written | disk | requests | connections | most in flight to a host, estimated | failures |
|---|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| curl | 2.16 s | 2.13 s to 2.18 s | 0.73 [0.64, 0.91] spread | descriptive | 2.11 s | 51.7 MiB | 46.9 MiB | 39.1 MiB | 39.4 MiB | 10000 | 10 | 0 | 0/5 |
| curl+sync | 2.36 s | 2.31 s to 2.39 s | 0.78 [0.69, 1.00] spread | descriptive | 2.11 s | 51.7 MiB | 47 MiB | 39.1 MiB | 39.4 MiB | 10000 | 10 | 0 | 0/5 |
| fetchloom | 2.99 s | 2.35 s to 3.34 s |  |  | 4.92 s | 109.2 MiB | 121.1 MiB | 91.9 MiB | 43 MiB | 10000 | 12 | 0 | 0/5 |
| dvc | 19.91 s | 19.70 s to 22.39 s | 6.60 [6.30, 9.53] spread | descriptive | 14.96 s | 78.8 MiB | 103.4 MiB | 334.3 MiB | 55.6 MiB | 10010 | 13 | 0 | 0/5 |
| datalad | 34.00 s | 33.54 s to 34.23 s | 11.40 [10.18, 14.57] spread | descriptive | 1.37 min | 352.5 MiB | 344 MiB | 304.7 MiB | 189.5 MiB | 10000 | 16 | 0 | 0/5 |
| pooch | 1.64 min | 1.61 min to 1.65 min | 32.26 [29.68, 41.79] spread | descriptive | 1.36 min | 30.4 MiB | 45.3 MiB | 39.1 MiB | 39.4 MiB | 10000 | 10000 | 0 | 0/5 |
| aria2c | 5.11 min | 5.07 min to 5.34 min | 107.26 [92.18, 130.62] spread | descriptive | 14.51 s | 123.1 MiB | 133.9 MiB | 81.1 MiB | 39.4 MiB | 10000 | 12 | 0 | 0/5 |

descriptive, no verdict: fetchloom 2.99 s against 2.16 s for curl, the fastest other tool that passed every run; curl's time over fetchloom's is 0.73, bootstrap spread 0.64 to 0.91.

what each tool flushed to disk before it said done: fetchloom flushes each file before it takes its name in the cache; aria2c flushes each file as it finishes, though it writes the file under its final name from the start; curl+sync flushes the whole filesystem once curl is done; dvc and datalad flush only their own records; curl and pooch flush nothing. flushing costs time, most where many small files are written; no case here cuts the power.

the most in flight is an estimate on every link: nginx cannot see a request still outstanding at the client, before it arrives or once its answer has left, so each request counts from its arrival until nginx logged it, and for at least the link's round trip.
on this link the estimate has a floor of 2 ms: with no round trip to wait for, a request counts only while nginx served it, less 2 ms for its log's millisecond clock, so a request answered within 2 ms is not counted, and a tool over the budget by such short requests can go unflagged.

pooch's times are its calls inside a warm interpreter, as a notebook makes them, and its CPU is theirs: importing it took 123 ms more, and its whole process 1.64 min.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s3-lan-ext4-dark.svg">
  <img src="../../assets/bench/s3-lan-ext4.svg" alt="tiny files">
</picture>

## s5: Same data, new project, local network (ext4)

local network, no added delay or limit: 1,000 files already in the cache, placed into a new project, median of 5 or 15 runs.

| tool | median | min to max | time over fetchloom's, 95% interval unless marked, or bootstrap spread | verdict | CPU | peak memory | largest process | written | disk | requests | connections | most in flight to a host, estimated | failures |
|---|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| cp | 95 ms | 94 ms to 96 ms | 0.79 [0.70, 0.85] at 99.583% | withheld | 95 ms | 368 KiB | 3 MiB | 97.7 MiB | 97.7 MiB | 0 | 0 | 0 | 0/15 |
| fetchloom+control | 117 ms | 113 ms to 165 ms | 1.00 [0.98, 1.04] | control arm, never a rival | 109 ms | 20.7 MiB | 30.9 MiB | 256 KiB | 292 KiB | 0 | 0 | 0 | 0/15 |
| fetchloom | 119 ms | 110 ms to 143 ms |  |  | 107 ms | 20.7 MiB | 30.9 MiB | 256 KiB | 292 KiB | 0 | 0 | 0 | 0/15 |
| datalad | 3.72 s | 3.62 s to 3.81 s | 28.46 [25.26, 33.88] spread | withheld | 8.31 s | 98.9 MiB | 118.9 MiB | 150.5 MiB | 117.9 MiB | 0 | 0 | 0 | 0/5 |
| dvc | 4.74 s | 4.71 s to 4.77 s | 36.43 [33.33, 42.90] spread | withheld | 1.79 s | 50.5 MiB | 76.4 MiB | 11.6 MiB | 960 KiB | 3 | 2 | 0 | 0/5 |

no verdict: the control arm's 95% interval, 0.98 to 1.04, is not inside 0.97 to 1.03, so fetchloom's own runs varied too much to read a difference.
the control arm, fetchloom run again, came to 1.00, 95% interval 0.98 to 1.04.

what each tool flushed to disk before it said done: fetchloom flushes each file before it takes its name in the cache; dvc and datalad flush only their own records; cp flushes nothing. flushing costs time, most where many small files are written; no case here cuts the power.

these reuse local files: fetchloom from its cache; dvc from its cache; datalad from a clone of the first project; cp by copying the first project's files, a workflow baseline whose source is seeded from the fixture, not checked, and which it does not hash again. on ext4 cp copies independent bytes while fetchloom may hardlink, so disk used and a later write differ by design; on xfs, where reflinks work, both may clone. fetchloom's state file records its placement: 1,000 by hardlink in 15 of 15 runs.

the most in flight is an estimate on every link: nginx cannot see a request still outstanding at the client, before it arrives or once its answer has left, so each request counts from its arrival until nginx logged it, and for at least the link's round trip.
on this link the estimate has a floor of 2 ms: with no round trip to wait for, a request counts only while nginx served it, less 2 ms for its log's millisecond clock, so a request answered within 2 ms is not counted, and a tool over the budget by such short requests can go unflagged.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s5-lan-ext4-dark.svg">
  <img src="../../assets/bench/s5-lan-ext4.svg" alt="same data, new project">
</picture>

## s5: Same data, new project, local network (xfs)

local network, no added delay or limit: 1,000 files already in the cache, placed into a new project, median of 5 runs.

| tool | median | min to max | time over fetchloom's, 95% interval unless marked, or bootstrap spread | verdict | CPU | peak memory | largest process | written | disk | requests | connections | most in flight to a host, estimated | failures |
|---|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| cp | 81 ms | 79 ms to 85 ms | 0.61 [0.39, 0.64] spread | descriptive | 80 ms | 368 KiB | 3.1 MiB | 0 B | 528 KiB | 0 | 0 | 0 | 0/5 |
| fetchloom | 141 ms | 129 ms to 206 ms |  |  | 197 ms | 20.7 MiB | 30.8 MiB | 311.5 KiB | 752 KiB | 0 | 0 | 0 | 0/5 |
| datalad | 4.70 s | 4.48 s to 5.11 s | 34.63 [22.82, 36.17] spread | descriptive | 10.01 s | 95.4 MiB | 116 MiB | 10.6 MiB | 13 MiB | 0 | 0 | 0 | 0/5 |
| dvc | 4.81 s | 4.71 s to 4.83 s | 34.21 [23.31, 37.37] spread | descriptive | 1.85 s | 51.4 MiB | 76.4 MiB | 12.8 MiB | 1.4 MiB | 3 | 2 | 0 | 0/5 |

descriptive, no verdict: fetchloom 141 ms against 81 ms for cp, the fastest other tool that passed every run; cp's time over fetchloom's is 0.61, bootstrap spread 0.39 to 0.64.

what each tool flushed to disk before it said done: fetchloom flushes each file before it takes its name in the cache; dvc and datalad flush only their own records; cp flushes nothing. flushing costs time, most where many small files are written; no case here cuts the power.

these reuse local files: fetchloom from its cache; dvc from its cache; datalad from a clone of the first project; cp by copying the first project's files, a workflow baseline whose source is seeded from the fixture, not checked, and which it does not hash again. on ext4 cp copies independent bytes while fetchloom may hardlink, so disk used and a later write differ by design; on xfs, where reflinks work, both may clone. fetchloom's state file records its placement: 1,000 by reflink in 5 of 5 runs.

the most in flight is an estimate on every link: nginx cannot see a request still outstanding at the client, before it arrives or once its answer has left, so each request counts from its arrival until nginx logged it, and for at least the link's round trip.
on this link the estimate has a floor of 2 ms: with no round trip to wait for, a request counts only while nginx served it, less 2 ms for its log's millisecond clock, so a request answered within 2 ms is not counted, and a tool over the budget by such short requests can go unflagged.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s5-lan-xfs-dark.svg">
  <img src="../../assets/bench/s5-lan-xfs.svg" alt="same data, new project">
</picture>

## s6: Sync again, nothing changed, local network (ext4)

local network, no added delay or limit: 1,000 files already in place, each tool confirms nothing changed, median of 5 runs.

| tool | median | min to max | time over fetchloom's, 95% interval unless marked, or bootstrap spread | verdict | CPU | peak memory | largest process | written | disk | requests | connections | most in flight to a host, estimated | failures |
|---|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| fetchloom | 26 ms | 24 ms to 32 ms |  |  | 16 ms | 10.6 MiB | 20.8 MiB | 4 KiB | 0 B | 0 | 0 | 0 | 0/5 |
| pooch | 128 ms | 127 ms to 128 ms | 4.97 [4.00, 5.26] spread | descriptive | 128 ms | 14.3 MiB | 25.8 MiB | 4 KiB | -8 KiB | 0 | 0 | 0 | 0/5 |
| curl | 341 ms | 340 ms to 345 ms | 13.33 [10.66, 14.06] spread | descriptive | 340 ms | 9.4 MiB | 18.7 MiB | 0 B | 0 B | 2000 | 2 | 0 | 0/5 |
| datalad | 471 ms | 467 ms to 472 ms | 18.42 [14.65, 19.48] spread | descriptive | 507 ms | 36.3 MiB | 58.1 MiB | 4 KiB | 0 B | 0 | 0 | 0 | 0/5 |
| aria2c | 1.78 s | 1.76 s to 1.78 s | 68.87 [55.71, 73.46] spread | descriptive | 1.65 s | 16.6 MiB | 27.5 MiB | 0 B | 0 B | 2000 | 1000 | 0 | 0/5 |
| dvc | 4.25 s | 4.21 s to 4.29 s | 165.58 [132.15, 176.96] spread | descriptive | 1.66 s | 48.6 MiB | 71 MiB | 9.4 MiB | 244 KiB | 3 | 2 | 0 | 0/5 |

descriptive, no verdict: fetchloom 26 ms against 128 ms for pooch, the fastest other tool that passed every run; pooch's time over fetchloom's is 4.97, bootstrap spread 4.00 to 5.26.

the most in flight is an estimate on every link: nginx cannot see a request still outstanding at the client, before it arrives or once its answer has left, so each request counts from its arrival until nginx logged it, and for at least the link's round trip.
on this link the estimate has a floor of 2 ms: with no round trip to wait for, a request counts only while nginx served it, less 2 ms for its log's millisecond clock, so a request answered within 2 ms is not counted, and a tool over the budget by such short requests can go unflagged.

each tool checks something else when nothing changed: fetchloom trusts each file's size and modification time, hashing a file whose time is too recent to trust, DVC trusts its own record of each file, datalad that each file is in its store, curl asks the server with `-z` and then hashes every file with `sha256sum -c`, and aria2c and pooch hash every file again.

pooch's times are its calls inside a warm interpreter, as a notebook makes them, and its CPU is theirs: importing it took 81 ms more, and its whole process 249 ms.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s6-lan-ext4-dark.svg">
  <img src="../../assets/bench/s6-lan-ext4.svg" alt="sync again, nothing changed">
</picture>

## s13: A full integrity check, this machine's disk (ext4)

this machine's disk, no network: 1,000 files of 2 MiB each already in place, every byte checked against its SHA-256 from a cold disk cache, median of 5 runs.

| tool | median | min to max | time over fetchloom's, 95% interval unless marked, or bootstrap spread | verdict | CPU | peak memory | largest process | written | disk | requests | connections | most in flight to a host | failures |
|---|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| fetchloom | 2.02 s | 1.77 s to 2.04 s |  |  | 2.84 s | 24.6 MiB | 31.6 MiB | 0 B | 0 B | 0 | 0 | 0 | 0/5 |
| sha256sum | 2.60 s | 2.59 s to 2.61 s | 1.29 [1.28, 1.47] spread | descriptive | 1.64 s | 1 MiB | 3.6 MiB | 0 B | 0 B | 0 | 0 | 0 | 0/5 |
| pooch | 2.72 s | 2.63 s to 2.82 s | 1.40 [1.34, 1.49] spread | descriptive | 1.85 s | 14.3 MiB | 25.6 MiB | 8 KiB | -8 KiB | 0 | 0 | 0 | 0/5 |
| datalad | 6.41 s | 6.35 s to 6.45 s | 3.19 [3.15, 3.59] spread | descriptive | 5.46 s | 28.6 MiB | 73.7 MiB | 1000 KiB | 176 KiB | 0 | 0 | 0 | 0/5 |

descriptive, no verdict: fetchloom 2.02 s against 2.60 s for sha256sum, the fastest other tool that passed every run; sha256sum's time over fetchloom's is 1.29, bootstrap spread 1.28 to 1.47.

pooch's times are its calls inside a warm interpreter, as a notebook makes them, and its CPU is theirs: importing it took 136 ms more, and its whole process 2.93 s.

each tool runs its documented check of every file: fetchloom `fetchloom status --verify`, sha256sum `sha256sum -c` over the files curl downloaded, pooch its `retrieve` of each file, which hashes the copy it has against its known hash, and datalad `git annex fsck`. aria2c's `--check-integrity` asks the server for each file before it checks it, so it is not a local integrity check, and DVC has no command that hashes every file again; neither is here.


<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/s13-local-ext4-dark.svg">
  <img src="../../assets/bench/s13-local-ext4.svg" alt="a full integrity check">
</picture>

## Offline checks

12 files of 100 KiB each. each check ran with the network and name lookups shut: the command ran in a network namespace that holds only loopback and a mount namespace that hides the resolver's file and sockets. before the checks, a public name had to fail at the resolver and the lab server, found by its hosts entry, at the connection inside it, while the lab server answered outside it. they are checks that pass or fail, not speeds. n/a means the tool keeps no cache to restore from, or that only fetchloom is checked.

- warm cache restore: a second project is restored from what the first one's run left, with fetchloom's `sync --offline`, DVC's `checkout`, pooch's `retrieve` from its cache and datalad's `get` from a clone of the first project; curl and aria2c keep no cache.
- folder mirror restore: a teammate with an empty cache runs fetchloom's `sync --locked --mirror` on the folder the first teammate pushed to, as in s11.
- missing pin: fetchloom's `--offline sync` of a project with a dataset that data.lock does not pin must fail with exit 20, saying it needs a new entry in data.lock.

| tool | warm cache restore | folder mirror restore | missing pin |
|---|---|---|---|
| fetchloom | pass | pass | pass |
| curl | n/a | n/a | n/a |
| aria2c | n/a | n/a | n/a |
| pooch | pass | n/a | n/a |
| dvc | pass | n/a | n/a |
| datalad | pass | n/a | n/a |

## Live services, over the internet

absolute times depend on the connection, so only the paired ratios are compared.

each service's own tool runs beside fetchloom in every round, in alternating order (ABBA), so a service's slow minute meets both alike, and its time over fetchloom's pairs the rounds. the ratios hold for that run alone, so they get no verdict and confirm none of the lab's. file comparisons retain layout and content differences, and a content difference fails the run.

dataverse's full dataset is not in the real run: it holds a tabular file that dataverse ingested, which fetchloom takes as the original TSV and datahugger as the ingested TAB, so no pair of runs could pass the shared check. figshare is not in it either: the live budget of 1.3 hours has room for four services at 20 minutes each, and the figshare article would be a fifth.

### awsopendata

| tool | median | min to max | time over fetchloom's, 95% interval | paired rounds | CPU | largest process | disk | requests | failures |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
| aws | 20.50 s | 18.62 s to 28.09 s | 1.06 [0.94, 1.31] | 10 | 1.39 s | 94 MiB | 6.4 MiB | n/a | 0/10 |
| fetchloom | 19.34 s | 18.20 s to 23.26 s |  |  | 367 ms | 54.5 MiB | 7.6 MiB | n/a | 0/10 |

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/live-awsopendata-dark.svg">
  <img src="../../assets/bench/live-awsopendata.svg" alt="awsopendata">
</picture>

### huggingface

| tool | median | min to max | time over fetchloom's, 95% interval | paired rounds | CPU | largest process | disk | requests | failures |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
| fetchloom | 11.91 s | 10.46 s to 15.04 s |  |  | 1.63 s | 64.4 MiB | 79.7 MiB | n/a | 0/10 |
| hf | 14.23 s | 13.01 s to 32.10 s | 1.23 [1.04, 1.39] | 10 | 2.64 s | 129.6 MiB | 79.7 MiB | n/a | 0/10 |

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/live-huggingface-dark.svg">
  <img src="../../assets/bench/live-huggingface.svg" alt="huggingface">
</picture>

### kaggle

| tool | median | min to max | time over fetchloom's, 95% interval | paired rounds | CPU | largest process | disk | requests | failures |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
| fetchloom | 6.77 s | 5.72 s to 8.92 s |  |  | 441 ms | 39.7 MiB | 50.6 MiB | n/a | 0/10 |
| kagglehub | 5.55 s | 4.80 s to 6.69 s | 0.87 [0.72, 1.04] | 10 | 1.13 s | 44.6 MiB | 50.5 MiB | n/a | 0/10 |

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/live-kaggle-dark.svg">
  <img src="../../assets/bench/live-kaggle.svg" alt="kaggle">
</picture>

### zenodo

| tool | median | min to max | time over fetchloom's, 95% interval | paired rounds | CPU | largest process | disk | requests | failures |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
| zenodo_get | 3.77 min | 2.68 min to 6.74 min | 1.32 [1.02, 1.58] | 10 | 2.28 s | 51.3 MiB | 102 MiB | n/a | 0/10 |
| fetchloom | 2.80 min | 2.39 min to 3.99 min |  |  | 1.82 s | 49.2 MiB | 102.1 MiB | n/a | 0/10 |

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
