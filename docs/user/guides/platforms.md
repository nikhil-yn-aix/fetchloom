# Platforms

This page covers what differs on Windows, macOS and on drives that can't link files, and why, so a surprise has an explanation.

The commands are the same everywhere; the disk underneath differs. Reflinks and hardlinks depend on the filesystem, and some systems add quirks, from antivirus to cloud sync.

## Unsigned programs

The release programs aren't signed with a developer certificate.

- **Windows.** A browser marks files it saves as downloaded from the internet, and SmartScreen may warn about an unsigned program from one. For an archive saved from a browser, compare its SHA-256 with its line in the release's `SHA256SUMS`, run `Unblock-File` on the archive, then unpack it. If the warning already showed, "More info" and then "Run anyway" starts the program.
- **macOS.** `curl`, the installer and `pip` don't mark their downloads. An archive saved from a browser is quarantined; clear the mark before the first run with `xattr -d com.apple.quarantine fetchloom`.

## Windows

`fetchloom.exe` lives in `%LOCALAPPDATA%\Programs\fetchloom\bin`, and the cache is in your profile. On NTFS, files are placed as hardlinks; on ReFS volumes that can clone, as reflinks. Keep the project and the cache on one drive, as [cache and placement](../concepts/cache-and-placement.md#links-need-one-drive) says: point `FETCHLOOM_CACHE` at the drive that holds your projects.

**Antivirus.** Every file fetchloom writes gets scanned, so a dataset of many small files places more slowly than the disk alone would. A Dev Drive with Defender's performance mode defers scans until after a file opens, which is faster and protects less. That's a choice for you and your IT team.

**ReFS and Dev Drives.** Windows' ReFS driver can lock up while it gives a file its name, and no program can end that, Task Manager included. fetchloom waits 90 seconds for each name, then stops with `local.io` (exit 50) and says to restart Windows. Finished files stay in the cache, so the next run doesn't download them again. On Windows Server 2022's ReFS, which refuses to delete a read-only file in one step, fetchloom places reflinks or copies and never hardlinks. Keep the cache and project on NTFS there, or use ReFS on Windows 11 or Server 2025.

**Paths.** Use `/` in `data.toml`, on Windows too. Windows limits path length, so keep the project and cache folders short when a dataset nests deeply.

**PowerShell.** Windows PowerShell 5.1 shows stderr as red `NativeCommandError` text when you redirect it with `2>&1`, even when the command worked; the exit code tells you whether it did. PowerShell 7 doesn't do this. fetchloom prints UTF-8, but PowerShell may read another code page, so a path with accents can come out wrong in a variable. Set `[Console]::OutputEncoding = [Text.Encoding]::UTF8` first. `--json` is plain ASCII, so it reads the same under any code page.

## The short name

The installers make `fl`, a link beside `fetchloom`, unless another program already answers to `fl`. In PowerShell `fl` means `Format-List`, which wins over any program. Type `fl.exe sync`, or give `fl` to fetchloom in your profile:

```powershell
Set-Alias fl fetchloom -Force
```

On macOS and Linux, if the installer left `fl` alone, `alias fl=fetchloom` does it.

## macOS

APFS can clone files, so fetchloom places reflinks there. HFS+ can't clone, so it uses hardlinks.

Names are case-insensitive by default on a Mac. fetchloom treats two paths that differ only in case as one, on every system, so a project that places on Linux places on a Mac too. It refuses a dataset with two such paths and names them; `exclude` one.

## Synced folders

OneDrive, Dropbox, iCloud Drive and Google Drive's folder on Colab break hardlinks or upload each as a whole file. fetchloom skips hardlinks inside the ones it recognizes: OneDrive's folders as Windows names them in its variables, Dropbox's from its `info.json`, iCloud Drive on Windows and macOS, and OneDrive and Dropbox under macOS's `~/Library/CloudStorage`. It may still reflink or copy, and says so. This run set the `OneDrive` variable to the project's folder, as Windows does:

```text
    Placing 3 files
     Placed data/iris · 3 files copied, 16.6 KiB
warning: data is inside onedrive, which breaks links, so files were copied
```

A project outside synced storage lets it try every link. A synced folder it doesn't recognize is treated like any other folder.

## FAT, exFAT and other drives that can't link

FAT32 and exFAT drives can make neither reflinks nor hardlinks, so every file is copied. They keep no permissions, so placed files stay writable; `status` still finds an edit by size and time, and `sync` keeps it. FAT32 can't hold a file of 4 GiB or more, and fetchloom refuses before copying anything, naming the file. A cache on another drive than the project, or mounted read-only, gets copies too.

## Where next

[Cache and placement](../concepts/cache-and-placement.md) explains the three ways to place a file. [Install](../start/install.md) covers setup on each system. [Troubleshooting](../troubleshooting.md) covers errors.
