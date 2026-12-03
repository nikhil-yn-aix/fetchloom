"""native workflows, with preparation kept outside the measured command."""
import json
from pathlib import Path
import shlex
import shutil
import subprocess

import fixtures
import lab

# the most requests any tool may have in flight to one host, fetchloom's own default
BUDGET = 4
# the control arm's label and settings: the same fetchloom again, under a setting it never reads, so
# the spread between the two is the machine's own noise
CONTROL = ("control", {"FETCHLOOM_EXP_NONE": "1"})


# awk programs over the paths of files that failed their check, then a list of `path url` lines or of
# sums: the stale files' transfers as a curl config, one `next` apart, and their lines of the sums
STALE_TRANSFERS = ('NR == FNR { stale[$0]; next } '
                   '$1 in stale { print (n++ ? "next\\n" : "") "location\\noutput = \\"" $1 "\\"\\nurl = \\"" $2 "\\"" }')
STALE_SUMS = "NR == FNR { stale[$0]; next } $2 in stale"


def shell(argv):
    """argv as one shell-quoted line."""
    return shlex.join([str(x) for x in argv])


def script(path, lines):
    """writes lines as a bash script that stops at the first failure; returns the argv that runs it."""
    path.write_text("set -eu\n" + "\n".join(lines) + "\n")
    return ["bash", str(path)]


def reset(path):
    """an empty folder at path, whatever was there."""
    if path.exists():
        shutil.rmtree(path)
    path.mkdir(parents=True)


