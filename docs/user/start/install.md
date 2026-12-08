# Install

This page installs fetchloom, checks that it runs and shows how to remove it again. Every way gets the same program; pick the one that fits how you already install tools.

| You use | Run |
|---|---|
| Linux or macOS | the one-line installer [below](#linux-and-macos) |
| Windows | the PowerShell line [below](#windows) |
| Debian or Ubuntu | [apt](#debian-and-ubuntu), or the `.deb` from a [release](#a-release-file-by-hand) |
| Python | `pip install fetchloom`, `uv tool install fetchloom` or `pipx install fetchloom` |
| Rust | `cargo binstall fetchloom` (the release's program) or `cargo install --locked fetchloom` (built from source) |
| GitHub Actions | the [fetchloom action](../guides/scripts-and-ci.md) |
| None of these | a [release file by hand](#a-release-file-by-hand) |

## Supported systems

| System | What runs on every change |
|---|---|
| Linux, x86_64 and arm64 | The full test suite, and the packaged program's install checks |
| Windows, x86_64 and arm64 | The full test suite, on NTFS, FAT32, exFAT and ReFS, and the packaged program's install checks |
| macOS, Apple Silicon | The full test suite, on APFS, HFS+ and exFAT, and the packaged program's install checks |
| macOS, Intel | The packaged program's install checks |

The Linux programs are static, so they don't depend on your distribution's libraries. The macOS programs need macOS 11 or later.

## Linux and macOS

```sh
curl -LsSf https://github.com/nikhil-yn-aix/fetchloom/releases/latest/download/install.sh | sh
```

The line needs `curl`, which minimal Debian, Ubuntu and Alpine images lack: install it first, as with `sudo apt install curl`. The script picks the build for your machine (Linux or macOS, x86_64 or arm64), downloads it with a file of checksums and compares the archive's SHA-256 with it. It runs the program once to see that it works, and only then moves it into `~/.local/bin`. Its manual page goes in `~/.local/share/man/man1`, where `man fetchloom` finds it. If anything fails, it says so and leaves what you had alone.

```text
installed fetchloom 0.1.0 in /home/you/.local/bin
fl runs fetchloom too
added /home/you/.local/bin to PATH in ~/.profile ~/.bashrc
next: open a new terminal and run fetchloom to see the first steps
```

The script adds `~/.local/bin` to your `PATH` in your shell profiles when it's missing. `FETCHLOOM_NO_MODIFY_PATH=1` before `sh` keeps it out of them. To install another version, add `-s -- 0.1.0` after `sh`.

## Debian and Ubuntu

The repository is signed. It's a flat repository, one folder with no release names, so its line ends in `./`:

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

`pip install fetchloom` brings the same program plus the [Python helper](../reference/python-and-r.md), and needs Python 3.10 or later. To have the command alone, in an environment of its own, use `uv tool install fetchloom` or `pipx install fetchloom`. `cargo install` builds from source, with Rust 1.100 or later. [cargo-binstall](https://github.com/cargo-bins/cargo-binstall) skips the build: `cargo binstall fetchloom` downloads the release's own archive for your machine.

## A release file by hand

Every [release](https://github.com/nikhil-yn-aix/fetchloom/releases/latest) lists its files with a `SHA256SUMS`. Take the one for your system:

| System | File |
|---|---|
| Linux, x86_64 or arm64 | `fetchloom-0.1.0-x86_64-unknown-linux-musl.tar.gz` or `fetchloom-0.1.0-aarch64-unknown-linux-musl.tar.gz` |
| macOS, Apple Silicon or Intel | `fetchloom-0.1.0-aarch64-apple-darwin.tar.gz` or `fetchloom-0.1.0-x86_64-apple-darwin.tar.gz` |
| Windows, x86_64 or arm64 | `fetchloom-0.1.0-x86_64-pc-windows-msvc.zip` or `fetchloom-0.1.0-aarch64-pc-windows-msvc.zip` |
| Debian or Ubuntu, x86_64 or arm64 | `fetchloom_0.1.0_amd64.deb` or `fetchloom_0.1.0_arm64.deb` |

Download `SHA256SUMS` into the same folder and check the file there before you use it. `--ignore-missing` skips the release's other files:

```text
$ sha256sum --ignore-missing -c SHA256SUMS
fetchloom-0.1.0-x86_64-unknown-linux-musl.tar.gz: OK
```

Each archive holds one folder with the `fetchloom` program, its manual page `fetchloom.1` and licenses. Put the program in a folder on your `PATH`. Install a `.deb` with `sudo apt install ./fetchloom_0.1.0_amd64.deb`.

## Check that it works

Open a fresh terminal, so it sees the changed `PATH`:

```text
$ fetchloom --version
fetchloom 0.1.0
```

`fl` is a short name for the same program. The one-line installers make it only when nothing else on your machine answers to `fl`, so the docs always write `fetchloom`. apt, the `.deb`, pip, uv and pipx don't make it, so they never hide or replace another `fl`. For the short name there, add `alias fl=fetchloom` to your shell's startup file, such as `~/.bashrc`. On Windows PowerShell `fl` already means `Format-List`; [platforms](../guides/platforms.md#the-short-name) shows a way around it.

`fetchloom --version -v` adds the commit and the cache folder. [Completions](../commands/completions.md) set up tab completion.

To check where a release came from, as well as its checksum, download its archive and run `gh attestation verify`. It needs a logged-in `gh`, so run `gh auth login` first. The header of `install.sh` has the full command.

## Update

Run the same installer again; it replaces the program and leaves your projects alone. With `pip`, `pip install -U fetchloom`; with uv, `uv tool upgrade fetchloom`; with pipx, `pipx upgrade fetchloom`; with `cargo`, `cargo install --locked --force fetchloom`; with apt, `sudo apt update && sudo apt upgrade`. A project that needs a newer release says so and links here.

## Uninstall

1. `fetchloom auth` lists the keys you saved. `fetchloom auth logout <account>` removes one.
2. `fetchloom -q cache` prints the cache folder. Delete it if you don't need its files. A project's placed files stay where they are; `fetchloom sync` fetches anything that's missing later.
3. Remove the program the way you installed it:

    | installed with | remove with |
    |---|---|
    | `install.sh` | delete `~/.local/bin/fetchloom`, `~/.local/share/man/man1/fetchloom.1`, and `~/.local/bin/fl` only if it links to it; then edit your shell profiles |
    | `install.ps1` | delete `%LOCALAPPDATA%\Programs\fetchloom` and take its `bin` folder out of your user `PATH` |
    | apt | `sudo apt remove fetchloom`, then `sudo rm /etc/apt/sources.list.d/fetchloom.list /etc/apt/keyrings/fetchloom.gpg` so apt stops checking the repository |
    | a `.deb` | `sudo apt remove fetchloom` |
    | `pip` or `cargo` | `pip uninstall fetchloom` or `cargo uninstall fetchloom` |
    | uv or pipx | `uv tool uninstall fetchloom` or `pipx uninstall fetchloom` |
    | a release file | delete the program where you put it |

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
