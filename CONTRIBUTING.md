# Contributing to fetchloom

Thanks for helping. This page is the short version. The [developer guide](docs/dev/README.md) shows how to build fetchloom and run one test, maps the repository and holds the full gate.

## A ready-made setup

[Open a codespace](https://codespaces.new/nikhil-yn-aix/fetchloom), or run "Dev Containers: Reopen in Container" in VS Code on a clone. The container has the compiler, the gate's tools and the latest release, so `fetchloom` tries the released program and `cargo run --locked --` runs your change. GitHub bills a codespace to the account that opens it, after that account's free monthly hours.

## Before you start

- **Questions:** ask in [Discussions](https://github.com/nikhil-yn-aix/fetchloom/discussions).
- **Bugs and feature requests:** open an issue with its template. A bug report with the command, the output and `fetchloom --version -v` gets fixed fastest.
- **Security issues:** report them privately, as [SECURITY.md](.github/SECURITY.md) describes, never in a public issue.
- **Bigger changes:** open an issue first, so the shape is agreed before the work.

## The change loop

1. **Write the test first.** Put it at the lowest layer that shows the behavior, and watch it fail. Write a CLI test when the exit code, the output or the files on disk are the point. For a bug, break the fix once to check the test notices.
2. **Make the change, then widen the checks.** Run the one test, then its module, then the [full gate](docs/dev/README.md#the-full-gate). CI runs the same checks in its own lanes, on Linux, macOS and Windows; [testing and releasing](docs/dev/testing-and-releasing.md) says what runs where.
3. **Update the docs page that owns the behavior.** A changed command, setting or message changes its page in the same pull request.
4. **Measure a speed or memory claim.** Compare before and after on the same machine, as [performance](docs/dev/performance/README.md) describes, and keep the change only if it wins.
5. **Keep the boundaries.** [Decisions](docs/dev/decisions.md) records why things are shaped as they are. If your change moves one, say why.

## Pull requests

- A commit is one lowercase imperative line, such as `fix retry count on resume`.
- Fill in the pull request template, with each gate command and its result.
- [Style](docs/dev/style.md) is the one home of the rules for code, comments, tests, output and prose.
- Leave scratch files, reports and build output out of the commit.

Everyone taking part follows the [code of conduct](.github/CODE_OF_CONDUCT.md).
