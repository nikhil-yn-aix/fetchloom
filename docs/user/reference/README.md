# Reference

This section holds exact facts: the files, settings, exit codes and JSON fetchloom reads and writes, and the Python and R helpers.

fetchloom prints this page's address from `--help`, to point at the helpers. **The Python and R helpers are on [Python and R](python-and-r.md).** Install them with `pip install fetchloom` and, for R, `remotes::install_github("nikhil-yn-aix/fetchloom", subdir = "r")`.

| Page | What it lists |
|---|---|
| [Python and R](python-and-r.md) | The helpers' functions, keywords, return values and errors |
| [Environment](environment.md) | Every setting and `FETCHLOOM_` variable, the proxy and credential variables, and which value wins |
| [Exit codes](exit-codes.md) | Each exit code, the error kinds behind it, and what to do |
| [JSON output](json-output.md) | The `--json` envelope, each command's result, and the warning kinds |
| [Files](files.md) | Every key of `data.toml`, and the format of `data.lock` |
| [Sources](sources.md) | Every kind of reference, how to write it, and what it needs |

For the flags of a command, run `fetchloom <command> --help`; [commands](../commands/README.md) says when to use each.

## Where next

[Commands](../commands/README.md) says when to reach for each command. [Scripts and CI](../guides/scripts-and-ci.md) puts exit codes and `--json` to work. [Stability](../stability.md) says what 0.x keeps steady.
