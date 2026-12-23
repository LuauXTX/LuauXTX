local path, arch = ...
local ffi = require("@xtx/ffi")
assert(ffi == require("@luauxtx/ffi") and ffi == require("ffi"))
assert(process.argv[3] == path)

local function fails(fragment, f, ...)
    local ok, err = pcall(f, ...)
    assert(not ok, "expected failure containing " .. fragment)
    assert(string.find(tostring(err), fragment, 1, true), tostring(err))
end

fails("cannot load library", ffi.load, path .. ".missing")
fails("invalid FFI library path", ffi.load, path .. "\0")
local lib = ffi.load(path)
local bulk = ffi.load(path, {
    add = " ( i32,\n i32 ) -> i32 ",
    twice = "(i32, c(i32)->i32) -> i32",
    tiny = {args = {"i8"}, returns = "i8"},
    greeting = "()->string",
    invert = "system(bool) -> bool",
    adjust = "(struct{u8,f64,i16}) -> struct{u8, f64, i16}",
    store = "(pointer,u8)->void",
})
assert(bulk.add(4, 5) == 9 and bulk.tiny(-128) == -128)
assert(bulk.greeting() == "hello" and bulk.invert(false))
assert(bulk:bind("scale", "(f32,f64)->f64")(0.5, 3) == 1.5)
assert(bulk.adjust({7,3.25,-4})[3] == -5)
assert(bulk.twice(4, function(n) return n * 2 end) == 16)
fails("short callback error", bulk.twice, 1, function() error("short callback error") end)
local block = ffi.alloc(1)
bulk.store(block, 42)
assert(block:read(0,1) == "*")
block:free()
fails("freed", bulk.store, block, 0)
local keep = bulk.add
bulk = nil
collectgarbage("collect")
assert(keep(8, 9) == 17)
fails("cannot resolve symbol", ffi.load, path, {missing_symbol="()->void"})
fails("binding names", ffi.load, path, {"()->void"})
fails("reserved", ffi.load, path, {bind="()->void"})
fails("signature string or table", ffi.load, path, {add=42})
fails("invalid signature for \"add\"", ffi.load, path, {add="(x)->void"})
fails("byte 6: expected ',' or ')'", lib.bind, lib, "add", "(i32 i32)->i32")
for _, bad in {"", "(i32 i32)->i32", "(i32,)->void", "(i32", "() i32", "()->",
    "()->i32 junk", "((i32)->i32 -> i32", "(struct{i8,})->void", "(i32)->() ->i32",
    "(((i32)->i32)->i32)->void", "()->☃"} do
    fails("FFI signature at byte", lib.bind, lib, "add", bad)
end
fails("invalid FFI scalar", lib.bind, lib, "add", "(void)->i32")
fails("unsupported FFI abi", lib.bind, lib, "add", "unknown(i32)->i32")
fails("exceeds 64", lib.bind, lib, "add", "(" .. string.rep("i32,",64) .. "i32)->i32")
fails("exceeds 32", lib.bind, lib, "add", "()->struct{" .. string.rep("u8,",32) .. "u8}")
fails("non-callback", lib.bind, lib, "add", "(" .. string.rep("(",10000))
local function bind(name, args, result, abi)
    return lib:bind(name, { args = args, returns = result, abi = abi })
end

fails("cannot resolve symbol", bind, "missing_symbol", {}, "void")
fails("invalid FFI symbol", bind, "add\0x", {}, "void")
fails("invalid FFI scalar", bind, "add", { "void" }, "i32")
fails("invalid FFI scalar", bind, "add", {}, "unknown")
fails("unsupported FFI abi", bind, "add", {}, "void", "invalid")
fails("expected an FFI type", bind, "add", {})
fails("dense FFI array", bind, "add", { [2] = "i32" }, "i32")
fails("unexpected FFI signature key", lib.bind, lib, "add", { args = {}, returns = "i32", abii = "c" })
fails("empty FFI struct", bind, "adjust", {}, { struct = {} })
fails("invalid FFI scalar", bind, "twice", { { callback = { args = {}, returns = "pointer" } } }, "i32")

local add = bind("add", { "i32", "i32" }, "i32")
assert(add(10, 20) == 30)
fails("expected 2 FFI arguments", add, 1)
fails("expected 2 FFI arguments", add, 1, 2, 3)
fails("exact integer", add, 1.2, 2)
fails("out of range", add, 2^31, 2)
if arch == "x86_64" then
    assert(bind("add_win64", { "i32", "i32" }, "i32", "win64")(11, 20) == 31)