class Tool:
    """how one tool fetches a case. a subclass names the tool, the scenarios it runs and its command;
    this base lays out the work folder and lists the files a run must leave."""
    name = ""
    scenarios = set(fixtures.ALL_SCENARIOS)
    # what a run's wall and cpu time cover
    clock = "process start to exit"

    def __init__(self, fetchloom):
        self.fetchloom = str(fetchloom)

    def version(self):
        """the first line of --version, or the error that stopped it."""
        try:
            return subprocess.check_output([self.name, "--version"], env=lab.environment(),
                                           stderr=subprocess.STDOUT, text=True).splitlines()[0]
        except (OSError, subprocess.CalledProcessError) as error:
            return str(error)

    def supports(self, scenario):
        return scenario["id"] in self.scenarios

    @property
    def prepared_as(self):
        """the tool whose prepared project this one uses."""
        return self.name

    def cwd(self, workdir):
        return workdir / "project"

    def cache(self, workdir):
        """the tool's own cache: one path for every tool, since each runs alone in its work folder,
        and a longer path costs every lookup more kernel time."""
        return workdir / "cache" / "tool"

    def env(self, workdir):
        env = lab.environment()
        env.update(HOME=str(workdir / "home"), TMPDIR=str(workdir / "scratch"), XDG_CACHE_HOME=str(workdir / "cache"),
                   FETCHLOOM_CACHE=str(self.cache(workdir)), POOCH_CACHE=str(self.cache(workdir)),
                   # dvc keeps its index under /var/tmp otherwise, outside the measured disk
                   DVC_SITE_CACHE_DIR=str(workdir / "cache" / "site"))
        return env

    def prepare(self, scenario, workdir):
        """the work folder before the clock starts; a warm scenario first fetches its base scenario,
        and the next version the version before it, untimed."""
        workdir.mkdir(parents=True, exist_ok=True)
        for folder in ("home", "cache", "project", "scratch"):
            (workdir / folder).mkdir(exist_ok=True)
        if scenario["id"] in fixtures.WARM:
            base = dict(scenario, id=fixtures.WARM[scenario["id"]])
            self.populate(base, workdir)
            self.untimed(base, workdir)
            if scenario["id"] == "s5":
                self.second_project(scenario, workdir)
        elif scenario["id"] in fixtures.NEXT:
            previous = dict(scenario, files=scenario["previous"], version="previous")
            self.populate(previous, workdir)
            self.untimed(previous, workdir)
            self.next_version(scenario, workdir)
        elif scenario["id"] in fixtures.CHECKED:
            self.populate(scenario, workdir)
            self.untimed(dict(scenario, id=fixtures.CHECKED[scenario["id"]]), workdir)
        elif scenario["id"] in fixtures.SHARED:
            first = dict(scenario, id=fixtures.SHARED[scenario["id"]])
            self.populate(first, workdir)
            self.untimed(first, workdir)
            (workdir / "shared").mkdir()
            self.share(scenario, workdir)
        else:
            self.populate(scenario, workdir)

    def offline(self, scenario, workdir):
        """the command that restores a second project's files with no network, from what the first project's run
        left in this tool's cache or clone. it is None for a tool that keeps nothing to restore from."""
        return None

    def resume_state(self, scenario, workdir):
        """what the first attempt left that decides how the second goes, for the row to record, or an empty dict."""
        return {}

    def share(self, scenario, workdir):
        """sets the team's shared folder up for the first teammate's push, outside the clock."""

    def push(self, scenario, workdir):
        """the command the first teammate pushes the data to the shared folder with."""
        raise NotImplementedError(f"{self.name} has no push")

    def receive(self, scenario, workdir):
        """sets the first teammate's project, home and caches aside and gives the second their own,
        empty but for the project itself, outside the clock."""
        for name in ("project", "home", "cache"):
            (workdir / name).rename(workdir / f"teammate-{name}")
        for name in ("home", "cache"):
            (workdir / name).mkdir()
        self.join(scenario, workdir)

    def join(self, scenario, workdir):
        """the second teammate's project, as a clone of the team's repository gives it."""
        (workdir / "project").mkdir()
        self.populate(scenario, workdir)

    def next_version(self, scenario, workdir):
        """tells the tool of the dataset's next version, outside the clock, as a git pull of the
        project would; nothing for a tool whose list of files is its command."""

    def untimed(self, scenario, workdir):
        with (workdir / "prepare.log").open("a") as log:
            lab.run_group(self.command(scenario, workdir), cwd=self.cwd(workdir), env=self.env(workdir),
                          stdout=log, stderr=subprocess.STDOUT, timeout=lab.PREPARE_TIMEOUT)

    def second_project(self, scenario, workdir):
        (workdir / "project").rename(workdir / "first-project")
        (workdir / "project").mkdir()
        self.populate(scenario, workdir)

    def populate(self, scenario, workdir):
        (workdir / "project" / "data").mkdir(exist_ok=True)

    def timed(self, result, workdir):
        """a measured run's result, with the clock it covers."""
        return dict(result, clock=self.clock)

    def anchor(self, workdir):
        """what tells when a run's own work began, for a fault to count from, or None when that is
        the command's start."""
        return None

    def outputs(self, scenario, workdir):
        """each file a run must leave, with its sha256."""
        items = scenario["members"] or scenario["files"]
        return [(workdir / "project" / "data" / item["name"], item["sha256"]) for item in items]

    def checks(self, scenario, workdir):
        """writes the expected sums; returns the command that checks them."""
        path = workdir / "SHA256SUMS"
        path.write_text("".join(f'{item["sha256"]}  data/{item["name"]}\n' for item in scenario["files"]))
        return shell(["sha256sum", "-c", path])

    def unpack(self, scenario):
        """the commands that unpack an archive case; none for the others."""
        if scenario["id"] == "s4":
            return [shell(["unzip", "-q", "data/members.zip", "-d", "data"])]
        if scenario["id"] == "s8":
            return [shell(["tar", "-xzf", "data/members.tar.gz", "-C", "data"])]
        return []


class Fetchloom(Tool):
    name = "fetchloom"

    def version(self):
        return subprocess.check_output([self.fetchloom, "--version"], env=lab.environment(), text=True).strip()

    def populate(self, scenario, workdir):
        source = Path(scenario["prepared"]) / self.prepared_as / scenario.get("version", "")
        for name in ("data.toml", "data.lock", fixtures.LIST):
            if (source / name).exists():
                shutil.copyfile(source / name, workdir / "project" / name)

    def next_version(self, scenario, workdir):
        # the next version's data.toml, data.lock and list, as a git pull brings them
        self.populate(scenario, workdir)

    def push(self, scenario, workdir):
        return [self.fetchloom, "-q", "--yes", "push", "--to", str(workdir / "shared")]

    def command(self, scenario, workdir):
        if scenario.get("id") in fixtures.SHARED:
            # a teammate's documented cold sync from the lab's folder mirror
            return [self.fetchloom, "-q", "--yes", "sync", "--locked", "--mirror", str(workdir / "shared")]
        if scenario.get("id") in fixtures.CHECKED:
            # its documented full check: the hash of every placed file
            return [self.fetchloom, "status", "--verify"]
        return [self.fetchloom, "-q", "--yes", "sync"]

    def offline(self, scenario, workdir):
        return [self.fetchloom, "-q", "--yes", "--offline", "sync"]

    def env(self, workdir):
        return {**super().env(workdir), "FETCHLOOM_HOST_JOBS": str(BUDGET)}

    def outputs(self, scenario, workdir):
        return [(workdir / "project" / "data" / fixtures.DATASET / item["name"], item["sha256"])
                for item in scenario["members"] or scenario["files"]]


