"""interleaved live comparisons against each service's own client."""
import argparse
from collections import Counter
import fnmatch
import hashlib
import json
import os
from pathlib import Path
import random
import shutil
import subprocess
import time
from urllib.parse import quote, unquote
import urllib.request
import xml.etree.ElementTree as ET

import fixtures
import lab
import private
import run
import tools

SERVICES = ("zenodo", "huggingface", "kaggle", "figshare", "dataverse", "awsopendata")
# the services the real run measures, as the design names them. the others stay available to --services: figshare
# for lack of room in the live budget, and dataverse, whose full dataset its own tool cannot fetch byte for byte
# as fetchloom does, only for a smoke run
RUN = ("zenodo", "huggingface", "kaggle", "awsopendata")
# the programs a service's own tool needs that the python environment does not bring, by service
NATIVE_CLIENTS = {"awsopendata": "aws"}
# rounds of a full run; quick runs one
ROUNDS = 10
PYTHON = str(lab.VENV / "bin" / "python")


class Incompatible(ValueError):
    """a dataset whose files the service's own tool cannot fetch as fetchloom does, so no pair of runs could
    pass the shared check."""


def compare(first, second):
    """how a client's files, name to sha256, differ from the reference's: identical, a layout or a
    content difference, or empty when either has none."""
    if not first or not second:
        status = "empty"
    elif first == second:
        status = "identical"
    elif Counter(first.values()) == Counter(second.values()):
        status = "layout-difference"
    else:
        status = "content-difference"
    return dict(status=status, only_first=sorted(set(first) - set(second)),
                only_second=sorted(set(second) - set(first)),
                changed=sorted(name for name in first.keys() & second.keys() if first[name] != second[name]))


def request(url):
    """a GET of url with the benchmark's user agent and a 45 s timeout; returns the open response."""
    return urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": "fetchloom-benchmark/1"}), timeout=45)


def get_json(url):
    with request(url) as response:
        return json.load(response)


def get_text(url):
    with request(url) as response:
        return response.read().decode()


def zenodo_dataset(quick):
    record = "3608990" if quick else "8164711"
    data = get_json(f"https://zenodo.org/api/records/{record}")
    select = [] if quick else ["pbmc.RData"]
    files = [dict(name=item["key"], size=item["size"], url=item["links"]["self"], checksum=item["checksum"])
             for item in data["files"] if not select or item["key"] in select]
    return dict(ref=f"zenodo:{record}", native=record, tool="zenodo_get", select=select), files


def huggingface_dataset(quick):
    repo = "scikit-learn/iris" if quick else "stanfordnlp/imdb"
    revision = get_json(f"https://huggingface.co/api/datasets/{repo}")["sha"] if quick else "e6281661ce1c48d982bc483cf8a173c1bbeb5d31"
    selection = "Iris.csv" if quick else "plain_text/*.parquet"
    data = get_json(f"https://huggingface.co/api/datasets/{repo}/tree/{revision}?recursive=true&expand=true")
    files = [dict(name=item["path"], size=item["size"],
                  url=f"https://huggingface.co/datasets/{repo}/resolve/{revision}/{item['path']}",
                  checksum="sha256:" + item["lfs"]["oid"] if "lfs" in item else None)
             for item in data if item["type"] == "file" and fnmatch.fnmatch(item["path"], selection)]
    return dict(ref=f"hf:datasets/{repo}@{revision}", native=repo, revision=revision, tool="hf", select=[selection]), files


def kaggle_dataset(quick):
    repo, version = ("uciml/iris", 2) if quick else ("zynicide/wine-reviews", 4)
    data = get_json(f"https://www.kaggle.com/api/v1/datasets/list/{repo}?datasetVersionNumber={version}")
    select = ["Iris.csv" if quick else "winemag-data-130k-v2.csv"]
    files = [dict(name=item["name"], size=item["totalBytes"], checksum=None,
                  url=f"https://api.kaggle.com/v1/datasets/download/{repo}/{quote(item['name'])}?datasetVersionNumber={version}&raw=true")
             for item in data["datasetFiles"] if item["name"] in select]
    return dict(ref=f"kaggle:{repo}@{version}", native=f"{repo}/versions/{version}", tool="kagglehub", select=select), files


