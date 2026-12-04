# completions

`completions` prints a script that completes fetchloom's commands and flags when you press Tab.

Run it once per shell and save the output where the shell loads completions:

```text
$ fetchloom completions bash >> ~/.bash_completion
$ mkdir -p ~/.zfunc
$ fetchloom completions zsh > ~/.zfunc/_fetchloom
$ mkdir -p ~/.config/fish/completions
$ fetchloom completions fish > ~/.config/fish/completions/fetchloom.fish
PS> fetchloom completions powershell | Out-String | Invoke-Expression
```

The shells are `bash`, `elvish`, `fish`, `powershell` and `zsh`. The script also completes `fl`, the short name the installers make, when `fl` runs this fetchloom.

## Gotchas

- It only prints. Nothing is installed, so a fresh shell won't complete until the file sits where your shell looks. For zsh, `~/.zfunc` must be on `fpath`, which a line such as `fpath=(~/.zfunc $fpath)` in `~/.zshrc`, before `compinit`, does.
- The script describes the commands of the fetchloom that printed it. After you update fetchloom, print it again.
- `--json` isn't available here, since a script isn't JSON. It fails with a usage error.
- Where a dataset name goes, as after `path` or `lock --upgrade`, Tab offers the names in the project you're in, or the one `-C` names.

## Where next

[Install](../start/install.md) shows how fetchloom and `fl` get on your PATH. [Commands](README.md) lists what you'll be completing.
