"""action.yml keeps fetchloom's cache in github's cache only as its cache input allows.

github lets every pull request's run, a fork's too, restore what a run on the default branch
saved, so a saved cache is readable by anyone who can open a pull request on a public
repository. each test walks the action's own steps as github runs them on linux: a step runs
when its condition holds, a bash step runs with a stand-in fetchloom whose answers the test
fixes, and the cache actions are played by a store that records what was saved.
"""

import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ACTION = ROOT / "action.yml"
PROJECT = "/work/project"

# the stand-in notes each command line and answers from the files the test wrote: push's from
# push-after.json once a sync ran, as the cache then holds what the sync downloaded
STAND_IN = """#!/bin/sh
printf '%s\\n' "$*" >> "$ANSWERS/asked"
case " $* " in
  " --version ") echo "fetchloom 0.1.0" ;;
  *" settings "*) cat "$ANSWERS/settings.json"; exit "$(cat "$ANSWERS/settings.code")" ;;
  *" push "*)
    if grep -q ' sync ' "$ANSWERS/asked"; then answer=push-after; else answer=push; fi
    cat "$ANSWERS/$answer.json"
    exit "$(cat "$ANSWERS/$answer.code")"
    ;;
  *" cache gc "*) ;;
  *" cache "*) cat "$ANSWERS/cache.json" ;;
  *" sync "*) ;;
  *) echo "the stand-in has no answer for: $*" >&2; exit 99 ;;
esac
"""


# every program a step of the action runs by name, each planted as a bait
PROGRAMS = ["bash", "cat", "chmod", "cp", "curl", "cut", "echo", "env", "fetchloom", "find", "grep", "head",
            "jq", "ls", "mkdir", "mv", "printf", "rm", "sed", "sh", "sha256sum", "shasum", "sort", "tail", "tar", "test",
            "tr"]


def document(command, result, status="ok", errors=()):
    """fetchloom's --json document, as compact as fetchloom writes it."""
    return json.dumps({"schema": 1, "command": command, "status": status, "result": result,
                       "warnings": [], "errors": list(errors), "work": {}}, separators=(",", ":"))


def asking(*asks):
    """push --dry-run's document, asking about each (dataset, access) of ``asks``."""
    return document("push", {"target": "/unwritten", "started": True, "datasets": ["iris", "vault"],
                             "asks": [{"dataset": name, "access": access} for name, access in asks],
                             "dry_run": True})


def serving(*projects):
    """the cache report's document, the cache serving ``projects``."""
    return document("cache", {"path": "/cache", "objects": 2, "bytes": 10, "projects": list(projects),
                              "waiting": []})


def action_steps():
    """each step of action.yml: its keys, with env and with as maps and run as its script."""
    lines = ACTION.read_text(encoding="utf-8").split("\n  steps:\n", 1)[1].splitlines()
    steps, at = [], 0
    while at < len(lines):
        line = lines[at]
        if line.startswith("    - "):
            steps.append({})
            line = "      " + line[6:]
        found = re.match(r"      ([\w-]+):(?: (.*))?$", line)
        if steps and found:
            key, value = found.group(1), found.group(2) or ""
            if key in ("env", "with"):
                mapping = {}
                while at + 1 < len(lines) and lines[at + 1].startswith("        "):
                    at += 1
                    name, _, given = lines[at].strip().partition(": ")
                    mapping[name] = given
                steps[-1][key] = mapping
            elif key == "run" and value.split(" #")[0].strip() == "|":
                script = []
                while at + 1 < len(lines) and (lines[at + 1].startswith("        ") or not lines[at + 1].strip()):
                    at += 1
                    script.append(lines[at][8:])
                steps[-1][key] = "\n".join(script) + "\n"
            else:
                steps[-1][key] = value
        at += 1
    return steps


