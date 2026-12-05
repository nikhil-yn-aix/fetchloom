"""untimed offline checks: what each tool restores once the network is gone, recorded as pass or fail."""
import argparse
from pathlib import Path
import os
import shutil
import subprocess
from types import SimpleNamespace
import uuid

import fixtures
import lab
import private
import run
import tools

# how long one restore may take
TIMEOUT = 600
# the six tools of the design's table, in its order
CLIENTS = ("fetchloom", "curl", "aria2c", "pooch", "dvc", "datalad")
# each check, the scenario whose files it works on and the tools that take part
WARM, MIRROR, PIN = "warm cache restore", "folder mirror restore", "missing pin"
CHECKS = ((WARM, "s5", CLIENTS), (MIRROR, "s11", ("fetchloom",)), (PIN, "s6", ("fetchloom",)))
# the lab server, which answers outside the blocked network and, by the names in its hosts file, is found but not
# reached inside it, and a public site whose name only a resolver could give
LAB_URL, PUBLIC_URL = f"https://{lab.HOST}/health", "https://example.org/"
# curl's exit codes for a name that could not be resolved and for a server that could not be reached
CURL_NO_RESOLVER, CURL_NO_CONNECTION = 6, 7
# what getent exits with when a lookup finds nothing
GETENT_NOT_FOUND = 2
# the exit code of a command that needs data it cannot fetch offline, and what fetchloom says of a dataset
# data.lock does not pin
OFFLINE_EXIT = 20
UNPINNED = "needs a new entry in data.lock"


def execute(argv, tool, workdir, log, offline=True):
    """runs argv in the tool's project and environment, with no network unless offline is false: its exit
    code, None when it timed out, and everything it printed."""
    command = lab.without_network(argv) if offline else argv
    with log.open("ab") as output:
        try:
            lab.run_group(command, cwd=tool.cwd(workdir), env=tool.env(workdir), stdout=output,
                          stderr=subprocess.STDOUT, timeout=TIMEOUT)
            code = 0
        except subprocess.CalledProcessError as error:
            code = error.returncode
        except subprocess.TimeoutExpired:
            code = None
    return code, log.read_text(errors="replace")


def block_problems(probe=subprocess.run):
    """what the blocked network fails to prove, one phrase each; empty when it is shut for real. entering the
    namespace is checked on its own, as is name resolution, apart from any connection: the namespace must hold
    loopback alone, a public name must fail at the resolver, and the lab server, found by the hosts file, must fail at
    the connection, while curl does reach it outside the namespace."""
    def run(argv, offline=True):
        # the lab's environment, so curl trusts the lab's CA on a machine whose shell knows nothing of it
        return probe(lab.without_network(argv) if offline else argv, capture_output=True, text=True, env=lab.environment())

    def curl(url, offline=True):
        return run(["curl", "-q", "-sS", "-m", "5", "-o", os.devnull, url], offline).returncode

    problems = []
    entered = run(["ip", "-o", "link", "show"])
    devices = {line.split(":")[1].strip() for line in entered.stdout.splitlines()}
    if entered.returncode != 0:
        problems.append(f"a command could not enter the offline namespaces: {entered.stderr.strip()}")
    elif devices != {"lo"}:
        problems.append(f"the offline namespace holds {', '.join(sorted(devices))}, not loopback alone")
    if run(["getent", "hosts", "example.org"]).returncode != GETENT_NOT_FOUND:
        problems.append("a public name was not refused by the resolver")
    if curl(PUBLIC_URL) != CURL_NO_RESOLVER:
        problems.append("curl did not fail at the resolver for a public name")
    if curl(LAB_URL) != CURL_NO_CONNECTION:
        problems.append("curl did not fail at the connection for the lab server inside the namespace")
    if curl(LAB_URL, offline=False) != 0:
        problems.append("the lab server does not answer outside the namespace")
    return problems


def judged(code, text, expected, failures=()):
    """the result of a restore: passed when it exited as expected and every file is right, else failed with why."""
    reasons = [f"exit {code}, not {expected}" if code != expected else None, *failures]
    reasons = [reason for reason in reasons if reason]
    return dict(status="failed" if reasons else "passed", exit_code=code, reasons=reasons, output=text[-2000:])


def warm_restore(tool, case, workdir, log):
    """a second project restored from the cache the first one's run left, with the network gone."""
    tools.reset(workdir)
    argv = tool.offline(case, workdir)
    if argv is None:
        return dict(status="unsupported", reasons=["keeps no cache to restore from"])
    tool.prepare(case, workdir)
    code, text = execute(argv, tool, workdir, log)
    return dict(judged(code, text, 0, run.verify(tool.outputs(case, workdir))), command=[str(x) for x in argv])


