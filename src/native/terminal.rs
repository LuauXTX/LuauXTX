use super::*;
use crossterm::{
    cursor,
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute, terminal as term,
};
use mlua::UserDataMethods;
use std::{
    io::{self, IsTerminal, Read, Write},
    sync::atomic::{AtomicBool, Ordering},
};
use tokio_util::sync::CancellationToken;
pub(super) struct Cancel(pub CancellationToken);
impl UserData for Cancel {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("cancel", |_, s, ()| {
            s.0.cancel();
            Ok(())
        });
        m.add_async_method(
            "run",
            |_, s, (callback, args): (Function, MultiValue)| async move {
                tokio::select! {
                    biased;
                    _ = s.0.cancelled() => Err(LuaError::runtime("operation cancelled")),
                    result = callback.call_async::<MultiValue>(args) => result,
                }
            },
        );
    }
}
static READING: AtomicBool = AtomicBool::new(false);
pub(super) struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        READING.store(false, Ordering::Release);
    }
}
pub(super) fn stdin_lock() -> LuaResult<Guard> {
    if READING.swap(true, Ordering::AcqRel) {
        Err(LuaError::runtime("stdin is already in use"))
    } else {
        Ok(Guard)
    }
}
struct Raw(bool);
impl Drop for Raw {
    fn drop(&mut self) {
        if self.0 {
            let _ = term::disable_raw_mode();
        }
    }
}

async fn read(lua: Lua, (kind, prompt): (String, Option<String>)) -> LuaResult<Value> {
    let _guard = stdin_lock()?;
    let tty = io::stdin().is_terminal();
    if tty && let Some(prompt) = prompt {
        let mut out = io::stderr();
        write!(out, "{prompt}")?;
        out.flush()?;
    }
    if !tty {
        if kind == "key" {
            return Err(LuaError::runtime("readKey requires a terminal"));
        }
        loop {
            if let Some(value) = redirected(kind == "all", false)? {
                return match value {
                    Some(b) => Ok(Value::String(lua.create_string(b)?)),
                    None => Ok(Value::Nil),
                };
            }
            tokio::time::sleep(Duration::from_millis(8)).await;
        }
    }
    let was_raw = term::is_raw_mode_enabled()?;
    if !was_raw {
        term::enable_raw_mode()?
    }
    let _raw = Raw(!was_raw);
    let mut text = String::new();
    let echo = kind != "password" && io::stderr().is_terminal();
    loop {
        if !event::poll(Duration::ZERO)? {
            tokio::time::sleep(Duration::from_millis(12)).await;
            continue;
        }
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            return Err(LuaError::runtime("terminal input interrupted"));
        }
        if kind == "key" {
            let t = lua.create_table()?;
            let name = match key.code {
                KeyCode::Char(c) => {
                    t.set("text", c.to_string())?;
                    c.to_string()
                }
                KeyCode::F(n) => format!("f{n}"),
                code => format!("{code:?}").to_lowercase(),
            };
            t.set("name", name)?;
            t.set("ctrl", ctrl)?;
            t.set("shift", key.modifiers.contains(KeyModifiers::SHIFT))?;
            t.set("alt", key.modifiers.contains(KeyModifiers::ALT))?;
            return Ok(Value::Table(t));
        }
        match key.code {
            KeyCode::Char('d' | 'z') if ctrl => {
                if kind != "all" && text.is_empty() {
                    return Ok(Value::Nil);
                }
                break;
            }
            KeyCode::Enter => {
                if io::stderr().is_terminal() {
                    eprint!("\r\n")
                }
                if kind != "all" {
                    break;
                }
                text.push('\n')
            }
            KeyCode::Backspace if !text.ends_with('\n') => {
                if text.pop().is_some() && echo {
                    eprint!("\x08 \x08")
                }
            }
            KeyCode::Char(c) if !ctrl => {
                text.push(c);
                if echo {
                    eprint!("{c}")
                }
            }
            KeyCode::Tab => {
                text.push('\t');
                if echo {
                    eprint!("\t")
                }
            }
            _ => {}
        }
    }
    Ok(Value::String(lua.create_string(text)?))
}
pub(super) fn install(lua: &Lua, n: &Table) -> LuaResult<()> {
    n.set(
        "cancel_token",
        lua.create_function(|_, ()| Ok(Cancel(CancellationToken::new())))?,
    )?;
    n.set("input", lua.create_async_function(read)?)?;
    n.set(
        "tty",
        lua.create_function(|_, which: String| {
            Ok(match which.as_str() {
                "stdin" => io::stdin().is_terminal(),
                "stderr" => io::stderr().is_terminal(),
                _ => io::stdout().is_terminal(),
            })
        })?,
    )?;
    n.set(
        "output",
        lua.create_function(|_, (err, data): (bool, Option<LuaString>)| {
            let write = |out: &mut dyn Write| -> io::Result<()> {
                if let Some(v) = data {
                    out.write_all(&v.as_bytes())
                } else {
                    out.flush()
                }
            };
            if err {
                write(&mut io::stderr())?
            } else {
                write(&mut io::stdout())?
            }
            Ok(())
        })?,
    )?;
    n.set(
        "term_size",
        lua.create_function(|_, ()| {
            if !io::stdout().is_terminal() {
                return Ok((None, None));
            }
            Ok(match term::size() {
                Ok((w, h)) => (Some(w), Some(h)),
                Err(_) => (None, None),
            })
        })?,
    )?;
    n.set(
        "term_control",
        lua.create_function(|_, (op, x, y): (String, Option<u16>, Option<u16>)| {
            if !io::stdout().is_terminal() {
                return Ok(false);
            }
            let mut out = io::stdout();
            match op.as_str() {
                "show" => execute!(out, cursor::Show)?,
                "hide" => execute!(out, cursor::Hide)?,
                "move" => execute!(out, cursor::MoveTo(x.unwrap_or(0), y.unwrap_or(0)))?,
                "line" => execute!(out, term::Clear(term::ClearType::CurrentLine))?,
                "clear" => execute!(out, term::Clear(term::ClearType::All), cursor::MoveTo(0, 0))?,
                _ => return Err(LuaError::runtime("unknown terminal command")),
            }
            Ok(true)
        })?,
    )?;
    Ok(())
}