class Variant(Fetchloom):
    """fetchloom with extra environment, measured beside the plain build in the same rounds."""

    def __init__(self, fetchloom, label, settings):
        super().__init__(fetchloom)
        self.name = f"fetchloom+{label}"
        self.settings = dict(settings)

    @property
    def prepared_as(self):
        return Fetchloom.name

    def env(self, workdir):
        return {**super().env(workdir), **self.settings}


def variant(value):
    """parses `label:KEY=VALUE,KEY=VALUE`, where every key is a fetchloom setting."""
    label, _, pairs = value.partition(":")
    if not label or not all(c.islower() or c.isdigit() or c == "-" for c in label):
        raise ValueError("a variant needs a lowercase label before ':'")
    settings = {}
    for pair in pairs.split(","):
        key, sep, setting = pair.partition("=")
        if not sep or not key.startswith("FETCHLOOM_") or key == "FETCHLOOM_CACHE" or key in settings:
            raise ValueError(f"{pair!r} is not a distinct FETCHLOOM_ setting other than the cache")
        settings[key] = setting
    return label, settings


class Curl(Tool):
    name = "curl"
    # curl and aria2c keep no cache and never look at files in place, so a second project is no job of theirs
    scenarios = Tool.scenarios - {*fixtures.SHARED, *fixtures.CHECKED, "s5"}

    def command(self, scenario, workdir):
        return script(workdir / "command.sh", self.steps(scenario, workdir))

    def steps(self, scenario, workdir):
        if scenario["id"] in fixtures.NEXT:
            return self.update(scenario, workdir)
        argv = ["curl", "-q", "--parallel", "--parallel-max", str(BUDGET)]
        for i, item in enumerate(scenario["files"]):
            if i:
                argv.append("--next")
            # each transfer after --next starts without the options before it
            argv.append("-L")
            if scenario["id"] == fixtures.NOOP:
                argv.extend(["-z", "data/" + item["name"]])
            if scenario["id"] in fixtures.RESUMED:
                argv.extend(["-C", "-"])
            argv.extend(["--output", "data/" + item["name"], item["url"]])
        return [shell(["cd", workdir / "project"]), shell(argv), self.checks(scenario, workdir),
                *self.unpack(scenario)]

    def update(self, scenario, workdir):
        """what a careful curl user does with the next version's list of hashes: check the files
        already there against it, fetch only the ones missing or wrong, then check those."""
        sums, stale = workdir / "SHA256SUMS", workdir / "stale.txt"
        check = self.checks(scenario, workdir)
        urls, config, fetched = workdir / "urls.txt", workdir / "fetch.conf", workdir / "fetched.sums"
        urls.write_text("".join(f'data/{item["name"]} {item["url"]}\n' for item in scenario["files"]))
        return [shell(["cd", workdir / "project"]),
                # a missing file is listed as failed too; the list's status is sed's, so the check's own is ignored
                f"{check} 2>/dev/null | sed -n 's/: FAILED.*$//p' > {shell([stale])} || true",
                shell(["awk", STALE_TRANSFERS, stale, urls]) + f" > {shell([config])}",
                f"if [ -s {shell([config])} ]; then",
                "  " + shell(["curl", "-q", "--parallel", "--parallel-max", BUDGET, "-K", config]),
                "  " + shell(["awk", STALE_SUMS, stale, sums]) + f" > {shell([fetched])}",
                "  " + shell(["sha256sum", "-c", fetched]),
                "fi"]


class DurableCurl(Curl):
    """curl as above, then a flush of the filesystem it wrote, as fetchloom flushes the files it
    places, so the cost of making bytes survive a power cut is on both sides; only in the cases that
    write many files."""
    name = "curl+sync"
    scenarios = {"s2r", "s3", "s4", "s8"}

    def version(self):
        return Curl("unused").version()

    @property
    def prepared_as(self):
        return Curl.name

    def steps(self, scenario, workdir):
        return [*super().steps(scenario, workdir), shell(["sync", "-f", "data"])]