def figshare_dataset(quick):
    data = get_json("https://api.figshare.com/v2/articles/5616403")
    files = [dict(name=item["name"], size=item["size"], url=item["download_url"], checksum="md5:" + item["computed_md5"])
             for item in data["files"] if not quick or item["size"] <= 1024]
    fields = dict(ref="figshare:5616403", native="10.6084/m9.figshare.5616403", tool="datahugger",
                  max_file_size=1024 if quick else None)
    if quick:
        fields["select"] = [item["name"] for item in files]
    return fields, files


# the one public prefix of the AWS Open Data registry that awsopendata fetches: PhysioNet's version 1.0.0 of the
# Valsalva maneuver recordings, 111 objects of 6.3 MB that its registry entry says are not updated
BUCKET, PREFIX = "physionet-open", "rvmh1/1.0.0/"
S3_XML = "{http://s3.amazonaws.com/doc/2006-03-01/}"


def list_objects(bucket, prefix):
    """every object under a public bucket's prefix, from its anonymous ListObjectsV2 pages: key, size and
    ETag, in the order listed; keys ending in a slash only mark folders and are left out."""
    objects, token = [], None
    while True:
        query = ["list-type=2", "encoding-type=url", f"prefix={quote(prefix)}"]
        if token:
            query.append("continuation-token=" + quote(token, safe=""))
        page = ET.fromstring(get_text(f"https://{bucket}.s3.amazonaws.com/?{'&'.join(query)}"))
        for entry in page.findall(f"{S3_XML}Contents"):
            key = unquote(entry.findtext(f"{S3_XML}Key"))
            if not key.endswith("/"):
                objects.append((key, int(entry.findtext(f"{S3_XML}Size")), entry.findtext(f"{S3_XML}ETag").strip('"')))
        token = page.findtext(f"{S3_XML}NextContinuationToken")
        if not token:
            return objects


def awsopendata_dataset(quick):
    # an ETag with a dash comes from a multipart upload and is no MD5 of the bytes
    files = [dict(name=key.removeprefix(PREFIX), size=size, url=f"https://{BUCKET}.s3.amazonaws.com/{quote(key)}",
                  checksum=None if "-" in etag else "md5:" + etag)
             for key, size, etag in list_objects(BUCKET, PREFIX)]
    select = ["*.hea"] if quick else []
    files = [item for item in files if not select or any(fnmatch.fnmatch(item["name"], pattern) for pattern in select)]
    return dict(ref=f"s3://{BUCKET}/{PREFIX}", native=f"s3://{BUCKET}/{PREFIX}", tool="aws", select=select), files


def dataverse_dataset(quick):
    base = "https://dataverse.harvard.edu"
    data = get_json(base + "/api/datasets/:persistentId/?persistentId=doi:10.7910/DVN/TJCLKP")["data"]
    version = data["latestVersion"]
    files, ingested = [], []
    for entry in data.get("files", version.get("files", [])):
        item = entry["dataFile"]
        if entry.get("restricted") or (quick and item["filesize"] > 1024):
            continue
        name = item.get("originalFileName", item["filename"])
        folder = entry.get("directoryLabel", "")
        label = f"{folder}/{name}" if folder else name
        if item.get("tabularData"):
            ingested.append(label)
        files.append(dict(name=label,
                          size=item.get("originalFileSize", item["filesize"]),
                          url=base + f"/api/access/datafile/{item['id']}?format=original", checksum=None))
    if ingested:
        # fetchloom asks for the original upload, and datahugger 0.13 for dataverse's default, the ingested .tab conversion
        raise Incompatible(f"datahugger fetches an ingested tabular file as its .tab conversion, fetchloom the original upload, so "
                           f"{', '.join(ingested)} differ in bytes and name and no pair of runs could pass the shared check")
    fields = dict(ref="dataverse:dataverse.harvard.edu/doi:10.7910/DVN/TJCLKP",
                  native=base + "/dataset.xhtml?persistentId=doi:10.7910/DVN/TJCLKP", tool="datahugger",
                  max_file_size=1024 if quick else None,
                  version=f"{version['versionNumber']}.{version['versionMinorNumber']}")
    if quick:
        fields["select"] = ["**/" + Path(item["name"]).name for item in files]
    return fields, files


