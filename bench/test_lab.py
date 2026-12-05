"""lab.py makes the lab's paths, links, cgroups, locks and writes the same way every run."""

import argparse
import contextlib
from email.utils import formatdate
import errno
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

import lab
import run
import stubs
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


class LabServerTests(unittest.TestCase):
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
            # the lab's name resolves only inside a run's own namespace, and only its own ca vouches for the server
            status = subprocess.check_output(
                ["curl", "-sS", "-o", os.devnull, "-w", "%{http_code}", "--max-time", "5", "--noproxy", "*",
                 "--cacert", lab.ROOT / "cert" / "ca.crt", "--resolve", f"{lab.HOST}:443:{lab.SERVER_ADDRESS}",
                 "-H", f"If-Modified-Since: {formatdate(time.time() - 60, usegmt=True)}",
                 f"https://{lab.HOST}/if-modified-since"], text=True)
            self.assertEqual(status, "304")
        finally:
            path.unlink()


class EnvironmentTests(unittest.TestCase):
    def test_environment_inherits_no_keys_or_settings(self):
        inherited = dict(PATH="/usr/bin", LANG="C.UTF-8", HF_TOKEN="hf_x", HUGGING_FACE_HUB_TOKEN="hf_y",
                         ZENODO_TOKEN="z", KAGGLE_KEY="k", KAGGLE_CONFIG_DIR="/k", NETRC="/n",
                         DATAVERSE_API_TOKEN="d", AWS_SECRET_ACCESS_KEY="a", FETCHLOOM_JOBS="1",
                         XDG_CONFIG_HOME="/c", DBUS_SESSION_BUS_ADDRESS="unix:path=/b")
        with mock.patch.dict(lab.os.environ, inherited, clear=True):
            env = lab.environment()
        self.assertEqual({key for key in inherited if key in env}, {"PATH", "LANG"})

    def test_external_client_configuration_is_not_inherited(self):
        inherited = dict(PATH="/usr/bin:/bin", CURL_HOME="/foreign", CURL_CA_BUNDLE="/foreign/ca",
                         GIT_DIR="/foreign/git", GIT_CONFIG_COUNT="1",
                         PYTHONPATH="/foreign/modules", PYTHONHOME="/foreign/python",
                         PYTHONUSERBASE="/foreign/user", PYTHONPYCACHEPREFIX="/foreign/bytecode",
                         DATALAD_RUNTIME_MAX_ANNEX_JOBS="1", DVC_CACHE_DIR="/foreign/dvc", POOCH_CACHE="/foreign/pooch")
        with mock.patch.dict(lab.os.environ, inherited, clear=True):
            env = lab.environment()
        for name in inherited.keys() - {"PATH", "CURL_CA_BUNDLE"}:
            self.assertNotIn(name, env)
        # every tool reads its roots from the lab's own file, in place of whatever the shell named
        self.assertEqual({env[name] for name in lab.TRUST_SETTINGS}, {str(lab.bundle())})
        # a client run as root writes no bytecode into the shared venv
        self.assertEqual(env["PYTHONDONTWRITEBYTECODE"], "1")
        self.assertEqual(env["GIT_CONFIG_NOSYSTEM"], "1")
        self.assertEqual(env["GIT_CONFIG_GLOBAL"], "/dev/null")

    def test_fetchloom_may_reach_the_lab_server_and_nothing_else_the_shell_allowed(self):
        # fetchloom refuses a private address that data.toml names unless the setting lists its origin
        with mock.patch.dict(lab.os.environ, dict(PATH="/usr/bin", FETCHLOOM_ALLOWED_ORIGINS="http://10.0.0.5:9000"), clear=True):
            env = lab.environment()
        self.assertEqual(env["FETCHLOOM_ALLOWED_ORIGINS"], "https://lab.flb,https://store.flb")
        self.assertEqual(tools.Fetchloom("unused").env(Path("/work"))["FETCHLOOM_ALLOWED_ORIGINS"], "https://lab.flb,https://store.flb")


class ProcessTests(unittest.TestCase):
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


class CgroupTests(unittest.TestCase):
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


