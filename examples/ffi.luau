-- See docs/ffi.md for the fixture build and --allow-ffi command.
local ffi = require("@xtx/ffi")
local path = ...
local lib = ffi.load(assert(path, "expected a path to the example library"), {
    add = "(i32, i32) -> i32",
    subtract = "(i32, i32) -> i32",
    multiply = "(i32, i32) -> i32",
})
print(lib.add(10, 20)) -- 30
assert(lib.subtract(20, 10) == 10 and lib.multiply(2, 3) == 6)

local twice = lib:bind("twice", "(i32, (i32) -> i32) -> i32")
print(twice(3, function(n: number)
    return n * 2
end)) -- 12
