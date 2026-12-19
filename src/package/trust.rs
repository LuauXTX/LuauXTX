//! Elevated launchers accept only protected local installations. Examine the
//! open file and parent directory handles, not their names or environment.
use crate::winhost;
use std::{
    fs::{File, OpenOptions},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{GENERIC_ALL, GENERIC_WRITE, LocalFree},
    Security::{
        Authorization::{ConvertSidToStringSidW, GetSecurityInfo, SE_FILE_OBJECT},
        *,
    },
    Storage::FileSystem::*,
    System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE},
};

unsafe fn privileged(sid: PSID) -> bool {
    let mut text = null_mut();
    // SAFETY: the SID is part of a live Windows security descriptor.
    unsafe {
        if sid.is_null() || ConvertSidToStringSidW(sid, &mut text) == 0 {
            return false;
        }
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1;
        }
        let value = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        const SYSTEM: &str = "S-1-5-18";
        const ADMINISTRATORS: &str = "S-1-5-32-544";
        const TRUSTED_INSTALLER: &str =
            "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";
        matches!(value.as_str(), SYSTEM | ADMINISTRATORS | TRUSTED_INSTALLER)
    }
}

fn protected(file: &File) -> bool {
    const WRITE: u32 = GENERIC_ALL
        | GENERIC_WRITE
        | DELETE
        | WRITE_DAC
        | WRITE_OWNER
        | FILE_WRITE_DATA
        | FILE_APPEND_DATA
        | FILE_WRITE_ATTRIBUTES
        | FILE_WRITE_EA
        | FILE_DELETE_CHILD;
    let mut owner = null_mut();
    let mut dacl = null_mut();
    let mut descriptor = null_mut();
    // SAFETY: GetSecurityInfo returns a self-contained descriptor. All SID
    // and ACE pointers remain borrowed until the one LocalFree below.
    unsafe {
        if GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut descriptor,
        ) != 0
        {
            return false;
        }
        let ok = privileged(owner)
            && !dacl.is_null()
            && (0..(*dacl).AceCount).all(|i| {
                let mut entry = null_mut();
                if GetAce(dacl, i as u32, &mut entry) == 0 {
                    return false;
                }
                let header = &*entry.cast::<ACE_HEADER>();
                if u32::from(header.AceFlags) & INHERIT_ONLY_ACE != 0 {
                    return true;
                }
                match header.AceType as u32 {
                    ACCESS_DENIED_ACE_TYPE => true,
                    ACCESS_ALLOWED_ACE_TYPE => {
                        let ace = entry.cast::<ACCESS_ALLOWED_ACE>();
                        (*ace).Mask & WRITE == 0
                            || privileged(std::ptr::addr_of_mut!((*ace).SidStart).cast())
                    }
                    // Unknown/conditional grants cannot establish trust.
                    _ => false,
                }
            });
        LocalFree(descriptor);
        ok
    }
}

// Hold directories without delete sharing until the loader has mapped the DLL.
pub fn guard(path: &Path, file: &File) -> Result<Vec<File>, String> {
    let root = ["ProgramFiles", "ProgramFilesX86"]
        .into_iter()
        .filter_map(|id| winhost::folder(id).ok())
        .filter_map(|dir| std::fs::canonicalize(dir).ok())
        .find(|dir| path.starts_with(dir))
        .ok_or("elevated runtime must be under a protected Program Files directory")?;
    if !protected(file) {
        return Err("elevated runtime DLL has an untrusted owner or write permissions".into());
    }
    let mut dirs = Vec::new();
    for dir in path.ancestors().skip(1) {
        let handle = OpenOptions::new()
            .access_mode(READ_CONTROL | FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(dir)
            .map_err(|e| format!("cannot verify {}: {e}", dir.display()))?;
        use std::os::windows::fs::MetadataExt;
        if handle
            .metadata()
            .map_err(|e| e.to_string())?
            .file_attributes()
            & FILE_ATTRIBUTE_REPARSE_POINT
            != 0
            || !protected(&handle)
        {
            return Err(format!(
                "untrusted elevated runtime directory {}",
                dir.display()
            ));
        }
        dirs.push(handle);
        if dir == root {
            return Ok(dirs);
        }
    }
    Err("cannot establish elevated runtime trust".into())
}
