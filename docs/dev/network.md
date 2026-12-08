# Network

This page follows a request through `net`: how many run at once, what happens when one fails, how a download resumes, when it splits, and what the code does when the whole network goes away. Each module's `//!` comment holds the detail.

## Two kinds of request

Metadata (a listing, a search, a key check) goes through `Api` in `src/net/api.rs`. A file body goes through `Fetch` (`src/net/download.rs`) and ends in the cache's `PartialWriter`. Both share one `Net`, which owns the HTTP clients, the request permits, the byte-rate budget and the retry rules.

`Api` memoizes successful (2xx) answers for the run, so a listing asked twice is fetched once. The key includes the headers and any credential, so a memo never hands one caller another's answer.

## How many at once

Two limits apply to every request: `FETCHLOOM_JOBS` in all and `FETCHLOOM_HOST_JOBS` per host; [environment](../user/reference/environment.md) has their defaults. The download queue takes one job from each host in turn, so a slow host with a thousand files can't fill the queue and starve a fast one.

A request that sleeps (a retry, a rate-limit wait) gives its slots back and retakes them when it wakes, so a sleeper blocks nobody. It keeps its *claim* on the partial file, so no second run starts the same download meanwhile. File bodies use their own HTTP/1.1 connections; metadata uses HTTP/2.

## Retries

A failure is sorted at once into one of three kinds (`Failure` in `src/net/failure.rs`): final, transient, or rate-limited. A 404 will say 404 again, so a final failure ends the request. A reset connection, a 502 or a timeout often won't repeat, so a transient one is retried. A rate-limited one waits for the limit to reset, and its first ten waits spend no try ([rate limits](#rate-limits)).

- **Tries.** `RETRIES` is 4 after the first try, or `FETCHLOOM_RETRIES` (at most 20). Waits are jittered exponential backoff, from a second up to a minute. The jitter keeps a hundred clients that failed together from coming back together. A server's `Retry-After` is a floor.
- **Progress earns tries back.** A try that took the file further than any try before it (by at least `MOVING`, 1 MiB) resets the count. A flaky link that moves a gigabyte in many small bites finishes. `MOST_TRIES` (50) still stops a server that sends a few bytes before every break.
- **Redirects and range restarts are free.** They aren't failures.
- **A bar says what's happening.** `Event::Retrying` carries the try number and the wait, so you see `try 3 of 5 · next in 2 s`, not a stall.

Failing fast matters as much as retrying. A host name that DNS says doesn't exist fails at once as `network.unreachable`, and a reply that isn't HTTP ends the request.

### Rate limits

`Paces` in `src/net/pace.rs` remembers each host's quota. A 429, or a 503 with `Retry-After`, marks the whole host as limited until then, so every request to it waits and not only the refused one. After four refusals in a row (`MOST_REFUSED`) the host is called busy and later requests fail at once with `network.rate_limited`. Some data sites ask for spacing (arXiv: 3 s between requests); `access::spacing` (`src/source/access.rs`) and `source::paced_as` carry those rules, and hosts one site limits together share one pace.

## When the network goes away

Treating every failure alike (spend a try) is wrong when your wifi drops: five tries burn in seconds, and the network is back half a minute later.

