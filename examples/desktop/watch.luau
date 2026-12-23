local modules = require("@xtx/modules")
local worker = require("./worker")
local path = modules.resolve("./worker")
local watcher = fs.watch(".")
print("Edit worker.luau and press Enter to finish")
local done = watcher:onChange(function(event)
    if event.path and event.path:match("worker%.luau$") then
        local ok, updated = pcall(modules.reload, path, true)
        if ok then worker = updated else require("@xtx/cli/terminal").writeError(tostring(updated) .. "\n") end
        print("Line count", worker("a\nb\n"))
    end
end)
local ok, err = pcall(function() require("@xtx/cli/input").readLine():await() end)
watcher:close()
done:await()
if not ok then error(err) end
