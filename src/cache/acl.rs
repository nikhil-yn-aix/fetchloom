//! who may change a cache folder on windows, read from the folder's access list as SDDL text, the
//! form `ConvertSecurityDescriptorToStringSecurityDescriptor` writes. anything this reading
//! cannot place counts as a writer, since a wrong answer that the folder is private hides a real
//! exposure, and a wrong answer the other way only warns once too often.

#[cfg(test)]
mod tests;

/// what a folder's access list says about who may change what is in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Writers {
    /// no one but the owner, SYSTEM, Administrators and `TrustedInstaller` may write, delete or
    /// change permissions.
    Trusted,
    /// someone else may, or the list has no limits.
    Others,
    /// the list could not be read, or holds something this reading cannot place.
    Unknown,
}

/// who may change the folder at `folder`.
#[cfg(windows)]
pub(super) fn of_folder(folder: &std::path::Path) -> Writers {
    sddl_of(folder).map_or(Writers::Unknown, |sddl| of(&sddl))
}

/// the owner and access list of `folder` as SDDL text.
#[cfg(windows)]
fn sddl_of(folder: &std::path::Path) -> Option<String> {
    use windows_permissions::constants::{SeObjectType, SecurityInformation};
    use windows_permissions::wrappers::{
        ConvertSecurityDescriptorToStringSecurityDescriptor, GetNamedSecurityInfo,
    };
    let info = SecurityInformation::Owner | SecurityInformation::Dacl;
    let found = GetNamedSecurityInfo(folder, SeObjectType::SE_FILE_OBJECT, info).ok()?;
    ConvertSecurityDescriptorToStringSecurityDescriptor(&found, info)
        .ok()?
        .into_string()
        .ok()
}

/// SYSTEM, Administrators, `TrustedInstaller`, and the owner and creator owner that stand for
/// whoever owns the folder or what is made in it, each as SDDL writes it by name and by number.
const TRUSTED: [&str; 9] = [
    "SY",
    "S-1-5-18",
    "BA",
    "S-1-5-32-544",
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
    "OW",
    "S-1-3-4",
    "CO",
    "S-1-3-0",
];

/// the rights that read and nothing else: read data, read extended attributes, execute, read
/// attributes, read the access list, synchronize, and the generic read and execute.
const READING: u32 = 0x0000_0001
    | 0x0000_0008
    | 0x0000_0020
    | 0x0000_0080
    | 0x0002_0000
    | 0x0010_0000
    | 0x8000_0000
    | 0x2000_0000;

/// who may change what the access list in `sddl` guards. a deny entry is left out, since it can
/// only take rights away.
pub(super) fn of(sddl: &str) -> Writers {
    let Some((owner, dacl)) = sections(sddl) else {
        return Writers::Unknown;
    };
    let Some(dacl) = dacl else {
        return Writers::Unknown;
    };
    let (flags, entries) = dacl.split_at(dacl.find('(').unwrap_or(dacl.len()));
    let mut flags = flags;
    while let Some(rest) = ["P", "AI", "AR"]
        .iter()
        .find_map(|flag| flags.strip_prefix(flag))
    {
        flags = rest;
    }
    match flags {
        "" => {}
        "NO_ACCESS_CONTROL" => return Writers::Others,
        _ => return Writers::Unknown,
    }
    let Some(entries) = entries_of(entries) else {
        return Writers::Unknown;
    };
    let mut found = Writers::Trusted;
    for entry in entries {
        match writes(entry, owner) {
            Writers::Others => return Writers::Others,
            Writers::Unknown => found = Writers::Unknown,
            Writers::Trusted => {}
        }
    }
    found
}

