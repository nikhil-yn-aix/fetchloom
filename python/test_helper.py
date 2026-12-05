"""the python helper and its fl launcher, run against stand-ins for the fetchloom program."""

import inspect
import io
import itertools
import json
import os
import pickle
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import traceback
import unittest
from pathlib import Path
from unittest.mock import patch

import fetchloom
import wheel_scripts


class HelperOptions(unittest.TestCase):
    def test_path_and_sync_forward_approval_offline_and_locked_flags(self):
        for command in ["path", "sync"]:
            for yes, offline, locked in itertools.product([False, True], repeat=3):
                with self.subTest(command=command, yes=yes, offline=offline, locked=locked):
                    result = {"path": "resolved"} if command == "path" else {"project": "resolved"}
                    response = subprocess.CompletedProcess(
                        [], 0, json.dumps({"status": "ok", "result": result, "warnings": []}), ""
                    )
                    flags = {"yes": yes, "offline": offline, "locked": locked}
                    with patch.object(fetchloom, "_program", return_value="fetchloom"):
                        with patch.object(fetchloom, "_call", return_value=response) as run:
                            if command == "path":
                                actual = fetchloom.path("iris/data.csv", Path("project"), **flags)
                            else:
                                actual = fetchloom.sync(Path("project"), **flags)
                    arguments = [command]
                    if yes:
                        arguments.append("--yes")
                    if offline:
                        arguments.append("--offline")
                    if locked:
                        arguments.append("--locked")
                    if command == "path":
                        arguments += ["--", "iris/data.csv"]
                    self.assertEqual(actual, Path("resolved"))
                    self.assertEqual(run.call_args.args[0], ["fetchloom", "--json", "--progress", "-C=project", *arguments])

    def test_options_are_keyword_only(self):
        with self.assertRaises(TypeError):
            fetchloom.path("iris", ".", True)
        with self.assertRaises(TypeError):
            fetchloom.sync(".", True)
        with self.assertRaises(TypeError):
            fetchloom.sync(".", ["iris"])

    def test_a_name_like_an_option_stays_a_name(self):
        # fetchloom reads -h before any -- as a request for help, so each name comes after --
        def program(argv, **_):
            error = {"kind": "usage", "message": f'data.toml has no dataset called "{argv[-1]}"', "details": [], "help": None}
            return subprocess.CompletedProcess(argv, 2, json.dumps({"status": "error", "errors": [error], "warnings": []}), "")

        # a quoted name stays as typed, even one spelled as a flag the helper names for python
        for name in ["-h", "--yes"]:
            with self.subTest(name=name):
                with patch.object(fetchloom, "_program", return_value="fetchloom"):
                    with patch.object(fetchloom, "_call", side_effect=program) as run:
                        with self.assertRaises(fetchloom.Error) as raised:
                            fetchloom.path(name, "p", yes=True)
                self.assertEqual(raised.exception.message, f'data.toml has no dataset called "{name}"')
                self.assertEqual(run.call_args.args[0], ["fetchloom", "--json", "--progress", "-C=p", "path", "--yes", "--", name])

    @unittest.skipUnless(os.name == "posix", "the stand-in is a shell script")
    def test_shell_words_in_names_links_and_paths_reach_fetchloom_as_they_are(self):
        # each word goes to the program as one argument, through no shell that would act on it
        answer = json.dumps({"status": "ok", "warnings": [],
                             "result": {"path": "p", "project": "p", "file": "f", "folder": "d"}})
        with tempfile.TemporaryDirectory() as folder:
            program = Path(folder, "fetchloom")
            program.write_text(f"#!/bin/sh\nprintf '%s\\0' \"$@\" > \"$(dirname \"$0\")/arguments\"\nprintf '%s' '{answer}'\n",
                               encoding="utf-8")
            program.chmod(0o755)
            work = Path(folder, "work")
            work.mkdir()
            here = os.getcwd()
            os.chdir(work)
            try:
                for word in ["$(touch ran)", "`touch ran`", "a;b|c&d", ">ran", "x' 'y", 'x" "y', "%PATH%"]:
                    for call, expected in [
                        (lambda: fetchloom.path(word, f"p {word}"), [f"-C=p {word}", "path", "--", word]),
                        (lambda: fetchloom.sync(f"p {word}", names=[word]), [f"-C=p {word}", "sync", "--", word]),
                        (lambda: fetchloom.get(f"https://e.org/{word}", f"o {word}"),
                         ["-C=.", "get", f"--output=o {word}", "--", f"https://e.org/{word}"]),
                    ]:
                        with self.subTest(word=word, expected=expected[1]):
                            with patch.object(fetchloom, "_program", return_value=str(program)):
                                call()
                            given = Path(folder, "arguments").read_bytes().decode().split("\0")[:-1]
                            self.assertEqual(given, ["--json", "--progress", *expected])
            finally:
                os.chdir(here)
            self.assertEqual(os.listdir(work), [])

    def test_a_project_folder_like_an_option_stays_the_folder(self):
        # after -C as a word of its own, fetchloom reads -proj as its options -p, -r, -o and -j,
        # and --help as a request for help, which answers with no path
        response = subprocess.CompletedProcess(
            [], 0, json.dumps({"status": "ok", "result": {"path": "p", "project": "p"}, "warnings": []}), ""
        )
        for project in ["-proj", "--help"]:
            with self.subTest(project=project):
                with patch.object(fetchloom, "_program", return_value="fetchloom"):
                    with patch.object(fetchloom, "_call", return_value=response) as run:
                        fetchloom.path("iris", project)
                        fetchloom.sync(project)
                for call in run.call_args_list:
                    self.assertEqual(call.args[0][3], f"-C={project}")
                self.assertIn(f"or run `fetchloom -C={project} add <link>` to start", fetchloom._no_project(project))

    def test_sync_verify_hashes_every_placed_file_as_the_cli_does(self):
        response = subprocess.CompletedProcess(
            [], 0, json.dumps({"status": "ok", "result": {"project": "p"}, "warnings": []}), ""
        )
        for verify, flags in [(False, ["--locked"]), (True, ["--locked", "--verify"])]:
            with self.subTest(verify=verify):
                with patch.object(fetchloom, "_program", return_value="fetchloom"):
                    with patch.object(fetchloom, "_call", return_value=response) as run:
                        fetchloom.sync("p", names="iris", locked=True, verify=verify)
                self.assertEqual(
                    run.call_args.args[0],
                    ["fetchloom", "--json", "--progress", "-C=p", "sync", *flags, "--", "iris"],
                )

    def test_sync_names_the_datasets_it_asks_for_after_its_flags(self):
        response = subprocess.CompletedProcess(
            [], 0, json.dumps({"status": "ok", "result": {"project": "p"}, "warnings": []}), ""
        )
        for names, named in [
            ((), []),
            (["small", "large"], ["--", "small", "large"]),
            ("small", ["--", "small"]),
            (iter(["-small"]), ["--", "-small"]),
        ]:
            with self.subTest(names=names):
                with patch.object(fetchloom, "_program", return_value="fetchloom"):
                    with patch.object(fetchloom, "_call", return_value=response) as run:
                        self.assertEqual(fetchloom.sync("p", names=names, yes=True), Path("p"))
                self.assertEqual(
                    run.call_args.args[0],
                    ["fetchloom", "--json", "--progress", "-C=p", "sync", "--yes", *named],
                )

    def test_strict_sync_fails_as_sync_strict_does(self):
        # fetchloom's answers in a project whose iris.csv was edited: sync succeeds, keeping the
        # edit, and only sync --strict fails
        kept = {"path": "data/iris/iris.csv", "reason": "changed"}
        result = {
            "project": "/work/p",
            "selected": None,
            "datasets": [],
            "lock_changed": False,
            "placement": {"placed": 0, "replaced": 0, "removed": 0, "unchanged": 1, "kept": [kept]},
        }
        warning = {
            "kind": "place.kept",
            "message": "data/iris/iris.csv has changed, so it stays",
            "details": [],
            "help": "`fetchloom sync --force` replaces it",
        }
        error = {
            "kind": "data.not_ready",
            "message": "the data is not ready to use",
            "details": [
                "data/iris/iris.csv changed since fetchloom placed it: save what you need, then "
                "`fetchloom sync --force` replaces it"
            ],
            "help": "each line says what makes it ready",
            "fix": None,
        }

        def program(argv):
            if "--strict" in argv:
                answer = {"status": "error", "result": result, "warnings": [warning], "errors": [error]}
                return subprocess.CompletedProcess(argv, 1, json.dumps(answer), "")
            answer = {"status": "ok", "result": result, "warnings": [warning], "errors": []}
            return subprocess.CompletedProcess(argv, 0, json.dumps(answer), "")

        with patch.object(fetchloom, "_program", return_value="fetchloom"):
            with patch.object(fetchloom, "_call", side_effect=program) as run:
                with self.assertWarns(UserWarning):
                    self.assertEqual(fetchloom.sync("p"), Path("/work/p"))
                with self.assertWarns(UserWarning), self.assertRaises(fetchloom.Error) as raised:
                    fetchloom.sync("p", strict=True)
        self.assertEqual(run.call_args.args[0], ["fetchloom", "--json", "--progress", "-C=p", "sync", "--strict"])
        self.assertEqual((raised.exception.kind, raised.exception.code), ("data.not_ready", 1))
        self.assertEqual(raised.exception.details, error["details"])

    # the cli's own case table, as posix and as windows quote each word. on windows a word no quoting keeps literal is
    # withheld, shown as "<file>" for a path to a file and "<name>" otherwise, as is one holding fetchloom's marks
    QUOTED = [
        ("plain", "plain", "plain"),
        ("", '""', '""'),
        ("hi!.csv", "'hi!.csv'", '"<name>"'),
        ("$notes", "'$notes'", '"<name>"'),
        ("a`b`", "'a`b`'", '"<name>"'),
        ("ada's data", '"ada\'s data"', '"ada\'s data"'),
        ("it's $5!", "'it'\\''s $5!'", '"<name>"'),
        ("my data", '"my data"', '"my data"'),
        ("données é.csv", '"données é.csv"', '"données é.csv"'),
        ("data\\notes", "'data'\\\\'notes'", '"data\\notes"'),
        ('a"b', "'a\"b'", '"<name>"'),
        ("~notes.csv", '"~notes.csv"', '"~notes.csv"'),
        ("=notes.csv", '"=notes.csv"', '"=notes.csv"'),
        ("@notes.csv", '"@notes.csv"', '"@notes.csv"'),
        ("ada’s “best” data", '"ada’s “best” data"', '"<name>"'),
        ("ada’s data", '"ada’s data"', '"ada’s data"'),
        ("notes$ & mkdir PWNED-arch & x.csv", "'notes$ & mkdir PWNED-arch & x.csv'", '"<name>"'),
        ("a%PATH%b.csv", "a%PATH%b.csv", '"<name>"'),
        ("'$5'", "\\''$5'\\'", '"<name>"'),
        ("x,1kb", "x,1kb", '"x,1kb"'),
        ("k=~", '"k=~"', '"k=~"'),
        ("%self", '"%self"', '"<name>"'),
        ("-ox.part1.rar", "-ox.part1.rar", '"-ox.part1.rar"'),
        ("D:\\", "'D:'\\\\", '"D:\\\\"'),
        ("a\uf8e0b", '"<name>"', '"<name>"'),
    ]

    def test_suggested_words_are_quoted_as_fetchloom_quotes_them(self):
        for word, posix, windows in self.QUOTED:
            with self.subTest(word=word):
                self.assertEqual(fetchloom._shell_word(word, windows=False), posix)
                self.assertEqual(fetchloom._shell_word(word, windows=True), windows)

    def test_a_withheld_path_to_a_file_is_a_file_and_a_link_a_name(self):
        self.assertEqual(fetchloom._shell_word("results\\R&D\\iris.csv", windows=True), '"<file>"')
        self.assertEqual(fetchloom._shell_word("results\\R&D", windows=True), '"<name>"')
        self.assertEqual(fetchloom._shell_word("https://example.org/a.csv?x=1&y=2", windows=True), '"<name>"')

    @unittest.skipUnless(os.name == "posix", "runs the quoted words in posix shells")
    def test_a_quoted_word_reads_back_whole_in_interactive_bash(self):
        # interactive bash expands `!` inside double quotes from its history
        words = [word for word, posix, _ in self.QUOTED if not posix.startswith('"<')]
        line = "printf '%s\\n' " + " ".join(fetchloom._shell_word(word, windows=False) for word in words) + "\n"
        for shell in [["bash", "--norc", "--noprofile", "-i", "-s"], ["sh", "-s"]]:
            with self.subTest(shell=shell[0]):
                try:
                    told = subprocess.run(
                        shell, input=line.encode(), capture_output=True,
                        env={**os.environ, "HISTFILE": "/dev/null"},
                    )
                except FileNotFoundError:
                    continue
                self.assertEqual(told.stdout.decode().split("\n")[:-1], words)


