# Contributing

A change goes round a small loop. Start with the smallest test that shows the problem, then widen the checks only as far as the change reaches.

1. **Set up.** [The developer guide](docs/dev/README.md) builds fetchloom, runs one test and has a map of the repository, so you can find the code that owns the behavior.
2. **Write the test first.** Put it at the lowest layer that shows the behavior, and run it to watch it fail. A CLI test earns its place when the exit code, the output or the files left on disk are the point. For a bug, break the fix once to check that the test notices.
3. **Make the change, then run the gate.** Run the one test, then its module, then everything before you ask for review:

    ```sh
    cargo fmt --all -- --check
    cargo clippy --all-targets --locked -- -D warnings
    cargo clippy --release --locked -- -D warnings
    cargo test --locked
    python3 -m unittest discover -s python
    python3 -m unittest discover -s bench
    ```

    CI runs more, such as other systems and filesystems. [Testing and releasing](docs/dev/testing-and-releasing.md) says what runs where.
4. **Update the page that owns the behavior.** If a command, setting or message changes, change its docs in the same pull request.
5. **Back a speed or memory claim with a measurement.** Compare before and after on the same machine, as [performance](docs/dev/performance/README.md) describes. Keep the change only if it wins.
6. **Keep the boundaries.** [Decisions](docs/dev/decisions.md) records why things are shaped as they are. If your change moves one, say why in the pull request.

## How we write

[Style](docs/dev/style.md) covers code, comments, output and prose. The short version:

- Comments give reasons the code can't show, in one or two lines.
- A test never calls `env::set_var`. Read the setting once into a field and set the field.
- A test never asserts wall-clock time. Test the decision with fixed inputs.
- A commit is one lowercase imperative line under 60 characters, with no prefix. `fix retry count on resume` is the shape.
- Keep scratch files, reports and stale output out of the commit.

Fill in the pull request template's checklist. Everyone taking part follows the [code of conduct](.github/CODE_OF_CONDUCT.md). Report a security weakness privately, as [SECURITY.md](.github/SECURITY.md) describes, and never in a public issue.