# each service's dataset and selection, read from its public api
DATASETS = {"zenodo": zenodo_dataset, "huggingface": huggingface_dataset, "kaggle": kaggle_dataset,
            "figshare": figshare_dataset, "dataverse": dataverse_dataset, "awsopendata": awsopendata_dataset}


def catalog(service, quick):
    """the dataset a service's runs fetch, from its public api: refs, selection and each file's name,
    size, url and checksum, small ones only when quick; ValueError when no file matches."""
    result = dict(service=service, select=[], quick=quick)
    fields, files = DATASETS[service](quick)
    result.update(fields)
    if not files:
        raise ValueError("the public API returned no matching files")
    result["files"] = files
    result["bytes"] = sum(item["size"] for item in files)
    return result


def reference(dataset, root):
    """downloads each file straight from its url, checked against the api's size and checksum;
    returns name to sha256."""
    root.mkdir(parents=True)
    hashes = {}
    for index, item in enumerate(dataset["files"]):
        path = root / str(index)
        with request(item["url"]) as response, path.open("wb") as f:
            shutil.copyfileobj(response, f, 1024 * 1024)
        if path.stat().st_size != item["size"]:
            raise ValueError(f"reference size differs from API for {item['name']}")
        if item["checksum"]:
            algorithm, expected = item["checksum"].split(":", 1)
            with path.open("rb") as f:
                actual = hashlib.file_digest(f, algorithm).hexdigest()
            if actual != expected:
                raise ValueError(f"reference checksum mismatch for {item['name']}")
        hashes[item["name"]] = fixtures.sha256(path)
    return hashes


def fingerprint(root, client=None):
    """name to sha256 of the files a client left, without .cache, .fetchloom or datahugger's
    generated checksums; a root that is a file is that file alone."""
    if root.is_file():
        return {root.name: fixtures.sha256(root)}
    result = {}
    for path in sorted(root.rglob("*")):
        if not path.is_file():
            continue
        relative = path.relative_to(root)
        if any(part in (".cache", ".fetchloom") for part in relative.parts):
            continue
        if (client == "datahugger" and relative.parts[0] == "generated"
                and relative.name.startswith("checksums") and relative.suffix == ".json"):
            continue
        result[str(relative)] = fixtures.sha256(path)
    return result


