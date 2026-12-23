local native = ...
local Promise = require("@luauxtx/async/promise")
local stream = require("@xtx/stream")
local http = {}

local function request(url, options, buffered)
    local opts = options or {}
    local source = if type(opts.body)=="table" then opts.body else nil
    local body
    local promise = Promise.cancellable(function()
        local limit = opts.maxBytes or 67108864
        assert(type(limit)=="number" and limit>=0 and limit%1==0 and limit<=9007199254740991,"invalid HTTP maxBytes")
        local function pull() return source:read():await() end
        local status,total,reader = native.http_request(url,opts,if source then pull else nil)
        if source then source:close():await() end
        local received=0
        body=stream.readable(function(n)
            local bytes=reader:read(math.min(n,limit-received+1))
            if bytes then
                received+=#bytes
                assert(received<=limit,"HTTP response exceeds maxBytes")
                if opts.onDownload then opts.onDownload(received,total) end
            end
            return bytes
        end,function() reader:close() end,opts.chunkSize)
        local response={status=status, ok=status>=200 and status<300, contentLength=total}
        if buffered then
            local chunks={}
            for bytes in body:chunks() do table.insert(chunks,bytes) end
            response.body=table.concat(chunks)
            function response:text() return self.body end
        else
            response.stream=body
        end
        return response
    end)
    promise:catch(function()
        if source then source:cancel() end
        if body then body:cancel() end
    end)
    return promise
end
function http.fetch(url,options) return request(url,options,true) end
function http.stream(url,options) return request(url,options,false) end
return http