/// the owner and the access list in `sddl`, where each section starts with its letter and a
/// colon outside any parenthesis. none when the text holds no section it can read.
fn sections(sddl: &str) -> Option<(Option<&str>, Option<&str>)> {
    let bytes = sddl.as_bytes();
    let mut depth = 0usize;
    let mut starts = Vec::new();
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => depth = depth.checked_sub(1)?,
            b'O' | b'G' | b'D' | b'S' if depth == 0 && bytes.get(at + 1) == Some(&b':') => {
                starts.push((*byte, at));
            }
            _ => {}
        }
    }
    if depth != 0 || starts.is_empty() {
        return None;
    }
    let mut owner = None;
    let mut dacl = None;
    for (index, (letter, at)) in starts.iter().enumerate() {
        let end = starts.get(index + 1).map_or(sddl.len(), |(_, next)| *next);
        let text = &sddl[at + 2..end];
        match letter {
            b'O' => owner = Some(text),
            b'D' => dacl = Some(text),
            _ => {}
        }
    }
    Some((owner, dacl))
}

/// the text inside each top-level parenthesis of `entries`. none when they do not pair.
fn entries_of(entries: &str) -> Option<Vec<&str>> {
    let mut found = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (at, character) in entries.char_indices() {
        match character {
            '(' => {
                if depth == 0 {
                    start = at + 1;
                }
                depth += 1;
            }
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    found.push(&entries[start..at]);
                }
            }
            _ if depth == 0 => return None,
            _ => {}
        }
    }
    (depth == 0).then_some(found)
}

/// what the entry `entry`, the text of one parenthesis, says: `Others` when it lets someone but
/// the owner write, `Unknown` when this reading cannot place it.
fn writes(entry: &str, owner: Option<&str>) -> Writers {
    let mut fields = entry.splitn(7, ';');
    let (Some(kind), Some(_flags), Some(rights), Some(_object), Some(_inherited), Some(who)) = (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    ) else {
        return Writers::Unknown;
    };
    match kind {
        "D" | "OD" | "XD" | "ZD" => return Writers::Trusted,
        // the entries of conditions and objects grant what they say at most, so each is read as
        // plain
        "A" | "OA" | "XA" | "ZA" => {}
        _ => return Writers::Unknown,
    }
    let same = |other: &str| who.eq_ignore_ascii_case(other);
    if TRUSTED.iter().any(|trusted| same(trusted)) || owner.is_some_and(same) {
        return Writers::Trusted;
    }
    match rights_of(rights) {
        Some(rights) if rights & !READING == 0 => Writers::Trusted,
        Some(_) => Writers::Others,
        None => Writers::Unknown,
    }
}

/// the rights in an entry's third field: hexadecimal, or two-letter names put together.
fn rights_of(text: &str) -> Option<u32> {
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        return u32::from_str_radix(hex, 16).ok();
    }
    if !text.is_ascii() || !text.len().is_multiple_of(2) {
        return None;
    }
    let mut rights = 0;
    for name in text.as_bytes().chunks(2) {
        rights |= named_rights(std::str::from_utf8(name).ok()?)?;
    }
    Some(rights)
}

/// the rights SDDL names with two letters, as `sddl.h` defines them.
fn named_rights(name: &str) -> Option<u32> {
    Some(match name {
        "GA" => 0x1000_0000,
        "GR" => 0x8000_0000,
        "GW" => 0x4000_0000,
        "GX" => 0x2000_0000,
        "RC" => 0x0002_0000,
        "SD" => 0x0001_0000,
        "WD" => 0x0004_0000,
        "WO" => 0x0008_0000,
        "RP" => 0x10,
        "WP" => 0x20,
        "CC" => 0x1,
        "DC" => 0x2,
        "LC" => 0x4,
        "SW" => 0x8,
        "LO" => 0x80,
        "DT" => 0x40,
        "CR" => 0x100,
        "FA" => 0x001F_01FF,
        "FR" => 0x0012_0089,
        "FW" => 0x0012_0116,
        "FX" => 0x0012_00A0,
        "KA" => 0x000F_003F,
        "KR" | "KX" => 0x0002_0019,
        "KW" => 0x0002_0006,
        _ => return None,
    })
}