def command(name, dataset, work, fetchloom):
    """the argv that runs a client on a dataset; hf and kagglehub run inside a script that also
    checks each sha256."""
    dest = work / "output"
    if name == "fetchloom":
        argv = [str(fetchloom), "-q", "--yes", "get", dataset["ref"], "--no-extract", "--dir", str(dest)]
        for pattern in dataset["select"]:
            argv += ["--select", pattern]
        return argv
    if name == "zenodo_get":
        argv = [str(lab.VENV / "bin" / "zenodo_get"), dataset["native"], "-o", str(dest)]
        for pattern in dataset["select"]:
            argv += ["--glob", pattern]
        return argv
    if name == "hf":
        argv = [str(lab.VENV / "bin" / "hf"), "download", dataset["native"], "--repo-type", "dataset",
                "--revision", dataset["revision"], "--include", *dataset["select"], "--local-dir", str(dest)]
        checks = work / "SHA256SUMS"
        checks.write_text("".join(f"{digest}  {dest / filename}\n"
                                  for filename, digest in dataset["expected_sha256"].items()))
        return tools.script(work / "command.sh", [tools.shell(argv), tools.shell(["sha256sum", "-c", checks])])
    if name == "aws":
        # the aws cli checks no hash of its own here, so the command checks each file after it, as hf's does. its
        # requests are held to 4, fetchloom's own default for one host, in a config file the run's environment names
        (work / "aws-config").write_text("[default]\ns3 =\n  max_concurrent_requests = 4\n")
        argv = ["aws", "s3", "cp", "--recursive", "--no-sign-request", "--only-show-errors"]
        if dataset["select"]:
            argv += ["--exclude", "*"] + [word for pattern in dataset["select"] for word in ("--include", pattern)]
        argv += [dataset["native"], str(dest)]
        checks = work / "SHA256SUMS"
        checks.write_text("".join(f"{digest}  {dest / filename}\n" for filename, digest in dataset["expected_sha256"].items()))
        return tools.script(work / "command.sh", [tools.shell(argv), tools.shell(["sha256sum", "-c", checks])])
    script = work / "download.py"
    if name == "kagglehub":
        script.write_text("import kagglehub, hashlib\nfrom pathlib import Path\n"
                          f"path = kagglehub.dataset_download({dataset['native']!r}, path={dataset['select'][0]!r})\n"
                          "with Path(path).open('rb') as source:\n"
                          "    actual = hashlib.file_digest(source, 'sha256').hexdigest()\n"
                          f"if actual != {dataset['expected_sha256'][dataset['select'][0]]!r}:\n"
                          "    raise ValueError('downloaded file has wrong SHA-256')\n"
                          f"Path({str(work / 'output-path')!r}).write_text(path)\n")
    else:
        prelude = ""
        if dataset["service"] == "dataverse":
            prelude = ("import functools, requests\n"
                       "requests.get = functools.partial(requests.get, headers={\n"
                       "    'User-Agent': 'fetchloom-benchmark/1 datahugger/0.13'})\n")
        script.write_text(prelude + "import datahugger\n"
                          f"datahugger.get({dataset['native']!r}, {str(dest)!r}, "
                          f"checksum=True, unzip=False, max_file_size={dataset.get('max_file_size')!r})\n")
    return [PYTHON, str(script)]


def missing_client(service):
    """why a service cannot run, when the program its own tool needs is not installed, or None."""
    program = NATIVE_CLIENTS.get(service)
    if program and not shutil.which(program, path=lab.environment()["PATH"]):
        return f"{program} is not installed, and this service's own tool is {program}"
    return None


def versions(services):
    """the version of each client these services use, or why it is unknown."""
    distributions = {"zenodo": ("zenodo_get",), "huggingface": ("huggingface_hub", "hf_xet"),
                     "kaggle": ("kagglehub",), "figshare": ("datahugger",), "dataverse": ("datahugger",),
                     "awsopendata": ()}
    result = {program: native_version(program) for service, program in NATIVE_CLIENTS.items() if service in services}
    for name in dict.fromkeys(name for service in services for name in distributions[service]):
        try:
            result[name] = subprocess.check_output(
                [PYTHON, "-c", f"import importlib.metadata; print(importlib.metadata.version({name!r}))"],
                env=lab.environment(), text=True).strip()
        except FileNotFoundError:
            result[name] = "no python env"
        except (OSError, subprocess.CalledProcessError) as error:
            result[name] = f"unavailable: {error}"
    return result


def native_version(program):
    """the first line of a program's --version, or why it has none."""
    try:
        return subprocess.check_output([program, "--version"], env=lab.environment(), stderr=subprocess.STDOUT,
                                       text=True).splitlines()[0]
    except (OSError, subprocess.CalledProcessError) as error:
        return f"unavailable: {error}"


def abba(pair, rounds, rng):
    """each round's order of a pair. the first round is seeded and each later one is the other way round, so
    the runs go A B, B A, A B and a service's slow minute meets both tools alike."""
    first = list(pair)
    rng.shuffle(first)
    return [first if number % 2 == 0 else first[::-1] for number in range(rounds)]


