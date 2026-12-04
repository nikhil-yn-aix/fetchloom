# Commands

This page maps the 19 commands by what you want to do, and says where each one's flags live.

Flags aren't copied here. `fetchloom <command> --help` lists every flag of a command with an example, and `fetchloom --help` lists the options all commands share, such as `--json`, `--offline` and `-C`. `fetchloom help <command>` shows the same text, and also works for `cache gc`.

## Put data in a project

| You want to | Command |
|---|---|
| Add a dataset and download it | [add](add.md) |
| Fill the data folder from `data.lock` | [sync](sync.md) |
| Print where a dataset is, for a script | [path](path.md) |
| Drop one file for good, such as a bad sample | [exclude](exclude.md) |
| Take a dataset out | [remove](remove.md) |
| Free a dataset's space here, and keep it in `data.lock` | [drop](drop.md) |

## Keep it current

| You want to | Command |
|---|---|
| Write `data.lock` from `data.toml` without touching `data/` | [lock](lock.md) |
| See what is missing, edited or extra | [status](status.md) |
| Ask the data sites whether files changed or vanished | [audit](audit.md) |
| See what `data.lock` changed between commits | [diff](diff.md) |
| List the datasets and their files | [list](list.md) |

## Share and cite

| You want to | Command |
|---|---|
| Write SHA-256 sums, links or citations | [export](export.md) |
| Copy the pinned files to a folder or S3 mirror | [push](push.md) |

## Without a project

| You want to | Command |
|---|---|
| Download once, no `data.toml` | [get](get.md) |
| Find datasets by name | [search](search.md) |

## The machine

| You want to | Command |
|---|---|
| See the cache, free it, check it | [cache](cache.md) |
| See or change settings | [settings](settings.md) |
| Sign in for private data | [auth](auth.md) |
| Tab completion | [completions](completions.md) |
| Read about an idea or one command | [help](help.md) |

## Where next

[First project](../start/first-project.md) uses `add`, `sync`, `path` and `remove` in order. [Reference](../reference/README.md) has the settings, exit codes and JSON these commands share.
