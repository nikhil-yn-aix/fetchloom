# Install

This page installs fetchloom, checks that it runs and shows how to remove it again.

## Supported systems

Both tiers are supported, and a bug on either gets fixed. The tiers say how much of it a person has run on that system.

| Tier | System | How it's checked |
|---|---|---|
| 1 | Linux x86_64 | CI builds and tests every change, and a person has used it by hand. |
| 1 | Windows x86_64 | CI builds and tests every change, and a person has used it by hand. |
| 2 | macOS Apple Silicon | CI builds and tests every change. Not yet tried by hand. |
| 2 | Linux arm64 | CI builds and tests every change. Not yet tried by hand. |
| 2 | Windows arm64 | CI builds and tests every change. Not yet tried by hand. |
| 2 | macOS Intel | CI builds every change and runs the built program through its install checks on an Intel Mac. The test suite doesn't run there. Not yet tried by hand. |

The Linux programs are static, so they don't depend on your distribution's libraries. The macOS programs need macOS 11 or later.

## Linux and macOS

```sh
curl -LsSf https://github.com/nikhil-yn-aix/fetchloom/releases/latest/download/install.sh | sh
```

The script picks the build for your machine (Linux or macOS, x86_64 or arm64), downloads it with a file of checksums and compares the archive's SHA-256 with it. It runs the program once to see that it works, and only then moves it into `~/.local/bin`. If anything fails, it says so and leaves what you had alone.

```text
installed fetchloom 0.1.0 in /home/you/.local/bin
fl runs fetchloom too
added /home/you/.local/bin to PATH in ~/.profile ~/.bashrc
next: open a new terminal and run fetchloom to see the first steps
```

The script adds `~/.local/bin` to your `PATH` in your shell profiles when it's missing. `FETCHLOOM_NO_MODIFY_PATH=1` before `sh` keeps it out of them. To install another version, add `-s -- 0.1.0` after `sh`.

On Debian and Ubuntu you can use apt instead. The repository is signed, and it's flat, so its line ends in `./`:

```sh
sudo install -d -m 0755 /etc/apt/keyrings
sudo curl -fsSL -o /etc/apt/keyrings/fetchloom.gpg https://nikhil-yn-aix.github.io/fetchloom/apt/fetchloom.gpg
echo "deb [signed-by=/etc/apt/keyrings/fetchloom.gpg] https://nikhil-yn-aix.github.io/fetchloom/apt ./" | sudo tee /etc/apt/sources.list.d/fetchloom.list
sudo apt update && sudo apt install fetchloom
```

## Windows

In PowerShell:

```powershell
powershell -ExecutionPolicy ByPass -c "irm https://github.com/nikhil-yn-aix/fetchloom/releases/latest/download/install.ps1 | iex"
```

It installs into `%LOCALAPPDATA%\Programs\fetchloom\bin`, adds that folder to your user `PATH`, and needs no administrator. It works on Windows 10 or later, on x86_64 and arm64. The programs aren't signed; [platforms](../guides/platforms.md#unsigned-programs) says what to expect from SmartScreen.

## With Python or Rust

```sh
pip install fetchloom
cargo install --locked fetchloom
```

`pip install fetchloom` brings the same program plus the [Python helper](../reference/python-and-r.md), and needs Python 3.10 or later. `cargo install` builds from source, with Rust 1.99 or later.

## Check that it works

Open a fresh terminal, so it sees the changed `PATH`:

```text
$ fetchloom --version
fetchloom 0.1.0
```

`fl` is a short name for the same program. The installers make it only when nothing else on your machine answers to `fl`, so the docs always write `fetchloom`. On Windows PowerShell `fl` already means `Format-List`; [platforms](../guides/platforms.md#the-short-name) has the way round it.

`fetchloom --version -v` adds the commit and the cache folder. [Completions](../commands/completions.md) set up tab completion.

To check where a release came from, as well as its checksum, download its archive and run `gh attestation verify`. The header of `install.sh` has the full command.

## Update

Run the same installer again; it replaces the program and leaves your projects alone. With `pip`, `pip install -U fetchloom`; with `cargo`, `cargo install --locked --force fetchloom`; with apt, `sudo apt update && sudo apt upgrade`. A project that needs a newer release says so and links here.

## Uninstall

1. `fetchloom auth` lists the keys you saved. `fetchloom auth logout <account>` removes one.
2. `fetchloom -q cache` prints the cache folder. Delete it if you don't need its files. A project's placed files stay where they are; `fetchloom sync` fetches anything that's missing later.
3. Remove the program the way you installed it:

| installed with | remove with |
|---|---|
| `install.sh` | delete `~/.local/bin/fetchloom`, and `~/.local/bin/fl` only if it links to it; then edit your shell profiles |
| `install.ps1` | delete `%LOCALAPPDATA%\Programs\fetchloom` and take its `bin` folder out of your user `PATH` |
| apt | `sudo apt remove fetchloom` |
| `pip` or `cargo` | `pip uninstall fetchloom` or `cargo uninstall fetchloom` |

In each shell profile the installer edited, delete the `# added by the fetchloom installer` line and the `export PATH` line under it.

4. Delete the two small folders it leaves: one for `settings.toml` and the account files (no key stays after `auth logout`), one for `speeds.json`, which names the hosts you used. On Windows the second sits in the default cache folder, so step 2 took it unless you moved the cache.

| | settings and accounts | `speeds.json` |
|---|---|---|
| Linux | `~/.config/fetchloom` (or under `XDG_CONFIG_HOME`) | `~/.local/state/fetchloom` (or under `XDG_STATE_HOME`) |
| macOS | `~/Library/Application Support/fetchloom` | the same folder |
| Windows | `%APPDATA%\fetchloom` | `%LOCALAPPDATA%\fetchloom\state` |

Projects keep their `data.toml`, `data.lock` and `data/`.

## Where next

[First project](first-project.md) adds a dataset and reads it from Python. [Platforms](../guides/platforms.md) covers what differs on Windows and macOS.
