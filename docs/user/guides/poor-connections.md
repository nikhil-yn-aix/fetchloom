# Poor connections

This page shows what fetchloom does when a link is slow, drops or disappears, with real output from runs cut off on purpose, and how to tune it for a weak connection.

The runs below download a 24 MiB file from a test server on this machine, so the host is `127.0.0.1`. Progress bars are left out.

## The connection breaks

The server here cuts the connection twice, each time after 8 MiB:

```text
$ fetchloom add http://127.0.0.1:8765/survey.bin
Downloading survey.bin · 24.0 MiB · under 10 s
warning: the connection to 127.0.0.1 broke partway through the file. trying survey.bin again in 394 ms (try 2, more while the file keeps coming)
 Downloaded survey.bin · 24.0 MiB in 955 ms
    Started a project in ~/survey
      Added survey, its files are in data/survey
```

The `under 10 s` on the first line is a forecast, from how fast this machine found that host before. A progress bar says how long is left only once it has measured this download's own speed, so a link slower than last time doesn't promise too soon.

Two cuts, one warning: fetchloom warns about a host's trouble at most once every 30 seconds. Each later try asked only for the bytes after the ones it had, with a `Range` request (a request for part of a file), so the first 8 MiB weren't fetched again. A try that made progress doesn't use up your retries, so a link that keeps dying but keeps moving still finishes.

## The link goes silent

A link that stops sending is harder than one that breaks, because nothing says it's dead. fetchloom waits `timeout` (30 seconds by default) with nothing received, then gives up on that try:

```text
warning: 127.0.0.1 sent nothing for 30 s. trying survey.bin again in 999 ms (try 2, more while the file keeps coming)
```

`FETCHLOOM_TIMEOUT=2min` waits longer; a shorter one gives up sooner, which suits a good link.

## The link is gone

A server that refuses connections gets five tries, with growing waits, and then fetchloom says what it knows:

```text
Downloading survey/survey.bin · 24.0 MiB · under 10 s
warning: 127.0.0.1:8765 refused the connection. trying survey/survey.bin again in 373 ms (try 2 of 5)
error: gave up on 127.0.0.1 after 5 tries: 127.0.0.1:8765 refused the connection
  help: nothing is listening at 127.0.0.1:8765, or a firewall turned the connection away: check that the server runs and the link names its port, then run `fetchloom sync` again later
```

That's exit code 20. When it's your own network that goes, not one server, fetchloom notices that too. At a terminal it waits up to 5 minutes for the network to come back, without spending tries, and says so. In a script nobody watches, it waits 30 seconds, and gives up at once if the machine had no route to anything from the start. Then it skips Software Heritage and the Wayback Machine too, since they are no easier to reach. `FETCHLOOM_RETRIES` raises the count (up to 20). A server's own rate limits are respected, with waits shown as `Waiting`.

## You stop it

Press Ctrl-C and fetchloom keeps what it has:

```text
$ fetchloom add http://127.0.0.1:8766/survey.bin
Downloading survey.bin · 24.0 MiB · under 10 s
   Stopping (press ctrl-c again to quit at once)
    Stopped, and nothing was added
            the 12.0 MiB downloaded so far is kept, and the next run continues from there
```

The exit code is 130. On Windows, Ctrl-Break and closing the console window stop it the same way, though Windows ends a run about five seconds after its window closes. The unfinished download sits in the cache. The same command later picks it up:

```text
$ fetchloom add http://127.0.0.1:8766/survey.bin
Downloading survey.bin · 24.0 MiB · under 10 s
 Downloaded survey.bin · 24.0 MiB in 3.0 s · 4.0 MiB/s · 12.0 MiB from an earlier run
```

A killed process works the same way, since progress is noted about once a second. A killed first `add` can't tidy up, so it leaves an empty-looking `.fetchloom/` folder behind; the next `add` there either starts the project in it or, if it adds nothing either, removes it. A dead battery is a little rougher: those notes aren't forced to disk, so after a power cut fetchloom rechecks the saved bytes against their hashes and keeps what still matches. A resumed download continues when the server's size and validators (a version stamp, such as an ETag) show it's the same file, or when the pinned SHA-256 already vouches for the bytes. Otherwise it starts over. Either way the whole file is hashed as it arrives and checked against the pin, so a stitched file can't pass for the real one.

## Work with no connection

`--offline` (or `FETCHLOOM_OFFLINE=1`) uses only what's on the machine. If everything is there, it works as usual. If not, it stops at once with exit code 20 and names what's missing:

```text
$ fetchloom --offline path iris
error: offline, and 3 files data.lock names are not in the cache
  iris/Iris.csv
  iris/README.md
  iris/database.sqlite
  help: run it again without --offline to download them, or set FETCHLOOM_CACHE to a cache folder that already holds them, or name a folder mirror that holds them with `--mirror <folder>`
```

Offline can't search or look up a dataset `data.lock` doesn't pin. A [mirror](teams.md#mirrors) on a USB stick or a shared disk works offline, since it's a folder.

## Tuning for a weak link

- `fetchloom settings set rate 500K` caps the speed, for a metered or shared connection. `FETCHLOOM_RATE` does the same for one run.
- When a file's one stream stays slow, fetchloom splits the file into ranges that download in parallel: a big file as soon as it's slow, a small one when the rest would take another 10 s or more. A stream that is still speeding up, as a new connection to a far server does for its first seconds, is left alone. At a terminal, the file's progress line says when it splits, as `survey.bin · in 3 streams`. `FETCHLOOM_SPLIT=false` turns splitting off.

[Environment](../reference/environment.md) has every setting and its limits.

## Where next

[Clusters](clusters.md) shows offline jobs. [Teams](teams.md) shows mirrors. [Troubleshooting](../troubleshooting.md) covers errors you might meet. The [poor connection workflow](../workflows/poor-connection.md) runs it from a dropped download to a trip with no network.