// Do not leave a blocking reader thread behind when a wait is cancelled or a
// shared runtime unloads. Only one consumer may remove bytes from this queue.
static INPUT: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());

#[cfg(windows)]
fn ready() -> io::Result<bool> {
    use windows_sys::Win32::{
        Foundation::ERROR_BROKEN_PIPE,
        Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType},
        System::{
            Console::{GetStdHandle, STD_INPUT_HANDLE},
            Pipes::PeekNamedPipe,
        },
    };
    unsafe {
        let h = GetStdHandle(STD_INPUT_HANDLE);
        if GetFileType(h) != FILE_TYPE_PIPE {
            return Ok(true);
        }
        let mut n = 0;
        if PeekNamedPipe(
            h,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut n,
            std::ptr::null_mut(),
        ) == 0
        {
            let e = io::Error::last_os_error();
            if e.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) {
                return Ok(true);
            }
            return Err(e);
        }
        Ok(n > 0)
    }
}
#[cfg(unix)]
fn ready() -> io::Result<bool> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let stdin = io::stdin();
    Ok(poll(
        &mut [PollFd::new(&stdin, PollFlags::IN)],
        Some(&Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        }),
    )? > 0)
}
pub(super) fn redirected(all: bool, blocking: bool) -> LuaResult<Option<Option<Vec<u8>>>> {
    let mut bytes = INPUT
        .lock()
        .map_err(|_| LuaError::runtime("input unavailable"))?;
    let mut scanned = 0;
    let start = bytes.len();
    loop {
        if !all && let Some(pos) = memchr::memchr(b'\n', &bytes[scanned..]) {
            let mut line: Vec<_> = bytes.drain(..=scanned + pos).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return Ok(Some(Some(line)));
        }
        if !blocking && !ready()? {
            return Ok(None);
        }
        scanned = bytes.len();
        let mut buf = [0; 16384];
        let n = io::stdin().read(&mut buf)?;
        if n == 0 {
            if bytes.is_empty() && !all {
                return Ok(Some(None));
            }
            return Ok(Some(Some(std::mem::take(&mut *bytes))));
        }
        bytes.extend_from_slice(&buf[..n]);
        if !blocking && bytes.len() - start >= 256 * 1024 {
            return Ok(None);
        }
    }
}
