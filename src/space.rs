//! free space on the disk a run downloads to, so a download too big for it is told before it
//! starts. it also tells the largest file a disk holds, so a file FAT32 cannot hold is refused
//! first.

use std::path::Path;

use crate::error::{Error, Kind};

/// the most bytes one file holds on FAT32, which keeps a file's size in 32 bits: 4 GiB less one
/// byte. exFAT keeps it in 64.
pub(crate) const FAT_LARGEST: u64 = (1 << 32) - 1;

/// what a disk is formatted as, as far as fetchloom's work changes with it. FAT and exFAT make no
/// links and change one folder at a time, FAT holds no file past [`FAT_LARGEST`], HFS+ keeps
/// creation times to the whole second, btrfs places files faster on a few threads, and xfs names
/// a clone of a cache object without a flush.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Filesystem {
    /// FAT32, or FAT12 and FAT16 on smaller disks.
    Fat,
    Exfat,
    /// HFS+, or the HFS before it.
    Hfs,
    Btrfs,
    Xfs,
    Other,
}

impl Filesystem {
    /// the filesystem a name from macos or windows stands for: "msdos" and "FAT32" are FAT.
    #[cfg(any(not(target_os = "linux"), debug_assertions, test))]
    pub(crate) fn named(name: &str) -> Filesystem {
        let is = |names: &[&str]| names.iter().any(|known| name.eq_ignore_ascii_case(known));
        if is(&["exfat"]) {
            Filesystem::Exfat
        } else if is(&["vfat", "fat", "fat12", "fat16", "fat32", "msdos", "msdosfs"]) {
            Filesystem::Fat
        } else if is(&["hfs", "hfsplus"]) {
            Filesystem::Hfs
        } else if is(&["btrfs"]) {
            Filesystem::Btrfs
        } else if is(&["xfs"]) {
            Filesystem::Xfs
        } else {
            Filesystem::Other
        }
    }

    /// the filesystem a linux `statfs` magic number stands for. vfat and msdos share one.
    #[cfg(any(target_os = "linux", test))]
    fn from_magic(magic: i128) -> Filesystem {
        match magic {
            0x4d44 => Filesystem::Fat,
            0x2011_bab0 => Filesystem::Exfat,
            0x482b | 0x4244 => Filesystem::Hfs,
            0x9123_683e => Filesystem::Btrfs,
            0x5846_5342 => Filesystem::Xfs,
            _ => Filesystem::Other,
        }
    }

    /// the filesystem holding `path`, which must exist. one the system does not name is
    /// `Other`.
    pub(crate) fn of(path: &Path) -> Filesystem {
        Filesystem::chosen().unwrap_or_else(|| probed(path))
    }

    /// a disk of a chosen format, for CLI tests. release builds never read it.
    pub(crate) fn chosen() -> Option<Filesystem> {
        #[cfg(debug_assertions)]
        if let Ok(name) = std::env::var("FETCHLOOM_TEST_FILESYSTEM") {
            return Some(Filesystem::named(&name));
        }
        None
    }

    /// the filesystem `stat`, from `statfs` or `fstatfs`, describes.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn of_stat(stat: &rustix::fs::StatFs) -> Filesystem {
        #[cfg(target_os = "linux")]
        {
            Filesystem::from_magic(i128::from(stat.f_type))
        }
        #[cfg(target_os = "macos")]
        {
            let name: Vec<u8> = stat
                .f_fstypename
                .iter()
                .take_while(|&&byte| byte != 0)
                .map(|byte| byte.cast_unsigned())
                .collect();
            Filesystem::named(&String::from_utf8_lossy(&name))
        }
    }

    /// whether its folders change one at a time, as on FAT and exFAT, so changing several at
    /// once only queues the changes.
    pub(crate) fn serializes(self) -> bool {
        matches!(self, Filesystem::Fat | Filesystem::Exfat)
    }

    /// the most bytes one file holds on this filesystem, when that is less than any disk holds.
    pub(crate) fn largest_file(self) -> Option<u64> {
        (self == Filesystem::Fat).then_some(FAT_LARGEST)
    }

    pub(crate) fn holds(self, size: u64) -> bool {
        self.largest_file().is_none_or(|largest| size <= largest)
    }
}

