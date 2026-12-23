local native = ...
assert(native.ipc_listen, "IPC requires --allow-ipc or --luauxtx-allow-ipc for packaged applications")
local stream = require("@xtx/stream")
local Promise = require("@xtx/async/promise")
local json = require("@xtx/serde/json")
local ipc = {}
local limit = 16*1024*1024
local function connection(r,w)
    local read,write = stream.reader(r),stream.writer(w)
    local c = {reader=read,writer=write}
    local closed = Promise._new()
    function c:onClose(callback) return closed:andThen(callback) end
    function c:close()
        if not self.closing then
            self.closing = Promise.run(function()
                local a,b = read:cancel(),write:close()
                a:await()
                b:await()
            end)
            self.closing:andThen(function() closed:_resolve() end,function(e) closed:_reject(e) end)
        end
        return self.closing
    end
    c.cancel=c.close
    function c:send(value)
        local data
        if typeof(value)=="buffer" then data="b"..buffer.tostring(value)
        elseif type(value)=="string" then data="s"..value
        else data="j"..json.encode(value) end
        assert(#data<=limit,"IPC frame too large")
        return write:write(string.pack("<I4",#data)..data)
    end
    local function exact(n,header)
        local out={}
        while n>0 do
            local bytes=read:read(n):await()
            if not bytes then
                if header and #out==0 then return nil end
                error("truncated IPC frame")
            end
            table.insert(out,bytes)
            n-=#bytes
        end
        return table.concat(out)
    end
    function c:receive()
        if self.busy then return Promise.reject("concurrent IPC receive") end
        self.busy=true
        return Promise.run(function()
            local ok,result=pcall(function()
                local header=exact(4,true)
                if not header then self:close() return nil end
                local n=string.unpack("<I4",header)
                assert(n>=1 and n<=limit,"invalid IPC frame size")
                local data=exact(n,false)
                local body=data:sub(2)
                local tag=data:sub(1,1)
                if tag=="b" then return buffer.fromstring(body) end
                if tag=="s" then return body end
                assert(tag=="j","invalid IPC frame")
                return json.decode(body,limit)
            end)
            self.busy=false
            if not ok then self:close() error(result,0) end
            return result
        end)
    end
    return c
end
function ipc.connect(name)
    return Promise.cancellable(function() return connection(native.ipc_connect(name)) end)
end
function ipc.listen(name)
    local listener=native.ipc_listen(name)
    local server={}
    function server:accept()
        return Promise.cancellable(function() return connection(listener:accept()) end)
    end
    function server:onConnection(callback)
        return Promise.run(function()
            while not self.closed do
                local ok,client,output=pcall(function() return listener:accept() end)
                if not ok then
                    if self.closed then break end
                    error(client,0)
                end
                callback(connection(client,output))
            end
        end)
    end
    function server:close() self.closed=true return Promise.run(listener.close,listener) end
    return server
end
return ipc
