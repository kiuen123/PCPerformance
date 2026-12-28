//! Decides whether a program may be started with this app's admin rights: only if nobody without
//! admin rights could have replaced it, or anything it loads from its own folder.

use std::path::{Path, PathBuf};

/// `path` with links resolved, in the plain `C:\...` form. None for network and other special paths.
#[cfg(windows)]
pub fn resolve_local(path: &Path) -> Option<PathBuf> {
    let full = std::fs::canonicalize(path).ok()?;
    let plain = full.to_str()?.strip_prefix(r"\\?\")?;
    (plain.as_bytes().get(1) == Some(&b':')).then(|| PathBuf::from(plain))
}

#[cfg(not(windows))]
pub fn resolve_local(path: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(path).ok()
}

/// Whether only administrators and Windows itself can change `dir`, anything in it, or the folders
/// above it. Anything that cannot be checked counts as unsafe. `dir` comes from `resolve_local`.
#[cfg(windows)]
pub fn is_admin_only(dir: &Path) -> bool {
    use windows::Win32::Storage::FileSystem::{DELETE, FILE_DELETE_CHILD};

    // Someone who may only add new entries further up cannot replace the existing ones.
    let parents_safe = dir.ancestors().skip(1).all(|parent| {
        // The root of a drive cannot be deleted or renamed, whatever its permissions say.
        let is_root = parent.parent().is_none();
        only_admins_have(parent, FILE_DELETE_CHILD.0 | if is_root { 0 } else { DELETE.0 })
    });
    parents_safe && tree_is_admin_only(dir)
}

#[cfg(not(windows))]
pub fn is_admin_only(_dir: &Path) -> bool {
    true
}

#[cfg(windows)]
fn tree_is_admin_only(dir: &Path) -> bool {
    use windows::Win32::Storage::FileSystem::{DELETE, FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_DELETE_CHILD};

    // For a file, the bits of FILE_ADD_FILE and FILE_ADD_SUBDIRECTORY mean writing and appending.
    let change = FILE_ADD_FILE.0 | FILE_ADD_SUBDIRECTORY.0 | DELETE.0;
    if !only_admins_have(dir, change | FILE_DELETE_CHILD.0) {
        return false;
    }
    let Ok(mut entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.all(|entry| {
        let Ok(entry) = entry else { return false };
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => tree_is_admin_only(&entry.path()),
            Ok(kind) if kind.is_file() => only_admins_have(&entry.path(), change),
            _ => false, // a link leads to a place that was not checked
        }
    })
}

/// Whether nobody but administrators and Windows owns `path` or holds any of `rights` on it.
#[cfg(windows)]
fn only_admins_have(path: &Path, rights: u32) -> bool {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{LocalFree, ERROR_SUCCESS, GENERIC_ALL, GENERIC_WRITE, HLOCAL};
    use windows::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
    use windows::Win32::Security::{
        GetAce, ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, INHERIT_ONLY_ACE, OWNER_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, PSID,
    };
    use windows::Win32::Storage::FileSystem::{WRITE_DAC, WRITE_OWNER};

    const ALLOWED: u8 = 0;
    const DENIED: u8 = 1;
    const ALLOWED_CALLBACK: u8 = 9; // same layout as ALLOWED up to the SID

    let rights = rights | WRITE_DAC.0 | WRITE_OWNER.0 | GENERIC_WRITE.0 | GENERIC_ALL.0;
    let mut owner = PSID::default();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        let status = GetNamedSecurityInfoW(
            &HSTRING::from(path.as_os_str()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            Some(&mut dacl),
            None,
            &mut descriptor,
        );
        if status != ERROR_SUCCESS {
            return false;
        }
        // The owner may always change the permissions. No list at all means full access for everyone.
        let mut safe = !owner.is_invalid() && is_admin_sid(owner) && !dacl.is_null();
        if safe {
            for index in 0..u32::from((*dacl).AceCount) {
                let mut ace = std::ptr::null_mut();
                if GetAce(dacl, index, &mut ace).is_err() {
                    safe = false;
                    break;
                }
                let header = &*ace.cast::<ACE_HEADER>();
                if header.AceType == DENIED || u32::from(header.AceFlags) & INHERIT_ONLY_ACE.0 != 0 {
                    continue;
                }
                if header.AceType != ALLOWED && header.AceType != ALLOWED_CALLBACK {
                    safe = false;
                    break;
                }
                let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
                let sid = PSID(std::ptr::addr_of_mut!((*ace).SidStart).cast());
                if (*ace).Mask & rights != 0 && !is_admin_sid(sid) {
                    safe = false;
                    break;
                }
            }
        }
        let _ = LocalFree(HLOCAL(descriptor.0));
        safe
    }
}

/// SYSTEM, the Administrators group and TrustedInstaller.
#[cfg(windows)]
unsafe fn is_admin_sid(sid: windows::Win32::Security::PSID) -> bool {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;

    const ADMIN_SIDS: [&str; 3] =
        ["S-1-5-18", "S-1-5-32-544", "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464"];

    let mut text = PWSTR::null();
    if ConvertSidToStringSidW(sid, &mut text).is_err() {
        return false;
    }
    let known = text.to_string().is_ok_and(|sid| ADMIN_SIDS.contains(&sid.as_str()));
    let _ = LocalFree(HLOCAL(text.0.cast()));
    known
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn windows_folder_is_safe_and_user_folder_is_not() {
        let system = PathBuf::from(std::env::var("SystemRoot").unwrap()).join(r"System32\drivers\etc");
        assert!(is_admin_only(&resolve_local(&system).unwrap()));

        let dir = std::env::temp_dir().join(format!("pcperf_trust_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let safe = is_admin_only(&resolve_local(&dir).unwrap());
        let _ = std::fs::remove_dir(&dir);
        assert!(!safe);
        assert!(!is_admin_only(Path::new(r"C:\no such folder")));
    }

    #[test]
    fn network_paths_are_refused() {
        assert_eq!(resolve_local(Path::new(r"\\localhost\no-such-share\x")), None);
    }
}
