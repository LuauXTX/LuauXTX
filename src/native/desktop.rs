use super::*;
pub(super) fn install(lua: &Lua, n: &Table) -> LuaResult<()> {
    n.set("desktop_supported", cfg!(windows))?;
    n.set("monitors", lua.create_function(|lua, ()| monitors(lua))?)?;
    n.set("power", lua.create_function(|lua, ()| power(lua))?)?;
    n.set(
        "notify",
        lua.create_async_function(
            |_, (title, body, icon): (String, String, Option<String>)| async move {
                #[cfg(windows)]
                {
                    tokio::task::spawn_blocking(move || {
                        let mut notification = notify_rust::Notification::new();
                        notification.summary(&title).body(&body);
                        if let Some(icon) = icon {
                            notification.icon(&icon);
                        }
                        notification.show().map(|_| ()).map_err(|e| e.to_string())
                    })
                    .await
                    .map_err(LuaError::external)?
                    .map_err(LuaError::runtime)
                }
                #[cfg(not(windows))]
                {
                    let _ = (title, body, icon);
                    Err::<(), _>(LuaError::runtime(
                        "notifications unsupported on this platform",
                    ))
                }
            },
        )?,
    )?;
    Ok(())
}
#[cfg(not(windows))]
fn monitors(_: &Lua) -> LuaResult<Table> {
    Err(LuaError::runtime(
        "monitor enumeration unsupported on this platform",
    ))
}
#[cfg(not(windows))]
fn power(_: &Lua) -> LuaResult<Option<Table>> {
    Ok(None)
}
#[cfg(windows)]
fn power(lua: &Lua) -> LuaResult<Option<Table>> {
    use windows_sys::Win32::System::Power::*;
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) } == 0 {
        return Err(LuaError::external(std::io::Error::last_os_error()));
    }
    let t = lua.create_table()?;
    if s.ACLineStatus <= 1 {
        t.set("ac", s.ACLineStatus == 1)?;
    }
    if s.BatteryFlag != 255 {
        let present = s.BatteryFlag & 128 == 0;
        t.set("hasBattery", present)?;
        if present {
            t.set("charging", s.BatteryFlag & 8 != 0)?;
        }
    }
    if s.BatteryLifePercent <= 100 {
        t.set("percent", s.BatteryLifePercent)?;
    }
    if s.BatteryLifeTime != u32::MAX {
        t.set("secondsRemaining", s.BatteryLifeTime)?;
    }
    Ok(Some(t))
}
#[cfg(windows)]
fn monitors(lua: &Lua) -> LuaResult<Table> {
    use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*, UI::HiDpi::*};
    unsafe extern "system" fn collect(h: HMONITOR, _: HDC, _: *mut RECT, p: isize) -> i32 {
        // EnumDisplayMonitors invokes callbacks synchronously on this thread.
        unsafe { (*(p as *mut Vec<HMONITOR>)).push(h) };
        1
    }
    let mut handles = Vec::<HMONITOR>::new();
    let out = lua.create_table()?;
    unsafe {
        if EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(collect),
            (&mut handles as *mut Vec<HMONITOR>) as isize,
        ) == 0
        {
            return Err(LuaError::external(std::io::Error::last_os_error()));
        }
        for h in handles {
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = std::mem::size_of_val(&info) as u32;
            if GetMonitorInfoW(h, &mut info.monitorInfo) == 0 {
                continue;
            }
            let t = lua.create_table()?;
            let rect = info.monitorInfo.rcMonitor;
            let end = info
                .szDevice
                .iter()
                .position(|v| *v == 0)
                .unwrap_or(info.szDevice.len());
            t.set("name", String::from_utf16_lossy(&info.szDevice[..end]))?;
            t.set("x", rect.left)?;
            t.set("y", rect.top)?;
            t.set("primary", info.monitorInfo.dwFlags & 1 != 0)?;
            let mut mode = DEVMODEW::default();
            mode.dmSize = std::mem::size_of_val(&mode) as u16;
            if EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0 {
                t.set("width", mode.dmPelsWidth)?;
                t.set("height", mode.dmPelsHeight)?;
                if mode.dmDisplayFrequency > 1 {
                    t.set("refreshRate", mode.dmDisplayFrequency)?;
                }
            }
            let (mut x, mut y) = (0, 0);
            if GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut x, &mut y) == 0 {
                t.set("dpi", x)?;
                t.set("scale", x as f64 / 96.)?;
            }
            out.push(t)?;
        }
    }
    Ok(out)
}