class FlushTests(unittest.TestCase):
    def test_each_filesystem_is_flushed_once_and_no_other(self):
        devices = {"/lab": 1, "/lab/www": 1, "/lab/fs/ext4": 2, "/lab/fs/xfs": 3}
        flushed = []
        with mock.patch.object(lab.os, "stat", side_effect=lambda path: mock.Mock(st_dev=devices[str(path)])), \
             mock.patch.object(lab.os, "open", side_effect=lambda path, flags: devices[str(path)] * 10), \
             mock.patch.object(lab.os, "close"), \
             mock.patch.object(lab, "_syncfs", side_effect=flushed.append), \
             mock.patch.object(lab.os, "sync", side_effect=AssertionError("a global sync waits on every mount")):
            lab.flush("/lab", "/lab/www", "/lab/fs/ext4", "/lab/fs/xfs", "/lab/fs/ext4")
        self.assertEqual(flushed, [10, 20, 30])

    def test_dropping_caches_flushes_only_the_lab(self):
        with tempfile.TemporaryDirectory() as root:
            drop = Path(root) / "drop_caches"
            with mock.patch.object(lab, "ROOT", Path(root)), \
                 mock.patch.object(lab, "DROP", drop), \
                 mock.patch.object(lab, "require_root"), \
                 mock.patch.object(lab, "flush") as flush, \
                 mock.patch.object(lab.os, "sync", side_effect=AssertionError("a global sync waits on every mount")):
                lab.drop_caches([])
            flush.assert_called_once_with(Path(root) / "images")
            self.assertEqual(drop.read_text(), "3\n")

    def flushed(self, act):
        """the filesystems `act` writes out, in order, as the devices of /lab: the images' disk 1, the
        ext4 test filesystem 2 and the xfs one 3."""
        devices = {"/lab": 1, "/lab/images": 1, "/lab/fs/ext4": 2, "/lab/fs/ext4/work": 2, "/lab/fs/xfs": 3}
        flushed = []
        with mock.patch.object(lab, "ROOT", Path("/lab")), \
             mock.patch.object(lab.os.path, "ismount", return_value=True), \
             mock.patch.object(lab.os, "stat", side_effect=lambda path: mock.Mock(st_dev=devices[str(path)])), \
             mock.patch.object(lab.os, "open", side_effect=lambda path, flags: devices[str(path)]), \
             mock.patch.object(lab.os, "close"), \
             mock.patch.object(lab, "_syncfs", side_effect=flushed.append), \
             mock.patch.object(lab, "require_root"), \
             mock.patch.object(lab, "DROP", mock.Mock()):
            act()
        return flushed

    def test_every_run_writes_out_its_test_filesystems_and_then_the_disk_under_their_images(self):
        # writing out a test filesystem dirties its image, so the images' disk goes last; a warm run
        # needs both layers too, or a fsync it times waits on what the image holds unwritten
        self.assertEqual(self.flushed(lambda: lab.drop_caches(())), [2, 3, 1])
        with mock.patch.object(run, "free_bytes", return_value=7), mock.patch.object(run.time, "sleep"):
            self.assertEqual(self.flushed(lambda: run.settled_free_bytes(Path("/lab/fs/ext4/work"))), [2, 3, 1])


