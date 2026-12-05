"""a root-owned, disposable linux network and filesystem lab."""
import argparse
from contextlib import contextmanager
import ctypes
import fcntl
import json
import os
import re
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import threading
import time

ROOT = Path(os.environ.get("FL_BENCH_ROOT", "/srv/fl-bench")).resolve()
VENV = Path(os.environ.get("FL_BENCH_VENV", "/opt/fl-bench/venv")).resolve()
NS = "flb-srv"
CLIENT = "flb-client"
SERVER = "flb-server"
# the machine's own roots, which the lab's bundle starts from, and its hosts file, which a run reads and never edits
SYSTEM_BUNDLE = Path("/etc/ssl/certs/ca-certificates.crt")
HOSTS = Path("/etc/hosts")
SERVER_ADDRESS = "10.77.0.2"
# the server's own name, and the storage host each file of a redirected case is sent on to, as a
# repository sends its downloads elsewhere
HOST, STORE = "lab.flb", "store.flb"
HOST_LINE = f"{SERVER_ADDRESS} {HOST} {STORE}\n"
# what an earlier lab wrote into the machine's own files, which teardown still removes
LEGACY_HOSTS_MARK = "# fl-bench"
LEGACY_CA = Path("/usr/local/share/ca-certificates/fl-bench.crt")
# the lab server's origins, on a private address
ORIGINS = (f"https://{HOST}", f"https://{STORE}")
# one json line per request: which host and connection it came on, and when it arrived and ended,
# in milliseconds, so the budget of requests in flight is read from the server's side
ACCESS_FORMAT = ('{"request":"$request","status":$status,"bytes":$body_bytes_sent,"host":"$host",'
                 '"protocol":"$server_protocol","connection":$connection,"connection_requests":$connection_requests,'
                 '"request_time":$request_time,"msec":$msec}')
# runs are public and reproducible, so no key, account file or fetchloom setting is inherited
INHERITED = re.compile(r"(FETCHLOOM|HF|HUGGING_FACE|KAGGLE|KAGGLEHUB|ZENODO|FIGSHARE|OSF|DATAVERSE|AWS|GOOGLE|AZURE|GIT|CURL|DVC|DATALAD|POOCH)_"
                       r"|(NETRC|XDG_CONFIG_HOME|XDG_DATA_HOME|DBUS_SESSION_BUS_ADDRESS|PYTHONPATH|PYTHONHOME|PYTHONSTARTUP|PYTHONUSERBASE|PYTHONPYCACHEPREFIX)$")
# each link's round trip, loss each way, the server's rate and how long a full queue at that rate
# holds; lan has no rate, so netem never queues there. local is this machine's own work, as lan
PROFILES = {
    "lan": dict(delay_ms=0, loss_percent=0, rate_mbit=None, queue_ms=None),
    "local": dict(delay_ms=0, loss_percent=0, rate_mbit=None, queue_ms=None),
    "home": dict(delay_ms=20, loss_percent=0, rate_mbit=100, queue_ms=500),
    "poor": dict(delay_ms=300, loss_percent=3, rate_mbit=10, queue_ms=1000),
}
PACKET = 1500
PREPARE_TIMEOUT = 1200
# the offloads that let a veth carry packets of up to 64 KB, which netem's packet limit would count as one
# packet each, by ethtool's short name and the name `ethtool -k` lists; lro is only where the device has it
OFFLOADS = (("tso", "tcp-segmentation-offload"), ("gso", "generic-segmentation-offload"),
            ("gro", "generic-receive-offload"), ("lro", "large-receive-offload"))


def cpu_list(value, available=None):
    """the cpus in a list such as 0-3,8, or every available cpu for an empty one; ValueError for a
    malformed list or a cpu this process may not use."""
    available = set(os.sched_getaffinity(0) if available is None else available)
    if not value or not value.strip():
        if not available:
            raise ValueError("no CPUs are available")
        return tuple(sorted(available))
    chosen = set()
    for part in value.split(","):
        match = re.fullmatch(r"(\d+)(?:-(\d+))?", part.strip())
        if not match:
            raise ValueError("CPUs must be a comma-separated list such as 0-3,8")
        first = int(match[1])
        last = int(match[2]) if match[2] is not None else first
        if last < first or last - first >= len(available):
            raise ValueError("CPU range is reversed or exceeds the available CPUs")
        chosen.update(range(first, last + 1))
    if not chosen <= available:
        raise ValueError(f"CPUs are not available: {sorted(chosen - available)}")
    return tuple(sorted(chosen))


def cpu_choice(value):
    try:
        return cpu_list(value)
    except (ValueError, AttributeError, OSError) as error:
        raise argparse.ArgumentTypeError(str(error)) from None


@contextmanager
def affinity(cpus):
    """runs the block on these cpus, then restores the set it had; None leaves affinity alone."""
    if cpus is None:
        yield
        return
    previous = os.sched_getaffinity(0)
    os.sched_setaffinity(0, cpus)
    try:
        yield
    finally:
        os.sched_setaffinity(0, previous)


