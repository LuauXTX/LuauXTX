local utf16 = require("@luauxtx/serde/utf16")
assert(utf16 == require("@xtx/serde/utf16"))
local function raw(s, options)
    local data = utf16.encode(s, options)
    assert(typeof(data) == "buffer")
    return buffer.tostring(data)
end
assert(raw("") == "")
assert(raw("A😀") == "A\0\x3D\xD8\x00\xDE")
assert(raw("A😀", { endian = "big", bom = true, nullTerminated = true })
    == "\xFE\xFF\0A\xD8\x3D\xDE\x00\0\0")
assert(raw("", {bom = true}) == "\xFF\xFE")
for _, endian in ipairs({"big", "little"}) do
    for _, bom in ipairs({true, false}) do
        for _, terminated in ipairs({true, false}) do
            local opts = {endian = endian, bom = bom, nullTerminated = terminated}
            for _, text in ipairs({"", "Hello", "文字🐙", "\0a\0\0", "\u{FEFF}x", "\u{10FFFF}"}) do
                local data = utf16.encode(text, opts)
                assert(utf16.decode(data, opts) == text)
                if bom then
                    assert(utf16.decode(data, {bom = true, nullTerminated = terminated}) == text)
                end
            end
        end
    end
end
local function invalid(bytes, opts)
    assert(not pcall(utf16.decode, buffer.fromstring(bytes), opts))
end
invalid("x")
invalid("\0\xD8")
invalid("\0\xDC")
invalid("\0\xD8A\0")
invalid("A\0", {bom = true})
invalid("\xFF\xFE", {bom = true, endian = "big"})
invalid("\0A", {nullTerminated = true})
invalid("", {nullTerminated = true})
invalid("", {endian = "middle"})
assert(not pcall(utf16.encode, "\xC0\x80"))
assert(not pcall(utf16.encode, "\xED\xA0\x80"))
assert(not pcall(utf16.encode, "x", {bom = 1}))
assert(not pcall(utf16.decode, "Hello"))
