# Style

This page is a short guide to how we write docs, terminal output, code, comments and commits. It's a guide: when a good reason disagrees, say why in the pull request.

## Docs

Write for a researcher getting data, or a contributor opening the code for the first time. Start from something the reader already knows, then build. Explain *why* before the details of a constraint, and give a term its plain meaning the first time.

- Open each page with one plain sentence on what it's for, and end with a short "Where next".
- Keep each fact in one place and link to it from the others.
- Use short sentences and active voice, and a table when entries share fields.
- Say "data site" in user pages and "source" in dev pages and code.
- Skip hype, and words that judge difficulty ("simply", "easily").
- Copy every example from a real run. Never invent a hash, a verb or a message.
- Name a module or function exactly, so a reader can search for it. Leave per-file detail to the module's `//!` comment.
- Give a measurement its conditions: build, machine, filesystem, run count.

## Terminal output

stdout carries the answer and nothing else. stderr carries the story. One renderer (`src/output.rs`) owns streams, prompts, aligned verbs and progress, so a command's output goes through it. Keep the meaning readable without colour.

People read messages while something is going wrong, often not in their first language:

- Name the thing itself (`data.lock`, the cache folder), not a comparison.
- Say what happened, then what to do.
- Keep internal words (owner, claim, record, mark) out of messages.
- A cancel the person chose isn't an error. Say what was cancelled and that nothing changed.

## Code

Prefer whole-word names. `url`, `id`, `len` and `io` are familiar enough. A boolean reads as a statement (`is_offline`). Name a module for what it owns, never `utils` or `manager`.

A comment gives a reason, an outside constraint or a trap the code can't show. If it repeats the operation, improve the name or delete the comment. Write comments in lowercase, one or two lines, with no banners and no commented-out code. Put unfinished work in an issue.

```rust
// a second ctrl-c means now
```

Tests never call `env::set_var`: read a setting once into a field the test sets. Don't assert wall-clock time. Test the decision on fixed inputs, or count the work.

## Commits and pull requests

A commit message is one line, lowercase and imperative, under 60 characters, with no closing period, no prefix and no trailer. Name the change: `retry downloads that stall mid-file`. Keep commits small.

A pull request title says what changed. The body gives what and why in a few plain sentences. For a performance claim, include the measurement. Fill in the template's checklist and add nothing else.

## Where next

[Developer guide](README.md) has the build and the gate. [Testing and releasing](testing-and-releasing.md) covers tests.
