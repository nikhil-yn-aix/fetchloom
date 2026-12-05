"""compare libtest selections with nextest and keep each filesystem's results."""

import argparse
import json
import os
import shutil
import subprocess
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RESULTS = ROOT / "target/ci"
SKIP = ("source::", "net::", "glob::", "name::", "output::", "units::", "digest::",
        "error::", "basics::", "hints::", "progress::", "proxy::", "secrets::",
        "split::", "search::", "caps::", "keyring::", "azurite::")
CHMOD = "place::tests::a_writable_copy_works_where_the_mount_refuses_chmod"
# the tests of the short names FAT gives a file, as DATA~1.LOC for data.lock
SHORT_NAMES = ("get::o_never_writes_a_projects_files_by_a_short_name_or_a_trailing_dot",)
# the tests of placing and syncing files, for a disk too small or too odd for every disk test
PLACING = ("placing::", "copied::")
# the tests of names a disk takes for one another, which run only where it ignores case
ALIASES = (
    "placing::a_file_renamed_in_another_case_still_matches_its_pin",
    "placing::force_restores_pinned_bytes_in_a_file_renamed_in_another_case",
    "placing::a_name_in_another_unicode_form_still_matches_its_pin",
    "placing::a_data_folder_in_another_case_matches_and_data_dir_takes_its_spelling",
    "placing::a_lock_path_in_another_case_matches_the_placed_file",
    "placing::remove_deletes_a_placed_file_spelled_in_another_case",
    "cli::sync::disk::tests::alias_retargeting_carries_edits_and_the_original_listed_spelling",
    "cli::sync::disk::tests::a_name_listed_in_another_composition_is_the_targets_own_file",
    "cli::sync::disk::tests::a_writable_file_listed_in_another_composition_stays_writable_under_the_targets_name",
    "cli::sync::disk::tests::a_name_listed_in_another_case_stays_apart_until_a_record_joins_them",
)


def selected(document):
    """the ids of the tests nextest's list ``document`` runs: those not ignored that match its filter."""
    return {f"{binary}::{name}"
            for binary, suite in document["rust-suites"].items()
            for name, case in suite["testcases"].items()
            if not case["ignored"] and case["filter-match"]["status"] == "matches"}


def require_same(expected, actual, scope):
    """raise RuntimeError unless ``actual`` holds tests and they are ``expected``."""
    if not actual or expected != actual:
        missing, extra = sorted(expected - actual), sorted(actual - expected)
        raise RuntimeError(f"{scope}: {len(actual)} tests; missing {missing[:10]}, extra {extra[:10]}")


def stdout_of(command):
    """the standard output of ``command`` run in the repository, which must succeed."""
    return subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.PIPE,
                          text=True, encoding="utf-8").stdout


def nextest_source(args):
    """nextest's source of tests: the archive ``--archive`` names, else a locked build."""
    if args.archive:
        return ["--archive-file", str(args.archive.resolve()), "--extract-to", str(ROOT),
                "--extract-overwrite", "--workspace-remap", str(ROOT)]
    return ["--locked", "--tests"]


def listing(args, filters=()):
    """nextest's JSON list of the tests ``args`` selects, narrowed by nextest ``filters``."""
    return json.loads(stdout_of(["cargo-nextest", "nextest", "list", "--profile", "ci",
                                 "--message-format", "json", *nextest_source(args), *filters]))


def libtest(binary, filters=(), ignored=False):
    """the tests the libtest ``binary`` lists for ``filters``, or its ignored ones alone."""
    command = [str(binary), "--list", "--format", "terse", *filters]
    if ignored:
        command.append("--ignored")
    return {line.removesuffix(": test") for line in stdout_of(command).splitlines()
            if line.endswith(": test")}


def record(args):
    """write target/ci/selection.json, the tests libtest selects for each run.

    it does so once nextest lists the binaries cargo built and selects their tests as libtest does.
    """
    messages = stdout_of(["cargo", "test", "--locked", "--tests", "--no-run", "--message-format", "json"])
    binaries = {Path(item["executable"]).resolve()
                for line in messages.splitlines() if line.startswith("{")
                for item in [json.loads(line)]
                if item.get("reason") == "compiler-artifact" and item.get("executable")
                and item["profile"]["test"]}
    document = listing(args)
    suites = document["rust-suites"]
    listed = {Path(suite["binary-path"]).resolve() for suite in suites.values()}
    if binaries != listed:
        raise RuntimeError(f"cargo and nextest binaries differ: {binaries ^ listed}")
    scopes = ("native", "disk", "chmod", "short-names", "aliases", "placing")
    expected = {scope: set() for scope in scopes}
    disk_flags = [word for skip in SKIP for word in ("--skip", skip)]
    for binary, suite in suites.items():
        path = suite["binary-path"]
        ignored = libtest(path, ignored=True)
        for scope, filters in (("native", ()), ("disk", disk_flags), ("chmod", (CHMOD, "--exact")),
                               ("short-names", (*SHORT_NAMES, "--exact")),
                               ("aliases", (*ALIASES, "--exact")), ("placing", PLACING)):
            expected[scope].update(f"{binary}::{name}" for name in libtest(path, filters) - ignored)
    require_same(expected["native"], selected(document), "native")
    RESULTS.mkdir(parents=True, exist_ok=True)
    (RESULTS / "selection.json").write_text(json.dumps({key: sorted(value) for key, value in expected.items()}, indent=2), encoding="utf-8")
    print("libtest selections:", {key: len(value) for key, value in expected.items()}, flush=True)


