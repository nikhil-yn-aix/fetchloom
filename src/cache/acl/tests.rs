use super::*;

const OWNER: &str = "S-1-5-21-111-222-333-1001";
const OTHER: &str = "S-1-5-21-111-222-333-1002";
const INSTALLER: &str = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

fn list(entries: &str) -> String {
    format!("O:{OWNER}D:PAI{entries}")
}

#[test]
fn only_the_owner_system_administrators_and_trustedinstaller_may_write_a_private_folder() {
    for sddl in [
        list(&format!(
            "(A;OICI;FA;;;{OWNER})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;{INSTALLER})"
        )),
        "O:BAD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)".to_owned(),
        list("(A;OICIIO;FA;;;CO)(A;;FA;;;S-1-5-18)(A;;FA;;;S-1-5-32-544)"),
        list(&format!("(A;;FA;;;{})", OWNER.to_lowercase())),
        // nothing but the owner's own right to change the list
        "O:BAD:".to_owned(),
    ] {
        assert_eq!(of(&sddl), Writers::Trusted, "{sddl}");
    }
}

#[test]
fn others_may_read_a_folder_and_not_change_it() {
    for rights in ["0x1200a9", "FRFX", "FR", "GR", "GRGX", "RC", "0x120089"] {
        let sddl = list(&format!("(A;OICI;FA;;;SY)(A;OICI;{rights};;;BU)"));
        assert_eq!(of(&sddl), Writers::Trusted, "{rights}");
    }
}

#[test]
fn another_principal_with_any_right_to_change_the_folder_is_a_writer() {
    for (who, rights) in [
        ("BU", "0x1301bf"),
        ("BU", "FA"),
        ("BU", "FW"),
        ("WD", "FW"),
        ("AU", "GA"),
        ("AU", "GW"),
        // create folders, as the root of a drive gives Users
        ("BU", "LC"),
        ("BU", "DC"),
        ("BU", "0x10000"),
        ("BU", "SD"),
        ("BU", "WD"),
        ("BU", "WO"),
        ("BU", "0x40000"),
        ("BU", "0x80000"),
        ("BU", "0x40"),
        ("BU", "0x100"),
        ("BU", "FRWD"),
        (OTHER, "FA"),
        ("DA", "FA"),
        // the account that made the folder, when Administrators own it, as an elevated prompt's
        // folders are
        ("LA", "FA"),
    ] {
        let sddl = list(&format!("(A;OICI;FA;;;SY)(A;OICI;{rights};;;{who})"));
        assert_eq!(of(&sddl), Writers::Others, "{who} {rights}");
    }
    // the first entries a user's own folder on a new drive inherits from the drive's root
    let inherited = "O:BAD:PAI(A;OICIIO;FA;;;CO)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)(A;CI;LC;;;BU)(A;CIIO;DC;;;BU)";
    assert_eq!(of(inherited), Writers::Others);
}

#[test]
fn a_deny_entry_only_takes_rights_away() {
    let sddl = list(&format!("(D;;FA;;;BU)(A;;FA;;;{OWNER})(OD;;FA;;;WD)"));
    assert_eq!(of(&sddl), Writers::Trusted);
}

#[test]
fn a_list_with_no_limits_lets_everyone_write() {
    assert_eq!(of("O:BAD:NO_ACCESS_CONTROL"), Writers::Others);
    assert_eq!(of("O:BAD:PNO_ACCESS_CONTROL"), Writers::Others);
}

#[test]
fn what_cannot_be_placed_counts_against_the_folder() {
    for sddl in [
        String::new(),
        "hello".to_owned(),
        // no access list at all
        format!("O:{OWNER}"),
        // unbalanced parentheses
        list("(A;;FA;;;BU"),
        list("(A;;FA;;;BU))"),
        list("junk(A;;FR;;;BU)"),
        // too few fields
        list("(A;;FR;;BU)"),
        // rights it has no name for
        list("(A;;ZZ;;;BU)"),
        list("(A;;0xZZ;;;BU)"),
        list("(A;;FRF;;;BU)"),
        list("(A;;12;;;BU)"),
        // an entry type that has no place in an access list
        list("(AU;SA;FA;;;BU)"),
        list("(;;FR;;;BU)"),
    ] {
        assert_eq!(of(&sddl), Writers::Unknown, "{sddl}");
    }
}