def one_run(name, dataset, work, out, number, fetchloom, meta, timeout, *, cpus=None):
    """one measured run of a client against the reference; appends the row to runs.jsonl and
    returns it."""
    expected = dataset["expected_sha256"]
    service = dataset["service"]
    begun = time.monotonic()
    row = dict(kind="live", service=service, scenario=service, tool=name, round=number, warmup=False,
               quick=dataset["quick"], filesystem="ext4", profile="live", status="failed",
               count=len(expected), file_size=dataset["bytes"])
    try:
        tools.reset(work)
        for folder in ("home", "cache", "scratch"):
            (work / folder).mkdir()
        env = tools.Tool(fetchloom).env(work)
        env.update(HF_HOME=str(work / "cache" / "hf"), HF_XET_CACHE=str(work / "cache" / "xet"),
                   HF_HUB_CACHE=str(work / "cache" / "hf" / "hub"),
                   HUGGINGFACE_HUB_CACHE=str(work / "cache" / "hf" / "hub"),
                   HF_TOKEN_PATH=str(work / "home" / "hf-token"), HF_HUB_DISABLE_IMPLICIT_TOKEN="1",
                   KAGGLEHUB_CACHE=str(work / "cache" / "kaggle"), HF_HUB_DISABLE_TELEMETRY="1",
                   AWS_CONFIG_FILE=str(work / "aws-config"), AWS_DEFAULT_REGION="us-east-1", AWS_EC2_METADATA_DISABLED="true")
        argv = command(name, dataset, work, fetchloom)
        row["command"] = run.exact_command(argv, work)
        row["command"]["cwd"] = str(work)
        if (work / "download.py").exists():
            row["command"]["download.py"] = (work / "download.py").read_text()
        meta["commands"][f"{service}/{name}"] = row["command"]
        row["environment"] = {key: value for key, value in env.items()
                              if key in ("HOME", "XDG_CACHE_HOME", "FETCHLOOM_CACHE", "TMPDIR",
                                         "HF_HOME", "HF_HUB_CACHE", "HUGGINGFACE_HUB_CACHE", "HF_XET_CACHE",
                                         "KAGGLEHUB_CACHE", "HF_TOKEN_PATH", "HF_HUB_DISABLE_IMPLICIT_TOKEN",
                                         *lab.TRUST_SETTINGS, "PYTHONDONTWRITEBYTECODE", "HF_HUB_DISABLE_TELEMETRY",
                                         "AWS_CONFIG_FILE", "AWS_DEFAULT_REGION", "AWS_EC2_METADATA_DISABLED",
                                         "GIT_CONFIG_NOSYSTEM", "GIT_CONFIG_GLOBAL")}
        run.write_metadata(out / "meta.json", meta)
        logfile = out / f"{service}-{number}-{name}.log"
        lab.drop_caches([])
        before = run.free_bytes(work)
        row.update(run.measure(argv, work, env, logfile, timeout, cpus=cpus))
        lab.flush(work)
        row["free_before_bytes"] = before
        row["free_after_bytes"] = run.free_bytes(work)
        row["disk_bytes"] = before - row["free_after_bytes"]
        output_root = Path((work / "output-path").read_text()) if (work / "output-path").exists() else work / "output"
        actual = fingerprint(output_root, client=name)
        row["files"] = actual
        row["comparison_to_reference"] = compare(expected, actual)
        if row["exit_code"] == 0 and not row["timeout"] and row["comparison_to_reference"]["status"] in ("identical", "layout-difference"):
            row["status"] = "passed"
        elif name == "kagglehub" and any(word in logfile.read_text(errors="replace").lower()
                                        for word in ("credential", "unauthorized", "401", "403", "authenticate", "captcha")):
            row.update(status="skipped", reason="kagglehub refused anonymous access; see command log")
    except Exception as error:
        row["error"] = f"{type(error).__name__}: {error}"
    row["run_seconds"] = time.monotonic() - begun
    run.append(out / "runs.jsonl", row)
    return row