class Aria2c(Tool):
    name = "aria2c"
    scenarios = Curl.scenarios

    def command(self, scenario, workdir):
        urls = workdir / "aria2.txt"
        urls.write_text("".join(f'{item["url"]}\n  out={item["name"]}\n  checksum=sha-256={item["sha256"]}\n'
                                for item in scenario["files"]))
        # -x splits only the large file, into BUDGET pieces. aria2c reads no environment setting for its roots, so the
        # lab's bundle goes by flag
        argv = ["aria2c", "-j", str(BUDGET), "-x", str(BUDGET), f"--ca-certificate={lab.bundle()}", "-i", urls, "-d", "data"]
        # its documented check of files already there: a file whose hash is wrong is fetched again
        if scenario["id"] == fixtures.NOOP or scenario["id"] in fixtures.NEXT:
            argv.append("--check-integrity=true")
        # after a kill that left no control file, aria2c would write the file under a numbered name; this makes it
        # resume where a control file exists and otherwise start again at the expected path
        if scenario["id"] == "s14":
            argv.append("--allow-overwrite=true")
        return script(workdir / "command.sh", [shell(["cd", workdir / "project"]), shell(argv),
                                               *self.unpack(scenario)])

    def resume_state(self, scenario, workdir):
        """whether the kill left aria2c's control file beside each file, which is what its second run resumes from; a
        file with none starts again."""
        data = workdir / "project" / "data"
        return dict(control_files=sum((data / f"{item['name']}.aria2").exists() for item in scenario["files"]),
                    files=len(scenario["files"]))


class Pooch(Tool):
    """pooch as a notebook uses it: retrieve calls in an interpreter that has already imported it.
    the script times the calls itself, wall and cpu, and the import beside them."""
    name = "pooch"
    # it returns paths in its own cache and never fills a second project, which s5's checker reads
    scenarios = Tool.scenarios - {*fixtures.SHARED, "s5"}
    clock = "call inside a warm interpreter"
    # what the timed calls report, from inside the process, and when they began
    CALLS = "calls.json"
    BEGIN = "calls.begin"

    def version(self):
        return subprocess.check_output([str(lab.VENV / "bin" / "python"), "-c",
                                        "import pooch; print(pooch.__version__)"], env=lab.environment(), text=True).strip()

    def command(self, scenario, workdir):
        registry = workdir / "registry.json"
        registry.write_text(json.dumps(scenario["files"]))
        processor = {"s4": "pooch.Unzip(extract_dir='unpacked')",
                     "s8": "pooch.Untar(extract_dir='unpacked')"}.get(scenario["id"], "None")
        source = workdir / "retrieve.py"
        # the report is written even when ctrl-c stops the calls, as s7's first attempt does
        source.write_text("import json, os, resource, time\n"
                          "started = time.perf_counter()\n"
                          "import pooch\n"
                          "imported = time.perf_counter()\n"
                          f"items = json.load(open({str(registry)!r}))\n"
                          f"with open({str(workdir / self.BEGIN) + '.new'!r}, 'w') as mark:\n"
                          "    mark.write(repr(time.monotonic()))\n"
                          f"os.replace({str(workdir / self.BEGIN) + '.new'!r}, {str(workdir / self.BEGIN)!r})\n"
                          "before, begun = resource.getrusage(resource.RUSAGE_SELF), time.perf_counter()\n"
                          "try:\n"
                          "    for item in items:\n"
                          "        pooch.retrieve(url=item['url'], known_hash='sha256:' + item['sha256'],\n"
                          "                       fname=item['name'], path=os.environ['POOCH_CACHE'],\n"
                          f"                       processor={processor})\n"
                          "finally:\n"
                          "    ended, after = time.perf_counter(), resource.getrusage(resource.RUSAGE_SELF)\n"
                          f"    with open({str(workdir / self.CALLS)!r}, 'w') as report:\n"
                          "        json.dump(dict(import_seconds=imported - started, wall_seconds=ended - begun,\n"
                          "                       user_seconds=after.ru_utime - before.ru_utime,\n"
                          "                       sys_seconds=after.ru_stime - before.ru_stime), report)\n")
        return [str(lab.VENV / "bin" / "python"), str(source)]

    def offline(self, scenario, workdir):
        # a file in the cache with the known hash is returned without a request
        return self.command(scenario, workdir)

    def timed(self, result, workdir):
        """the result with its clock moved to the calls: their wall and cpu time from the script's
        report, the whole process's beside them and the import time; the process's alone, with its
        clock, when the script left no report."""
        report = workdir / self.CALLS
        (workdir / self.BEGIN).unlink(missing_ok=True)
        try:
            calls = json.loads(report.read_text())
            report.unlink()
        except (OSError, ValueError):
            return dict(result, clock=Tool.clock)
        process = {key: result[key] for key in ("wall_seconds", "user_seconds", "sys_seconds")}
        return dict(result, clock=self.clock, process=process, import_seconds=calls["import_seconds"],
                    **{key: calls[key] for key in ("wall_seconds", "user_seconds", "sys_seconds")})

    def anchor(self, workdir):
        """the moment the script marked as its calls began, a time.monotonic() reading every process
        on the machine shares, so ctrl-c and a dropped link meet pooch's calls, not its import."""
        mark = workdir / self.BEGIN

        def began():
            try:
                return float(mark.read_text())
            except (OSError, ValueError):
                return None
        return began

    def outputs(self, scenario, workdir):
        root = self.cache(workdir)
        if scenario["members"]:
            root /= "unpacked"
        return [(root / item["name"], item["sha256"]) for item in scenario["members"] or scenario["files"]]


