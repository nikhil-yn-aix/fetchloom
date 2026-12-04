# Security

This page sets out fetchloom's trust model: who and what it believes, what it refuses to believe, and the checks that follow from that. To report a weakness, use the [security policy](https://github.com/nikhil-yn-aix/fetchloom/blob/main/.github/SECURITY.md).

## Who is trusted

**You are.** The command line, your environment and your settings file are your choices, so only they can set limits, mirrors, trusted hosts and which cloud buckets get a key.

**Everything else isn't:**

- **`data.toml` and `data.lock`** arrive by `git clone`. Anyone can send you a project.
- **A server's answer.** Listings, headers and redirects come from whoever runs the server.
- **An archive.** Its headers describe what its author wants.
- **A mirror, or another tool's cache.** Either may be wrong or hostile.
- **Other users of a shared cache.** They can write the folder you read from.

The rule that follows is short: **a project may name things, but only a person may trust them.** A `ref` can name a host. It can't add that host to the trusted ones, give it a key, or make it a mirror.

## What `data.toml` can't do

- **Add a mirror.** Mirrors come from settings, `FETCHLOOM_MIRRORS` or `--mirror`. One named in a cloned project would receive requests, and the hashes asked for, at a host nobody chose.
- **Pick who gets a key.** `s3_buckets`, `gcs_buckets`, `azure_containers` and `drive_folders` are settings. A bucket you didn't list is asked without credentials, and a listed one sees a key only after a refusal. Otherwise a project could aim your cloud login at a bucket its owner reads the logs of.
- **Raise limits.** Archive limits and the file cap come from the environment and settings only.
- **Carry a secret.** `shown::secret` rejects references with query or fragment values named like a token, password, signature or API key, before they reach `data.toml` or `data.lock`.
- **Point outside the project.** `data_dir` and an output's `at` are relative folders. Dataset names are validated, and file names are checked for Windows reserved names and path tricks.
- **Be read dangerously.** `data.toml` is read as a plain file of at most 256 MiB, never through a link or a pipe, since a pulled commit can be either.

## Where a request may go

A request is checked **hop by hop**, so a redirect can't smuggle one past the first check.

- **Private addresses are refused.** Loopback, RFC 1918, link-local, carrier-grade NAT and the rest (`is_private`, `src/net/address.rs`), including IPv6 forms that carry an IPv4 address, so a project can't use fetchloom to probe your network. Machine credentials reach cloud metadata addresses through a client of its own with no proxy, redirect or cookies.
- **Only a person trusts an origin.** A link you typed on the command line trusts that exact scheme, host and port, and nothing else on the host. `allowed_origins` lists others, such as a lab server. A link in a lock file gets no trust.
- **Mirror-only mode holds.** `Net::may_ask` refuses any request that isn't below a mirror's address, on every hop.

## Credentials

Keys come from `auth login` (kept in the system's credential store), the source's own tools' files, or variables. Never from a project.

- **Own host, own port, own scheme.** A key goes over https to its host and port and nowhere else. Plain http only to loopback or an `allowed_origins` origin, and never through a proxy, which reads a plain request whole.
- **Not past a redirect.** A source key stops at the first redirect off its origin. The exceptions are deliberate: a `.netrc` login answers its own host (Earthdata needs it), and an OSF key reaches both OSF hosts.
- **Cookies stay in their jar.** A site you saved a credential for gets a cookie jar of its own, so a renewed session never reaches plain http, a proxy or a sibling host.
- **Masked everywhere.** Links in messages and logs go through `Shown`, which masks userinfo and every query or fragment value not on a short harmless list (`mask_query`), since a value under an unknown name may grant access. Keys appear in no project file, the cache or `--json`.
- **Windows permissions are read, never written.** Setting an ACL needs unsafe code, which the crate forbids, so messages say what the profile's permissions mean and warn when a key file sits outside it. A cache outside the profile warns only when its access list lets someone besides the owner, SYSTEM, Administrators or TrustedInstaller write, delete or change permissions, or when the list can't be read or placed. `src/cache/acl.rs` reads the list as SDDL text through `windows-permissions`' safe calls and parses it itself, counting any entry it can't place as a writer.

## Bytes

- **A file is the pinned one only if it hashes to the pin.** Network bytes are hashed as they arrive; mirror and reuse bytes before the cache keeps them. After that the cache is trusted by name, and `cache verify` and `sync --verify` hash again. MD5 is only checked, never an identity.
- **A shared cache trusts its writers.** The checks in `cache` stop *accidents and planted links*, not a writer who replaces objects. Share a cache only with people you'd let write your files.

## Paths and quoting

- **Placing never follows a link.** `Placer` pins the project's root and resolves each parent under it: `openat2` with `RESOLVE_BENEATH` and `RESOLVE_NO_SYMLINKS` on Linux, handle-by-handle opens elsewhere, so a link swapped in mid-run leads nowhere.
- **Hints can't run what a project says.** `suggested::shell_word` quotes any word taken from `data.toml`, a link list or a server, so a pasted hint runs only what it shows. `--json`'s `fix` is only ever a command `suggested::command` wrote, and `Command::harmless` (`src/cli/args.rs`) allows none that deletes, overwrites, repins or says `--yes`. A hint never repeats a link with a query, since it might hold a secret.
- **Programs run narrowly.** `git` (for merges) is found outside the project, run with no shell, bounded output and time, and `GIT_ALLOW_PROTOCOL` empty so it fetches nothing. Programs that give cloud keys (the AWS CLI, `az`) run only for buckets you listed, and nothing they print reaches a log.

## Limits

Each exists because someone controls the input: a metadata body of 64 MiB, 10 redirects, one listing capped by the `most_files` setting (and 100 pages with nothing new), and XML (S3, Azure, arXiv) with no DTDs, so no entity can expand, nested at most 32 deep. [Archives](archives.md#limits) has the archive limits.

## Where next

[Network](network.md) shows these rules in the request path. [Cache internals](cache-and-placement.md) covers shared caches. [Source adapters](sources.md) covers how adapters keep keys inside their own hosts. Users read what leaves their machine in [Private cloud storage](../user/guides/private-cloud-storage.md).
