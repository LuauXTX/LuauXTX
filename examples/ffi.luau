-- See docs/ffi.md for the fixture build and --allow-ffi command.
local ffi = require("@xtx/ffi")
local path = ...
local lib = ffi.load(assert(path, "expected a path to the example library"))

local add = lib:bind("add", {
    args = { "i32", "i32" },
    returns = "i32",
})
print(add(10, 20)) -- 30

local twice = lib:bind("twice", {
    args = { "i32", { callback = { args = { "i32" }, returns = "i32" } } },
    returns = "i32",
})
print(twice(3, function(n)
    return n * 2
end)) -- 12
