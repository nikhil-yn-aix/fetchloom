# Platforms

This page covers what differs on Windows, macOS and on drives that can't link files, and why, so a surprise has an explanation. [Install](../start/install.md#supported-systems) lists the systems fetchloom supports.

The commands are the same everywhere; the disk underneath differs. Reflinks and hardlinks depend on the filesystem, and some systems add quirks, from antivirus to cloud sync.

## Unsigned programs

The release programs aren't signed with a developer certificate.

- **Windows.** A browser marks files it saves as downloaded from the internet, and SmartScreen may warn about an unsigned program from one. For an archive saved from a browser, compare its SHA-256 with its line in the release's `SHA256SUMS`, run `Unblock-File` on the archive, then unpack it. If the warning already showed, "More info" and then "Run anyway" starts the program.
- **Windows on a work machine.** An IT policy can block a new, unsigned program outright: PowerShell says `Access is denied` before fetchloom prints anything. Microsoft Defender's attack surface reduction rules judge a program by how widely it's seen, and a fresh release isn't seen much yet. fetchloom can't get around this, and you shouldn't try; ask your IT team to allow it.
- **macOS.** `curl`, the installer and `pip` don't mark their downloads. An archive saved from a browser is quarantined; clear the mark before the first run with `xattr -d com.apple.quarantine fetchloom`.

## Windows