def pin_server(cpus, proc=Path("/proc")):
    """pin the lab's existing nginx threads; future workers inherit the master's mask."""
    cpus = tuple(sorted(cpus))
    pids = subprocess.check_output(["ip", "netns", "pids", NS], text=True).split()
    masks = {}
    for pid in pids:
        try:
            root = proc / pid
            if (root / "comm").read_text().strip() != "nginx":
                continue
            for thread in sorted((root / "task").iterdir(), key=lambda path: int(path.name)):
                tid = int(thread.name)
                os.sched_setaffinity(tid, cpus)
                actual = sorted(os.sched_getaffinity(tid))
                if actual != list(cpus):
                    raise RuntimeError(f"nginx thread {tid} has CPU mask {actual}, expected {list(cpus)}")
                masks[str(tid)] = actual
        except (FileNotFoundError, ProcessLookupError):
            continue
    if not masks:
        raise RuntimeError("no lab nginx processes could be pinned; run lab.py setup first")
    return masks


def end_group(pgid, grace=0):
    """wait up to grace seconds for a process group to empty, then kill what is left."""
    deadline = time.monotonic() + grace
    killed = None
    while True:
        try:
            os.killpg(pgid, 0)
        except ProcessLookupError:
            return
        now = time.monotonic()
        if killed is None and now >= deadline:
            try:
                os.killpg(pgid, signal.SIGKILL)
            except ProcessLookupError:
                return
            killed = now
        # killed orphans are reaped by init; a process stuck in the kernel is left after a while
        if killed is not None and now - killed > 5:
            return
        time.sleep(0.02)


def run_group(argv, input=None, timeout=None, **kwargs):
    """subprocess.run with check, in a private process group that a timeout kills whole."""
    if input is not None:
        kwargs["stdin"] = subprocess.PIPE
    with subprocess.Popen([str(x) for x in argv], start_new_session=True, **kwargs) as process:
        try:
            process.communicate(input, timeout=timeout)
        except BaseException:
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            process.wait()
            end_group(process.pid)
            raise
    if process.returncode:
        raise subprocess.CalledProcessError(process.returncode, process.args)


# what a command with no network is started by: its mounts stay its own, loopback comes up, the resolver's files and
# the sockets a resolver library may reach (systemd-resolved, nscd, avahi) are hidden, and the command runs
OFFLINE_SCRIPT = """mount --make-rprivate / || exit 1
ip link set lo up || exit 1
if [ -e /etc/resolv.conf ]; then mount --bind /dev/null /etc/resolv.conf || exit 1; fi
for folder in /run/systemd/resolve /run/nscd /var/run/nscd /run/avahi-daemon; do
    if [ -d "$folder" ]; then mount -t tmpfs tmpfs "$folder" || exit 1; fi
done
exec "$0" "$@"
"""


def without_network(argv):
    """argv as a command that runs in a network namespace and a mount namespace of its own. the network holds only
    loopback, and the resolver's configuration and sockets are hidden, so a name lookup has nobody to ask, as on a
    machine that is offline."""
    return ["unshare", "--net", "--mount", "sh", "-c", OFFLINE_SCRIPT, *(str(x) for x in argv)]


def call(argv, **kwargs):
    """subprocess.run with check; TMPDIR is the lab's scratch once it exists, unless env is given."""
    if (ROOT / "scratch").is_dir():
        kwargs.setdefault("env", dict(os.environ, TMPDIR=str(ROOT / "scratch")))
    return subprocess.run([str(x) for x in argv], check=True, **kwargs)


def bundle():
    """the roots every lab command trusts: the machine's own and the lab's disposable ca, in one file that only
    the commands the lab starts are told to read."""
    return ROOT / "cert" / "bundle.crt"


# the settings each tool reads its roots from: curl, python's requests and ssl, git, the aws cli, fetchloom, and
# git-annex through the x509 library it is built on, which ignores SSL_CERT_FILE
TRUST_SETTINGS = ("SSL_CERT_FILE", "CURL_CA_BUNDLE", "REQUESTS_CA_BUNDLE", "AWS_CA_BUNDLE", "GIT_SSL_CAINFO",
                  "SYSTEM_CERTIFICATE_PATH")


def environment():
    """the environment of every lab command: the shell's, less keys, accounts and tool settings,
    plus the lab's ca bundle, home, caches, venv, proxy bypass and the origins fetchloom may reach."""
    env = {key: value for key, value in os.environ.items() if not INHERITED.match(key)}
    # root runs the clients, and a bytecode file they wrote into the shared venv would outlive the run
    env.update(dict.fromkeys(TRUST_SETTINGS, str(bundle())), PYTHONDONTWRITEBYTECODE="1",
               TMPDIR=str(ROOT / "scratch"), HOME=str(ROOT / "home"),
               XDG_CACHE_HOME=str(ROOT / "cache"), DVC_NO_ANALYTICS="true",
               GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null",
               GIT_AUTHOR_NAME="benchmark", GIT_AUTHOR_EMAIL="bench@localhost",
               GIT_COMMITTER_NAME="benchmark", GIT_COMMITTER_EMAIL="bench@localhost",
               # fetchloom refuses a private address that a project, not a person, names
               FETCHLOOM_ALLOWED_ORIGINS=",".join(ORIGINS))
    env["PATH"] = str(VENV / "bin") + os.pathsep + env["PATH"]
    env["NO_PROXY"] = env["no_proxy"] = f"{HOST},{STORE},{SERVER_ADDRESS},localhost,127.0.0.1"
    return env


def exclusive(path=None):
    """the lab lock, held until the returned file is closed; RuntimeError when another benchmark
    has it."""
    lock = (path or ROOT / "run.lock").open("w")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        lock.close()
        raise RuntimeError("another benchmark is using the lab") from None
    return lock


# what setup and the lab's runs call; live runs also need the aws cli and the venv's clients
PROGRAMS = ("ip", "tc", "ethtool", "nginx", "openssl", "mkfs.ext4", "mkfs.xfs", "mount", "umount", "findmnt", "lsblk",
            "unshare", "chattr", "curl", "aria2c", "rsync", "git", "git-annex", "unzip", "tar", "cp", "sha256sum", "sync")
