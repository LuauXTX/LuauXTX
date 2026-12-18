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
