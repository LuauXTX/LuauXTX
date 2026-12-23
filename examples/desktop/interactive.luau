local input = require("@xtx/cli/input")
local terminal = require("@xtx/cli/terminal")

if (...) == "child" then
    local line = input.readLine():await()
    if line then terminal.write(string.upper(line)) end
    terminal.flush()
    return
end

local line = input.readLine("Enter a line > "):await()
if not line then return end
local child = process.start(process.executable, {"interactive.luau", "child"}, {timeoutMs=10000})
local stdout = child.stdout:onData(terminal.write)
local stderr = child.stderr:onData(terminal.writeError)
child.stdin:write(line .. "\n"):await()
child.stdin:close():await()
stdout:await()
stderr:await()
assert(child:wait():await().code == 0)
terminal.write("\n")
terminal.flush()