#[test]
fn a_writer_outweighs_an_entry_that_cannot_be_placed() {
    let unplaced = "(A;;ZZ;;;BU)";
    assert_eq!(
        of(&list(&format!("{unplaced}(A;;FW;;;WD)"))),
        Writers::Others
    );
    assert_eq!(
        of(&list(&format!("(A;;FW;;;WD){unplaced}"))),
        Writers::Others
    );
    assert_eq!(
        of(&list(&format!("(A;;FR;;;WD){unplaced}"))),
        Writers::Unknown
    );
}

/// an entry with a condition, whose own parentheses nest, is read as the plain entry it narrows.
#[test]
fn a_condition_in_an_entry_does_not_hide_its_rights() {
    let condition = r#"(XA;;FX;;;BU;(@User.Title=="PM" && (Member_of{SID(BA)})))"#;
    assert_eq!(of(&list(condition)), Writers::Trusted);
    let writing = condition.replace("FX", "FW");
    assert_eq!(of(&list(&writing)), Writers::Others);
}

/// real access lists, which windows keeps for a folder in a new temporary folder.
#[cfg(windows)]
mod folders {
    use std::path::Path;

    use windows_permissions::constants::{SeObjectType, SecurityInformation};
    use windows_permissions::wrappers::SetNamedSecurityInfo;
    use windows_permissions::{LocalBox, SecurityDescriptor};

    use super::super::{Writers, of_folder, sddl_of};
    use crate::space::Filesystem;

    /// replaces the access list of `folder` with the one `sddl` writes, protected from the
    /// folders above it.
    fn set_list(folder: &Path, sddl: &str) {
        let list: LocalBox<SecurityDescriptor> = sddl.parse().unwrap();
        SetNamedSecurityInfo(
            folder,
            SeObjectType::SE_FILE_OBJECT,
            SecurityInformation::Dacl | SecurityInformation::ProtectedDacl,
            None,
            None,
            list.dacl(),
            None,
        )
        .unwrap();
    }

    fn who(folder: &Path) -> (Writers, String) {
        (of_folder(folder), sddl_of(folder).unwrap_or_default())
    }

    /// the owner keeps its own access through owner rights, so the test can remove the folder.
    const PRIVATE: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;OW)";

    #[test]
    fn a_folder_is_private_until_someone_else_may_write_it() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path();
        // fat and exfat keep no permissions, and read as open to everyone
        if matches!(Filesystem::of(folder), Filesystem::Fat | Filesystem::Exfat) {
            return;
        }
        set_list(folder, PRIVATE);
        assert_eq!(who(folder).0, Writers::Trusted, "{}", who(folder).1);
        for (entry, writers) in [
            ("(A;OICI;0x1200a9;;;BU)", Writers::Trusted),
            ("(A;OICI;0x1301bf;;;BU)", Writers::Others),
            ("(A;OICI;GW;;;WD)", Writers::Others),
            ("(A;;FA;;;AU)", Writers::Others),
        ] {
            let list = PRIVATE.replace("(A;OICI;FA;;;OW)", &format!("(A;OICI;FA;;;OW){entry}"));
            set_list(folder, &list);
            assert_eq!(who(folder).0, writers, "{entry}: {}", who(folder).1);
        }
        set_list(folder, PRIVATE);
        assert_eq!(who(folder).0, Writers::Trusted, "{}", who(folder).1);
    }

    #[test]
    fn a_folder_that_cannot_be_read_counts_against_it() {
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(of_folder(&temp.path().join("missing")), Writers::Unknown);
    }
}