class GetOptions(unittest.TestCase):
    def run_get(self, result, *args, **kwargs):
        response = subprocess.CompletedProcess(
            [], 0, json.dumps({"status": "ok", "result": result, "warnings": []}), ""
        )
        with patch.object(fetchloom, "_program", return_value="fetchloom"):
            with patch.object(fetchloom, "_call", return_value=response) as run:
                actual = fetchloom.get(*args, **kwargs)
        return actual, run.call_args.args[0]

    def test_get_with_a_path_writes_that_file_and_returns_it(self):
        digest = "d144ff83495e88cf892b8415db97343ff575bf11e47b6d08727499c4f32ffa9d"
        result = {"file": "/work/data.csv", "folder": "/work", "files": [], "items": []}
        actual, argv = self.run_get(
            result, "https://example.org/iris.csv", Path("data.csv"),
            sha256=digest, force=True, yes=True, offline=True,
        )
        self.assertEqual(actual, Path("/work/data.csv"))
        self.assertEqual(argv, [
            "fetchloom", "--json", "--progress", "-C=.", "get", "--output=data.csv", f"--sha256={digest}",
            "--force", "--yes", "--offline", "--", "https://example.org/iris.csv",
        ])

    def test_get_without_a_path_returns_the_folder(self):
        result = {"file": None, "folder": "/work/flowers", "files": [], "items": []}
        for folder, flags in [(None, []), ("flowers", ["--dir=flowers"])]:
            with self.subTest(folder=folder):
                actual, argv = self.run_get(result, "zenodo:3608990", folder=folder)
                self.assertEqual(actual, Path("/work/flowers"))
                self.assertEqual(argv, ["fetchloom", "--json", "--progress", "-C=.", "get", *flags, "--", "zenodo:3608990"])

    def test_a_home_folder_in_a_path_is_expanded_as_pandas_does(self):
        home = str(Path.home())
        result = {"file": "/f", "folder": "/d", "files": [], "items": []}
        _, argv = self.run_get(result, "https://example.org/~iris.csv", "~/data/iris.csv")
        self.assertEqual(argv[5], f"--output={home}/data/iris.csv")
        self.assertEqual(argv[-1], "https://example.org/~iris.csv")
        _, argv = self.run_get(result, "zenodo:3608990", folder=Path("~", "flowers"))
        self.assertEqual(argv[5], f"--dir={Path(home, 'flowers')}")
        response = subprocess.CompletedProcess(
            [], 0, json.dumps({"status": "ok", "result": {"path": "p"}, "warnings": []}), ""
        )
        with patch.object(fetchloom, "_program", return_value="fetchloom"):
            with patch.object(fetchloom, "_call", return_value=response) as run:
                fetchloom.path("~iris", "~/project")
        self.assertEqual(run.call_args.args[0][3:], [f"-C={home}/project", "path", "--", "~iris"])

    def test_decompress_asks_for_the_file_decompressed_in_one_word(self):
        link = "https://example.org/iris.csv.gz"
        for path, folder, flags, answer in [
            ("iris.csv", None, ["--output=iris.csv"], "/work/iris.csv"),
            (None, None, [], "/work/iris"),
            (None, "flowers", ["--dir=flowers"], "/work/flowers"),
        ]:
            with self.subTest(path=path, folder=folder):
                result = {"file": answer if path else None, "folder": answer, "files": [], "items": []}
                actual, argv = self.run_get(result, link, path, folder=folder, decompress=True)
                self.assertEqual(actual, Path(answer))
                self.assertEqual(
                    argv, ["fetchloom", "--json", "--progress", "-C=.", "get", *flags, "--decompress", "--", link]
                )
        _, argv = self.run_get({"file": None, "folder": "/work/iris", "files": [], "items": []}, link)
        self.assertNotIn("--decompress", argv)

    def test_get_takes_a_path_or_a_folder_not_both(self):
        with patch.object(fetchloom, "_call") as run:
            with self.assertRaises(fetchloom.Error) as raised:
                fetchloom.get("zenodo:3608990", "iris.csv", folder="iris")
        run.assert_not_called()
        self.assertEqual(raised.exception.kind, "usage")
        with self.assertRaises(TypeError):
            fetchloom.get("zenodo:3608990", "iris.csv", "iris")

    def test_force_needs_a_path_to_replace(self):
        with patch.object(fetchloom, "_call") as run:
            for folder in [None, "iris"]:
                with self.subTest(folder=folder):
                    with self.assertRaises(fetchloom.Error) as raised:
                        fetchloom.get("zenodo:3608990", folder=folder, force=True)
                    self.assertEqual(
                        str(raised.exception),
                        "usage: force=True replaces only the file at path, so it needs path",
                    )
        run.assert_not_called()