# GNU time, which reports each command's own usage
TIME = Path("/usr/bin/time")
# the images are sparse, but a full run's caches, results and fixtures fill them
FREE_GIB = 30


def starts_sessions():
    """whether this python can start a new session in posix_spawn, as every measured command needs."""
    try:
        os.waitpid(os.posix_spawn("/bin/true", ["true"], {}, setsid=True), 0)
        return True
    except (OSError, TypeError, ValueError, NotImplementedError):
        return False


def requirements(cgroup=Path("/sys/fs/cgroup")):
    """every reason this machine cannot hold the lab, all at once; none when it can."""
    search = os.pathsep.join([os.environ.get("PATH", ""), "/usr/sbin", "/sbin"])
    problems = []
    missing = [name for name in PROGRAMS if not shutil.which(name, path=search)]
    if missing:
        problems.append(f"missing programs: {', '.join(missing)}; bench/README.md lists the packages")
    if not TIME.exists():
        problems.append(f"GNU time is missing at {TIME}; install the time package")
    if "cp" not in missing and "GNU coreutils" not in subprocess.run(["cp", "--version"], capture_output=True, text=True).stdout:
        problems.append("cp is not GNU coreutils, which the cp and sha256sum baselines need; on Ubuntu 26.04 install coreutils-from-gnu")
    try:
        controllers = set((cgroup / "cgroup.controllers").read_text().split())
    except OSError:
        problems.append("cgroup v2 is not mounted at /sys/fs/cgroup")
    else:
        lacking = [name for name in ("cpu", "memory", "io") if name not in controllers]
        if lacking:
            problems.append(f"cgroup v2 lacks the {', '.join(lacking)} controller")
    if not starts_sessions():
        problems.append(f"{sys.executable} cannot start a session in posix_spawn; run the scripts with the system python3")
    path = ROOT
    while not path.exists():
        path = path.parent
    free = shutil.disk_usage(path).free / 1024 ** 3
    if free < FREE_GIB:
        problems.append(f"{path} has {free:.0f} GiB free; the lab needs {FREE_GIB} GiB")
    return problems


def filesystem_type(path):
    return subprocess.check_output(["findmnt", "-n", "-o", "FSTYPE", "-T", str(path)], text=True).strip()


def require_root():
    if os.geteuid() != 0:
        raise SystemExit("the lab needs root for namespaces, mounts and drop_caches")


# where a name cache listens; glibc asks it before reading the hosts file, and it reads the machine's own
NAME_CACHES = (Path("/run/nscd"), Path("/var/run/nscd"))


def private_hosts():
    """gives this process, and everything it starts, a mount namespace of its own in which /etc/hosts also names
    the lab server, and a name cache that would answer from the machine's own file is out of reach. no file of the
    machine changes, and the namespace ends with the process, however it ends."""
    require_root()
    os.unshare(os.CLONE_NEWNS)
    call(["mount", "--make-rprivate", "/"])
    (ROOT / "hosts").write_text(HOSTS.read_text() + HOST_LINE)
    call(["mount", "--bind", ROOT / "hosts", HOSTS])
    for folder in dict.fromkeys(path.resolve() for path in NAME_CACHES if path.is_dir()):
        call(["mount", "-t", "tmpfs", "tmpfs", folder])


def attempt(steps):
    """runs each (label, step) whatever an earlier one raised; returns a line for each that failed, naming it."""
    failed = []
    for label, step in steps:
        try:
            step()
        except Exception as error:
            failed.append(f"{label}: {error}")
    return failed


def undo(steps):
    """attempts every undo step with ctrl-c and SIGTERM held off, and says on stderr what it could not undo; returns
    those lines."""
    held = {number: signal.signal(number, signal.SIG_IGN) for number in (signal.SIGINT, signal.SIGTERM)}
    try:
        failed = attempt(steps)
    finally:
        for number, handler in held.items():
            signal.signal(number, handler)
    for line in failed:
        print(f"could not undo {line}", file=sys.stderr)
    return failed


@contextmanager
def terminating():
    """lets SIGTERM stop a run the way ctrl-c does, so its cleanup runs."""
    def stop(number, _frame):
        raise SystemExit(128 + number)
    previous = signal.signal(signal.SIGTERM, stop)
    try:
        yield
    finally:
        signal.signal(signal.SIGTERM, previous)


def run_steps(work_folders):
    """what a run undoes however it ends: the link back to the lan profile, and its work folders removed."""
    def restore_link():
        if (ROOT / "owned.json").exists():
            profile("lan")

    def remove(folder):
        return lambda: shutil.rmtree(folder) if folder.exists() else None

    return [("the link's profile", restore_link), *((f"{folder}", remove(folder)) for folder in work_folders)]


@contextmanager
def guarded(work_folders):
    """for a whole run: SIGTERM stops it as ctrl-c does, and however it ends, every step of run_steps is attempted,
    each whatever the others did. logs and results stay."""
    with terminating():
        try:
            yield
        finally:
            undo(run_steps(work_folders))