def arguments():
    """the command line of a live run."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fetchloom", required=True, type=Path)
    parser.add_argument("--quick", action="store_true")
    parser.add_argument("--rounds", type=int, help=f"rounds per service, instead of a full run's {ROUNDS}")
    parser.add_argument("--services", type=lambda x: run.csv_choices(x, SERVICES), default=list(RUN),
                        help=f"the services to run, by default the real run's: {','.join(RUN)}")
    parser.add_argument("--seed", type=int, default=1729)
    parser.add_argument("--out", type=Path, default=lab.ROOT / "results" / "live")
    parser.add_argument("--timeout", type=run.seconds_choice, default=1200)
    parser.add_argument("--cpus", type=lab.cpu_choice, default=os.environ.get("FL_BENCH_CPUS", ""))
    return parser


def main():
    parser = arguments()
    args = parser.parse_args()
    if args.rounds is not None and args.rounds < 1:
        parser.error("rounds must be positive")
    lab.require_root()
    if not args.out.resolve().is_relative_to(lab.ROOT):
        parser.error(f"write results under {lab.ROOT}")
    if not (lab.ROOT / "owned.json").exists():
        parser.error("run lab.py setup first")
    with lab.exclusive(), lab.guarded([lab.ROOT / "fs" / "ext4" / "live-work"]), private.sealed(args.out):
        if (args.out / "runs.jsonl").exists():
            parser.error("output already contains runs")
        args.fs = ["ext4"]
        args.profiles = ["live"]
        args.fetchloom = args.fetchloom.resolve()
        args.out.mkdir(parents=True, exist_ok=True)
        server_cpus = lab.pin_server(args.cpus)
        meta = run.metadata(args, {"fetchloom": tools.Fetchloom(args.fetchloom)})
        meta.update(cpu_affinity=list(args.cpus), nginx_cpu_affinity=server_cpus, pinned=set(args.cpus) < os.sched_getaffinity(0))
        meta.update(kind="live", datasets=[], rounds=1 if args.quick else args.rounds or ROUNDS)
        meta["tool_versions"].update(versions(args.services))
        run.write_metadata(args.out / "meta.json", meta)
        rng = random.Random(args.seed)
        failures = 0
        for service in args.services:
            reference_root = args.out / "references" / service
            reason = missing_client(service)
            if reason:
                # a service of the real run whose tool is missing fails the run, so a smoke run cannot pass without it
                run.append(args.out / "runs.jsonl", dict(kind="live", service=service, status="skipped", reason=reason, quick=args.quick))
                print(f"{service}: {'failed' if service in RUN else 'skipped'}: {reason}", flush=True)
                failures += service in RUN
                continue
            try:
                begun = time.monotonic()
                dataset = catalog(service, args.quick)
                expected = reference(dataset, reference_root)
                dataset.update(expected_sha256=expected, reference_seconds=time.monotonic() - begun)
                meta["datasets"].append(dataset)
            except Exception as error:
                reason = str(error) if isinstance(error, Incompatible) else (
                    f"public metadata or reference unavailable: {type(error).__name__}: {error}")
                run.append(args.out / "runs.jsonl", dict(kind="live", service=service, status="skipped", reason=reason, quick=args.quick))
                print(f"{service}: skipped: {reason}", flush=True)
                continue
            for number, order in enumerate(abba(["fetchloom", dataset["tool"]], meta["rounds"], rng), 1):
                meta["orders"].append(dict(service=service, round=number, tools=order))
                run.write_metadata(args.out / "meta.json", meta)
                pair = {}
                for name in order:
                    work = lab.ROOT / "fs" / "ext4" / "live-work"
                    row = one_run(name, dataset, work, args.out, number, args.fetchloom, meta, args.timeout, cpus=args.cpus)
                    failures += row["status"] == "failed"
                    pair[name] = row.get("files", {})
                    wall = f"{row['wall_seconds']:.3f}s" if "wall_seconds" in row else row.get("error", "no timing")
                    print(f"{service} round {number}/{meta['rounds']} {name}: {row['status']} {wall}", flush=True)
                    if work.exists():
                        shutil.rmtree(work)
                run.append(args.out / "runs.jsonl", dict(kind="comparison", service=service, round=number,
                                                         comparison=compare(pair["fetchloom"], pair[dataset["tool"]])))
            run.write_metadata(args.out / "meta.json", meta)
        run.write_metadata(args.out / "meta.json", meta)
        return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
