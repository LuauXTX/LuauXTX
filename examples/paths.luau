--!strict
local path = require("@luauxtx/system/path")

local root = path.absolute("src")
local file = path.absolute("src/backup/../backup/scanner.luau")
local relative = path.relative(root, file)

print("Root", root)
print("File", file)
print("Relative", relative)
print("Components", table.concat(path.parts(relative), " | "))
assert(path.join("", relative) == "backup/scanner.luau")
assert(path.join(root, relative) == file)
assert(path.normalize([[\\host\share\..\archive]]) == "//host/share/archive")
