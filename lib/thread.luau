local native = ...
local Promise = require("@xtx/async/promise")
local thread = {}
function thread.cores() return native.cores end
function thread.isWorker() return native.parent ~= nil end
function thread.cancelled() return native.parent ~= nil and native.parent:cancelled() end
function thread.send(value) assert(native.parent, "not a worker"):send(value) end
function thread.receive()
    local port = assert(native.parent, "not a worker")
    return Promise.cancellable(port.receive, port)
end
function thread.spawn(path)
    local port = native.worker(path)
    local w = {}
    function w:send(value) port:send(value) end
    function w:receive() return Promise.cancellable(port.receive, port) end
    function w:join() return Promise.run(port.join, port) end
    function w:close() port:close() end
    function w:cancel() port:cancel() end
    return w
end

function thread.pool(path, count)
    count = count or math.min(native.cores, 32)
    assert(count%1==0 and count>=1 and count<=256, "expected 1..256 workers")
    local workers, tails, cursor, closed = {}, {}, 0, false
    for i=1,count do
        workers[i] = thread.spawn(path)
        tails[i] = Promise.resolve()
    end
    local pool = {}
    function pool:run(value)
        assert(not closed, "pool closed")
        local message = native.packet(value)
        cursor = cursor%count + 1
        local w = workers[cursor]
        local nextJob = tails[cursor]:andThen(function()
            w:send(message)
            return w:receive()
        end)
        tails[cursor] = nextJob:catch(function() end)
        return nextJob
    end
    function pool:close()
        closed = true
        return Promise.run(function()
            Promise.all(tails):await()
            local joins = {}
            for i,w in workers do w:close() joins[i] = w:join() end
            Promise.all(joins):await()
        end)
    end
    function pool:cancel()
        closed = true
        for _,w in workers do w:cancel() end
    end
    return pool
end
return thread
