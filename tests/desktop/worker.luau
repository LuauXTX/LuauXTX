--!native
local thread=require("@xtx/thread")
assert(thread.isWorker() and not pcall(require, "@xtx/ffi"))
local calls=0
return function(msg)
    calls+=1
    if msg=="fail" then error("worker failed") end
    if msg=="spin" then
        thread.send("ready")
        while true do calls+=1 end
    end
    if msg=="hang" then while true do task.wait(1) end end
    if typeof(msg)=="buffer" then buffer.writeu8(msg,0,97) return msg end
    return {n=msg.n*2,calls=calls}
end
