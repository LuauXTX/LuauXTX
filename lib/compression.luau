local native = ...
local stream = require("@xtx/stream")
local Promise = require("@xtx/async/promise")
local function limit(n)
    n=n or 67108864
    assert(type(n)=="number" and n>=0 and n%1==0 and n<=9007199254740991, "invalid output limit")
    return n
end

local function codec(source,format,decode,max)
    local reader,writer=native.codec(format,decode)
    local pump=source:pipeTo(stream.writer(writer))
    local done=false
    return stream.readable(function(n)
        local data=reader:read(if decode then math.min(n,max+1) else n)
        if data==nil then
            pump:await()
            done=true
        elseif decode then
            assert(#data<=max,"decompressed data exceeds limit")
            max-=#data
        end
        return data
    end,function()
        if not done then pump:cancel() end
        reader:close()
    end)
end

local compression={zip={}}
function compression.compress(source,format) return codec(source,format,false) end
function compression.decompress(source,format,max) return codec(source,format,true,limit(max)) end
function compression.zip.create(path,entries) return Promise.run(native.zip_create,path,entries) end
function compression.zip.extract(path,dest,max) return Promise.run(native.zip_extract,path,dest,limit(max)) end
function compression.zip.reader(path,name,max) return stream.reader(native.zip_entry(path,name,limit(max))) end
return compression
