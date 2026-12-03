import contextlib
import hashlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

import lab
import offline
import run
import stubs
import tools


class Folder(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.work = self.root / "work"
        self.work.mkdir()
        (self.work / "project").mkdir()


class NetworkTests(Folder):
    def stubs(self, **programs):
        """a folder of stand-in programs that print their arguments, a line each, to the file named for them."""
        folder = self.root / "bin"
        folder.mkdir(exist_ok=True)
        for name, exit_code in programs.items():
            (folder / name).write_text(f'#!/bin/sh\necho "{name} $*" >> "{self.root}/calls"\nexit {exit_code}\n')
            (folder / name).chmod(0o755)
        return {"PATH": f"{folder}:/usr/bin:/bin"}

    def test_a_command_runs_in_namespaces_of_its_own_with_the_resolver_hidden_and_keeps_its_arguments(self):
        argv = lab.without_network(["show", "-o", Path("/x y")])
        self.assertEqual(argv[:4], ["unshare", "--net", "--mount", "sh"])
        env = self.stubs(mount=0, ip=0, show=0)
        (self.root / "bin" / "show").write_text('#!/bin/sh\nprintf "%s|" "$@"\n')
        shown = subprocess.run(["sh", *argv[4:]], capture_output=True, text=True, env=env)
        self.assertEqual(shown.stdout, "-o|/x y|")
        calls = (self.root / "calls").read_text().splitlines()
        # mounts stay private first, loopback comes up, the resolver's file and every socket folder there is are hidden
        file_hidden = ["mount --bind /dev/null /etc/resolv.conf"] if Path("/etc/resolv.conf").exists() else []
        self.assertEqual(calls[:2 + len(file_hidden)], ["mount --make-rprivate /", "ip link set lo up", *file_hidden])
        calls = calls[2 + len(file_hidden):]
        hidden = {call.split()[-1] for call in calls}
        sockets = ("/run/systemd/resolve", "/run/nscd", "/var/run/nscd", "/run/avahi-daemon")
        self.assertEqual(hidden, {folder for folder in sockets if Path(folder).is_dir()})
        self.assertTrue(all(call.startswith("mount -t tmpfs tmpfs ") for call in calls))

    def test_a_command_never_runs_when_the_namespace_cannot_be_made_private_or_loopback_cannot_come_up(self):
        for broken in ("mount", "ip"):
            with self.subTest(broken=broken):
                env = self.stubs(**{"mount": int(broken == "mount"), "ip": int(broken == "ip"), "show": 0})
                ran = subprocess.run(["sh", *lab.without_network(["show"])[4:]], capture_output=True, env=env)
                self.assertEqual(ran.returncode, 1)
                self.assertNotIn("show", (self.root / "calls").read_text())
                (self.root / "calls").unlink()

    @unittest.skipUnless(Path("/etc/resolv.conf").exists(), "needs a resolver file to hide")
    def test_a_command_never_runs_when_the_resolver_file_cannot_be_hidden(self):
        env = self.stubs(ip=0, show=0)
        # a mount that takes everything but the bind of the resolver file
        (self.root / "bin" / "mount").write_text(f'#!/bin/sh\necho "mount $*" >> "{self.root}/calls"\ncase "$*" in *--bind*) exit 32;; esac\n')
        (self.root / "bin" / "mount").chmod(0o755)
        ran = subprocess.run(["sh", *lab.without_network(["show"])[4:]], capture_output=True, env=env)
        self.assertEqual(ran.returncode, 1)
        self.assertNotIn("show", (self.root / "calls").read_text())

    def answers(self, entered=("lo",), getent=offline.GETENT_NOT_FOUND, public=offline.CURL_NO_RESOLVER,
                lab_inside=offline.CURL_NO_CONNECTION, lab_outside=0, unshare_error=""):
        """a stand-in for subprocess.run that answers each probe as the namespaces would, with what it was asked."""
        asked, seen, commands = [], [], []

        def probe(argv, **kwargs):
            seen.append(kwargs)
            inside = argv[0] == "unshare"
            command = argv[argv.index(lab.OFFLINE_SCRIPT) + 1:] if inside else argv
            asked.append((inside, command[0], command[-1]))
            commands.append(command)
            if command[0] == "ip":
                listing = "".join(f"{number}: {name}: <UP> mtu 1500\n" for number, name in enumerate(entered, 1))
                return subprocess.CompletedProcess(argv, 1 if unshare_error else 0, listing, unshare_error)
            if command[0] == "getent":
                return subprocess.CompletedProcess(argv, getent, "", "")
            code = {(True, offline.PUBLIC_URL): public, (True, offline.LAB_URL): lab_inside,
                    (False, offline.LAB_URL): lab_outside}[inside, command[-1]]
            return subprocess.CompletedProcess(argv, code, "", "")
        probe.seen, probe.commands = seen, commands
        return probe, asked

    def test_every_probe_runs_in_the_labs_environment_and_curl_ignores_its_config_file(self):
        probe, asked = self.answers()
        with mock.patch.object(lab, "environment", return_value={"CURL_CA_BUNDLE": "/lab/bundle.crt"}):
            offline.block_problems(probe)
        # a clean machine's shell trusts nothing of the lab's, so the positive probe is told the bundle too
        self.assertEqual([kwargs["env"] for kwargs in probe.seen], [{"CURL_CA_BUNDLE": "/lab/bundle.crt"}] * len(asked))
        curls = [command for command in probe.commands if command[0] == "curl"]
        self.assertEqual(len(curls), 3)
        for command in curls:
            self.assertEqual(command[:2], ["curl", "-q"])

    def test_the_block_is_proved_in_parts_the_namespace_then_the_resolver_then_the_connection(self):
        probe, asked = self.answers()
        self.assertEqual(offline.block_problems(probe), [])
        self.assertEqual(asked, [(True, "ip", "show"), (True, "getent", "example.org"), (True, "curl", offline.PUBLIC_URL),
                                 (True, "curl", offline.LAB_URL), (False, "curl", offline.LAB_URL)])
        for changes, said in (
                (dict(unshare_error="unshare: Operation not permitted"), "a command could not enter the offline namespaces: unshare: Operation not permitted"),
                (dict(entered=("lo", "flb-client")), "the offline namespace holds flb-client, lo, not loopback alone"),
                (dict(getent=0), "a public name was not refused by the resolver"),
                # a name that resolved and then failed to connect shows a resolver was reachable
                (dict(public=offline.CURL_NO_CONNECTION), "curl did not fail at the resolver for a public name"),
                (dict(lab_inside=0), "curl did not fail at the connection for the lab server inside the namespace"),
                (dict(lab_inside=offline.CURL_NO_RESOLVER), "curl did not fail at the connection for the lab server inside the namespace"),
                (dict(lab_outside=offline.CURL_NO_CONNECTION), "the lab server does not answer outside the namespace")):
            with self.subTest(said):
                self.assertIn(said, offline.block_problems(self.answers(**changes)[0]))


class ExecuteTests(Folder):
    def test_a_command_runs_in_the_blocked_network_unless_asked_not_to_and_its_exit_and_output_come_back(self):
        tool = tools.Fetchloom("/bin/fetchloom")

        def answering(failure):
            def run_group(argv, stdout, **kwargs):
                stdout.write(b"said\n")
                if failure:
                    raise failure
            return run_group

        for failure, code in ((None, 0), (subprocess.CalledProcessError(20, "x"), 20), (subprocess.TimeoutExpired("x", 1), None)):
            for blocked in (True, False):
                log = self.root / f"{code}-{blocked}.log"
                with self.subTest(code=code, blocked=blocked), mock.patch.object(lab, "run_group", side_effect=answering(failure)) as ran:
                    self.assertEqual(offline.execute(["fetchloom", "sync"], tool, self.work, log, offline=blocked), (code, "said\n"))
                    self.assertEqual(ran.call_args.args[0][:2] == ["unshare", "--net"], blocked)
                    self.assertEqual(ran.call_args.kwargs["cwd"], self.work / "project")


class RestoreTests(Folder):
    def case(self, content=b"abc"):
        digest = hashlib.sha256(content).hexdigest()
        return dict(id="s5", base="s2r", members=[], files=[dict(name="a.bin", sha256=digest, size=3, url="https://lab.flb/r/k/a.bin")])

    def test_each_tool_restores_by_its_own_offline_command_and_a_tool_with_no_cache_is_not_run(self):
        case = self.case()
        self.assertEqual(tools.Fetchloom("/bin/fetchloom").offline(case, self.work), ["/bin/fetchloom", "-q", "--yes", "--offline", "sync"])
        self.assertEqual(tools.Dvc("unused").offline(case, self.work), ["dvc", "checkout"])
        self.assertEqual(tools.Datalad("unused").offline(case, self.work), tools.Datalad("unused").command(case, self.work))
        self.assertEqual(tools.Pooch("unused").offline(case, self.work), tools.Pooch("unused").command(case, self.work))
        for adapter in (tools.Curl, tools.Aria2c):
            self.assertIsNone(adapter("unused").offline(case, self.work), adapter.name)
        with mock.patch.object(tools.Curl, "prepare", side_effect=AssertionError("prepared")):
            self.assertEqual(offline.warm_restore(tools.Curl("unused"), case, self.work, self.root / "log"),
                             dict(status="unsupported", reasons=["keeps no cache to restore from"]))

    def test_a_warm_restore_passes_only_when_it_exits_clean_and_every_file_is_back(self):
        class Restorer(tools.Fetchloom):
            def prepare(self, scenario, workdir):
                """the first project's run, which leaves the second project with no data."""
                (workdir / "project").mkdir(parents=True)

        tool = Restorer("/bin/fetchloom")
        case = self.case()

        def restores(code, content):
            def execute(argv, tool, workdir, log, offline=True):
                place = workdir / "project" / "data" / "files"
                place.mkdir(parents=True)
                (place / "a.bin").write_bytes(content)
                return code, "printed"
            return execute

        for code, content, said in ((0, b"abc", "passed"), (0, b"abd", "failed"), (1, b"abc", "failed")):
            with self.subTest(code=code, content=content), \
                 mock.patch.object(offline, "execute", side_effect=restores(code, content)) as ran:
                result = offline.warm_restore(tool, case, self.work, self.root / "log")
                self.assertEqual(result["status"], said)
                self.assertEqual(ran.call_args.args[0], tool.offline(case, self.work))
                self.assertEqual(result["command"], tool.offline(case, self.work))

    def test_a_mirror_restore_pushes_online_then_syncs_with_an_empty_cache_offline(self):
        steps = []

        class Teammate(tools.Fetchloom):
            def prepare(self, scenario, workdir):
                steps.append("prepare")

            def receive(self, scenario, workdir):
                steps.append("receive")
                (workdir / "project" / "data" / "files").mkdir(parents=True)
                (workdir / "project" / "data" / "files" / "a.bin").write_bytes(b"abc")

        def execute(argv, tool, workdir, log, offline=True):
            steps.append(("offline" if offline else "online", argv[3]))
            return 0, ""

        with mock.patch.object(offline, "execute", side_effect=execute):
            result = offline.mirror_restore(Teammate("/bin/fetchloom"), dict(self.case(), id="s11"), self.work, self.root / "log")
        self.assertEqual(steps, ["prepare", ("online", "push"), "receive", ("offline", "sync")])
        self.assertEqual((result["status"], result["command"][-2:]), ("passed", ["--mirror", str(self.work / "shared")]))
        # a push that fails is a failed check before any restore
        steps.clear()
        with mock.patch.object(offline, "execute", return_value=(2, "no space")):
            result = offline.mirror_restore(Teammate("/bin/fetchloom"), dict(self.case(), id="s11"), self.work, self.root / "log")
        self.assertEqual((result["status"], result["reasons"], steps), ("failed", ["the push failed with exit 2"], ["prepare"]))

    def test_a_dataset_data_lock_does_not_pin_must_fail_offline_naming_the_missing_entry(self):
        class Warm(tools.Fetchloom):
            def prepare(self, scenario, workdir):
                (workdir / "project").mkdir(parents=True)
                (workdir / "project" / "data.toml").write_text('[datasets.files]\nref = "list:files.txt"\n')

        said = "error: offline, and unpinned needs a new entry in data.lock"
        for code, text, status in ((20, said, "passed"), (20, "error: offline, and 3 files are not in the cache", "failed"),
                                   (0, "", "failed"), (None, "", "failed")):
            with self.subTest(code=code, text=text), mock.patch.object(offline, "execute", return_value=(code, text)) as ran:
                result = offline.missing_pin(Warm("/bin/fetchloom"), self.case(), self.work, self.root / "log")
            self.assertEqual(result["status"], status)
        self.assertEqual(ran.call_args.args[0], ["/bin/fetchloom", "--yes", "--offline", "sync"])
        # the project names a link its lock never saw
        self.assertEqual((self.work / "project" / "data.toml").read_text(),
                         '[datasets.files]\nref = "list:files.txt"\n\n[datasets.unpinned]\nref = "https://lab.flb/r/k/a.bin"\n')
        self.assertEqual(result["reasons"], ["exit None, not 20", "the error does not say it needs a new entry in data.lock"])


class RunTests(Folder):
    def test_each_check_is_a_row_with_its_verdict_and_leaves_no_work_folder(self):
        lab_root = self.root / "lab"
        (lab_root / "fs" / "ext4").mkdir(parents=True)
        out = self.root / "out"
        out.mkdir()
        case = dict(id="s5", count=12, size=102400, files=[], members=[])
        results = {offline.WARM: lambda tool, case, workdir, log: dict(status="unsupported" if tool.name == "curl" else "passed", reasons=[]),
                   offline.MIRROR: lambda *args: dict(status="failed", reasons=["exit 1, not 0"]),
                   offline.PIN: lambda *args: (_ for _ in ()).throw(OSError("disk gone"))}
        args = mock.Mock(fetchloom=Path("/bin/fetchloom"), seed=1, out=out)
        meta = dict(commands={})
        with mock.patch.object(lab, "ROOT", lab_root), mock.patch.object(offline.fixtures, "build", return_value=case), \
             mock.patch.object(offline.fixtures, "case_specs", return_value=[dict(id="s5")]), \
             mock.patch.object(offline.fixtures, "prepare_native", side_effect=lambda case, *rest: dict(case, prepared="x")), \
             mock.patch.dict(offline.RESTORES, results), contextlib.redirect_stdout(io.StringIO()):
            (lab_root / "fs" / "ext4" / "work").mkdir()
            failures = offline.measure_checks(args, tools.available("/bin/fetchloom", only=("fetchloom", "curl")), meta)
        rows = [json.loads(line) for line in (out / "runs.jsonl").read_text().splitlines()]
        self.assertEqual([(row["check"], row["tool"], row["status"]) for row in rows],
                         [(offline.WARM, "fetchloom", "passed"), (offline.WARM, "curl", "unsupported"),
                          (offline.MIRROR, "fetchloom", "failed"), (offline.PIN, "fetchloom", "failed")])
        self.assertEqual(rows[3]["reasons"], ["OSError: disk gone"])
        self.assertEqual({(row["kind"], row["quick"], row["count"]) for row in rows}, {("capability", False, 12)})
        self.assertEqual(failures, 2)
        self.assertFalse((lab_root / "fs" / "ext4" / "work").exists())

    def test_a_run_that_cannot_shut_the_network_never_starts(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            (root / "owned.json").write_text("{}")
            argv = ["offline.py", "--fetchloom", "/not-executed", "--out", str(root / "results")]
            with mock.patch.object(sys, "argv", argv), mock.patch.object(lab, "ROOT", root), mock.patch.object(lab, "require_root"), \
                 mock.patch.object(lab, "profile"), stubs.isolated_run(), mock.patch.object(offline, "block_problems", return_value=["a public name was not refused by the resolver"]), \
                 mock.patch.object(run, "metadata", side_effect=AssertionError("the run started")), \
                 contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as stopped:
                offline.main()
        self.assertEqual(stopped.exception.code, 2)


if __name__ == "__main__":
    unittest.main()
