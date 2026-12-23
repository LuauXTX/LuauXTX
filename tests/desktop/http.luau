local url=...
local stream=require("@xtx/stream")
local posted=false
local source=stream.readable(function()
    if posted then return nil end
    posted=true
    return "x\0abc"
end)
local up,down=0,0
local reply=http.stream(url,{method="POST",body=source,chunkSize=2,timeoutMs=5000,
    onUpload=function(n) up=n end,onDownload=function(n) down=n end}):await()
local data=""
for chunk in reply.stream:chunks() do data..=chunk end
assert(data=="A\0BCDEF" and up==5 and down==7)
local ok,msg=pcall(function() http.fetch(url,{maxBytes=5}):await() end)
assert(not ok and tostring(msg):find("maxBytes"),tostring(msg))
assert(not pcall(function() http.fetch(url,{timeoutMs=50}):await() end))
local pending=http.fetch(url)
assert(pending:cancel() and not pcall(function() pending:await() end))
local diag=require("@xtx/diagnostics")
local t,n=diag.measure(function() return 42 end)
assert(n==42 and t.seconds>=0)
local stats=diag.stats()
assert(stats.loadedModules>0 and stats.vmBytes>0 and stats.workers>=0 and stats.pendingPromises>=0)
local before,after=diag.collect()
assert(before>0 and after>0)
