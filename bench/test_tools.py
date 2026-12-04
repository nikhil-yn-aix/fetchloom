"""tools.py gives each compared client the command, folders and settings its own documentation asks for."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

import fixtures
import lab
import live
import tools


def stand_in(path, program):
    """``path`` as an executable python script running ``program``."""
    path.write_text(f"#!{sys.executable}\n{program}")
    path.chmod(0o755)
    return path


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


class PreparationTests(unittest.TestCase):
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

    def test_dvc_keeps_its_site_cache_in_the_measured_folder(self):
        work = lab.ROOT / "fs" / "ext4" / "work"
        env = tools.Dvc("fetchloom").env(work)
        self.assertTrue(Path(env["DVC_SITE_CACHE_DIR"]).is_relative_to(work))


class CurlConfigTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("curl"), "requires curl")
    def test_curl_does_not_read_an_external_config_file(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            foreign = root / "foreign"
            foreign.mkdir()
            (foreign / ".curlrc").write_text('write-out = "foreign-config-read"\n')
            source = root / "source.bin"
            source.write_bytes(b"abc")
            case = dict(id="s1", files=[dict(name="input.bin", url=source.as_uri(),
                        sha256="ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")])
            tool = tools.Curl("unused")
            work = root / "work"
            with mock.patch.dict(lab.os.environ, {"CURL_HOME": str(foreign)}):
                tool.prepare(case, work)
                result = subprocess.run(tool.command(case, work), cwd=work, env=tool.env(work),
                                        capture_output=True, text=True, check=True)
            self.assertNotIn("foreign-config-read", result.stdout)
            self.assertEqual((work / "project" / "data" / "input.bin").read_bytes(), b"abc")

    def test_native_config_disable_flags_are_in_recorded_commands(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            case = dict(id="s1", files=[])
            tools.Curl("unused").command(case, root)
            self.assertIn("curl -q --parallel", (root / "command.sh").read_text())


class DurableCurlTests(unittest.TestCase):
    def test_durable_curl_flushes_what_it_wrote_after_checking_it(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            source = root / "source.bin"
            source.write_bytes(b"abc")
            case = dict(id="s1", members=[], files=[dict(name="input.bin", url=source.as_uri(),
                        sha256="ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")])
            tool = tools.DurableCurl("unused")
            self.assertEqual(tool.name, "curl+sync")
            self.assertEqual(tool.prepared_as, "curl")
            work = root / "work"
            tool.prepare(case, work)
            ran = subprocess.run(tool.command(case, work), cwd=work, env=tool.env(work), check=True, capture_output=True, text=True)
            self.assertEqual(ran.stdout, "data/input.bin: OK\n")
            lines = (work / "command.sh").read_text().splitlines()
            self.assertEqual(lines[-1], "sync -f data")
            self.assertTrue(lines[-2].startswith("sha256sum -c"), lines)
            self.assertEqual((work / "project" / "data" / "input.bin").read_bytes(), b"abc")
            self.assertTrue(tool.version().startswith("curl "), tool.version())

    def test_durable_curl_is_one_of_the_compared_tools(self):
        self.assertIn("curl+sync", [cls.name for cls in tools.CLASSES])