class Errors(unittest.TestCase):
    def test_a_traceback_shows_the_details_and_the_help(self):
        answer = {
            "status": "error",
            "errors": [{
                "kind": "usage",
                "message": "iris has no file or folder called iris.csv",
                "details": ["iris holds Iris.csv and README.md"],
                "help": "did you mean `fetchloom path iris/Iris.csv`?",
            }],
            "warnings": [],
        }
        response = subprocess.CompletedProcess([], 2, json.dumps(answer), "")
        with patch.object(fetchloom, "_program", return_value="fetchloom"):
            with patch.object(fetchloom, "_call", return_value=response):
                with self.assertRaises(fetchloom.Error) as raised:
                    fetchloom.path("iris/iris.csv")
        self.assertEqual(
            traceback.format_exception_only(type(raised.exception), raised.exception)[-1],
            "fetchloom.Error: usage: iris has no file or folder called iris.csv\n"
            "  iris holds Iris.csv and README.md\n"
            "  help: did you mean `fetchloom.path(\"iris/Iris.csv\")`?\n",
        )
        self.assertEqual(raised.exception.code, 2)

    def test_commands_leave_out_the_folder_and_separator_the_helper_added(self):
        # what fetchloom says with the -C and the -- the helper gives it, and how python shows it
        cases = [
            (
                lambda: fetchloom.sync(strict=True),
                "`fetchloom -C /work/study sync --force` replaces it",
                "`fetchloom sync --force` replaces it",
            ),
            (
                lambda: fetchloom.sync("/work/study", strict=True),
                "`fetchloom -C /work/study sync --force` replaces it",
                "`fetchloom -C /work/study sync --force` replaces it",
            ),
            (
                lambda: fetchloom.path("iris", "analysis"),
                "unset FETCHLOOM_OFFLINE, then run `fetchloom --json --progress -C=analysis path iris`",
                "unset FETCHLOOM_OFFLINE, then run `fetchloom -C=analysis path iris`",
            ),
            (
                lambda: fetchloom.sync(names=["irs"]),
                "run `fetchloom --json --progress -C=. sync -- iris` again",
                "run `fetchloom sync iris` again",
            ),
            (
                lambda: fetchloom.sync(names=["-irs"]),
                "did you mean `fetchloom --json --progress -C=. sync -- -iris`?",
                "did you mean `fetchloom sync -- -iris`?",
            ),
        ]
        for call, said, shown in cases:
            answer = {
                "status": "error",
                "errors": [{"kind": "usage", "message": "refused", "details": [said], "help": said}],
                "warnings": [{"kind": "place.kept", "message": "refused", "details": [], "help": said}],
            }
            response = subprocess.CompletedProcess([], 2, json.dumps(answer), "")
            # as fetchloom says them on linux and macos: on windows it quotes "-C=."
            with self.subTest(said=said, shown=shown), patch.object(fetchloom, "_WINDOWS", False):
                with patch.object(fetchloom, "_program", return_value="fetchloom"):
                    with patch.object(fetchloom, "_call", return_value=response):
                        with patch.object(fetchloom.os, "getcwd", return_value="/work/study"):
                            with self.assertWarns(UserWarning) as warned:
                                with self.assertRaises(fetchloom.Error) as raised:
                                    call()
                self.assertEqual((raised.exception.details, raised.exception.help), ([shown], shown))
                self.assertEqual(str(warned.warning), f"refused; {shown}")

    def test_a_mistyped_name_is_suggested_as_the_call_that_finds_it(self):
        for call, typed, shown in [
            (
                lambda: fetchloom.path("irs"),
                "fetchloom --json --progress -C=. path -- iris",
                'fetchloom.path("iris")',
            ),
            # fetchloom repeats the command line as typed, so the folder after -C is the one given
            (
                lambda: fetchloom.path("irs", "study", offline=True),
                "fetchloom --json --progress -C=study path --offline -- iris",
                'fetchloom.path("iris", project="study", offline=True)',
            ),
            # a name a shell needs quoted stays the command a person types
            (
                lambda: fetchloom.path("my dat"),
                'fetchloom --json --progress -C=. path -- "my data"',
                'fetchloom path "my data"',
            ),
        ]:
            answer = {
                "status": "error",
                "errors": [{
                    "kind": "usage",
                    "message": 'data.toml has no dataset called "irs"',
                    "details": [],
                    "help": f"did you mean `{typed}`?",
                }],
                "warnings": [],
            }
            response = subprocess.CompletedProcess([], 2, json.dumps(answer), "")
            # as fetchloom says them on linux and macos: on windows it quotes "-C=."
            with self.subTest(typed=typed), patch.object(fetchloom, "_WINDOWS", False):
                with patch.object(fetchloom, "_program", return_value="fetchloom"):
                    with patch.object(fetchloom, "_call", return_value=response):
                        with self.assertRaises(fetchloom.Error) as raised:
                            call()
                self.assertEqual(raised.exception.help, f"did you mean `{shown}`?")
                self.assertEqual(raised.exception.args[3], f"did you mean `{shown}`?")

    def run_on_windows(self, call, error, cwd=r"C:\work"):
        """the :class:`fetchloom.Error` ``call`` raises when fetchloom answers ``error``, as a run
        on windows in ``cwd`` would."""
        answer = {"status": "error", "errors": [error], "warnings": []}
        response = subprocess.CompletedProcess([], 1, json.dumps(answer), "")
        with patch.object(fetchloom, "_WINDOWS", True), patch.object(fetchloom, "_program", return_value="fetchloom"), \
             patch.object(fetchloom, "_call", return_value=response), patch.object(fetchloom.os, "getcwd", return_value=cwd):
            with self.assertRaises(fetchloom.Error) as raised:
                call()
        return raised.exception

    # on windows fetchloom shows a folder no command there can hold safely, as one holding &, by a
    # placeholder and a line naming it, and an ordinary folder double-quoted
    FOLDERS = [
        (r"C:\data\R&D", '"<folder>"', [r"<folder> is C:\data\R&D, which no command here can hold safely"]),
        (r"C:\data\study", '"C:\\data\\study"', []),
    ]

    def test_the_working_folder_leaves_a_command_on_windows_as_fetchloom_shows_it(self):
        for cwd, shown, named in self.FOLDERS:
            with self.subTest(cwd=cwd):
                said = f"`fetchloom -C {shown} sync --force` replaces it"
                raised = self.run_on_windows(
                    lambda: fetchloom.sync(strict=True),
                    {"kind": "place.kept", "message": "refused", "details": named, "help": said},
                    cwd,
                )
                self.assertEqual((raised.help, raised.details), ("`fetchloom sync --force` replaces it", []))

    # the -C=<folder> word the helper gives fetchloom, as fetchloom retypes it on windows
    GIVEN = [
        (r"C:\data\R&D", '"<name>"', [r"<name> is -C=C:\data\R&D, which no command here can hold safely"]),
        (r"C:\data\study", '"-C=C:\\data\\study"', []),
    ]

    def test_the_working_folder_fetchloom_quotes_on_windows_leaves_the_call(self):
        # powershell splits a bare word starting with one - at its dot, so fetchloom quotes "-C=."
        raised = self.run_on_windows(lambda: fetchloom.path("irs"), {
            "kind": "usage",
            "message": 'data.toml has no dataset called "irs"',
            "details": [],
            "help": 'did you mean `fetchloom --json --progress "-C=." path -- iris`?',
        })
        self.assertEqual(raised.help, 'did you mean `fetchloom.path("iris")`?')

    def test_a_mistyped_name_in_a_windows_folder_is_suggested_as_the_call_that_finds_it(self):
        for project, shown, named in self.GIVEN:
            with self.subTest(project=project):
                raised = self.run_on_windows(lambda: fetchloom.path("irs", project), {
                    "kind": "usage",
                    "message": 'data.toml has no dataset called "irs"',
                    "details": named,
                    "help": f"did you mean `fetchloom --json --progress {shown} path -- iris`?",
                })
                call = f"fetchloom.path(\"iris\", project={json.dumps(project)})"
                self.assertEqual((raised.help, raised.details), (f"did you mean `{call}`?", []))

    def test_a_folder_holding_the_marks_is_named_as_fetchloom_names_it_everywhere(self):
        # fetchloom withholds a word holding the marks it puts around a withheld word on every
        # system, and writes the marks out in the line naming it
        project = "p\uf8e0q"
        named = r"<name> is -C=p\u{f8e0}q, which no command here can hold safely"
        answer = {"status": "error", "warnings": [], "errors": [{
            "kind": "usage",
            "message": 'data.toml has no dataset called "irs"',
            "details": [named],
            "help": 'did you mean `fetchloom --json --progress "<name>" path -- iris`?',
        }]}
        response = subprocess.CompletedProcess([], 2, json.dumps(answer), "")
        with patch.object(fetchloom, "_WINDOWS", False), patch.object(fetchloom, "_program", return_value="fetchloom"), \
             patch.object(fetchloom, "_call", return_value=response):
            with self.assertRaises(fetchloom.Error) as raised:
                fetchloom.path("irs", project)
        call = f"fetchloom.path(\"iris\", project=\"{project}\")"
        self.assertEqual((raised.exception.help, raised.exception.details), (f"did you mean `{call}`?", []))

    def test_a_folder_holding_a_double_dash_is_named_as_fetchloom_names_it(self):
        # the `--` the helper puts before names is the one after the folder, not one inside it
        project = "a -- b"
        answer = {"status": "error", "warnings": [], "errors": [{
            "kind": "usage",
            "message": 'data.toml has no dataset called "irs"',
            "details": [],
            "help": 'did you mean `fetchloom --json --progress "-C=a -- b" path -- iris`?',
        }]}
        response = subprocess.CompletedProcess([], 2, json.dumps(answer), "")
        with patch.object(fetchloom, "_WINDOWS", False), patch.object(fetchloom, "_program", return_value="fetchloom"), \
             patch.object(fetchloom, "_call", return_value=response):
            with self.assertRaises(fetchloom.Error) as raised:
                fetchloom.path("irs", project)
        call = f"fetchloom.path(\"iris\", project=\"{project}\")"
        self.assertEqual(raised.exception.help, f"did you mean `{call}`?")

    def test_a_windows_folder_without_a_project_is_named_as_fetchloom_names_it(self):
        for project, given in [(r"C:\data\R&D", '-C "<folder>"'), (r"C:\data\study", '"-C=C:\\data\\study"')]:
            with self.subTest(project=project), patch.object(fetchloom, "_WINDOWS", True):
                self.assertIn(f"or run `fetchloom {given} add <link>` to start a project in ",
                              fetchloom._no_project(project))

    def test_a_withheld_folder_a_command_still_shows_is_named_word_for_word(self):
        # in a warning too, and with a flag the helper sets left in the name as it is
        folder = r"C:\data\R&D -C"
        named = rf"<folder> is {folder}, which no command here can hold safely"
        refused = {"kind": "place.kept", "message": "data/iris/iris.csv has changed, so it stays", "details": [named],
                   "help": 'run `fetchloom -C "<folder>" sync --force`'}
        answer = {"status": "error", "errors": [refused], "warnings": [refused]}
        response = subprocess.CompletedProcess([], 1, json.dumps(answer), "")
        for project, cwd, help, details in [
            (folder, r"C:\work", 'run `fetchloom -C "<folder>" sync --force`', [named]),
            (".", folder, "run `fetchloom sync --force`", []),
        ]:
            with self.subTest(project=project):
                with patch.object(fetchloom, "_WINDOWS", True), patch.object(fetchloom, "_program", return_value="fetchloom"), \
                     patch.object(fetchloom, "_call", return_value=response), patch.object(fetchloom.os, "getcwd", return_value=cwd):
                    with self.assertWarns(UserWarning) as warned, self.assertRaises(fetchloom.Error) as raised:
                        fetchloom.sync(project, strict=True)
                self.assertEqual(str(warned.warning), "; ".join(["data/iris/iris.csv has changed, so it stays", *details, help]))
                self.assertEqual((raised.exception.details, raised.exception.help), (details, help))

    def test_a_script_outside_its_project_is_told_to_pass_project(self):
        missing = "there is no data.toml in this folder or any folder above it"
        start = "run `fetchloom add <link>` to start a project here"
        elsewhere = os.path.abspath("elsewhere")
        for kind, call, message, help, shown in [
            (
                "project.not_found",
                lambda: fetchloom.path("processed"),
                missing,
                start,
                "give project= the folder that holds data.toml, "
                f"or run `fetchloom add <link>` to start a project in {os.getcwd()}",
            ),
            (
                "project.not_found",
                lambda: fetchloom.sync("elsewhere"),
                f"{missing} inside the git repository at /work",
                f"{start}, or give -C the folder of a project outside this repository, "
                "as in `fetchloom -C <folder> <command>`",
                "give project= the folder that holds data.toml, "
                f"or run `fetchloom -C=elsewhere add <link>` to start a project in {elsewhere}",
            ),
            (
                "project.invalid",
                lambda: fetchloom.path("processed", "elsewhere"),
                "data.toml is not valid TOML: unclosed table, expected `]`",
                "fix that line, then run `fetchloom --json --progress -C=elsewhere path -- processed` again",
                "fix that line, then run `fetchloom -C=elsewhere path processed` again",
            ),
        ]:
            answer = {
                "status": "error",
                "errors": [{"kind": kind, "message": message, "details": [], "help": help}],
                "warnings": [],
            }
            response = subprocess.CompletedProcess([], 50, json.dumps(answer), "")
            with self.subTest(kind=kind, message=message):
                with patch.object(fetchloom, "_program", return_value="fetchloom"):
                    with patch.object(fetchloom, "_call", return_value=response):
                        with self.assertRaises(fetchloom.Error) as raised:
                            call()
                self.assertEqual((raised.exception.message, raised.exception.help), (message, shown))

    def test_help_names_the_keywords_a_python_caller_sets(self):
        # help is written for a person at a terminal; a command in backticks stays one they type
        for helper, help, shown in [
            (
                "get",
                "add --force to replace it, or choose another name with -o",
                "pass force=True to replace it, or choose another name with the path argument",
            ),
            (
                "get",
                "choose another folder with --dir, or empty this one",
                "choose another folder with the folder argument, or empty this one",
            ),
            (
                "get",
                "check the hash given to --sha256, or ask the file's owner which bytes are right",
                "check the hash given to the sha256 argument, or ask the file's owner which bytes are right",
            ),
            (
                "get",
                "if you trust the file, raise FETCHLOOM_ARCHIVE_RATIO, or archive_ratio in the settings file. "
                "otherwise leave out --decompress to keep the file packed",
                "if you trust the file, raise FETCHLOOM_ARCHIVE_RATIO, or archive_ratio in the settings file. "
                "otherwise leave out decompress=True to keep the file packed",
            ),
            (
                "get",
                "name the file inside it, as in `-o results/iris.csv`",
                "name the file inside it, as in `path='results/iris.csv'`",
            ),
            (
                "get",
                "name the file inside it, as in `--output=results/iris.csv`",
                "name the file inside it, as in `path='results/iris.csv'`",
            ),
            (
                "get",
                "unpack it into a folder with `--dir=flowers`",
                "unpack it into a folder with `folder='flowers'`",
            ),
            (
                "get",
                "replace it with `--force -o data.csv`",
                "replace it with `force=True, path='data.csv'`",
            ),
            (
                "get",
                "check the connection and run `fetchloom get --output=u.csv -- https://example.org/u.csv` again",
                "check the connection and run `fetchloom get --output=u.csv https://example.org/u.csv` again",
            ),
            (
                "get",
                "run it again without --offline to download it once. "
                "after that, `fetchloom get <link> --offline` reuses it",
                "run it again without offline=True to download it once. "
                "after that, `fetchloom get <link> --offline` reuses it",
            ),
            (
                "sync",
                "add --yes to download it without being asked, or --locked-ish words stay",
                "pass yes=True to download it without being asked, or --locked-ish words stay",
            ),
            (
                "sync",
                "give -C a folder that exists and that you may open",
                "give the project argument a folder that exists and that you may open",
            ),
            (
                "path",
                "give -C a folder that exists and that you may open",
                "give the project argument a folder that exists and that you may open",
            ),
            ("path", "add --force to replace it", "add --force to replace it"),
        ]:
            answer = {
                "status": "error",
                "errors": [{"kind": "usage", "message": "refused", "details": [], "help": help}],
                "warnings": [],
            }
            response = subprocess.CompletedProcess([], 2, json.dumps(answer), "")
            with self.subTest(helper=helper, help=help):
                with patch.object(fetchloom, "_program", return_value="fetchloom"):
                    with patch.object(fetchloom, "_call", return_value=response):
                        with self.assertRaises(fetchloom.Error) as raised:
                            if helper == "get":
                                fetchloom.get("https://example.org/iris.csv", "data.csv")
                            elif helper == "sync":
                                fetchloom.sync()
                            else:
                                fetchloom.path("iris")
                self.assertEqual(raised.exception.help, shown)

    def test_quoted_input_stays_as_typed(self):
        # fetchloom quotes what it was given, which a keyword's name would misquote
        for call, message, shown in [
            (
                lambda: fetchloom.get("--dir=zzz"),
                'found no dataset matching "--dir=zzz"',
                'found no dataset matching "--dir=zzz"',
            ),
            (
                lambda: fetchloom.get("--yes", offline=True),
                'searching for "--yes" needs the internet',
                'searching for "--yes" needs the internet',
            ),
            (lambda: fetchloom.sync(""), "-C needs a value", "the project argument needs a value"),
        ]:
            answer = {
                "status": "error",
                "errors": [{"kind": "usage", "message": message, "details": [], "help": None}],
                "warnings": [],
            }
            response = subprocess.CompletedProcess([], 2, json.dumps(answer), "")
            with self.subTest(message=message):
                with patch.object(fetchloom, "_program", return_value="fetchloom"):
                    with patch.object(fetchloom, "_call", return_value=response):
                        with self.assertRaises(fetchloom.Error) as raised:
                            call()
                self.assertEqual(raised.exception.message, shown)

    def test_messages_details_and_warnings_name_the_keywords_too(self):
        answer = {
            "status": "error",
            "errors": [{
                "kind": "local.not_empty",
                "message": "data.csv already exists, and its bytes are not the ones --sha256 names",
                "details": ["--sha256 names 000000000000, data.csv holds d144ff83495e"],
                "help": "check the hash first, or add --force to replace the file",
            }],
            "warnings": [{
                "kind": "archive.packed",
                "message": "x.csv holds the archive x.zip",
                "details": [],
                "help": "use `--dir x` to unpack it into a folder",
            }],
        }
        response = subprocess.CompletedProcess([], 50, json.dumps(answer), "")
        with patch.object(fetchloom, "_program", return_value="fetchloom"):
            with patch.object(fetchloom, "_call", return_value=response):
                with self.assertWarns(UserWarning) as warned:
                    with self.assertRaises(fetchloom.Error) as raised:
                        fetchloom.get("https://example.org/x.zip", "x.csv", sha256="0" * 64)
        self.assertEqual(
            str(warned.warning),
            "x.csv holds the archive x.zip; use `folder='x'` to unpack it into a folder",
        )
        self.assertEqual(
            str(raised.exception),
            "local.not_empty: data.csv already exists, and its bytes are not the ones the sha256 argument names\n"
            "  the sha256 argument names 000000000000, data.csv holds d144ff83495e\n"
            "  help: check the hash first, or pass force=True to replace the file",
        )
        self.assertEqual((raised.exception.kind, raised.exception.code), ("local.not_empty", 50))

    def test_control_and_bidi_characters_are_written_as_escapes_as_the_cli_writes_them(self):
        # a name in a cloned project's data.toml or a server's error text, which json gives back raw
        raw = "a\u001b]0;title\u0007b\u202eexe.txt\tc\u0085"
        escaped = "a\\u{1b}]0;title\\u{7}b\\u{202e}exe.txt\\tc\\u{85}"
        said = {"kind": "usage", "message": f"no dataset called {raw}", "details": [f"near {raw}"],
                "help": f"check {raw}"}
        answer = {"status": "error", "errors": [said], "warnings": [{**said, "kind": "cache.note"}]}
        response = subprocess.CompletedProcess([], 2, json.dumps(answer), "")
        with patch.object(fetchloom, "_program", return_value="fetchloom"):
            with patch.object(fetchloom, "_call", return_value=response):
                with self.assertWarns(UserWarning) as warned, self.assertRaises(fetchloom.Error) as raised:
                    fetchloom.path("iris")
        error = raised.exception
        self.assertEqual((error.message, error.details, error.help),
                         (f"no dataset called {escaped}", [f"near {escaped}"], f"check {escaped}"))
        self.assertEqual(str(warned.warning), f"no dataset called {escaped}; check {escaped}")

    def test_a_guessed_call_escapes_the_project_it_names(self):
        project = "p\u202eq"
        answer = {"status": "error", "warnings": [], "errors": [{
            "kind": "usage", "message": 'data.toml has no dataset called "irs"', "details": [],
            "help": f'did you mean `fetchloom --json --progress "-C={project}" path -- iris`?',
        }]}
        response = subprocess.CompletedProcess([], 2, json.dumps(answer), "")
        with patch.object(fetchloom, "_WINDOWS", False), patch.object(fetchloom, "_program", return_value="fetchloom"), \
             patch.object(fetchloom, "_call", return_value=response):
            with self.assertRaises(fetchloom.Error) as raised:
                fetchloom.path("irs", project)
        self.assertNotIn("\u202e", raised.exception.help)
        self.assertIn("\\u{202e}", raised.exception.help)

    def test_an_error_without_details_or_help_is_one_line(self):
        self.assertEqual(str(fetchloom.Error("usage", "no data.toml here")), "usage: no data.toml here")
        self.assertEqual(
            str(fetchloom.Error(None, "fetchloom exited with code 9 without a JSON answer. it said: nothing", code=9)),
            "fetchloom exited with code 9 without a JSON answer. it said: nothing",
        )

    def test_an_error_survives_pickling(self):
        error = fetchloom.Error("usage", "no data.toml here", ["looked in /p"], "run `fetchloom add`", 2)
        copy = pickle.loads(pickle.dumps(error))
        self.assertEqual((copy.kind, copy.message, copy.details, copy.help, copy.code),
                         ("usage", "no data.toml here", ["looked in /p"], "run `fetchloom add`", 2))
        self.assertEqual(str(copy), str(error))

    def test_a_partial_sync_raises_with_what_it_placed_and_what_waits(self):
        # a pipeline can go on with what was placed without reading the english of the details
        result = {"project": "p", "datasets": ["keep", "zen"], "waiting": ["gone"]}
        answer = {
            "status": "error",
            "result": result,
            "errors": [{
                "kind": "reference.unresolved",
                "message": "127.0.0.1 has nothing at http://127.0.0.1/gone.csv (404)",
                "details": ["placed keep, zen, whose files are all on this machine", "gone waits for files this run could not get"],
                "help": None,
            }],
            "warnings": [],
        }
        response = subprocess.CompletedProcess([], 10, json.dumps(answer), "")
        with patch.object(fetchloom, "_program", return_value="fetchloom"):
            with patch.object(fetchloom, "_call", return_value=response):
                with self.assertRaises(fetchloom.Error) as raised:
                    fetchloom.sync("p")
        self.assertEqual(raised.exception.result, result)
        self.assertEqual(pickle.loads(pickle.dumps(raised.exception)).result, result)
        self.assertIsNone(fetchloom.Error("usage", "refused").result)

    def mistyped(self, call, help):
        """the help of the :class:`fetchloom.Error` ``call`` raises when fetchloom answers a
        mistyped name or link with ``help``."""
        answer = {
            "status": "error",
            "errors": [{"kind": "usage", "message": "refused", "details": [], "help": help}],
            "warnings": [],
        }
        response = subprocess.CompletedProcess([], 2, json.dumps(answer), "")
        with patch.object(fetchloom, "_WINDOWS", False), patch.object(fetchloom, "_program", return_value="fetchloom"):
            with patch.object(fetchloom, "_call", return_value=response):
                with self.assertRaises(fetchloom.Error) as raised:
                    call()
        return raised.exception.help

    def test_a_mistyped_name_to_sync_or_link_to_get_is_suggested_as_the_call(self):
        for call, help, shown in [
            (
                lambda: fetchloom.sync("study", names="irs", offline=True),
                "did you mean `fetchloom --json --progress -C=study sync --offline -- iris`?",
                'did you mean `fetchloom.sync("study", names="iris", offline=True)`?',
            ),
            (
                lambda: fetchloom.sync(names=["irs", "penguins"]),
                "did you mean `fetchloom --json --progress -C=. sync -- iris penguins`?",
                'did you mean `fetchloom.sync(names=["iris", "penguins"])`?',
            ),
            (
                lambda: fetchloom.get("zenodo.org/records/3608990", "py-iris.csv", yes=True),
                "did you mean `fetchloom --json --progress -C=. get --output=py-iris.csv --yes -- "
                "https://zenodo.org/records/3608990`? a link starts with https://",
                'did you mean `fetchloom.get("https://zenodo.org/records/3608990", "py-iris.csv", yes=True)`? '
                "a link starts with https://",
            ),
            (
                lambda: fetchloom.get("zenodo.org/records/1?download=1", folder="out"),
                'did you mean `fetchloom --json --progress -C=. get --dir=out -- "https://zenodo.org/records/1?download=1"`?',
                'did you mean `fetchloom.get("https://zenodo.org/records/1?download=1", folder="out")`?',
            ),
        ]:
            with self.subTest(help=help):
                self.assertEqual(self.mistyped(call, help), shown)

    def test_a_backtick_in_the_project_folder_still_gives_the_call(self):
        folder = "/work/back`id`tick"
        help = f"did you mean `fetchloom --json --progress '-C={folder}' path -- iris`?"
        call = f'fetchloom.path("iris", project="{folder}")'
        self.assertEqual(self.mistyped(lambda: fetchloom.path("irs", folder), help), f"did you mean `{call}`?")

    def test_help_says_what_a_python_caller_does_for_flags_no_helper_takes(self):
        for call, help, shown in [
            (
                lambda: fetchloom.get("https://example.org/login.csv", "l.csv"),
                "open it in a browser, else look for a download or raw link. if the page itself is the data, add --web-page",
                "open it in a browser, else look for a download or raw link. if the page itself is the data, "
                "run `fetchloom get --web-page` at a terminal, as get() has no keyword for it",
            ),
            (
                lambda: fetchloom.sync(yes=True),
                "to keep the pinned bytes, someone who has them runs `fetchloom push --to <folder>`, "
                "then you run this command again with `--mirror <folder>`.",
                "to keep the pinned bytes, someone who has them runs `fetchloom push --to <folder>`, "
                "then you run this command again with the FETCHLOOM_MIRRORS variable set to <folder>.",
            ),
        ]:
            with self.subTest(help=help):
                self.assertEqual(self.mistyped(call, help), shown)