def queue_limit(profile):
    """the netem limit, in packets, that holds a profile's queue time at its rate on the server's side,
    counting the packets that side's half of the delay holds too; None for a link without a rate."""
    shape = PROFILES[profile]
    if not shape["rate_mbit"]:
        return None
    # twice (queue + half the delay) in ms, times the rate in mbit/s, is twice the bits a full queue holds
    doubled = (2 * shape["queue_ms"] + shape["delay_ms"]) * shape["rate_mbit"] * 1000
    return -(-doubled // (2 * 8 * PACKET))


def network_profiles():
    """every profile as the results record it, with the queue limit its shaping sets."""
    return {name: dict(shape, limit_packets=queue_limit(name)) for name, shape in PROFILES.items()}


def offload_state(prefix, dev):
    """the offloads `ethtool -k` lists on a device, by feature name, as on, off or off [fixed]; one it
    does not list is left out."""
    shown = subprocess.check_output([*prefix, "ethtool", "-k", dev], text=True)
    names = {name for _, name in OFFLOADS}
    states = {}
    for line in shown.splitlines():
        name, _, state = line.partition(":")
        if name in names:
            states[name] = state.strip()
    return states


def disable_offloads(prefix, dev):
    """turns a device's segmentation and receive offloads off, in the namespace `prefix` enters, and
    returns the state `ethtool -k` then shows; RuntimeError when one is listed and still on, or when
    the device lists none of tso, gso and gro."""
    before = offload_state(prefix, dev)
    # a feature fixed off cannot be set, and needs no change
    wanted = [short for short, name in OFFLOADS if before.get(name, "off [fixed]") != "off [fixed]"]
    if wanted:
        call([*prefix, "ethtool", "-K", dev, *[word for short in wanted for word in (short, "off")]])
    return require_off(dev, offload_state(prefix, dev))


def require_off(dev, state):
    """state, a device's offloads as offload_state reads them, once none is on; RuntimeError when one is, or
    when tso, gso or gro is not listed."""
    missing = [name for _, name in OFFLOADS[:3] if name not in state]
    if missing:
        raise RuntimeError(f"ethtool -k shows no {', '.join(missing)} on {dev}")
    on = [name for name, shown in state.items() if not shown.startswith("off")]
    if on:
        raise RuntimeError(f"{dev} has {', '.join(on)} on, so netem's queue limit would count packets of up to 64 KB")
    return state


def live_offloads():
    """what `ethtool -k` shows now at both ends of the veth, which must have every offload off."""
    server = ["ip", "netns", "exec", NS]
    return {"client": require_off(CLIENT, offload_state([], CLIENT)),
            "server": require_off(SERVER, offload_state(server, SERVER))}


def shaping(profile, loss=None):
    """the client and server netem specs of a profile: half the delay on each side, the loss on
    both, the rate cap and its queue limit on the server's; ``loss`` replaces the profile's own."""
    shape = PROFILES[profile]
    loss = shape["loss_percent"] if loss is None else loss
    common = ["netem", "delay", f"{shape['delay_ms'] / 2:g}ms", "loss", f"{loss}%"]
    server = common + (["rate", f"{shape['rate_mbit']}mbit"] if shape["rate_mbit"] else [])
    limit = queue_limit(profile)
    return common[:], server + (["limit", str(limit)] if limit else [])


def taken(shown, spec):
    """whether a qdisc tc shows has the rate cap and queue limit of the spec it was given."""
    words = shown.split()
    if ("rate" in words) != ("rate" in spec):
        return False
    if "limit" in spec:
        limit = spec[spec.index("limit") + 1]
        return any(word == "limit" and value == limit for word, value in zip(words, words[1:]))
    return True


def profile(name):
    """shapes both ends of the lab link for a profile, starting from no shaping."""
    require_root()
    if not (ROOT / "owned.json").exists():
        raise RuntimeError("run lab.py setup before changing a profile")
    client, server = shaping(name)
    # replacing a netem qdisc keeps any field the new one leaves out, so a rate cap would outlive
    # a profile without one; each profile starts from no shaping instead
    for prefix, dev, spec in (([], CLIENT, client), (["ip", "netns", "exec", NS], SERVER, server)):
        subprocess.run([*prefix, "tc", "qdisc", "del", "dev", dev, "root"], stderr=subprocess.DEVNULL)
        call([*prefix, "tc", "qdisc", "add", "dev", dev, "root", *spec])
        shown = subprocess.check_output([*prefix, "tc", "qdisc", "show", "dev", dev, "root"], text=True)
        if not taken(shown, spec):
            raise RuntimeError(f"{dev} did not take the {name} profile: {shown.strip()}")


def blackhole(name, on):
    """drops every new packet at both ends of the link (on), or gives a profile its own loss back
    (off). a change keeps the packets netem already holds, so those still arrive."""
    client, server = shaping(name, loss=100 if on else None)
    for prefix, dev, spec in (([], CLIENT, client), (["ip", "netns", "exec", NS], SERVER, server)):
        call([*prefix, "tc", "qdisc", "change", "dev", dev, "root", *spec])


CLIENT_RX = Path(f"/sys/class/net/{CLIENT}/statistics/rx_bytes")


def received_bytes():
    """bytes the client's end of the link has received so far, or None where it cannot be read."""
    try:
        return int(CLIENT_RX.read_text())
    except (OSError, ValueError):
        return None


class Arrival:
    """true once the client's end of the link has received `wanted` bytes more than when this was made.
    it tells that a download is part way the same for every tool, since nginx logs a request only when
    it ends and each tool keeps its partial file somewhere else."""

    def __init__(self, wanted):
        self.wanted, self.base, self.seen = wanted, received_bytes(), None

    def __call__(self):
        """true once enough has arrived; `seen` keeps the bytes received since this began at the last look, which
        is the count at the look that found it true."""
        now = received_bytes()
        if self.base is None or now is None:
            return False
        self.seen = now - self.base
        return self.seen >= self.wanted


class LinkDrop:
    """a link that drops for `length` seconds from `after` seconds into a run, with nothing stopped. `record`
    says, in seconds from the run's start, when the link dropped, when it came back and when the client was
    receiving again. when the drop counts from the command's own work, it also says when that work began."""
    POLL = .01
    # what the client must receive once the link is back for its download to count as moving again
    MOVING = 64 * 1024

    def __init__(self, profile, after=10, length=10):
        self.profile, self.after, self.length = profile, after, length
        self.record = dict(after_seconds=after, length_seconds=length, anchor_at=None, dropped_at=None, restored_at=None,
                           resumed_at=None, error=None)
        self.stopped = threading.Event()
        self.thread = None

    def begin(self, start, anchor=None):
        """starts the clock of the drop at `start`, a time.monotonic() reading, or once `anchor`, a
        callable giving such a reading or None, gives one."""
        self.thread = threading.Thread(target=self.drop, args=(start, anchor), daemon=True)
        self.thread.start()

    def drop(self, start, anchor):
        try:
            base = start
            if anchor is not None:
                while (base := anchor()) is None:
                    if self.stopped.wait(self.POLL):
                        return
                self.record["anchor_at"] = base - start
            if self.stopped.wait(max(0, base + self.after - time.monotonic())):
                return
            blackhole(self.profile, True)
            self.record["dropped_at"] = time.monotonic() - start
            # a run that ends first gets its link back at once: the drop never outlives it
            self.stopped.wait(max(0, base + self.after + self.length - time.monotonic()))
            blackhole(self.profile, False)
            self.record["restored_at"] = time.monotonic() - start
            self.watch(start)
        except Exception as error:
            self.record["error"] = f"{type(error).__name__}: {error}"

    def watch(self, start):
        """notes when the client has received MOVING bytes more than when the link came back, unless
        the run ends first: until then the tool sat idle."""
        base = received_bytes()
        if base is None:
            return
        while not self.stopped.wait(self.POLL):
            now = received_bytes()
            if now is not None and now - base >= self.MOVING:
                self.record["resumed_at"] = time.monotonic() - start
                return

    def end(self):
        """waits until the link is back, cutting a drop short when the run ended first."""
        self.stopped.set()
        if self.thread is not None:
            self.thread.join()


def forget_connections():
    """drops what each side's kernel kept from earlier connections, such as how far packets were
    reordered, which loss recovery would start from, so each run meets the server fresh."""
    call(["ip", "-n", NS, "tcp_metrics", "flush", "all"])
    # the host keeps entries for its other peers too, which are not the lab's to reset
    shown = subprocess.check_output(["ip", "tcp_metrics", "show"], text=True)
    if any(line.split()[:1] == [SERVER_ADDRESS] for line in shown.splitlines()):
        call(["ip", "tcp_metrics", "flush", SERVER_ADDRESS])


# every measured run's cgroup sits under this one, which hands each the cpu, memory and io controllers
TREES = Path("/sys/fs/cgroup/fl-bench")
# how often a run's anonymous memory is read
SAMPLE = .02


def trees(root=None):
    """the cgroup every measured run's own goes under, with the controllers they need; RuntimeError
    when this machine cannot make it, since a run's helpers would then go uncounted."""
    root = root or TREES
    try:
        root.mkdir(exist_ok=True)
        (root / "cgroup.subtree_control").write_text("+cpu +memory +io\n")
    except OSError as error:
        raise RuntimeError(f"cannot make the cgroup v2 each run is measured in at {root}: {error}") from None
    return root


def flat(path):
    """a cgroup file of `key value` lines as a dict of ints."""
    return {key: int(value) for key, value in (line.split() for line in Path(path).read_text().splitlines())}


class Tree:
    """a cgroup v2 that a measured command and every process it starts run in, so helpers and workers count.
    it reads cpu time from cpu.stat, the most anonymous memory held at once from memory.stat every SAMPLE
    seconds, and the bytes written to a disk from io.stat."""

    def __init__(self, name, root=None):
        self.path = (root or TREES) / name
        self.path.mkdir()
        self.peak = self.samples = 0
        self.stopped = threading.Event()
        self.thread = None

    def adopt(self, pid):
        """moves a process in; one moved before it runs anything starts all its work here."""
        (self.path / "cgroup.procs").write_text(f"{pid}\n")

    def anon(self):
        return flat(self.path / "memory.stat")["anon"]

    def cpu(self):
        """user and system seconds of every process that ran here so far."""
        stat = flat(self.path / "cpu.stat")
        return stat["user_usec"] / 1e6, stat["system_usec"] / 1e6

    def written(self, device):
        """bytes written so far to the disk with this device number, as os.stat gives it."""
        wanted = f"{os.major(device)}:{os.minor(device)}"
        for line in (self.path / "io.stat").read_text().splitlines():
            name, *fields = line.split()
            if name == wanted:
                return int(dict(field.split("=", 1) for field in fields).get("wbytes", 0))
        return 0

    def begin(self):
        """starts reading the anonymous memory, its peak counted afresh."""
        self.peak = self.samples = 0
        self.stopped.clear()
        self.thread = threading.Thread(target=self.sample, daemon=True)
        self.thread.start()

    def sample(self):
        while True:
            try:
                self.peak = max(self.peak, self.anon())
                self.samples += 1
            except (OSError, KeyError, ValueError):
                pass
            if self.stopped.wait(SAMPLE):
                return

    def end(self):
        """stops reading; returns the peak and how many readings it rests on."""
        self.stopped.set()
        if self.thread is not None:
            self.thread.join()
            self.thread = None
        return self.peak, self.samples

    def close(self):
        """kills whatever is still in it, such as a helper the command left behind, and removes it."""
        self.end()
        try:
            (self.path / "cgroup.kill").write_text("1\n")
            deadline = time.monotonic() + 5
            while "populated 1" in (self.path / "cgroup.events").read_text() and time.monotonic() < deadline:
                time.sleep(.01)
            self.path.rmdir()
        except FileNotFoundError:
            pass


# where the kernel tells a loop device's backing file and whether it reads it with direct I/O
SYS_BLOCK = Path("/sys/block")


def block_devices():
    """every block device lsblk lists, by major:minor, each partition beside its disk; none when
    lsblk cannot say, which leaves a disk named by its numbers alone."""
    try:
        listed = json.loads(subprocess.check_output(
            ["lsblk", "-J", "-o", "NAME,MAJ:MIN,MODEL,ROTA,TRAN,TYPE,PKNAME"], text=True))["blockdevices"]
    except (OSError, subprocess.CalledProcessError, ValueError, KeyError, TypeError):
        return {}
    found = {}

    def walk(devices):
        for device in devices:
            found[str(device.get("maj:min", "")).strip()] = device
            walk(device.get("children") or [])
    walk(listed)
    return found


def mount_source(path):
    """the device name the filesystem holding path was mounted from, without a btrfs subvolume's
    `[/name]`; None when findmnt cannot say. a btrfs subvolume's own device number is one lsblk
    never lists, so this is how its partition is found."""
    try:
        source = subprocess.check_output(["findmnt", "-n", "-o", "SOURCE", "-T", str(path)], text=True).strip()
    except (OSError, subprocess.CalledProcessError):
        return None
    source = source.split("[", 1)[0]
    return source.removeprefix("/dev/") if source.startswith("/dev/") else None


def disk(path, devices):
    """the block device under the filesystem holding path: its name, the disk it is part of with
    that disk's model and transport, and whether it is rotational. a loop device also names its
    backing file, whether it reads it with direct I/O, and the disk under that file."""
    number = os.stat(path).st_dev
    key = f"{os.major(number)}:{os.minor(number)}"
    names = {entry.get("name"): entry for entry in devices.values()}
    device = devices.get(key) or names.get(mount_source(path))
    if device is None:
        return dict(path=str(path), device=key)
    whole = device
    # an encrypted or lvm volume sits on a partition, which sits on the disk
    while whole.get("pkname") in names:
        whole = names[whole["pkname"]]
    found = dict(path=str(path), device=f"/dev/{device['name']}", disk=whole.get("name"), model=whole.get("model"),
                 rotational=device.get("rota") in (True, 1, "1"), transport=whole.get("tran"))
    if device.get("type") == "loop":
        loop = SYS_BLOCK / device["name"] / "loop"
        backing = (loop / "backing_file").read_text().strip()
        found.update(backing_file=backing, direct_io=(loop / "dio").read_text().strip() == "1",
                     backing=disk(backing, devices))
    return found


def disks(names):
    """the disk under the lab's root and under each mounted test filesystem among names, so a result
    names what it was measured on."""
    devices = block_devices()
    mounted = [name for name in names if os.path.ismount(ROOT / "fs" / name)]
    return dict(root=disk(ROOT, devices), **{name: disk(ROOT / "fs" / name, devices) for name in mounted})


# network disks that call themselves solid-state, by model; the others report themselves rotational
NETWORK_MODELS = ("Amazon Elastic Block Store", "PersistentDisk", "nvme_card-pd", "MSFT NVMe Accelerator")
NETWORK_TRANSPORTS = ("iscsi", "fc")


def unsuitable(found):
    """why a disk record rules its disk out for the lab, rotational or network-attached, or None,
    as for a disk lsblk cannot name."""
    if found.get("rotational"):
        return "rotational"
    if (found.get("transport") in NETWORK_TRANSPORTS or str(found.get("disk") or "").startswith(("nbd", "rbd"))
            or any(model in (found.get("model") or "") for model in NETWORK_MODELS)):
        return "network-attached"
    return None


def require_local_disk():
    """refuses a lab root on a rotational or network-attached disk: each fsync in the lab's images
    ends in one of the image file, which waits on whatever else that disk has unwritten."""
    path = ROOT
    while not path.exists():
        path = path.parent
    found = disk(path, block_devices())
    reason = unsuitable(found)
    if reason:
        raise SystemExit(f"refusing to set up the lab on {found['device']} ({found.get('model') or 'no model'}), a {reason} "
                         f"disk; set FL_BENCH_ROOT to a folder on a local SSD")
    if "rotational" not in found:
        print(f"could not tell which disk holds {path}; make sure it is a local SSD", file=sys.stderr)


DROP = Path("/proc/sys/vm/drop_caches")


def _syncfs(fd):
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.syncfs(fd) != 0:
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error))


