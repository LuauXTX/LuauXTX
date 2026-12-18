-- Run on a disposable desktop only. This test replaces clipboard contents.
assert(process.getenv("LUAUXTX_TEST_CLIPBOARD") == "1")
local gfx = require("@luauxtx/gfx")
for _, text in {"hello", "Snow 雪 🌍", "line one\nline two"} do
    gfx.setClipboardText(text)
    assert(gfx.getClipboardText() == text)
end
assert(not pcall(gfx.setClipboardText, "embedded\0nul"))
assert(gfx.getClipboardText() == "line one\nline two")