`Outage` (`src/net/failure.rs`) separates *this machine lost its network* from *that host is down*. If a try got no answer for a reason this machine gave (no route, no network, a lookup that couldn't be answered) and no host has answered or sent a byte since, the network is gone. Such a try spends no tries. The request waits, at most 15 s at a time, and wakes the moment any host answers.

How long it waits depends on who is watching, which `Net::with_watched` decides from whether the terminal can ask questions:

| Run | Waits for the network |
|---|---|
| Someone's at a terminal | up to 5 minutes (`LONGEST_OUTAGE`): a laptop rejoins wifi in seconds, a router restarts in one to three minutes |
| A script, CI or a job | 30 seconds (`UNWATCHED_OUTAGE`) |

An unwatched run also ends at once when nothing has answered yet and the machine has no route out (`routed` reads Linux's routing tables). A job on a node with no network gets none by waiting, and a quick failure that names `--offline` is kinder than a hung job. `Outage` notes that finding, and `Net::has_no_network` stays true until any host answers, so `cli::fetch::archived` asks no web archive after it: each would cost another failed lookup. After the window, tries count as before. The person hears about the wait only after 5 s of silence (`TELL_OUTAGE_AFTER`), so a blip stays quiet.

A host that refuses a connection *has* answered, and one host down while others answer is down alone. Both spend tries as usual.

## Resume

A download writes into `partial/` and saves its progress about once a second (`SAVE_EVERY`): the bytes, a hash of the prefix, and what the server said about the file. A killed run loses about a second. A small body (`SMALL_BODY`, 256 KiB or less from the first byte) is held in memory and written once it ends. If it's still arriving a second after its first bytes, or its server goes quiet for a second, it's written and saved like any other, so a killed run still loses about a second.

To continue, fetchloom needs *proof that the rest is the same file*, or it would join two versions into one corrupt file. Proof is a pinned SHA-256, a stated MD5, or a validator the server gave (`ETag`, or `Last-Modified` with a date old enough to trust), sent back as `If-Range`. `starting_offset` joins a `206` answer only if its validators and `Content-Range` total match what was kept, and `confirmed` handles the edge cases (the file was complete when the run died; the server ignored the range and sent everything).

Saved bytes are rehashed before being trusted. When resume can't be proven, `Restart` says why (`Changed`, `Unjoinable`, `Mismatched`) and the person sees it. `Resumable` is what a stop promises: `Yes`, `Maybe`, `No`, or `Unproven` for bytes nothing vouches for.

## A file sent zipped

Kaggle sends a large dataset file as a zip of only that file, a third of its size for text. `Fetch.member` names the file, and `from` is the link that sends the zip. The zip is the download: it resumes and splits by its own `ETag` as any file does, and its length is checked against the most a zip of the file could take (`Fetch::sent_size`, `Fetch::sent_most`), not the file's size. A pin describes the file, not the zip, so kept zip bytes can go on only with a validator the server gave. Bytes kept without one, or kept whole by an older fetchloom under a version the zip doesn't have, start over.

Once the zip is whole, `PartialWriter::finish` takes the file out through `cache::SoleFiles`, which `archive::Zips` gives, so the cache leaves zips to the archive module ([Archives](archives.md#a-file-sent-zipped) has the checks). The file is written to a new object with write-back started every 8 MiB, flushed, checked against the pin, and only then takes its name. The zip never takes a cache name and is never flushed, and it's removed once the file is in. Then:

- **A zip the file won't come out of.** If it was joined from a resumed answer, it starts over once as one stream (`Restart::Mismatched`), as a pin mismatch does. A second bad zip is refused, and nothing of either is kept.
- **Bytes that aren't a zip of the file.** They're taken as the file itself, the way a small file arrives, and checked as usual. A pin that matches the bytes as sent decides first, so a dataset file that is itself a zip stays whole.
- **A stop.** The zip stays, so the next run takes the file out again from its start. With the file pinned in `data.lock`, whose size says the zip is whole, that takes no request; with only a stated hash, as `get --sha256`, one request first checks the zip is whole.

`Net::probe` asks the `raw=true` link, since a zip's length isn't the size `data.lock` pins.

## Splitting

One connection on a lossy link is slow in a way more connections fix. A fast link is the opposite: more connections only add overhead. So fetchloom starts with one stream and splits only when the stream proves slow (`src/net/download/split.rs`).

- The server must send ranges, and the pieces must provably belong to one version (the same proof as resume).
- A stream below 1 MB/s (`SLOW`) over a 2 s window hands over its response at the exact byte it reached, so nothing is fetched twice. It hands over when the file is at least 64 MiB (`SPLIT_ABOVE`) with 16 MiB or more left, or, for a file of any size, when the rest would take that stream 10 s or more (`HORIZON`) and is at least two pieces of 512 KiB (`LEAST_PIECE`). A stream at 1 MB/s or more never hands over.
- A stream is judged against its previous window, so never on its first, and not while its rate more than doubles from the window before (`OPENING`). A new connection far from its server starts slow and speeds up for seconds; splitting then would only add streams that also start slow. A lossy link's slow stream stays slow, so it still splits, a window later.
- Streams are added while each addition raises the total by at least 15% (`GAIN`), up to the host's slots. When adding stops, fetchloom measures again 10 s later over a longer window, because a lossy stream's first seconds can read twice what it sustains. Each stream added tells the download's listener `Event::Streams`, which the file's progress line shows as `in 3 streams`.
- A stream with no work left takes half the largest remaining range, if that half is at least a piece. A piece is 8 MiB (`SMALLEST_PIECE`) after a hand over by size; after one by time, it's what the slow stream fetched in 2.5 s, from 512 KiB up to 8 MiB.
- With splitting set to `true`, only a file of 64 MiB or more splits from its first answer. A smaller one still starts on one stream.
- A body small enough to be read whole in one step (`SMALL_BODY`, 256 KiB) is under two pieces, so it is never measured. A body that may hand over always streams.
- A `200` answer to a range, or three failed streams, ends splitting. The rest finishes on one stream.

A split that ends in a wrong hash gets one single-stream restart before it fails.

## Where a request may go

`send_on` in `src/net.rs` makes each hop on its own, so a redirect can't carry a request or a credential somewhere the first hop wasn't allowed to go. [Security](security.md#where-a-request-may-go) has the rules. The shape is the point: a project file can *name* a host, but only a person *trusts* one.

## Invariants

- A cache miss before claiming a download isn't permission to fetch. After taking the claim, the downloader checks the cache again, because another run may have published in between.
- Byte work (hashing, disk writes) stays off the async workers, and queues are bounded.
- The claim is held until the writer and the hash worker are done with the file.

## Where next

[Cache internals](cache-and-placement.md) covers what happens to the bytes once they're verified. [Security](security.md) covers credentials and address rules. For the user's view, see [Poor connections](../user/guides/poor-connections.md).