def mirror_restore(tool, case, workdir, log):
    """a teammate's cold sync from the folder the first teammate pushed to, with the network gone."""
    tools.reset(workdir)
    tool.prepare(case, workdir)
    pushed, text = execute(tool.push(case, workdir), tool, workdir, log, offline=False)
    if pushed != 0:
        return dict(status="failed", exit_code=pushed, reasons=[f"the push failed with exit {pushed}"], output=text[-2000:])
    tool.receive(case, workdir)
    argv = tool.command(case, workdir)
    code, text = execute(argv, tool, workdir, log)
    return dict(judged(code, text, 0, run.verify(tool.outputs(case, workdir))), command=[str(x) for x in argv])


def missing_pin(tool, case, workdir, log):
    """a sync of a project with a dataset data.lock does not pin, with the network gone: it must fail as offline,
    saying which dataset is unpinned."""
    tools.reset(workdir)
    tool.prepare(case, workdir)
    with (workdir / "project" / "data.toml").open("a") as manifest:
        manifest.write(f'\n[datasets.unpinned]\nref = "{case["files"][0]["url"]}"\n')
    argv = [tool.fetchloom, "--yes", "--offline", "sync"]
    code, text = execute(argv, tool, workdir, log)
    result = judged(code, text, OFFLINE_EXIT, [] if UNPINNED in text else [f"the error does not say it {UNPINNED}"])
    return dict(result, command=argv)


RESTORES = {WARM: warm_restore, MIRROR: mirror_restore, PIN: missing_pin}


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fetchloom", required=True, type=Path)
    parser.add_argument("--only-tools", type=lambda x: run.csv_choices(x, CLIENTS))
    parser.add_argument("--seed", type=int, default=1729)
    parser.add_argument("--out", type=Path, default=lab.ROOT / "results" / "offline")
    return parser


def measure_checks(args, adapters, meta):
    """each check on its tools, one run at a time, each row appended as it ends; returns how many failed."""
    failures = 0
    workdir = lab.ROOT / "fs" / "ext4" / "work"
    for check, scenario, names in CHECKS:
        [specification] = fixtures.case_specs(["lan"], [scenario], True)
        case = fixtures.build(specification, args.seed)
        for name in (name for name in names if name in adapters):
            tool = adapters[name]
            run_id = uuid.uuid4().hex[:6]
            row = dict(kind="capability", tool=name, check=check, scenario=scenario, profile="lan", filesystem="ext4",
                       quick=False, count=case["count"], file_size=case["size"], run_id=run_id, log=f"{run_id}.log")
            try:
                prepared = fixtures.prepare_native(dict(case), args.fetchloom, [tool.prepared_as])
                row.update(RESTORES[check](tool, prepared, workdir, args.out / row["log"]))
            except Exception as error:
                row.update(status="failed", reasons=[f"{type(error).__name__}: {error}"])
            finally:
                shutil.rmtree(workdir, ignore_errors=True)
            run.append(args.out / "runs.jsonl", row)
            failures += row["status"] == "failed"
            meta["commands"][f"{check}/{name}"] = row.get("command")
            print(f"{check} {name}: {row['status']}" + (f", {'; '.join(row['reasons'])}" if row["reasons"] else ""), flush=True)
    return failures


def main():
    parser = arguments()
    args = parser.parse_args()
    lab.require_root()
    if not args.out.resolve().is_relative_to(lab.ROOT):
        parser.error(f"write results under {lab.ROOT}")
    if not (lab.ROOT / "owned.json").exists():
        parser.error("run lab.py setup first")
    with lab.exclusive(), lab.guarded([lab.ROOT / "fs" / "ext4" / "work"]), private.sealed(args.out):
        if (args.out / "runs.jsonl").exists():
            parser.error("output already contains runs")
        args.fetchloom = args.fetchloom.resolve()
        args.out.mkdir(parents=True, exist_ok=True)
        lab.private_hosts()
        lab.profile("lan")
        problems = block_problems()
        if problems:
            parser.error("the offline network is not shut: " + "; ".join(problems))
        adapters = tools.available(args.fetchloom, only=args.only_tools or CLIENTS)
        settings = SimpleNamespace(fs=["ext4"], profiles=["lan"], seed=args.seed, quick=False, fetchloom=args.fetchloom)
        meta = run.metadata(settings, adapters)
        meta.update(kind="capability", blocked_by="unshare --net --mount: loopback alone, the resolver's files and sockets hidden")
        run.write_metadata(args.out / "meta.json", meta)
        failures = measure_checks(args, adapters, meta)
        run.write_metadata(args.out / "meta.json", meta)
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
