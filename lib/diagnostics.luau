local native = ...
local Promise = require("@xtx/async/promise")
local modules = require("@xtx/modules")
local diagnostics = {collect=native.collect}
function diagnostics.stats()
    local t = native.stats()
    t.pendingPromises = Promise._active()
    t.loadedModules = #modules.loaded()
    return t
end
function diagnostics.measure(callback,...)
    local start = native.stats()
    local result = table.pack(callback(...))
    local finish = native.stats()
    local cpu = if finish.processCpuSeconds and start.processCpuSeconds then finish.processCpuSeconds-start.processCpuSeconds else nil
    return {seconds=finish.elapsed-start.elapsed,processCpuSeconds=cpu,vmDelta=finish.vmBytes-start.vmBytes},table.unpack(result,1,result.n)
end
return diagnostics
