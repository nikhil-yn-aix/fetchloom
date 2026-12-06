import contextlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

import private

MACHINE = private.Machine(homes=("/home/ada",), users=("ada",), hosts=("ada-laptop",), kernel="6.17.9-300.fc44.x86_64",
                          models=("Example CPU 9000", "Example NVMe 2TB"), machine_id="0123456789abcdef0123456789abcdef")


class ScrubTests(unittest.TestCase):
    def test_every_identifier_becomes_a_placeholder_and_the_rest_is_kept(self):
        said = ('{"argv": ["/home/ada/fl-bench-work/bin/fetchloom", "-q", "sync"], '
                '"aws": "aws-cli/2.43.3 Python/3.14.10 Linux/6.17.9-300.fc44.x86_64 exe/x86_64.fedora.44", '
                '"annex": "ada@ada-laptop:/srv/fl-bench/fs/ext4/work", "cpu": "Example CPU 9000", '
                '"disk": "Example NVMe 2TB", "id": "0123456789abcdef0123456789abcdef"}')
        self.assertEqual(json.loads(private.scrub(said, MACHINE)), {
            "argv": ["~/fl-bench-work/bin/fetchloom", "-q", "sync"],
            "aws": "aws-cli/2.43.3 Python/3.14.10 Linux/<kernel> exe/x86_64.fedora.44",
            "annex": "<user>@<host>:/srv/fl-bench/fs/ext4/work", "cpu": "<model>", "disk": "<model>", "id": "<machine-id>"})

    def test_a_name_inside_a_longer_word_or_path_is_left_alone(self):
        for kept in ("adams", "/srv/ada-laptops/x", "/home/adam/x", "nada"):
            self.assertEqual(private.scrub(kept, MACHINE), kept)

    def test_names_that_say_nothing_about_the_machine_are_never_placeholders(self):
        machine = private.machine(env=dict(SUDO_USER="root", USER="ab"), nodename="fedora", release="6.1", home="/root",
                                  homes={}, read=lambda path: "", models=())
        self.assertEqual((machine.users, machine.hosts, machine.homes), ((), (), ()))


class OtherSystemsTests(unittest.TestCase):
    def test_a_name_in_other_case_is_replaced_and_any_windows_home_is_found(self):
        found = private.Machine(homes=("/home/nikhil",), users=("nikhil",), hosts=(), kernel="6.1.0-test", models=(), machine_id="")
        self.assertEqual(private.scrub("/mnt/c/Users/Nikhil/src and by NIKHIL", found), "/mnt/c/Users/<user>/src and by <user>")
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder) / "runs.jsonl").write_text(
                json.dumps(dict(wsl="/mnt/d/Users/José/x", windows="C:\\Users\\Grace\\fetchloom.exe"), ensure_ascii=False) + "\n"
                + json.dumps(dict(case="ext4/home/s4", lab="/srv/fl-bench/live-work/home/hf")) + "\n", encoding="utf-8")
            self.assertEqual([line.split(": ", 1)[1] for line in private.leaks(folder, found)], ["/mnt/d/Users/José"])
            (Path(folder) / "runs.jsonl").write_text(json.dumps(dict(windows="C:\\Users\\Grace\\fetchloom.exe")) + "\n")
            self.assertEqual(len(private.leaks(folder, found)), 1)

    def test_records_are_written_without_escaping_names(self):
        import run
        found = private.Machine(homes=(), users=("josé",), hosts=(), kernel="6.1.0-test", models=(), machine_id="")
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(private, "this_machine", return_value=found):
            run.append(Path(folder) / "runs.jsonl", dict(by="josé"))
            self.assertEqual(json.loads((Path(folder) / "runs.jsonl").read_text(encoding="utf-8")), dict(by="<user>"))


class SealTests(unittest.TestCase):
    def results(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = Path(folder.name)
        (root / "meta.json").write_text('{"aws": "Linux/6.17.9-300.fc44.x86_64"}\n')
        (root / "000001.log").write_text("cloned to /home/ada/x by ada@ada-laptop\n")
        (root / "references" / "zenodo").mkdir(parents=True)
        (root / "references" / "zenodo" / "notes.json").write_text('{"by": "ada"}\n')
        return root

    def test_sealing_cleans_the_records_and_logs_but_never_downloaded_data(self):
        root = self.results()
        self.assertEqual(private.seal(root, MACHINE), [])
        self.assertEqual((root / "meta.json").read_text(), '{"aws": "Linux/<kernel>"}\n')
        self.assertEqual((root / "000001.log").read_text(), "cloned to ~/x by <user>@<host>\n")
        self.assertEqual((root / "references" / "zenodo" / "notes.json").read_text(), '{"by": "ada"}\n')
        self.assertEqual(private.leaks(root, MACHINE), [])

    def test_a_home_no_one_named_is_still_found(self):
        root = self.results()
        (root / "runs.jsonl").write_text('{"cwd": "/home/grace/work", "case": "ext4/home/s4", "env": "/srv/fl-bench/live-work/home/hf"}\n'
                                          '{"case": "ext4/home/s1", "HOME": "~/home/x"}\n')
        self.assertEqual(private.seal(root, MACHINE), [f"{root / 'runs.jsonl'}:1: /home/grace"])

    def test_the_command_line_seals_a_folder_and_fails_while_anything_remains(self):
        root = self.results()
        (root / "runs.jsonl").write_text('{"cwd": "/home/grace/work"}\n')
        with mock.patch.object(private, "machine", return_value=MACHINE), contextlib.redirect_stderr(io.StringIO()) as said:
            self.assertEqual(private.main([str(root)]), 1)
            (root / "runs.jsonl").write_text("{}\n")
            self.assertEqual(private.main([str(root)]), 0)
        self.assertIn("/home/grace", said.getvalue())

    def test_the_script_runs_on_its_own(self):
        root = self.results()
        for path in private.records(root):
            path.write_text("{}\n")
        result = subprocess.run([sys.executable, str(Path(private.__file__)), str(root)], capture_output=True, text=True,
                                env=dict(os.environ, PYTHONDONTWRITEBYTECODE="1"))
        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
