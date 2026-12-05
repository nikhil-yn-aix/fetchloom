# Contributing

A change goes round a small loop. Start with the smallest test that shows the problem, then widen the checks only as far as the change reaches.

1. **Set up.** [The developer guide](docs/dev/README.md) builds fetchloom, runs one test and has a map of the repository, so you can find the code that owns the behavior.
2. **Write the test first.** Put it at the lowest layer that shows the behavior, and run it to watch it fail. A CLI test earns its place when the exit code, the output or the files left on disk are the point. For a bug, break the fix once to check that the test notices.
3. **Make the change, then run the gate.** Run the one test, then its module, then the full gate in [the developer guide](docs/dev/README.md#the-full-gate) before you ask for review. CI runs the same checks in its own lanes, where `cargo test --locked` becomes a nextest run of the same tests, and adds other systems and filesystems. [Testing and releasing](docs/dev/testing-and-releasing.md) says what runs where.
4. **Update the page that owns the behavior.** If a command, setting or message changes, change its docs in the same pull request.
5. **Back a speed or memory claim with a measurement.** Compare before and after on the same machine, as [performance](docs/dev/performance/README.md) describes. Keep the change only if it wins.
6. **Keep the boundaries.** [Decisions](docs/dev/decisions.md) records why things are shaped as they are. If your change moves one, say why in the pull request.

## How we write

[Style](docs/dev/style.md) is the one home of the rules for code, comments, tests, output, prose and commits. A commit message has the shape `fix retry count on resume`. Keep scratch files, reports and stale output out of the commit.

Fill in the pull request template's checklist. Everyone taking part follows the [code of conduct](.github/CODE_OF_CONDUCT.md). Report a security weakness privately, as [SECURITY.md](.github/SECURITY.md) describes, and never in a public issue.
