//! Text clipboard shared by this VM's windows. Connect only on first use.
//! On X11 the owner must stay alive to serve paste requests.
use arboard::Clipboard;
use mlua::{Error, Lua, Result, Table, Value};
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
struct TextClipboard(RefCell<Option<Clipboard>>);

impl TextClipboard {
    fn with<T>(
        &self,
        operation: &str,
        f: impl FnOnce(&mut Clipboard) -> std::result::Result<T, arboard::Error>,
    ) -> Result<T> {
        let failure = |e| Error::runtime(format!("{operation} failed: {e}"));
        let mut slot = self
            .0
            .try_borrow_mut()
            .map_err(|_| Error::runtime("clipboard is busy"))?;
        if slot.is_none() {
            *slot = Some(Clipboard::new().map_err(failure)?);
        }
        f(slot.as_mut().unwrap()).map_err(failure)
    }
}

pub(super) fn install(lua: &Lua, gfx: &Table) -> Result<()> {
    let clipboard = Rc::new(TextClipboard::default());
    let reader = clipboard.clone();
    gfx.set(
        "getClipboardText",
        lua.create_function(move |_, ()| {
            reader.with("gfx.getClipboardText", |clip| match clip.get_text() {
                Ok(text) => Ok(Some(text)),
                Err(arboard::Error::ContentNotAvailable) => Ok(None),
                Err(e) => Err(e),
            })
        })?,
    )?;
    gfx.set(
        "setClipboardText",
        lua.create_function(move |_, value: Value| {
            let Value::String(value) = value else {
                return Err(Error::runtime("gfx.setClipboardText expects a string"));
            };
            let text = value
                .to_str()
                .map_err(|_| Error::runtime("clipboard text must be valid UTF-8"))?;
            if text.contains('\0') {
                return Err(Error::runtime("clipboard text cannot contain NUL"));
            }
            clipboard.with("gfx.setClipboardText", |clip| clip.set_text(&*text))
        })?,
    )?;
    Ok(())
}
