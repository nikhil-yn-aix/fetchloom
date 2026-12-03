"""check a CPU island against quiet A/A noise and a disjoint-core compiler load."""
import argparse
import json
import math
import os
from pathlib import Path
import signal
import subprocess
import sys
import time

import ab
import fixtures
import lab

SCENARIOS = ("s3", "s5", "s6")
DEFAULT_CASES = tuple(f"ext4/lan/{scenario}" for scenario in SCENARIOS)
# the variant an a/a run compares with the plain build, as aa_command names it
AA = "fetchloom+aa"


def disjoint(cpus, build_cpus):
    """raises ValueError unless both cpu lists are nonempty and share no cpu."""
    if not cpus or not build_cpus or set(cpus) & set(build_cpus):
        raise ValueError("measurement and build CPU lists must be nonempty and disjoint")


def case_choice(value):
    """a filesystem/profile/scenario case the lab measures, for argparse."""
    parts = value.split("/")
    if len(parts) != 3 or parts[0] not in ("ext4", "xfs") or parts[1] not in lab.PROFILES or parts[2] not in fixtures.ALL_SCENARIOS:
        raise argparse.ArgumentTypeError("case must be filesystem/profile/scenario")
    if not fixtures.case_specs([parts[1]], [parts[2]], False):
        raise argparse.ArgumentTypeError("scenario does not use this network profile")
    return value


def aa_command(binary, output, cpus, rounds, seed, case=None):
    """the run.py command of an a/a run: plain fetchloom against itself under a setting
    nothing reads."""
    filesystem, profile, scenarios = case.split("/") if case else ("ext4", "lan", ",".join(SCENARIOS))
    return [sys.executable, "-B", str(Path(__file__).with_name("run.py")), "--fetchloom", str(binary),
            "--only-tools", "fetchloom", "--profiles", profile, "--scenarios", scenarios,
            "--fs", filesystem, "--rounds", str(rounds), "--seed", str(seed),
            "--variant", "aa:FETCHLOOM_EXP_NONE=1", "--cpus", ",".join(map(str, cpus)), "--out", str(output)]


def build_commands(cargo, target, jobs):
    """the cargo clean and release build whose loop is the compiler load."""
    return ([cargo, "clean", "-p", "fetchloom", "--target-dir", str(target)],
            [cargo, "build", "--locked", "--release", "--jobs", str(jobs), "--target-dir", str(target)])


def write_state(path, value):
    """replaces the state file whole, so a reader never sees half of it."""
    pending = path.with_suffix(path.suffix + ".new")
    pending.write_text(json.dumps(value) + "\n")
    pending.replace(path)


def build_load(args):
    """the compiler load: clean release builds on the build cpus, back to back, until one fails;
    returns its exit code. refuses a target this check did not make."""
    owner = json.loads((args.target / ".fl-bench-island.json").read_text())
    if owner != dict(output=str(args.ready.parent.resolve()), worktree=str(args.worktree.resolve())):
        raise ValueError("compiler target does not belong to this island check")
    with lab.affinity(args.cpus):
        clean, build = build_commands(args.cargo, args.target, args.jobs)
        env = dict(os.environ, CARGO_TARGET_DIR=str(args.target), CARGO_BUILD_JOBS=str(args.jobs))
        iteration = 0
        while True:
            subprocess.run(clean, cwd=args.worktree, env=env, check=True)
            with subprocess.Popen(build, cwd=args.worktree, env=env) as process:
                write_state(args.ready, dict(pid=os.getpid(), compiler_pid=process.pid,
                                             cpu_affinity=sorted(os.sched_getaffinity(0)),
                                             iteration=iteration, command=build))
                code = process.wait()
            if code:
                return code
            iteration += 1


def stop(process, signum=signal.SIGTERM):
    """ends a process's group: signum, SIGKILL if the process outlives 5 s, and SIGKILL for any member
    left."""
    if process is None:
        return
    try:
        os.killpg(process.pid, signum)
    except ProcessLookupError:
        pass
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        os.killpg(process.pid, signal.SIGKILL)
        process.wait()
    lab.end_group(process.pid)