end
local invert = bind("invert", { "bool" }, "bool", "system")
assert(invert(false) == true and invert(true) == false)
fails("boolean", invert, 1)
assert(bind("scale", { "f32", "f64" }, "f64", "cdecl")(1.25, 2.5) == 3.125)
assert(bind("tiny", { "i8" }, "i8")(-128) == -128)
local signed = bind("signed", { "i64" }, "i64")
local unsigned = bind("unsigned", { "u64" }, "u64")
assert(signed(-42) == -42 and unsigned(2^40) == 2^40)
assert(signed("-9223372036854775808") == "-9223372036854775808")
assert(unsigned("18446744073709551615") == "18446744073709551615")
fails("out of range", unsigned, "18446744073709551616")
fails("out of range", unsigned, -1)
fails("exact integer", signed, 2^53)

local echo = bind("echo", { "string" }, "string")
assert(echo("hi\255") == "hi\255")
assert(bind("null_string", {}, "string")() == nil)
assert(bind("greeting", {}, "string")() == "hello")
fails("embedded NUL", echo, "a\0b")
local record = { struct = { "u8", "f64", "i16" } }
local adjust = bind("adjust", { record }, record)
local r = adjust({ 7, 3.25, -4 })
assert(r[1] == 8 and r[2] == 6.5 and r[3] == -5)
fails("number of FFI struct fields", adjust, { 1 })
fails("out of range", adjust, { -1, 2, 3 })

local store = bind("store", { "pointer", "u8" }, "void")
local first = bind("first", { "pointer" }, "u8")
local nextByte = bind("next_byte", { "pointer" }, "pointer")
do
    local utf16 = require("@xtx/serde/utf16")
    local bytes = utf16.encode("A🌍", {nullTerminated = true})
    local wide = ffi.alloc(buffer.len(bytes))
    wide:write(0, buffer.tostring(bytes))
    assert(first(wide) == 65 and first(nextByte(wide)) == 0)
    assert(wide:read(0, buffer.len(bytes)) == buffer.tostring(bytes))
    wide:free()
end
local same = bind("same", { "pointer", "pointer" }, "bool")
assert(first(nil) == 0 and bind("echo", { "pointer" }, "pointer")(nil) == nil)
assert(first(bind("greeting", {}, "pointer")()) == 104)
fails("expected FFI memory", first, 42)
fails("allocation", ffi.alloc, 0)
fails("allocation", ffi.alloc, 2^30)
fails("exact integer", ffi.alloc, 1.5)
local mem = ffi.alloc(4)
assert(mem:read(0, 4) == "\0\0\0\0")
mem:write(1, "B\0D")
assert(select("#", store(mem, 65)) == 0)
assert(mem:read(0, 4) == "AB\0D" and mem:read(4, 0) == "")
assert(same(mem, mem))
local alias = nextByte(mem)
assert(first(alias) == 66 and not same(mem, alias))
store(alias, 69)
assert(mem:read(1, 1) == "E")
local asString = bind("echo", { "pointer" }, "string")
assert(asString(alias) == "E")
mem:write(2, "C")
fails("unterminated", asString, alias)
fails("out of bounds", mem.write, mem, 3, "xx")
fails("out of bounds", mem.read, mem, 4, 1)
fails("out of bounds", mem.read, mem, 2^31, 1)
fails("offset", mem.read, mem, -1, 1)
local text = bind("echo", { "string" }, "pointer")("xy")
assert(first(nextByte(text)) == 121)
assert(ffi.read(text, 0, 3) == "xy\0")
fails("read-only", ffi.write, text, 0, "z")
fails("out of bounds", ffi.read, text, 0, 4)

