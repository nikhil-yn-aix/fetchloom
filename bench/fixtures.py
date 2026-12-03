"""deterministic fixtures, high-entropy or csv tables, and native prepared projects."""
from datetime import date, timedelta
import gzip
import hashlib
import itertools
import json
from pathlib import Path
import random
import shutil
import subprocess
import tarfile
from urllib.parse import urlsplit
import zipfile

import lab


# scenarios measured after an untimed run of another scenario's files, and that scenario
WARM = {"s5": "s2r", "s6": "s2r"}
# the links each scenario runs on: the network cases on the links people have, the cases about the
# machine's own work on lan, where the link adds nothing
LINKS = {"s1": ("home", "poor"), "s2r": ("home", "poor"), "s3": ("lan",), "s4": ("home",), "s5": ("lan",),
         "s6": ("lan",), "s7": ("home",), "s8": ("home",), "s10": ("home",), "s11": ("lan",),
         "s12": ("home",), "s13": ("local",), "s14": ("poor",)}
# the scenarios that break into s1's download, by ctrl-c, by the link dropping or by a kill
BROKEN = ("s7", "s10", "s14")
# the scenarios that stop a tool's first attempt and then run the same command again
RESUMED = ("s7", "s14")
# the scenario that brings a dataset already in place up to its next version, in which every CHANGED-th
# file differs
NEXT = ("s12",)
CHANGED = 10
# the scenario where one teammate pushes to the team's shared folder and another gets from it, and the
# scenario whose download gives the first teammate the data
SHARED = {"s11": "s2r"}
# the scenario that checks every file already in place from a cold disk cache, and the scenario whose
# plain download puts them there
CHECKED = {"s13": "s1"}
# the scenarios whose server body bytes are set over the dataset's size: what a tool asked for again
REFETCHED = (*BROKEN, *NEXT)
ALL_SCENARIOS = tuple(LINKS)
# the cases whose every link answers with a 302 to the storage host, the commonest shape of a
# repository's downloads
REDIRECTED = ("s2r",)
# the large file and the number of 100 KiB files on each link. the poor link's 3% loss slows every
# tool far below its rate, so its sizes come from the runs measured on it, not from the rate
SIZES = {"lan": (None, 1000), "local": (None, 1000), "home": (256 * 1024 * 1024, 1000), "poor": (4 * 1024 * 1024, 50)}
# the poor link's sizes may shrink after its pilot, the same for every tool, no further than these
POOR_FLOOR = (1024 * 1024, 10)
# the scenarios xfs measures when a run names none: the second project, where reflinks change disk use
XFS_SCENARIOS = ("s5",)
# the only cases a claim comes from, as filesystem, link and scenario: each sets fetchloom against one
# tool frozen from the pilot, and the nine share a 5% error
HEADLINE = (("ext4", "home", "s1"), ("ext4", "poor", "s1"), ("ext4", "home", "s2r"), ("ext4", "poor", "s2r"),
            ("ext4", "lan", "s5"), ("ext4", "home", "s7"), ("ext4", "poor", "s14"), ("ext4", "home", "s10"),
            ("ext4", "home", "s12"))
# the flush controls, which add the cost of a flush to a tool already measured: they describe, and are never a rival
CONTROLS = ("curl+sync", "rsync+fsync")
# the scenario that runs the same command again over files already in place, each tool checking in its own way
NOOP = "s6"
# fetchloom's dataset in every prepared project, and the list that holds its files' links when there are many
DATASET, LIST = "files", "files.txt"
# every member written on 2020-01-01, so an archive's bytes depend only on its members
EPOCH = 1577836800


def may_rival(tool):
    """whether a tool may be a case's frozen rival: not a flush control."""
    return tool not in CONTROLS


def content(seed, name, size):
    """size bytes fixed by seed and name, the same on every machine."""
    return hashlib.shake_256(f"{seed}:{name}".encode()).digest(size)


