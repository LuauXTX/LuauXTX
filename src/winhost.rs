//! Shared between the VM and the minimal Windows launcher.
use std::{io, mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

pub fn elevated() -> io::Result<bool> {
    // SAFETY: request only TOKEN_QUERY. Release the token on all paths.
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut info = TOKEN_ELEVATION::default();
        let mut size = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&mut info as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        );
        let result = if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(info.TokenIsElevated != 0)
        };
        CloseHandle(token);
        result
    }
}

pub fn folder(name: &str) -> io::Result<String> {
    use windows_sys::Win32::{System::Com::CoTaskMemFree, UI::Shell::*};
    let id = match name {
        "ProgramFiles" => FOLDERID_ProgramFiles,
        "ProgramFilesX86" => FOLDERID_ProgramFilesX86,
        "ProgramData" => FOLDERID_ProgramData,
        "LocalAppData" => FOLDERID_LocalAppData,
        "RoamingAppData" => FOLDERID_RoamingAppData,
        "StartMenu" => FOLDERID_StartMenu,
        "CommonStartMenu" => FOLDERID_CommonStartMenu,
        "Programs" => FOLDERID_Programs,
        "CommonPrograms" => FOLDERID_CommonPrograms,
        "Desktop" => FOLDERID_Desktop,
        "PublicDesktop" => FOLDERID_PublicDesktop,
        "Documents" => FOLDERID_Documents,
        "Downloads" => FOLDERID_Downloads,
        "Profile" => FOLDERID_Profile,
        "Windows" => FOLDERID_Windows,
        "System" => FOLDERID_System,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unknown Windows known folder",
            ));
        }
    };
    // SAFETY: the shell allocates a terminated path with the COM allocator.
    unsafe {
        let mut path = null_mut();
        let hr = SHGetKnownFolderPath(&id, KF_FLAG_DONT_VERIFY as u32, null_mut(), &mut path);
        let result = if hr < 0 || path.is_null() {
            Err(io::Error::other(format!(
                "SHGetKnownFolderPath({name}) failed: {hr:#x}"
            )))
        } else {
            let mut len = 0;
            while *path.add(len) != 0 {
                len += 1;
            }
            String::from_utf16(std::slice::from_raw_parts(path, len)).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "invalid UTF-16 folder name")
            })
        };
        CoTaskMemFree(path.cast());
        result
    }
}
