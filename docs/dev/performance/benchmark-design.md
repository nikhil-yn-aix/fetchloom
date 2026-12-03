# Benchmark design

The benchmark measures how fetchloom 0.1.0 compares with the tools researchers use today on the jobs they do with data, and what each job costs.

[bench/](https://github.com/nikhil-yn-aix/fetchloom/blob/main/bench/README.md) implements it; [running benchmarks](README.md#running-benchmarks) gives the contributor route.

## The question

For the jobs researchers do with data, how does fetchloom compare with the tools they use today, with the same checked result and the same politeness to servers, on home broadband, a poor connection and a local network?

There is one fetchloom: the release build at the freeze. The control arm runs that same build a second time, to measure the machine's own noise; it is never a rival. The lab (`bench/run.py`) answers the question against a local server on shaped links, and the live runs (`bench/live.py`) set fetchloom beside each service's own tool on the real services. Claims come only from the nine headline cases in the [analysis plan](#analysis-plan); every other result describes what was measured and claims nothing.

## Tools

Each tool runs its normal documented workflow and checks what it downloads.

| Kind | Tool | How it runs |
|---|---|---|
| Downloader | curl | `curl -q --parallel --parallel-max 4`, `-L` for each transfer, then `sha256sum -c` inside the clock; `-C -` in s7 and s14 and `-z` in s6; in s12 `sha256sum -c` of the files in place against the new list first, then only the stale ones |
| Downloader | aria2c | `aria2c -j 4 -x 4` with `--checksum` for each file; `-x 4` splits only the large file. `--check-integrity=true` where it already has files: s6 and s12 |
| Durability control | curl+sync | curl as above, then `sync -f data`, only where many files are written |
| Notebook and pipeline | pooch | `pooch.retrieve` with `known_hash`, timed inside an interpreter that imported pooch first, one file at a time, its default; `Unzip` in s4 and `Untar` in s8 |
| Data versioning | DVC | `dvc pull -j 4` from an HTTP remote with `verify = true`, and reflink, hardlink or copy as the cache type |
| Data versioning | datalad | `datalad get -J 4` in a `datalad clone` made before the clock starts, with the lab's address allowed for git-annex there too, from links registered with git-annex under SHA-256 keys |
| Local reuse | cp | `cp -a --reflink=auto` of the first project's `data/` into the second, in s5, a workflow baseline whose source is seeded from the fixture, not checked; it hashes and flushes nothing, and the page says so |
| Team storage | rsync | a plain copy into and out of the shared folder, in s11 |
| Durability control | rsync+fsync | rsync as above with `--fsync`, its own switch to flush each file it writes, in s11 |
| Integrity check | sha256sum | `sha256sum -c` over the files curl downloaded, in s13 |
| Live services | `hf download`, zenodo_get, kagglehub, datahugger, `aws s3 cp` | each service's own tool, against the real service |

fetchloom runs `fetchloom -q --yes sync` in a project with `data.toml` and `data.lock`, with `FETCHLOOM_HOST_JOBS=4`; s11 and s13 use its push, mirror and check commands, below. A project of many files declares them as a user does: one dataset that reads a list in the project, `ref = "list:files.txt"`, each line a link and a `sha256:` hash. A project of one file or one archive names its link.

aria2c runs as one process on an input file with a `checksum=` line for each file, its documented way to download and check a list. aria2c 1.37.0 flushes every file it downloads, with or without that line: an fsync of the file and of its `.aria2` control file, from its one thread, so each flush holds up every download slot. With many small files its pace is the disk's: 1,000 files of 4 KiB with their checksums took it 4.0 to 5.3 s on a local NVMe, and on the network-attached disk of the dry run it kept to about 14 files a second. That dry run's s3 shows aria2c failed at 386.9 s because it was stopped by hand with SIGINT, 5,518 of 10,000 files in, to leave time for s5; neither the harness nor aria2c failed.

Left out, with the reason on the results page:

- wget fetches one file at a time and shows nothing curl does not.
- git-lfs and rclone need a git or S3 server in the lab. `aws s3 cp` runs only in the live S3 case, against the real bucket.
- openneuro-py and osfclient: datalad covers openneuro.

## Scenarios

| ID | Job | Links | Tools | Headline |
|---|---|---|---|---|
| s1 | Reproduce a pinned large file: 256 MiB at home, 4 MiB on the poor link | home, poor | the six | home, poor |
| s2r | Reproduce a pinned dataset in a fresh clone: 1,000 files of 100 KiB behind redirects, 50 on the poor link | home, poor | the six and curl+sync | home, poor |
| s3 | 10,000 tiny files of 4 KiB | lan | the six and curl+sync | |
| s4 | A zip of 10,000 members of 4 KiB, unpacked | home | fetchloom, curl, curl+sync, aria2c, pooch | |
| s8 | A tar.gz of 100 csv tables of about 1 MiB, unpacked | home | fetchloom, curl, curl+sync, aria2c, pooch | |
| s5 | s2r's files in a second project: time and extra disk | lan, on ext4 and xfs | fetchloom, DVC, datalad and cp | ext4 |
| s6 | s2r's command again with nothing to do, 1,000 files | lan, on ext4 | the six | |
| s7 | ctrl-c 10 seconds into s1, then the same command | home | the six | home |
| s10 | The link drops 10 seconds into s1, for 10 seconds, with nothing stopped | home | the six | home |
| s14 | SIGKILL after about half of s1's file has arrived, then the same command again | poor, 4 MiB | the six | poor |
| s11 | One teammate pushes 1,000 files of 100 KiB to the team's shared folder, and another gets them with an empty cache; the push and the get are timed apart | lan | fetchloom, DVC, datalad, rsync, rsync+fsync | |
| s12 | The dataset's next version, in which 100 of its 1,000 files of 100 KiB changed | home | the six | home |
| s13 | Check that every file is intact, from a cold disk cache: 1,000 files of 2 MiB, about 2 GiB | this machine's disk | fetchloom, sha256sum, pooch, datalad | |
| live | Real services: zenodo, hugging face, kaggle and AWS Open Data, a 6.3 MB public prefix | this machine's datacenter link | fetchloom against each service's own tool: zenodo_get, `hf download`, kagglehub and `aws s3 cp` | none |
| offline | Restores with the network shut, checked once after the smoke run: pass or fail, never timed | lan, 12 files | see the coverage table | none |

The six are fetchloom, curl, aria2c, pooch, DVC and datalad. DVC and datalad track files, not archives, so they sit out s4 and s8. curl, curl+sync, aria2c and pooch sit out s5: a second project is a job for a tool with a cache or a clone to reuse, which none of the four has. curl and aria2c keep nothing, so they would download the whole set again, and pooch returns paths in its own cache and never fills the project the checker reads. cp, which copies the first project's files, is the baseline for someone who reuses local files; it checks nothing, and the page says so under the table. On ext4 cp copies independent bytes while fetchloom may hardlink, and on xfs, where reflinks work, both may clone; each fetchloom row records how it placed its files, from the state file it keeps in the project, and the page reports it.

A cold run empties every tool's cache, writes out the lab's filesystems, drops the machine's page cache and reads the server's files back, so the server is warm like a real one. Before every run, cold or warm, the lab writes out the test filesystems and then the disk holding their images, in that order, so no fsync a run times waits on data another layer left unwritten. Every run, cold or warm, also starts without what Linux kept from earlier connections between client and server, such as its estimate of packet reordering: the lab clears the server namespace's TCP metrics and the host's entry for the server. A warm run keeps its caches. s5 and s6 first run s2r's workflow outside the clock. In s5 fetchloom and DVC get a new project and datalad a clone of the first, all made before the clock starts, and cp copies the first project's files. The page says where each row takes its files from.

In s7 every tool gets ctrl-c (SIGINT) 10 seconds after its command starts, and a tool still running 5 seconds later gets SIGKILL. pooch's 10 seconds start at its first call, where its clock starts, so its import does not shorten the download it is stopped in. The same command then runs again, and its time is the one reported; curl continues with `-C -`.

In s10 the link drops at both ends 10 seconds after the command starts, or after pooch's first call starts, and comes back 10 seconds later: netem's loss goes to 100% for new packets, while the packets already queued still arrive, and nothing is stopped or signalled. The report sets each tool's total time against its own s1 on the same link and file, and gives how long it sat idle once the link was back. A run that ends before the link comes back failed, since it measured no drop.

In s14 each tool starts s1's download on the poor link, and once the client's end of the link has received about half the file the tool's whole process group, GNU time included, gets SIGKILL from `killpg`: no grace period, unlike s7. The counter includes handshakes, headers and retransmissions, so the file bytes behind it are somewhat fewer, and each row keeps the count at the kill. A round counts only if the first attempt's wait status says SIGKILL and the server log shows file-body bytes served to it; otherwise the run failed. The same command then runs again, and its time is the one reported. The trigger is the veth's received-bytes counter, which s10 reads too, so it is the same for every tool: nginx logs a request only when it ends, so its log cannot show a download part way, and each tool keeps its partial file somewhere else, so bytes on disk would measure a different thing for each. Each tool resumes its documented way: curl continues with `-C -`, aria2c from its control file, and fetchloom, pooch, DVC and datalad run the command again as it is. aria2c saves its control file on its default interval, so a kill that comes before the next save may find no control file; the page does not tune the interval. Without a control file aria2c would write the file under a numbered name, so its s14 command adds `--allow-overwrite=true`, which has it resume where a control file exists and otherwise start again at the expected path, and each round records which of the two happened. The page gives the second attempt's time, the server body bytes over the dataset size across both attempts, and the final hash; nginx counts the killed answer as far as it wrote it, a little past what the client received, so a tool that asked for nothing again reads slightly above 1.

s14 is headline-eligible because it meets the rules that s1 and s2r on the poor link already meet: every tool starts from the same bytes and is killed at the same received bytes, each runs its own resume workflow, the rival is frozen from the pilot before the confirmatory runs, and on the lossy link there is no control gate, since its width is the network's own. It makes the family nine comparisons. pooch and DVC keep no partial file to resume from, and the case shows the cost of that.

In s11 the first teammate fetches the files from the lab's server outside the clock, then pushes them to a folder on the measured disk: fetchloom with `fetchloom push --to` into a folder mirror, DVC with `dvc push -r shared` to a local remote, datalad with `datalad push --to shared` to a sibling made by `datalad create-sibling`, and rsync with `rsync -a`, or `rsync -a --fsync` as rsync+fsync. The second teammate then starts with an empty home and cache and gets the files from that folder: fetchloom with `fetchloom sync --locked --mirror`, DVC with `dvc pull -r shared`, datalad with `datalad get` in a clone of the sibling, and rsync by copying them back. The page cache is dropped before each, and a run fails if either asks the lab's server for anything.

In s12 each tool first has the version before in place, fetched outside the clock, then learns of the next version its own documented way, also outside the clock: fetchloom and DVC get the next `data.toml` and `data.lock`, or `data.dvc`, as a git pull brings them, datalad runs `datalad update --how merge`, and pooch, aria2c and curl get the new list of files and hashes. The timed command is each tool's own update: `fetchloom sync`, `dvc pull`, `datalad get`, pooch's `retrieve` by the new hashes and aria2c's `--check-integrity`, which fetch only what changed. curl's is a plain shell script, as a careful user writes it with the new list of hashes: `sha256sum -c` over the files already there, then one `curl` for the files that are missing or failed, then `sha256sum -c` over those, so it fetches only what changed too, and its checking of every file in place is its cost. Each version lives at its own links, as repositories publish versions.

In s13 each tool first downloads the files its own way, outside the clock, then the page cache is dropped and each runs its documented check of every file it has: `fetchloom status --verify`, `sha256sum -c`, pooch's `retrieve`, which hashes the copy it has against its known hash, and `git annex fsck`. DVC has no command that hashes every file again. aria2c's `--check-integrity` asks the server for each file before it checks it, so it is not a local integrity check, and the results page says so. A run fails if the check asks the lab's server for anything.

The offline checks run once, after the smoke run, and are never timed. Each command runs under `unshare --net --mount` in a network namespace that holds only loopback and a mount namespace that hides `/etc/resolv.conf` and the resolver sockets of systemd-resolved, nscd and avahi, so there is no route and no name server to ask. Before the checks the run proves this in parts: the namespace holds `lo` alone, a public name fails at the resolver and not at a connection, the lab server, found by its hosts entry, fails at the connection, and curl does reach it outside the namespace. The page records pass or fail per tool as a capability table, never a speed:

- A warm cache restore: after a second project is set up as in s5, fetchloom runs `sync --offline`, DVC `checkout`, pooch `retrieve` from its cache, and datalad `get` from a clone of the first project. curl and aria2c keep no cache, so they have nothing to restore from.
- A cold restore from a folder mirror, for fetchloom: the s11 shared folder, an empty cache and `sync --locked --mirror`.
- A missing pin, for fetchloom: `--offline sync` of a project with a dataset data.lock does not pin must exit 20 and say it needs a new entry in data.lock.

Not benchmarked, with the reason on the results page:

- Cache cleanup: nobody waits on it.
- Search, diff, audit and export: no other tool does the same job.
- Push to S3 and private buckets: there is no S3 server in the lab.

## Coverage

Each feature of fetchloom's job has a case, and each case runs only the tools built for that job.

| Feature | Cases | Who competes in each feature | Headline |
|---|---|---|---|
| Reproduce a pinned large file | s1 | the six | home, poor |
| Reproduce a many-file dataset | s2r, s3 | the six and curl+sync | s2r at home and on the poor link |
| Download and unpack an archive | s4, s8 | fetchloom, curl, curl+sync, aria2c, pooch | |
| Reuse files in a second project | s5 | fetchloom, DVC, datalad, and cp as a baseline that checks nothing | ext4 |
| Confirm nothing changed | s6 | the six | |
| Resume after a stop | s7 with ctrl-c, s14 with a kill | the six | s7 at home, s14 on the poor link |
| Ride out a dropped link | s10 | the six | home |
| Take the next version | s12 | the six | home |
| Share with a team | s11 | fetchloom, DVC, datalad, rsync, rsync+fsync | |
| Check every file is intact | s13 | fetchloom, sha256sum, pooch, datalad | |
| Restore with no network | offline checks | warm cache: fetchloom, DVC, datalad, pooch; folder mirror and missing pin: fetchloom alone | |
| Real services | live | fetchloom and each service's own tool | |

## Cuts

These cases left the design before any run, each for a reason of what it measured:

- s9, the no-op on 10,000 files. It asks the question s6 asks, what each tool checks when nothing changed, at ten times the files, and s6 already shows each tool's guarantee beside its time. It also ran s3's 10,000-file workflow before every run.
- The xfs variant of s6. A no-op reads metadata and hashes; reflinks change what a copy costs in disk and time, not that work. xfs s5 stays, where reflinks change disk use.
- s5's curl, curl+sync, aria2c and pooch rows. The first three download everything again where the others reuse files, and pooch fills no project, so none of the four could be a rival and each only described. A tool is measured on what it is built for, and a second project is not a job of theirs. cp stays as a disclosed baseline.

## Fairness rules

1. Same result. Every tool starts from the same bytes and must leave every expected file in its place with the right SHA-256, which a checker outside the clock reads. A wrong or missing file is a failed run, never a fast one.
2. Same checking. Every tool checks the bytes it downloads, by the methods in [tools](#tools).
3. Same politeness. No tool has more than 4 requests in flight to one host, fetchloom's own default, each held to it by its own flags. The server's log shows whether it held, run by run, and a run over the budget gets no verdict. A faster mode that is less polite, such as aria2c's `-x 16`, is out of scope.
4. Same conditions. Every tool runs on the same machine and emulated link, one at a time, in a new seeded order every round. A cold job starts from cold disk caches. Every arm and tool runs in work folders whose paths have one length, since a longer path costs every lookup more kernel time, and logs go by a run id of one length. The measured commands can be pinned to CPUs apart from the lab server's.
5. Same redirect hop. In s2r every link answers with a 302 to a second host name, as hugging face, figshare, dataverse and github releases do, and every tool follows it; DVC's remote and the links registered with git-annex start there too. A run whose server log does not show both host names failed.
6. Durability shown, not hidden. fetchloom flushes each file before it takes its name in the cache. aria2c flushes each file as it finishes, though it writes the file under its final name from the start. DVC and datalad flush only their own records, and curl, pooch and rsync flush nothing. Flushing costs time, most where many small files are written, and no case here cuts the power, so the results page says what each tool flushed to disk before it said done under every table where files are written, and a `hero-*` card names its rival's flush policy. curl+sync, curl followed by a flush of the filesystem it wrote, shows what that costs where many files are written, and rsync+fsync, rsync with its `--fsync`, the one switch among these tools that makes a tool flush each file, does in s11, as a row that describes; neither is ever a headline rival. The no-op cases name what each tool checks: a stat, a hash again or a question to the server, and curl does two, asking the server with `-z` and then hashing every file with `sha256sum -c`.
7. Each tool's own clock boundary. A command-line tool is timed from its process start to its exit, interpreter startup included. pooch, a library, is timed around its calls inside an interpreter that has already imported it, as a notebook uses it, with the import time reported beside.
8. Nothing is tuned after seeing data. The headline cases and their rival are fixed from the pilot before the confirmatory runs, and sizes can only shrink, equally for every tool, and only from the pilot.
9. Pinned and recorded. Versions, flags, commands, the kernel, the filesystems, the CPU and the network shaping are written into the results.

## Network profiles

`tc netem` shapes the link between the client and the server namespace: half the round trip and the loss at each end, and the rate at the server's end.

| Profile | Stands for | Round trip | Loss each way | Server rate | Queue at the server | Large file | Many files |
|---|---|---:|---:|---:|---:|---:|---:|
| lan | The local network | 0 ms | 0% | Unlimited | None | Not run | 1,000 |
| home | Home broadband | 20 ms | 0% | 100 Mbit/s | 0.5 s, 4,250 packets | 256 MiB | 1,000 |
| poor | A poor connection | 300 ms | 3% | 10 Mbit/s | 1 s, 959 packets | 4 MiB | 50 |

A queue is set in time, not packets: the netem limit holds the profile's queue time at its rate, counting the packets its half of the delay holds, in packets of 1,500 bytes. That holds only if no packet is larger, so setup turns tso, gso, gro and lro (where the device has it) off at both ends of the veth with `ethtool -K` and fails if any stays on. Each run reads `ethtool -k` at both ends again as it starts, refuses to run unless all are off, and records the reading in `meta.json`. The client's end carries requests and acknowledgements, which never fill netem's default of 1,000 packets. `meta.json` records each profile with its limit. s13 runs on this machine's disk, a profile with no shaping at all.

The poor link drives the uncertainty. On its 3% loss a 64 MiB fetchloom download took 411 to 713 seconds in earlier measured runs, and tools with one connection take several times that, so the poor link's sizes come from those runs, not from its rate.

ext4 runs every scenario on every link it applies to. xfs adds s5 on lan, where reflinks change reuse.

## Metrics

Every run of every tool records these.

| Metric | How |
|---|---|
| Wall time, the primary measure | The monotonic clock from a command's start to its exit; for pooch, around its calls |
| CPU time, user and system | From the cgroup v2 each run has to itself, `cpu.stat`, so helper processes count; the command waits at a gate until it is in the cgroup, so everything it starts is there too. For pooch, its calls' own CPU time |
| Peak memory | The most anonymous memory the run's processes held at once, read from the cgroup's `memory.stat` every 20 ms. GNU time's peak of the largest single process is kept beside it, which alone understates datalad's git-annex children and DVC's workers |
| Disk used | The free-space change of the dedicated filesystem, so a link or reflink counts once |
| Bytes written | What the run wrote to the measured disk, from the cgroup's `io.stat` once the filesystem is flushed |
| Requests, bytes, connections and protocols | The server's log for that run |
| Requests in flight | Per host, the most at once, HTTP/2 streams included: each request counts from its arrival until nginx logged it, and for at least the link's round trip, since a client sends its next request on a slot only after the last answer reaches it, less 2 ms for the log's millisecond clock. The figure is an estimate on every link, since nginx cannot see a request still outstanding at the client, before it arrives or once its answer has left, and the results say so beside it. On lan a request answered within 2 ms does not count, so there it also has a 2 ms floor. A run over 4 is flagged, not failed |
| Server body bytes / dataset size | In s7, s10, s12 and s14, the body bytes of the server's whole and partial answers for the dataset's files, over its size: what a tool asked for again. The server cannot see packets the network sent twice |
| Idle time once the link is back | In s10, how long after the link came back the client went on to receive another 64 KiB |
| Time lost to a dropped link | In s10, each tool's total time against its own s1 on the same link |
| Correctness | A gate, not a measure: every expected file's SHA-256, outside the clock. Failures are counted, never timed |

## Analysis plan

This plan is fixed before any data is seen.

- The unit is one round of one case: every arm once, in a seeded shuffled order, after one warmup round that is left out.
- A ratio is another tool's time over fetchloom's in the same round. Each comparison reports the median ratio with the exact distribution-free interval for the median, from `bench/ab.py`: the sign test's, taken from the ordered log ratios. For n pairs and a level, with k the largest rank whose lower tail, P(Binomial(n, 1/2) ≤ k − 1), is at most half of 1 minus the level, the interval runs from the k-th smallest ratio to the k-th largest. It covers the true median at least at its level when the rounds are independent draws, which the shuffled order supports and nothing proves. When n is too small to reach the level there is no interval, never a narrower one: 95% needs 6 pairs, and a bonferroni level of 99.444% needs 9. A percentile bootstrap undercovers at this n, so it only describes: a row that rests on 5 rounds, which fit no 95% interval, shows a paired bootstrap spread, 20,000 resamples, seed 1729, a seed of its own for each case and tool, marked as a spread.
- Every arm runs rounds 1 to 5. In the nine headline cases fetchloom, its control and each frozen rival also run on, so each headline comparison has 10 pairs, or 15 when the pilot's rule below gives them rounds 6 to 15. At the bonferroni levels the interval then runs from the smallest ratio to the largest with 10 pairs, so a verdict needs every round to agree, and from the second smallest to the second largest with 15, so one round on the wrong side no longer stops it. Every other row is descriptive, with its interval from 5 rounds and no verdict.
- The headline cases are s1 at home and on the poor link, s2r at home and on the poor link, s5 on ext4, s7, s10 and s12 at home, and s14 on the poor link, all on ext4. Each sets fetchloom against the rival frozen before the confirmatory runs: the fastest other tool that passed every run of the pilot within the budget, and the next fastest too when its pilot time was within 5% of it, recorded in the `meta.json` of the run that measures the case. curl+sync and rsync+fsync, the flush controls, are never frozen, and `run.py` refuses them. A rival recorded only by a later chunk does not count. Choosing the rival from the data that judges it would widen the family, so a rival that fails, or runs over the budget, leaves its comparison without a verdict rather than handing it to another tool, and a headline case with no frozen rival gets no verdict at all. The headline comparisons split a 5% error by bonferroni, for their real number: nine, one for each case, and one more for each second rival, so each frozen rival's interval is 99.444% with nine and 99.5% with ten. When the rounds are independent draws, the chance that any of these intervals misses its true median is at most 5%. With 10 pairs each runs from the smallest ratio to the largest, so a verdict needs every round to agree. Only a frozen rival's row gets a verdict; the control arm has a 95% interval from its 10 pairs, and every other row in a headline case is marked descriptive, with a bootstrap spread of its 5 rounds. Every other case shows bootstrap spreads with no verdict, and the line under its table sets fetchloom beside its fastest tool that passed every run.
- The verdict reads the interval: fetchloom faster when its lower end is above 1.05, the other tool faster when its upper end is below 0.95, even only when the whole interval sits inside 0.95 to 1.05, and inconclusive otherwise.
- The control arm runs only in the headline cases and is never a rival. On home, lan and this machine's disk it must pass every run, in the same rounds as fetchloom, with at least 10 pairs, and its 95% interval must sit inside 0.97 to 1.03. Otherwise the machine's noise is unmeasured or too large, and the case gets no verdict, in its table either. On the poor link its width is reported as the network's own randomness.
- Each run records its planned rounds per case and arm in `meta.json` before the case starts, a case's rows must come from the run that lists it, and fetchloom must have run exactly its planned rounds: a run cut short publishes no verdicts, even when every arm stopped at the same round and the rounds still pair. A wide interval is inconclusive: no case is run again to replace it, and the renderer refuses a case measured twice.
- A tool with a failed run in a case shows "failed n of m" instead of a ratio, and a timeout is a failure. A case where fetchloom failed a run gets no verdict.
- A run over the politeness budget keeps its measurements, but a comparison it is in gets no verdict, since the two tools were not equally polite. A case where fetchloom went over the budget gets no verdict at all.
- s6 shows each tool's time beside its guarantee, a stat, a hash or a question to the server, never as a win at equal checking.
- The page gives absolute seconds first, then the ratio and its interval. It leads with home broadband and the poor link, then the local network and this machine's disk, names each link in plain words with its shaping, and says so where fetchloom loses.

## Running the comparison

1. A smoke run, `--quick` with one round, of every case on every link: every tool passes every case and the checker agrees, the server log shows the budget held, and s2r's runs show both host names. It gives no timings. The offline checks run once beside it, untimed, and their capability table goes on the page.
2. A pilot at full size, one round of every case and tool with no warmup and one live round, at the freeze, on the frozen build and a quiet machine. It checks correctness and the budget and projects the hours of the real run: each run's cost, its untimed work included, times the runs the real run gives its arm, and each live service's reference download and 10 rounds. Its rules are declared before any data, and `bench/project.py` applies them unattended, to a pilot that measured every case and arm of the lab part once, at full size, with a cost for each run; it refuses any other, since a run the pilot never made would count as no time and freeze no rival:
    - If the projection is over 8 hours, the poor link's sizes shrink, equally for every tool: its large file and its file count shrink by the largest factor, in hundredths, that brings the projection to 8 hours, taking each poor run's timed part as proportional to the size that shrinks in it and its untimed work as fixed, rounded down to whole MiB and files, and never below 1 MiB and 10 files.
    - Each headline case's rival is the fastest other tool that passed every run within the budget.
    - If the next fastest tool's time is within 5% of that rival's, both are frozen: both run the headline rounds, and the bonferroni family grows to the real number of headline comparisons.
    - If the projection is still over 9 hours after the poor sizes shrink, the live part moves to a separate daytime run.
    - If the live pilot misses a service or a round, as when a service is unreachable, refuses or fails, the live part moves to the daytime run, which takes its own pilot, and the lab part goes ahead as its own pilot projects it; `plan.json` and the run's log name the reason. A gap in the lab part's pilot still refuses any projection, as do a smoke run, extra rounds, a warmup or a run with no cost on record, on any link.
    - Each lab case's arms are the ones the real run gives it, never the pilot's own plan, so a pilot told to leave tools out refuses. A failed or skipped run of fetchloom or its control refuses, since its headline could get no verdict and someone has to look first, and so does any skipped lab run, since a lab tool is local. Another tool's failed run is a result the table shows: the run goes ahead, that arm is priced at the larger of its own cost and the slowest passing run of its case, so a quick failure cannot shrink the projection, and `plan.json` lists it under `failed_in_pilot`. It is never frozen as a rival.
    - If it is still over 9 hours without the live part, s3, the 10,000 tiny files, moves to a separate block on the same frozen build.
    - The headline rounds are 15 (5 rounds plus 10 more for fetchloom, its control and each frozen rival) if the projection with those extra rounds, at the poor sizes and with the deferrals above already decided, fits the 9-hour main block, and 10 otherwise. This is decided once, here, from the pilot, before any main-run result exists; `plan.json` holds it, `run.py --headline-rounds` takes it and `meta.json` records it. No round is added or dropped after a result is seen.

    `bench/render.py --comparators` reads the pilot and writes the frozen rivals, and every part of the real run gets them. Rounds and tools never shrink after seeing data: descriptive arms keep their 5 rounds, and only the poor sizes shrink.
3. The real run, started right after the pilot on the same frozen build, with nothing else running on the machine. The live part and the s3 block, when the rules move them out, run later on the same build.

## Budget

These estimates come from link rates and earlier measured runs, with the lab on a local SSD; the pilot fixes them. The dry run projected 14.2 hours, 7.0 of them on the local network and 4.5 for s3 and the s9 that has since been cut, because its lab sat on the machine's network-attached OS disk, where every flush waits on everything else the machine writes: fetchloom's cold s3 took 228 s there and takes 1.6 to 1.9 s with the lab on the local NVMe.

| Step | Hours |
|---|---:|
| Fixtures: lab sets, DVC repositories, datalad datasets, archives, and the s11 to s13 sets | 0.3 |
| The pilot | 0.8 |
| Home broadband, 7 cases | 2.7 |
| The poor link, 3 cases: s1 and s2r at 0.75 each, s14 at 0.75 | 2.25 |
| The local network and this machine's disk: s3, s5, s6, s11 and s13 | 0.8 |
| Live services, 4 | 1.3 |
| Total, unattended | About 8.2 |

The projection, and the 9-hour limit it is held to, count each run's own cost, untimed work included, and leave out case preparation, which is built once before a case's runs and takes about the 0.3 hours of fixtures above, and any rebuild after the poor sizes scale, since scaling changes the fixtures and they are built again. The cuts take about 0.3 hours from the local network's 1.1: about 0.2 for s9, whose 36 runs each began with s3's 10,000-file workflow, and about 0.1 for xfs s6 and s5's four rows together. That split is an estimate by run count, not a measurement. The offline checks are untimed and take minutes, so they add nothing to the table. s14 costs about what s1 costs on the poor link, since its two attempts together carry the file once, plus a second attempt's start; a tool that keeps no partial file carries more. The hours above are at 10 headline rounds. The pilot's rule may give the headline arms 15, which adds 5 rounds to fetchloom, its control and each frozen rival in the nine headline cases only; it takes them only when the projection, deferrals included, still fits 9 hours.

The release build comes from GitHub's release workflow, so the run never waits on a build; only the results page waits on the run.

## Real services

`bench/live.py` fetches public datasets with fetchloom and with each service's own tool, interleaved: 10 rounds, the first in a seeded random order and each after it the other way round (ABBA), every run with empty caches. The live run covers zenodo, hugging face, kaggle and the AWS Open Data service, `awsopendata`; figshare and dataverse stay available to `--services`, for the reasons below.

| Service | Dataset | Other tool |
|---|---|---|
| zenodo | [8164711](https://zenodo.org/records/8164711), `pbmc.RData` | zenodo_get |
| hugging face | [stanfordnlp/imdb](https://huggingface.co/datasets/stanfordnlp/imdb), files matching `plain_text/*.parquet`, revision `e6281661ce1c48d982bc483cf8a173c1bbeb5d31` | `hf download` with hf_xet, then `sha256sum -c` |
| kaggle | [zynicide/wine-reviews](https://www.kaggle.com/datasets/zynicide/wine-reviews), version 4, `winemag-data-130k-v2.csv` | kagglehub, then a SHA-256 check |
| figshare | [10.6084/m9.figshare.5616403](https://api.figshare.com/v2/articles/5616403), files in the current article listing | datahugger |
| dataverse | [doi:10.7910/DVN/TJCLKP](https://dataverse.harvard.edu/dataset.xhtml?persistentId=doi:10.7910/DVN/TJCLKP), current published version and public raw files, recorded at preparation | datahugger |
| awsopendata | `s3://physionet-open/rvmh1/1.0.0/`, 111 objects of 6.3 MB | `aws s3 cp --recursive --no-sign-request`, then `sha256sum -c` |

`live.py` reads metadata, sizes and exact selections during preparation and downloads an independent reference before timing either client. Both clients keep archives packed; their file hashes are compared with the reference, and layout differences are reported apart from content differences. The hugging face and kaggle clients take no expected SHA-256, so their timed commands check it after the download, as curl's do. datahugger gets the explicit dataverse landing URL and an identified `fetchloom-benchmark/1 datahugger/0.13` User-Agent, since the [bench access notes](https://github.com/nikhil-yn-aix/fetchloom/blob/main/bench/README.md#run) record its DOI parser and default User-Agent being refused; its timed call uses `checksum=True` and `unzip=False`. The full dataverse dataset holds a tabular file that dataverse ingested: fetchloom requests the original TSV and datahugger 0.13, which sends no `format=original`, the ingested TAB, so their bytes and names differ and no pair of runs could pass the shared check. `live.py` therefore skips the full dataset once, with that reason in the results, instead of running ten rounds that must fail, and the real run leaves dataverse out; the smoke run keeps the one sub-KiB file whose bytes are the same. The results page's live-services section says so in one line, since the real run's command omits dataverse.

The AWS Open Data prefix is PhysioNet's Response to Valsalva Maneuver in Humans, version 1.0.0, from the [Registry of Open Data on AWS](https://registry.opendata.aws/rvmh1/), whose entry says the data is not updated. Two anonymous listings on 3 December 2026 showed 111 objects of 6,324,934 bytes under the prefix, all written on 4 March 2024 within 17 seconds, every ETag a plain MD5 and none from a multipart upload, and no other version of the project in the bucket beside its zip. fetchloom takes it as `fetchloom get s3://physionet-open/rvmh1/1.0.0/`, and the reference download checks each object against its listed MD5. The aws CLI documents anonymous access as `--no-sign-request`; it checks no hash of its own here, so its command checks each file with `sha256sum -c` after the download, as hf's does, and its requests are held to 4 by `max_concurrent_requests` in a config file the run names, fetchloom's own default for one host. The program is no python package: the harness looks for `aws` before the service starts and skips it with that reason when it is missing. The smoke run takes the 54 header files.

The live budget was 1.0 hours for three services, 20 minutes each. The AWS Open Data service is the fourth, which makes 80 minutes, 1.3 hours, and the total about 8.2 hours, inside the 9-hour main block. The figshare article would be a fifth, at 100 minutes and about 8.5 hours in all, and is left out for lack of room. figshare 5616403 was checked on 3 December 2026: it has one version, published 4 June 2018 and not modified since, and three files of 7,425,546 bytes together. It runs only when `--services` names it.

A live service's speed changes from minute to minute, but a slow minute slows both tools of a round alike, so the results pair the rounds: the service's own tool's time over fetchloom's, with the exact 95% interval for the median of the 10 paired rounds, on this machine's datacenter link. These ratios hold for that run alone. They get no verdict and confirm none of the lab's rankings, and a content difference stays a failure. Quick runs use the zenodo 3608990 iris record, hugging face `scikit-learn/iris` (`Iris.csv`), kaggle `uciml/iris` version 2 (`Iris.csv`), and files no larger than 1 KiB in the figshare and dataverse datasets.

## Platforms

| Machine | Filesystems |
|---|---|
| Linux x86_64 | ext4 for every scenario, and xfs for s5 on lan, each a dedicated loop-mounted image |

The images must sit on a local SSD, as on a researcher's laptop or workstation: an fsync inside an image ends in one of the image file, which waits on whatever that disk holds unwritten, so on a network-attached OS disk that the machine's logs, caches and temporary files also write to, every flush waits on them. `bench/lab.py setup` refuses a disk that lsblk reports as rotational, or that its model or transport marks as network-attached. Each run's `meta.json` names the disk under the lab and under each image, and the results page names it too.

The harness gives no Windows or macOS numbers: namespaces, `tc`, loop mounts and cgroups need Linux, and WSL results describe its Linux filesystem, not NTFS or Defender. [The native comparison](native.md) measures Windows, macOS and other filesystems on the machine itself, labelled as such.

## Results and presentation

The results have not been published. Do not use smoke timings as results or write the generated results page by hand.

Each run writes `meta.json` and `runs.jsonl` under `$FL_BENCH_ROOT/results/` (default `/srv/fl-bench/results/`) on the Linux filesystem, the offline checks among them, whose rows the page renders as its capability table; copy wanted results into the ignored `bench/results/` before teardown. `bench/render.py` turns them into the cards under `docs/assets/bench/` and the results page, so every published number traces back to a results file. A `hero-*` card repeats a headline verdict that is not inconclusive, with its rival's flush policy under it.

## Not measured

- macOS and Windows in the lab; see [platforms](#platforms).
- Services that need an account the lab cannot reproduce, beyond the live runs above, and private remotes such as S3 buckets behind credentials.
- Resolution in the lab. `fetchloom lock` and the other tools' setup run while preparing, so the lab times no lookup of a record; the live runs time it against the services. A local stand-in for a repository's API would time it offline.
- The speed of an offline restore. The offline checks say whether a tool can restore with the network shut, not how fast, so they carry no timing and no verdict.
- An offline restore for a tool with no cache or no mirror to restore from: curl and aria2c keep no cache, and only fetchloom has a folder-mirror sync and a pin that can be missing. The capability table shows n/a for them.
- The figshare service in the real run: it is implemented and runs when `--services` names it, and the live budget has no room for a fifth service, as computed above.
- A distant server or a wifi-like link of its own: the poor link covers a long round trip with loss, and a synthetic wifi profile would stand for no particular home.

## Prior art

| Project | What this design takes from it |
|---|---|
| [uv benchmarks](https://github.com/astral-sh/uv/blob/main/BENCHMARKS.md) | Cold and warm scenarios, stated OS and filesystem caveats |
| [pnpm benchmarks](https://github.com/pnpm/benchmarks-of-javascript-package-managers) | Each tool provisioned on its own, a local registry, a warm server, measuring kept apart from rendering |
| [hyperfine](https://github.com/sharkdp/hyperfine) | Warmup rounds, prepare steps before each run, recorded commands |
| [dvc-bench](https://github.com/iterative/dvc-bench) | Dataset sizes as a parameter |

Related: [measurements](measurements/README.md), [budgets](budgets.md), [Windows Defender](measurements/historical.md#windows-defender).