def table(seed, name, size):
    """a csv table of at most `size` bytes, rows a field survey might log, so it compresses as
    research tables do."""
    rng = random.Random(f"{seed}:{name}")
    sites = ("north ridge", "creek", "meadow", "pine stand", "delta", "south slope")
    species = ("Abies alba", "Betula pendula", "Carpinus betulus", "Fagus sylvatica", "Picea abies", "Quercus robur")
    out = [b"id,date,site,species,count,mass_g,length_mm,flag\n"]
    total = len(out[0])
    for row in itertools.count():
        day = date(2019, 1, 1) + timedelta(days=row // 40)
        line = (f"{row},{day.isoformat()},{rng.choice(sites)},{rng.choice(species)},{rng.randint(0, 40)},"
                f"{rng.uniform(.5, 900):.2f},{rng.gauss(120, 30):.1f},{'check' if rng.random() < .05 else 'ok'}\n").encode()
        if total + len(line) > size:
            break
        out.append(line)
        total += len(line)
    return b"".join(out)


def sha256(path):
    with Path(path).open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def scaled(profile, scale=1):
    """a link's large file size and number of 100 KiB files: the poor link's shrunk by `scale`,
    rounded down to whole MiB and files and no further than POOR_FLOOR."""
    large, many = SIZES[profile]
    if profile != "poor" or scale >= 1:
        return large, many
    mib = 1024 * 1024
    return max(POOR_FLOOR[0], int(large * scale) // mib * mib), max(POOR_FLOOR[1], int(many * scale))


def case_specs(profiles, scenarios, quick, poor_scale=1):
    """the cases to measure, with file count and size: each scenario on the links LINKS gives it, the
    poor link's sizes shrunk by `poor_scale`."""
    cases = []
    for profile in profiles:
        for scenario in scenarios:
            if profile not in LINKS[scenario]:
                continue
            base = "s1" if scenario in BROKEN else WARM.get(scenario, scenario)
            large, many = scaled(profile, poor_scale)
            size = (large if base == "s1" else 102400 if base in ("s2r", "s11", "s12")
                    else 2 * 1024 * 1024 if base == "s13" else 1024 * 1024 if base == "s8" else 4096)
            count = 1 if base == "s1" else many if base in ("s2r", "s11", "s12", "s13") else 100 if base == "s8" else 10000
            if quick:
                # a broken download keeps its whole file, so it is still downloading when it breaks
                if scenario not in BROKEN:
                    size = 2 * 1024 * 1024 if base == "s1" else 64 * 1024 if base == "s8" else size
                count = min(count, 12)
            cases.append(dict(id=scenario, base=base, profile=profile, size=size,
                              count=count, quick=quick))
    return cases


def link(folder, name, redirected=False):
    """the link of name in a folder of the lab server's www, through the redirect to the storage host
    when asked."""
    return f"https://{lab.HOST}/{'r/' if redirected else ''}{folder}/{name}"


def served(url):
    """the path the storage host or the server itself serves a link's body at: a redirected link's
    path without its /r."""
    path = urlsplit(url).path
    return path[2:] if path.startswith("/r/") else path


def identity(value):
    """a hash of a json value that ignores key order."""
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def read_json(path):
    """the parsed file, or None when it is unreadable or not json."""
    try:
        return json.loads(path.read_text())
    except (OSError, ValueError):
        return None


def write_json(path, value):
    """replaces the file whole, so a reader never sees half of it."""
    pending = path.with_suffix(path.suffix + ".new")
    pending.write_text(json.dumps(value, indent=2) + "\n")
    pending.replace(path)


def build(case, seed):
    """the case's files under www, written once per fixture signature; returns the case with its key,
    files and server folder."""
    key = f"{seed}-{'quick' if case['quick'] else 'full'}-{case['profile']}-{case['base']}"
    if case["id"] in BROKEN and case["quick"]:
        key += "-interrupt"
    target = lab.ROOT / "www" / key
    manifest = target / "manifest.json"
    case = dict(case, key=key)
    signature = dict(seed=seed, generator=sha256(Path(__file__)),
                     **{name: case[name] for name in ("base", "profile", "quick", "size", "count")})
    previous = read_json(manifest)
    if (isinstance(previous, dict) and previous.get("fixture_signature") == signature
            and previous.get("server_dir") == str(target)):
        return dict(case, **previous)
    if target.exists():
        shutil.rmtree(target)
    target.mkdir(parents=True, exist_ok=True)
    files, previous = [], []
    for index in range(case["count"]):
        name = f"table-{index:05}.csv" if case["base"] == "s8" else f"file-{index:05}.bin"
        if case["base"] in NEXT:
            # both versions have every file; the next one changed every CHANGED-th
            previous.append(write(target / "previous" / name, seed, f"{key}/{name}", case["size"], link(f"{key}/previous", name)))
            source = f"{key}/next/{name}" if index % CHANGED == 0 else f"{key}/{name}"
            files.append(write(target / "next" / name, seed, source, case["size"], link(f"{key}/next", name)))
            continue
        path = target / name
        if case["base"] == "s8":
            path.write_bytes(table(seed, f"{key}/{name}", case["size"]))
            files.append(dict(name=name, sha256=sha256(path), size=path.stat().st_size, url=link(key, name)))
        else:
            files.append(write(path, seed, f"{key}/{name}", case["size"], link(key, name, case["base"] in REDIRECTED)))
    members = []
    if case["base"] == "s8":
        members = files
        archive = target / "members.tar.gz"
        with archive.open("wb") as raw, gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as packed, \
                tarfile.open(fileobj=packed, mode="w", format=tarfile.USTAR_FORMAT) as tar:
            for item in members:
                info = tarfile.TarInfo(item["name"])
                info.size, info.mtime, info.mode = item["size"], EPOCH, 0o644
                with (target / item["name"]).open("rb") as body:
                    tar.addfile(info, body)
        files = [dict(name=archive.name, sha256=sha256(archive), size=archive.stat().st_size,
                      url=link(key, archive.name))]
    if case["base"] == "s4":
        members = files
        archive = target / "members.zip"
        with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_STORED) as z:
            for item in members:
                info = zipfile.ZipInfo(item["name"], date_time=(2020, 1, 1, 0, 0, 0))
                info.external_attr = 0o644 << 16
                z.writestr(info, (target / item["name"]).read_bytes())
        files = [dict(name=archive.name, sha256=sha256(archive), size=archive.stat().st_size,
                      url=link(key, archive.name))]
    data = dict(files=files, members=members, server_dir=str(target), fixture_signature=signature)
    if previous:
        data["previous"] = previous
    write_json(manifest, data)
    return dict(case, **data)


def write(path, seed, source, size, url):
    """a file of size random bytes fixed by seed and source, with its entry: name, sha256, size, url."""
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("wb") as f:
        for chunk, start in enumerate(range(0, size, 1024 * 1024)):
            f.write(content(seed, f"{source}/{chunk}", min(1024 * 1024, size - start)))
    return dict(name=path.name, sha256=sha256(path), size=size, url=url)


def declare(folder, files):
    """data.toml in folder, as a user declares what to fetch. one file is a dataset holding its link. many
    files are one dataset that reads a list in the project, which gives each file's link and sha256. the
    dataset is named DATASET."""
    if len(files) == 1:
        ref = files[0]["url"]
    else:
        (folder / LIST).write_text("".join(f'{item["url"]} sha256:{item["sha256"]}\n' for item in files))
        ref = f"list:{LIST}"
    (folder / "data.toml").write_text(f'[datasets.{DATASET}]\nref = "{ref}"\n')


def served_file(case, item):
    """the server's copy of a case's file, by its link."""
    return lab.ROOT / "www" / served(item["url"]).lstrip("/")


def prepare_native(case, fetchloom, names):
    """each named tool's project for the case, made outside the clock and kept until the fixture,
    the harness or the fetchloom build changes; returns the case with the folder they are in."""
    root = lab.ROOT / "prepared" / case["key"]
    root.mkdir(parents=True, exist_ok=True)
    env = lab.environment()
    for tool in names:
        target = root / tool
        signature = dict(tool=tool, fixture=identity({name: case.get(name) for name in
                                                     ("key", "files", "members", "fixture_signature")}),
                         harness={name: sha256(Path(__file__).with_name(name)) for name in
                                  ("fixtures.py", "lab.py", "tools.py", "uv.lock")})
        built = tool == "fetchloom"
        if built:
            signature["executable"] = sha256(fetchloom)
        if read_json(target / ".ready") == signature:
            continue
        if target.exists():
            shutil.rmtree(target)
        target.mkdir()
        log = root / f"{tool}-prepare.log"
        with log.open("w") as output:
            def run(argv, cwd=target, input=None):
                lab.run_group(argv, cwd=cwd, env=env, input=input, text=True, stdout=output,
                              stderr=subprocess.STDOUT, timeout=lab.PREPARE_TIMEOUT)
            if built:
                # the next version's project, and the version before it in its own folder
                for folder, files in ((target, case["files"]), (target / "previous", case.get("previous"))):
                    if files is None:
                        continue
                    folder.mkdir(exist_ok=True)
                    declare(folder, files)
                    env["FETCHLOOM_CACHE"] = str(root / "lock-cache")
                    run([fetchloom, "-q", "--yes", "lock"], cwd=folder)
                    shutil.rmtree(root / "lock-cache", ignore_errors=True)
                    env.pop("FETCHLOOM_CACHE", None)
            elif tool == "dvc":
                run(["git", "init", "-q"])
                run(["dvc", "init", "-q"])
                data = target / "data"
                data.mkdir()
                remote = lab.ROOT / "www" / "dvc" / case["key"]
                remote.mkdir(parents=True, exist_ok=True)
                run(["dvc", "remote", "add", "stage", remote])
                # each version's files go to the remote, and its data.dvc into a commit tagged with its name
                versions = {}
                for version, files in (("previous", case.get("previous")), ("next", case["files"])):
                    if files is None:
                        continue
                    for item in files:
                        shutil.copyfile(served_file(case, item), data / item["name"])
                    run(["dvc", "add", "data"])
                    run(["dvc", "push", "-r", "stage"])
                    if case.get("previous"):
                        versions[version] = (target / "data.dvc").read_text()
                run(["dvc", "remote", "remove", "stage"])
                run(["dvc", "remote", "add", "-d", "lab", link("dvc", case["key"], case.get("base") in REDIRECTED)])
                run(["dvc", "remote", "modify", "lab", "verify", "true"])
                run(["dvc", "config", "cache.type", "reflink,hardlink,copy"])
                if len(versions) > 1:
                    for version, record in versions.items():
                        (target / "data.dvc").write_text(record)
                        run(["git", "add", "-A"])
                        run(["git", "commit", "-q", "-m", version])
                        run(["git", "tag", version])
                shutil.rmtree(data)
                shutil.rmtree(target / ".dvc" / "cache", ignore_errors=True)
                shutil.rmtree(target / ".dvc" / "tmp", ignore_errors=True)
            elif tool == "datalad":
                run(["datalad", "create", "-f", "."])
                run(["git", "config", "annex.backend", "SHA256E"])
                run(["git", "config", "annex.security.allowed-ip-addresses", lab.SERVER_ADDRESS])
                (target / "data").mkdir(exist_ok=True)
                if case.get("previous"):
                    # the version before, tagged, then each changed file replaced by its next version's
                    batch = "".join(f'{item["url"]} data/{item["name"]}\n' for item in case["previous"])
                    run(["git", "annex", "addurl", "--batch", "--with-files"], input=batch)
                    run(["datalad", "save", "-m", "previous"])
                    run(["git", "tag", "previous"])
                    changed = [item for item, before in zip(case["files"], case["previous"]) if item["sha256"] != before["sha256"]]
                    run(["git", "rm", "-q", *(f"data/{item['name']}" for item in changed)])
                    batch = "".join(f'{item["url"]} data/{item["name"]}\n' for item in changed)
                else:
                    batch = "".join(f'{item["url"]} data/{item["name"]}\n' for item in case["files"])
                run(["git", "annex", "addurl", "--batch", "--with-files"], input=batch)
                run(["datalad", "save", "-m", "next" if case.get("previous") else "prepare benchmark inputs"])
                if case.get("previous"):
                    run(["git", "tag", "next"])
                run(["git", "annex", "drop", "--force", "--all"])
            write_json(target / ".ready", signature)
    case["prepared"] = str(root)
    return case
