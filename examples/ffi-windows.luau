-- Run on Windows with luauxtx --allow-ffi examples/ffi-windows.luau
local ffi = require("@xtx/ffi")
local kernel32 = ffi.load("kernel32.dll", {
    GlobalAlloc = "system(u32, usize) -> pointer",
    GlobalSize = "system(pointer) -> usize",
    GlobalLock = "system(pointer) -> pointer",
    GlobalUnlock = "system(pointer) -> i32",
    GlobalFree = "system(pointer) -> pointer",
})

-- A movable handle is not the address of the bytes. Lock it first.
local handle = kernel32.GlobalAlloc(0x0002, 64)
assert(handle, "GlobalAlloc failed: " .. ffi.lastError())
local locked = false
local ok, err = pcall(function()
    local size = kernel32.GlobalSize(handle)
    assert(size >= 64, "GlobalSize failed: " .. ffi.lastError())
    local ptr = kernel32.GlobalLock(handle)
    assert(ptr, "GlobalLock failed: " .. ffi.lastError())
    locked = true
    local memory = ffi.borrow(ptr, size)
    local bytes = "Hello\0Windows"
    memory:write(0, buffer.fromstring(bytes))
    assert(ffi.read(ptr, 0, #bytes) == bytes)
    ffi.write(ptr, 0, "hello")
    print(memory:read(0, 5))
    memory:release()
end)
if locked then kernel32.GlobalUnlock(handle) end
local remaining = kernel32.GlobalFree(handle)
assert(remaining == nil, "GlobalFree failed: " .. ffi.lastError())
if not ok then error(err) end