def flush(*paths):
    """writes out what the filesystems holding these paths have in memory, each once. a global
    sync would also wait on every other filesystem of the machine, such as a hung network mount."""
    done = set()
    for path in paths:
        device = os.stat(path).st_dev
        if device in done:
            continue
        done.add(device)
        fd = os.open(path, os.O_RDONLY)
        try:
            _syncfs(fd)
        finally:
            os.close(fd)


def filesystems():
    """the test filesystems mounted under the lab's root, then the filesystem holding their images,
    last, since writing out a test filesystem leaves its image's pages unwritten there."""
    mounted = [ROOT / "fs" / filesystem for filesystem in ("ext4", "xfs")]
    return [*(target for target in mounted if os.path.ismount(target)), ROOT / "images"]


def drop_caches(files):
    """flushes the lab filesystems and drops the page cache, then reads these files back in, so
    only they start cached."""
    require_root()
    flush(*filesystems())
    DROP.write_text("3\n")
    for path in files:
        with Path(path).open("rb") as f:
            while f.read(1024 * 1024):
                pass


def nginx_config(cert):
    """the lab server: www under both names, every request logged as ACCESS_FORMAT says, and each
    path under /r/ on the server's own name sent on to the storage host with a 302."""
    return f'''pid {ROOT}/nginx.pid;
error_log {ROOT}/nginx-error.log;
events {{}}
http {{
    log_format bench escape=json '{ACCESS_FORMAT}';
    access_log {ROOT}/access.jsonl bench;
    ssl_certificate {cert}/server.crt;
    ssl_certificate_key {cert}/server.key;
    root {ROOT}/www;
    # curl -z sends its own file's time, which is when it downloaded the file; the default
    # exact match would answer that with the whole body again
    if_modified_since before;
    server {{
        listen {SERVER_ADDRESS}:443 ssl http2;
        server_name {HOST};
        location ~ ^/r/(.*)$ {{
            return 302 https://{STORE}/$1;
        }}
    }}
    server {{
        listen {SERVER_ADDRESS}:443 ssl http2;
        server_name {STORE};
    }}
}}
'''