def run(args):
    """run the tests recorded for this run once nextest selects the same, and return its exit code.

    the run's selection, snapshot references and JUnit report are kept in target/ci/<scope>. a run
    that passed without running each of them, or that changed Cargo.lock, fails.
    """
    recorded = ("disk" if args.disk else "chmod" if args.chmod else "short-names" if args.short_names
                else "aliases" if args.aliases else "placing" if args.placing else "native")
    expected = set(json.loads((RESULTS / "selection.json").read_text(encoding="utf-8"))[recorded])
    filters = []
    if args.disk:
        filters = ["-E", "not (" + " | ".join(f"test({skip})" for skip in SKIP) + ")"]
    elif args.chmod:
        filters = ["-E", f"test(={CHMOD})"]
    elif args.short_names:
        filters = ["-E", " | ".join(f"test(={name})" for name in SHORT_NAMES)]
    elif args.aliases:
        filters = ["-E", " | ".join(f"test(={name})" for name in ALIASES)]
    elif args.placing:
        filters = ["-E", " | ".join(f"test({name})" for name in PLACING)]
    document = listing(args, filters)
    actual = selected(document)
    require_same(expected, actual, args.scope)
    folder = RESULTS / args.scope
    folder.mkdir(parents=True, exist_ok=True)
    (folder / "selected.json").write_text(json.dumps(sorted(actual), indent=2), encoding="utf-8")
    print(f"{args.scope}: {len(actual)} selected tests match cargo/libtest", flush=True)
    command = ["cargo-nextest", "nextest", "run", "--profile", "ci", "--no-tests", "fail",
               *nextest_source(args), *filters]
    env = dict(os.environ, INSTA_UPDATE="no", INSTA_FORCE_PASS="0", INSTA_WORKSPACE_ROOT=str(ROOT))
    references = folder / "snapshot-references.txt"
    references.write_text("", encoding="utf-8")
    env["INSTA_SNAPSHOT_REFERENCES_FILE"] = str(references)
    result = subprocess.run(command, cwd=ROOT, env=env, check=False)
    referenced = {Path(line.removeprefix("\\\\?\\")).resolve().relative_to(ROOT).as_posix()
                  for line in references.read_text(encoding="utf-8").splitlines() if line}
    (folder / "snapshots.json").write_text(json.dumps(sorted(referenced), indent=2), encoding="utf-8")
    references.unlink()
    # nextest keeps its reports in the workspace's target folder, whatever CARGO_TARGET_DIR says
    junit = ROOT / "target/nextest/ci/junit.xml"
    if junit.is_file():
        shutil.copyfile(junit, folder / "junit.xml")
        tests = list(ET.parse(junit).iter("testcase"))
        if result.returncode == 0:
            executed = {f"{case.attrib['classname']}::{case.attrib['name']}" for case in tests}
            require_same(actual, executed, f"{args.scope} executed")
        slow = sorted(tests, key=lambda case: float(case.get("time", "0")), reverse=True)[:10]
        summary = f"### {args.scope}: {len(actual)} tests match libtest\n\n"
        summary += "| test | seconds |\n|---|---:|\n"
        summary += "".join(f"| {case.get('name')} | {case.get('time')} |\n" for case in slow)
        if os.environ.get("GITHUB_STEP_SUMMARY"):
            with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as report:
                report.write(summary)
    elif result.returncode == 0:
        raise RuntimeError("a successful run produced no JUnit report")
    subprocess.run(["git", "diff", "--exit-code", "--", "Cargo.lock"], cwd=ROOT, check=True)
    return result.returncode


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("record", "run"))
    parser.add_argument("scope", nargs="?", default="native")
    parser.add_argument("--disk", action="store_true")
    parser.add_argument("--chmod", action="store_true")
    parser.add_argument("--short-names", action="store_true")
    parser.add_argument("--aliases", action="store_true")
    parser.add_argument("--placing", action="store_true")
    parser.add_argument("--archive", type=Path)
    args = parser.parse_args()
    if args.command == "record":
        record(args)
        return 0
    return run(args)


if __name__ == "__main__":
    raise SystemExit(main())
