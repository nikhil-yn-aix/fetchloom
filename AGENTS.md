# Agents

Commands and rules that the code doesn't make obvious. [CONTRIBUTING.md](CONTRIBUTING.md) has the change loop.

## Commands

```sh
cargo build --locked
cargo test --locked --lib <module>::          # one module
cargo test --locked --test cli <module>::     # one CLI scenario file
uv run --locked --project docs-site python python/build_site.py   # builds the docs site
```

The full gate is in [the developer guide](docs/dev/README.md#the-full-gate); run it all before a pull request. A filter that matches nothing still passes, so check the count of tests run.

## Rules

- Write a test that fails on the old code first, at the lowest layer that shows the behavior.
- Tests never call `env::set_var` or assert wall-clock time, stdout carries the answer and stderr the story, and a commit is one lowercase imperative line. [Style](docs/dev/style.md) is the home of these rules.
- Run by hand in a scratch folder, with `HOME` and `FETCHLOOM_CACHE` pointed inside it, never at the real cache.
- Printed docs addresses (`site!` and `{SITE}` in `src/`) are kept by `python/check_site.py`. Don't rename a docs page that one points at.
- A change to behavior updates the page under `docs/` that owns it. Reference pages name only commands, settings and fields that exist.
- A speed claim needs an A/B measurement. Don't run the full benchmark without asking.
- Leave no scratch files, reports or build output in the repository.

[Style](docs/dev/style.md) has the rest.
