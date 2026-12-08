# Let a coding agent fetch data

This page shows how to give a coding agent fetchloom, so it can find, add and locate datasets by reading fields, not guessing, and what it should ask you before it acts.

## What you have and what you want

You work with an agent that runs commands in your project. You want it to fetch data the same way every time, to stop and ask where the choice is yours, and never to spend your disk or your account on a guess.

## Give it the skill

The repository holds a skill file, [`skills/fetchloom/SKILL.md`](https://github.com/nikhil-yn-aix/fetchloom/blob/main/skills/fetchloom/SKILL.md). It maps a task to a command and to the JSON field to read. Copy the `skills/fetchloom` folder into the folder your agent reads skills from. Without it, the agent can read the same contract from fetchloom itself:

```text
$ fetchloom help agents
fetchloom for agents and scripts

an ai agent or a script can run every fetchloom command with nobody to
answer it. the skill skills/fetchloom/SKILL.md, in fetchloom's repository,
has the usual tasks.
…
```

`fetchloom help --json` lists every command and option as data, so the agent doesn't parse `--help` text:

```text
$ fetchloom --json help | jq -r '.result.commands[].name' | head -3
add
remove
exclude
```

## Find a dataset from words

With `--json`, stdout is one document and nothing is asked. `search` prints references the agent can pass on:

```text
$ fetchloom --json search iris --source hf --limit 2 | jq -r '.result.candidates[].reference'
hf:datasets/scikit-learn/iris
hf:datasets/Hebrish/Irish-English-Sentences
```

The agent shows you the candidates and takes your pick. It shouldn't choose for you. fetchloom enforces this too: given plain words, `add` doesn't pick.

```text
$ fetchloom --json add iris | jq -c '{status, kind: .errors[0].kind, first: .result.candidates[0].reference}'
{"status":"error","kind":"reference.ambiguous","first":"kaggle:uciml/iris"}
```

This exits 10, and `result.candidates` lists every match.

## Preview, then add

```text
$ fetchloom --json add hf:datasets/scikit-learn/iris --dry-run | jq -c '{status, dry_run: .result.dry_run}'
{"status":"ok","dry_run":true}
$ fetchloom --json add hf:datasets/scikit-learn/iris
```

`--dry-run` says what would change and changes nothing, so it's safe to run unasked. The real `add` returns `result.datasets`, and the files are in `data/<name>`. To get a path for code, `fetchloom path iris` prints one line, or `result.path` with `--json`.

## What to ask you first

An agent should ask before `--yes`, `--force`, `lock --upgrade`, or any change to the settings that decide which servers get keys. Each can spend your bandwidth, discard your edits or change pinned data. `fetchloom help agents` explains why `fix`, the command an error suggests, is safe to run unasked, and why commands such as `add` and `sync` appear as a `fix` only with `--dry-run`.

## Check it worked

```text
$ fetchloom --json status --check | jq -c '{status}'
{"status":"ok"}
```

The agent reads `status`, then `result`. A failed run has `errors[0].kind`, and the exit code follows it. If the data isn't ready, `status --check` exits 1 with `data.not_ready`, and `errors[0].details` names up to 20 files.

## If something goes wrong

**Nobody answers.** Nothing asks a question with `--json`, with no terminal, or where `CI` or a coding agent's own variable is set. A step that needs a yes fails as `unconfirmed` (exit 1) and says what it would do. The agent asks you, then repeats it with `--yes`.

**The kind tells it what to do.** `project.not_found` (50) means run from the project or pass `-C`. `auth.required` (40) means you sign in, in your own terminal, since the agent can't. `integrity.mismatch` (30) means the bytes differ from the pin, and the agent mustn't upgrade on its own. [Exit codes](../reference/exit-codes.md) has the full table.

**It parses stderr.** Don't. stderr is for people. The document on stdout is the answer.

## Where next

[Scripts and CI](../guides/scripts-and-ci.md#coding-agents) is the same contract for scripts. [CI and scripts](ci-and-scripts.md) shows it in a pipeline. [JSON output](../reference/json-output.md) defines each field. [help](../commands/help.md) lists the topics.