/// what a question about room for downloads says when it counts each archive's files as no larger
/// than the archive. no source states what an archive unpacks to, so nothing knows more before it
/// unpacks.
pub(crate) const UNPACKED_UNKNOWN: &str = "that counts each archive's files as taking no more room than the archive itself; they often take more, and how much more shows only as it unpacks";

/// refuses, before any of `files` downloads, the first the disk holding the cache at `cache`
/// cannot hold, as `local.io` naming the file, its size and what to do.
pub(crate) fn cache_holds<'f>(
    cache: &Path,
    files: impl IntoIterator<Item = (&'f str, u64)>,
) -> Result<(), Error> {
    let mut large = files
        .into_iter()
        .filter(|(_, size)| *size > FAT_LARGEST)
        .peekable();
    if large.peek().is_none() {
        return Ok(());
    }
    let filesystem = Filesystem::of(cache);
    match large.find(|(_, size)| !filesystem.holds(*size)) {
        Some((what, size)) => Err(Error::new(
            Kind::LocalIo,
            too_large(format_args!("the cache at {}", cache.display()), what, size),
        )
        .help("set FETCHLOOM_CACHE to a folder on a disk formatted as exFAT, NTFS, APFS or ext4")),
        None => Ok(()),
    }
}

/// why `what`, a file of `size` bytes, cannot go to `place`, which is on a FAT disk.
pub(crate) fn too_large(place: impl std::fmt::Display, what: &str, size: u64) -> String {
    format!(
        "{place} is on a FAT32 disk, which holds no file of 4 GiB or more, and {what} is {}",
        crate::units::size(size)
    )
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn probed(path: &Path) -> Filesystem {
    rustix::fs::statfs(path).map_or(Filesystem::Other, |stat| Filesystem::of_stat(&stat))
}

#[cfg(windows)]
fn probed(path: &Path) -> Filesystem {
    holding(path, sysinfo::DiskRefreshKind::nothing(), |disk| {
        disk.file_system().to_str().map(Filesystem::named)
    })
    .flatten()
    .unwrap_or(Filesystem::Other)
}

/// what `read` takes from the disk holding `path`, which must exist. it picks, from the disks
/// windows lists with what `kind` refreshes, the one whose mount point is the longest start of
/// `path`, both made canonical. none when the path or the list cannot be read, or no disk holds
/// it.
#[cfg(windows)]
fn holding<T>(
    path: &Path,
    kind: sysinfo::DiskRefreshKind,
    read: impl Fn(&sysinfo::Disk) -> T,
) -> Option<T> {
    let path = std::fs::canonicalize(path).ok()?;
    let disks = sysinfo::Disks::new_with_refreshed_list_specifics(kind).ok()?;
    disks
        .iter()
        .filter_map(|disk| {
            let mount = std::fs::canonicalize(disk.mount_point()).ok()?;
            path.starts_with(&mount)
                .then_some((mount.components().count(), disk))
        })
        .max_by_key(|(length, _)| *length)
        .map(|(_, disk)| read(disk))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn probed(_: &Path) -> Filesystem {
    Filesystem::Other
}

/// the bytes this user may still write on the disk holding `path`, which must exist. none when the
/// system does not say.
pub(crate) fn free(path: &Path) -> Option<u64> {
    // a disk of a chosen size, for CLI tests; release builds never read it
    crate::machine::pretended("FETCHLOOM_TEST_FREE").or_else(|| measured(path))
}

#[cfg(unix)]
fn measured(path: &Path) -> Option<u64> {
    let stat = rustix::fs::statvfs(path).ok()?;
    stat.f_bavail.checked_mul(stat.f_frsize)
}

#[cfg(windows)]
fn measured(path: &Path) -> Option<u64> {
    let storage = sysinfo::DiskRefreshKind::nothing().with_storage();
    holding(path, storage, sysinfo::Disk::available_space)
}

#[cfg(not(any(unix, windows)))]
fn measured(_: &Path) -> Option<u64> {
    None
}

/// whether `one` and `other`, which must exist, are on one disk; none when the system does not
/// say.
pub(crate) fn same_disk(one: &Path, other: &Path) -> Option<bool> {
    Some(disk(one)? == disk(other)?)
}

/// the number the system gives the disk holding `path`, which must exist; none when it does not
/// say.
#[cfg(unix)]
pub(crate) fn disk(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|metadata| metadata.dev())
}

#[cfg(windows)]
pub(crate) fn disk(path: &Path) -> Option<u64> {
    let handle = winapi_util::Handle::from_path_any(path).ok()?;
    winapi_util::file::information(&handle)
        .ok()
        .map(|information| information.volume_serial_number())
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn disk(_: &Path) -> Option<u64> {
    None
}

/// how far `needed` bytes pass what a disk has `free`, none when they fit or the disk does not say.
pub(crate) fn short(needed: u64, free: Option<u64>) -> Option<u64> {
    free.and_then(|free| needed.checked_sub(free))
        .filter(|short| *short > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FAT32 holds a file of 4 GiB less one byte and nothing larger; exFAT holds larger ones.
    #[test]
    fn fat32_holds_files_up_to_4_gib_less_one_byte() {
        for (filesystem, size, holds) in [
            (Filesystem::Fat, FAT_LARGEST - 1, true),
            (Filesystem::Fat, FAT_LARGEST, true),
            (Filesystem::Fat, FAT_LARGEST + 1, false),
            (Filesystem::Fat, u64::MAX, false),
            (Filesystem::Exfat, FAT_LARGEST + 1, true),
            (Filesystem::Other, u64::MAX, true),
        ] {
            assert_eq!(filesystem.holds(size), holds, "{filesystem:?} {size}");
        }
        assert_eq!(FAT_LARGEST, 4_294_967_295);
    }

    #[test]
    fn filesystems_are_told_apart_by_name_and_magic() {
        for name in ["vfat", "msdos", "FAT32", "fat", "FAT16", "msdosfs"] {
            assert_eq!(Filesystem::named(name), Filesystem::Fat, "{name}");
        }
        for name in ["exfat", "exFAT"] {
            assert_eq!(Filesystem::named(name), Filesystem::Exfat, "{name}");
        }
        for name in ["hfs", "HFS", "hfsplus"] {
            assert_eq!(Filesystem::named(name), Filesystem::Hfs, "{name}");
        }
        for name in ["ntfs", "refs", "apfs", "ext4", "not-exfat", ""] {
            assert_eq!(Filesystem::named(name), Filesystem::Other, "{name}");
        }
        assert_eq!(Filesystem::from_magic(0x4d44), Filesystem::Fat);
        assert_eq!(Filesystem::from_magic(0x2011_bab0), Filesystem::Exfat);
        assert_eq!(Filesystem::from_magic(0x482b), Filesystem::Hfs);
        assert_eq!(Filesystem::from_magic(0x4244), Filesystem::Hfs);
        assert_eq!(Filesystem::from_magic(0x9123_683e), Filesystem::Btrfs);
        assert_eq!(Filesystem::named("btrfs"), Filesystem::Btrfs);
        assert_eq!(Filesystem::from_magic(0x5846_5342), Filesystem::Xfs);
        assert_eq!(Filesystem::named("xfs"), Filesystem::Xfs);
        assert!(!Filesystem::Hfs.serializes() && Filesystem::Exfat.serializes());
        assert!(!Filesystem::Btrfs.serializes() && Filesystem::Btrfs.holds(FAT_LARGEST + 1));
        for magic in [-1, 0, 0xef53] {
            assert_eq!(Filesystem::from_magic(magic), Filesystem::Other);
        }
    }

    #[test]
    fn only_bytes_past_what_is_free_fall_short() {
        assert_eq!(short(10, Some(4)), Some(6));
        assert_eq!(short(10, Some(10)), None);
        assert_eq!(short(10, Some(11)), None);
        assert_eq!(short(0, Some(0)), None);
        // a disk that does not say is never short
        assert_eq!(short(u64::MAX, None), None);
    }

    #[test]
    fn a_real_disk_tells_its_free_space() {
        let folder = tempfile::tempdir().unwrap();
        assert!(measured(folder.path()).is_some_and(|free| free > 0));
        assert_eq!(measured(&folder.path().join("missing")), None);
    }
}