class Dvc(Tool):
    name = "dvc"
    # dvc and datalad track files, not archives, and dvc has no command that hashes every file again
    scenarios = Tool.scenarios - {"s4", "s8", *fixtures.CHECKED}

    def populate(self, scenario, workdir):
        shutil.copytree(Path(scenario["prepared"]) / self.name, workdir / "project", dirs_exist_ok=True)
        subprocess.run(["dvc", "config", "cache.dir", str(self.cache(workdir))],
                       cwd=workdir / "project", env=self.env(workdir), check=True, capture_output=True)
        if scenario.get("version"):
            self.checkout(scenario["version"], workdir)

    def next_version(self, scenario, workdir):
        # a git pull brings the next version's data.dvc, and dvc pull fetches what it lacks
        self.checkout("next", workdir)

    def share(self, scenario, workdir):
        # the shared folder as a local remote, in the project's config, which the team's repository keeps
        subprocess.run(["dvc", "remote", "add", "shared", str(workdir / "shared")], cwd=workdir / "project",
                       env=self.env(workdir), check=True, capture_output=True)

    def push(self, scenario, workdir):
        return ["dvc", "push", "-r", "shared"]

    def join(self, scenario, workdir):
        self.populate(scenario, workdir)
        self.share(scenario, workdir)

    def checkout(self, version, workdir):
        subprocess.run(["git", "checkout", "-q", version], cwd=workdir / "project", env=self.env(workdir),
                       check=True, capture_output=True)

    def offline(self, scenario, workdir):
        # checkout restores the workspace from the cache; pull would ask the remote first
        return ["dvc", "checkout"]

    def command(self, scenario, workdir):
        if scenario["id"] in fixtures.SHARED:
            return ["dvc", "pull", "-r", "shared"]
        return ["dvc", "pull", "-j", str(BUDGET)]


