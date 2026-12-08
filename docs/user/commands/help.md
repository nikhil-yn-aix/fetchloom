# help

`help` explains fetchloom from the terminal: the ideas behind it, the topics scripts need, and any one command.

It works with no network and no project.

```text
$ fetchloom help concepts
fetchloom concepts

fetchloom keeps the data a project reads exact, and the same on every machine.
it works like a kitchen:

  data.toml, the shopping list: which datasets you want
  data.lock, the receipt: the exact files and their fingerprints
  the cache, the pantry: shared by projects using it
  sync, restocking: fill data/ from the receipt
…
```

## What it knows

- `fetchloom help concepts` explains the ideas in one page.
- `fetchloom help environment` lists the variables and settings. [Environment](../reference/environment.md) is the same facts with their ranges.
- `fetchloom help exit-codes` says what each exit code means and what to do. [Exit codes](../reference/exit-codes.md) has the table.
- `fetchloom help agents` is for scripts and coding agents: the `--json` envelope and the kinds.
- `fetchloom help add`, or `fetchloom help cache gc`, prints that command's `--help`.

## Gotchas

- `-h` after a command prints the common part, and `--help` prints all of it, global options included. `fetchloom help <command>` gives the long form.
- `/?`, `/h` and `/help` work as `--help`, in any letter case, the way Windows programs take them. After a `--` they are plain words, so `fetchloom add -- /?` names a path.
- `fetchloom help --json` describes every command and option as data, for tools that build on fetchloom. A text topic with `--json` returns its text in the result.
- Each command's `--help` ends with a link to its page in these docs, and with what the command writes on disk.
- Typing `fetchloom` alone in a folder with a project shows its status. Elsewhere it prints a short welcome that says how to start one.

## Where next

[Commands](README.md) maps every command by task. [First project](../start/first-project.md) is the quickest way to see them work.