do
    local external = ffi.load(path, {
        wide_handle = "() -> ptr",
        valid_handle = {args = {"ptr"}, returns = "bool"},
        allocate_bytes = "() -> pointer",
        release_bytes = "(ptr) -> void",
        native_width = "() -> usize",
        signed_word = {args = {"isize"}, returns = "isize"},
        unsigned_word = "(usize) -> usize",
        words = "(struct{usize,isize})->struct{usize,isize}",
        transform_word = "(usize, (usize)->isize) -> isize",
        fail_with_error = "() -> ptr",
    })
    local wide = external.native_width() == 8
    local high = if wide then "18446744073709551615" else 4294967295
    local low = if wide then "-9223372036854775808" else -2147483648
    assert(external.signed_word(low) == low and external.unsigned_word(high) == high)
    local pair = external.words({high, low})
    assert(pair[1] == high and pair[2] == low)
    assert(external.transform_word(high, function(n) assert(n == high) return low end) == low)
    fails("argument 1", external.unsigned_word, -1)
    fails("out of range", external.unsigned_word, if wide then "18446744073709551616" else 4294967296)
    fails("out of range", external.signed_word, if wide then "9223372036854775808" else 2147483648)
    local handle = external.wide_handle()
    local forward = lib:bind("echo", "(ptr) -> ptr")
    assert(external.valid_handle(forward(handle)) and same(handle, ffi.offset(handle, 0)))
    fails("overflow", ffi.offset, handle, 4)
    fails("overflow", ffi.borrow, handle, 8)
    fails("overflow", ffi.read, handle, 3, 1)
    fails("null", ffi.read, nil, 0, 0)
    fails("null", ffi.write, nil, 0, "")
    fails("null", ffi.offset, nil, 0)
    fails("null", ffi.borrow, nil, 1)
    fails("null", ffi.copy, mem, nil, 1)
    local ptr = external.allocate_bytes()
    local borrowed = ffi.borrow(ptr, 16)
    local payload = "A\0B\255"
    borrowed:write(0, buffer.fromstring(payload))
    assert(ffi.read(ptr, 0, 4) == payload)
    ffi.write(ptr, 4, payload)
    assert(borrowed:read(0, 8) == payload .. payload)
    local interior = ffi.offset(borrowed, 2)
    assert(same(ptr, ffi.offset(interior, -2)))
    fails("out of bounds", ffi.offset, interior, -3)
    fails("out of bounds", ffi.borrow, interior, 15)
    fails("out of bounds", ffi.write, interior, 14, "X")
    fails("out of bounds", ffi.read, nextByte(borrowed), 15, 1)
    fails("out of bounds", ffi.copy, borrowed, mem, 5)
    fails("out of bounds", ffi.copy, ffi.offset(borrowed, 14), mem, 3)
    ffi.copy(ffi.offset(borrowed, 1), borrowed, 4)
    assert(borrowed:read(0, 5) == "A" .. payload)
    local subview = ffi.borrow(interior, 2)
    local returned = forward(subview)
    fails("out of bounds", ffi.read, returned, 0, 3)
    borrowed:release()
    fails("released", borrowed.release, borrowed)
    fails("released", subview.read, subview, 0, 1)
    fails("released", first, returned)
    fails("released", ffi.copy, mem, interior, 1)
    assert(first(ptr) == 65)
    external.release_bytes(ptr)
    assert(external.fail_with_error() == nil)
    local code = if require("@xtx/system/os").platform() == "windows" then 0xdeadbeef else 9
    assert(ffi.lastError() == code, tostring(ffi.lastError()))
    collectgarbage("collect")
    assert(ffi.lastError() == code)
end

local callback = { callback = { args = { "i32" }, returns = "i32" } }
local convert = bind("convert", { { callback = { args = { "u16", "u32" }, returns = "f32" } } }, "f32")
assert(convert(function(a, b)
    assert(a == 65535 and b == 4294967295)
    return 2.25
end) == 2.25)
local twice = bind("twice", { "i32", callback }, "i32")
assert(twice(-10, function(n) return add(n, 2) end) == -6)
fails("expected a Luau callback", twice, 3, nil)
fails("callback failure", twice, 3, function() error("callback failure") end)
fails("exact integer", twice, 3, function() return nil end)
local called = false
fails("different thread", bind("other_thread", { callback }, "i32"), function()
    called = true
    return 1
end)
assert(not called)
local visit = bind("visit", { "pointer", { callback = { args = {}, returns = "void" } } }, "u8")
local view = ffi.borrow(alias, 2)
local derived = ffi.offset(view, 1)
assert(visit(view, function()
    assert(not pcall(view.release, view))
    assert(not pcall(ffi.read, derived, 0, 1))
    assert(not pcall(ffi.write, mem, 0, "a"))
end) == 69)
fails("out of bounds", ffi.offset, mem, 5)
fails("out of bounds", ffi.borrow, alias, 4)
assert(ffi.read(ffi.offset(mem, 4), 0, 0) == "")
fails("out of bounds", ffi.read, ffi.offset(mem, 4), 0, 1)
assert(visit(alias, function()
    assert(not pcall(mem.free, mem))
end) == 69)
mem:free()
fails("freed", ffi.offset, derived, 0)
fails("freed", ffi.read, view, 0, 1)
fails("freed", ffi.copy, alias, mem, 0)
view:release()
fails("freed", mem.read, mem, 0, 1)
fails("freed", mem.write, mem, 0, "a")
fails("freed", mem.free, mem)
fails("freed", first, mem)
fails("freed", first, alias)

lib = nil
collectgarbage("collect")
assert(add(1, 2) == 3)

local layout=ffi.layout({struct={"u8","u32",{array={struct={"u16","u8"}},count=3},"ptr"}},"system")
assert(layout.offsets[2]==4 and layout.offsets[3]==8 and layout.fields[3].size==12)
assert(ffi.layout("usize").size==ffi.layout("pointer").size)
fails("alignment",ffi.alloc,3,7)
fails("array",ffi.layout,{array="i32",count=0})
local slots=ffi.alloc(32,64)
local bytes=ffi.alloc(4)
bytes:write(0,"test")
ffi.writePointer(slots,bytes,1)
local returned=ffi.readPointer(slots,1)
assert(ffi.read(returned,0,4)=="test")
fails("bounds",ffi.read,returned,1,4)
fails("bounds",ffi.writePointer,slots,bytes,31)
bytes:free()
fails("freed",ffi.readPointer,slots,1)
ffi.writePointer(slots,nil,1)
assert(ffi.readPointer(slots,1)==nil)
slots:free()