IMAGE_GIB = 12


def setup(cpus=None):
    """a 7-day ca and certificate for both lab names, nginx serving www in its own network namespace
    and loop-mounted ext4 and xfs images; refuses what it did not make and undoes itself on failure or
    when stopped. the machine's own hosts file and trust store are left alone."""
    require_root()
    problems = requirements()
    if problems:
        raise SystemExit("this machine cannot hold the lab yet:\n- " + "\n- ".join(problems))
    if not shutil.which("aws", path=os.environ.get("PATH")):
        print("the aws cli is missing: live runs of awsopendata will fail until it is installed", file=sys.stderr)
    require_local_disk()
    if (ROOT / "owned.json").exists() and teardown():
        raise SystemExit("the lab already there could not be removed")
    if ROOT.exists() and any(ROOT.iterdir()):
        raise SystemExit(f"refusing to overwrite unowned {ROOT}")
    namespaces = subprocess.check_output(["ip", "netns", "list"], text=True)
    if NS in namespaces or subprocess.run(["ip", "link", "show", CLIENT],
                                          capture_output=True).returncode == 0:
        raise SystemExit("unowned benchmark network already exists")
    ROOT.mkdir(parents=True, exist_ok=True)
    (ROOT / "owned.json").write_text(json.dumps({"image_gib": IMAGE_GIB}))
    with terminating():
        try:
            build_lab(cpus)
        except BaseException:
            teardown(keep_logs=True)
            raise
    print(f"lab ready at {ROOT}; every command the lab runs trusts {bundle()} and resolves {HOST} on its own")


