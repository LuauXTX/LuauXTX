--!native
local mode, separator, count = ...
assert(mode == "--native" and separator == "--" and count == "42")
assert(process.argv[3] == mode and process.argv[5] == count)
local module = require("./math")
assert(module == require("./math.luau"))
local value = module.total(100)
assert(value == 338350)
local awaited = Promise.resolve(value):await()
assert(awaited == value)
assert(require("@xtx/system/fs") == fs)
local ok, message = pcall(module.fail)
assert(not ok and string.find(tostring(message), "expected failure", 1, true))
print(value, module.square(7), module.half(5))
