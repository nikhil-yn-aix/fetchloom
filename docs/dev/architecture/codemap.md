# code map

fetchloom is one rust crate whose files group into the layers the [module calls](README.md#module-calls) diagram draws. each row names what a file owns, the item to read first and its other main items; `Type::name` is a method.

unit tests sit beside their module, in `tests.rs`, `*_tests.rs` or another file declared under `#[cfg(test)]`; this map lists only their shared helpers, under [tests](#tests). a new file under `src/` should get a row here, and the docs test `every_file_on_the_code_map_exists` fails on a row whose file is gone.

## entry

[CLI](cli.md#startup) covers what happens before a command runs.

| file | owns | start at | other items |
|---|---|---|---|
| `src/main.rs` | the binary; linux musl builds also swap in mimalloc as the allocator | `main` |  |
| `src/lib.rs` | the module list, and `main`, which installs the bug-report panic hook and runs the cli | `main` |  |
| `build.rs` | the build script, which stamps the git commit `--version -v` reports into `FETCHLOOM_COMMIT` | `main` |  |

## cli

`cli::run` reads the command line and settings, then `execute` builds the runtime and hands the command to its file through `dispatch`; what that file returns becomes the `result` of `--json`. [CLI](cli.md) covers adding a command or an option.

| file | owns | start at | other items |
|---|---|---|---|
| `src/cli.rs` | startup: settings, the cache, the runtime, dispatch and the exit code; `Context` carries settings, output, counters and the stop signal to every command | `run`, `execute`, `dispatch` | `Context`, `splits`, `open_cache` |
| `src/cli/args.rs` | the clap definition of every command and option | `Args`, `Command`, `Global` | `Filter`, `read` |
| `src/cli/usage.rs` | a command line clap cannot read, answered like any failure, with the command or option meant | `answer` |  |
| `src/cli/help.rs` | the ideas behind fetchloom or one command's help, as text, and `help --json`, which describes every command in one call | `show` |  |
| `src/cli/typed.rs` | commands as a person types them: a suggested command judged with clap for `output::fix`, and this run's own line, which help repeats with a typo fixed | `judged`, `command_line` | `meant` |
| `src/cli/logs.rs` | the `-vv` and `FETCHLOOM_LOG` debug log, and the `FETCHLOOM_TRACE` timeline perfetto opens | `start` | `Logs`, `on_stderr` |
| `src/cli/project.rs` | `sync` and `lock`, and what project commands share: the settled-run shortcut, dry runs and running the sync loop | `sync`, `lock`, `sync_all` | `Report`, `Outcome`, `Run`, `preview_all`, `selected`, `known`, `register` |
| `src/cli/project/find.rs` | finding the project around the current folder, and refusing a path in a project that a command must not write | `find`, `refuse_own_file` | `projects_below`, `named_below`, `refuse_unstorable` |
| `src/cli/project/hold.rs` | taking the project lock, waiting while another fetchloom holds it | `hold`, `hold_until` | `Waited` |
| `src/cli/project/conflicts.rs` | `lock` on files a git merge left with conflict lines, merged a dataset at a time | `merge` |  |
| `src/cli/add.rs` | `add`: the dataset's name, every byte cached before data.toml or data.lock is written, and a later failure puts back what the add wrote | `add`, `sync_add` | `AddProject`, `BeforeAdd`, `restore`, `again`, `choose_name` |
| `src/cli/add/stated.rs` | `add --no-sync`: a dataset pinned in data.lock by the size and SHA-256 or MD5 its source states, nothing downloaded | `pinned`, `write` | `refused_path`, `again` |
| `src/cli/add/several.rs` | several links in one add: a dataset per link, resolved, downloaded and placed in one add | `add_several_held` | `new_datasets`, `listed_entry`, `resolve_links`, `tell_several` |
| `src/cli/import.rs` | `add <path>`: files on this machine, found without following a link, copied into the cache and pinned by their bytes, never linked, moved or changed; then added, or supplied to an import data.toml has, through add's own sync, with a warning when git would take or keeps the folder | `import_held` | `walk`, `into_cache`, `pinned`, `supply`, `warn_in_git` |
| `src/cli/import/in_place.rs` | `add <folder>` for a folder of the project: an output, pinned where its pipeline wrote it, read once and sealed against a change while read, its files never replaced; a re-pin shows what changed and asks, `--check` compares and changes nothing | `pin_held` | `at_of`, `Changes`, `reread`, `seeds`, `refuse_owned` |
| `src/cli/links.rs` | the list `get -i` reads, in the one form every list takes, each link with the MD5 or SHA-256 its line states, the whole list checked before any request; also several links typed for one command | `read`, `listed` | `Listed`, `typed`, `sha256` |
| `src/cli/remove.rs` | `remove`: a dataset out of data.toml and data.lock, and its unchanged files out of the data folder | `remove` |  |
| `src/cli/drop.rs` | `drop`: a pinned dataset's bytes freed on this machine once a mirror or source has each of its files, its unchanged files out of the data folder and its cache files nothing else needs out of the cache, marked dropped in the state; what a sync of every dataset leaves out, and what a sync naming one brings back | `run` | `Report`, `unfound`, `free`, `placed_by`, `brought_back`, `kept_here` |
| `src/cli/exclude.rs` | `exclude`: files left out for good, by patterns in data.toml, out of data.lock and, when unchanged, the data folder, asking no server | `run` | `Report`, `in_data_folder`, `asked`, `edits`, `covered`, `refuse_what_breaks`, `written` |
| `src/cli/path.rs` | `path`: where a dataset or file is, syncing that dataset alone first when its files are missing | `path` | `ready_path`, `planned_path`, `hold_path` |
| `src/cli/status.rs` | `status`: how the data folder differs from data.lock, hashing only files their size and time cannot vouch for | `run`, `Status` | `brief` |
| `src/cli/status/ready.rs` | the readiness rule `status --check` and `sync --strict` share, and its `data.not_ready` error | `of_status` | `Unready`, `ready`, `after_sync` |
| `src/cli/list.rs` | `list`: each dataset's source, size and destination, from data.toml and data.lock alone, and its tables | `run` | `Report`, `Listed`, `listed`, `table`, `columns` |
| `src/cli/export.rs` | `export`: checksums of placed files or links of downloaded ones, for `sha256sum -c`, a link list or aria2c, or citations and a data availability statement, checked and written whole | `run` | `Report`, `inventory`, `sources`, `link`, `complete`, `render`, `publish` |
| `src/cli/export/cite.rs` | `export`'s citations: each dataset's entry from its DOI's record, asked of doi.org, or from data.lock alone, marked incomplete; bibtex, csl-json and ris, every word escaped for its form; and the data availability statement | `cite`, `render`, `statement` | `Cited`, `tex`, `verbatim` |
| `src/cli/push.rs` | `push`: pinned files copied from the cache into a folder mirror, with the file lists of their archives | `run` | `Report` |
| `src/cli/probe.rs` | where each pinned file can still be had, downloading none: a mirror holding it at its size, else its source answering for its first byte at its size, asked a few at a time by host; or why nowhere, as changed, gone, refused, unknown or imported | `find` | `Pinned`, `Found`, `Lack`, `judged` |
| `src/cli/ftp.rs` | an ftp link given to `add` or `get`: its https link on the same host, asked once with no retry, taken when it serves and refused naming the host when not | `over_https` | `https_of` |
| `src/cli/share.rs` | a link to a share on onedrive, sharepoint, box, nextcloud or owncloud that answered with the share's page: the refusal that says what gives the file, with a nextcloud or owncloud share's `/download` link | `page_refused` |  |
| `src/cli/get.rs` | `get`: datasets or files into new folders, once, through the cache projects share; a failed link lets the rest finish | `run` | `Report`, `many` |
| `src/cli/get/folder.rs` | the folder `get` fills, refused when it holds someone else's files, then filled by reflink, hardlink or copy | `check`, `put_all` | `Outcome` |
| `src/cli/get/file.rs` | `get -o`: one file at exactly that path, never unpacked: what to do about a file already there, a one-off moved out of the cache, and publication that replaces another file only with `--force` | `one`, `decide` | `usage`, `foreseen`, `Existing`, `Step`, `one_off`, `take`, `publish`, `forget` |
| `src/cli/get/preview.rs` | `get --dry-run`: what a get would fetch and where it would land, planned from the listings and the cache, writing nothing, not even the cache folder | `run` |  |
| `src/cli/get/remembered.rs` | what an earlier `get` kept of a link only its source can list, which stands in for the listing offline | `keep`, `listing` |  |
| `src/cli/search.rs` | `search`, its candidate rows, and the choice among candidates that `add` and `get` offer | `run`, `pick` | `Report`, `find` |
| `src/cli/cache.rs` | `cache`, `cache gc` and `cache verify`, the projects that use the cache and the weekly size reminder | `info`, `gc`, `verify` | `Info`, `Collected`, `needed_with`, `needed_for_drop`, `needing` |
| `src/cli/cache/usage.rs` | where the cache's space goes, for `fetchloom cache` and the weekly reminder alike | `Usage::measure` | `Usage` |
| `src/cli/audit.rs` | `audit`: whether a mirror or its source still serves each file data.lock pins, whether the source lists a newer version or changed a title, license or access, its `--json` result, and the check `--check` makes | `run` | `Report`, `listings`, `changes`, `tell`, `ready` |
| `src/cli/auth.rs` | `auth`: signed-in accounts, signing in and out, and the offer to sign in after a refused download | `run`, `offer` | `Report` |
| `src/cli/auth/site.rs` | `auth login <host>` with a website's own token, header or cookies from a file or a browser, its line in `auth` and its `auth logout` | `sign_in`, `listed`, `sign_out` | `keep`, `agrees`, `from_file`, `from_browser`, `tell` |
| `src/cli/diff.rs` | `diff`: what changed in data.lock, its lists included, between two git commits or a commit and the project folder, read through `project::git` within the limits of any lock read | `run`, `Report` | `compared`, `name_patterns`, `summary`, `line` |
| `src/cli/settings.rs` | `settings`: each value a run would use and where it came from, the `-v` line of what a run spends, and warnings for misnamed or unread variables; `settings set` and `unset`, taken before the settings file is read | `run`, `change` | `Report`, `Edited`, `tell_spending`, `warn_misnamed`, `warn_unread` |
| `src/cli/completions.rs` | shell completion scripts, and the hidden `completions <shell> --names=<word> -- <words before it>`, which completes dataset names from data.toml alone; bash gets only the names that may start the word, which its script filters again | `print`, `script` | `names`, `with_names` |
| `src/cli/fetch.rs` | many downloads at once, a bounded number in flight, with bars or plain lines; the first failure stops the rest and keeps what arrived | `all`, `Job` | `apart`, `listed_job` |
| `src/cli/fetch/data_folder.rs` | pinned files the data folder already holds, cloned or copied into the cache before a mirror or source is asked | `DataFolder` | `found`, `planned`, `holds`, `may_hold`, `take` |
| `src/cli/fetch/archived.rs` | a pinned file no source gives any more asked of software heritage by SHA-256, then of the wayback machine's capture of its link, each checked against its pin; never offline, mirror-only, for a private or keyed host, a file a key came with, or past 50 files a run | `recover` | `Archived`, `capture`, `wayback_may_see` |
| `src/cli/fetch/reuse.rs` | pinned files another tool's cache or a reuse folder holds, cloned or copied into the cache after the data folder and before any mirror; `Reused`, the folders a run reads and the pins none held | `Reused` | `take`, `shortcuts`, `scanned` |
| `src/cli/fetch/mirrors.rs` | pinned files and archive trees asked of a run's mirrors in order, each checked against its pin, and `Mirrored`, what each mirror answered this run, so none is asked twice for one file | `Mirrored` |  |
| `src/cli/fetch/again.rs` | a pinned file whose link died, looked up again through its source, since an id or DOI outlives its links | `recover` | `Again`, `Listings` |

## cli/sync

`cli/project.rs` decides which steps a command takes and `Loop` runs them. [sync loop](sync-loop.md) gives their order and shortcuts, [placing](placing.md) the placement decisions.

| file | owns | start at | other items |
|---|---|---|---|
| `src/cli/sync.rs` | the loop: resolve what data.toml changed, learn every file's hash, fetch what the new lock names, write data.lock, then place; also `Loop::ready`, which puts in the cache what a push needs | `Loop`, `Loop::relock` | `Scope`, `Upgrade`, `Loop::relock_dry`, `Loop::preview`, `Loop::write_lock`, `Loop::place`, `pinned` |
| `src/cli/sync/cache_budget.rs` | the `cache_budget` setting: whether a run's downloads take the cache past it, and the question, refusal or warning that says what frees room | `weigh`, `ask` | `Past`, `Over`, `largest` |
| `src/cli/sync/fill.rs` | datasets pinned by their sources' digests as relocking meets them: a sync downloads and checks them and pins them whole, other runs carry them | `Loop::stated`, `Carried` | `fill`, `listing`, `jobs` |
| `src/cli/sync/draft.rs` | a dataset on its way into data.lock: selected files whose pins are still being learned, with hashes no source states filled in from earlier locks or the bytes | `Draft` | `jobs`, `learn`, `unknown_archives`, `finish`, `filter` |
| `src/cli/sync/room.rs` | the questions a sync asks before it downloads: going on without room, the cache's budget, and room on the cache's and the data folder's disks for the files and the archives' trees | `Loop::ask_room`, `Loop::ask_budget` | `Loop::yes`, `Loop::room_by_bound`, `Loop::refuse_too_large`, `Loop::as_left` |
| `src/cli/sync/rename.rs` | a dataset renamed in data.toml, which takes over the old name's pin when the match is unique, asking no source | `carry` | `Rename`, `forecast`, `pairs_by_key` |
| `src/cli/sync/offline.rs` | what a sync refuses before it asks anyone: a request refused unsent, and the files an offline run lacks, told as an online run tells an import | `Loop::refuse_offline`, `Loop::offline_missing` | `Loop::refuse_unasked`, `Loop::refuse_unreachable`, `Loop::unimported` |
| `src/cli/sync/disk.rs` | the survey of the data folder, read once per command: racy files hashed, aliases, hardlinks someone edited, and what a removal leaves | `Survey`, `audit` | `read_within`, `hash_racy`, `check_doubted`, `retarget`, `smudge_edited`, `retired`, `left_behind` |
| `src/cli/sync/disk/at.rs` | the survey's walk on linux: each folder opened in its parent and each file looked at in its open folder, on the run's threads once the walk is large, finding what the walk by whole paths on other systems finds, in its order | `walk` | `Walk`, `list_into`, `later_than_kept` |
| `src/cli/sync/placed_archives.rs` | archives whose files a moved or copied project's data folder holds where placing puts them: each one's list of files rebuilt from those files and checked against the `unpacks_to` data.lock pins, recorded by the tree's own key, and why the files of one that cannot be proven do not stand for it | `PlacedArchives` | `find`, `plan`, `record`, `tell_unproven`, `guesses` |
| `src/cli/sync/arrange.rs` | the action for each destination: place, replace, remove, adopt, or leave alone a file someone changed; previews and state updates | `Placing`, `decide` | `Action`, `Reason`, `Placement`, `Preview`, `Changes`, `Seen`, `untouched`, `apply`, `settle`, `unblock`, `remove_unwanted`, `adoption` |
| `src/cli/sync/arrange/aside.rs` | the files `--force` moves out of the way while placing: the hidden name each takes, deleted once its replacement is in place and moved back when placing fails or stops, or at the next sync after a run cut off at once | `settle_aside`, `restore_aside` | `SetAside`, `make_way`, `keep_aside`, `keep_moved`, `track_aside` |
| `src/cli/sync/arrange/follow.rs` | a data folder link's first follow, refused before anything is written when the folder it leads to holds another project's marker, a file at a pinned path of other bytes, or a file in an output's folder no pin places | `refuse_harm` |  |
| `src/cli/sync/arrange/held.rs` | what other commands ask of a placed file and its pin: whether it holds the target's bytes, still fits its record, and what the cache holds under the pin's hash | `held`, `fits`, `cached_at` | `Held`, `Cached`, `placed_other_size`, `mispinned`, `holds_target` |
| `src/cli/sync/arrange/links.rs` | copies fetchloom made turned into links to the cache's copy of the same bytes, once placing is done | `links_copies`, `link_copies` | `copies_to_link`, `ToLink`, `links_possible` |
| `src/cli/sync/arrange/mark.rs` | the `.gitignore` holding `*` in each dataset folder placement fills, recorded in the state before it is made and deleted only by that record, and the root `.gitignore` line hiding the whole data folder, told once | `wanted`, `to_make`, `make`, `retire` | `settled`, `take_back`, `unmarkable`, `tell_hiding_line` |
| `src/cli/sync/arrange/put.rs` | many files placed at once, their tally, and how each looked right after | `put_all`, `Tally` |  |
| `src/cli/sync/arrange/tell.rs` | the lines placement prints: costs, removals, and each file left alone or put back, with its reason | `tell` | `tell_preview` |
| `src/cli/sync/unpack.rs` | archives unpacked a few at a time, in a sync of a few downloads each as soon as its own files are in the cache while the others download, checked against data.lock, then dropped from the cache unless still needed | `unpack_all`, `drop_archives` | `Unpack`, `unpack_drafts`, `unpack_locked`, `unpack_arriving` |

## project

data.toml holds what a person asked for, data.lock what it resolved to, and `.fetchloom/state` what was placed; [project](project.md) says who may change each.

| file | owns | start at | other items |
|---|---|---|---|
| `src/project.rs` | the project folder: finding it, `Held`, the lock a command holds while it changes the project, and atomic writes | `Project`, `Held` | `Hold`, `Owner`, `find`, `hold`, `write`, `write_state`, `data_dir` |
| `src/project/manifest.rs` | data.toml: each dataset's `Source`, with `ref`, `select`, `exclude` and `extract`, and every check of those keys | `Manifest`, `Entry`, `Source` | `Reader`, `parse` |
| `src/project/manifest/edit.rs` | edits of data.toml's text that keep comments, order and spacing, a new dataset in name order | `with_dataset`, `without_datasets`, `NewDataset` | `without_dataset`, `with_dataset_from`, `narrowed`, `tables`, `outside` |
| `src/project/manifest/plain.rs` | data.toml read without a TOML parser when it holds only what `add` writes, and the memory each way of reading it takes | `read_plain`, `parse_weight` | `plain_weight`, `held`, `kept`, `implied` |
| `src/project/manifest/required.rs` | data.toml's `required_version`: the fetchloom versions a project works with, comparisons as uv's `required-version` takes them, read before any other key | `Range`, `Verdict` | `Range::parse`, `Range::verdict`, `RUNNING` |
| `src/project/lock.rs` | data.lock: each resolved dataset (`Locked`) and the immutable byte pins of its files (`LockedFile`), their checks, and the fixed-order writer that gives the same bytes for the same inputs | `Lock`, `Locked`, `LockedFile` | `Drift`, `parse`, `render`, `spec`, `timestamp` |
| `src/project/lock/canonical.rs` | a fast reader for data.lock as fetchloom writes it; any other TOML goes to the general reader and its exact errors | `read` |  |
| `src/project/lock/archives.rs` | the archives among a dataset's pins, a split archive with its parts | `pinned` | `Archive`, `Pinned`, `archive`, `of` |
| `src/project/lock/lists.rs` | the compressed file lists in `data.lock.d`, never a link, for sources past 50,000 files | `Listed`, `read` | `texts`, `listed`, `compress`, `is_part`, `inline`, `folder` |
| `src/project/lock/merge.rs` | data.toml and data.lock merged a dataset at a time after a git merge, with the choices a person made | `merge` | `Merged`, `Summary`, `Side`, `Choices`, `decide`, `decide_removals`, `left_out`, `kept`, `reads` |
| `src/project/lock/merge/markers.rs` | each side, and the base, read back from git's conflict lines without the tables a conflict cuts, beside the sides whole from git | `split` | `Sides`, `first` |
| `src/project/overlap.rs` | where a project's data may never go: the cache folder, each found through the links above it and compared as a disk that ignores case compares names | `overlap`, `Overlap` | `resolved`, `folded` |
| `src/project/state.rs` | `.fetchloom/state`, one JSON document with an index of its records: each placed file's size and time (`Look`) and the last sync's inputs (`Synced`) | `State`, `Placed` | `nanos`, `render`, `read_within`, `read_whole` |
| `src/project/git.rs` | git found and run as a bounded reader with no shell: each side of an unfinished merge whole, with the base, from its index or the commits being merged, the files git tracks, and a commit named by a revision that is never an option, with the plain files it holds | `stages`, `known`, `resolve`, `blobs` | `find`, `Stages`, `committed`, `tracked`, `Known`, `blob`, `Unnamed`, `line_ends` |

## source

most adapters have a type with `parse` for an id, `from_link` for a pasted link and `resolve`, which returns its `Listing`. [sources](sources.md) shows how to add one.

| file | owns | start at | other items |
|---|---|---|---|
| `src/source.rs` | `Reference`, a source's identity, routed from what a person typed; `Listing`, what it resolves to, of `Remote` files to download; the checks every listing passes, the guard paged listings share, and per-source transfer rules | `Reference::parse`, `Reference::resolve` | `Parsed`, `Access`, `Unavailable`, `Pages`, `Found`, `byline`, `fetch_plan`, `may_wrap`, `refused`, `paced_as`, `Reference::access` |
| `src/source/access.rs` | each source's access descriptor: the origins its resolver asks, where its file links point, the key it takes and how its hosts are paced; the wrapper that holds a resolver to it | `Access`, `Scoped` | `Origins`, `Pace`, `page_of`, `account_at`, `of_account` |
| `src/source/search.rs` | `search` across public catalogs, its candidates interleaved, and the public dataset of the same owner one typo from a hugging face or kaggle id the source would not show | `search`, `near` | `Candidate`, `Search`, `is_search`, `Near` |
| `src/source/local.rs` | text that names something on this machine, never searched for or sent; the ref of imported files | `is_path`, `IMPORTED` | `reads_as_path`, `here`, `refused`, `is_imported`, `unlisted`, `changed`, `unpinned`, `no_newer`, `imported_elsewhere`, `several_imported_elsewhere` |
| `src/source/list.rs` | lists of files as one dataset: one reader for checksum lists, pooch registries and lists of links, told apart by which field is a hash; a list at a link or in the project, read whole and strictly before any file is asked for | `List`, `read` | `Entry`, `Named`, `Checksum`, `List::read_in`, `not_a_link`, `no_folder`, `MOST_BYTES` |
| `src/source/folder.rs` | a folder a web server lists as one dataset, by its link ending in `/`: the one reader of the listings apache, nginx, lighttpd and python's http.server write, which GEO reads NCBI's with, following only links on the folder's origin and below it; a link that answers with a file stays a plain link | `Folder`, `read` | `Folder::resolve`, `Entry`, `Index`, `Unread`, `is_name`, `no_listing`, `PAGE_FLAG` |
| `src/source/share.rs` | links to shares on onedrive, sharepoint, box, nextcloud and owncloud, known by their host or path alone: never a folder listing, and a nextcloud or owncloud share's `/download` link | `service`, `cloud_download` |  |
| `src/source/doi.rs` | DOIs, routed by the host doi.org names, never by their prefix | `Doi::locate` |  |
| `src/source/invenio.rs` | invenioRDM records on zenodo.org, read in zenodo's own answer form, or on another install by host and id, with the MD5 each states for every file; a record page or DOI page on another host known by one request for the record there | `Record` | `Record::resolve`, `Record::recognized` |
| `src/source/figshare.rs` | figshare articles, optionally at a version | `Article` | `Article::resolve` |
| `src/source/dataverse.rs` | datasets on any dataverse install, by host and persistent id | `Dataset` | `Dataset::resolve` |
| `src/source/dataverse/version.rs` | published versions and the original files their checksums describe | `Version` | `Answer::listing`, `Version::listing` |
| `src/source/dataverse/file.rs` | one file named by its page link, at a published version | `resolve` |  |
| `src/source/dryad.rs` | dryad datasets at one version, listed page by page with the MD5 or SHA-256 dryad states; anyone may list them, but a download needs an API account | `Dataset` | `Dataset::resolve`, `refused_download` |
| `src/source/mendeley.rs` | mendeley data at one published version, through the public API its own site reads: folder paths, files read in parts up to the count `Response.total` gives, and the 200 answer that holds an error; no key goes to mendeley | `Dataset` | `Dataset::resolve` |
| `src/source/osf.rs` | OSF projects and components (nodes) by their short id, and the expiry of their storage links | `Node` | `Node::resolve`, `expiry_check` |
| `src/source/osf/walk.rs` | OSF storage walked folder by folder, with the versions that fix each file's bytes | `files` | `Entry` |
| `src/source/hf.rs` | hugging face dataset, model and space repositories, downloaded through `/resolve/<commit>/` | `Repo` | `RepoKind` |
| `src/source/hf/listing.rs` | a repository listed at one commit, its access checked when it is gated | `Repo::resolve` |  |
| `src/source/hf/revision.rs` | what a revision points at: its commit, whether the repository is gated, and its tags | `Repo::revision` | `Info` |
| `src/source/hf/tree.rs` | the files at one commit, read from the tree API page by page | `Repo::tree` |  |
| `src/source/kaggle.rs` | kaggle datasets by owner and name, and competitions by name, downloaded one file at a time | `Dataset`, `parse` |  |
| `src/source/kaggle/listing.rs` | a dataset at one version, its files read page by page | `Dataset::resolve` |  |
| `src/source/kaggle/competition.rs` | competition files, for a signed-in account that accepted the rules | `Competition` | `Competition::resolve` |
| `src/source/ena.rs` | ENA runs by run, experiment, sample or study accession; one kind of file per reference, FASTQ unless it names submitted or SRA files; the count asked before the report, which has no pages; runs under controlled access left out | `Accession` | `Files`, `Accession::resolve` |
| `src/source/ia.rs` | internet archive items from archive.org's metadata api, with the size and MD5 it states for each file, leaving out the files an item keeps private and archive.org's own records of it | `Item` | `Item::resolve` |
| `src/source/ahead.rs` | requests a walk of folders asks before their turn, a few at once, read back in the order it asked them | `Ahead` | `Ahead::ask`, `Ahead::next`, `Ahead::meanwhile` |
| `src/source/geo.rs` | GEO series, samples and platforms from the folder indexes of NCBI's file server, read to at most 64 folders, with no stated hash and sizes only from a series' `suppl/filelist.txt`; where NCBI refuses a listing, the files GEO names alike for every accession, each kept once it serves their first byte; the spacing NCBI's hosts ask for, which its descriptor gives the network | `Accession` | `Accession::resolve`, `spacing` |
| `src/source/arxiv.rs` | arXiv papers by id, version and pasted link, months and categories' months; the mirror lookup; the pace arXiv's hosts share, which its descriptor names | `parse`, `Paper` | `Id`, `search`, `SPACING`, `PACED_AS` |
| `src/source/arxiv/paper.rs` | one paper at its newest version or the one named: its title, license and withdrawal, and its pdf from the mirror or export.arxiv.org | `Paper::resolve` |  |
| `src/source/arxiv/month.rs` | a month from the mirror's folder, and a category's month paged from the API, joined with the mirror, withdrawals left out | `Month` | `Month::resolve` |
| `src/source/arxiv/feed.rs` | arXiv's answers: the API's atom feed and the OAI-PMH record of a paper | `ask`, `record` | `Entry`, `Page`, `Record`, `search` |
| `src/source/s2.rs` | semantic scholar papers by any id its API takes; its search; the pace of its API, with a key or without; refusals naming the key or the account | `parse`, `search`, `spacing_now` | `answer`, `busy` |
| `src/source/s2/dataset.rs` | a release's dataset: its name, description and license from the release, its files from the links the API gives a key, each kept by its name; a stable link's fresh signed link; S3's word that a link expired | `Dataset`, `Relink` | `expired`, `expired_answer` |
| `src/source/s2/paper.rs` | one paper's open-access pdf, its license and DOI; an arXiv paper through the arXiv source; a paper without a pdf refused with its page | `Paper` | `Paper::resolve`, `license`, `Answer` |
| `src/source/dandi.rs` | DANDI dandisets at a published version or the draft, with the SHA-256 DANDI states | `Dandiset` |  |
| `src/source/openneuro.rs` | OpenNeuro snapshots through its GraphQL API, large files from its S3 bucket | `Dataset` |  |
| `src/source/github.rs` | github release files at a tag or the newest, with the SHA-256 github states; a rate limit worded by whether a key went, and a missing release told from a private repository | `Release` | `Release::resolve`, `limited`, `hidden` |
| `src/source/gitlab.rs` | gitlab release links on gitlab.com or another server, `gitlab://<host>/...`, at a tag or the newest, each downloaded from its own address, since gitlab.com answers a program with a warning page for a link to another host | `Release` | `Release::resolve`, `hidden` |
| `src/source/git.rs` | a folder of a github or gitlab repository, from the link a browser shows, at the commit its branch, tag or commit names, which data.lock pins; each file by its own link at that commit, git-lfs files as their bytes, git's links left out by name | `Folder` | `Folder::resolve`, `Held`, `Listed` |
| `src/source/drive.rs` | google drive links: files from drive's download host, items shared with an account through its api | `Item`, `fetch_plan` | `Item::resolve` |
| `src/source/drive/link.rs` | an open link, found to be a file or a folder by drive's redirect | `Item::opened` |  |
| `src/source/drive/folder.rs` | shared folders, read from the page drive embeds them in, one request per subfolder | `list` |  |
| `src/source/drive/page.rs` | the pages drive sends instead of a file: the virus-scan confirmation and its refusals | `divert` |  |
| `src/source/drive/html.rs` | the little HTML reading drive's pages need, and the character references GEO's folder indexes write | `between`, `text` | `attribute`, `unescape` |
| `src/source/drive/private.rs` | items shared with an account, read through drive's api once a page refused them | `refused`, `list` | `opened`, `search`, `about`, `file` |
| `src/source/dropbox.rs` | dropbox shared links, fetched with `dl=1`; a shared folder arrives as one zip | `Link` | `Link::listing`, `fetch_plan` |
| `src/source/bucket.rs` | S3, S3-compatible, google cloud storage and azure buckets and prefixes, unsigned until a listed bucket refuses; refusal messages and version links | `Bucket`, `Prefix` | `Store`, `Bucket::resolve`, `with_version`, `unversioned` |
| `src/source/bucket/s3.rs` | S3's `ListObjectsV2`, following a bucket to its region | `list` |  |
| `src/source/bucket/gcs.rs` | google cloud storage's JSON object list | `list` |  |
| `src/source/bucket/azure.rs` | azure's `List Blobs`, with a SAS only for a container `azure_containers` lists | `list` |  |

## auth

a key lives where the source's own tools keep it, so one key serves both. `net` decides which requests carry one, as [network](network.md#trust-boundaries) describes.

| file | owns | start at | other items |
|---|---|---|---|
| `src/auth.rs` | accounts at the sources: which key each takes, where it is kept, how to check it and how to get one, and how a message names a key, by where it comes from | `Account`, `credentials` | `Origin::named` |
| `src/auth/store.rs` | keys for sources whose tools keep no file: the system's credential store, or a private file the person agreed to, and the lock every change to them or the `.netrc` holds | `read`, `save`, `hold` |  |
| `src/auth/netrc.rs` | `.netrc`, which curl, wget and python's requests also read | `read`, `save` |  |
| `src/auth/cookies.rs` | cookies a person signed in with, from a cookies.txt file or a browser's profile, and which a host takes: its domain's, unexpired and sendable, the rest named with why | `netscape`, `pick`, `Browser` | `Picked`, `Left`, `Why`, `Read`, `covers` |
| `src/auth/cookies/sqlite.rs` | a read-only reader of the SQLite files browsers keep cookies in: one table's rows, from the file and the committed pages of its write-ahead log, with no lock and no SQL, read again when the browser started a new log while they were read | `Database` | `Value`, `Broken`, `columns` |
| `src/auth/cookies/chromium.rs` | the cookies of chromium's browsers on linux and macos: their profiles, the key each keeps in the secret service or the keychain, and AES-128-CBC values behind the domain's SHA-256 | `read`, `Chromium` | `BROWSERS`, `derive`, `file` |
| `src/auth/cookies/firefox.rs` | firefox's `cookies.sqlite` in the profile it used last or the one named, its expiry in seconds or milliseconds by schema, containers left apart | `read`, `file` | `roots` |
| `src/auth/kaggle.rs` | kaggle's credentials, where the kaggle CLI keeps them, sent to kaggle's API alone | `find`, `credentials` | `locate`, `pasted`, `config_folder`, `HOST` |
| `src/auth/site.rs` | a website's own credential, a token, a header or cookies, kept in the key store under `site:<host>`, and an installation's key, as dataverse's, saved the same way in the header its source names or given by a variable; the header names it refuses | `Saved`, `sites` | `host`, `header_name`, `find`, `save`, `forget`, `from_variables`, `keyed`, `key_command` |
| `src/auth/aws.rs` | AWS keys from the environment, the shared profile files or the program a profile names, bound to an endpoint: an S3-compatible one gets them only where the AWS settings say | `find` | `Identity`, `Source` |
| `src/auth/aws/program.rs` | a profile's `credential_process`, or the AWS CLI's `configure export-credentials`, run by full path without a shell and read as version 1 JSON | `Program` | `Issued`, `words`, `installed` |
| `src/auth/azure.rs` | azure storage's SAS and account key, where the az cli reads them, kept to one account, or the sign-in `AZURE_TOKEN_CREDENTIALS` chooses: the az cli's token or this machine's managed identity; what `fetchloom auth` lists of them | `find` | `Storage`, `AccountKey`, `SignIn`, `Token`, `cli_token`, `describe` |
| `src/auth/azure/container.rs` | azure storage's names as the settings write them: accounts, containers and the SAS an entry of `azure_containers` may carry, which never shows | `AzureContainer`, `Sas` | `is_account`, `is_container`, `account_of` |
| `src/auth/google.rs` | google's application default credentials, where google's own libraries look, the grant a token request sends, and the token in the answer | `find` | `Credentials`, `Token`, `grant`, `answer` |
| `src/auth/oauth.rs` | a token endpoint's answer, as google's and azure's metadata service give it: a bearer token a header can carry and how long it lives, or what the endpoint said when it gave none | `bearer`, `said` |  |
| `src/auth/process.rs` | a program that prints a credential: no shell, stdout read up to 64 KiB, stderr never | `printed` | `Ran`, `said` |
| `src/auth/lease.rs` | a credential that expires, such as a google token or a program's AWS keys, held until shortly before it does, or for the run when it never does, with one fetch for every caller that needs a new one at once | `Lease` | `get`, `forget` |

## net

[network](network.md) explains the download pipeline, retries, pacing and which requests carry a credential.

| file | owns | start at | other items |
|---|---|---|---|
| `src/net.rs` | the run's network: lazy clients, redirect policy, concurrency, and which credential a request carries, marking an answer one went with on any hop | `Net`, `Options` | `Wire`, `Credential`, `Carried`, `Offline`, `Splitting`, `Split`, `send_on`, `permit`, `pace_holding` |
| `src/net/api.rs` | small answers read whole and bounded, such as listings and metadata; `Api::get_once`, one try with no retry and no wait for a host's rate limit, for a hint a person can do without; `Api::get_with`, a GET with extra headers | `Api`, `Response` | `json`, `text` |
| `src/net/api/memo.rs` | bounded reuse of metadata answers within a run, and one request shared by callers that ask at once | `Memo` | `Key`, `Flight`, `Claim` |
| `src/net/cookies.rs` | the cookie jar every client of a run sends from, and one of its own for each site with a saved credential, which only that credential's requests send; its generation keeps memoized answers apart | `Cookies` |  |
| `src/net/site.rs` | which requests carry a website's saved credential: its own host and port, over https or plain http that no proxy carries to this machine or an allowed origin, on the first origin alone, cookies by their path, secure flag and expiry; the refusal that names it | `Site`, `Net::carries` | `Sites`, `Sent`, `Cookie`, `cookie_header` |
| `src/net/download.rs` | one file into the cache: a cache hit, else a resumed or fresh download, retried, every byte hashed on its way to disk and checked against what was expected; `Fetch` asks, `Fetched` is the checked result | `download`, `Fetch` | `Expect`, `Fetched`, `Origin`, `Event`, `Resumable` |
| `src/net/download/split.rs` | one large file over several ranged streams, a stream added only while it makes the whole faster, the last verdict checked once over a late window | `split` | `Job`, `Board`, `Share`, `Streamed` |
| `src/net/download/probe.rs` | whether a link still serves a file: one request for its first byte through a download's path, its sign-in, signing, slots, pacing, retries, redirects and page walks, reading at most that byte | `Net::probe` | `Probed` |
| `src/net/endpoint.rs` | the mirror of huggingface.co `HF_ENDPOINT` names: where a request for huggingface.co goes instead, and the huggingface.co link a mirror's link stands for | `Endpoint` |  |
| `src/net/estimate.rs` | how long downloads should take before any starts: a pure function of each host's files and bytes, its remembered speed, its source's pacing and the job limits, and its rounded words | `time` | `Host`, `Speed`, `Limits`, `Time`, `Total` |
| `src/net/speeds.rs` | what this machine remembers of each host's speed, from the transfers a run makes, smoothed over recent runs in a small file of fetchloom's state folder | `Speeds`, `Memory` | `Run`, `smoothed` |
| `src/net/headers.rs` | the headers downloads read: lengths, ranges, validators and `Content-Disposition` file names | `file_name`, `validators` | `if_range`, `changed`, `range_start`, `range_end` |
| `src/net/failure.rs` | which failures get another try, and how long to wait | `classify`, `Failure` | `Retry`, `retry_after` |
| `src/net/opened.rs` | when a request's connection opened, from a layer under reqwest's connector, so the wait for its answer counts from then | `Opening` | `Watching`, `answer_by` |
| `src/net/pace.rs` | how often a host lets fetchloom ask, from its rate-limit headers or a spacing such as NCBI's, longer after it refuses for load, and which waits get a line | `Paces` | `Limit`, `Hold`, `Ticket`, `admit`, `heard`, `answered`, `pause`, `busy`, `told` |
| `src/net/rate.rs` | the one byte budget every response in a run shares | `Rate` | `read`, `throttle` |
| `src/net/relink.rs` | links a source gives only for a while: a fresh one by the stable link data.lock keeps, asked again once when it expired, and during a download only while it holds no slot | `Net::relinked`, `Net::refreshed` |  |
| `src/net/rules.rs` | what sources say about requests to their hosts, as hooks the network calls without knowing any source: a source's refusal of a download, the account a refusing host belongs to, and drive's listing and file names | `Rules` | `Asking` |
| `src/net/unkeyed.rs` | the repositories a run asks without a key for files their source shows to a key alone: the first request for one goes alone, and its answer holds for the rest, a refusal refusing them unasked | `Unkeyed` | `Turn`, `First` |
| `src/net/address.rs` | where a request may go: private addresses only for origins a person typed, named as a mirror or listed in `allowed_origins`; DNS; and proxies with the variables that name them | `Reach`, `Proxies` | `Typed`, `Resolver`, `is_private`, `named` |
| `src/net/address/reach.rs` | whether the proxy carrying a request can be reached, so a dead proxy is named within seconds | `Proxies::carrier` | `Carrier`, `unreachable`, `watch`, `reached` |
| `src/net/s3.rs` | S3 buckets as the settings and links name them, and which S3 requests go signed, with which keys and region; a refusal's words by how the request went | `Signing`, `Bucket` | `Located`, `Signer`, `Keyed`, `with_version`, `unversioned` |
| `src/net/sign.rs` | AWS signature version 4: the canonical request and the authorization header, on `hmac` and `sha2`, so the secret itself is never sent | `authorization` | `Keys`, `Scope`, `Request`, `canonical`, `amz_date` |
| `src/net/google.rs` | which requests carry a google token: listed buckets once refused, and the drive requests `drive` lets through; and the token request | `Google` | `Located`, `Bearer`, `Authorized`, `google_token`, `post_grant` |
| `src/net/google/drive.rs` | which drive api requests carry a token: items `drive_folders` lists and what google lists inside them | `Drive` |  |
| `src/net/google/machine.rs` | this machine's service account and its tokens from google's metadata server at 169.254.169.254, through a client of its own | `Net::machine_account`, `Net::machine_bearer` |  |
| `src/net/azure.rs` | which azure blob requests carry a SAS, a key's signature or a token, never after a redirect | `Azure` | `Located`, `Sent`, `Blobbed` |
| `src/net/azure/shared_key.rs` | azure's shared key signature; the key is never sent | `authorization` |  |
| `src/net/azure/identity.rs` | the managed identity's token from 169.254.169.254, through a client of its own | `Net::identity_token` |  |
| `src/net/metadata.rs` | one ask of a cloud's metadata service at 169.254.169.254 through a client of its own, given up after its wait: a second for the first ask of a run | `Net::ask_metadata`, `Unheard` | `FIRST`, `CONNECT` |
| `src/net/roots.rs` | the one TLS configuration every client of a run shares on linux: the system's roots, read once, else the mozilla roots fetchloom carries, and an error when `SSL_CERT_FILE` or `SSL_CERT_DIR` names unreadable ones | `tls` |  |

## mirror

a run asks its mirrors before any source and checks every file one gives against its pin; [cache](cache.md#copies-from-mirrors) covers the copies.

| file | owns | start at | other items |
|---|---|---|---|
| `src/mirror.rs` | the layout folder and web mirrors share; `Mirrors`, the mirrors a run asks in order and whether it may ask nothing else; `Wanted`, a pinned file asked of them; nothing a mirror gives is trusted | `Mirrors`, `Location` | `Wanted` |
| `src/mirror/folder.rs` | a mirror on a disk this machine reads, its files copied and never linked; `Target` writes one for `push`, checking each file before it takes its name, and `There` is what a mirror holds already | `probe`, `Target` | `Item` |
| `src/mirror/s3.rs` | a mirror in an S3 bucket below a key prefix: read as a web mirror is, signed as for a listed bucket; `Pusher` writes one for `push`, a HEAD then a PUT S3 checks against the file's SHA-256, or parts past 5 GiB | `probe`, `Pusher` | `Top` |
| `src/mirror/web.rs` | a mirror on a web server: files through the download pipeline, marker and trees read whole up to 64 MiB | `probe`, `object` |  |

## cache

most files here add methods to `Cache`. [cache](cache.md) gives the layout and when an object may be trusted.

| file | owns | start at | other items |
|---|---|---|---|
| `src/cache.rs` | the root layout and object lookup: one read-only file per object named by its SHA-256, plus URL and MD5 records and files imported from a person's folder | `Cache`, `Cache::find` | `Stored`, `Imported`, `Validators`, `UrlRecord`, `verify`, `write_hint`, `import_file`, `link_object` |
| `src/cache/partial.rs` | unfinished downloads: the bytes so far, their record and a lock keeping each to one process; never opened through a link, made and removed through a handle on their folder | `Cache::claim`, `PartialWriter` | `Claim`, `Partial`, `Folder` |
| `src/cache/folder.rs` | a cache folder held open from the cache's root without following a link, and the files made, read, renamed and removed through it; by path on windows | `Folder` | `open`, `existing`, `check`, `replace` |
| `src/cache/sharing.rs` | what the group a cache or a folder mirror is shared with, a setgid root it may write, gets of each folder and file a run makes there: what the owner has, as far as the root gives the group, whatever the umask, and never anything for others; and how a folder closed to that group is opened | `Sharing` | `Sharing::of`, `share`, `share_folder`, `share_file`, `make_folders`, `opening` |
| `src/cache/partial/hashing.rs` | ordered prefix hashing, inline or on another thread behind a bounded queue, so disk writes go on while earlier bytes are hashed | `HashPipe` | `update`, `range`, `sha256_so_far`, `finish` |
| `src/cache/partial/hashing/lanes.rs` | the optional MD5 lane, which shares a batch's bytes | `Lane` |  |
| `src/cache/deferred.rs` | finished downloads that take their names only after a flush covers them, one flush per group on linux | `Cache::defer_downloads`, `Finished` | `Cache::publish_downloads`, `Cache::publish_due`, `Cache::publish_download_of` |
| `src/cache/object.rs` | objects written in one go, as archive members or mirror copies: sealed read-only in `tmp/`, hashed and flushed before publishing, in batches; clones or copies of files other programs keep | `NewObject`, `Batch` | `Sealed`, `Copied`, `batch_in`, `clone_from`, `copy_from`, `seal`, `publish`, `copy_in`, `holds_pinned`, `syncfs_reports_errors` |
| `src/cache/held.rs` | the cache-wide lock: runs hold it shared, `cache gc` exclusive | `Cache::hold` | `Access` |
| `src/cache/staging.rs` | archive staging folders, whose locks tell a live writer from a killed run | `Cache::staging`, `Staging` | `Cache::sweep_staging` |
| `src/cache/unpacked.rs` | what each archive unpacked to, its member list and stable tree identity, keyed by its SHA-256 or a split archive's parts | `Cache::record_unpacked`, `tree_hash` | `Member`, `parts_key`, `Cache::record_tree_bytes`, `Cache::unpacked`, `Cache::holds_unpacked` |
| `src/cache/imported.rs` | lists of the objects imports put in the cache, which no source can give back, so gc counts them apart and asks before `--now` frees them | `Cache::mark_imported`, `Cache::imported` | `Cache::forget_imported` |
| `src/cache/changed.rs` | objects found changed, remembered after repair so projects can check their old hardlinks | `Cache::mark_changed`, `Doubt` | `Cache::trusted`, `Cache::mark_replaced`, `Cache::changed` |
| `src/cache/blobs.rs` | the object a download brought for each blob of a git repository, kept as a url record under the repository and the blob's id, standing for the blob while the object's bytes still are it, or, in a cache only this user writes, while the object is intact and undoubted | `Cache::remember_blob`, `Cache::blob_record` | `Cache::holds_blob`, `Cache::blob_marks`, `Cache::recorded_blob_stands` |
| `src/cache/keyed.rs` | the objects a key of this machine came with, marked before they take their names, which push and the web archives read; gc drops a mark with its object | `Cache::mark_keyed`, `Cache::is_keyed` | `Cache::forget_keyed_reporting` |
| `src/cache/upkeep.rs` | the projects that use the cache, scans, verification and gc, and how each project uses the objects it needs | `Cache::register`, `Needed` | `Use`, `Supply`, `Freed`, `Checked`, `Cache::scan_objects`, `Cache::sweep_with_stop`, `sweep_results`, `Cache::verify_scanned`, `Cache::free_input` |
| `src/cache/urls.rs` | what each link served last: records appended to 16 shards with an index of where each starts, found by a run's first read of a shard's index, and written again by gc | `Shards::find`, `Shards::save` | `Shards::rewrite`, `SHARDS` |
| `src/cache/failure.rs` | the filesystem failures inspection and cleanup keep to report | `Failure` |  |

## archive

[archives](archives.md) gives the checks every member passes before it is published.

| file | owns | start at | other items |
|---|---|---|---|
| `src/archive.rs` | archives unpacked into the cache member by member, refused whole if anything is unsafe: which files are archives (`Packed`), documents that are zips inside, as `.xlsx` and `.npz`, kept whole; the expansion `Limits`; the member tree (`Unpacked`); and the next step for an archive left packed | `unpack`, `Limits` | `Unpacked`, `Skipped`, `System`, `by_name`, `unsupported`, `stem`, `unpack_cached`, `unpack_cached_parts`, `unpack_elsewhere`, `unpack_inner`, `join_elsewhere` |
| `src/archive/detect.rs` | an archive's format from its first bytes, whatever its name says; a rar is told apart as unsupported | `detect` | `Format`, `Detected` |
| `src/archive/input.rs` | an archive's bytes as every reader takes them: one file, or a split archive's parts read in order with one file open; buffered, seekable and metered for zip and 7z | `Input` | `Joined`, `Source` |
| `src/archive/parts.rs` | split archives, rar volumes and spanned zips, found by their names; only split archives are joined, the others stay packed | `split` | `Split`, `Volumes`, `whole` |
| `src/archive/guard.rs` | one guard per archive: every name checked, entries counted, every byte written metered against the limits, and cancellation | `Guard` | `Meter`, `entry`, `copy`, `check_stopped` |
| `src/archive/names.rs` | member names made portable, checked, and compared as disks compare them to catch collisions | `Names` | `Named`, `add` |
| `src/archive/zip.rs` | zip through its central directory, every entry checked before the first byte is written | `unpack` |  |
| `src/archive/zip/directory.rs` | bounds on central-directory work before the decoder reads it | `check` |  |
| `src/archive/tar.rs` | tar, plain or compressed, read in one pass with its decompressors | `unpack` | `decompressed` |
| `src/archive/sevenz.rs` | 7z: header limits, encryption and link checks, and decoding a block at a time with the memory the limits allow and no password | `unpack` |  |
| `src/archive/store.rs` | writer threads storing members while one thread reads: queues, staging, and publication only once the whole archive passed | `store_all`, `Writers` | `keep`, `publish_all` |
| `src/archive/store/stream.rs` | bounded reusable buffers between a large member's decoder and its writer | `channel` | `Sending`, `Receiving` |
| `src/archive/shards.rs` | numbered tar shards that webdataset loaders read packed, and the hint to keep them so | `shards` | `Shards`, `hint` |
| `src/archive/single.rs` | single compressed files `decompress` unpacks: the name each decompresses to, refused when no file may take it, and one file decoded through the archive guard, recorded under a key that names it | `decompress_cached`, `decompressed_name` | `Decompressed`, `Left` |

## plan, place and volume

`plan` decides where each pinned file goes and `place` does the filesystem work; [placing](placing.md) explains each action.

| file | owns | start at | other items |
|---|---|---|---|
| `src/plan.rs` | where every pinned file lands: destinations expanded, clashes found before anything is written, names compared as a disk that ignores case does | `Plan`, `Target` | `Patterns`, `folder`, `from_cache`, `inputs`, `foresee`, `expand`, `unpacked_paths`, `check` |
| `src/place.rs` | the filesystem work that fills destinations: reflink, else hardlink, else copy, and copies made durable | `Placer`, `Method` | `Order`, `Unlinked`, `place_all`, `relink_all`, `copy_file`, `move_aside`, `move_back`, `batches_copies`, `flush_copies`, `run_all`, `run_coarse`, `run_hashes`, `Opened` |
| `src/place/parents.rs` | on unix, directory handles that keep later path swaps out of placement | `Parents` |  |
| `src/place/parents_windows.rs` | the windows twin: folder handles that deny deletion while placement uses their paths | `Parents` |  |
| `src/place/schedule.rs` | a cap on concurrent changes to one folder's entries, apart from the worker ceiling | `Folders` |  |
| `src/place/synced.rs` | folders onedrive, dropbox, icloud drive or google drive keep in sync, where files are copied rather than linked, each folder's client found once a command | `client`, `client_of` | `remember` |
| `src/volume.rs` | what a volume allows: hardlinks, which FAT32 and exFAT lack, and the safe removal of read-only files, which they refuse on windows | `Volume` | `replace`, `remove`, `remove_hardlink`, `can_hardlink`, `is_plain`, `create_hidden` |
| `src/volume/stall.rs` | the watch on links and renames that windows never finishes, as when ReFS deadlocks, which ends the run with what is stuck | `naming` | `when_stalled` |
| `src/volume/fresh.rs` | the second look a network drive's client needs: after the server says a name exists, a folder is opened afresh before its absence stands, since an NFS client keeps a missing name for 30 s | `symlink_metadata` | `folder`, `held` |

## output

[output](output.md) covers which stream carries what, the palette and terminal fallbacks.

| file | owns | start at | other items |
|---|---|---|---|
| `src/output.rs` | everything fetchloom prints: the answer on stdout and the story and errors on stderr | `Output` | `Level`, `Document`, `Problem`, `step`, `done`, `warn`, `answer`, `report`, `document`, `verb_line` |
| `src/output/help.rs` | help text wrapped to the terminal's width, colored and written to stdout | `help`, `help_text` | `wrap_help`, `pinned_title` |
| `src/output/ask.rs` | questions put to a person at the terminal, each key read as it is typed so ctrl-c cancels at once, and a typed line masked once entered | `Output::ask_yes_no`, `Output::ask_text` | `Output::confirm`, `Output::read_hidden`, `typed_line`, `masked` |
| `src/output/json.rs` | the JSON document a command prints, held in buffers of at most 1 MiB and written with every character past ASCII escaped | `encoded`, `Pieces` | `Ascii` |
| `src/output/style.rs` | what the terminal can show, decided once at start: color, unicode, links, and `FETCHLOOM_COLORS` | `Style`, `Palette` | `ColorChoice`, `detect`, `stdout_color` |
| `src/output/progress.rs` | progress while work runs: byte bars, waits, the steps before a command's work and item counts, as bars on a terminal a person watches and plain lines now and then anywhere else; an import's bars, which join only once the command has lasted a second | `Bar`, `Ticker` | `Wait`, `Setup`, `Joining`, `start`, `advance`, `sized` |
| `src/output/picker.rs` | the arrow-key dataset choice and its cancellation, and the numbered choice of accessible output | `choose` | `numbered`, `selection_key`, `row` |
| `src/output/fit.rs` | lines wrapped to the terminal, and help examples continued as a shell reads them | `fit` | `example`, `MARK` |
| `src/output/raw.rs` | a question's hold on its terminal: raw from before the prompt until the answer, so no typed key is echoed, and put back on every way out | `question` | `release` |
| `src/output/warning.rs` | each warning's `kind`, which `--json` names so a script can act without reading words, held to the JSON reference by a test | `Warning` | `Warning::name` |

## primitives

every layer shares these small types and limits; [primitives](primitives.md) gives their rules.

| file | owns | start at | other items |
|---|---|---|---|
| `src/digest.rs` | typed digests: SHA-256, the identity of a file, and MD5, which is checked but never trusted as one; incremental hashing, and a large file's reads a block ahead of its hash on a second thread while it hashes alone or is one of its batch's two largest | `Sha256`, `Hasher` | `Md5`, `from_hex`, `of_reader`, `sha256`, `read_ahead`, `taken_ahead`, `Hashing`, `Queued`, `largest` |
| `src/name.rs` | names windows and linux can both store: suggested names, path checks, dataset names, typo suggestions, alias folding, and `folder/name` as listings write it | `sanitize`, `fold` | `dataset_name`, `title_name`, `reference_name`, `escapes`, `metadata`, `unstorable`, `closest`, `joined` |
| `src/glob.rs` | `select` and `exclude` patterns, matched against a whole path inside a dataset | `Glob` | `Glob::new`, `matches`, `is_top_level_only` |
| `src/units.rs` | one way to write sizes, rates, durations, counts, lists and paths everywhere: lists of names cut to the first few, and sizes typed as `512M` read back | `size`, `duration` | `rate`, `speed`, `count`, `clip`, `clip_middle`, `grouped`, `listed`, `some_of`, `bytes` |
| `src/reuse.rs` | other tools' caches read in place: where hugging face's and kagglehub's are, what a pin's link says of where they keep it, and a scan of reuse folders by size that follows no link | `Folder`, `Known` | `located`, `defaults`, `known`, `in_hugging_face`, `in_kagglehub`, `scan`, `removable` |
| `src/settings.rs` | every setting, read once at start with where it came from: variable, settings file, `resources` level, machine or default | `Settings` | `File`, `Set`, `Origin`, `read`, `defaults`, `hash_batches` |
| `src/settings/edit.rs` | one key of the settings file set or unset in place: the value read by the file's own reader first, comments and other keys kept, the file replaced in one step with its permissions | `set`, `unset` | `Changed`, `overridden` |
| `src/settings/resources.rs` | `resources` levels: what lean, default and max give the knobs they derive from the machine, and what a run spends once every knob is set, which `-v` says | `Level`, `Spending` | `Limits`, `limits`, `spending` |
| `src/machine.rs` | what the machine allows: processors, available memory (on linux inside cgroup limits and whether a cgroup holds it, on windows and macos as sysinfo counts it), open files, the processors online, and programs on PATH; the settings and state folders | `Machine` | `read`, `processors_online`, `state_folder` |
| `src/space.rs` | free space on the disk holding a folder, statvfs on unix and the volume list on windows, checked before a download starts; what that disk is formatted as, and the 4 GiB less one byte FAT32 holds in one file | `free` | `short`, `Filesystem`, `cache_holds`, `same_disk` |
| `src/threads.rs` | the optional ceiling on local worker groups, the scoped worker helper, and the logical CPU count read once a command | `Threads`, `scoped`, `available_parallelism` | `read`, `limit`, `archives`, `remember_processors` |
| `src/shown.rs` | which query names hold secrets, and links as messages and logs show them, every query value masked unless its name is known to be harmless | `Shown`, `mask_query` | `secret`, `depends_on_path` |
| `src/xml.rs` | a small XML reader for the answers of S3, azure and arXiv, without attributes, that refuses document type declarations | `parse` | `Element`, `unescape` |
| `src/account.rs` | an account at one source, or a login for one host: the plain data a refusal's `Need` names, whose keys `auth` finds, checks and names; the shape of each source's key, which its access descriptor names, and of an installation's key, saved as its host's | `Account` | `KeyShape`, `Account::key`, `PER_HOST_KEYS`, `per_host_key` |
| `src/error.rs` | failures with stable kinds, exit codes and advice, for people and scripts: details cut to the first few, a command's report so far, and the help for an answer only a newer fetchloom can read | `Error`, `Kind` | `FileFailure`, `exit_code`, `with_result`, `name`, `advice`, `details_up_to`, `with_report`, `report_answer`, `ISSUES` |
| `src/stop.rs` | cancellation every task shares, as an `Error` or, for work on files, an `io::Error`; the first ctrl-c asks every task to wind down and keep what it has | `Stop` | `ask`, `asked`, `is_asked`, `check`, `check_io` |
| `src/suggested.rs` | the commands hints name, carrying the folder a `-C` run worked in, and words quoted for a shell, read back as a shell reads them | `command`, `shell_word` | `set_directory`, `command_words` |
| `src/work.rs` | atomic counters of the work a run did, apart from output, which tests assert, `-v` prints and `--json` carries | `Work`, `Counts` | `Work::add`, `Work::counts` |

## tests

the cli tests run the real binary in a sandbox; [building and testing](../engineering/building-and-testing.md) says which to run.

| file | owns | start at | other items |
|---|---|---|---|
| `tests/cli/main.rs` | the cli test binary: one module per scenario file in `tests/cli/` |  |  |
| `tests/cli/support.rs` | the sandbox every cli test runs in: a clean folder, a private cache and home, and a server that answers with scripted bytes | `Sandbox`, `Server` |  |
| `tests/cli/support/command.rs` | a command with a deadline, whose failure shows its stderr and the end of its debug log | `Fetchloom` |  |
| `tests/cli/support/running.rs` | a command running beside its test, its stderr read as it comes | `Running` |  |
| `tests/cli/support/server.rs` | listeners and connections, stopped and joined with their test server | `ServerTask` |  |
| `tests/cli/support/programs.rs` | the fetchloom binary the tests run, and stand-ins for the tools it may find | `executable`, `program` |  |
| `tests/cli/support/project.rs` | the project most tests start from, a clone of it, and the helpers that read and bend a project's files | `added`, `clone` | `copy_tree`, `parts`, `tree_writable` |
| `tests/cli/support/mirrors.rs` | a project with a source, a folder or web mirror made from its cache, and clones that start cold | `project`, `mirror_of` | `cold`, `web_mirror_of` |
| `tests/cli/support/git.rs` | git as a person runs it in a sandbox, and a repository left conflicted by a merge | `git`, `git_ok` | `two_additions`, `run_without_git_settings` |
| `tests/cli/support/s3.rs` | a server that keeps objects as S3 does, for bucket mirrors | `S3` |  |
| `tests/cli/support/s3_pages.rs` | the pages an S3 listing answers with, for tests that script a public bucket | `s3_page`, `s3_listing` | `s3_stated` |
| `tests/cli/support/compressed.rs` | single files compressed as each decoder expects | `gz`, `bz2` | `xz`, `zst` |
| `tests/support/links.rs` | a folder that links to another, a junction on windows, shared by unit and cli tests | `link_folder` |  |
| `tests/support/paths.rs` | the workspace folder, shared by unit and cli tests | `workspace` |  |
| `tests/support/ports.rs` | an address where every connection is refused, shared by unit and cli tests | `Refusing` |  |
| `src/test_support.rs` | what unit tests of many modules share: a runtime to block on, an output that prints nothing, and objects to store in a cache and damage as a person's tools can | `block_on`, `plain_output`, `store` | `seal`, `rewrite`, `hardlinks`, `hold` |
| `tests/support/skips.rs` | a skip that fails instead where `FETCHLOOM_TEST_REQUIRE` names the missing capability | `skip` |  |
| `src/net/scripted.rs` | a local server that answers each connection with scripted bytes, and a client to reach it, for network unit tests | `serve`, `transport` | `redirects`, `heard` |
| `src/source/recorded.rs` | answers recorded from real services, replayed in source unit tests, and the real network the `live_` tests reach | `Recorded` | `on`, `fixture`, `changed`, `next`, `total`, `asked`, `answer`, `fail`, `echo`, `at_most`, `paths`, `live` |
| `src/source/conformance.rs` | the conformance suite every source adapter runs: a row per source and the properties each row holds on hostile answers | `rows` | `Subject`, `HANDED_OFF` |
| `src/archive/samples.rs` | archives built at test time, and a scratch cache to unpack them into | `Scratch` |  |
| `src/output/screen.rs` | a terminal that records what progress bars draw, for tests that wait on a drawn line | `Screen` | `records`, `text`, `shows` |
