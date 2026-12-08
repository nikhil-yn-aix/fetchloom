# Troubleshooting

This page lists the errors people meet most, each with what it means and what to do, and shows how to collect a debug report when something else goes wrong.

Every error has a name, such as `network.unreachable`, and an exit code. With `--json` the name is `errors[0].kind`; the exit code is the number the program ends with, which a script reads separately. `fetchloom help exit-codes` lists them. The `help:` line under a message is usually the next step. `fetchloom status` shows what a project's folder looks like against its lock.

## `fetchloom: command not found`

The program isn't on your `PATH`, or the terminal was open before you installed it. Open a fresh terminal. If it still isn't found, `~/.local/bin` (Linux and macOS) or `%LOCALAPPDATA%\Programs\fetchloom\bin` (Windows) isn't on `PATH`; [install](start/install.md) says how it gets there.

## There is no data.toml in this folder

```text
error: there is no data.toml in this folder or any folder above it
  help: go into your project's folder first, or run `fetchloom -C <folder> <command>`; to start a project here, run `fetchloom add <link>`
```

Exit 50. `add`, `sync` and `path` work inside a project, and a project is a folder with a `data.toml`. fetchloom looks upward from where you are, but not past the top of a git repository. `fetchloom get` and `search` need no project.

## data.lock is out of date

```text
error: data.lock is out of date with data.toml
  extra is not in data.lock yet
  help: run `fetchloom lock` and commit data.lock, or sync without --locked
```

Exit 1, from `--locked` or `lock --check`. Someone edited `data.toml` without locking. Run `fetchloom lock`, read `fetchloom diff`, commit.

## data.lock was missing, and sync warned

```text
warning: data.lock was missing, and iris now pins other bytes than data/iris holds
  help: `git checkout data.lock` brings the old pins back, and `fetchloom sync` then puts those bytes in data/
```

Without a `data.lock`, sync resolves every dataset again, and a site may serve newer bytes than the files you placed. The warning, kind `lock.repinned`, comes before sync replaces them, and with `--json` its `details` name the files. If you deleted the lock to start over, that is what you asked for. If not, run the `git checkout` it names, then `fetchloom sync`: while the cache still holds the old bytes, they come back with no download. The warning shows once, since the next sync finds a lock.

## data.toml is UTF-16 text

```text
error: data.toml is UTF-16 text, as powershell 5.1's `>` and `Out-File` write it
  help: save it as UTF-8, for example with `Set-Content -Encoding utf8`, then run `fetchloom status` again
```

Exit 50. Windows PowerShell 5.1 wrote the file in UTF-16, which fetchloom doesn't read. `data.lock` gets the same error, and so does a link list, which `get -i` refuses with exit 2. [Platforms](guides/platforms.md#powershell) shows how to write them as UTF-8.

## This is not the file data.lock records

```text
error: labels/labels.csv is not the file data.lock records
  expected 13 bytes, got 17
```