`fetchloom.exe` lives in `%LOCALAPPDATA%\Programs\fetchloom\bin`, and the cache is in your profile. On NTFS, files are placed as hardlinks; on ReFS volumes that can clone, as reflinks. Keep the project and the cache on one drive, as [cache and placement](../concepts/cache-and-placement.md#links-need-one-drive) says: point `FETCHLOOM_CACHE` at the drive that holds your projects.

**Antivirus.** Every file fetchloom writes gets scanned, so a dataset of many small files places more slowly than the disk alone would. A Dev Drive with Defender's performance mode defers scans until after a file opens, which is faster and protects less. That's a choice for you and your IT team.

**ReFS and Dev Drives.** Windows' ReFS driver can hang while it gives a file its name, and no program can end that, Task Manager included. fetchloom waits 90 seconds for each name, then stops with `local.io` (exit 50) and says to restart Windows. Finished files stay in the cache, so the next run doesn't download them again. On Windows Server 2022's ReFS, which refuses to delete a read-only file in one step, fetchloom places reflinks or copies and never hardlinks. Keep the cache and project on NTFS there, or use ReFS on Windows 11 or Server 2025.

**Stopping.** Ctrl-C, Ctrl-Break and closing the console window all stop a run the same way: the `Stopped` line, exit 130 and, with `--json`, an `interrupted` document. Windows ends a run about five seconds after its window closes. [Poor connections](poor-connections.md#you-stop-it) shows what a stop keeps.

**Paths.** Use `/` in `data.toml`, on Windows too. Windows limits path length, so keep the project and cache folders short when a dataset nests deeply.

**A cache outside your profile.** A cache on a Dev Drive or any folder outside your user profile, such as `D:\fetchloom-cache`, takes its permissions from the folders above it, and on a new drive those often let other users write. fetchloom reads the folder's permissions and changes none. Each command warns with `cache.foreign` when someone other than the folder's owner, SYSTEM, Administrators or TrustedInstaller may write in it, delete from it or change its permissions, or when fetchloom can't read them. A drive that keeps no permissions, FAT or exFAT, never warns. To make the folder private, drop its inherited permissions and give only yourself access:

```powershell
mkdir D:\fetchloom-cache
icacls D:\fetchloom-cache /inheritance:r /grant:r "${env:USERNAME}:(OI)(CI)F"
```

In `cmd`, write `"%USERNAME%:(OI)(CI)F"` instead. Backup tools that run as another account can't read the folder then.

The warning ends once you own the folder. One made in an elevated prompt belongs to Administrators, so your own account counts as someone else and it still warns. Make the folder from a normal prompt. A team that shares a cache on purpose can leave the warning.

## PowerShell

Windows PowerShell 5.1 is the one Windows ships. PowerShell 7.4 and later don't do the first two things below.

**Check `$LASTEXITCODE`, not `$?`.** fetchloom prints progress on stderr, and 5.1 treats any text a program writes there as an error. With `2>&1` it shows as red `NativeCommandError` text. With `2> file` the file holds UTF-16 `NativeCommandError` records. `$?` turns `False` after an exit 0, and under `$ErrorActionPreference = 'Stop'` the run throws although it worked. Read the exit code, and under `Stop` keep stderr empty with `-q`, `--json` or `2>$null`:

```powershell
fetchloom -q sync
if ($LASTEXITCODE -ne 0) { "sync failed with exit $LASTEXITCODE" }
```

**Write files as UTF-8.** In 5.1, `>` and `Out-File` write UTF-16 and `Set-Content` writes your ANSI code page. fetchloom reads `data.toml`, `data.lock` and link lists as UTF-8, with or without a BOM. It refuses UTF-16 and any other bytes that aren't UTF-8, such as an accented letter in the ANSI code page:

```text
error: data.toml is UTF-16 text, as powershell 5.1's `>` and `Out-File` write it
  help: save it as UTF-8, for example with `Set-Content -Encoding utf8`, then run `fetchloom status` again
```

A UTF-16 `data.lock` or link list gets the same error, naming the file. The other refusal says `is not UTF-8 text`. Write them with `Set-Content -Encoding utf8`:

```powershell
'[datasets.iris]', 'ref = "hf:datasets/scikit-learn/iris"' | Set-Content -Encoding utf8 data.toml
```

**Paste-safe commands.** 5.1 has no `&&`. Use separate lines, or `;` when the second command doesn't depend on the first. Quote paths. A saved `.ps1` won't run on a default install: use `powershell -ExecutionPolicy Bypass -File script.ps1`, or `Unblock-File script.ps1` if a browser saved it.

**Accents.** fetchloom prints UTF-8, but PowerShell may read another code page, so an accented path can come out wrong in a variable. Set `[Console]::OutputEncoding = [Text.Encoding]::UTF8` first. `--json` is plain ASCII and reads the same under any code page.

## The short name

The one-line installers make `fl`, a link beside `fetchloom`, unless another program already answers to `fl`. apt, the `.deb`, pip, uv and pipx don't make it. In PowerShell `fl` means `Format-List`, which wins over any program. Type `fl.exe sync`, or give `fl` to fetchloom in your profile:

```powershell
Set-Alias fl fetchloom -Force
```

On macOS and Linux, where no installer made it, `alias fl=fetchloom` in your shell's startup file does it.

## macOS

APFS can clone files, so fetchloom places reflinks there. HFS+ can't clone, so it uses hardlinks.

Names are case-insensitive by default on a Mac. fetchloom treats two paths that differ only in case as one, on every system, so a project that places on Linux places on a Mac too. It refuses a dataset with two such paths and names them; `fetchloom exclude` leaves one out.

## Synced folders

OneDrive, Dropbox, iCloud Drive and Google Drive's folder on Colab break hardlinks or upload each as a whole file. fetchloom skips hardlinks inside the ones it recognizes: OneDrive's folders as Windows names them in its environment variables, Dropbox's from its `info.json`, iCloud Drive on Windows and macOS, and OneDrive and Dropbox under macOS's `~/Library/CloudStorage`. It may still reflink or copy, and says so. This run set the `OneDrive` variable to the project's folder, as Windows does:

```text
    Placing 1 file
     Placed data/iris · 1 file copied, 25 B
warning: data is inside onedrive, which breaks links, so files were copied
  help: a folder outside onedrive lets fetchloom try links
```

A project outside synced storage lets it try every link, as the help line says. A synced folder it doesn't recognize is treated like any other folder.

## FAT, exFAT and other drives that can't link

FAT32 and exFAT drives can make neither reflinks nor hardlinks, so every file is copied. They keep no permissions, so placed files stay writable; `status` still finds an edit by size and time, and `sync` keeps it. FAT32 can't hold a file of 4 GiB or more, and fetchloom refuses before copying anything, naming the file. A cache on another drive than the project, or mounted read-only, gets copies too.

## Where next

[Cache and placement](../concepts/cache-and-placement.md) explains the three ways to place a file. [Install](../start/install.md) covers setup on each system. [Troubleshooting](../troubleshooting.md) covers errors.