def standing_in(child):
    """``subprocess.Popen`` running python with the code ``child`` in place of fetchloom, with
    the arguments the helper gives it."""
    popen = subprocess.Popen

    def start(argv, **options):
        return popen([sys.executable, "-c", child, *argv[1:]], **options)

    return start


class Progress(unittest.TestCase):
    def test_progress_reaches_python_stderr_while_fetchloom_runs(self):
        with socket.create_server(("127.0.0.1", 0)) as listener:
            # it says a progress line, then waits until the test has read that line from
            # sys.stderr before it answers, which it could not if the line came at the end
            child = (
                "import json, socket, sys\n"
                f"told = socket.create_connection(('127.0.0.1', {listener.getsockname()[1]}), timeout=30)\n"
                "print('Downloading big.bin - 1.9 MiB', file=sys.stderr, flush=True)\n"
                "told.recv(1)\n"
                "result = {'path': ' '.join(sys.argv[1:])}\n"
                "print(json.dumps({'status': 'ok', 'result': result, 'warnings': []}))\n"
            )

            class Watched(io.StringIO):
                def write(self, text):
                    if "Downloading" in text:
                        connection, _ = listener.accept()
                        with connection:
                            connection.sendall(b"!")
                    return super().write(text)

            with patch.object(fetchloom, "_program", return_value="fetchloom"):
                with patch.object(fetchloom.subprocess, "Popen", side_effect=standing_in(child)) as popen:
                    with patch.object(fetchloom.sys, "stderr", Watched()) as shown:
                        answer = fetchloom.path("big", "p")
        self.assertEqual(answer, Path("--json --progress -C=p path -- big"))
        self.assertEqual(shown.getvalue(), "Downloading big.bin - 1.9 MiB\n")
        self.assertEqual(popen.call_args.kwargs["stdin"], subprocess.DEVNULL)

    def test_a_crash_says_only_the_last_lines_fetchloom_said(self):
        child = (
            "import sys\n"
            "for number in range(1000):\n"
            "    print(f'line {number}', file=sys.stderr)\n"
            "sys.exit(101)\n"
        )
        closed = io.StringIO()
        closed.close()

        class Broken(io.StringIO):
            def write(self, text):
                raise BrokenPipeError(32, "Broken pipe")

        # a script under pythonw has no stderr, and one may close it or pipe it to a reader that
        # left: every line is still read, or fetchloom would hang once the pipe filled
        for stderr, case in [(io.StringIO(), "shown"), (None, "none"), (closed, "closed"), (Broken(), "broken")]:
            with self.subTest(stderr=case):
                with patch.object(fetchloom, "_program", return_value="fetchloom"):
                    with patch.object(fetchloom.subprocess, "Popen", side_effect=standing_in(child)):
                        with patch.object(fetchloom.sys, "stderr", stderr):
                            with self.assertRaises(fetchloom.Error) as raised:
                                fetchloom.sync("p")
                if case == "shown":
                    self.assertEqual(stderr.getvalue().splitlines(), [f"line {number}" for number in range(1000)])
                self.assertEqual((raised.exception.kind, raised.exception.code), (None, 101))
                message = raised.exception.message
                self.assertTrue(message.startswith("fetchloom exited with code 101 without a JSON answer. it said: "), message)
                self.assertTrue(message.endswith("line 999"), message)
                self.assertNotIn("line 0\n", message)

    def test_an_interrupt_stops_fetchloom_before_it_goes_on(self):
        # as a notebook's stop button interrupts python while fetchloom downloads
        start = standing_in("import sys, time\ntime.sleep(60)\nsys.exit(7)\n")
        started = []

        def interrupted(argv, **options):
            process = start(argv, **options)
            started.append(process)

            def wait(timeout=None):
                raise KeyboardInterrupt

            process.wait = wait
            return process

        with patch.object(fetchloom, "_program", return_value="fetchloom"):
            with patch.object(fetchloom.subprocess, "Popen", side_effect=interrupted):
                with self.assertRaises(KeyboardInterrupt):
                    fetchloom.sync("p")
        # left running, the stand-in would end on its own a minute later with code 7
        killed = 1 if os.name == "nt" else -signal.SIGKILL
        self.assertEqual(subprocess.Popen.wait(started[0], timeout=60), killed)


