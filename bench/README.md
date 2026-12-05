# Benchmarks

How to run the benchmark lab: a disposable Linux network and filesystem setup that times fetchloom against the tools researchers use today. What each case measures, the fairness rules and how results are analyzed live in [how the benchmark is designed](../docs/dev/performance/method.md). To compare builds on Windows, macOS or another filesystem without this lab, use `native.py`; [performance](../docs/dev/performance/README.md#how-to-measure) covers it.

The steps are requirements, setup, a smoke run, a pilot, the real run and teardown. Run them in that order, and never start the real run before the pilot has planned it.

## Requirements

- Linux x86_64 with root, network namespaces, loop devices, ext4 and xfs, and cgroup v2 with the cpu, memory and io controllers.
- The system `python3` runs the scripts, which need only the standard library. It must start a new session in `posix_spawn`: check with `python3 -c 'import os; os.waitpid(os.posix_spawn("/bin/true", ["true"], {}, setsid=True), 0)'`, which prints nothing when it can.
- [uv](https://docs.astral.sh/uv/getting-started/installation/), where root can run it. It builds the environment for the measured Python clients, which needs Python 3.12.
- A local SSD for `FL_BENCH_ROOT` (default `/srv/fl-bench`) with at least 30 GiB free. Setup refuses a rotational or network-attached disk, because every fsync inside the test filesystems ends in an fsync of an image file on that disk.
- Nothing else running. Dropping page caches affects the whole machine.

`python3 bench/lab.py check` lists everything this machine still lacks, all at once, and changes nothing. Setup runs the same check and refuses until it passes.

### Packages

On Ubuntu 24.04 the smoke run used these pins:

```sh
apt-get update
apt-get install -y \
  nginx=1.24.0-2ubuntu7.21 aria2=1.37.0+debian-1build3 \
  curl=8.5.0-2ubuntu10.16 rsync=3.2.7-1ubuntu1.5 \
  git-annex=10.20240129-1build1 git=1:2.43.0-1ubuntu7.4 \
  iproute2=6.1.0-1ubuntu6.4 ethtool=1:6.7-1build1 xfsprogs=6.6.0-1ubuntu2.1 \
  e2fsprogs=1.47.0-2.4~exp1ubuntu4.1 unzip=6.0-28ubuntu4.1 \
  openssl=3.0.13-0ubuntu3.16 python3=3.12.3-0ubuntu2.1 \
  time=1.9-0.2build1
systemctl disable --now nginx
```

The lab starts its own nginx in a network namespace, so disable the system service. Use an Ubuntu package snapshot if a pin has left the mirror.

Ubuntu 26.04 needs one change. It ships Rust's coreutils by default and the lab expects GNU's, so install `coreutils-from-gnu`:

```sh
apt-get install -y coreutils-from-gnu
```

Its `python3` is newer than 3.12, and that is the one that runs the scripts. Don't point them at a uv-installed Python: uv's prebuilt CPython is built against an old glibc, so its `posix_spawn` can't start a new session, which the runner needs. uv still provides the 3.12 the measured clients need; the sync command below downloads it when the system has none.

On Fedora (checked on 44), the packages have the same names, except that `ip` comes in `iproute` and `tc` in `iproute-tc`:

```sh
dnf install -y nginx aria2 curl rsync git-annex git iproute iproute-tc ethtool \
  xfsprogs e2fsprogs unzip openssl python3 time
systemctl disable --now nginx
```

SELinux can stay enforcing. Fedora's root filesystem is btrfs, which copies and compresses data on every write; setup turns that off for `FL_BENCH_ROOT` itself, so the test images behave like plain files.

### The AWS CLI

The live `awsopendata` arm runs `aws s3 cp` against a public bucket, so it needs AWS CLI v2 on root's `PATH`. It uses no credentials: the run passes `--no-sign-request`. Install it with AWS's own installer, as root:

```sh
curl "https://awscli.amazonaws.com/awscli-exe-linux-x86_64.zip" -o awscliv2.zip
unzip awscliv2.zip
./aws/install
aws --version
```

`live.py` looks for `aws` before the service starts. Without it, a run that includes `awsopendata` (the default four services do) fails and records why; `--services` can leave the service out of a smoke run.

## Build the measured executable

The real benchmark measures the Linux musl build CI makes for the commit, the same workflow a release builds with: download `packages-x86_64-unknown-linux-musl` from that commit's CI run. Code that changes only `bench/` needs no new build. To smoke-test the harness with your own build, run this from the repository root as your normal user:

```sh
cargo build --locked --release --target-dir target
target/release/fetchloom --version
```

In WSL, build a Linux executable there, not a Windows one. The source may sit on a Windows mount; measured state must stay on the Linux filesystem.

## Setup

In a root shell in the same checkout, name the binary and the lab's folders, then set up. Keep both `FL_BENCH_` variables set for setup, tests, runs and teardown; with sudo, pass them through `sudo env`.

```sh
benchmark_binary="$(realpath target/release/fetchloom)"
"$benchmark_binary" --version
export FL_BENCH_ROOT="${FL_BENCH_ROOT:-/srv/fl-bench}"
export FL_BENCH_VENV="${FL_BENCH_VENV:-/opt/fl-bench/venv}"
python3 bench/lab.py setup
export TMPDIR="$FL_BENCH_ROOT/scratch"
UV_PROJECT_ENVIRONMENT="$FL_BENCH_VENV" uv sync --project bench --locked --python 3.12
python3 -m unittest discover -s bench -p 'test_*.py'
FL_BENCH_LAB_CHECKS=1 FL_BENCH_LIVE_CHECKS=1 python3 -m unittest discover -s bench -p 'test_*.py'
```

The second test run adds the checks that need the lab set up and the public services reachable.

Setup creates the network namespace `flb-srv` with a veth pair, a private CA, nginx, and two 12 GiB sparse ext4 and xfs images mounted under `FL_BENCH_ROOT`. It turns off segmentation offloads on the veth ends and fails if any stays on. It never edits `/etc/hosts` or the system trust store, and it replaces only a lab that carries its own ownership marker. [How the benchmark works](../docs/dev/performance/method.md#what-the-lab-changes-on-the-machine) lists what the lab changes on the machine.

## Run

ext4 runs every case on every link that applies; xfs adds the second project, where reflinks change the result. A bare `run.py` plans exactly that. Pick CPU lists for your machine: `--cpus` holds the measured commands and `--server-cpus` the lab's nginx, apart from them.

### Smoke

A smoke run uses small files and one measured round, to check that every tool passes every case. Its output is never published.

```sh
python3 bench/run.py --fetchloom "$benchmark_binary" --quick --control \
  --profiles lan,home,poor,local --fs ext4 --out "$FL_BENCH_ROOT/results/quick/lab-ext4"
python3 bench/run.py --fetchloom "$benchmark_binary" --quick --control \
  --profiles lan --scenarios s5 --fs xfs --out "$FL_BENCH_ROOT/results/quick/lab-xfs"
python3 bench/live.py --fetchloom "$benchmark_binary" --quick \
  --out "$FL_BENCH_ROOT/results/quick/live"
python3 bench/offline.py --fetchloom "$benchmark_binary" \
  --out "$FL_BENCH_ROOT/results/full/offline"
```

`offline.py` is untimed and takes minutes. It runs each command with the network and name lookups shut, and records pass, fail or n/a for the offline checks. It writes under the real run's folder so `render.py` finds it.

### Pilot

One full-size round of every case and tool, with no warmup and one live round. It checks correctness and the budget, and `project.py` turns its costs into a plan for the real run:

```sh
python3 bench/run.py --fetchloom "$benchmark_binary" --rounds 1 --no-warmup --control \
  --profiles lan,home,poor,local --fs ext4 --cpus 4-7 --server-cpus 2-3 \
  --out "$FL_BENCH_ROOT/results/pilot/lab-ext4"
python3 bench/run.py --fetchloom "$benchmark_binary" --rounds 1 --no-warmup --control \
  --profiles lan --scenarios s5 --fs xfs --cpus 4-7 --server-cpus 2-3 \
  --out "$FL_BENCH_ROOT/results/pilot/lab-xfs"
python3 bench/live.py --fetchloom "$benchmark_binary" --rounds 1 \
  --out "$FL_BENCH_ROOT/results/pilot/live"
python3 bench/project.py "$FL_BENCH_ROOT/results/pilot" > plan.json
python3 -c 'import json; print(json.dumps(json.load(open("plan.json"))["comparators"]))' > comparators.json
headline_rounds="$(python3 -c 'import json; print(json.load(open("plan.json"))["headline_rounds"])')"
poor_scale="$(python3 -c 'import json; print(json.load(open("plan.json"))["scale"])')"
```

`plan.json` holds the projected hours, the frozen `comparators`, the `scale` for the poor link's sizes, the `headline_rounds` (15 if the projection fits the main block, otherwise 10) and `apart`, the cases that run as a block of their own. `project.py` refuses a pilot that cannot stand for the real run, names why and exits 2; fix that before going on. A live pilot that missed a service only moves the live part to a daytime run, with its reason in `live_reason`.

### The real run

Give each lab part the pilot's comparators and `headline_rounds`, and the ext4 run its `scale` as `--poor-scale`, which only changes the poor link's sizes. The live part takes none of these: `live.py` runs ten rounds of each service whatever `headline_rounds` says. Leave it for a daytime run when `plan.json` says `"live": "daytime"`.

Run one of the next two ext4 commands, as `apart` in `plan.json` decides. With `"apart": []`, s3 runs inside the ext4 run:

```sh
python3 bench/run.py --fetchloom "$benchmark_binary" --control --comparators comparators.json --headline-rounds "$headline_rounds" \
  --poor-scale "$poor_scale" --profiles lan,home,poor,local --fs ext4 --seed 1729 --cpus 4-7 --server-cpus 2-3 \
  --out "$FL_BENCH_ROOT/results/full/lab-ext4"
```

With `"apart": ["s3"]`, the ext4 run leaves s3 out, and s3 gets a block of its own after everything else:

```sh
python3 bench/run.py --fetchloom "$benchmark_binary" --control --comparators comparators.json --headline-rounds "$headline_rounds" \
  --poor-scale "$poor_scale" --profiles lan,home,poor,local --fs ext4 --seed 1729 --cpus 4-7 --server-cpus 2-3 \
  --scenarios s1,s2r,s4,s5,s6,s7,s8,s10,s11,s12,s13,s14 --out "$FL_BENCH_ROOT/results/full/lab-ext4"
```

Either way, then run xfs and live:

```sh
python3 bench/run.py --fetchloom "$benchmark_binary" --control --comparators comparators.json --headline-rounds "$headline_rounds" \
  --profiles lan --scenarios s5 --fs xfs --seed 1729 --cpus 4-7 --server-cpus 2-3 \
  --out "$FL_BENCH_ROOT/results/full/lab-xfs"
python3 bench/live.py --fetchloom "$benchmark_binary" --services zenodo,huggingface,kaggle,awsopendata \
  --seed 1729 --out "$FL_BENCH_ROOT/results/full/live"
```

Only with `"apart": ["s3"]`, last:

```sh
python3 bench/run.py --fetchloom "$benchmark_binary" --control --comparators comparators.json --headline-rounds "$headline_rounds" \
  --profiles lan --scenarios s3 --fs ext4 --seed 1729 --cpus 4-7 --server-cpus 2-3 \
  --out "$FL_BENCH_ROOT/results/full/lab-apart"
```

Results never name the machine. Every record and log the scripts write says `~`, `<user>`, `<host>`, `<kernel>`, `<model>` and `<machine-id>` where it would give the home folder, the people, the host name, the kernel, the CPU and disk models or the machine id, and each script checks its whole folder as it ends. `python3 bench/private.py <folder>` does the same for results an older harness wrote, and `render.py` refuses a folder that still names a machine.

Every invocation needs a fresh `--out` folder. A run may come in parts, one `--profiles` or `--scenarios` slice for each folder under one results root; the renderer combines them as long as no case is measured twice. `--only-tools fetchloom,curl` narrows the clients, and `--services` the live services. A failed command, a timeout or a wrong hash is a failed record, never a short timing.

When the run is done, render the results and keep a copy:

```sh
python3 bench/render.py "$FL_BENCH_ROOT/results/full"
cp -a "$FL_BENCH_ROOT/results/full" ~/fetchloom-bench-results
```

`render.py` writes the page `docs/dev/performance/benchmarks.md` and the charts in `docs/assets/bench/`. Don't edit them by hand.

## Teardown

Copy the results you want first: teardown removes everything under `FL_BENCH_ROOT`, results included. It stops nginx and removes the namespace, the veth link, the mounts, the images and the fixtures. If any step fails, the folder and its logs stay and it exits 1.

```sh
python3 bench/lab.py teardown
python3 bench/lab.py setup
python3 bench/lab.py teardown
```

The second setup checks that the lifecycle repeats cleanly. The Python environment at `FL_BENCH_VENV` is kept for the next run, and so is the empty cgroup `/sys/fs/cgroup/fl-bench`, which `rmdir` removes. If teardown can't undo something, run it again, or run `umount` on each folder under `FL_BENCH_ROOT/fs`, then `ip netns del flb-srv` and `ip link del flb-client`.

## Where next

[How the benchmark works](../docs/dev/performance/method.md) explains each case, the variants and A/B comparison with `ab.py`, the CPU island check and how to add a client. [Performance](../docs/dev/performance/README.md) says how to measure a change.
