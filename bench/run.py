"""run sequential, checked linux benchmark cases."""
import argparse
from collections import Counter, defaultdict
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import random
import re
import shutil
import signal
import subprocess
import time
from urllib.parse import urlsplit
import uuid

import fixtures
import lab
import private
import tools

# measured rounds after one warmup: every arm runs ROUNDS, and in a headline case fetchloom, its
# control and the frozen rival run on to HEADLINE_ROUNDS, so each verdict rests on that many pairs: 10, or
# LONGER_ROUNDS when the pilot's projection fits the main block with them, decided once by project.py
ROUNDS = 5
HEADLINE_ROUNDS = 10
LONGER_ROUNDS = 15
# s10's link drops this many seconds into the download, for this many seconds
LINK_DROP = (10, 10)
# s14 kills the tool once this share of its file has reached the client's end of the link
KILL_SHARE = .5
TIME = str(lab.TIME)
# how often an interruption counted from a command's own anchor looks for it
POLL = .01
# a command measured in a cgroup waits here until it is in it, so everything it starts is there too
GATE = 'read -r _ <&3 && exec "$0" "$@" 3<&-'


def placement(project):
    """how fetchloom placed the files of a project, method to count, from the state it keeps there; None
    when there is none to read."""
    try:
        state = (project / ".fetchloom" / "state").read_bytes()
    except OSError:
        return None
    return dict(Counter(match.decode() for match in re.findall(rb'"method":"(reflink|hardlink|copy)"', state)))


def verify(outputs):
    """what is wrong with a run's outputs: a line per wrong or unreadable file, or one saying there
    were none to check; empty when all match."""
    failures = []
    if not outputs:
        return ["no expected outputs"]
    for path, expected in outputs:
        try:
            actual = fixtures.sha256(path)
            if actual != expected:
                failures.append(f"wrong sha256: {path}: {actual}, expected {expected}")
        except OSError as error:
            failures.append(f"{path}: {error}")
    return failures


def positive_seconds(value):
    """the value as seconds; ValueError unless it is a finite number above 0."""
    try:
        result = float(value)
    except (TypeError, ValueError, OverflowError):
        raise ValueError("deadline must be a finite positive number of seconds") from None
    if not math.isfinite(result) or result <= 0:
        raise ValueError("deadline must be a finite positive number of seconds")
    return result


def seconds_choice(value):
    try:
        return positive_seconds(value)
    except ValueError as error:
        raise argparse.ArgumentTypeError(str(error)) from None


