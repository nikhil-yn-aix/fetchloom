# Agents

Commands and rules that the code doesn't make obvious. [CONTRIBUTING.md](CONTRIBUTING.md) has the change loop.

## Commands

```sh
cargo build --locked
cargo test --locked --lib <module>::          # one module
cargo test --locked --test cli <module>::     # one CLI scenario file
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo clippy --release --locked -- -D warnings
cargo test --locked
python3 -m unittest discover -s python
python3 -m unittest discover -s bench
typos
uv run --locked --project docs-site python python/build_site.py   # builds the docs site
```

A filter that matches nothing still passes, so check the count of tests run.

## Rules

- Write a test that fails on the old code first, at the lowest layer that shows the behavior.
- Never call `env::set_var` in a test. Read the setting once into a field and set the field.
- Never assert wall-clock time. Test the decision logic with fixed inputs.
- Run by hand in a scratch folder, with `HOME` and `FETCHLOOM_CACHE` pointed inside it, never at the real cache.
- Stdout carries the answer and stderr carries the story. `--json` is one document on stdout, so don't print anything else there.
- Printed docs addresses (`site!` and `{SITE}` in `src/`) are kept by `python/check_site.py`. Don't rename a docs page that one points at.
- A change to behavior updates the page under `docs/` that owns it. Reference pages name only commands, settings and fields that exist.
- A speed claim needs an A/B measurement. Don't run the full benchmark without asking.
- Comments say why, in one or two lines.
- A commit is one lowercase imperative line under 60 characters, with no prefix or trailer.
- Leave no scratch files, reports or build output in the repository.

[Style](docs/dev/style.md) has the rest.