def aa_case(args, output, load=None, case=None):
    """one case's a/a run, failing when it fails or the compiler load ends during it; returns
    its ab.compare results."""
    command = aa_command(args.fetchloom, output, args.cpus, args.rounds, args.seed, case)
    log_path = args.out / f"{output.parent.name}-{output.name}.log"
    with log_path.open("w") as log:
        process = subprocess.Popen(command, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        try:
            while True:
                if load is not None and load.poll() is not None:
                    raise RuntimeError(f"compiler load ended during measurement; exit {load.returncode}")
                try:
                    code = process.wait(timeout=.2)
                    break
                except subprocess.TimeoutExpired:
                    pass
            if load is not None and load.poll() is not None:
                raise RuntimeError(f"compiler load ended during measurement; exit {load.returncode}")
            if code:
                raise RuntimeError(f"benchmark command failed with exit {code}; see {log_path}")
        finally:
            stop(process, signal.SIGINT)
    rows = [json.loads(line) for line in (output / "runs.jsonl").read_text().splitlines() if line.strip()]
    return ab.compare(rows, seed=args.seed)


def aa_runs(args, output, load=None):
    """every chosen case's a/a run, each in its own folder under output."""
    results = []
    for case in args.cases:
        print(f"{output.name}: {case}", flush=True)
        results.extend(aa_case(args, output / case.replace("/", "-"), load, case))
    return results


def noise_reference(noise):
    """each case's a/a result in the noise file, which is `ab.py --json` output of a quiet a/a run."""
    results = noise.get("results") if isinstance(noise, dict) else None
    if not isinstance(results, list):
        raise ValueError("the noise file must be ab.py --json output of a quiet a/a run")
    reference = {r["case"]: r for r in results if r.get("variant") == AA}
    # a file from before ab.py's exact intervals holds bootstrap ones, which undercover and would read as no width
    if any("interval_95_median_ratio" not in r.get("metrics", {}).get("wall", {}) for r in reference.values()):
        raise ValueError("the noise file was written by an older ab.py, with bootstrap intervals; regenerate it from the raw "
                         "rounds of the quiet a/a run with the current ab.py")
    return reference


def compare_noise(quiet, loaded, noise, *, effect=.03, noise_multiple=2, rounds=20, cases=DEFAULT_CASES):
    """each case's quiet and loaded a/a results judged against the noise file; a case passes with
    no reasons against it."""
    reference = noise_reference(noise)
    sides = [{r["case"]: r for r in records if r["variant"] == AA}
                 for records in (quiet, loaded)]
    results = []
    for key in cases:
        if key not in reference:
            raise ValueError(f"the noise file has no a/a result for {key}")
        results.append(judge(key, reference[key]["metrics"]["wall"], [records[key] for records in sides],
                             effect=effect, noise_multiple=noise_multiple, rounds=rounds))
    return results


def judge(key, noise, arms, *, effect, noise_multiple, rounds):
    """one case's verdict: its quiet and loaded a/a results against the wall noise the noise file
    recorded, with every reason it fails and the figures behind them."""
    sigma = noise["log_ratio_robust_sd"]
    if sigma is None or sigma < 0 or not math.isfinite(sigma):
        raise ValueError(f"quiet noise has no usable paired wall spread for {key}")
    limit = max(sigma * noise_multiple, math.log1p(.01))
    reasons = [reason for name, result in zip(("quiet", "loaded"), arms)
               for reason in arm_reasons(name, result, effect=effect, limit=limit, rounds=rounds)]
    before, after = (result["metrics"]["wall"] for result in arms)
    ratio = after["plain_median"] / before["plain_median"] if before["plain_median"] and after["plain_median"] else None
    if ratio is None or abs(ratio - 1) > effect:
        reasons.append("loaded versus quiet-island central wall time changed beyond the chosen band")
    widths = [width(before), width(after)]
    noise_width = width(noise)
    width_limit = max(noise_multiple * max(widths[0] or 0, noise_width or 0), effect / 3)
    if widths[1] is None or widths[1] > width_limit:
        reasons.append("loaded A/A interval width exceeds the quiet/historical limit")
    biases = [bias(before), bias(after)]
    if None in biases or abs(biases[1] - biases[0]) > effect / 3:
        reasons.append("loaded A/A bias shifted by more than one third of the effect margin")
    historical = noise["plain_median"]
    return dict(case=key, passed=not reasons, reasons=reasons,
                quiet_interval_width=widths[0], loaded_interval_width=widths[1],
                noise_interval_width=noise_width, allowed_interval_width=width_limit,
                quiet_aa_bias=biases[0], loaded_aa_bias=biases[1],
                noise_aa_bias=bias(noise),
                noise_log_ratio_robust_sd=sigma, allowed_log_ratio_robust_sd=limit,
                noise_plain_median=historical, quiet_island=before, loaded_island=after,
                loaded_over_quiet_island=ratio,
                loaded_over_noise=after["plain_median"] / historical if historical and after["plain_median"] else None)


def arm_reasons(name, result, *, effect, limit, rounds):
    """why one arm's a/a result fails: failed, unmatched or too few pairs, an interval outside the
    equivalence band, or paired noise past the limit."""
    wall = result["metrics"]["wall"]
    bounds = wall["interval_95_median_ratio"]
    reasons = []
    if (any(result["failed"].values()) or any(result["unmatched"].values())
            or wall["n_log_pairs"] < rounds or wall["missing_metric_pairs"] or wall["nonpositive_pairs"]):
        reasons.append(f"{name}: failed, missing or insufficient paired observations")
    if bounds is None or not 1 - effect <= bounds[0] <= bounds[1] <= 1 + effect:
        reasons.append(f"{name}: A/A interval is outside the chosen equivalence band")
    spread = wall["log_ratio_robust_sd"]
    if spread is None or spread > limit:
        reasons.append(f"{name}: paired noise exceeds the limit the noise file sets")
    return reasons


def width(wall):
    """the width of a wall result's 95% interval, or None without one."""
    bounds = wall.get("interval_95_median_ratio")
    return bounds[1] - bounds[0] if bounds is not None else None


def bias(wall):
    """how far a wall result's median ratio sits from 1, or None without one."""
    return wall["median_ratio"] - 1 if wall.get("median_ratio") is not None else None


def check(args):
    """an a/a run per case on a quiet island, then beside a compiler load, both judged against
    the noise file into island.json; 0 only when every case passes."""
    lab.require_root()
    args.cases = args.cases or list(DEFAULT_CASES)
    if len(set(args.cases)) != len(args.cases):
        raise ValueError("choose distinct cases")
    disjoint(args.cpus, args.build_cpus)
    if args.rounds < 10 or args.jobs < 1 or args.jobs > len(args.build_cpus):
        raise ValueError("use at least 10 rounds and 1 to the build CPU count jobs")
    if not 0 < args.effect < 1:
        raise ValueError("effect must be a finite fraction between 0 and 1")
    if not math.isfinite(args.noise_multiple) or args.noise_multiple < 1:
        raise ValueError("noise-multiple must be finite and at least 1")
    args.out = args.out.resolve()
    args.target = args.target.resolve()
    args.worktree = args.worktree.resolve()
    args.fetchloom = args.fetchloom.resolve()
    if not args.out.is_relative_to(lab.ROOT.resolve()):
        raise ValueError(f"write results under {lab.ROOT}")
    if args.target.is_relative_to(args.worktree) or args.target.is_relative_to(lab.ROOT / "fs"):
        raise ValueError("the compiler target must be outside source and measured filesystems")
    if args.out.exists() or args.target.exists():
        raise ValueError("output and compiler target must be new paths")
    noise = json.loads(args.noise.read_text())
    missing = [case for case in args.cases if case not in noise_reference(noise)]
    if missing:
        raise ValueError(f"the noise file has no a/a result for {', '.join(missing)}")
    args.out.mkdir(parents=True)
    args.target.mkdir(parents=True)
    write_state(args.target / ".fl-bench-island.json", dict(output=str(args.out), worktree=str(args.worktree)))
    report = dict(cpu_affinity=list(args.cpus), build_cpu_affinity=list(args.build_cpus), rounds=args.rounds,
                  selected_cases=args.cases,
                  seed=args.seed, effect=args.effect, noise_multiple=args.noise_multiple,
                  quiet_noise=str(args.noise.resolve()), quiet_noise_sha256=fixtures.sha256(args.noise),
                  binary=str(args.fetchloom), binary_sha256=fixtures.sha256(args.fetchloom),
                  build_worktree=str(args.worktree), build_target=str(args.target),
                  build_commands=build_commands(args.cargo, args.target, args.jobs), passed=False)
    load = None
    try:
        quiet = aa_runs(args, args.out / "quiet-island")
        ready = args.out / "build-ready.json"
        command = [sys.executable, "-B", str(Path(__file__).resolve()), "build-load", "--cpus",
                   ",".join(map(str, args.build_cpus)), "--worktree", str(args.worktree),
                   "--target", str(args.target), "--jobs", str(args.jobs), "--cargo", args.cargo, "--ready", str(ready)]
        with (args.out / "build.log").open("w") as log:
            load = subprocess.Popen(command, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
            deadline = time.monotonic() + 60
            while not ready.exists():
                if load.poll() is not None:
                    raise RuntimeError(f"compiler load failed to start; exit {load.returncode}")
                if time.monotonic() >= deadline:
                    raise RuntimeError("compiler load did not report readiness")
                time.sleep(.05)
            report["build_start"] = json.loads(ready.read_text())
            if report["build_start"]["cpu_affinity"] != list(args.build_cpus):
                raise RuntimeError("compiler load has the wrong CPU affinity")
            loaded = aa_runs(args, args.out / "loaded-island", load)
            report["build_end"] = json.loads(ready.read_text())
        report["cases"] = compare_noise(quiet, loaded, noise, effect=args.effect,
                                       noise_multiple=args.noise_multiple, rounds=args.rounds, cases=args.cases)
        report["passed"] = all(r["passed"] for r in report["cases"])
    except Exception as error:
        report["error"] = f"{type(error).__name__}: {error}"
    finally:
        stop(load)
        (args.out / "island.json").write_text(json.dumps(report, indent=2, allow_nan=False) + "\n")
    print(json.dumps(report, indent=2, allow_nan=False))
    return 0 if report["passed"] else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(dest="action", required=True)
    inspect = actions.add_parser("check", help="run under the operator's exclusive measurement lock")
    inspect.add_argument("--fetchloom", required=True, type=Path)
    inspect.add_argument("--cpus", required=True, type=lab.cpu_choice)
    inspect.add_argument("--build-cpus", required=True, type=lab.cpu_choice)
    inspect.add_argument("--noise", required=True, type=Path)
    inspect.add_argument("--case", action="append", dest="cases", type=case_choice,
                         help="repeat filesystem/profile/scenario; default ext4/lan s3,s5,s6")
    inspect.add_argument("--out", required=True, type=Path)
    inspect.add_argument("--worktree", required=True, type=Path, help="checkout used only as compiler input")
    inspect.add_argument("--target", required=True, type=Path, help="new, dedicated compiler target directory")
    inspect.add_argument("--rounds", type=int, default=20)
    inspect.add_argument("--seed", type=int, default=1729)
    inspect.add_argument("--jobs", type=int, default=3)
    inspect.add_argument("--cargo", default="cargo")
    inspect.add_argument("--effect", type=float, default=.03)
    inspect.add_argument("--noise-multiple", type=float, default=2)
    worker = actions.add_parser("build-load", help=argparse.SUPPRESS)
    worker.add_argument("--cpus", required=True, type=lab.cpu_choice)
    worker.add_argument("--worktree", required=True, type=Path)
    worker.add_argument("--target", required=True, type=Path)
    worker.add_argument("--jobs", required=True, type=int)
    worker.add_argument("--cargo", required=True)
    worker.add_argument("--ready", required=True, type=Path)
    args = parser.parse_args()
    try:
        return check(args) if args.action == "check" else build_load(args)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
