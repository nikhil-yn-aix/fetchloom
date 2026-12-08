# Work on a poor connection or offline

This page gets a large download through a link that keeps dying, and gets a laptop ready to work in a place with no network at all.

## What you have and what you want

You have a slow or unreliable link, or a trip to somewhere with none: a field site, a train, a cluster node. You want downloads that finish without you watching over them, and a project that works when the network is gone.

## Let a download die and carry on

A download that fails at 90% shouldn't start again at zero. fetchloom keeps the bytes it has, and asks for only the rest next time. Here a 24 MiB file is on a slow test server, and Ctrl-C stops the run partway:

```text
$ fetchloom add http://127.0.0.1:8803/survey.bin
Downloading survey.bin · 24.0 MiB
   Stopping (press ctrl-c again to quit at once)
    Stopped, and nothing was added
            the 9.3 MiB downloaded so far is kept, and the next run continues from there
```

Run the same command again:

```text
$ fetchloom add http://127.0.0.1:8803/survey.bin
 Downloaded survey.bin · 24.0 MiB in 4.8 s · 3.1 MiB/s · 9.3 MiB from an earlier run
      Added survey, its files are in data/survey
```

A dropped connection and a killed process work the same way. Every file is hashed as it arrives and checked against its pin, so a file stitched from two runs can't pass for the real one. Don't delete the half-finished download; the next run wants it.

If you share the link, cap fetchloom's speed so it doesn't take it all. The setting is saved for every run:

```text
$ fetchloom settings set rate 500K
      Saved rate · not set → 500K · ~/.config/fetchloom/settings.toml
```

`fetchloom settings unset rate` takes it out again.

## Get ready before you leave

On good wifi, fetch everything the project pins, then check that nothing is missing, with the network switched off for the check:

```text
$ fetchloom sync
$ fetchloom --offline sync
         Ok all pinned files are in place by size and time, nothing to do
$ fetchloom --offline path survey
/home/you/field/data/survey
```

`--offline` uses only what's on the machine. If it works there, it works in the field.

## Work in the field

In a project that's already synced, nothing changes: `path`, `list` and `status` never needed the network. Code that calls `fetchloom path` keeps working. For a dataset you didn't fetch, `--offline` stops at once with exit code 20 and names what's missing, instead of waiting for a link that won't come:

```text
$ fetchloom --offline sync
error: offline, and 1 file data.lock names is not in the cache
  iris/iris.csv
  help: run it again without --offline to download it, or set FETCHLOOM_CACHE to a cache folder that already holds it, or name a folder mirror that holds it with `--mirror <folder>`
```

A teammate can fill the gap from a USB stick that holds a mirror, since a mirror is only a folder:

```text
$ fetchloom --offline sync --mirror /media/usb/fetchloom
     Copied 1 file · 4.1 KiB from /media/usb/fetchloom
     Synced 1 dataset into data
```

[Keep data reachable](keep-data-reachable.md) shows how to fill one with `push`.

## Check it worked

`fetchloom status` says `Ok everything matches data.lock`, and your code reads its files. A run that stops with `Stopped, and nothing was added` added nothing, so your project is as it was.

## If something goes wrong

**The link is gone, not slow.** A server that refuses connections gets five tries, then fetchloom stops with exit 20 and says what it knows. `FETCHLOOM_RETRIES` raises the count. At a terminal it waits for the network to come back before spending tries.

**The link goes silent.** fetchloom waits 30 seconds with nothing received, then tries again. `FETCHLOOM_TIMEOUT=2min` waits longer.

**Offline can't do everything.** Search and any dataset the lock doesn't pin need the network. `fetchloom --offline search iris` exits 20 and says so.

**A power cut.** fetchloom rechecks the saved bytes against their hashes and keeps what still matches.

[Poor connections](../guides/poor-connections.md) shows each of these with real output.

## Where next

[Lab cluster](lab-cluster.md) has the same `--offline` for nodes with no route out. [Environment](../reference/environment.md) lists `rate`, `timeout` and `retries`.