Exit 30. The site now serves different bytes from the ones you locked. fetchloom never places them. Either get the pinned bytes from someone who has them, with `push` and `--mirror`, or accept the changed ones with `lock --upgrade`. [How it works](concepts/how-it-works.md#a-locked-project-is-not-a-backup) and [updating](guides/updating.md) show both.

## The network failed

```text
error: gave up on 127.0.0.1 after 5 tries: 127.0.0.1:8765 refused the connection
```

Exit 20. Run it again later; a stopped download resumes. If your network drops for minutes, raise `FETCHLOOM_RETRIES`. [Poor connections](guides/poor-connections.md) shows the whole story. To work with what's already on this machine, add `--offline`.

### A company proxy

fetchloom uses the proxy that `HTTPS_PROXY`, `HTTP_PROXY` or `ALL_PROXY` names, and on Windows and macOS the system's settings when those are unset. A proxy that wants a name and password takes them in its address, as `http://name:password@proxy.example.org:8080`. A proxy that wants your Windows sign-in refuses everything fetchloom sends, and the error says so: run a local relay such as px or cntlm and point the variables at it. A proxy that inspects HTTPS needs its certificate in the system's store.

## Offline, and files are missing

```text
error: offline, and 3 files data.lock names are not in the cache
```

Exit 20. `--offline` or `FETCHLOOM_OFFLINE=1` is set, and this machine's cache lacks the files. Run once online, or see [poor connections](guides/poor-connections.md#work-with-no-connection).

## fetchloom will not follow a private address

```text
error: fetchloom will not follow http://127.0.0.1:8765/labels.csv: it points at the private address 127.0.0.1
  help: if you trust that server, save it with `fetchloom settings set allowed_origins http://127.0.0.1:8765`, or put `FETCHLOOM_ALLOWED_ORIGINS=http://127.0.0.1:8765` before the command for that run alone
```

Exit 10. The link came from a project's files, such as `data.toml`, `data.lock` or a redirect. A project can't make fetchloom reach into your network, so a server on a private address works only when you list it in `allowed_origins`. List servers you trust.

A link you type yourself is different. `fetchloom add http://127.0.0.1:8765/labels.csv` works, with a warning, because you named the address. The project then keeps that link, so a teammate's clone, or your own on another day, is refused until `allowed_origins` lists the origin there.

## A dataset needs permission

```text
error: hf:datasets/ILSVRC/imagenet-1k requires permission to download its files
  help: request access and accept the terms at https://huggingface.co/datasets/ILSVRC/imagenet-1k while signed in, then sign in here with `fetchloom auth login hf`
```

Exit 40. Accept the dataset's terms on the site, then `fetchloom auth login hf`, or the name of the site. For a private bucket or Drive folder, see [private cloud storage](guides/private-cloud-storage.md).

## fetchloom cannot ask you here

```text
error: downloading 3 files needs 16.6 KiB, and fetchloom cannot ask you here
```

Exit 1. A download over `ask_above` (10 GiB by default) needs a yes, and nobody can answer in a script or in CI. Add `--yes` once you approve; [scripts and CI](guides/scripts-and-ci.md) has the rest.

## The disk holding the cache is full

```text
error: could not write to the cache: the disk holding the cache at ~/.cache/fetchloom is full
  help: free some space on that disk, then run `fetchloom add http://127.0.0.1:8766/survey.bin` again to go on from the 10.3 MiB this download kept, if its server lets it. `fetchloom cache gc --now` frees unfinished downloads, this one too, though it then starts over
```

Exit 50. The disk filled while a file downloaded. What arrived stays in the cache's `partial` folder, so it takes space there too, and the next run goes on from it when the server allows. Free space elsewhere on that disk to keep it. `fetchloom cache` shows what unfinished downloads take, and [free space](workflows/free-space.md#unfinished-downloads) says how to free them. Or set `FETCHLOOM_CACHE` to a folder on a bigger disk.

## A download needs more room than the disk has

```text
error: downloading and unpacking pkg.tar.gz needs at least 11.1 MiB on the disk holding the cache at ~/.cache/fetchloom, which has 7.6 MiB free
  that counts each archive's files as taking no more room than the archive itself; they often take more, and how much more shows only as it unpacks
  help: free space on that disk, or set FETCHLOOM_CACHE to a folder on a bigger one, then run `fetchloom add http://127.0.0.1:8766/pkg.tar.gz` again. add --yes to go on anyway, as on a disk that compresses what it stores
```

Exit 1, before anything downloads. At a terminal it asks instead. For an archive the number is a floor: the archive, plus its files counted as no bigger than the archive. A compressed archive's files are usually bigger, and no site says by how much, so free more than it asks. If the files can wait, `--no-extract` keeps the archive packed and needs only its own size. `--yes` goes on anyway, which helps only on a disk that compresses what it stores, since a full disk stops the download partway.

## The archive unpacks to more than the disk had free

```text
error: the archive unpacks to 31.2 MiB, more than the 19.1 MiB the disk holding the cache at ~/.cache/fetchloom had free
  in pkg/pkg.tar.gz
  help: free at least 12.1 MiB more on that disk, or set FETCHLOOM_CACHE to a folder on a bigger one, then run `fetchloom add http://127.0.0.1:8766/pkg.tar.gz` again; or keep the archive packed with extract = false on its dataset in data.toml, or with --no-extract
```

Exit 50. fetchloom stops an archive before its files would fill the disk, then reads the rest of it, without writing, to say how much its files take. Nothing half-made is left in the project. The archive stays in the cache, and when its site can say it hasn't changed, the next run unpacks it without downloading it again. When the archive can't be read to its end, the message says only that it unpacks to more than the disk had free.

## Files were copied, not linked

```text
warning: the cache is not on the drive that holds data, so files were copied
```

The data is right but takes space again in every project. [Cache and placement](concepts/cache-and-placement.md#links-need-one-drive) says why and how to fix it.

## A file has changed, so it stays

```text
warning: data/iris/Iris.csv has changed, so it stays
```

You edited a placed file. Sync keeps it. `fetchloom sync --force` puts the pinned bytes back. [How it works](concepts/how-it-works.md#sync-keeps-your-edits) says how to edit on purpose.

## This needs a newer fetchloom

```text
error: data.lock is in format 2, which a newer fetchloom wrote, and this one reads format 1
  help: update fetchloom, as https://nikhil-yn-aix.github.io/fetchloom/user/start/install/ shows, then run `fetchloom sync` again
```

A teammate's newer release wrote the file. Update; don't delete `data.lock`, because locking again looks up every dataset anew and may pin newer data, and sync then warns with `lock.repinned`. A `required_version` in `data.toml` gives a similar error.

## A merge conflict in data.toml or data.lock

Any command that reads those files stops. Run `fetchloom lock`. [Teams](guides/teams.md#merge-conflicts) shows how.

## Collect a debug report

When nothing above fits, run the failing command again with `-vv` and save stderr, then add the version line:

```sh
fetchloom -vv sync 2> fetchloom-debug.txt
fetchloom --version -v >> fetchloom-debug.txt
```

The version line names the commit fetchloom was built from, the system and the cache folder. On Windows, run these in `cmd` or PowerShell 7.4 or later, since Windows PowerShell 5.1 turns redirected stderr into UTF-16 error records ([platforms](guides/platforms.md#powershell)). `cmd` shows the exit code with `echo %ERRORLEVEL%`. Attach the file, the exit code and the `data.toml` and `data.lock` entries for the dataset, in a [bug report](https://github.com/nikhil-yn-aix/fetchloom/issues).

The log says where each file came from, how it was placed, which host a key was sent to, and each retry and redirect. Keys are never logged. A link's login is masked, and so is any query value not known to be harmless, but the rest stay, so the log can still name local paths, links, file names and search words. `data.lock` keeps links and file names too. Read the log and the lines you copy from the project, and redact what you wouldn't post. `FETCHLOOM_LOG=fetchloom::net=debug` limits it to one part when the full log is too long.

## Where next

[Poor connections](guides/poor-connections.md) covers downloads that die. [Exit codes](reference/exit-codes.md) lists every code and kind. [Stability](stability.md) says what to expect from one release to the next.
