"""keeps the machine out of the results: every record and log the lab writes says `~`, `<user>`, `<host>`, `<kernel>`,
`<model>` and `<machine-id>` where it would name this machine or the people on it. run with a results folder to
clean one that was written before, or to check one: it exits 1, naming each place, while anything remains."""
import argparse
from contextlib import contextmanager
from functools import cache
import os
from pathlib import Path
import pwd
import re
import subprocess
import sys
from typing import NamedTuple

# the files a run writes itself; downloaded data, such as a live run's references, is never changed
RECORDS = (".json", ".jsonl", ".log")
# names every machine of a kind has, which say nothing about this one
GENERIC = {"root", "localhost", "localhost-live", "fedora", "ubuntu", "debian"}
# a home folder of anyone, named or not, where a path starts (the lab's home link and work folders have `home`
# inside), a windows profile as wsl mounts it, and a windows profile written with json's escaped backslashes
HOME = re.compile(r"(?<![\w.~-])/(?:home|Users)/[^/\s\"'<>]+|/mnt/[a-z]/Users/[^/\s\"'<>]+"
                  r"|\b[A-Za-z]:\\\\Users\\\\[^\\\s\"'<>]+", re.IGNORECASE)


class Machine(NamedTuple):
    homes: tuple
    users: tuple
    hosts: tuple
    kernel: str
    models: tuple
    machine_id: str


def word(name):
    """name as a whole word: not a piece of a longer name, path part or version."""
    return re.compile(r"(?<![\w.-])" + re.escape(name) + r"(?![\w-])", re.IGNORECASE)


def disk_models():
    try:
        listed = subprocess.check_output(["lsblk", "-dn", "-o", "MODEL"], text=True)
    except (OSError, subprocess.CalledProcessError):
        return ()
    return tuple(line.strip() for line in listed.splitlines())


def read(path):
    try:
        return Path(path).read_text()
    except OSError:
        return ""


def machine(env=os.environ, nodename=None, release=None, home=None, homes=None, read=read, models=None):
    """what would name this machine or its people: the user who started the lab and its home, the host name, the
    kernel release, the cpu and disk models and the machine id; never a name every machine has."""
    uname = os.uname()
    nodename = uname.nodename if nodename is None else nodename
    users = tuple(dict.fromkeys(name for name in (env.get("SUDO_USER"), env.get("USER"), env.get("LOGNAME"))
                                if name and len(name) > 2 and name not in GENERIC))

    def home_of(name):
        if homes is not None:
            return homes.get(name)
        try:
            return pwd.getpwnam(name).pw_dir
        except KeyError:
            return None
    found = [str(Path.home()) if home is None else home, *(home_of(name) for name in users)]
    cpu = [line.split(":", 1)[1].strip() for line in read("/proc/cpuinfo").splitlines() if line.startswith("model name")]
    return Machine(
        homes=tuple(dict.fromkeys(path for path in found if path and path.count("/") > 1)),
        users=users,
        hosts=tuple(dict.fromkeys(name for name in (nodename, nodename.split(".")[0]) if len(name) > 2 and name not in GENERIC)),
        kernel=uname.release if release is None else release,
        models=tuple(dict.fromkeys(model for model in (*cpu, *(disk_models() if models is None else models)) if len(model) > 3)),
        machine_id=read("/etc/machine-id").strip())


@cache
def this_machine():
    return machine()


def replacements(found):
    """each pattern and what it becomes, longest names first, so a host is replaced before the user it contains."""
    literal = [(re.compile(re.escape(path) + r"(?![\w.-])"), "~") for path in sorted(found.homes, key=len, reverse=True)]
    literal += [(re.compile(re.escape(text)), place) for text, place in
                [(found.kernel, "<kernel>"), (found.machine_id, "<machine-id>"),
                 *((model, "<model>") for model in sorted(found.models, key=len, reverse=True))] if len(text) > 2]
    names = [(word(host), "<host>") for host in sorted(found.hosts, key=len, reverse=True)]
    names += [(word(user), "<user>") for user in sorted(found.users, key=len, reverse=True)]
    return literal + names


def scrub(text, found=None):
    for pattern, place in replacements(found or this_machine()):
        text = pattern.sub(place, text)
    return text


def records(root):
    return sorted(path for path in Path(root).rglob("*")
                  if path.suffix in RECORDS and path.is_file() and "references" not in path.relative_to(root).parts)


def leaks(root, found=None):
    """each place under root that still names the machine, as `file:line: what`."""
    patterns = [pattern for pattern, _ in replacements(found or this_machine())] + [HOME]
    said = []
    for path in records(root):
        for number, line in enumerate(path.read_text(encoding="utf-8", errors="surrogateescape").splitlines(), 1):
            for pattern in patterns:
                match = pattern.search(line)
                if match:
                    said.append(f"{path}:{number}: {match.group()}")
                    break
    return said


def seal(root, found=None):
    """scrubs every record and log under root in place, then returns what still names the machine."""
    found = found or this_machine()
    for path in records(root):
        text = path.read_text(encoding="utf-8", errors="surrogateescape")
        clean = scrub(text, found)
        if clean != text:
            pending = path.with_name(path.name + ".sealing")
            pending.write_text(clean, encoding="utf-8", errors="surrogateescape")
            pending.replace(path)
    return leaks(root, found)


@contextmanager
def sealed(root):
    """seals root when the block ends, however it ends; a block that finished but left the machine named exits 1."""
    remaining = []
    try:
        yield
    finally:
        if Path(root).exists():
            remaining = seal(root)
            for line in remaining:
                print(line, file=sys.stderr)
    if remaining:
        raise SystemExit(f"places that still name this machine: {len(remaining)}; fix the harness, then seal again")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("results", nargs="+", type=Path)
    args = parser.parse_args(argv)
    found = machine()
    remaining = [line for root in args.results for line in seal(root, found)]
    for line in remaining:
        print(line, file=sys.stderr)
    if remaining:
        print(f"places that still name this machine: {len(remaining)}; fix the harness, then seal again", file=sys.stderr)
    return 1 if remaining else 0


if __name__ == "__main__":
    raise SystemExit(main())
