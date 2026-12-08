# settings

`settings` shows every setting with its value and where the value came from, and saves or removes one in your settings file.

Run it when fetchloom behaves oddly, to see which value is in effect. It reads the `FETCHLOOM_*` variables and the settings file, and changes nothing. The full list, with ranges and precedence, is in [Environment](../reference/environment.md). Here is the top of it:

```text
$ fetchloom settings
resources         default                  default        FETCHLOOM_RESOURCES
cache             ~/.cache/fetchloom       default        FETCHLOOM_CACHE
jobs              8                        default        FETCHLOOM_JOBS
host_jobs         4                        default        FETCHLOOM_HOST_JOBS
retries           4                        default        FETCHLOOM_RETRIES
timeout           30 s                     default        FETCHLOOM_TIMEOUT
…
```

The columns are the setting, its value, where it came from (`default`, `this machine`, `environment`, `settings file`, `command line` or a `resources` level) and the variable that overrides it.

Save a setting for every run of yours on this machine, and take it out again:

```text
$ fetchloom settings set timeout 3
      Saved timeout · not set → 3 · ~/.config/fetchloom/settings.toml
$ fetchloom settings unset timeout
    Removed timeout · 3 → not set · ~/.config/fetchloom/settings.toml
```

## Gotchas

- A `FETCHLOOM_*` variable beats the file. When one is set, `settings` shows `environment`, and `set` tells you the saved value is overridden.
- A value fetchloom would refuse isn't written. The error names the range or form it takes, and nothing is saved.
- A list, such as `mirrors`, takes several values separated by spaces or commas. They replace the whole list.
- A relative folder is taken from where you run `set`.
- On Windows, a `cache` folder outside your profile warns with `cache.foreign` while its permissions let other users change it. [Platforms](../guides/platforms.md#windows) shows how to make one private.
- `threads`, `split` and `accessible` show `variable only`: they have no settings-file key.
- `--no-config` leaves the file unread for one run. Comments and other settings in the file stay when you `set` or `unset`.
- Settings are per user, not per project. A project can't carry them in `data.toml`.

## Where next

[Environment](../reference/environment.md) lists every setting and variable. [Clusters](../guides/clusters.md) and [Poor connections](../guides/poor-connections.md) say which ones to change and why.
