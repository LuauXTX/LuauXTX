local Promise = require("@xtx/async/promise")
local stream = {}

local function wait(value)
    if type(value) == "table" and type(value.await) == "function" then return value:await() end
    return value
end
local function size(n)
    n = n or 65536
    assert(type(n)=="number" and n%1==0 and n>=1 and n<=16777216, "invalid chunk size")
    return n
end
local function binary(data)
    if typeof(data)=="buffer" then return buffer.tostring(data) end
    assert(type(data)=="string", "expected binary string or buffer")
    return data
end

local function endpoint(close)
    local s = {}
    function s:close()
        if not self.closing then
            self.closed = true
            self.closing = Promise.run(function()
                if close then wait(close()) end
            end)
        end
        return self.closing
    end
    function s:cancel()
        self.cancelled = true
        if self.pending then self.pending:cancel() end
        return self:close()
    end
    function s:_start(callback)
        if self.cancelled then return Promise.reject("stream cancelled") end
        if self.pending and self.pending._state == "pending" then return Promise.reject("concurrent stream operation") end
        self.pending = Promise.cancellable(function()
            local ok,value = pcall(callback)
            if not ok then
                pcall(function() self:close():await() end)
                error(value,0)
            end
            if self.cancelled then error("stream cancelled",0) end
            return value
        end)
        return self.pending
    end
    return s
end

function stream.readable(pull, close, chunkSize)
    local s = endpoint(close)
    local default = size(chunkSize)
    function s:read(length)
        if self.closed and not self.cancelled then return Promise.resolve(nil) end
        return self:_start(function()
            local data = wait(pull(size(length or default)))
            if data == nil then self:close():await() return nil end
            return binary(data)
        end)
    end
    function s:chunks()
        return function() return self:read():await() end
    end
    function s:onData(callback)
        return self:pipeTo(stream.writable(callback))
    end
    function s:pipeTo(target)
        local promise = Promise.run(function()
            local ok,err = pcall(function()
                for data in self:chunks() do target:write(data):await() end
                target:close():await()
            end)
            if not ok then
                self:cancel()
                target:cancel()
                error(err,0)
            end
        end)
        function promise:cancel()
            if self._state ~= "pending" then return false end
            s:cancel()
            target:cancel()
            return true
        end
        return promise
    end
    return s
end

function stream.writable(push, close)
    local s = endpoint(close)
    function s:write(data)
        if self.closed then return Promise.reject("write after close") end
        return self:_start(function()
            local bytes = binary(data)
            wait(push(bytes))
            return #bytes
        end)
    end
    return s
end

function stream.transform(source, convert, finish)
    local done = false
    return stream.readable(function(n)
        while not done do
            local data = source:read(n):await()
            if not data then
                done = true
                if finish then return wait(finish()) end
                return nil
            end
            local result = wait(convert(data))
            if result ~= nil then return result end
        end
    end, function() if not done then return source:cancel() end end)
end

function stream.reader(handle, chunkSize)
    return stream.readable(function(n) return handle:read(n) end, function() return handle:close() end, chunkSize)
end
function stream.writer(handle)
    return stream.writable(function(data) return handle:write(data) end, function() return handle:close() end)
end
return stream