class Datalad(Tool):
    name = "datalad"
    scenarios = Tool.scenarios - {"s4", "s8"}

    def populate(self, scenario, workdir):
        # like DVC's project copy, cloning the prepared dataset is setup, not retrieval
        self.clone(Path(scenario["prepared"]) / self.name, workdir)
        if scenario.get("version"):
            self.setup(["git", "reset", "-q", "--hard", scenario["version"]], workdir)

    def next_version(self, scenario, workdir):
        # datalad's own update merges what the dataset's sibling has, and get fetches what it lacks
        self.setup(["datalad", "update", "--how", "merge"], workdir)

    def share(self, scenario, workdir):
        self.setup(["datalad", "create-sibling", "-s", "shared", workdir / "shared"], workdir)

    def push(self, scenario, workdir):
        return ["datalad", "push", "--to", "shared"]

    def join(self, scenario, workdir):
        # the second teammate clones the shared sibling, which datalad get then reads from
        self.clone(workdir / "shared", workdir)

    def clone(self, source, workdir):
        """a clone of source as the project, with the lab's address allowed for git-annex's downloads, as
        the setup it is, outside the clock."""
        self.setup(["datalad", "clone", source, workdir / "project"], workdir, workdir)
        self.setup(["git", "config", "annex.security.allowed-ip-addresses", lab.SERVER_ADDRESS], workdir)

    def setup(self, argv, workdir, cwd=None):
        """runs an untimed step in the project, or in cwd, logging it beside the preparation."""
        with (workdir / "prepare.log").open("a") as log:
            lab.run_group(argv, cwd=cwd or workdir / "project", env=self.env(workdir), stdout=log, stderr=subprocess.STDOUT,
                          timeout=lab.PREPARE_TIMEOUT)

    def second_project(self, scenario, workdir):
        # a second project is a clone of the first, made before the clock starts as DVC's copy is
        (workdir / "project").rename(workdir / "first-project")
        self.clone(workdir / "first-project", workdir)

    def offline(self, scenario, workdir):
        # the clone's origin is the first project, a folder on this machine
        return self.command(scenario, workdir)

    def command(self, scenario, workdir):
        if scenario["id"] in fixtures.CHECKED:
            # git-annex's documented check of every annexed file's content against its key
            return script(workdir / "command.sh", [shell(["cd", workdir / "project"]), "git annex fsck data"])
        return script(workdir / "command.sh", [shell(["cd", workdir / "project"]), f"datalad get -J {BUDGET} data"])


class Sha256sum(Curl):
    """`sha256sum -c` over the files curl downloaded, the plain check of a folder against its sums."""
    name = "sha256sum"
    scenarios = set(fixtures.CHECKED)

    def command(self, scenario, workdir):
        if scenario["id"] in fixtures.CHECKED:
            return script(workdir / "command.sh", [shell(["cd", workdir / "project"]), self.checks(scenario, workdir)])
        return super().command(scenario, workdir)


class Rsync(Tool):
    """a plain copy into and out of the team's shared folder; rsync checks each file it sends by a
    whole-file checksum."""
    name = "rsync"
    scenarios = set(fixtures.SHARED)
    flags = ("-a",)

    def populate(self, scenario, workdir):
        data = workdir / "project" / "data"
        data.mkdir(exist_ok=True)
        for item in scenario["files"]:
            shutil.copyfile(fixtures.served_file(scenario, item), data / item["name"])

    def untimed(self, scenario, workdir):
        """nothing: the first teammate's files are copied in place."""

    def push(self, scenario, workdir):
        return ["rsync", *self.flags, "data/", f"{workdir / 'shared'}/"]

    def join(self, scenario, workdir):
        (workdir / "project" / "data").mkdir(parents=True)

    def command(self, scenario, workdir):
        return ["rsync", *self.flags, f"{workdir / 'shared'}/", "data/"]


class DurableRsync(Rsync):
    """rsync as above with `--fsync`, its own switch to flush each file it writes, which a careful
    user copying to the team's folder could turn on; a row that describes, never a rival."""
    name = "rsync+fsync"
    flags = ("-a", "--fsync")

    def version(self):
        return Rsync("unused").version()

    @property
    def prepared_as(self):
        return Rsync.name


class Cp(Rsync):
    """a second project filled from the first, which still holds the checked files, with `cp -a
    --reflink=auto`, as someone with those files at hand does; the baseline for the tools that
    download again, and one that checks nothing."""
    name = "cp"
    scenarios = {"s5"}

    def populate(self, scenario, workdir):
        if scenario["id"] in fixtures.WARM:
            (workdir / "project" / "data").mkdir(exist_ok=True)
        else:
            # the first project, its files as the lab's server has them
            super().populate(scenario, workdir)

    def command(self, scenario, workdir):
        return ["cp", "-a", "--reflink=auto", f"{workdir / 'first-project' / 'data'}/.", f"{workdir / 'project' / 'data'}/"]


CLASSES = (Fetchloom, Curl, DurableCurl, Aria2c, Pooch, Dvc, Datalad, Rsync, DurableRsync, Sha256sum, Cp)


def available(fetchloom, variants=(), only=None):
    """the tool adapters by name: every tool, or those in only, plus one per variant."""
    adapters = {cls.name: cls(fetchloom) for cls in CLASSES if only is None or cls.name in only}
    for label, settings in variants:
        tool = Variant(fetchloom, label, settings)
        adapters[tool.name] = tool
    return adapters