def measure(argv, cwd, env, logfile, timeout=1200, interrupt_after=None, *, cpus=None, during=None, anchor=None,
            kill_when=None, tree=None):
    """wall, cpu, peak memory and exit code of argv under GNU time in its own process group. it sends SIGINT
    at the deadline, then SIGKILL, and says whether the command timed out or was interrupted.

    `during`, such as a lab.LinkDrop, begins as the command starts and ends before this returns, whatever
    happened. `anchor` is a callable giving the time.monotonic() reading at which a command's own work began,
    or None until it has. it moves the interruption and `during` from the command's start to that moment.

    `kill_when` is a callable that turns true once the command is part way, such as a lab.Arrival. it sends SIGKILL
    to the command's whole process group at once, with no SIGINT first, GNU time included, so the wait status is the
    group's own. `killed_after_seconds` says when, and `killed_by_sigkill` whether that status says SIGKILL.

    `tree`, a lab.Tree, holds the command from before it runs. cpu is then every process's in it, and
    memory_bytes the most anonymous memory they held at once, with GNU time's figures beside them."""
    timeout = positive_seconds(timeout)
    if interrupt_after is not None:
        interrupt_after = positive_seconds(interrupt_after)
    if not os.access(TIME, os.X_OK):
        raise RuntimeError(f"{TIME} is missing; install GNU time")
    usage_file = Path(f"{logfile}.usage").resolve()
    usage_file.unlink(missing_ok=True)
    launcher = [TIME, "-o", str(usage_file), "-f", "%M %x", *(str(x) for x in argv)]
    home = os.getcwd()
    effective_cpus = sorted(cpus if cpus is not None else os.sched_getaffinity(0))
    interrupted = False
    timed_out = False
    signalled = None
    stage = 0
    pid = None
    waited = False
    gate = None
    handler_set = False
    previous_handler = signal.getsignal(signal.SIGALRM)
    # an interruption counted from an anchor looks for it every POLL seconds until it is there
    waiting = interrupt_after is not None and anchor is not None
    anchored = None
    # a kill on progress asks every POLL seconds whether the command is part way
    watching = kill_when is not None
    killed = None

    def alarm(_signal, _frame):
        nonlocal interrupted, timed_out, signalled, stage, waiting, anchored, watching, killed
        if watching:
            part_way = kill_when()
            if not part_way and time.monotonic() - start < timeout:
                signal.setitimer(signal.ITIMER_REAL, POLL)
                return
            watching = False
            if part_way:
                killed = time.monotonic() - start
                try:
                    os.killpg(pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                return
        if waiting:
            elapsed = time.monotonic() - start
            at = anchor()
            if at is None and elapsed < timeout:
                signal.setitimer(signal.ITIMER_REAL, POLL)
                return
            waiting = False
            if at is not None:
                anchored = at - start
                fire = min(anchored + interrupt_after, timeout)
                if fire > elapsed:
                    signal.setitimer(signal.ITIMER_REAL, fire - elapsed)
                    return
        stage += 1
        if stage == 1:
            now = time.monotonic()
            try:
                os.killpg(pid, signal.SIGINT)
            except ProcessLookupError:
                return
            signalled = now
            if anchor is not None and interrupt_after is not None:
                interrupted = anchored is not None and anchored + interrupt_after < timeout
            else:
                interrupted = interrupt_after is not None and interrupt_after < timeout
            timed_out = not interrupted
            signal.setitimer(signal.ITIMER_REAL, 5)
        elif stage == 2:
            # GNU time survives so it can report the killed command's status and usage
            for member in group_members(pid):
                if member != pid:
                    try:
                        os.kill(member, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
            signal.setitimer(signal.ITIMER_REAL, 1)
        else:
            try:
                os.killpg(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass

    try:
        log = os.open(logfile, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o644)
        try:
            os.chdir(cwd)
            # affinity is inherited before the client can execute or create workers
            with lab.affinity(cpus):
                # posix_spawn avoids giving GNU time a forked copy of the harness's peak memory
                actions = [(os.POSIX_SPAWN_DUP2, log, 1), (os.POSIX_SPAWN_DUP2, log, 2)]
                if tree is None:
                    start = time.monotonic()
                    pid = os.posix_spawn(TIME, launcher, dict(env), setsid=True, file_actions=actions)
                else:
                    held, gate = os.pipe()
                    try:
                        pid = os.posix_spawn("/bin/sh", ["sh", "-c", GATE, *launcher], dict(env), setsid=True,
                                             file_actions=[*actions, (os.POSIX_SPAWN_DUP2, held, 3)])
                    finally:
                        os.close(held)
        finally:
            try:
                os.chdir(home)
            finally:
                os.close(log)
        if tree is not None:
            tree.adopt(pid)
            before = tree.cpu()
            start = time.monotonic()
            os.write(gate, b"\n")
            os.close(gate)
            gate = None
            tree.begin()
        if during is not None:
            during.begin(start, anchor)
        signal.signal(signal.SIGALRM, alarm)
        handler_set = True
        deadline = POLL if waiting or watching else min(timeout, interrupt_after) if interrupt_after is not None else timeout
        signal.setitimer(signal.ITIMER_REAL, max(1e-6, deadline - (time.monotonic() - start)))
        _, status, usage = os.wait4(pid, 0)
        waited = True
        now = time.monotonic()
    except BaseException:
        if gate is not None:
            # a command still at its gate sees it close and never runs
            os.close(gate)
            gate = None
        if pid is not None:
            try:
                os.killpg(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            if not waited:
                try:
                    os.wait4(pid, 0)
                except ChildProcessError:
                    pass
            lab.end_group(pid)
        usage_file.unlink(missing_ok=True)
        raise
    finally:
        try:
            if handler_set:
                try:
                    signal.setitimer(signal.ITIMER_REAL, 0)
                finally:
                    signal.signal(signal.SIGALRM, previous_handler)
        finally:
            try:
                if during is not None:
                    during.end()
            finally:
                if tree is not None:
                    tree.end()
    # a shell may exit before a child handles SIGINT; keep the next run isolated
    if signalled is not None:
        lab.end_group(pid, signalled + 5 - time.monotonic())
    elif killed is not None:
        lab.end_group(pid)
    result = dict(wall_seconds=now - start, user_seconds=usage.ru_utime, sys_seconds=usage.ru_stime,
                  maxrss_bytes=None, exit_code=os.waitstatus_to_exitcode(status), timeout=timed_out,
                  interruption_sent=interrupted, killed_after_seconds=killed,
                  killed_by_sigkill=killed is not None and os.WIFSIGNALED(status) and os.WTERMSIG(status) == signal.SIGKILL,
                  cpu_affinity=effective_cpus,
                  timeout_seconds=timeout, interrupt_after_seconds=interrupt_after, anchor_seconds=anchored)
    if tree is not None:
        user, system = tree.cpu()
        # what GNU time's wait saw: the command and the children it waited for, not a helper it left
        result.update(rusage=dict(user_seconds=usage.ru_utime, sys_seconds=usage.ru_stime),
                      user_seconds=user - before[0], sys_seconds=system - before[1],
                      memory_bytes=tree.peak, memory_samples=tree.samples)
    try:
        report = usage_file.read_text().splitlines()
        usage_file.unlink()
    except OSError:
        report = []
    if report:
        peak, code = report[-1].split()
        result["maxrss_bytes"] = int(peak) * 1024
        result["exit_code"] = int(code)
        for line in report[:-1]:
            if line.startswith("Command terminated by signal "):
                result["exit_code"] = -int(line.rsplit(" ", 1)[1])
    return result


def group_members(pgid):
    """the pids in a process group, read from /proc."""
    members = []
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            fields = (entry / "stat").read_text().rsplit(")", 1)[1].split()
        except (OSError, IndexError):
            continue
        if int(fields[2]) == pgid:
            members.append(int(entry.name))
    return members


# nginx logs whole milliseconds of a clock it reads once per batch of events, so an arrival may look
# up to 2 ms early beside the end before it
SLACK_MS = 2


def parse_access(lines, file_paths, rtt_ms=0):
    """what the server's json access log says a run asked for. it counts requests, bytes served, and the body
    bytes of whole and partial answers for these file paths. it counts each host's and protocol's requests
    and the connections. per host, it gives the most requests and connections in flight at once, and the
    request time at or under which a request is not counted in flight, 0 when every one is."""
    result = dict(requests=0, bytes_served=0, file_bytes_served=0, hosts=Counter(), protocols=Counter(),
                  connections=0, most_requests_per_connection=0)
    spans, connections = defaultdict(list), defaultdict(list)
    for line in lines:
        if not line.strip():
            continue
        row = json.loads(line)
        result["requests"] += 1
        result["bytes_served"] += row["bytes"]
        parts = row["request"].split()
        # a refusal's or a redirect's page is no part of a file
        if len(parts) >= 2 and urlsplit(parts[1]).path in file_paths and row.get("status") in (200, 206):
            result["file_bytes_served"] += row["bytes"]
        host = row.get("host", "")
        result["hosts"][host] += 1
        result["protocols"][row.get("protocol", "")] += 1
        result["most_requests_per_connection"] = max(result["most_requests_per_connection"],
                                                     row.get("connection_requests", 0))
        if "msec" in row and "request_time" in row:
            span = in_flight_span(row["msec"], row["request_time"], rtt_ms)
            spans[host].append(span)
            connections[host, row.get("connection")].append(span)
    result["connections"] = len({connection for _, connection in connections})
    joined = defaultdict(list)
    for (host, _), held in connections.items():
        joined[host].append((min(start for start, _ in held), max(end for _, end in held)))
    result["peak_in_flight"] = {host: most_at_once(held) for host, held in sorted(spans.items())}
    result["peak_connections"] = {host: most_at_once(held) for host, held in sorted(joined.items())}
    result["in_flight_floor_ms"] = SLACK_MS if rtt_ms <= SLACK_MS else 0
    result["hosts"], result["protocols"] = dict(result["hosts"]), dict(result["protocols"])
    return result


def in_flight_span(msec, request_time, rtt_ms):
    """when a request was open, in whole ms: from its arrival until nginx logged it, and for at least a round
    trip. a client cannot send its next request on a slot before the last answer reaches it. both ends are
    less the log's slack, so back-to-back requests never seem to overlap."""
    end = round(msec * 1000)
    start = end - round(request_time * 1000)
    return start, max(end, start + rtt_ms) - SLACK_MS


def most_at_once(spans):
    """the most spans open at one moment; one that ends as another starts does not overlap it."""
    events = sorted([(start, 1) for start, end in spans if end > start] + [(end, -1) for start, end in spans if end > start])
    most = now = 0
    for _, step in events:
        now += step
        most = max(most, now)
    return most


def free_bytes(path):
    stat = os.statvfs(path)
    return stat.f_bavail * stat.f_frsize


def settled_free_bytes(path, attempts=50):
    """free space once the filesystem has finished freeing what the last run removed. the filesystem and then
    the disk under its image are written out first, so no fsync a run times waits on either."""
    lab.flush(path, *lab.filesystems())
    last = free_bytes(path)
    for _ in range(attempts):
        time.sleep(0.05)
        now = free_bytes(path)
        if now == last:
            return now
        last = now
    return last


def repo_head():
    """the commit the repository is at, asking windows git under wsl too; unavailable when neither
    answers."""
    repo = Path(__file__).resolve().parent.parent
    for argv in (["git", "-C", str(repo), "rev-parse", "HEAD"],
                 ["git.exe", "-C", subprocess.check_output(["wslpath", "-w", str(repo)], text=True).strip(),
                  "rev-parse", "HEAD"] if shutil.which("wslpath") else []):
        if not argv:
            continue
        try:
            return subprocess.check_output(argv, stderr=subprocess.DEVNULL, text=True).strip()
        except (OSError, subprocess.CalledProcessError):
            pass
    return "unavailable"


# rpm's names for the packages debian names otherwise
RPM_NAMES = {"iproute2": "iproute"}


def native_versions(packages=("nginx", "aria2", "curl", "git-annex", "git", "iproute2",
                              "python3", "xfsprogs", "e2fsprogs", "unzip", "openssl", "time", "rsync", "coreutils", "ethtool")):
    """each package with its installed version or not installed, from dpkg, or from rpm on a system without
    dpkg; a note when neither can answer."""
    try:
        result = subprocess.run(["dpkg-query", "-W", "-f=${Package}\t${db:Status-Status}\t${Version}\n",
                                 *packages], capture_output=True, text=True)
    except FileNotFoundError:
        return rpm_versions(packages)
    except OSError as error:
        return [f"native package inventory unavailable: {error}"]
    if result.returncode not in (0, 1):
        return [f"native package inventory unavailable: {result.stderr.strip()}"]
    installed = {}
    for line in result.stdout.splitlines():
        name, status, version = line.split("\t", 2)
        if status == "installed":
            installed[name] = version
    return [f"{name}\t{installed.get(name, 'not installed')}" for name in packages]


def rpm_versions(packages):
    """native_versions from rpm, which lists a missing package as a line of its own and counts them in its exit."""
    names = [RPM_NAMES.get(name, name) for name in packages]
    try:
        result = subprocess.run(["rpm", "-q", "--qf", "%{NAME}\t%{VERSION}-%{RELEASE}\n", *names],
                                capture_output=True, text=True)
    except OSError as error:
        return [f"native package inventory unavailable: {error}"]
    if result.returncode and not result.stdout:
        return [f"native package inventory unavailable: {result.stderr.strip()}"]
    installed = dict(line.split("\t", 1) for line in result.stdout.splitlines() if "\t" in line)
    return [f"{name}\t{installed.get(rpm, 'not installed')}" for name, rpm in zip(packages, names)]


def python_packages():
    """name==version for every package in the lab's python env, or a note why there is none."""
    try:
        return subprocess.check_output(
            [str(lab.VENV / "bin" / "python"), "-c",
             "import importlib.metadata as m\n"
             "print('\\n'.join(sorted(f'{d.name}=={d.version}' for d in m.distributions())))"],
            env=lab.environment(), text=True).splitlines()
    except FileNotFoundError:
        return ["no python env"]
    except (OSError, subprocess.CalledProcessError) as error:
        return [f"python env unavailable: {error}"]


def binary_identity(path):
    """the executable's sha256 and size, not its path; RuntimeError if it changes while it is hashed."""
    path = Path(path).resolve(strict=True)
    before = path.stat()
    digest = fixtures.sha256(path)
    after = path.stat()
    if (before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns) != (
            after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns):
        raise RuntimeError(f"measured executable changed while recording its identity: {path}")
    return dict(sha256=digest, size=after.st_size)


def redact_disks(found):
    """what lab.disks found, reduced to the lab root's kind and, per mounted image, its kind and
    whether the image sits on the root's disk; no device, model or transport."""
    def kind(record):
        return None if "rotational" not in record else not record["rotational"]

    root = found["root"]
    result = dict(root=dict(solid_state=kind(root)))
    for name, record in found.items():
        if name == "root":
            continue
        backing = record.get("backing")
        result[name] = dict(solid_state=kind(backing or record))
        if backing:
            result[name]["image_on_root_disk"] = (backing.get("disk") or backing.get("device")) == (root.get("disk") or root.get("device"))
    return result


def metadata(args, adapters):
    """the whole run's record: the measured conditions, filesystems, versions of every tool and package,
    the fetchloom build and the run settings. it names no hardware, kernel or device."""
    layout = json.loads((lab.ROOT / "owned.json").read_text())
    release = platform.freedesktop_os_release()
    return dict(schema_version=1, kind="lab", date=datetime.now(timezone.utc).isoformat(),
                machine=dict(architecture=platform.machine()),
                distro={key: release[key] for key in ("NAME", "VERSION_ID") if key in release},
                lab_layout={key: found for key, found in layout.items() if key != "offloads"},
                # what `ethtool -k` showed at both ends of the veth as this run started
                offloads=getattr(args, "offloads", None),
                backing_filesystem=subprocess.check_output(["findmnt", "-n", "-T", str(lab.ROOT),
                                                            "-o", "FSTYPE,OPTIONS"], text=True).strip(),
                filesystems={filesystem: subprocess.check_output(["findmnt", "-n", "-o", "FSTYPE,OPTIONS", str(lab.ROOT / "fs" / filesystem)], text=True).strip()
                             for filesystem in args.fs},
                disks=redact_disks(lab.disks(args.fs)),
                tool_versions={name: tool.version() for name, tool in adapters.items()},
                repo_head=repo_head(),
                fetchloom_binary=binary_identity(args.fetchloom) if any(
                    name == "fetchloom" or name.startswith("fetchloom+") for name in adapters) else None,
                seed=args.seed, quick=args.quick, profiles=args.profiles, network_profiles=lab.network_profiles(),
                budget=tools.BUDGET, comparators=getattr(args, "comparators", {}),
                commands={}, orders=[], cases=[],
                native_packages=native_versions(),
                lock_sha256=hashlib.sha256(Path(__file__).with_name("uv.lock").read_bytes()).hexdigest(),
                installed_packages=python_packages())


def write_metadata(path, value):
    """replaces the file whole, syncing it and its folder, so a crash leaves one whole file or the other; it never
    names the machine."""
    pending = path.with_suffix(path.suffix + ".new")
    try:
        # unescaped, so a name with an accent is matched as written
        text = private.scrub(json.dumps(value, indent=2, allow_nan=False, ensure_ascii=False))
        with pending.open("w", encoding="utf-8") as output:
            output.write(text + "\n")
            output.flush()
            os.fsync(output.fileno())
        pending.replace(path)
        folder = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(folder)
        finally:
            os.close(folder)
    finally:
        pending.unlink(missing_ok=True)


def append(path, row):
    """adds a row as one json line and syncs it, so a crash keeps every finished run; it never names the machine."""
    with path.open("a", encoding="utf-8") as f:
        f.write(private.scrub(json.dumps(row, ensure_ascii=False)) + "\n")
        f.flush()
        os.fsync(f.fileno())


def exact_command(argv, workdir):
    """argv with the scripts and lists it reads, so a row records exactly what ran."""
    result = {"argv": [str(x) for x in argv]}
    for name in ("command.sh", "retrieve.py", "registry.json", "aria2.txt", "SHA256SUMS"):
        path = workdir / name
        if path.exists():
            result[name] = path.read_text()
    return result


def one_run(tool, case, workdir, out, number, warmup, timeout, *, cpus=None, run_id=None):
    """one measured run of a tool on a case, from cold caches unless the scenario is warm; appends
    the row to runs.jsonl and returns it. its log is named by a run id of one length for every arm,
    as every path a run touches is, so no arm's names cost more lookups."""
    run_id = run_id or uuid.uuid4().hex[:6]
    begun = time.monotonic()
    row = dict(kind="lab", tool=tool.name, scenario=case["id"], profile=case["profile"],
               filesystem=workdir.parent.name, round=number, warmup=warmup, quick=case["quick"],
               count=case["count"], file_size=case["size"], status="failed", run_id=run_id, log=f"{run_id}.log")
    log = out / row["log"]
    tree = None
    try:
        tools.reset(workdir)
        cold = case["id"] not in fixtures.WARM
        tool.prepare(case, workdir)
        argv = tool.command(case, workdir)
        row["command"] = exact_command(argv, workdir)
        row["command"]["cwd"] = str(tool.cwd(workdir))
        row["environment"] = {key: value for key, value in tool.env(workdir).items()
                              if key.startswith("FETCHLOOM_") or key in (
                                  "HOME", "XDG_CACHE_HOME", "POOCH_CACHE", "TMPDIR", *lab.TRUST_SETTINGS, "PYTHONDONTWRITEBYTECODE", "DVC_NO_ANALYTICS", "DVC_SITE_CACHE_DIR", "GIT_CONFIG_NOSYSTEM", "GIT_CONFIG_GLOBAL")}
        if cold and case["id"] in fixtures.CHECKED:
            # a check reads this machine's disk alone, so no server file is read back in
            lab.drop_caches(())
        elif cold:
            server_files = list(Path(case["server_dir"]).rglob("*"))
            server_files += list((lab.ROOT / "www" / "dvc" / case["key"]).rglob("*"))
            lab.drop_caches(path for path in server_files if path.is_file())
        if case["id"] == "s10":
            # each run starts on the whole profile, whatever an earlier drop left behind
            lab.profile(case["profile"])
        lab.forget_connections()
        access = lab.ROOT / "access.jsonl"
        access.write_text("")
        before = settled_free_bytes(workdir)
        row["free_before_bytes"] = before
        if case["id"] in fixtures.SHARED:
            row["push"] = push(tool, case, workdir, log, timeout, cpus, before)
            before = settled_free_bytes(workdir)
            row["free_before_get_bytes"] = before
        # one cgroup holds the run's every process, both attempts of a resume included
        tree = lab.Tree(uuid.uuid4().hex)
        if case["id"] in fixtures.RESUMED:
            stop = stop_first_attempt(case, tool, workdir)
            first = tool.timed(measure(argv, tool.cwd(workdir), tool.env(workdir), log, timeout, cpus=cpus, tree=tree, **stop), workdir)
            row["first_attempt"] = first
            if "kill_when" in stop:
                row["received_at_kill_bytes"] = stop["kill_when"].seen
                row["first_attempt_file_bytes"] = served_so_far(access, served_paths(tool, case), case["profile"])
                row["resume_state"] = tool.resume_state(case, workdir)
            argv = tool.command(case, workdir)
            row["resume_command"] = exact_command(argv, workdir)
            row["resume_command"]["cwd"] = str(tool.cwd(workdir))
        drop = lab.LinkDrop(case["profile"], *LINK_DROP) if case["id"] == "s10" else None
        row.update(tool.timed(measure(argv, tool.cwd(workdir), tool.env(workdir), log, timeout, cpus=cpus, during=drop,
                                      anchor=tool.anchor(workdir) if drop is not None else None, tree=tree), workdir))
        if drop is not None:
            row["link_drop"] = drop.record
        if case["id"] in fixtures.RESUMED:
            row["user_seconds"] += first["user_seconds"]
            row["sys_seconds"] += first["sys_seconds"]
            for peak in ("maxrss_bytes", "memory_bytes"):
                # a killed first attempt has no GNU time report, so its largest process is unknown
                known = [value for value in (row.get(peak), first.get(peak)) if value is not None]
                row[peak] = max(known) if known else None
        lab.flush(workdir)
        # written back by the flush, the run's dirty pages are still its cgroup's
        row["written_bytes"] = tree.written(os.stat(workdir).st_dev)
        row["free_after_bytes"] = free_bytes(workdir)
        row["disk_bytes"] = before - row["free_after_bytes"]
        time.sleep(0.05)
        row.update(parse_access(access.read_text().splitlines(), served_paths(tool, case), lab.PROFILES[case["profile"]]["delay_ms"]))
        # flagged rather than failed: the budget is shown, not asserted
        row["over_budget"] = max(row["peak_in_flight"].values(), default=0) > tools.BUDGET
        row["checks"] = verify(tool.outputs(case, workdir))
        if tool.name.startswith(tools.Fetchloom.name):
            row["placement"] = placement(workdir / "project")
        if case.get("base") in fixtures.REDIRECTED and case["id"] not in fixtures.WARM:
            unseen = [host for host in (lab.HOST, lab.STORE) if not row["hosts"].get(host)]
            if unseen:
                row["checks"].append(f"the server log shows no request to {' or '.join(unseen)}")
        if case["id"] in fixtures.REFETCHED:
            # what the application asked for again, not the wire: nginx never sees a retransmitted packet
            row["dataset_bytes"] = sum(item["size"] for item in case["files"])
            row["body_bytes_ratio"] = row["file_bytes_served"] / row["dataset_bytes"]
        if case["id"] == "s7" and not first["interruption_sent"]:
            row["checks"].append("first attempt ended before the prescribed interruption")
        if case["id"] == "s14":
            row["checks"] += hard_kill_problems(first, row["first_attempt_file_bytes"])
        if case["id"] in fixtures.SHARED:
            if row["push"]["exit_code"] != 0 or row["push"]["timeout"]:
                row["checks"].append(f"the push failed with exit {row['push']['exit_code']}")
            if row["requests"]:
                row["checks"].append(f"the push and the get asked the lab server {row['requests']} times, not the shared folder")
        if case["id"] in fixtures.CHECKED and row["requests"]:
            row["checks"].append(f"the check asked the lab server {row['requests']} times, not this machine's disk")
        if drop is not None:
            row["checks"] += dropped(drop.record, row.get("process", row)["wall_seconds"])
        if row["exit_code"] == 0 and not row["timeout"] and not row["checks"]:
            row["status"] = "passed"
    except Exception as error:
        row["error"] = f"{type(error).__name__}: {error}"
    finally:
        if tree is not None:
            tree.close()
        if (workdir / "prepare.log").exists():
            shutil.copyfile(workdir / "prepare.log", out / f"{run_id}-prepare.log")
    # what the run cost the whole run, its untimed work included, for projecting the whole run's hours
    row["run_seconds"] = time.monotonic() - begun
    append(out / "runs.jsonl", row)
    return row


def served_paths(tool, case):
    """the paths the server serves the case's file bodies at, which differ for DVC: it stores them by MD5, not by name."""
    paths = {fixtures.served(item["url"]) for item in case["files"] + case.get("previous", [])}
    if tool.name == "dvc":
        for path in (lab.ROOT / "www" / "dvc" / case["key"]).rglob("*"):
            if path.is_file() and not path.name.endswith(".dir"):
                paths.add("/" + str(path.relative_to(lab.ROOT / "www")))
    return paths


def served_so_far(access, paths, profile, polls=20):
    """the file-body bytes the server's log shows so far, waiting a little for nginx to log a request the client
    just cut off, which it does only once the connection is gone."""
    for _ in range(polls):
        served = parse_access(access.read_text().splitlines(), paths, lab.PROFILES[profile]["delay_ms"])["file_bytes_served"]
        if served:
            break
        time.sleep(0.1)
    return served


def hard_kill_problems(first, file_bytes):
    """why a first attempt of s14 does not count as a kill: no kill sent, a wait status that is not SIGKILL's, or a
    server log with no file body served to it; empty when it was killed part way."""
    if first["killed_after_seconds"] is None:
        return ["first attempt ended before enough of the file had arrived to kill it"]
    problems = []
    if not first["killed_by_sigkill"]:
        problems.append(f"first attempt did not end by SIGKILL, its exit was {first['exit_code']}")
    if not file_bytes:
        problems.append("the server log shows no file bytes served to the first attempt")
    return problems


def stop_first_attempt(case, tool, workdir):
    """the settings of the first attempt of a resume case: s7 gets ctrl-c 10 seconds after the tool's own
    work begins, s14 gets SIGKILL once part of its file has arrived."""
    if case["id"] == "s7":
        return dict(interrupt_after=10, anchor=tool.anchor(workdir))
    return dict(kill_when=lab.Arrival(case["size"] * KILL_SHARE))


def push(tool, case, workdir, log, timeout, cpus, before):
    """the first teammate's timed push to the shared folder, in a cgroup of its own, with what it wrote
    and the disk it took; then, outside the clock, the second teammate's project and empty caches,
    and a cold page cache for their get."""
    argv = tool.push(case, workdir)
    command = dict(exact_command(argv, workdir), cwd=str(tool.cwd(workdir)))
    tree = lab.Tree(uuid.uuid4().hex)
    try:
        result = tool.timed(measure(argv, tool.cwd(workdir), tool.env(workdir), log, timeout, cpus=cpus, tree=tree), workdir)
        lab.flush(workdir)
        result["written_bytes"] = tree.written(os.stat(workdir).st_dev)
    finally:
        tree.close()
    result.update(disk_bytes=before - free_bytes(workdir), command=command)
    tool.receive(case, workdir)
    lab.drop_caches(())
    return result


def dropped(record, ended):
    """what is wrong with a link drop that ended `ended` seconds into its run: one that failed, or one
    the download did not outlast; empty when the run went on after the link came back."""
    if record["error"]:
        return [f"the link drop failed: {record['error']}"]
    if record["dropped_at"] is None or ended < record["dropped_at"]:
        return ["the download ended before the link dropped"]
    if record["restored_at"] is None or ended < record["restored_at"]:
        return ["the download ended before the link came back"]
    return []


def csv_choices(value, allowed):
    """distinct comma-separated values from allowed, for argparse."""
    values = value.split(",")
    if not values or any(x not in allowed for x in values) or len(set(values)) != len(values):
        raise argparse.ArgumentTypeError(f"choose distinct comma-separated values from {','.join(allowed)}")
    return values


def case_rng(seed, filesystem, case):
    """the source of one case's tool orders, fixed by the seed, filesystem and case."""
    return random.Random(f"{seed}/{filesystem}/{case['profile']}/{case['id']}")


def comparators_choice(value):
    """a json file of the comparators each headline case froze from its pilot, the output of `render.py
    --comparators`. it maps filesystem/profile/scenario to a list of distinct tools other than fetchloom,
    or to one such tool's name. every value is returned as a list."""
    try:
        chosen = json.loads(Path(value).read_text())
    except (OSError, ValueError) as error:
        raise argparse.ArgumentTypeError(f"cannot read the frozen comparators: {error}") from None
    names = {cls.name for cls in tools.CLASSES} - {tools.Fetchloom.name}
    if isinstance(chosen, dict):
        chosen = {case: [tools_] if isinstance(tools_, str) else tools_ for case, tools_ in chosen.items()}
    if not isinstance(chosen, dict) or not all(
            isinstance(case, str) and isinstance(frozen, list) and frozen and len(set(frozen)) == len(frozen)
            and all(isinstance(tool, str) and tool in names for tool in frozen) and len(case.split("/")) == 3
            and case.split("/")[0] in ("ext4", "xfs") and case.split("/")[1] in lab.PROFILES
            and case.split("/")[2] in fixtures.ALL_SCENARIOS for case, frozen in chosen.items()):
        raise argparse.ArgumentTypeError("frozen comparators map fs/profile/scenario to other tools' names")
    return chosen


def scale_choice(value):
    """a factor that shrinks sizes: a finite number above 0 and at most 1."""
    try:
        scale = float(value)
    except ValueError:
        scale = math.nan
    if not 0 < scale <= 1:
        raise argparse.ArgumentTypeError("a scale is a number above 0 and at most 1")
    return scale


def variant_choice(value):
    try:
        return tools.variant(value)
    except ValueError as error:
        raise argparse.ArgumentTypeError(str(error)) from None


def arguments():
    """the command line of a lab run."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fetchloom", required=True, type=Path)
    parser.add_argument("--profiles", type=lambda x: csv_choices(x, lab.PROFILES), default=list(lab.PROFILES))
    parser.add_argument("--scenarios", type=lambda x: csv_choices(x, fixtures.ALL_SCENARIOS),
                        help="the scenarios to run; without it ext4 runs every scenario and xfs only the second project")
    parser.add_argument("--fs", type=lambda x: csv_choices(x, ("ext4", "xfs")), default=["ext4", "xfs"])
    parser.add_argument("--rounds", type=int)
    parser.add_argument("--headline-rounds", type=int, choices=(HEADLINE_ROUNDS, LONGER_ROUNDS), default=HEADLINE_ROUNDS,
                        help="the rounds fetchloom, its control and each frozen comparator run in a headline case, "
                             "as project.py decided once from the pilot; never changed after a result exists")
    parser.add_argument("--quick", action="store_true")
    parser.add_argument("--poor-scale", type=scale_choice, default=1,
                        help="shrink the poor link's sizes by this factor, as project.py decides from the pilot")
    parser.add_argument("--no-warmup", action="store_true",
                        help="skip the warmup round, as the pilot's one round of every case and tool does")
    parser.add_argument("--seed", type=int, default=1729)
    parser.add_argument("--out", type=Path, default=lab.ROOT / "results" / "lab")
    parser.add_argument("--only-tools", type=lambda x: csv_choices(x, tuple(t.name for t in tools.CLASSES)))
    parser.add_argument("--variant", action="append", default=[], type=variant_choice,
                        help="label:FETCHLOOM_X=1,... runs fetchloom again with these settings, "
                             "shuffled into the same rounds; repeatable")
    parser.add_argument("--timeout", type=seconds_choice, default=1200)
    parser.add_argument("--cpus", type=lab.cpu_choice, default=os.environ.get("FL_BENCH_CPUS", ""),
                        help="CPU list inherited by measured commands, and nginx without --server-cpus; defaults to available CPUs")
    parser.add_argument("--server-cpus", type=lab.cpu_choice,
                        help="CPU list for the lab server's nginx, apart from the measured commands' --cpus")
    parser.add_argument("--comparators", type=comparators_choice, default={},
                        help="the comparators each headline case froze from the pilot, from render.py --comparators")
    parser.add_argument("--control", action="store_true",
                        help="run fetchloom again in each headline case, as the control arm that measures this machine's noise")
    return parser


def cases_on(args, filesystem, cases):
    """the cases a filesystem measures: all of them when the run names its scenarios, and otherwise the documented
    matrix, every scenario on ext4 and on xfs the second project alone."""
    if getattr(args, "scenarios_named", True) or filesystem == "ext4":
        return cases
    return [case for case in cases if case["id"] in fixtures.XFS_SCENARIOS]


def whole_run(parser, args):
    """the lab lock, the tool adapters and the cases a whole run measures; exits through the parser,
    before the server is pinned, when the run cannot be measured as asked."""
    if (args.rounds is not None and args.rounds < 1) or args.timeout <= 0:
        parser.error("rounds and timeout must be positive")
    if not args.out.resolve().is_relative_to(lab.ROOT):
        parser.error(f"write results under {lab.ROOT}; copy them out after measurement")
    if not (lab.ROOT / "owned.json").exists():
        parser.error("run lab.py setup first")
    variants = args.variant + ([tools.CONTROL] if args.control else [])
    if len({label for label, _ in variants}) != len(variants):
        parser.error("each variant needs its own label, and control is the control arm's")
    lock = lab.exclusive()
    args.fetchloom = args.fetchloom.resolve()
    adapters = tools.available(args.fetchloom, variants, args.only_tools)
    args.scenarios_named = args.scenarios is not None
    cases = [case for case in fixtures.case_specs(args.profiles, args.scenarios or fixtures.ALL_SCENARIOS, args.quick, args.poor_scale)
             if any(tool.supports(case) for tool in adapters.values())]
    if not cases:
        parser.error("no cases match these scenario/profile combinations")
    for filesystem in args.fs:
        for case in cases_on(args, filesystem, cases):
            for tool in args.comparators.get(f"{filesystem}/{case['profile']}/{case['id']}", []):
                if not fixtures.may_rival(tool):
                    parser.error(f"{tool}, frozen for {filesystem}/{case['profile']}/{case['id']}, only describes it and is never a rival")
                if tool not in adapters or not adapters[tool].supports(case):
                    parser.error(f"{tool}, a comparator frozen for {filesystem}/{case['profile']}/{case['id']}, is not measured in it")
    if (args.out / "runs.jsonl").exists():
        parser.error("output already contains runs; use a new directory")
    args.out.mkdir(parents=True, exist_ok=True)
    for filesystem in args.fs:
        if not os.path.ismount(lab.ROOT / "fs" / filesystem):
            parser.error(f"{filesystem} is not mounted")
    if args.server_cpus and set(args.server_cpus) & set(args.cpus):
        parser.error("the server's CPUs must be apart from the measured commands' --cpus")
    try:
        lab.trees()
    except RuntimeError as error:
        parser.error(str(error))
    # an older lab, or one changed since setup, may still segment: read the veth's state now, not setup's
    try:
        args.offloads = lab.live_offloads()
    except (RuntimeError, OSError, subprocess.CalledProcessError) as error:
        parser.error(f"{error}; run lab.py teardown, then setup again")
    return lock, adapters, cases


CONTROL = f"{tools.Fetchloom.name}+{tools.CONTROL[0]}"


def eligible(adapters, filesystem, case):
    """the adapters that measure a case: each tool that supports it, the control arm in a headline
    case alone."""
    headline = (filesystem, case["profile"], case["id"]) in fixtures.HEADLINE
    return {name: tool for name, tool in adapters.items() if tool.supports(case) and (headline or name != CONTROL)}


def rounds_of(args, filesystem, case, names):
    """each arm's measured rounds in a case, warmup aside. a smoke run gives each arm one, and `--rounds`
    gives every arm that many. otherwise each arm gets ROUNDS, and fetchloom, its control and the
    comparator frozen for a headline case run on to HEADLINE_ROUNDS."""
    if args.quick or args.rounds:
        return {name: 1 if args.quick else args.rounds for name in names}
    key = f"{filesystem}/{case['profile']}/{case['id']}"
    longer = (tools.Fetchloom.name, CONTROL, *args.comparators.get(key, [])) if tuple(key.split("/")) in fixtures.HEADLINE else ()
    return {name: getattr(args, "headline_rounds", HEADLINE_ROUNDS) if name in longer else ROUNDS for name in names}


def estimate(args, adapters, cases):
    """seconds of timed work plus warmups, for planning: a minute a run, 3 s a smoke run, and 30 s an
    s7 run, smoke or not."""
    total = 0
    for filesystem in args.fs:
        for case in cases_on(args, filesystem, cases):
            runs = sum(rounds + (not args.no_warmup) for rounds in rounds_of(args, filesystem, case, eligible(adapters, filesystem, case)).values())
            total += runs * (30 if case["id"] == "s7" else 3 if args.quick else 60)
    return total


def measure_case(args, filesystem, specification, adapters, meta):
    """builds and prepares one case outside the clock, then runs each tool that supports it once a
    round, warmup first, in a seeded shuffled order; returns how many runs failed."""
    meta_path = args.out / "meta.json"
    begun = time.monotonic()
    lab.profile("lan")
    case = fixtures.build(specification, args.seed)
    measured = eligible(adapters, filesystem, case)
    print(f"preparing {filesystem}/{case['profile']}/{case['id']}", flush=True)
    preparation_errors = {}
    for name in measured:
        try:
            case = fixtures.prepare_native(case, args.fetchloom, [measured[name].prepared_as])
        except Exception as error:
            preparation_errors[name] = f"native preparation failed: {error}"
    # the plan is on record before the first run, so a run cut short shows it
    arms = rounds_of(args, filesystem, case, measured)
    rounds = arms.get(tools.Fetchloom.name, max(arms.values(), default=0))
    meta["cases"].append(dict(filesystem=filesystem, **case, rounds=rounds, arm_rounds=arms, warmup=not args.no_warmup,
                              prepared_seconds=time.monotonic() - begun))
    lab.profile(case["profile"])
    # each case draws its own orders, so a whole run split into chunks shuffles as one run would,
    # rather than every chunk replaying the same sequence
    rng = case_rng(args.seed, filesystem, case)
    failures = 0
    for number in range(1 if args.no_warmup else 0, max(arms.values(), default=0) + 1):
        order = [name for name in measured if number <= arms[name]]
        rng.shuffle(order)
        meta["orders"].append(dict(filesystem=filesystem, profile=case["profile"], scenario=case["id"], round=number, tools=order))
        write_metadata(meta_path, meta)
        for name in order:
            workdir = lab.ROOT / "fs" / filesystem / "work"
            if name in preparation_errors:
                row = dict(kind="lab", filesystem=filesystem, profile=case["profile"], scenario=case["id"],
                           tool=name, round=number, warmup=number == 0, quick=args.quick,
                           count=case["count"], file_size=case["size"], status="failed",
                           error=preparation_errors[name])
                append(args.out / "runs.jsonl", row)
            else:
                meta["runs"] = meta.get("runs", 0) + 1
                row = one_run(measured[name], case, workdir, args.out, number, number == 0, args.timeout, cpus=args.cpus,
                              run_id=f"{meta['runs']:06}")
            meta["commands"][f"{filesystem}/{case['profile']}/{case['id']}/{name}"] = row.get("command")
            failures += row["status"] != "passed"
            wall = f"{row['wall_seconds']:.3f}s" if "wall_seconds" in row else row.get("error", "no timing")
            print(f"{filesystem}/{case['profile']}/{case['id']} round {number}/{arms[name]} {name}: {row['status']} {wall}", flush=True)
            if workdir.exists():
                shutil.rmtree(workdir)
    return failures


def main():
    parser = arguments()
    args = parser.parse_args()
    lab.require_root()
    # the lock comes first and goes last, so a runner the lock refuses never cleans up the other's link or work
    lock, adapters, cases = whole_run(parser, args)
    with lock, lab.guarded([lab.ROOT / "fs" / filesystem / "work" for filesystem in args.fs]), private.sealed(args.out):
        lab.private_hosts()
        server_cpus = lab.pin_server(args.server_cpus or args.cpus)
        meta = metadata(args, adapters)
        meta.update(cpu_affinity=list(args.cpus), nginx_cpu_affinity=server_cpus, headline_rounds=args.headline_rounds, pinned=set(args.cpus) < os.sched_getaffinity(0))
        meta["estimated_seconds"] = estimate(args, adapters, cases)
        print(f"estimated timed work plus warmups: {meta['estimated_seconds'] / 3600:.1f} hours; preparation is additional", flush=True)
        failures = sum(measure_case(args, filesystem, specification, adapters, meta) for filesystem in args.fs
                       for specification in cases_on(args, filesystem, cases))
        write_metadata(args.out / "meta.json", meta)
        print(f"recorded {failures} failed runs (including warmups); results: {args.out}")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
