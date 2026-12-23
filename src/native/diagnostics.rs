use super::*;
#[cfg(windows)]
fn cpu() -> Option<f64> {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::Threading::{GetCurrentProcess, GetProcessTimes},
    };
    let (mut start, mut end, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    if unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut start,
            &mut end,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return None;
    }
    let ticks = |x: FILETIME| ((x.dwHighDateTime as u64) << 32) + x.dwLowDateTime as u64;
    Some((ticks(kernel) + ticks(user)) as f64 / 1e7)
}
#[cfg(not(windows))]
fn cpu() -> Option<f64> {
    None
}
pub(super) fn install(lua: &Lua, n: &Table) -> LuaResult<()> {
    let start = Instant::now();
    n.set(
        "stats",
        lua.create_function(move |lua, ()| {
            let t = lua.create_table()?;
            t.set("elapsed", start.elapsed().as_secs_f64())?;
            t.set("vmBytes", lua.used_memory())?;
            t.set("gcRunning", lua.gc_is_running())?;
            t.set("processCpuSeconds", cpu())?;
            t.set(
                "workers",
                workers::ACTIVE.load(std::sync::atomic::Ordering::Relaxed),
            )?;
            Ok(t)
        })?,
    )?;
    n.set(
        "collect",
        lua.create_function(|lua, ()| {
            let before = lua.used_memory();
            lua.gc_collect()?;
            Ok((before, lua.used_memory()))
        })?,
    )
}