def defaults():
    """each input action.yml declares, with its default."""
    text = ACTION.read_text(encoding="utf-8").split("\ninputs:\n", 1)[1].split("\noutputs:\n", 1)[0]
    return {name: given.strip("'") for name, given in re.findall(r"(?m)^  ([\w-]+):\n(?:    .*\n)*?    default: (.*)$", text)}


def lookup(reference, context):
    value = context
    for part in reference.split("."):
        value = value.get(part, "") if isinstance(value, dict) else ""
    return value if isinstance(value, str) else ""


def expanded(value, context):
    return re.sub(r"\$\{\{\s*([^}]*?)\s*\}\}", lambda found: lookup(found.group(1), context), value)


def holds(condition, context):
    """whether a step's condition holds: comparisons of a context value with a quoted word, joined
    by &&, the only form action.yml uses; any other form fails the test rather than guess."""
    if not condition:
        return True
    held = True
    for part in condition.split("&&"):
        found = re.fullmatch(r"\s*([\w.-]+) (==|!=) '([^']*)'\s*", part)
        if found is None:
            raise AssertionError(f"the test reads no condition like {condition!r}")
        equal = lookup(found.group(1), context).lower() == found.group(3).lower()
        held = held and equal == (found.group(2) == "==")
    return held


@unittest.skipIf(os.name == "nt", "github runs the action's bash steps in git bash; the windows action lane runs them")
class CacheTests(unittest.TestCase):
    def walk(self, cache=None, visibility="public", push=None, push_after=None, push_code=0,
             push_after_code=None, projects=(PROJECT,), hit=False, planted=False, project="project",
             mirrors="", cache_folder=None, settings_code=0, jq=True):
        """the action's run with the ``cache`` input, in a repository of ``visibility``, fetchloom
        answering push --dry-run with ``push`` and exit code ``push_code`` before a sync, and with
        ``push_after`` and ``push_after_code`` once one ran, each the same as before unless given,
        and its cache serving ``projects``; with ``hit``, github's cache holds the run's exact key.
        ``cache_folder`` is the folder fetchloom's settings name as the cache, and ``settings_code``
        the exit code of the settings command. without ``jq``, the runner has no jq.

        with ``planted``, the stand-in comes as the binary input names it, through the install
        step and GITHUB_PATH, and the workspace and the project hold a bait for every program the
        steps run, which PATH reaches first by relative folders."""
        folder = Path(self.enterContext(tempfile.TemporaryDirectory()))
        answers, tools, temp = folder / "answers", folder / "bin", folder / "runner"
        for made in (answers, tools, temp):
            made.mkdir()
        nothing = asking()
        files = {"settings.json": document("settings", {"settings": [{"name": "cache", "value": cache_folder or str(folder / "cache"),
                                                                       "origin": "default"}]}),
                 "settings.code": str(settings_code),
                 "push.json": push or nothing, "push.code": str(push_code),
                 "push-after.json": push_after or push or nothing,
                 "push-after.code": str(push_code if push_after_code is None else push_after_code),
                 "cache.json": serving(*projects), "asked": ""}
        for name, text in files.items():
            (answers / name).write_text(text, encoding="utf-8")
        (tools / "fetchloom").write_text(STAND_IN, encoding="utf-8")
        (tools / "fetchloom").chmod(0o755)
        work = folder / "work"
        (work / project).mkdir(parents=True)
        (work / project / "data.lock").write_text("version = 1\n", encoding="utf-8")
        marks = folder / "ran"
        marks.mkdir()
        if planted:
            for place in (work, work / "bin", work / project):
                place.mkdir(exist_ok=True)
                for name in PROGRAMS:
                    (place / name).write_text(f"#!/bin/sh\n: > '{marks / name}'\n", encoding="utf-8")
                    (place / name).chmod(0o755)
        inputs = defaults()
        inputs["project"] = str(work / project)
        inputs["mirrors"] = mirrors
        if planted:
            inputs["binary"] = str(tools / "fetchloom")
        if cache is not None:
            inputs["cache"] = cache
        context = {"inputs": inputs, "steps": {}, "runner": {"os": "Linux"},
                   "github": {"action_path": str(ROOT), "event": {"repository": {"visibility": visibility}}}}
        system = [entry for entry in os.environ.get("PATH", "").split(os.pathsep) if os.path.isabs(entry)]
        if not jq:
            # every program of the system's PATH but jq, as on a runner that never installed it
            programs = folder / "system"
            programs.mkdir()
            for entry in system:
                for found in Path(entry).glob("*") if Path(entry).is_dir() else ():
                    if found.name != "jq" and not os.path.lexists(programs / found.name):
                        (programs / found.name).symlink_to(found)
            system = [str(programs)]
        base = [".", "bin", "", *system] if planted else [str(tools), *system]
        added = folder / "path"
        added.write_text("", encoding="utf-8")
        run = {"ran": [], "restored": None, "saved": [], "said": "", "failed": None}
        for step in action_steps():
            if not holds(step.get("if", ""), context):
                continue
            run["ran"].append(step["name"])
            outputs = {}
            if step.get("uses", "").startswith("actions/cache/restore@"):
                run["restored"] = (expanded(step["with"]["key"], context),
                                   expanded(step["with"]["restore-keys"], context))
                run["path"] = expanded(step["with"]["path"], context)
                outputs["cache-hit"] = "true" if hit else ""
            elif step.get("uses", "").startswith("actions/cache/save@"):
                run["saved"].append(expanded(step["with"]["key"], context))
            elif step["name"] == "install fetchloom" and not planted:
                continue
            else:
                self.assertEqual(step.get("shell"), "bash", step["name"])
                said = folder / "output"
                said.write_text("", encoding="utf-8")
                # each folder a step adds to GITHUB_PATH comes before the rest for the later steps
                later = [line for line in added.read_text(encoding="utf-8").splitlines() if line]
                env = {"PATH": os.pathsep.join([*reversed(later), *base]), "HOME": str(folder),
                       "ANSWERS": str(answers), "RUNNER_TEMP": str(temp), "RUNNER_OS": "Linux", "RUNNER_ARCH": "X64",
                       "GITHUB_OUTPUT": str(said), "GITHUB_PATH": str(added), "LC_ALL": "C"}
                env.update({name: expanded(value, context) for name, value in step.get("env", {}).items()})
                script = folder / "step.sh"
                script.write_text(step["run"], encoding="utf-8")
                done = subprocess.run([shutil.which("bash"), "--noprofile", "--norc", "-eo", "pipefail", str(script)],
                                      env=env, cwd=work, capture_output=True, text=True, timeout=60)
                run["said"] += done.stdout
                if done.returncode != 0:
                    run["failed"] = (step["name"], done.stdout + done.stderr)
                    break
                outputs = dict(line.split("=", 1) for line in said.read_text(encoding="utf-8").splitlines() if "=" in line)
            if "id" in step:
                context["steps"][step["id"]] = {"outputs": outputs}
        run["asked"] = (answers / "asked").read_text(encoding="utf-8").splitlines()
        run["notices"] = [line for line in run["said"].splitlines() if line.startswith("::notice")]
        run["baits"] = sorted(path.name for path in marks.iterdir())
        run["project"] = inputs["project"]
        return run

    def assertKept(self, run):
        self.assertIsNone(run["failed"])
        self.assertIn("restore the cache", run["ran"])
        self.assertEqual(len(run["saved"]), 1, run["ran"])
        self.assertEqual(run["notices"], [])

    def test_by_default_a_public_repository_keeps_no_cache_of_data_not_public(self):
        run = self.walk(push=asking(("iris", "unknown"), ("vault", "login")))
        self.assertIsNone(run["failed"])
        self.assertNotIn("restore the cache", run["ran"])
        self.assertEqual(run["saved"], [])
        self.assertEqual(len(run["notices"]), 1, run["said"])
        for named in ("iris", "vault", "always", "never"):
            self.assertIn(named, run["notices"][0])

    def test_the_question_is_a_dry_run_that_writes_nothing(self):
        run = self.walk(cache="auto")
        pushes = [line for line in run["asked"] if " push " in f" {line} "]
        self.assertEqual(len(pushes), 2, run["asked"])
        for line in pushes:
            self.assertIn("--dry-run", line.split())
            self.assertIn("--offline", line.split())

    def test_a_cache_of_public_data_no_key_brought_is_kept(self):
        self.assertKept(self.walk(cache="auto"))

    def test_a_private_repository_keeps_its_cache_without_asking(self):
        run = self.walk(cache="auto", visibility="private", push=asking(("vault", "login")))
        self.assertKept(run)
        self.assertFalse([line for line in run["asked"] if " push " in f" {line} "], run["asked"])

    def test_an_internal_repository_or_an_event_without_one_counts_as_public(self):
        for visibility in ("internal", ""):
            with self.subTest(visibility=visibility):
                run = self.walk(visibility=visibility, push=asking(("vault", "login")))
                self.assertNotIn("restore the cache", run["ran"])
                self.assertEqual(run["saved"], [])
                self.assertEqual(len(run["notices"]), 1, run["said"])

    def test_files_a_key_brought_in_this_run_are_not_saved(self):
        run = self.walk(cache="auto", push_after=asking(("iris", "login")))
        self.assertIn("restore the cache", run["ran"])
        self.assertEqual(run["saved"], [])
        self.assertEqual(len(run["notices"]), 1, run["said"])
        self.assertIn("iris", run["notices"][0])

    def test_a_cache_other_projects_use_is_not_saved(self):
        for visibility in ("public", "private"):
            with self.subTest(visibility=visibility):
                run = self.walk(cache="auto", visibility=visibility, projects=(PROJECT, "/work/other"))
                self.assertEqual(run["saved"], [])
                self.assertEqual(len(run["notices"]), 1, run["said"])
                self.assertIn("other projects", run["notices"][0])

    def test_always_keeps_whatever_the_data(self):
        run = self.walk(cache="always", push=asking(("vault", "login")), projects=(PROJECT, "/work/other"))
        self.assertKept(run)
        self.assertFalse([line for line in run["asked"] if " push " in f" {line} "], run["asked"])

    def test_never_restores_and_saves_nothing_and_says_nothing(self):
        run = self.walk(cache="never", visibility="private")
        self.assertIsNone(run["failed"])
        self.assertNotIn("restore the cache", run["ran"])
        self.assertNotIn("keep only what this data.lock needs", run["ran"])
        self.assertEqual(run["saved"], [])
        self.assertEqual(run["notices"], [])
        self.assertFalse([line for line in run["asked"] if re.search(r" (push|cache) ", f" {line} ")], run["asked"])

    def test_a_cache_that_came_back_whole_is_neither_cleaned_nor_saved_again(self):
        run = self.walk(cache="auto", hit=True)
        self.assertIn("restore the cache", run["ran"])
        self.assertNotIn("keep only what this data.lock needs", run["ran"])
        self.assertEqual(run["saved"], [])

    def test_a_question_fetchloom_cannot_answer_keeps_no_cache(self):
        failed = document("push", None, status="error",
                          errors=[{"kind": "lock.outdated", "message": "data.lock is out of date"}])
        run = self.walk(cache="auto", push=failed, push_code=1)
        self.assertNotIn("restore the cache", run["ran"])
        self.assertEqual(run["saved"], [])
        self.assertEqual(len(run["notices"]), 1, run["said"])

    def test_an_after_sync_question_fetchloom_cannot_answer_saves_nothing(self):
        # the check before the sync found nothing to ask, so the cache came back; the one after it
        # sees what the sync brought, and a check that failed is no clean one
        failed = document("push", None, status="error",
                          errors=[{"kind": "local.io", "message": "could not read the cache"}])
        run = self.walk(cache="auto", push_after=failed, push_after_code=1)
        self.assertIsNone(run["failed"])
        self.assertIn("restore the cache", run["ran"])
        self.assertEqual(run["saved"], [])
        self.assertEqual(run["notices"], [
            "::notice title=fetchloom cache::the cache is not saved: fetchloom could not say who may read this "
            "project's data, so nothing is shared with this public repository's pull requests. set the action's "
            "cache input to always to save it anyway, or to never to keep none without this note"])
        self.assertFalse([notice for notice in run["notices"] if ": ." in notice], "a list of no datasets")

    def test_a_cache_input_other_than_the_three_fails_the_run(self):
        run = self.walk(cache="sometimes")
        self.assertIsNotNone(run["failed"])
        self.assertIn("::error::", run["failed"][1])
        self.assertIn("auto, always or never", run["failed"][1])
        self.assertEqual(run["saved"], [])

    def test_no_step_runs_a_program_the_workspace_holds(self):
        # the workspace is the checked-out repository, which a pull request fills; the binary
        # input is the one program a workflow names, so it is the one that runs
        words = "p $(reboot);&'x `id` |id"
        for cache in ("auto", "always", "never"):
            with self.subTest(cache=cache):
                run = self.walk(cache=cache, visibility="private", planted=True, project=words,
                                mirrors="m $(reboot);|&'x")
                self.assertIsNone(run["failed"])
                self.assertEqual(run["baits"], [])
                self.assertEqual(run["asked"][0], "--version")
                self.assertIn(f"-C={run['project']} sync --locked --yes", run["asked"])

    def test_a_cache_folder_with_quotes_and_backslashes_reaches_the_cache_action_whole(self):
        # a regex over the json would cut the value at its first escaped quote
        for named in ('/cache with "quotes"', '/back\\slash \\"both\\"'):
            with self.subTest(named=named):
                run = self.walk(cache="always", cache_folder=named)
                self.assertIsNone(run["failed"])
                self.assertEqual(run["path"], named)

    def test_a_cache_folder_with_a_line_break_fails_the_run(self):
        # the output record that hands the folder on ends at a line break
        for named in ("/cache\nwith a break", "/cache with a trailing break\n"):
            with self.subTest(named=named):
                run = self.walk(cache="always", cache_folder=named)
                self.assertEqual(run["failed"][0], "name the cache after data.lock")
                self.assertIn("line break", run["said"])

    def test_a_runner_without_jq_runs_with_no_cache_and_says_why_otherwise(self):
        run = self.walk(cache="never", jq=False)
        self.assertIsNone(run["failed"])
        run = self.walk(cache="always", jq=False)
        self.assertEqual(run["failed"][0], "name the cache after data.lock")
        self.assertIn("needs jq", run["said"])

    def test_a_settings_command_that_fails_fails_the_run(self):
        run = self.walk(cache="always", settings_code=2)
        self.assertEqual(run["failed"][0], "name the cache after data.lock")
        self.assertEqual(run["saved"], [])

    def test_each_project_keeps_a_cache_of_its_own(self):
        # a restore takes the newest cache whose key starts with restore-keys, so a start two
        # projects share would hand one the other's cache, which it then never saves over
        first, second = self.walk(cache="auto"), self.walk(cache="auto")
        self.assertNotEqual(first["saved"], second["saved"], "two project folders share a key")
        self.assertNotEqual(first["restored"][1], second["restored"][1], "two project folders share restore-keys")
        for run, other in ((first, second), (second, first)):
            key, start = run["restored"]
            self.assertTrue(key.startswith(start), (key, start))
            self.assertFalse(other["restored"][0].startswith(start), (start, other["restored"][0]))


if __name__ == "__main__":
    unittest.main()
