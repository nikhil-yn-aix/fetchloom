# Stability

This page says what you can rely on from one release to the next while fetchloom is at 0.x, and what may change.

fetchloom's version is `0.x.y`. Before 1.0, a change that breaks a public interface bumps the middle number (0.1 to 0.2). A bug fix or an addition that breaks nothing bumps the last (0.1.0 to 0.1.1). The [changelog](https://github.com/nikhil-yn-aix/fetchloom/blob/main/CHANGELOG.md) says what a breaking release changes and what to do.

## What you can rely on within 0.1

- **`data.lock`.** It carries `version = 1`, and each fetchloom release reads only the versions it knows. Any addition to the format bumps that number, so an older fetchloom stops, says a newer one wrote the file and to update. It never calls such a lock damaged or tells you to delete it, since locking again could pin newer data.
- **`data.toml`.** Keys fetchloom doesn't know are an error. A key added later ships with the release that first reads it, and a project that uses one can say `required_version = ">=0.2"` so an older fetchloom stops with both versions named.
- **`--json`.** Every document has `schema`, which is `1`. A field keeps its meaning and type within a schema, and isn't removed. Fields can be added, so read the ones you need and ignore the rest.
- **Failure kinds and exit codes.** A kind such as `integrity.mismatch` keeps its name and [exit code](reference/exit-codes.md), and a name is never reused. Branch on kinds, not messages.
- **Commands, options, settings and variables.** What `--help` and the [reference](reference/README.md) list isn't repurposed in a patch release. A minor release may change it, and says so.
- **Printed addresses.** The docs addresses fetchloom prints in `--help` and in errors, such as `#links-need-one-drive`, keep working. An installed release prints them, so they can't move.

## What may change

- **Wording and layout.** Messages, colors, alignment and the order of lines can change in any release. Scripts read `--json`, never the screen.
- **Internals.** The cache folder, `.fetchloom/state` and the records inside them are for fetchloom alone, not for other tools to read. If fetchloom can't read its own state, it checks the files again; your pins aren't touched.
- **The Rust code.** fetchloom is a command, not a library.
- **Data sites.** fetchloom depends on web services it doesn't control. A site can change its API or remove a dataset, and fetchloom's code for that site can break until a release fixes it. Pinned bytes in a cache or mirror keep working.

## Where next

[Files](reference/files.md) says what `data.toml` and `data.lock` hold. [JSON output](reference/json-output.md) defines the fields.