class PublicNames(unittest.TestCase):
    def test_dir_shows_the_helpers_but_not_the_modules_they_use(self):
        shown = dir(fetchloom)
        self.assertIn("sync", shown)
        hidden = [name for name in shown if name.startswith("_") or inspect.ismodule(getattr(fetchloom, name))]
        self.assertEqual(hidden, [])

    def test_the_version_is_the_installed_packages(self):
        with tempfile.TemporaryDirectory() as directory:
            installed = Path(directory) / "fetchloom-9.9.9.dist-info"
            installed.mkdir()
            (installed / "METADATA").write_text("Metadata-Version: 2.1\nName: fetchloom\nVersion: 9.9.9\n", encoding="utf-8")
            with patch.object(sys, "path", [directory, *sys.path]):
                self.assertEqual(fetchloom.__version__, "9.9.9")


class ProgramDiscovery(unittest.TestCase):
    def locate(self, package, binaries, fallback=None, windows=False):
        root = Path.cwd() / "discovery"
        name = "fetchloom.exe" if windows else "fetchloom"
        available = {root / folder / name for folder in binaries}

        def scripts(key, scheme=None, vars=None):
            self.assertEqual(key, "scripts")
            folder = "user" if scheme else "base" if vars else "interpreter"
            return str(root / folder)

        def on_path(on_windows):
            # PATH holds the fallback under the program names of this platform alone
            return fallback if on_windows == windows else None

        with patch.object(fetchloom, "__file__", str(root / package / "__init__.py")):
            with patch.object(fetchloom.sysconfig, "get_path", side_effect=scripts):
                with patch.object(fetchloom, "_runnable", lambda program: Path(program) in available):
                    with patch.object(fetchloom, "_on_path", side_effect=on_path):
                        return fetchloom._program(windows)

    def executable(self, folder, windows=False):
        return str(Path.cwd() / "discovery" / folder / ("fetchloom.exe" if windows else "fetchloom"))

    def test_the_program_installed_with_the_package_comes_first(self):
        # where an installer put the package, the folders holding a program, and the one run
        for windows, package, binaries, found in [
            # --target keeps the scripts in bin beside the package
            (False, "target/fetchloom", ["target/bin", "interpreter", "user"], "target/bin"),
            # --prefix, a venv and --user keep them in bin beside lib, under the folder each
            # interpreter names for itself or none
            (False, "prefix/lib/python3.12/site-packages/fetchloom", ["prefix/bin", "interpreter"], "prefix/bin"),
            (False, "prefix/lib64/python3.12/site-packages/fetchloom", ["prefix/bin", "interpreter"], "prefix/bin"),
            (False, "prefix/lib/pypy3.10/site-packages/fetchloom", ["prefix/bin", "interpreter"], "prefix/bin"),
            (False, "prefix/lib/site-packages/fetchloom", ["prefix/bin", "interpreter"], "prefix/bin"),
            (False, "usr/lib/python3/dist-packages/fetchloom", ["usr/bin", "interpreter"], "usr/bin"),
            # windows keeps them in Scripts beside Lib, and beside site-packages for --user
            (True, "prefix/Lib/site-packages/fetchloom", ["prefix/Scripts", "interpreter"], "prefix/Scripts"),
            (True, "Python/Python312/site-packages/fetchloom", ["Python/Python312/Scripts", "interpreter"],
             "Python/Python312/Scripts"),
            # a site-packages outside lib names no bin, so none is guessed above it
            (False, "vendor/site-packages/fetchloom", ["bin", "interpreter"], "interpreter"),
            # then the interpreter's own scripts, its base interpreter's and the user's
            (False, "source/fetchloom", ["interpreter", "base", "user"], "interpreter"),
            (False, "source/fetchloom", ["base", "user"], "base"),
            (True, "source/fetchloom", ["user"], "user"),
        ]:
            with self.subTest(package=package, binaries=binaries):
                self.assertEqual(self.locate(package, binaries, windows=windows), self.executable(found, windows))

    def test_path_fallback_remains_available(self):
        for windows in [False, True]:
            with self.subTest(windows=windows):
                self.assertEqual(self.locate("source/fetchloom", [], "from-path", windows), "from-path")

    def test_missing_program_points_at_the_install_steps(self):
        with self.assertRaises(FileNotFoundError) as raised:
            self.locate("source/fetchloom", [])
        self.assertEqual(
            str(raised.exception),
            "the fetchloom program is missing: install it as "
            "https://github.com/nikhil-yn-aix/fetchloom#install says, or put it on PATH",
        )

    def test_path_is_searched_in_its_absolute_folders_alone(self):
        # a cloned project may hold a program called fetchloom, which a search of the working
        # folder, a relative entry or an empty one would run
        name = "fetchloom.exe" if fetchloom.sys.platform == "win32" else "fetchloom"
        with tempfile.TemporaryDirectory() as root:
            clone, installed = Path(root, "clone"), Path(root, "installed")
            for folder in [clone, installed]:
                folder.mkdir()
                (folder / name).write_text("")
                (folder / name).chmod(0o755)
            # a helper with no program beside it, as from a source tree, so only PATH is left
            # even where an installed wheel bundles one
            unbundled = str(Path(root, "source", "fetchloom", "__init__.py"))
            here = os.getcwd()
            os.chdir(clone)
            try:
                for entries, found in [([".", "", str(installed)], str(installed / name)), (["."], None)]:
                    environment = {"PATH": os.pathsep.join(entries), "PATHEXT": ".exe"}
                    with self.subTest(entries=entries):
                        with patch.dict(os.environ, environment), \
                             patch.object(fetchloom, "__file__", unbundled), \
                             patch.object(fetchloom.sysconfig, "get_path", return_value=""):
                            if found is None:
                                with self.assertRaises(FileNotFoundError):
                                    fetchloom._program()
                            else:
                                self.assertEqual(fetchloom._program(), found)
            finally:
                os.chdir(here)

    @unittest.skipIf(os.name == "nt", "windows has no executable bit")
    def test_a_program_that_cannot_run_beside_the_package_leaves_the_one_on_path(self):
        with tempfile.TemporaryDirectory() as root:
            beside, installed = Path(root, "source", "bin"), Path(root, "installed")
            for folder in [beside, installed]:
                folder.mkdir(parents=True)
                (folder / "fetchloom").write_text("")
            (beside / "fetchloom").chmod(0o644)
            (installed / "fetchloom").chmod(0o755)
            with patch.dict(os.environ, {"PATH": str(installed)}), \
                 patch.object(fetchloom, "__file__", str(Path(root, "source", "fetchloom", "__init__.py"))), \
                 patch.object(fetchloom.sysconfig, "get_path", return_value=""):
                self.assertEqual(fetchloom._program(), str(installed / "fetchloom"))

    def test_windows_counts_a_path_folder_absolute_only_with_a_drive_or_share_and_a_root(self):
        # as rust's Path::is_absolute reads windows paths, which python 3.12 and 3.13 read apart
        folders = ["\\tools", "C:tools", "tools", "", "C:\\tools", "\\\\lab\\share\\tools", "D:/tools"]
        tried = []

        def is_file(program):
            tried.append(program)
            return False

        with patch.dict(os.environ, {"PATH": ";".join(folders), "PATHEXT": ".EXE"}), \
             patch.object(fetchloom.os.path, "isfile", side_effect=is_file):
            self.assertIsNone(fetchloom._on_path(windows=True))
        self.assertEqual(
            tried,
            ["C:\\tools\\fetchloom.exe", "\\\\lab\\share\\tools\\fetchloom.exe", "D:/tools\\fetchloom.exe"],
        )

    def test_windows_runs_only_fetchloom_exe_never_a_batch_file(self):
        # windows runs a .cmd or .bat through cmd.exe, which would read a link or a path given to
        # it as commands of its own
        present = {"C:\\one\\fetchloom.CMD", "C:\\one\\fetchloom.BAT", "C:\\two\\fetchloom.exe"}
        with patch.dict(os.environ, {"PATH": "C:\\one;C:\\two", "PATHEXT": ".CMD;.BAT;.EXE"}), \
             patch.object(fetchloom.os.path, "isfile", side_effect=lambda program: program in present), \
             patch.object(fetchloom.os, "access", return_value=True):
            self.assertEqual(fetchloom._on_path(windows=True), "C:\\two\\fetchloom.exe")

    def test_user_scripts_follow_the_interpreters_preferred_scheme(self):
        with patch.object(fetchloom.sysconfig, "get_preferred_scheme", return_value="custom_user") as preferred:
            with patch.object(fetchloom.sysconfig, "get_path", return_value="") as get_path:
                # no folder near the package holds one, as when the helper runs from a checkout
                with patch.object(fetchloom, "_runnable", return_value=False), \
                     patch.object(fetchloom, "_on_path", return_value="from-path"):
                    self.assertEqual(fetchloom._program(), "from-path")
        preferred.assert_called_once_with("user")
        get_path.assert_any_call("scripts", "custom_user")


