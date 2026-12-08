# Scripts and CI

This page shows how to drive fetchloom from scripts, CI jobs and coding agents: read its JSON, branch on exit codes, fail on stale data and keep the cache between runs.

A script has no one to answer questions and no eyes for progress bars. fetchloom is built for that: its answer goes to stdout, the output a script reads, and its progress and messages go to stderr. Failures have names and exit codes that don't change between releases.

## Read the JSON

Add `--json` to any command but `completions`, which refuses it, and stdout becomes one JSON document, with no color and no questions:

```text
$ fetchloom --json path iris
{"schema":1,"command":"path","status":"ok","result":{"path":"/home/ada/study/data/iris"},"warnings":[],"errors":[],"work":{"requests":0,"bytes_down":0,"retries":0,"resumes":0,"objects_written":0,"downloads_skipped":0,"reflinks":0,"hardlinks":0,"copies":0,"placed_from_cache":0,"mirror_objects":0,"mirror_bytes":0,"data_folder_objects":0,"data_folder_bytes":0,"reused_objects":0,"reused_bytes":0,"elapsed_ms":1}}
```

Check `schema` first (it's `1`), then `status`, then read `result`. `warnings` and `errors` each carry a `kind`, a `message` and a `help`; branch on `kind`, never on the message. An error also has a `fix`, a command that's safe to run, or null when the next step is a person's call. Never parse stderr. `fetchloom help --json` describes every command and option, and [JSON output](../reference/json-output.md) defines each field.

## Fail when the data isn't ready

Some situations aren't failures to fetchloom. A sync that keeps a file you edited exits 0, and so does `status` that finds differences. For a script, that's not good enough, so three flags turn "not ready" into an exit code:

```sh
fetchloom lock --check       # data.lock matches data.toml
fetchloom sync --locked --strict --yes
fetchloom status --check     # nothing missing, edited or outdated
```

`--locked` refuses to change `data.lock`; it fails when the file is out of date instead. `--strict` and `--check` fail with `data.not_ready` while anything is in the way. Here a placed file was edited:

```text
$ fetchloom --json status --check > out.json; echo "exit $?"
exit 1
$ python3 -c 'import json; e = json.load(open("out.json"))["errors"][0]; print(e["kind"], "-", e["details"][0])'
data.not_ready - data/iris/Iris.csv changed since fetchloom placed it: save what you need, then `fetchloom sync --force` replaces it
```

And a lock that doesn't match `data.toml`:

```text
$ fetchloom --json lock --check > out.json; echo "exit $?"
exit 1
$ python3 -c 'import json; e = json.load(open("out.json"))["errors"][0]; print(e["kind"], "-", e["details"][0], "-", e["help"])'
lock.outdated - extra is not in data.lock yet - run `fetchloom lock` and commit data.lock
```

In PowerShell, pipe the document instead of saving it, since `>` writes UTF-16 in Windows PowerShell 5.1, and read `$LASTEXITCODE`, since `$?` misleads there ([why](platforms.md#powershell)):

```powershell
$result = fetchloom --json status --check | ConvertFrom-Json
$LASTEXITCODE            # 1
$result.errors[0].kind   # data.not_ready
```

## Exit codes

Each failure kind has one exit code, in groups: 1 for "not ready" kinds, 2 for a usage mistake, 10 for a wrong reference, 20 for network trouble, 30 for a hash mismatch, 40 for a login, 50 for a local problem and 130 for a stop: Ctrl-C, SIGTERM, or on Windows Ctrl-Break or a closing console window. A stopped `--json` run still prints its document, with kind `interrupted`. Of these, only 20 is worth retrying later. [Exit codes](../reference/exit-codes.md) says what to do about each kind.

## Questions and yes

A script can't answer, so a step that needs a yes fails instead. Without a terminal, with `--json`, or where `CI` is set, a download over 10 GiB (the `ask_above` setting) stops like this:

```text
$ CI=true fetchloom sync --locked
error: downloading 3 files needs 16.6 KiB, and fetchloom cannot ask you here
  help: fetchloom asks before a download over 1.0 KiB, its ask_above setting: add --yes to download it without being asked
```

That run had `ask_above` set to 1 KiB to show the message. Add `--yes` only when you approve the download. `--yes` never picks a dataset for you, so give `add` a full reference, not words to choose from; `fetchloom search <words> --json` finds one.

## GitHub Actions

The fetchloom action installs fetchloom, runs `fetchloom sync --locked --yes` and keeps the cache between runs, keyed on `data.lock` and the file lists of large datasets beside it (`data.lock.d`):

```yaml
steps:
  - uses: actions/checkout@v7
  - uses: nikhil-yn-aix/fetchloom@v0.1.0
    with:
      version: 0.1.0
```

Its other inputs are `binary` (a fetchloom already on the runner, used instead of a release, so `version` can stay empty), `project` (the folder, `.` by default), `mirrors` and `cache`; its `cache-hit` output is `true` only when a cache saved under the same `data.lock` came back. After a lock change, the latest earlier cache is restored as a fallback, if one exists, so only changed files download; `cache-hit` stays `false`.

In a public repository, anyone who opens a pull request can read GitHub's cache, so the default `auto` keeps it only where that gives nothing away: a private repository, or datasets that anyone may read, fetched with no key, into a cache no other project on the runner uses. Otherwise it neither restores nor saves, and says why. A project that passes that check can still skip just the save: after the sync, it saves nothing if another project on the runner uses the same cache, or if a key came with the files. `always` skips these checks, so use it only when the cache holds nothing private; `never` keeps none. A private dataset's key goes in the job's secrets, in the data site's own variable, such as `HF_TOKEN`.

To keep a cache, the action reads fetchloom's settings with `jq`, which GitHub's hosted runners have; a self-hosted runner needs it too, unless `cache` is `never`. On another CI system, cache the folder `FETCHLOOM_CACHE` names, keyed on `data.lock`, and run `fetchloom sync --locked --yes`.

For exactly the pinned bytes, add `--verify`: it hashes every placed file and every cached file it places, which takes longer.

## Coding agents

An agent runs fetchloom the way a script does. `fetchloom help agents` summarizes the contract, and the [skill file](https://github.com/nikhil-yn-aix/fetchloom/blob/main/skills/fetchloom/SKILL.md) in the repository maps tasks to commands and fields. Agents should ask the user before `--yes`, `--force`, `lock --upgrade` or any change to the settings that decide which servers get keys.

## Where next

[Updating](updating.md) shows `audit --check` for a weekly job. [Reference](../reference/README.md) lists every setting and exit code. [Python and R](../reference/python-and-r.md) has helpers that wrap this JSON. [CI and scripts](../workflows/ci-and-scripts.md) and [coding agents](../workflows/coding-agents.md) walk through a job and an agent.