class DiskTests(unittest.TestCase):
    LSBLK = json.dumps({"blockdevices": [
        {"name": "loop2", "maj:min": "7:2", "model": None, "rota": True, "tran": None, "type": "loop", "pkname": None},
        {"name": "sdb", "maj:min": "8:16", "model": "Virtual Disk", "rota": True, "tran": None, "type": "disk", "pkname": None,
         "children": [{"name": "sdb1", "maj:min": "8:17", "model": None, "rota": True, "tran": None, "type": "part", "pkname": "sdb"}]},
        {"name": "nvme0n1", "maj:min": "259:1", "model": "Example Local NVMe Disk", "rota": False, "tran": "nvme", "type": "disk",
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
        nvme = dict(disk="nvme0n1", model="Example Local NVMe Disk", rotational=False, transport="nvme")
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

    def test_a_btrfs_subvolume_is_named_by_the_partition_its_mount_comes_from(self):
        # btrfs gives each subvolume a device number of its own that lsblk never lists, so the mount's source names it
        def answer(argv, **_):
            return "/dev/nvme0n1p1[/root]\n" if argv[0] == "findmnt" else self.LSBLK
        found = self.disks(answer, {"/lab": (0, 41), "/lab/fs/ext4": (7, 2), "/lab/images/ext4.img": (0, 41)})
        nvme = dict(device="/dev/nvme0n1p1", disk="nvme0n1", model="Example Local NVMe Disk", rotational=False, transport="nvme")
        self.assertEqual(found["root"], dict(path="/lab", **nvme))
        self.assertEqual(found["ext4"]["backing"], dict(path="/lab/images/ext4.img", **nvme))
        self.assertIsNone(lab.unsuitable(found["root"]))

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
                (dict(disk="nvme0n1", model="Example Local NVMe Disk", rotational=False, transport="nvme"), None),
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
                 mock.patch.object(lab, "requirements", return_value=[]), \
                 mock.patch.object(lab, "require_local_disk", side_effect=SystemExit("refused")), \
                 mock.patch.object(lab, "teardown") as teardown, self.assertRaisesRegex(SystemExit, "refused"):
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


class RequirementTests(unittest.TestCase):
    def found(self, programs=None, cp="cp (GNU coreutils) 9.4\n", controllers="cpuset cpu io memory pids\n", spawns=True, free=50):
        programs = set(lab.PROGRAMS) | {"aws"} if programs is None else programs
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        cgroup = Path(folder.name)
        if controllers is not None:
            (cgroup / "cgroup.controllers").write_text(controllers)
        with mock.patch.object(lab.shutil, "which", side_effect=lambda name, path=None: f"/usr/bin/{name}" if name in programs else None), \
             mock.patch.object(lab.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, cp, "")), \
             mock.patch.object(lab, "TIME", Path(folder.name) / "time" if "time" not in programs else Path(sys.executable)), \
             mock.patch.object(lab, "starts_sessions", return_value=spawns), \
             mock.patch.object(lab.shutil, "disk_usage", return_value=mock.Mock(free=free * 1024 ** 3)):
            return lab.requirements(cgroup)

    def test_a_ready_machine_has_nothing_missing(self):
        self.assertEqual(self.found(set(lab.PROGRAMS) | {"aws", "time"}), [])

    def test_every_gap_is_named_at_once(self):
        found = self.found(set(lab.PROGRAMS) - {"tc", "git-annex"}, cp="cp (uutils coreutils) 0.2\n",
                           controllers="cpu memory\n", spawns=False, free=10)
        self.assertEqual(len(found), 6, found)
        for said in ("missing programs: tc, git-annex", "GNU time", "GNU coreutils", "io", "posix_spawn", "GiB free"):
            self.assertTrue(any(said in line for line in found), (said, found))

    def test_a_machine_without_cgroup_v2_says_so(self):
        self.assertIn("cgroup v2", " ".join(self.found(set(lab.PROGRAMS) | {"time"}, controllers=None)))

    def test_this_python_starts_sessions(self):
        self.assertTrue(lab.starts_sessions())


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
             mock.patch.object(lab, "require_root"), mock.patch.object(lab, "requirements", return_value=[]), \
             mock.patch.object(lab, "filesystem_type", return_value="ext4"), \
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
        caches = Path(self.root.parent) / "run-nscd"
        caches.mkdir()
        (self.root.parent / "var-run").mkdir()
        (self.root.parent / "var-run" / "nscd").symlink_to(caches)
        with self.machine(), mock.patch.object(lab.os, "unshare", side_effect=lambda flag: steps.append(("unshare", flag))), \
             mock.patch.object(lab, "call", side_effect=lambda argv: steps.append(list(argv))), \
             mock.patch.object(lab, "NAME_CACHES", (caches, self.root.parent / "var-run" / "nscd", self.root.parent / "absent")):
            self.root.mkdir()
            lab.private_hosts()
            written = (self.root / "hosts").read_text()
        # the mounts stay inside the namespace, and the machine's own hosts file is only read; a name cache such as nscd,
        # which would answer from the machine's own hosts file, is hidden once however many paths lead to it
        self.assertEqual(steps, [("unshare", lab.os.CLONE_NEWNS), ["mount", "--make-rprivate", "/"],
                                 ["mount", "--bind", self.root / "hosts", self.hosts],
                                 ["mount", "-t", "tmpfs", "tmpfs", caches]])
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

    def test_setup_on_btrfs_turns_off_copy_on_write_before_it_makes_the_images(self):
        steps = []

        def call(argv, **_):
            self.make_ca(argv)
            steps.append(argv[:2])
            if "nginx" in argv:
                raise RuntimeError("stop here")

        for kind, first in (("btrfs", [["chattr", "+C"]]), ("ext4", [])):
            with self.subTest(kind):
                self.fresh()
                steps.clear()
                with self.machine(), mock.patch.object(lab, "require_local_disk"), mock.patch.object(lab, "call", side_effect=call), \
                     mock.patch.object(lab, "teardown"), mock.patch.object(lab, "disable_offloads", return_value={}), \
                     mock.patch.object(lab, "filesystem_type", return_value=kind), self.assertRaisesRegex(RuntimeError, "stop here"):
                    lab.setup()
                self.assertEqual(steps[:len(first) + 1], [*first, ["openssl", "req"]])
                self.assertEqual(steps.count(["chattr", "+C"]), len(first))

    def test_setup_names_everything_the_machine_lacks_before_it_changes_anything(self):
        with self.machine(), mock.patch.object(lab, "require_local_disk"), mock.patch.object(lab, "call") as call, \
             mock.patch.object(lab, "requirements", return_value=["missing programs: tc", "cp is not GNU coreutils"]), \
             self.assertRaisesRegex(SystemExit, "(?s)missing programs: tc.*cp is not GNU coreutils"):
            lab.setup()
        call.assert_not_called()
        self.assertFalse(self.root.exists())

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