def build_lab(cpus):
    """the lab's files, network and mounts, in the order teardown undoes them backwards."""
    if filesystem_type(ROOT) == "btrfs":
        # the images inherit it: no copy or compression under every write and fsync inside them
        call(["chattr", "+C", ROOT])
    for name in ("www", "cert", "fs", "images", "prepared", "results", "scratch", "home", "cache"):
        (ROOT / name).mkdir(exist_ok=True)
    (ROOT / "www" / "health").write_text("fl-bench\n")
    cert = ROOT / "cert"
    quiet = {"stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}
    call(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
          "-keyout", cert / "ca.key", "-out", cert / "ca.crt", "-days", "7",
          "-subj", "/CN=fetchloom disposable benchmark CA"], **quiet)
    call(["openssl", "req", "-newkey", "rsa:2048", "-nodes", "-keyout",
          cert / "server.key", "-out", cert / "server.csr", "-subj", f"/CN={HOST}"], **quiet)
    (cert / "extensions").write_text(f"subjectAltName=DNS:{HOST},DNS:{STORE}\nextendedKeyUsage=serverAuth\n")
    call(["openssl", "x509", "-req", "-in", cert / "server.csr", "-CA",
          cert / "ca.crt", "-CAkey", cert / "ca.key", "-CAcreateserial",
          "-out", cert / "server.crt", "-days", "7", "-extfile", cert / "extensions"], **quiet)
    for key in cert.glob("*.key"):
        key.chmod(0o600)
    roots = SYSTEM_BUNDLE.read_text() if SYSTEM_BUNDLE.exists() else ""
    bundle().write_text(roots + (cert / "ca.crt").read_text())
    call(["ip", "netns", "add", NS])
    call(["ip", "link", "add", CLIENT, "type", "veth", "peer", "name", SERVER])
    call(["ip", "link", "set", SERVER, "netns", NS])
    call(["ip", "addr", "add", "10.77.0.1/24", "dev", CLIENT])
    call(["ip", "link", "set", CLIENT, "up"])
    for args in (["addr", "add", f"{SERVER_ADDRESS}/24", "dev", SERVER],
                 ["link", "set", SERVER, "up"], ["link", "set", "lo", "up"]):
        call(["ip", "-n", NS, *args])
    offloads = {"client": disable_offloads([], CLIENT), "server": disable_offloads(["ip", "netns", "exec", NS], SERVER)}
    (ROOT / "owned.json").write_text(json.dumps({"image_gib": IMAGE_GIB, "offloads": offloads}))
    (ROOT / "nginx.conf").write_text(nginx_config(cert))
    with affinity(cpus):
        call(["ip", "netns", "exec", NS, "nginx", "-c", ROOT / "nginx.conf"])
    for filesystem in ("ext4", "xfs"):
        image = ROOT / "images" / f"{filesystem}.img"
        with image.open("wb") as f:
            f.truncate(IMAGE_GIB * 1024 ** 3)
        call([f"mkfs.{filesystem}", "-F" if filesystem == "ext4" else "-f", image], **quiet)
        target = ROOT / "fs" / filesystem
        target.mkdir(exist_ok=True)
        call(["mount", "-o", "loop", image, target])
    profile("lan")
    # the second answers through the redirect, from the storage host; curl resolves both names itself, as setup has
    # no hosts entry of its own
    for path in ("health", "r/health"):
        answer = subprocess.check_output(
            ["curl", "-sSL", "--max-time", "5", "--noproxy", "*", "--cacert", cert / "ca.crt",
             "--resolve", f"{HOST}:443:{SERVER_ADDRESS}", "--resolve", f"{STORE}:443:{SERVER_ADDRESS}",
             f"https://{HOST}/{path}"], text=True)
        if answer != "fl-bench\n":
            raise RuntimeError(f"unexpected lab server response to /{path}")


