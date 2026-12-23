local input=require("@xtx/cli/input")
local output=require("@xtx/cli/terminal")
if (...)=="hang" then task.wait(10) return end
assert((...)=="a b" and process.getenv("XTX_TEST")=="ok")
output.writeError("stderr")
output.write(input.readAll():await())
