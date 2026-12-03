import argparse
import contextlib
from email.utils import formatdate
import errno
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
from types import SimpleNamespace
import unittest
from unittest import mock
import urllib.error
import urllib.request

import fixtures
import lab
import stubs
import live
import run
import tools


class LabPathTests(unittest.TestCase):
    def paths(self, **settings):
        env = {key: value for key, value in os.environ.items()
               if key not in ("FL_BENCH_ROOT", "FL_BENCH_VENV")}
        env.update(settings)
        probe = """import json, tempfile
from pathlib import Path
import lab, live, tools
with tempfile.TemporaryDirectory() as folder:
    work = Path(folder)
    pooch = tools.Pooch("fetchloom").command(dict(id="s1", files=[]), work)[0]
    zenodo = live.command("zenodo_get", dict(native="1", select=[]), work, "fetchloom")[0]
    print(json.dumps([str(lab.ROOT), lab.environment()["TMPDIR"],
                      lab.environment()["PATH"].split(":")[0], pooch, live.PYTHON, zenodo]))
"""
        return json.loads(subprocess.check_output([sys.executable, "-c", probe],
                                                  cwd=Path(lab.__file__).parent, env=env, text=True))

    def test_lab_paths_default_to_the_documented_locations(self):
        self.assertEqual(self.paths(), ["/srv/fl-bench", "/srv/fl-bench/scratch",
                                        "/opt/fl-bench/venv/bin", "/opt/fl-bench/venv/bin/python",
                                        "/opt/fl-bench/venv/bin/python", "/opt/fl-bench/venv/bin/zenodo_get"])

    def test_lab_paths_follow_the_environment_overrides(self):
        self.assertEqual(self.paths(FL_BENCH_ROOT="/data/lab", FL_BENCH_VENV="/data/venv"),
                         ["/data/lab", "/data/lab/scratch", "/data/venv/bin",
                          "/data/venv/bin/python", "/data/venv/bin/python", "/data/venv/bin/zenodo_get"])

    def test_lab_path_aliases_resolve_before_lifecycle_and_output_checks(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            actual = root / "actual"
            actual.mkdir()
            alias = root / "alias"
            alias.symlink_to(actual, target_is_directory=True)
            paths = self.paths(FL_BENCH_ROOT=str(alias), FL_BENCH_VENV=str(alias / "venv"))
            self.assertEqual(paths[0], str(actual))
            self.assertEqual(paths[1], str(actual / "scratch"))
            self.assertEqual(paths[2], str(actual / "venv" / "bin"))
            self.assertTrue((alias / "results").resolve().is_relative_to(Path(paths[0])))


class FixtureTests(unittest.TestCase):
    def test_seed_controls_entropy(self):
        a = fixtures.content(17, "a", 4096)
        self.assertEqual(len(a), 4096)
        self.assertEqual(a, fixtures.content(17, "a", 4096))
        self.assertNotEqual(a, fixtures.content(18, "a", 4096))
        self.assertNotEqual(a, fixtures.content(17, "b", 4096))
        self.assertGreater(len(set(a)), 240)

    def test_each_scenario_runs_on_the_links_of_the_design(self):
        cases = fixtures.case_specs(list(lab.PROFILES), fixtures.ALL_SCENARIOS, False)
        self.assertEqual(sorted((c["id"], c["profile"]) for c in cases),
                         sorted([("s1", "home"), ("s1", "poor"), ("s2r", "home"), ("s2r", "poor"), ("s3", "lan"),
                                 ("s4", "home"), ("s5", "lan"), ("s6", "lan"), ("s7", "home"), ("s8", "home"),
                                 ("s10", "home"), ("s11", "lan"), ("s12", "home"), ("s13", "local"), ("s14", "poor")]))
        sized = {(c["id"], c["profile"]): (c["count"], c["size"]) for c in cases}
        self.assertEqual(sized["s1", "home"], (1, 256 * 1024 * 1024))
        # the poor link's sizes come from the runs measured on its loss
        self.assertEqual(sized["s1", "poor"], (1, 4 * 1024 * 1024))
        self.assertEqual(sized["s7", "home"], sized["s1", "home"])
        self.assertEqual(sized["s10", "home"], sized["s1", "home"])
        self.assertEqual(sized["s14", "poor"], sized["s1", "poor"])
        self.assertEqual(sized["s2r", "home"], (1000, 102400))
        self.assertEqual(sized["s2r", "poor"], (50, 102400))
        self.assertEqual(sized["s3", "lan"], (10000, 4096))
        self.assertEqual(sized["s12", "home"], (1000, 102400))
        self.assertEqual(sized["s11", "lan"], (1000, 102400))
        # 2 GiB in 1,000 files
        self.assertEqual(sized["s13", "local"], (1000, 2 * 1024 * 1024))
        # a pilot over its hours shrinks the poor link alone, the same for every tool
        shrunk = {(c["id"], c["profile"]): (c["count"], c["size"]) for c in fixtures.case_specs(["poor", "home"], ["s1", "s2r"], False, .5)}
        self.assertEqual(shrunk, {("s1", "poor"): (1, 2 * 1024 * 1024), ("s2r", "poor"): (25, 102400),
                                  ("s1", "home"): sized["s1", "home"], ("s2r", "home"): sized["s2r", "home"]})
        # a broken download keeps its whole file in a smoke run
        quick = {(c["id"], c["profile"]): c["size"] for c in fixtures.case_specs(list(lab.PROFILES), ["s1", "s7", "s10", "s14"], True)}
        self.assertEqual(quick, {("s1", "home"): 2 * 1024 * 1024, ("s1", "poor"): 2 * 1024 * 1024,
                                 ("s7", "home"): 256 * 1024 * 1024, ("s10", "home"): 256 * 1024 * 1024,
                                 ("s14", "poor"): 4 * 1024 * 1024})

    def test_the_second_project_and_the_no_op_run_over_the_files_of_the_many_files_job(self):
        cases = fixtures.case_specs(["lan", "home"], ["s2r", "s5", "s6"], False)
        self.assertEqual([(c["profile"], c["id"], c["base"]) for c in cases],
                         [("lan", "s5", "s2r"), ("lan", "s6", "s2r"), ("home", "s2r", "s2r")])
        self.assertEqual({(c["count"], c["size"]) for c in cases}, {(1000, 102400)})

    def test_shaping_splits_roundtrip_and_limits_server(self):
        client, server = lab.shaping("home")
        self.assertIn("10ms", client)
        self.assertIn("10ms", server)
        self.assertNotIn("rate", client)
        self.assertNotIn("limit", client)
        self.assertEqual(server[-4:], ["rate", "100mbit", "limit", "4250"])

    def test_a_queue_holds_its_time_at_the_rate_beside_the_delay(self):
        # (0.5 s + 10 ms) at 100 Mbit/s is 4250 packets of 1500 bytes; (1 s + 150 ms) at 10 Mbit/s is 958.3
        self.assertEqual([lab.queue_limit(name) for name in ("home", "poor", "lan")], [4250, 959, None])
        recorded = lab.network_profiles()
        self.assertEqual(recorded["home"], dict(delay_ms=20, loss_percent=0, rate_mbit=100, queue_ms=500, limit_packets=4250))
        self.assertEqual(recorded["lan"]["limit_packets"], None)
        self.assertEqual(sorted(recorded), ["home", "lan", "local", "poor"])
        # this machine's own disk has no shaping at all
        self.assertEqual(lab.shaping("local"), (["netem", "delay", "0ms", "loss", "0%"], ["netem", "delay", "0ms", "loss", "0%"]))

    def test_a_dropped_link_loses_every_new_packet_both_ways_and_gets_its_own_loss_back(self):
        server = ["ip", "netns", "exec", lab.NS]
        for on, loss in ((True, "100%"), (False, "3%")):
            with mock.patch.object(lab, "call") as call:
                lab.blackhole("poor", on)
            self.assertEqual([c.args[0] for c in call.call_args_list],
                             [["tc", "qdisc", "change", "dev", lab.CLIENT, "root", "netem", "delay", "150ms", "loss", loss],
                              [*server, "tc", "qdisc", "change", "dev", lab.SERVER, "root", "netem", "delay", "150ms", "loss", loss,
                               "rate", "10mbit", "limit", "959"]])

    def test_a_link_drop_comes_back_and_never_outlives_its_run(self):

        def watched(fail=None):
            steps, dropped = [], threading.Event()

            def hole(profile, on):
                if on is fail:
                    raise RuntimeError("tc failed")
                steps.append((profile, on))
                if on:
                    dropped.set()
            return steps, dropped, hole

        # a run that ends during the drop gets its link back as it ends
        steps, dropped, hole = watched()
        drop = lab.LinkDrop("home", after=0, length=3600)
        with mock.patch.object(lab, "blackhole", side_effect=hole):
            drop.begin(time.monotonic())
            self.assertTrue(dropped.wait(30))
            drop.end()
        self.assertEqual(steps, [("home", True), ("home", False)])
        self.assertLessEqual(drop.record["dropped_at"], drop.record["restored_at"])
        self.assertEqual((drop.record["after_seconds"], drop.record["length_seconds"], drop.record["error"]), (0, 3600, None))
        # one that ends first never sees it
        steps, dropped, hole = watched()
        drop = lab.LinkDrop("home", after=3600, length=10)
        with mock.patch.object(lab, "blackhole", side_effect=hole):
            drop.begin(time.monotonic())
            drop.end()
        self.assertEqual((steps, drop.record["dropped_at"], drop.record["restored_at"]), ([], None, None))
        # a link that cannot come back is said, for the run to fail on
        steps, dropped, hole = watched(fail=False)
        drop = lab.LinkDrop("home", after=0, length=3600)
        with mock.patch.object(lab, "blackhole", side_effect=hole):
            drop.begin(time.monotonic())
            self.assertTrue(dropped.wait(30))
            drop.end()
        self.assertEqual((drop.record["restored_at"], drop.record["error"]), (None, "RuntimeError: tc failed"))

    def test_a_link_drop_counts_from_the_commands_own_anchor(self):
        events, start = [], time.monotonic()
        marks = iter([None, None, start])

        def anchor():
            mark = next(marks, start)
            events.append(("looked", mark is not None))
            return mark

        def hole(profile, on):
            events.append((profile, on))

        drop = lab.LinkDrop("home", after=0, length=0)
        with mock.patch.object(lab, "blackhole", side_effect=hole), mock.patch.object(lab, "received_bytes", return_value=None):
            drop.begin(start, anchor)
            drop.thread.join(30)
            drop.end()
        # it looked until the command's own work began, and only then dropped the link
        self.assertEqual(events, [("looked", False), ("looked", False), ("looked", True), ("home", True), ("home", False)])
        self.assertEqual(drop.record["anchor_at"], 0)

    def test_a_download_is_part_way_once_the_client_has_received_that_many_bytes_since_it_began(self):
        for readings, base, said, seen in (([1499, 1500, 9000], 500, [False, True, True], 8500),
                                           ([None, 1500], 500, [False, True], 1000), ([9000], None, [False], None)):
            with mock.patch.object(lab, "received_bytes", side_effect=[base, *readings]):
                arrival = lab.Arrival(1000)
                self.assertEqual([arrival() for _ in readings], said, readings)
                # the count at the last look is kept, for the row to record
                self.assertEqual(arrival.seen, seen)

    def test_a_tool_is_idle_from_the_links_return_until_it_receives_again(self):
        # the client's counter when the link came back, then a packet or two, then the download moving
        for counts, resumed in (([500, 500, 2000, 500 + 64 * 1024], True), ([500, 600], False), ([None], False)):
            readings = iter(counts)
            drop = lab.LinkDrop("home", after=0, length=0)

            def reading():
                value = next(readings, "ended")
                if value == "ended":
                    # the run ends before the download moves again
                    drop.stopped.set()
                    return None
                return value

            with mock.patch.object(lab, "blackhole"), mock.patch.object(lab.LinkDrop, "POLL", 0), \
                 mock.patch.object(lab, "received_bytes", side_effect=reading):
                drop.begin(time.monotonic())
                drop.thread.join(30)
                drop.end()
            self.assertEqual(drop.record["resumed_at"] is not None, resumed, counts)
            if resumed:
                self.assertGreaterEqual(drop.record["resumed_at"], drop.record["restored_at"])
            self.assertIsNone(drop.record["error"])

    def test_forgetting_connections_resets_only_the_lab(self):
        server_flush = ["ip", "-n", lab.NS, "tcp_metrics", "flush", "all"]
        for shown, wanted in (("10.0.0.5 age 3sec rtt 90us\n10.77.0.2 age 1sec rtt 300us\n",
                               [server_flush, ["ip", "tcp_metrics", "flush", lab.SERVER_ADDRESS]]),
                              ("10.0.0.5 age 3sec rtt 90us\n", [server_flush])):
            with mock.patch.object(lab, "call") as call, \
                 mock.patch.object(lab.subprocess, "check_output", return_value=shown):
                lab.forget_connections()
            self.assertEqual([c.args[0] for c in call.call_args_list], wanted)


class MeasurementTests(unittest.TestCase):
    @unittest.skipUnless(os.environ.get("FL_BENCH_LAB_CHECKS") == "1", "needs a set-up lab")
    def test_a_profile_without_a_rate_drops_the_last_cap(self):
        def server_shaping():
            return subprocess.check_output(["ip", "netns", "exec", lab.NS, "tc", "qdisc", "show", "dev",
                                            lab.SERVER, "root"], text=True).split()
        for name in ("poor", "lan", "home", "lan"):
            lab.profile(name)
            rate = lab.PROFILES[name]["rate_mbit"]
            shown = server_shaping()
            self.assertEqual("rate" in shown, bool(rate), (name, shown))
            if rate:
                self.assertIn(f"{rate}Mbit", shown, (name, shown))
                self.assertEqual(shown[shown.index("limit") + 1], str(lab.queue_limit(name)), (name, shown))

    @unittest.skipUnless(os.environ.get("FL_BENCH_LAB_CHECKS") == "1", "needs a set-up lab")
    def test_server_answers_a_later_if_modified_since_with_not_modified(self):
        # curl -z sends the local file's time, which is when it was downloaded, not the server's time
        path = lab.ROOT / "www" / "if-modified-since"
        path.write_text("fl-bench\n")
        try:
            os.utime(path, (time.time() - 3600, time.time() - 3600))
            request = urllib.request.Request("https://lab.flb/if-modified-since",
                                             headers={"If-Modified-Since": formatdate(time.time() - 60, usegmt=True)})
            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            with self.assertRaises(urllib.error.HTTPError) as caught:
                opener.open(request, timeout=5).close()
            self.assertEqual(caught.exception.code, 304)
        finally:
            path.unlink()

    def test_environment_inherits_no_keys_or_settings(self):
        inherited = dict(PATH="/usr/bin", LANG="C.UTF-8", HF_TOKEN="hf_x", HUGGING_FACE_HUB_TOKEN="hf_y",
                         ZENODO_TOKEN="z", KAGGLE_KEY="k", KAGGLE_CONFIG_DIR="/k", NETRC="/n",
                         DATAVERSE_API_TOKEN="d", AWS_SECRET_ACCESS_KEY="a", FETCHLOOM_JOBS="1",
                         XDG_CONFIG_HOME="/c", DBUS_SESSION_BUS_ADDRESS="unix:path=/b")
        with mock.patch.dict(lab.os.environ, inherited, clear=True):
            env = lab.environment()
        self.assertEqual({key for key in inherited if key in env}, {"PATH", "LANG"})

    def test_fetchloom_may_reach_the_lab_server_and_nothing_else_the_shell_allowed(self):
        # fetchloom refuses a private address that data.toml names unless the setting lists its origin
        with mock.patch.dict(lab.os.environ, dict(PATH="/usr/bin", FETCHLOOM_ALLOWED_ORIGINS="http://10.0.0.5:9000"), clear=True):
            env = lab.environment()
        self.assertEqual(env["FETCHLOOM_ALLOWED_ORIGINS"], "https://lab.flb,https://store.flb")
        self.assertEqual(tools.Fetchloom("unused").env(Path("/work"))["FETCHLOOM_ALLOWED_ORIGINS"], "https://lab.flb,https://store.flb")

    def test_exclusive_lock_rejects_overlapping_runs(self):
        root = Path(tempfile.mkdtemp(prefix="fl-bench-"))
        try:
            with lab.exclusive(root / "lock"):
                with self.assertRaises(RuntimeError):
                    lab.exclusive(root / "lock")
            with lab.exclusive(root / "lock"):
                pass
        finally:
            shutil.rmtree(root)

    def test_checker_rejects_missing_and_wrong_files(self):
        root = Path(tempfile.mkdtemp(prefix="fl-bench-"))
        try:
            path = root / "value"
            path.write_bytes(b"abc")
            self.assertEqual(run.verify([(path, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")]), [])
            self.assertEqual(len(run.verify([(path, "0" * 64)])), 1)
            self.assertEqual(len(run.verify([(root / "missing", "0" * 64)])), 1)
        finally:
            shutil.rmtree(root)

    def test_a_run_reports_how_its_command_ended_and_leaves_only_its_log(self):
        root = Path(tempfile.mkdtemp(prefix="fl-bench-"))
        try:
            # a signal reads as its negative number, as in subprocess, and a missing tool as 127
            for argv, code in [(["/bin/true"], 0), (["/bin/false"], 1), (["bash", "-c", "exit 3"], 3),
                               (["bash", "-c", "kill -INT $$"], -2), (["no-such-benchmark-tool"], 127)]:
                with self.subTest(argv=argv):
                    result = run.measure(argv, root, os.environ, root / "log", 5)
                    self.assertEqual(result["exit_code"], code)
                    self.assertFalse(result["timeout"])
                    self.assertFalse(result["interruption_sent"])
            self.assertEqual(sorted(path.name for path in root.iterdir()), ["log"])
        finally:
            shutil.rmtree(root)

    def test_a_cgroup_gives_its_cpu_its_memory_peak_and_what_it_wrote_to_one_disk(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            tree = lab.Tree("run", root)
            (tree.path / "cpu.stat").write_text("usage_usec 3500000\nuser_usec 2500000\nsystem_usec 1000000\n")
            (tree.path / "io.stat").write_text("8:16 rbytes=0 wbytes=12288 rios=0 wios=2 dbytes=0 dios=0\n"
                                               "7:2 rbytes=8192 wbytes=67108864 rios=2 wios=56 dbytes=0 dios=0\n")
            self.assertEqual(tree.cpu(), (2.5, 1.0))
            self.assertEqual([tree.written(os.makedev(*device)) for device in ((7, 2), (8, 16), (7, 3))], [67108864, 12288, 0])
            # each reading keeps the most anonymous memory seen, whatever came after
            for anon in (5 << 20, 3 << 20, 9 << 20, 1 << 20):
                (tree.path / "memory.stat").write_text(f"anon {anon}\nfile 409600\n")
                tree.stopped.set()
                tree.sample()
            self.assertEqual((tree.peak, tree.samples), (9 << 20, 4))

    @unittest.skipUnless(os.environ.get("FL_BENCH_LAB_CHECKS") == "1" and os.geteuid() == 0, "needs root and cgroup v2")
    def test_a_run_counts_every_process_it_starts_even_one_it_left_behind(self):
        hold = "import time; b = bytearray(64 << 20); b[::4096] = b'x' * len(b[::4096]); time.sleep(.5)"
        spin = "import time\nend = time.process_time() + .4\nwhile time.process_time() < end: pass"
        script = f'python3 -c "{hold}" & python3 -c "{hold}" & wait; (python3 -c "{spin}" &); sleep 1.5'
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            tree = lab.Tree(f"test-{os.getpid()}", lab.trees())
            try:
                result = run.measure(["sh", "-c", script], root, os.environ, root / "log", 30, tree=tree)
            finally:
                tree.close()
        self.assertEqual(result["exit_code"], 0)
        # two processes held 64 MiB each at once, while the largest alone held one
        self.assertGreater(result["memory_bytes"], 120 << 20)
        self.assertLess(result["maxrss_bytes"], 100 << 20)
        # the helper left running was never waited for, so only the cgroup saw its cpu
        cgroup = result["user_seconds"] + result["sys_seconds"]
        waited = result["rusage"]["user_seconds"] + result["rusage"]["sys_seconds"]
        self.assertGreater(cgroup - waited, .3)
        self.assertFalse(tree.path.exists())

    @unittest.skipUnless(os.environ.get("FL_BENCH_LAB_CHECKS") == "1" and os.geteuid() == 0, "needs root and cgroup v2")
    def test_a_run_cgroup_counts_memory_but_never_limits_it(self):
        # each cgroup on the way to the run's own, as fetchloom reads them to find a container's limit
        probe = ('cg=$(sed -n "s/^0:://p" /proc/self/cgroup); echo "$cg"; d=/sys/fs/cgroup; '
                 'for part in $(echo "$cg" | tr / " "); do d=$d/$part; echo "$(cat $d/memory.max) $(cat $d/memory.high)"; done; '
                 'grep THP_enabled /proc/self/status')
        name = f"test-{os.getpid()}"
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            tree = lab.Tree(name, lab.trees())
            try:
                result = run.measure(["sh", "-c", probe], root, os.environ, root / "log", 30, tree=tree)
            finally:
                tree.close()
            seen = (root / "log").read_text().splitlines()
        self.assertEqual(result["exit_code"], 0)
        # no memory.max or memory.high anywhere above the command, and huge pages as the system sets them
        self.assertEqual(seen, [f"/{lab.TREES.name}/{name}", "max max", "max max", "THP_enabled:\t1"])

    def test_peak_memory_excludes_the_harness(self):
        root = Path(tempfile.mkdtemp(prefix="fl-bench-"))
        ballast = bytearray(os.urandom(200 * 1024 * 1024))
        try:
            small = run.measure(["/bin/true"], root, os.environ, root / "log", 5)
            self.assertLess(small["maxrss_bytes"], 32 * 1024 * 1024)
            large = run.measure(["python3", "-c", "b = bytearray(100 * 1024 * 1024); b[::4096] = b'x' * len(b[::4096])"],
                                root, os.environ, root / "log", 30)
            self.assertGreater(large["maxrss_bytes"], 100 * 1024 * 1024)
            self.assertLess(large["maxrss_bytes"], 160 * 1024 * 1024)
        finally:
            del ballast
            shutil.rmtree(root)

    def test_preparation_timeout_kills_the_whole_group(self):
        root = Path(tempfile.mkdtemp(prefix="fl-bench-"))
        child = root / "child"
        (root / "project").mkdir()
        try:
            class Slow(tools.Tool):
                def command(self, scenario, workdir):
                    return tools.script(workdir / "command.sh", [tools.shell(["bash", "-c", 'echo $$ > "$0"; exec sleep 60', child])])
            with mock.patch.object(lab, "PREPARE_TIMEOUT", 0.3):
                with self.assertRaises(subprocess.TimeoutExpired):
                    Slow("fetchloom").untimed({}, root)
            with self.assertRaises(ProcessLookupError):
                os.kill(int(child.read_text()), 0)
        finally:
            shutil.rmtree(root)

    def test_preparation_passes_input_and_reports_failure(self):
        root = Path(tempfile.mkdtemp(prefix="fl-bench-"))
        try:
            with (root / "out").open("w") as out:
                lab.run_group(["cat"], input="batch\n", text=True, stdout=out)
            self.assertEqual((root / "out").read_text(), "batch\n")
            with self.assertRaises(subprocess.CalledProcessError):
                lab.run_group(["false"])
        finally:
            shutil.rmtree(root)

    def test_datalad_clones_outside_the_clock_even_for_a_second_project(self):
        root = Path(tempfile.mkdtemp(prefix="fl-bench-"))
        try:
            tool = tools.Datalad("fetchloom")
            work = root / "work"
            prepared = root / "prepared" / "datalad"
            calls = []
            def record(argv, **_):
                calls.append([str(x) for x in argv])
            with mock.patch.object(tools.lab, "run_group", record):
                tool.prepare(dict(id="s1", prepared=str(root / "prepared")), work)
                allow = ["git", "config", "annex.security.allowed-ip-addresses", lab.SERVER_ADDRESS]
                # the lab's address is allowed in the clone before the clock starts
                self.assertEqual(calls, [["datalad", "clone", str(prepared), str(work / "project")], allow])
                self.assertNotIn("datalad clone", tools.shell(tool.command(dict(id="s1"), work)) + (work / "command.sh").read_text())
                self.assertEqual((work / "command.sh").read_text().splitlines()[1:], [f"cd {work / 'project'}", "datalad get -J 4 data"])
                tools.reset(work)
                calls.clear()
                (work / "project").mkdir(parents=True, exist_ok=True)
                tool.prepare(dict(id="s5", prepared=str(root / "prepared")), work)
                self.assertEqual(calls[0:2], [["datalad", "clone", str(prepared), str(work / "project")], allow])
                self.assertEqual(calls[-2:], [["datalad", "clone", str(work / "first-project"), str(work / "project")], allow])
                tool.command(dict(id="s5"), work)
                self.assertNotIn("datalad clone", (work / "command.sh").read_text())
                self.assertNotIn("allowed-ip-addresses", (work / "command.sh").read_text())
        finally:
            shutil.rmtree(root)

    def test_free_space_is_read_once_it_stops_changing(self):
        readings = iter([100, 150, 180, 180, 999])
        with mock.patch.object(run, "free_bytes", lambda _: next(readings)), \
             mock.patch.object(run.lab, "flush"), \
             mock.patch.object(run.time, "sleep", lambda _: None):
            self.assertEqual(run.settled_free_bytes("/"), 180)

    def test_dvc_keeps_its_site_cache_in_the_measured_folder(self):
        work = lab.ROOT / "fs" / "ext4" / "work"
        env = tools.Dvc("fetchloom").env(work)
        self.assertTrue(Path(env["DVC_SITE_CACHE_DIR"]).is_relative_to(work))

    def test_each_case_draws_its_own_reproducible_orders(self):
        tools = ["a", "b", "c", "d", "e", "f", "g"]
        def orders(fs, profile, scenario):
            rng = run.case_rng(1729, fs, dict(profile=profile, id=scenario))
            drawn = []
            for _ in range(6):
                order = list(tools)
                rng.shuffle(order)
                drawn.append(order)
            return drawn
        self.assertEqual(orders("ext4", "lan", "s1"), orders("ext4", "lan", "s1"))
        self.assertNotEqual(orders("ext4", "lan", "s1"), orders("ext4", "lan", "s3"))
        self.assertNotEqual(orders("ext4", "lan", "s1"), orders("ext4", "home", "s1"))

    def test_access_counts_request_bytes_and_file_only_bytes(self):
        result = run.parse_access([
            '{"request":"HEAD /a HTTP/2.0","status":200,"bytes":0}',
            '{"request":"GET /a HTTP/2.0","status":206,"bytes":13}',
            '{"request":"GET /other HTTP/1.1","status":200,"bytes":7}',
        ], {"/a"})
        self.assertEqual({key: result[key] for key in ("requests", "bytes_served", "file_bytes_served")},
                         {"requests": 3, "bytes_served": 20, "file_bytes_served": 13})


class MetadataTests(unittest.TestCase):
    def test_native_inventory_keeps_installed_and_missing_packages(self):
        versions = run.native_versions(("python3", "fl-bench-package-missing"))
        self.assertRegex(versions[0], r"^python3\t3\.\d+\.")
        self.assertEqual(versions[1], "fl-bench-package-missing\tnot installed")

    def test_native_inventory_does_not_count_removed_packages_as_installed(self):
        answer = subprocess.CompletedProcess([], 0, "nginx\tconfig-files\t1.24.0\n", "")
        with mock.patch.object(run.subprocess, "run", return_value=answer):
            self.assertEqual(run.native_versions(("nginx",)), ["nginx\tnot installed"])

    def test_a_missing_python_environment_is_a_recorded_fact(self):
        with tempfile.TemporaryDirectory() as folder, \
             mock.patch.object(lab, "VENV", Path(folder) / "absent"):
            self.assertEqual(run.python_packages(), ["no python env"])

    def test_metadata_does_not_require_a_python_environment(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "owned.json").write_text('{"image_gib": 12}')
            args = SimpleNamespace(fs=[], seed=1729, quick=True, profiles=["lan"])
            with mock.patch.object(lab, "ROOT", root), \
                 mock.patch.object(lab, "VENV", root / "absent"):
                meta = run.metadata(args, {})
            self.assertEqual(meta["installed_packages"], ["no python env"])
            self.assertEqual(meta["tool_versions"], {})
            self.assertEqual(meta["lab_layout"], {"image_gib": 12})

    def test_a_broken_python_environment_keeps_its_error(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "bin").mkdir()
            (root / "bin" / "python").symlink_to("/bin/false")
            with mock.patch.object(lab, "VENV", root):
                [error] = run.python_packages()
            self.assertIn("python env unavailable", error)
            self.assertIn("exit status 1", error)


class ToolSelectionTests(unittest.TestCase):
    def test_unselected_adapters_are_not_constructed(self):
        class Unselected(tools.Tool):
            name = "unselected"
            def __init__(self, _):
                raise AssertionError("an unselected adapter was constructed")
        with mock.patch.object(tools, "CLASSES", (tools.Fetchloom, Unselected)):
            adapters = tools.available("fetchloom", [("aa", {"FETCHLOOM_EXP_NONE": "1"})],
                                       only=("fetchloom",))
        self.assertEqual(list(adapters), ["fetchloom", "fetchloom+aa"])

    def test_native_preparation_runs_only_the_selected_client(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            fetchloom = root / "fetchloom"
            fetchloom.write_text(f"#!{sys.executable}\nfrom pathlib import Path\nimport sys\n"
                                 "assert sys.argv[1:] == ['-q', '--yes', 'lock']\n"
                                 "Path('data.lock').write_text('locked')\n")
            fetchloom.chmod(0o755)
            with mock.patch.object(lab, "ROOT", root):
                case = fixtures.prepare_native(dict(key="case", files=[]), fetchloom, ["fetchloom"])
            prepared = Path(case["prepared"])
            self.assertEqual(sorted(path.name for path in prepared.iterdir()),
                             ["fetchloom", "fetchloom-prepare.log"])
            self.assertEqual((prepared / "fetchloom" / "data.lock").read_text(), "locked")
            self.assertTrue((prepared / "fetchloom" / ".ready").is_file())

    def test_live_versions_query_only_selected_services(self):
        def version(argv, **_):
            self.assertEqual(argv[0], live.PYTHON)
            self.assertIn("version('zenodo_get')", argv[-1])
            return "3.1.0\n"
        with mock.patch.object(live.subprocess, "check_output", version):
            self.assertEqual(live.versions(["zenodo"]), {"zenodo_get": "3.1.0"})


class ScenarioTests(unittest.TestCase):
    def test_the_downloaders_and_pooch_unpack_the_compressed_archive(self):
        case = dict(id="s8", members=[], files=[dict(name="members.tar.gz", sha256="0" * 64, size=1,
                                                     url="https://lab.flb/key/members.tar.gz")])
        with tempfile.TemporaryDirectory() as folder:
            work = Path(folder)
            for adapter in (tools.Curl, tools.Aria2c):
                adapter("unused").command(case, work)
                self.assertEqual((work / "command.sh").read_text().splitlines()[-1],
                                 "tar -xzf data/members.tar.gz -C data", adapter.name)
            tools.Pooch("unused").command(case, work)
            self.assertIn("processor=pooch.Untar(extract_dir='unpacked')", (work / "retrieve.py").read_text())
        self.assertEqual([adapter.name for adapter in tools.CLASSES if not adapter("unused").supports(case)],
                         ["dvc", "datalad", "rsync", "rsync+fsync", "sha256sum", "cp"])

    def test_aria2c_gets_the_labs_roots_by_flag_as_it_reads_no_setting_for_them(self):
        files = [dict(name="a.bin", sha256="0" * 64, size=1, url="https://lab.flb/key/a.bin")]
        with tempfile.TemporaryDirectory() as folder:
            tools.Aria2c("unused").command(dict(id="s1", files=files, members=[]), Path(folder))
            argv = (Path(folder) / "command.sh").read_text().splitlines()[2].split()
        self.assertIn(f"--ca-certificate={lab.bundle()}", argv)

    def test_aria2c_overwrites_only_in_the_kill_case_and_says_which_files_kept_a_control_file(self):
        files = [dict(name=f"{name}.bin", sha256="0" * 64, size=1, url=f"https://lab.flb/key/{name}.bin") for name in "ab"]
        with tempfile.TemporaryDirectory() as folder:
            work = Path(folder)
            for scenario, flagged in (("s14", True), ("s7", False), ("s1", False)):
                tools.Aria2c("unused").command(dict(id=scenario, files=files, members=[]), work)
                self.assertEqual("--allow-overwrite=true" in (work / "command.sh").read_text().split(), flagged, scenario)
            (work / "project" / "data").mkdir(parents=True)
            (work / "project" / "data" / "a.bin.aria2").write_text("")
            self.assertEqual(tools.Aria2c("unused").resume_state(dict(files=files), work), dict(control_files=1, files=2))
        self.assertEqual(tools.Curl("unused").resume_state(dict(files=files), Path("/nowhere")), {})

    def test_a_no_op_skips_work_each_tool_its_own_way(self):
        files = [dict(name="file-00000.bin", sha256="0" * 64, size=1, url="https://lab.flb/key/file-00000.bin")]
        with tempfile.TemporaryDirectory() as folder:
            work = Path(folder)
            tools.Aria2c("unused").command(dict(id="s6", files=files, members=[]), work)
            self.assertIn("--check-integrity=true", (work / "command.sh").read_text().split())
            # curl asks the server with -z and, as the page says, still hashes every file after it
            tools.Curl("unused").command(dict(id="s6", files=files, members=[]), work)
            lines = (work / "command.sh").read_text().splitlines()
            self.assertIn("-z", lines[2].split())
            self.assertEqual(lines[3], f"sha256sum -c {work / 'SHA256SUMS'}")
            seen = []
            class Probe(tools.Tool):
                name = "probe"
                def command(self, scenario, workdir):
                    seen.append(scenario["id"])
                    return ["true"]
            with mock.patch.object(tools.lab, "run_group"):
                Probe("unused").prepare(dict(id="s6"), work / "work")
            self.assertEqual(seen, ["s2r"])


class VariantTests(unittest.TestCase):
    def test_a_variant_names_only_distinct_fetchloom_settings(self):
        self.assertEqual(tools.variant("lean-2:FETCHLOOM_EXP_A=1,FETCHLOOM_EXP_B=x=y"),
                         ("lean-2", {"FETCHLOOM_EXP_A": "1", "FETCHLOOM_EXP_B": "x=y"}))
        for bad in ("FETCHLOOM_EXP_A=1", "Lean:FETCHLOOM_EXP_A=1", "lean:PATH=/x", "lean:FETCHLOOM_EXP_A",
                    "lean:FETCHLOOM_CACHE=/elsewhere", "lean:FETCHLOOM_EXP_A=1,FETCHLOOM_EXP_A=2"):
            with self.assertRaises(ValueError, msg=bad):
                tools.variant(bad)

    def test_a_variant_syncs_the_plain_builds_project_with_its_settings(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            prepared = root / "prepared"
            (prepared / "fetchloom").mkdir(parents=True)
            for name in ("data.toml", "data.lock", "files.txt"):
                (prepared / "fetchloom" / name).write_text(name)
            adapters = tools.available("/bin/fetchloom", [("lean", {"FETCHLOOM_EXP_LEAN": "1"})])
            plain, lean = adapters["fetchloom"], adapters["fetchloom+lean"]
            self.assertEqual(lean.prepared_as, "fetchloom")
            work = root / "work"
            (work / "project").mkdir(parents=True)
            lean.populate(dict(prepared=str(prepared)), work)
            # the list a dataset reads comes with the project, as a git clone brings it
            self.assertEqual((work / "project" / "data.lock").read_text(), "data.lock")
            self.assertEqual((work / "project" / "files.txt").read_text(), "files.txt")
            self.assertEqual(lean.command({}, work), plain.command({}, work))
            self.assertEqual(lean.env(work)["FETCHLOOM_EXP_LEAN"], "1")
            self.assertEqual(lean.env(work)["FETCHLOOM_CACHE"], plain.env(work)["FETCHLOOM_CACHE"])
            self.assertNotIn("FETCHLOOM_EXP_LEAN", plain.env(work))


def stand_in(path, program):
    """``path`` as an executable python script running ``program``."""
    path.write_text(f"#!{sys.executable}\n{program}")
    path.chmod(0o755)
    return path


class ToolTests(unittest.TestCase):
    FILES = [dict(name=f"file-0000{index}.bin", sha256="0" * 64, size=1, url=f"https://lab.flb/key/file-0000{index}.bin")
             for index in range(2)]

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.work = Path(folder.name)

    def lines(self, adapter, scenario, files=None, members=()):
        adapter("unused").command(dict(id=scenario, files=files or self.FILES[:1], members=list(members)), self.work)
        return (self.work / "command.sh").read_text().splitlines()

    def test_every_arm_and_tool_runs_in_paths_of_one_length(self):
        # past about 165 bytes every path lookup costs more kernel time, so a longer name runs slower
        work = Path("/srv/fl-bench/fs/ext4/work")
        adapters = tools.available("/bin/fetchloom", [("aa", {"FETCHLOOM_EXP_NONE": "1"}),
                                                     ("a-longer-label", {"FETCHLOOM_EXP_LONGER": "1"})])

        def paths(tool):
            env = tool.env(work)
            return [tool.cwd(work), tool.cache(work)] + [env[key] for key in (
                "HOME", "TMPDIR", "XDG_CACHE_HOME", "FETCHLOOM_CACHE", "POOCH_CACHE", "DVC_SITE_CACHE_DIR")]

        lengths = {name: [len(str(path)) for path in paths(tool)] for name, tool in adapters.items()}
        self.assertEqual(len(lengths), len(tools.CLASSES) + 2)
        self.assertEqual(len({tuple(value) for value in lengths.values()}), 1, lengths)

    def test_a_version_the_tool_cannot_give_is_the_reason_why(self):
        class Missing(tools.Tool):
            name = "no-such-benchmark-tool"

        self.assertEqual(Missing("unused").version(), "[Errno 2] No such file or directory: 'no-such-benchmark-tool'")
        failing = stand_in(self.work / "failing", "raise SystemExit(3)\n")

        class Failing(tools.Tool):
            name = str(failing)

        self.assertEqual(Failing("unused").version(), f"Command '['{failing}', '--version']' returned non-zero exit status 3.")
        fetchloom = stand_in(self.work / "fetchloom", "print('fetchloom 0.1.0')\n")
        self.assertEqual(tools.Fetchloom(fetchloom).version(), "fetchloom 0.1.0")
        (self.work / "bin").mkdir()
        stand_in(self.work / "bin/python", "print(' 1.8.2 ')\n")
        with mock.patch.object(lab, "VENV", self.work):
            self.assertEqual(tools.Pooch("unused").version(), "1.8.2")

    def test_each_downloader_fetches_every_file_and_resumes_the_interrupted_one(self):
        curl = self.lines(tools.Curl, "s1", self.FILES)[2].split()
        # one transfer each, one after another in a single parallel curl
        self.assertEqual(curl.count("--next"), 1)
        self.assertEqual(curl.count("--output"), 2)
        # curl continues the file the interrupted first attempt left, and only then
        resumed = self.lines(tools.Curl, "s7")[2].split()
        self.assertEqual(resumed[resumed.index("-C") + 1], "-")
        self.assertNotIn("-C", self.lines(tools.Curl, "s1")[2].split())

    def test_the_zip_is_unpacked_and_each_member_checked_where_its_tool_puts_it(self):
        zipped = [dict(name="members.zip", sha256="0" * 64, size=1, url="https://lab.flb/key/members.zip")]
        members = [dict(name="file-00000.bin", sha256="1" * 64)]
        for adapter in (tools.Curl, tools.Aria2c):
            with self.subTest(adapter.name):
                self.assertEqual(self.lines(adapter, "s4", zipped, members)[-1], "unzip -q data/members.zip -d data")
        case = dict(id="s4", files=zipped, members=members)
        self.assertEqual(tools.Fetchloom("unused").outputs(case, self.work),
                         [(self.work / "project/data/files/file-00000.bin", "1" * 64)])
        self.assertEqual(tools.Pooch("unused").outputs(case, self.work),
                         [(self.work / "cache/tool/unpacked/file-00000.bin", "1" * 64)])
        plain = dict(id="s1", files=self.FILES, members=[])
        self.assertEqual(tools.Pooch("unused").outputs(plain, self.work),
                         [(self.work / "cache/tool" / item["name"], item["sha256"]) for item in self.FILES])
        self.assertEqual(tools.Curl("unused").outputs(plain, self.work),
                         [(self.work / "project/data" / item["name"], item["sha256"]) for item in self.FILES])

    def test_each_tool_fetches_the_version_before_untimed_then_learns_of_the_next_its_own_way(self):
        previous = [dict(item, url=item["url"].replace("/key/", "/key/previous/")) for item in self.FILES]
        files = [dict(item, url=item["url"].replace("/key/", "/key/next/"), sha256="1" * 64) for item in self.FILES]
        prepared = self.work / "prepared"
        for folder, items in ((prepared / "fetchloom", files), (prepared / "fetchloom/previous", previous)):
            folder.mkdir(parents=True)
            (folder / "data.toml").write_text(items[0]["url"])
            (folder / "data.lock").write_text("lock")
        case = dict(id="s12", base="s12", files=files, previous=previous, members=[], prepared=str(prepared))
        steps = []

        def untimed(tool, scenario, workdir):
            told = (workdir / "project/data.toml").read_text() if tool.name == "fetchloom" else None
            steps.append(("untimed", scenario["files"][0]["url"], told))

        work = self.work / "work"
        with mock.patch.object(tools.Tool, "untimed", untimed), \
             mock.patch.object(tools.subprocess, "run", side_effect=lambda argv, **kwargs: steps.append(argv[:4])), \
             mock.patch.object(tools.shutil, "copytree"), \
             mock.patch.object(lab, "run_group", side_effect=lambda argv, **kwargs: steps.append([str(x) for x in argv[:4]])):
            for adapter in (tools.Fetchloom, tools.Dvc, tools.Datalad, tools.Pooch, tools.Aria2c, tools.Curl):
                steps.append(adapter.name)
                tools.reset(work)
                adapter("unused").prepare(case, work)
                if adapter is tools.Fetchloom:
                    steps.append(("told", (work / "project/data.toml").read_text()))
        before, after = previous[0]["url"], files[0]["url"]
        self.assertEqual(steps, [
            "fetchloom", ("untimed", before, before), ("told", after),
            "dvc", ["dvc", "config", "cache.dir", str(work / "cache/tool")], ["git", "checkout", "-q", "previous"],
            ("untimed", before, None), ["git", "checkout", "-q", "next"],
            "datalad", ["datalad", "clone", str(prepared / "datalad"), str(work / "project")],
            ["git", "config", "annex.security.allowed-ip-addresses", lab.SERVER_ADDRESS], ["git", "reset", "-q", "--hard"],
            ("untimed", before, None), ["datalad", "update", "--how", "merge"],
            "pooch", ("untimed", before, None), "aria2c", ("untimed", before, None), "curl", ("untimed", before, None)])
        # aria2c checks each file it has and fetches again the ones whose hash changed
        self.assertIn("--check-integrity=true", self.lines(tools.Aria2c, "s12", files)[2].split())
        self.assertFalse(tools.DurableCurl("unused").supports(case))

    def test_curl_checks_the_files_it_has_against_the_next_list_and_fetches_only_the_stale_ones(self):
        new = {name: f"next {name}".encode() for name in ("file-0.bin", "file-1.bin", "file-2.bin", "file-3.bin")}
        files = [dict(name=name, sha256=hashlib.sha256(body).hexdigest(), url=f"https://lab.flb/next/{name}")
                 for name, body in new.items()]
        bodies = self.work / "bodies.json"
        bodies.write_text(json.dumps({item["url"]: new[item["name"]].decode() for item in files}))
        fetched = self.work / "fetched.log"
        (self.work / "bin").mkdir()
        # curl as the script calls it: a config of transfers, each written where its output says
        stand_in(self.work / "bin/curl", (
            "import json, sys\n"
            f"bodies = json.load(open({str(bodies)!r}))\n"
            "path = None\n"
            "for line in open(sys.argv[sys.argv.index('-K') + 1]).read().splitlines():\n"
            "    if line.startswith('output = '):\n"
            "        path = json.loads(line[9:])\n"
            "    if line.startswith('url = '):\n"
            "        url = json.loads(line[6:])\n"
            f"        open({str(fetched)!r}, 'a').write(url + '\\n')\n"
            "        open(path, 'w').write(bodies[url])\n"))
        env = {**os.environ, "PATH": f"{self.work / 'bin'}:{os.environ['PATH']}"}
        data = self.work / "project/data"
        data.mkdir(parents=True)
        # the version before: file-0 and file-1 as the next has them, file-2 changed, file-3 missing
        for name, body in (("file-0.bin", new["file-0.bin"]), ("file-1.bin", new["file-1.bin"]), ("file-2.bin", b"before")):
            (data / name).write_bytes(body)
        argv = tools.Curl("unused").command(dict(id="s12", files=files, members=[]), self.work)
        self.assertEqual(subprocess.run(argv, env=env, capture_output=True).returncode, 0)
        self.assertEqual(fetched.read_text().splitlines(), [files[2]["url"], files[3]["url"]])
        self.assertEqual({path.name: path.read_bytes() for path in data.iterdir()}, {name: body for name, body in new.items()})
        # everything in place and right: nothing is fetched, nothing is left to check
        fetched.unlink()
        self.assertEqual(subprocess.run(argv, env=env, capture_output=True).returncode, 0)
        self.assertFalse(fetched.exists())
        # a fetched file that is still wrong fails the run
        (data / "file-1.bin").write_bytes(b"damaged")
        bodies.write_text(json.dumps({item["url"]: "wrong" for item in files}))
        self.assertNotEqual(subprocess.run(argv, env=env, capture_output=True).returncode, 0)

    def test_one_teammate_pushes_to_the_shared_folder_and_another_gets_from_it_with_empty_caches(self):
        prepared = self.work / "prepared"
        (prepared / "fetchloom").mkdir(parents=True)
        for name in ("data.toml", "data.lock"):
            (prepared / "fetchloom" / name).write_text(name)
        case = dict(id="s11", base="s11", files=self.FILES, members=[], prepared=str(prepared))
        work, shared = self.work / "work", str(self.work / "work/shared")
        steps = []
        with mock.patch.object(tools.Tool, "untimed", lambda tool, scenario, workdir: steps.append(("untimed", scenario["id"]))), \
             mock.patch.object(tools.subprocess, "run", side_effect=lambda argv, **kwargs: steps.append([str(x) for x in argv])), \
             mock.patch.object(tools.shutil, "copytree", side_effect=lambda source, target, **kwargs: Path(target).mkdir(exist_ok=True)), \
             mock.patch.object(tools.shutil, "copyfile"), \
             mock.patch.object(lab, "run_group", side_effect=lambda argv, **kwargs: steps.append([str(x) for x in argv])):
            for adapter in (tools.Fetchloom, tools.Dvc, tools.Datalad, tools.Rsync, tools.DurableRsync):
                tool = adapter("unused")
                steps.append(adapter.name)
                tools.reset(work)
                tool.prepare(case, work)
                (work / "cache/tool").mkdir(parents=True, exist_ok=True)
                (work / "home/mark").write_text("the first teammate's")
                steps.append(("push", tool.push(case, work)))
                tool.receive(case, work)
                # the second teammate starts with an empty home and cache, the first's set aside
                self.assertEqual((list((work / "home").iterdir()), list((work / "cache").iterdir())), ([], []))
                self.assertTrue((work / "teammate-home/mark").exists())
                steps.append(("get", tool.command(case, work)))
        self.assertEqual([step for step in steps if isinstance(step, str) or step[0] in ("push", "get")], [
            "fetchloom", ("push", ["unused", "-q", "--yes", "push", "--to", shared]),
            ("get", ["unused", "-q", "--yes", "sync", "--locked", "--mirror", shared]),
            "dvc", ("push", ["dvc", "push", "-r", "shared"]), ("get", ["dvc", "pull", "-r", "shared"]),
            "datalad", ("push", ["datalad", "push", "--to", "shared"]), ("get", ["bash", str(work / "command.sh")]),
            "rsync", ("push", ["rsync", "-a", "data/", shared + "/"]), ("get", ["rsync", "-a", shared + "/", "data/"]),
            # a careful user's own switch flushes each file both ways
            "rsync+fsync", ("push", ["rsync", "-a", "--fsync", "data/", shared + "/"]),
            ("get", ["rsync", "-a", "--fsync", shared + "/", "data/"])])
        # the first teammate fetched the data from the lab server, untimed, and each shared folder was set up its tool's way
        self.assertEqual(steps.count(("untimed", "s2r")), 3)
        self.assertEqual(steps.count(["dvc", "remote", "add", "shared", shared]), 2)
        self.assertIn(["datalad", "create-sibling", "-s", "shared", shared], steps)
        self.assertIn(["datalad", "clone", shared, str(work / "project")], steps)
        self.assertEqual([tool.name for tool in tools.available("unused").values() if tool.supports(case)],
                         ["fetchloom", "dvc", "datalad", "rsync", "rsync+fsync"])

    def test_each_tool_checks_every_file_it_has_its_documented_way_after_an_untimed_download(self):
        case = dict(id="s13", base="s13", files=self.FILES, members=[], prepared=str(self.work / "prepared"))
        (self.work / "prepared/fetchloom").mkdir(parents=True)
        for name in ("data.toml", "data.lock"):
            (self.work / "prepared/fetchloom" / name).write_text(name)
        fetched = []
        with mock.patch.object(tools.Tool, "untimed", lambda tool, scenario, workdir: fetched.append((tool.name, scenario["id"]))), \
             mock.patch.object(lab, "run_group"):
            for adapter in (tools.Fetchloom, tools.Sha256sum, tools.Pooch, tools.Datalad):
                tools.reset(self.work / "work")
                adapter("unused").prepare(case, self.work / "work")
        # each fetched its own copy with its plain download first, outside the clock
        self.assertEqual(fetched, [(name, "s1") for name in ("fetchloom", "sha256sum", "pooch", "datalad")])
        self.assertEqual(tools.Fetchloom("fl").command(case, self.work), ["fl", "status", "--verify"])
        self.assertEqual(self.lines(tools.Sha256sum, "s13", self.FILES)[2], f"sha256sum -c {self.work / 'SHA256SUMS'}")
        self.assertEqual(self.lines(tools.Datalad, "s13", self.FILES)[2], "git annex fsck data")
        self.assertIn("pooch.retrieve(", (Path(tools.Pooch("unused").command(case, self.work)[1])).read_text())
        # the plain download is curl's own, its check sha256sum's
        self.assertEqual(self.lines(tools.Sha256sum, "s1", self.FILES)[2].split()[:2], ["curl", "-q"])
        self.assertEqual([tool.name for tool in tools.available("unused").values() if tool.supports(case)],
                         ["fetchloom", "pooch", "datalad", "sha256sum"])

    def test_curl_follows_each_redirect_and_every_tool_fetches_the_redirected_links(self):
        redirected = [dict(item, url=fixtures.link("key", item["name"], True)) for item in self.FILES]
        curl = self.lines(tools.Curl, "s2r", redirected)[2].split()
        # every transfer after --next starts without the options before it, so each gets its own
        self.assertEqual(curl.count("-L"), len(redirected))
        self.assertEqual([word for word in curl if word.startswith("https://")], [item["url"] for item in redirected])
        aria2 = (self.work / "aria2.txt")
        tools.Aria2c("unused").command(dict(id="s2r", files=redirected, members=[]), self.work)
        self.assertIn("https://lab.flb/r/key/file-00000.bin\n", aria2.read_text())
        tools.Pooch("unused").command(dict(id="s2r", files=redirected, members=[]), self.work)
        self.assertIn("https://lab.flb/r/key/file-00001.bin", (self.work / "registry.json").read_text())

    def test_every_tool_keeps_to_four_requests_a_host_by_its_own_flags(self):
        self.assertEqual(tools.BUDGET, 4)
        self.assertEqual(tools.Fetchloom("unused").env(self.work)["FETCHLOOM_HOST_JOBS"], "4")
        curl = self.lines(tools.Curl, "s2", self.FILES)[2].split()
        self.assertEqual(curl[curl.index("--parallel-max") + 1], "4")
        aria2 = self.lines(tools.Aria2c, "s2", self.FILES)[2].split()
        self.assertEqual((aria2[aria2.index("-j") + 1], aria2[aria2.index("-x") + 1]), ("4", "4"))
        self.assertEqual(tools.Dvc("unused").command(dict(id="s2"), self.work)[-2:], ["-j", "4"])
        tools.Datalad("unused").command(dict(id="s2"), self.work)
        self.assertEqual((self.work / "command.sh").read_text().splitlines()[-1], "datalad get -J 4 data")

    def test_pooch_times_its_calls_inside_an_interpreter_that_has_already_imported_it(self):
        stub = self.work / "stub"
        stub.mkdir()
        # a stand-in for pooch that writes down when it was imported and what each call asked for
        (stub / "pooch.py").write_text(
            "import os\n"
            "with open(os.environ['STEPS'], 'a') as steps:\n"
            "    steps.write('imported\\n')\n"
            "def retrieve(url, known_hash, fname, path, processor):\n"
            "    with open(os.environ['STEPS'], 'a') as steps:\n"
            "        steps.write(f'{url} {known_hash} {fname} {path} {processor}\\n')\n"
            "    if fname == os.environ.get('STOP_AT'):\n"
            "        raise KeyboardInterrupt\n")
        tool = tools.Pooch("unused")
        argv = tool.command(dict(id="s1", files=self.FILES, members=[]), self.work)
        steps = self.work / "steps"
        env = dict(os.environ, PYTHONPATH=str(stub), STEPS=str(steps), POOCH_CACHE=str(self.work / "cache"))
        ran = subprocess.run([sys.executable, argv[1]], env=env, capture_output=True, text=True)
        self.assertEqual(ran.returncode, 0, ran.stderr)
        # the script marks when its calls began, on the clock every process shares, for faults to count from
        began = tool.anchor(self.work)()
        self.assertIsInstance(began, float)
        self.assertLessEqual(began, time.monotonic())
        self.assertIsNone(tools.Curl("unused").anchor(self.work))
        self.assertEqual(steps.read_text().splitlines(), ["imported"] + [
            f"{item['url']} sha256:{item['sha256']} {item['name']} {self.work / 'cache'} None" for item in self.FILES])
        calls = json.loads((self.work / "calls.json").read_text())
        self.assertEqual(sorted(calls), ["import_seconds", "sys_seconds", "user_seconds", "wall_seconds"])
        result = tool.timed(dict(wall_seconds=9.0, user_seconds=2.0, sys_seconds=1.0, maxrss_bytes=5), self.work)
        self.assertEqual({key: result[key] for key in calls}, calls)
        self.assertEqual(result["process"], dict(wall_seconds=9.0, user_seconds=2.0, sys_seconds=1.0))
        self.assertEqual((result["clock"], result["maxrss_bytes"]), ("call inside a warm interpreter", 5))
        self.assertFalse((self.work / "calls.json").exists())
        self.assertIsNone(tool.anchor(self.work)())
        # stopped in a call, as s7's first attempt is, the script still reports how long its calls ran
        env["STOP_AT"] = self.FILES[0]["name"]
        stopped = subprocess.run([sys.executable, argv[1]], env=env, capture_output=True, text=True)
        self.assertNotEqual(stopped.returncode, 0)
        self.assertEqual(sorted(json.loads((self.work / "calls.json").read_text())), sorted(calls))
        # without a report the process's own times stand, and the row says which clock they are
        (self.work / "calls.json").unlink()
        self.assertEqual(tool.timed(dict(wall_seconds=9.0), self.work), dict(wall_seconds=9.0, clock="process start to exit"))
        self.assertEqual(tools.Curl("unused").timed(dict(wall_seconds=9.0), self.work), dict(wall_seconds=9.0, clock="process start to exit"))

    def test_each_case_runs_the_tools_of_the_design(self):
        self.assertEqual([cls.name for cls in tools.CLASSES],
                         ["fetchloom", "curl", "curl+sync", "aria2c", "pooch", "dvc", "datalad", "rsync", "rsync+fsync", "sha256sum", "cp"])
        six = {"fetchloom", "curl", "aria2c", "pooch", "dvc", "datalad"}
        # the flush shows its cost only where many files are written, a second project is for the tools that can reuse
        # local files, and cp copies the first; dvc and datalad track files, not archives
        expected = {"s1": six, "s2r": six | {"curl+sync"}, "s3": six | {"curl+sync"}, "s5": {"fetchloom", "dvc", "datalad", "cp"},
                    "s6": six, "s7": six, "s10": six, "s12": six, "s14": six, "s4": {"fetchloom", "curl", "curl+sync", "aria2c", "pooch"},
                    "s8": {"fetchloom", "curl", "curl+sync", "aria2c", "pooch"}, "s11": {"fetchloom", "dvc", "datalad", "rsync", "rsync+fsync"},
                    "s13": {"fetchloom", "sha256sum", "pooch", "datalad"}}
        adapters = tools.available("unused")
        self.assertEqual({scenario: {name for name, tool in adapters.items() if tool.supports(dict(id=scenario))}
                          for scenario in fixtures.ALL_SCENARIOS}, expected)

    def test_a_second_project_is_set_up_after_the_untimed_first(self):
        populated = []

        class Probe(tools.Tool):
            name = "probe"

            def populate(self, scenario, workdir):
                populated.append(scenario["id"])
                (workdir / "project" / scenario["id"]).write_text("")

            def command(self, scenario, workdir):
                return ["true"]

        with mock.patch.object(tools.lab, "run_group") as run:
            Probe("unused").prepare(dict(id="s5"), self.work)
        # the cache comes from an untimed run of s2r, then a project of its own takes s5's files
        self.assertEqual(populated, ["s2r", "s5"])
        self.assertEqual(run.call_count, 1)
        self.assertEqual(sorted(path.name for path in (self.work / "first-project").iterdir()), ["s2r"])
        self.assertEqual(sorted(path.name for path in (self.work / "project").iterdir()), ["s5"])

    def test_the_second_project_is_filled_by_a_copy_of_the_first(self):
        served = self.work / "www"
        (served / "key").mkdir(parents=True)
        (served / "key/file-00000.bin").write_bytes(b"abc")
        case = dict(id="s5", base="s2r", members=[], files=[dict(name="file-00000.bin", sha256=hashlib.sha256(b"abc").hexdigest(),
                                                               size=3, url="https://lab.flb/r/key/file-00000.bin")])
        with mock.patch.object(lab, "ROOT", self.work):
            tools.reset(self.work / "cp")
            tools.Cp("unused").prepare(case, self.work / "cp")
            # the first project holds the files as the server has them; the second starts empty
            cp = tools.Cp("unused")
            work = self.work / "cp"
            self.assertEqual((work / "first-project/data/file-00000.bin").read_bytes(), b"abc")
            self.assertEqual(list((work / "project/data").iterdir()), [])
            self.assertEqual(cp.command(case, work), ["cp", "-a", "--reflink=auto", f"{work}/first-project/data/.", f"{work}/project/data/"])
            subprocess.run(cp.command(case, work), check=True)
            self.assertEqual((work / "project/data/file-00000.bin").read_bytes(), b"abc")
            self.assertEqual(cp.outputs(case, work), [(work / "project/data/file-00000.bin", hashlib.sha256(b"abc").hexdigest())])

    def test_dvc_pulls_into_a_copy_of_its_prepared_project_with_its_cache_in_the_work_folder(self):
        prepared = self.work / "prepared"
        (prepared / "dvc" / ".dvc").mkdir(parents=True)
        (prepared / "dvc" / "data.dvc").write_text("outs: []\n")
        workdir = self.work / "run"
        dvc = tools.Dvc("unused")
        with mock.patch.object(tools.subprocess, "run") as configured:
            dvc.prepare(dict(id="s1", prepared=str(prepared)), workdir)
        self.assertEqual((workdir / "project/data.dvc").read_text(), "outs: []\n")
        # the cache is in the measured folder, so its disk use counts as fetchloom's does
        self.assertEqual(configured.call_args.args[0], ["dvc", "config", "cache.dir", str(workdir / "cache/tool")])
        self.assertEqual((configured.call_args.kwargs["cwd"], configured.call_args.kwargs["check"]), (workdir / "project", True))
        self.assertEqual(dvc.cwd(workdir), workdir / "project")
        self.assertEqual(dvc.command(dict(id="s1"), workdir), ["dvc", "pull", "-j", "4"])


class DiskTests(unittest.TestCase):
    LSBLK = json.dumps({"blockdevices": [
        {"name": "loop2", "maj:min": "7:2", "model": None, "rota": True, "tran": None, "type": "loop", "pkname": None},
        {"name": "sdb", "maj:min": "8:16", "model": "Virtual Disk", "rota": True, "tran": None, "type": "disk", "pkname": None,
         "children": [{"name": "sdb1", "maj:min": "8:17", "model": None, "rota": True, "tran": None, "type": "part", "pkname": "sdb"}]},
        {"name": "nvme0n1", "maj:min": "259:1", "model": "Microsoft NVMe Direct Disk", "rota": False, "tran": "nvme", "type": "disk",
         "pkname": None, "children": [{"name": "nvme0n1p1", "maj:min": "259:2", "model": None, "rota": "0", "tran": "nvme",
                                       "type": "part", "pkname": "nvme0n1"}]}]})

    def disks(self, lsblk, devices):
        with tempfile.TemporaryDirectory() as folder:
            loop = Path(folder) / "loop2" / "loop"
            loop.mkdir(parents=True)
            (loop / "backing_file").write_text("/lab/images/ext4.img\n")
            (loop / "dio").write_text("0\n")
            with mock.patch.object(lab, "ROOT", Path("/lab")), mock.patch.object(lab, "SYS_BLOCK", Path(folder)), \
                 mock.patch.object(lab.subprocess, "check_output", side_effect=lsblk), \
                 mock.patch.object(lab.os.path, "ismount", side_effect=lambda path: str(path) in devices), \
                 mock.patch.object(lab.os, "stat", side_effect=lambda path: mock.Mock(st_dev=os.makedev(*devices[str(path)]))):
                return lab.disks(["ext4", "xfs"])

    def test_a_run_names_the_disk_under_the_lab_and_under_each_image(self):
        nvme = dict(disk="nvme0n1", model="Microsoft NVMe Direct Disk", rotational=False, transport="nvme")
        found = self.disks(lambda *args, **kwargs: self.LSBLK,
                           {"/lab": (259, 2), "/lab/fs/ext4": (7, 2), "/lab/images/ext4.img": (259, 2)})
        self.assertEqual(found, dict(
            root=dict(path="/lab", device="/dev/nvme0n1p1", **nvme),
            ext4=dict(path="/lab/fs/ext4", device="/dev/loop2", disk="loop2", model=None, rotational=True, transport=None,
                      backing_file="/lab/images/ext4.img", direct_io=False,
                      backing=dict(path="/lab/images/ext4.img", device="/dev/nvme0n1p1", **nvme))))
        # a partition of a network-attached disk is named with its disk's model too
        found = self.disks(lambda *args, **kwargs: self.LSBLK, {"/lab": (8, 17)})
        self.assertEqual(found["root"], dict(path="/lab", device="/dev/sdb1", disk="sdb", model="Virtual Disk",
                                             rotational=True, transport=None))

    def test_a_disk_lsblk_cannot_name_is_kept_by_its_numbers(self):
        def missing(*args, **kwargs):
            raise FileNotFoundError("lsblk")
        found = self.disks(missing, {"/lab": (259, 2)})
        self.assertEqual(found["root"], dict(path="/lab", device="259:2"))

    def test_a_volume_on_a_partition_is_named_by_the_disk_under_both(self):
        listed = json.dumps({"blockdevices": [
            {"name": "nvme0n1", "maj:min": "259:0", "model": "Samsung SSD 990 PRO", "rota": False, "tran": "nvme", "type": "disk",
             "pkname": None, "children": [
                 {"name": "nvme0n1p3", "maj:min": "259:3", "model": None, "rota": False, "tran": "nvme", "type": "part",
                  "pkname": "nvme0n1", "children": [
                      {"name": "dm_crypt-0", "maj:min": "253:0", "model": None, "rota": False, "tran": None, "type": "crypt",
                       "pkname": "nvme0n1p3", "children": [
                           {"name": "vg-root", "maj:min": "253:1", "model": None, "rota": False, "tran": None, "type": "lvm",
                            "pkname": "dm_crypt-0"}]}]}]}]})
        found = self.disks(lambda *args, **kwargs: listed, {"/lab": (253, 1)})
        self.assertEqual(found["root"], dict(path="/lab", device="/dev/vg-root", disk="nvme0n1", model="Samsung SSD 990 PRO",
                                             rotational=False, transport="nvme"))
        self.assertIsNone(lab.unsuitable(found["root"]))

    def test_a_rotational_or_network_attached_disk_is_unsuitable(self):
        for record, reason in (
                (dict(disk="sdb", model="Virtual Disk", rotational=True, transport=None), "rotational"),
                (dict(disk="nvme1n1", model="Amazon Elastic Block Store", rotational=False, transport="nvme"), "network-attached"),
                (dict(disk="nvme0n1", model="MSFT NVMe Accelerator v1.0", rotational=False, transport="nvme"), "network-attached"),
                (dict(disk="sdc", model="PersistentDisk", rotational=False, transport=None), "network-attached"),
                (dict(disk="sdd", model="LIO-ORG", rotational=False, transport="iscsi"), "network-attached"),
                (dict(disk="nbd0", model=None, rotational=False, transport=None), "network-attached"),
                (dict(disk="nvme0n1", model="Microsoft NVMe Direct Disk", rotational=False, transport="nvme"), None),
                (dict(disk="sda", model="Samsung SSD 870", rotational=False, transport="sata"), None),
                # btrfs and zfs name no block device, so lsblk cannot say
                (dict(path="/lab", device="0:45"), None)):
            with self.subTest(record=record):
                self.assertEqual(lab.unsuitable(record), reason)

    def require_local_disk(self, number):
        def stat(path, *args, **kwargs):
            if str(path) != "/lab":
                raise FileNotFoundError(errno.ENOENT, "missing", str(path))
            return mock.Mock(st_dev=os.makedev(*number))
        stderr = io.StringIO()
        with mock.patch.object(lab, "ROOT", Path("/lab/fl-bench/root")), \
             mock.patch.object(lab.subprocess, "check_output", return_value=self.LSBLK), \
             mock.patch.object(lab.os, "stat", side_effect=stat), contextlib.redirect_stderr(stderr):
            lab.require_local_disk()
        return stderr.getvalue()

    def test_setup_refuses_a_root_on_a_rotational_disk_before_it_exists(self):
        with self.assertRaises(SystemExit) as refused:
            self.require_local_disk((8, 17))
        self.assertIn("/dev/sdb1 (Virtual Disk), a rotational disk; set FL_BENCH_ROOT to a folder on a local SSD",
                      str(refused.exception))
        self.assertEqual(self.require_local_disk((259, 2)), "")
        self.assertIn("could not tell which disk holds /lab", self.require_local_disk((0, 45)))

    def test_setup_checks_the_disk_before_it_changes_anything(self):
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder) / "owned.json").write_text("{}")
            with mock.patch.object(lab, "ROOT", Path(folder)), mock.patch.object(lab, "require_root"), \
                 mock.patch.object(lab, "require_local_disk", side_effect=SystemExit("refused")), \
                 mock.patch.object(lab, "teardown") as teardown, self.assertRaises(SystemExit):
                lab.setup()
            teardown.assert_not_called()


class LabHelperTests(unittest.TestCase):
    def test_cpu_lists_name_available_cpus(self):
        self.assertEqual(lab.cpu_list(" ", available=[3, 1]), (1, 3))
        with self.assertRaisesRegex(ValueError, "no CPUs are available"):
            lab.cpu_list("", available=[])
        with mock.patch.object(lab.os, "sched_getaffinity", return_value={0, 1}):
            self.assertEqual(lab.cpu_choice("0-1"), (0, 1))
            with self.assertRaisesRegex(argparse.ArgumentTypeError, r"CPUs are not available: \[5\]"):
                lab.cpu_choice("1,5")

    def test_a_group_left_behind_is_killed_then_given_up_on(self):
        clock = iter(range(0, 100))
        with mock.patch.object(lab.time, "monotonic", side_effect=lambda: next(clock)), \
             mock.patch.object(lab.time, "sleep"), mock.patch.object(lab.os, "killpg") as kill:
            lab.end_group(4242)
        # probed until the deadline, killed, then probed for five seconds more
        self.assertEqual(kill.call_args_list[1], mock.call(4242, lab.signal.SIGKILL))
        self.assertTrue(all(call == mock.call(4242, 0) for call in kill.call_args_list[2:]))
        with mock.patch.object(lab.os, "killpg", side_effect=[None, ProcessLookupError]) as kill, \
             mock.patch.object(lab.time, "sleep"):
            lab.end_group(4242)
        self.assertEqual(kill.call_args_list, [mock.call(4242, 0), mock.call(4242, lab.signal.SIGKILL)])

    def test_a_group_whose_command_ran_past_its_time_is_still_reaped(self):
        # the group is gone by the time it is killed, as when its command ended on its own
        with mock.patch.object(lab.os, "killpg", side_effect=ProcessLookupError), self.assertRaises(subprocess.TimeoutExpired):
            lab.run_group([sys.executable, "-c", "import time; time.sleep(.3)"], timeout=.05)

    def test_commands_write_scratch_files_under_the_lab_once_it_has_a_scratch_folder(self):
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(lab, "ROOT", Path(folder)), \
             mock.patch.object(lab.subprocess, "run") as run:
            lab.call(["ip", "link"])
            self.assertNotIn("env", run.call_args.kwargs)
            (Path(folder) / "scratch").mkdir()
            lab.call(["ip", "link"])
            self.assertEqual(run.call_args.kwargs["env"]["TMPDIR"], str(Path(folder) / "scratch"))
            self.assertEqual(run.call_args.args[0], ["ip", "link"])

    def test_the_lab_refuses_to_run_without_root(self):
        with mock.patch.object(lab.os, "geteuid", return_value=1000), \
             self.assertRaisesRegex(SystemExit, "the lab needs root for namespaces, mounts and drop_caches"):
            lab.require_root()
        with mock.patch.object(lab.os, "geteuid", return_value=0):
            self.assertIsNone(lab.require_root())

    def test_the_lab_writes_out_the_test_filesystems_mounted_under_it_and_then_their_images(self):
        root = Path("/srv/fl-bench")
        with mock.patch.object(lab, "ROOT", root), mock.patch.object(lab.os.path, "ismount", side_effect=lambda path: path.name == "xfs"):
            self.assertEqual(lab.filesystems(), [root / "fs" / "xfs", root / "images"])
        # syncfs of no file fails as the kernel says, and touches no filesystem
        with self.assertRaises(OSError) as raised:
            lab._syncfs(-1)
        self.assertEqual(raised.exception.errno, errno.EBADF)
        with tempfile.TemporaryFile() as written:
            self.assertIsNone(lab._syncfs(written.fileno()))

    def test_dropping_caches_writes_out_the_lab_first_then_reads_the_given_files_back(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            drop, served = root / "drop_caches", root / "served.bin"
            served.write_bytes(b"abc")
            flushed = []
            with mock.patch.object(lab, "require_root"), mock.patch.object(lab, "DROP", drop), \
                 mock.patch.object(lab, "filesystems", return_value=[root]), \
                 mock.patch.object(lab, "flush", side_effect=lambda *paths: flushed.append((paths, drop.exists()))):
                lab.drop_caches([served])
                # the kernel drops only clean pages, so the writes go out before the drop
                self.assertEqual((flushed, drop.read_text()), ([((root,), False)], "3\n"))
                with self.assertRaises(FileNotFoundError):
                    lab.drop_caches([root / "gone.bin"])


class LabLifecycleTests(unittest.TestCase):
    """setup, teardown and profiles, with the machine paths moved to a scratch folder and ip and tc
    stood in."""

    def setUp(self):
        self.fresh()

    def fresh(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root, self.ca, self.hosts = Path(folder.name) / "lab", Path(folder.name) / "fl-bench.crt", Path(folder.name) / "hosts"
        self.hosts.write_text("127.0.0.1 localhost\n")
        self.system_roots = Path(folder.name) / "roots.crt"
        self.system_roots.write_text("system roots\n")

    @contextlib.contextmanager
    def machine(self, networks="", link=1, shown=None):
        """the lab's paths in the scratch folder; ip lists ``networks``, ``link`` is the exit of a
        look for the client link, and tc shows ``shown`` for each device."""
        def show(argv, **_):
            return shown[argv[-2]] if argv[-5:-2] == ["qdisc", "show", "dev"] else networks
        with mock.patch.object(lab, "ROOT", self.root), mock.patch.object(lab, "LEGACY_CA", self.ca), \
             mock.patch.object(lab, "HOSTS", self.hosts), mock.patch.object(lab, "SYSTEM_BUNDLE", self.system_roots), \
             mock.patch.object(lab, "require_root"), \
             mock.patch.object(lab.subprocess, "check_output", side_effect=show), \
             mock.patch.object(lab.subprocess, "run", return_value=subprocess.CompletedProcess([], link, "", "")):
            yield

    def make_ca(self, argv):
        """what openssl leaves, for a setup whose commands are stood in: the lab's ca."""
        if argv[:2] == ["openssl", "req"] and "-x509" in argv:
            (self.root / "cert" / "ca.crt").write_text("lab ca\n")

    def test_setup_refuses_to_replace_what_it_did_not_make(self):
        for name, made, networks, link, said in [
            ("a folder with files", lambda: (self.root / "results").mkdir(parents=True), "", 1, "refusing to overwrite unowned {root}$"),
            ("a namespace", lambda: None, f"{lab.NS} (id: 0)\n", 1, "unowned benchmark network already exists"),
            ("a link", lambda: None, "", 0, "unowned benchmark network already exists"),
        ]:
            with self.subTest(name):
                self.fresh()
                made()
                with self.machine(networks, link), mock.patch.object(lab, "call") as call, \
                     self.assertRaisesRegex(SystemExit, said.format(root=self.root)):
                    lab.setup()
                call.assert_not_called()
                self.assertFalse((self.root / "owned.json").exists())

    def test_a_setup_step_that_fails_tears_down_the_lab_it_replaced_and_what_it_made(self):
        self.root.mkdir()
        (self.root / "owned.json").write_text("{}")
        seen = []

        def teardown(keep_logs=False):
            seen.append((json.loads((self.root / "owned.json").read_text()), keep_logs))
            shutil.rmtree(self.root)
            return []

        with self.machine(), mock.patch.object(lab, "teardown", side_effect=teardown), \
             mock.patch.object(lab, "call", side_effect=subprocess.CalledProcessError(1, "openssl")) as call, \
             self.assertRaises(subprocess.CalledProcessError):
            lab.setup()
        # the lab already there first, then the one set up again, whose marker lets teardown know it is the lab's, and
        # whose server log a failed setup keeps
        self.assertEqual(seen, [({}, False), ({"image_gib": 12}, True)])
        self.assertEqual(call.call_args.args[0][:2], ["openssl", "req"])
        # the machine's own hosts file and trust store are never touched
        self.assertEqual((self.hosts.read_text(), self.ca.exists()), ("127.0.0.1 localhost\n", False))

    def test_the_server_sends_each_redirected_path_on_to_the_storage_host(self):
        config = lab.nginx_config(Path("/lab/cert"))
        self.assertIn("        server_name lab.flb;\n        location ~ ^/r/(.*)$ {\n            return 302 https://store.flb/$1;\n", config)
        self.assertIn("        server_name store.flb;\n", config)
        self.assertIn(f"    log_format bench escape=json '{lab.ACCESS_FORMAT}';\n", config)
        self.assertEqual((lab.HOST_LINE, lab.ORIGINS), ("10.77.0.2 lab.flb store.flb\n", ("https://lab.flb", "https://store.flb")))

    @contextlib.contextmanager
    def lab_to_take_down(self, fail=(), mounted=("ext4",), unmounts=True, pids="4242 4243\n"):
        """a lab to take down, with ip, umount and kill stood in; returns the steps it ran. `fail` names the argv starts
        that raise, `mounted` the test filesystems that look mounted, and `unmounts` whether umount takes one off."""
        mounted = set(mounted)
        (self.root / "fs/ext4").mkdir(parents=True)
        (self.root / "owned.json").write_text("{}")
        (self.root / "nginx-error.log").write_text("server said\n")
        self.ca.write_text("ca")
        self.hosts.write_text("127.0.0.1 localhost\n10.77.0.2 lab.flb store.flb # fl-bench\n10.0.0.9 other\n")
        steps = []

        def ran(argv, **_):
            steps.append(argv)
            # the link is gone once it is asked about
            return subprocess.CompletedProcess(argv, int(argv[:3] == ["ip", "link", "show"]),
                                               pids if argv[:3] == ["ip", "netns", "pids"] else "", "")

        def call(argv, **_):
            steps.append(argv)
            if argv[0] in fail:
                raise subprocess.CalledProcessError(32, argv)
            if argv[0] == "umount" and unmounts:
                mounted.discard(Path(argv[1]).name)

        with mock.patch.object(lab.subprocess, "run", side_effect=ran), mock.patch.object(lab, "call", side_effect=call), \
             mock.patch.object(lab.subprocess, "check_output", return_value=""), \
             mock.patch.object(lab.os.path, "ismount", side_effect=lambda path: Path(path).name in mounted), \
             mock.patch.object(lab.os, "kill", side_effect=[None, ProcessLookupError]), mock.patch.object(lab.time, "sleep"):
            yield steps

    def test_teardown_undoes_each_step_in_an_order_that_lets_it_work_and_leaves_the_rest_of_the_machine(self):
        with self.machine(), contextlib.redirect_stdout(io.StringIO()) as said:
            self.assertEqual(lab.teardown(), [])
        self.assertEqual(said.getvalue(), "lab is already absent\n")
        with self.machine(), self.lab_to_take_down() as steps, contextlib.redirect_stdout(io.StringIO()) as said:
            self.assertEqual(lab.teardown(), [])
        # the server stops before its namespace goes, the mount before the folder, and what an earlier lab wrote is undone
        self.assertEqual(steps, [["ip", "netns", "pids", lab.NS], ["umount", self.root / "fs/ext4"], ["ip", "netns", "del", lab.NS],
                                 ["ip", "link", "del", lab.CLIENT], ["ip", "link", "show", lab.CLIENT], ["update-ca-certificates"]])
        self.assertEqual(self.hosts.read_text(), "127.0.0.1 localhost\n10.0.0.9 other\n")
        self.assertEqual((self.ca.exists(), self.root.exists()), (False, False))
        self.assertEqual(said.getvalue(), "lab removed, including its results; copy wanted results before teardown\n")

    def test_teardown_goes_on_past_a_step_that_fails_and_leaves_the_lab_and_its_logs_for_another_try(self):
        with self.machine(), self.lab_to_take_down(fail=("umount",)) as steps, contextlib.redirect_stderr(io.StringIO()) as said:
            failed = lab.teardown()
        # the failed unmount stops nothing: the namespace, the link and the earlier lab's changes are still undone
        for step in (["umount", self.root / "fs/ext4"], ["ip", "netns", "del", lab.NS], ["ip", "link", "del", lab.CLIENT],
                     ["update-ca-certificates"]):
            self.assertIn(step, steps)
        self.assertEqual(self.hosts.read_text(), "127.0.0.1 localhost\n10.0.0.9 other\n")
        self.assertEqual(len(failed), 1)
        self.assertRegex(failed[0], "the ext4 mount: .*umount")
        self.assertIn(f"could not undo {failed[0]}", said.getvalue())
        self.assertIn("is left in place, with its logs", said.getvalue())
        self.assertEqual((self.root / "nginx-error.log").read_text(), "server said\n")

    def test_a_mount_that_is_still_there_keeps_the_folder_though_no_step_failed(self):
        with self.machine(), self.lab_to_take_down(unmounts=False), contextlib.redirect_stderr(io.StringIO()):
            failed = lab.teardown()
        self.assertEqual(failed, [f"{self.root / 'fs/ext4'} is still mounted"])
        self.assertTrue((self.root / "owned.json").exists())

    def test_a_setup_that_failed_keeps_the_servers_log_beside_the_folder(self):
        with self.machine(), self.lab_to_take_down(mounted=()), contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(lab.teardown(keep_logs=True), [])
        self.assertEqual((self.root.parent / "lab-setup-failed.log").read_text(), "server said\n")
        self.assertFalse(self.root.exists())

    def test_cleanup_steps_all_run_in_order_whatever_one_does_and_ctrl_c_waits_until_they_end(self):
        ran = []

        def step(name, error=None):
            def run():
                ran.append((name, signal.getsignal(signal.SIGINT)))
                if error:
                    raise error
            return run

        failed = lab.attempt([("first", step("first")), ("second", step("second", OSError("busy"))), ("third", step("third"))])
        self.assertEqual([name for name, _ in ran], ["first", "second", "third"])
        self.assertEqual(failed, ["second: busy"])
        # while they run, ctrl-c is held off, and it is back as it was afterwards
        ran.clear()
        before = signal.getsignal(signal.SIGINT)
        with contextlib.redirect_stderr(io.StringIO()) as said:
            lab.undo([("held", step("held", RuntimeError("no")))])
        self.assertEqual(ran, [("held", signal.SIG_IGN)])
        self.assertEqual((signal.getsignal(signal.SIGINT), said.getvalue()), (before, "could not undo held: no\n"))

    def test_a_guarded_run_undoes_what_it_changed_when_it_fails_or_is_stopped_by_sigterm(self):
        folder = self.root / "work"
        folder.mkdir(parents=True)
        (self.root / "owned.json").write_text("{}")
        with mock.patch.object(lab, "ROOT", self.root), mock.patch.object(lab, "profile") as profile:
            # a run that fails: the link goes back to lan and the work folder goes, though the first step could fail
            profile.side_effect = RuntimeError("tc is gone")
            with contextlib.redirect_stderr(io.StringIO()) as said, self.assertRaisesRegex(ValueError, "the run"):
                with lab.guarded([folder]):
                    raise ValueError("the run")
            self.assertFalse(folder.exists())
            self.assertIn("could not undo the link's profile: tc is gone", said.getvalue())
            # SIGTERM stops it as ctrl-c would, through its cleanup, and the handler is put back
            profile.side_effect = None
            folder.mkdir()
            before = signal.getsignal(signal.SIGTERM)
            with self.assertRaises(SystemExit) as stopped, lab.guarded([folder]):
                signal.raise_signal(signal.SIGTERM)
            self.assertEqual(stopped.exception.code, 128 + signal.SIGTERM)
            profile.assert_called_with("lan")
            self.assertFalse(folder.exists())
            self.assertEqual(signal.getsignal(signal.SIGTERM), before)

    def test_a_run_reads_names_from_a_hosts_file_of_its_own_in_a_private_mount_namespace(self):
        steps = []
        with self.machine(), mock.patch.object(lab.os, "unshare", side_effect=lambda flag: steps.append(("unshare", flag))), \
             mock.patch.object(lab, "call", side_effect=lambda argv: steps.append(list(argv))):
            self.root.mkdir()
            lab.private_hosts()
            written = (self.root / "hosts").read_text()
        # the mounts stay inside the namespace, and the machine's own hosts file is only read
        self.assertEqual(steps, [("unshare", lab.os.CLONE_NEWNS), ["mount", "--make-rprivate", "/"],
                                 ["mount", "--bind", self.root / "hosts", self.hosts]])
        self.assertEqual((written, self.hosts.read_text()), ("127.0.0.1 localhost\n" + lab.HOST_LINE, "127.0.0.1 localhost\n"))

    def veth(self, **states):
        """ethtool stood in for one veth end: -k lists its features, -K sets the ones named unless the device holds it on."""
        listed = {"tcp-segmentation-offload": "on", "generic-segmentation-offload": "on", "generic-receive-offload": "on",
                  "large-receive-offload": "off [fixed]", **states}
        commands = []

        def show(argv, **_):
            self.assertEqual(argv[-3:-1], ["ethtool", "-k"])
            return "Features for dev:\nrx-checksumming: on\n" + "".join(
                f"{name}: {state}\n\ttx-nocache-copy: off\n" for name, state in listed.items())

        def set_off(argv, **_):
            commands.append(argv)
            names = dict(lab.OFFLOADS)
            for short in argv[argv.index("-K") + 2::2]:
                if listed[names[short]] != "on [fixed]":
                    listed[names[short]] = "off"

        return commands, mock.patch.object(lab.subprocess, "check_output", side_effect=show), mock.patch.object(lab, "call", side_effect=set_off)

    def test_the_offloads_go_off_with_ethtool_at_both_ends_and_what_is_left_is_recorded(self):
        commands, shown, set_off = self.veth()
        with shown, set_off:
            client = lab.disable_offloads([], lab.CLIENT)
            server = lab.disable_offloads(["ip", "netns", "exec", lab.NS], lab.SERVER)
        # lro is listed fixed off here, so there is nothing to set for it
        self.assertEqual(commands, [["ethtool", "-K", lab.CLIENT, "tso", "off", "gso", "off", "gro", "off"],
                                    ["ip", "netns", "exec", lab.NS, "ethtool", "-K", lab.SERVER, "tso", "off", "gso", "off", "gro", "off"]])
        self.assertEqual(client, server)
        self.assertEqual(client, {"tcp-segmentation-offload": "off", "generic-segmentation-offload": "off",
                                  "generic-receive-offload": "off", "large-receive-offload": "off [fixed]"})
        # a device that lets lro be set gets it set too
        commands, shown, set_off = self.veth(**{"large-receive-offload": "on"})
        with shown, set_off:
            self.assertEqual(lab.disable_offloads([], lab.CLIENT)["large-receive-offload"], "off")
        self.assertEqual(commands[0][-2:], ["lro", "off"])

    def test_an_offload_that_stays_on_or_is_not_listed_stops_setup(self):
        _, shown, set_off = self.veth(**{"generic-receive-offload": "on [fixed]"})
        with shown, set_off, self.assertRaisesRegex(RuntimeError, "flb-client has generic-receive-offload on"):
            lab.disable_offloads([], lab.CLIENT)
        with mock.patch.object(lab.subprocess, "check_output", return_value="Features for dev:\nrx-checksumming: on\n"), \
             mock.patch.object(lab, "call"), self.assertRaisesRegex(RuntimeError, "shows no tcp-segmentation-offload"):
            lab.disable_offloads([], lab.CLIENT)
        # setup tears the lab down and raises, rather than shaping a link whose queue limit counts 64 KB packets
        with self.machine(), mock.patch.object(lab, "require_local_disk"), \
             mock.patch.object(lab, "call", side_effect=lambda argv, **_: self.make_ca(argv)), \
             mock.patch.object(lab, "disable_offloads", side_effect=RuntimeError("still on")), \
             mock.patch.object(lab, "teardown") as teardown, self.assertRaisesRegex(RuntimeError, "still on"):
            lab.setup()
        teardown.assert_called()

    def test_setup_turns_the_offloads_off_before_nginx_and_keeps_the_state_for_the_results(self):
        state = {"client": {"tcp-segmentation-offload": "off"}, "server": {"tcp-segmentation-offload": "off"}}
        steps = []

        def call(argv, **_):
            self.make_ca(argv)
            steps.append(argv[:2] if argv[0] != "ip" else argv[:4])
            if "nginx" in argv:
                raise RuntimeError("stop here")

        with self.machine(), mock.patch.object(lab, "require_local_disk"), \
             mock.patch.object(lab, "call", side_effect=call), mock.patch.object(lab, "teardown"), \
             mock.patch.object(lab, "disable_offloads", side_effect=[state["client"], state["server"]]) as disable, \
             self.assertRaisesRegex(RuntimeError, "stop here"):
            lab.setup()
        self.assertEqual(disable.call_args_list, [mock.call([], lab.CLIENT), mock.call(["ip", "netns", "exec", lab.NS], lab.SERVER)])
        self.assertEqual(json.loads((self.root / "owned.json").read_text()), {"image_gib": lab.IMAGE_GIB, "offloads": state})

    def test_a_run_reads_the_veths_offloads_as_they_are_now_and_refuses_one_left_on(self):
        off = {"tcp-segmentation-offload": "off", "generic-segmentation-offload": "off", "generic-receive-offload": "off",
               "large-receive-offload": "off [fixed]"}
        on = dict(off, **{"generic-receive-offload": "on"})
        reads = []

        def read(prefix, dev):
            reads.append((list(prefix), dev))
            return on if dev == lab.SERVER else off

        with mock.patch.object(lab, "offload_state", side_effect=read), \
             self.assertRaisesRegex(RuntimeError, "flb-server has generic-receive-offload on"):
            lab.live_offloads()
        # an older marker with a snapshot that says off changes nothing: the live state decides, at the server's end too
        self.assertEqual(reads, [([], lab.CLIENT), (["ip", "netns", "exec", lab.NS], lab.SERVER)])
        with mock.patch.object(lab, "offload_state", return_value=off):
            self.assertEqual(lab.live_offloads(), {"client": off, "server": off})
        # the run stops at its preflight, through the parser, before anything is measured
        self.root.mkdir()
        (self.root / "owned.json").write_text(json.dumps({"image_gib": 12, "offloads": {"client": off, "server": off}}))
        argv = ["run.py", "--fetchloom", "/unused", "--only-tools", "fetchloom", "--fs", "ext4", "--profiles", "home",
                "--scenarios", "s2r", "--out", str(self.root / "results")]
        said = io.StringIO()
        with mock.patch.object(sys, "argv", argv), mock.patch.object(lab, "ROOT", self.root), mock.patch.object(lab, "require_root"), \
             mock.patch.object(run.os.path, "ismount", return_value=True), mock.patch.object(lab, "exclusive"), \
             mock.patch.object(lab, "trees"), mock.patch.object(lab, "offload_state", side_effect=read), \
             stubs.isolated_run(), mock.patch.object(lab, "pin_server", side_effect=AssertionError("the lab was used")), \
             contextlib.redirect_stderr(said), self.assertRaises(SystemExit):
            run.main()
        self.assertTrue(said.getvalue().endswith("flb-server has generic-receive-offload on, so netem's queue limit would count "
                                                  "packets of up to 64 KB; run lab.py teardown, then setup again\n"))
        # and the results keep what was read
        with mock.patch.object(lab, "ROOT", self.root), mock.patch.object(run, "native_versions", return_value=[]), \
             mock.patch.object(run, "python_packages", return_value=[]), mock.patch.object(run, "repo_head", return_value="head"), \
             mock.patch.object(run.subprocess, "check_output", return_value="ext4"):
            meta = run.metadata(SimpleNamespace(fs=[], seed=1, quick=True, profiles=["lan"], offloads={"client": off, "server": off}), {})
        self.assertEqual((meta["offloads"], meta["lab_layout"]), ({"client": off, "server": off}, {"image_gib": 12}))

    def test_a_profile_starts_from_no_shaping_and_must_take_at_both_ends(self):
        with self.machine(), mock.patch.object(lab, "call") as call, \
             self.assertRaisesRegex(RuntimeError, "run lab.py setup before changing a profile"):
            lab.profile("poor")
        call.assert_not_called()
        self.root.mkdir()
        (self.root / "owned.json").write_text("{}")
        server = ["ip", "netns", "exec", lab.NS]
        plain = "qdisc netem 8001: root refcnt 2 limit 1000 delay 150ms loss 3%"
        capped = "qdisc netem 8002: root refcnt 2 limit 959 delay 150ms loss 3% rate 10Mbit"
        for name, shown, said in [("poor", {lab.CLIENT: plain, lab.SERVER: capped}, None),
                                  ("poor", {lab.CLIENT: plain, lab.SERVER: plain}, f"{lab.SERVER} did not take the poor profile: {plain}"),
                                  # a queue the netem default left at 1000 packets, not the profile's time
                                  ("poor", {lab.CLIENT: plain, lab.SERVER: plain + " rate 10Mbit"}, f"{lab.SERVER} did not take the poor profile"),
                                  # a cap the last profile set and this one leaves out
                                  ("lan", {lab.CLIENT: plain, lab.SERVER: capped}, f"{lab.SERVER} did not take the lan profile")]:
            steps = []
            with self.subTest(name=name, said=said), self.machine(shown=shown), \
                 mock.patch.object(lab.subprocess, "run", side_effect=lambda argv, **_: steps.append(argv)), \
                 mock.patch.object(lab, "call", side_effect=lambda argv, **_: steps.append(argv)):
                if said:
                    with self.assertRaisesRegex(RuntimeError, said):
                        lab.profile(name)
                else:
                    lab.profile(name)
                    self.assertEqual(steps, [["tc", "qdisc", "del", "dev", lab.CLIENT, "root"],
                                             ["tc", "qdisc", "add", "dev", lab.CLIENT, "root", "netem", "delay", "150ms", "loss", "3%"],
                                             [*server, "tc", "qdisc", "del", "dev", lab.SERVER, "root"],
                                             [*server, "tc", "qdisc", "add", "dev", lab.SERVER, "root", "netem", "delay", "150ms",
                                              "loss", "3%", "rate", "10mbit", "limit", "959"]])

    def test_the_command_sets_up_tears_down_or_changes_the_profile_under_the_lock(self):
        for argv, calls in [(["setup"], [mock.call.setup((1,))]),
                            (["teardown"], [mock.call.teardown()]),
                            (["profile", "--profile", "poor"], [mock.call.exclusive(), mock.call.exclusive().__enter__(),
                                                                mock.call.profile("poor"), mock.call.exclusive().__exit__(None, None, None)])]:
            stood = mock.MagicMock()
            stood.teardown.return_value = []
            with self.subTest(argv[0]), mock.patch.object(sys, "argv", ["lab.py", *argv, "--cpus", "1"]), \
                 mock.patch.object(lab.os, "sched_getaffinity", return_value={0, 1}), \
                 mock.patch.multiple(lab, setup=stood.setup, teardown=stood.teardown, profile=stood.profile, exclusive=stood.exclusive):
                lab.main()
            self.assertEqual(stood.mock_calls, calls)


if __name__ == "__main__":
    unittest.main()