def stop_server():
    """asks the lab's nginx to stop, wherever it is in the namespace."""
    pids = subprocess.run(["ip", "netns", "pids", NS], capture_output=True, text=True)
    for pid in pids.stdout.split():
        try:
            os.kill(int(pid), 15)
        except ProcessLookupError:
            pass
    time.sleep(0.2)


def unmount(target):
    if os.path.ismount(target):
        call(["umount", target])


def delete(argv, still_there):
    """runs a deletion that may find nothing to delete, and raises when what it was to delete is still there."""
    subprocess.run(argv, capture_output=True)
    if still_there():
        raise RuntimeError(f"{' '.join(str(x) for x in argv)} left it in place")


def remove_legacy_changes():
    """removes what an earlier lab wrote into the machine's own hosts file and trust store."""
    if HOSTS.exists() and LEGACY_HOSTS_MARK in HOSTS.read_text():
        HOSTS.write_text("".join(line for line in HOSTS.read_text().splitlines(keepends=True)
                                 if not line.rstrip().endswith(LEGACY_HOSTS_MARK)))
    if LEGACY_CA.exists():
        LEGACY_CA.unlink()
        call(["update-ca-certificates"], stdout=subprocess.DEVNULL)


def teardown_steps():
    """the steps that undo setup, in the order that lets each one work: the server stops before the namespace goes,
    and the mounts go before anything that holds them."""
    def namespace_exists():
        return NS in subprocess.check_output(["ip", "netns", "list"], text=True)

    def link_exists():
        return subprocess.run(["ip", "link", "show", CLIENT], capture_output=True).returncode == 0

    return [("the lab server", stop_server),
            *((f"the {filesystem} mount", lambda target=ROOT / "fs" / filesystem: unmount(target)) for filesystem in ("ext4", "xfs")),
            ("the network namespace", lambda: delete(["ip", "netns", "del", NS], namespace_exists)),
            ("the veth link", lambda: delete(["ip", "link", "del", CLIENT], link_exists)),
            ("an earlier lab's changes to the machine's hosts file and trust store", remove_legacy_changes)]


def teardown(keep_logs=False):
    """undoes everything setup made and removes the lab's folder, results included. every step is attempted whatever an
    earlier one did; if any fails, the folder stays, logs included, so teardown can run again, and the failures are
    returned. keep_logs copies the server's error log beside the folder first, for a setup that failed."""
    require_root()
    if not (ROOT / "owned.json").exists():
        print("lab is already absent")
        return []
    lock = exclusive()
    try:
        failed = undo(teardown_steps())
        mounted = [str(ROOT / "fs" / name) for name in ("ext4", "xfs") if os.path.ismount(ROOT / "fs" / name)]
        if mounted and not failed:
            failed = [f"{', '.join(mounted)} is still mounted"]
        if failed:
            print(f"the lab at {ROOT} is left in place, with its logs; fix what is listed above and run teardown again, "
                  "or undo it by hand: umount each folder under fs, ip netns del flb-srv, ip link del flb-client", file=sys.stderr)
            return failed
        log = ROOT / "nginx-error.log"
        if keep_logs and log.exists():
            shutil.copyfile(log, ROOT.with_name(f"{ROOT.name}-setup-failed.log"))
        shutil.rmtree(ROOT)
        print("lab removed, including its results; copy wanted results before teardown")
        return []
    finally:
        lock.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("check", "setup", "teardown", "profile"))
    parser.add_argument("--profile", choices=PROFILES, default="lan")
    parser.add_argument("--cpus", type=cpu_choice, default=os.environ.get("FL_BENCH_CPUS", ""))
    args = parser.parse_args()
    if args.action == "check":
        problems = requirements()
        try:
            require_local_disk()
        except SystemExit as refused:
            problems.append(str(refused))
        for line in problems:
            print(line, file=sys.stderr)
        return 1 if problems else 0
    if args.action == "setup":
        setup(args.cpus)
    elif args.action == "teardown":
        return 1 if teardown() else 0
    else:
        with exclusive():
            profile(args.profile)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
