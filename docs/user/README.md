# User guide

This is the map of the user docs: where to start, where to find how to do a task, and where to look something up.

## Start here

- [Install](start/install.md) puts fetchloom on your machine.
- [First project](start/first-project.md) adds a dataset, reads it from Python and takes it all back out.

## Understand it

- [How it works](concepts/how-it-works.md) explains `data.toml`, `data.lock`, the cache and sync, and when not to use fetchloom.
- [Cache and placement](concepts/cache-and-placement.md) explains where files live and why one drive matters.

## Follow a workflow

- [Workflows](workflows/README.md) has a complete path for each kind of person: a student, a lab, a CI job, a coding agent and more.

## Do a task

- [Add data](guides/add-data.md): links, data sites, your own files, picked files and archives.
- [Teams](guides/teams.md): git, merge conflicts, mirrors and a shared cache.
- [Clusters](guides/clusters.md): scratch disks, many jobs, no internet on nodes.
- [Poor connections](guides/poor-connections.md): what happens when the link drops, and resume.
- [Updating](guides/updating.md): move a dataset forward and review the change.
- [Scripts and CI](guides/scripts-and-ci.md): `--json`, exit codes, `--locked` and the GitHub Action.
- [Platforms](guides/platforms.md): Windows, macOS and drives that can't link.
- [Private cloud storage](guides/private-cloud-storage.md): S3, Google Drive and what fetchloom sends.

## Look something up

- [Commands](commands/README.md) has a page for each command. `fetchloom --help` lists the shared options, and `fetchloom <command> --help` lists that command's own.
- [Reference](reference/README.md) has settings and variables, exit codes, JSON, the files and every kind of reference.
- [Troubleshooting](troubleshooting.md) has the errors people meet most, and how to collect a debug report.
- [Stability](stability.md) says what 0.x promises.
- [Speed](speed.md) says what to expect on home and poor links.

## Where next

Starting out? [Install](start/install.md), then [First project](start/first-project.md).