class Launcher(unittest.TestCase):
    """``fl`` and ``python -m fetchloom`` hand everything to the program and return its exit code."""

    # stands in for fetchloom: it reports what it was given, writes to stderr and exits 3
    PROGRAM = (
        "import json, os, sys\n"
        "given = sys.stdin.read()\n"
        "print(json.dumps({'arguments': sys.argv[1:], 'stdin': given, 'process': os.getpid()}))\n"
        "print('said on stderr', file=sys.stderr)\n"
        "sys.exit(3)\n"
    )

    def starters(self):
        module, function = wheel_scripts.SCRIPTS["fl"].split(":")
        # the program found is this python, so no fetchloom build is needed
        found = "import runpy, sys, fetchloom\nfetchloom._program = lambda: sys.executable\n"
        return {
            "fl": f"{found}from {module} import {function}\nsys.exit({function}())\n",
            "python -m fetchloom": f"{found}runpy.run_module('fetchloom', run_name='__main__', alter_sys=True)\n",
        }

    def launch(self, starter, *arguments, stdin=b"", cwd=None):
        environment = dict(os.environ, PYTHONPATH=str(Path(fetchloom.__file__).resolve().parents[1]))
        process = subprocess.Popen(
            [sys.executable, "-c", starter, *arguments],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=environment, cwd=cwd,
        )
        stdout, stderr = process.communicate(stdin, timeout=60)
        return process, stdout, stderr.decode("utf-8")

    def test_arguments_stdin_and_exit_code_pass_through(self):
        # words a shell would act on stay words: no shell stands between the launcher and fetchloom
        arguments = ["two words", "", "--json", "\u00fc", "-", "$(touch ran)", "`touch ran`", "a;b|c&d", ">ran",
                     "'", '"', "%PATH%", "^&", "!x"]
        for name, starter in self.starters().items():
            with self.subTest(name), tempfile.TemporaryDirectory() as folder:
                process, stdout, stderr = self.launch(
                    starter, "-c", self.PROGRAM, *arguments, stdin=b"piped input\n", cwd=folder
                )
                self.assertEqual(os.listdir(folder), [])
                self.assertEqual(process.returncode, 3, stderr)
                report = json.loads(stdout)
                self.assertEqual(report["arguments"], arguments)
                self.assertEqual(report["stdin"], "piped input\n")
                self.assertEqual(stderr.splitlines(), ["said on stderr"])
                if os.name == "posix":
                    # the program took over the launcher's process rather than running under it
                    self.assertEqual(report["process"], process.pid)

    def test_a_missing_program_exits_127_with_the_install_hint(self):
        starter = self.starters()["fl"].replace(
            "fetchloom._program = lambda: sys.executable",
            "def missing():\n    raise FileNotFoundError('the fetchloom program is missing')\n"
            "fetchloom._program = missing",
        )
        process, stdout, stderr = self.launch(starter)
        self.assertEqual(process.returncode, 127)
        self.assertEqual(stdout, b"")
        self.assertEqual(stderr.splitlines(), ["error: the fetchloom program is missing"])

    def running(self, program):
        """the ``fl`` starter with ``program`` found in place of fetchloom."""
        return self.starters()["fl"].replace("lambda: sys.executable", f"lambda: {str(program)!r}")

    def test_a_program_that_cannot_start_exits_126(self):
        with tempfile.TemporaryDirectory() as folder:
            # text, and not marked as a program this user may run
            program = Path(folder, "fetchloom.exe" if os.name == "nt" else "fetchloom")
            program.write_text("not a program\n", encoding="utf-8")
            process, stdout, stderr = self.launch(self.running(program))
        self.assertEqual(process.returncode, 126)
        self.assertEqual(stdout, b"")
        said = f"error: could not run {program}: "
        if os.name == "posix":
            self.assertEqual(stderr.splitlines(), [said + "Permission denied"])
        else:
            self.assertTrue(stderr.startswith(said), stderr)

    @unittest.skipUnless(Path("/proc/self/status").is_file(), "reads the signals a program starts with from /proc")
    def test_fetchloom_starts_with_the_signals_a_shell_gives_it(self):
        # python ignores a broken pipe and an oversized file from its start, and a program it execs
        # would keep both ignored, as no shell leaves them
        process, stdout, stderr = self.launch(self.running(shutil.which("cat")), "/proc/self/status")
        self.assertEqual(process.returncode, 0, stderr)
        status = dict(line.split(":", 1) for line in stdout.decode().splitlines())
        ignored = int(status["SigIgn"], 16)
        for number in [signal.SIGPIPE, signal.SIGXFSZ]:
            with self.subTest(signal=number.name):
                self.assertFalse(ignored & 1 << number - 1)

    @unittest.skipUnless(os.name == "posix", "sends ctrl-c as a posix signal")
    def test_on_windows_fetchloom_runs_as_a_child_that_decides_how_ctrl_c_stops(self):
        # windows has no exec, and ctrl-c reaches the launcher as well as its child: the stand-in
        # passes it to the launcher, which must still return the stand-in's own exit code
        starter = self.starters()["fl"].replace("from ", "sys.platform = 'win32'\nfrom ", 1)
        child = "import os, signal, sys\nos.kill(os.getppid(), signal.SIGINT)\nsys.exit(3)\n"
        process, stdout, stderr = self.launch(starter, "-c", child)
        self.assertEqual(process.returncode, 3, stderr)
        self.assertEqual((stdout, stderr), (b"", ""))
