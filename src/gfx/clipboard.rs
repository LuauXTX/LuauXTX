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
    let images = clipboard.clone();
    gfx.set(
        "getClipboardImage",
        lua.create_function(move |lua, ()| {
            let image = images.with("clipboard.readImage", |c| match c.get_image() {
                Ok(i) => Ok(Some(i)),
                Err(arboard::Error::ContentNotAvailable) => Ok(None),
                Err(e) => Err(e),
            })?;
            let Some(image) = image else { return Ok(None) };
            let t = lua.create_table()?;
            t.set("width", image.width)?;
            t.set("height", image.height)?;
            t.set("data", lua.create_buffer(&image.bytes)?)?;
            Ok(Some(t))
        })?,
    )?;
    let images = clipboard.clone();
    gfx.set(
        "setClipboardImage",
        lua.create_function(move |_, image: Table| {
            let width = image.get::<usize>("width")?;
            let height = image.get::<usize>("height")?;
            let bytes = image.get::<mlua::Buffer>("data")?;
            if width == 0
                || height == 0
                || width.checked_mul(height).and_then(|n| n.checked_mul(4)) != Some(bytes.len())
            {
                return Err(Error::runtime(
                    "expected a nonempty width * height * 4 RGBA buffer",
                ));
            }
            images.with("clipboard.writeImage", |c| {
                c.set_image(arboard::ImageData {
                    width,
                    height,
                    bytes: bytes.to_vec().into(),
                })
            })
        })?,
    )?;
    let files = clipboard.clone();
    gfx.set(
        "getClipboardFiles",
        lua.create_function(move |_, ()| {
            files.with("clipboard.readFiles", |c| match c.get().file_list() {
                Ok(paths) => Ok(Some(
                    paths
                        .iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect::<Vec<_>>(),
                )),
                Err(arboard::Error::ContentNotAvailable) => Ok(None),
                Err(e) => Err(e),
            })
        })?,
    )?;
    let files = clipboard.clone();
    gfx.set(
        "setClipboardFiles",
        lua.create_function(move |_, paths: Vec<String>| {
            if paths.is_empty()
                || paths
                    .iter()
                    .any(|p| p.contains('\0') || !std::path::Path::new(p).is_absolute())
            {
                return Err(Error::runtime("expected absolute file paths"));
            }
            files.with("clipboard.writeFiles", |c| c.set().file_list(&paths))
        })?,
    )?;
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
