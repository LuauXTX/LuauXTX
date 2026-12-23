local native = ...
local Promise = require("@xtx/async/promise")
local bundle = native.process and native.process.bundle
local assets = {}
local meta = {__tostring = function(e)
    return string.format("assets.%s(%q) failed: %s", e.operation, e.path, e.message)
end}
local function failure(operation, name, code, osCode, message)
    return setmetatable({operation = operation, path = name, code = code, osCode = osCode, message = message}, meta)
end

function assets.isBundled()
    return bundle ~= nil
end

function assets.exists(name)
    return bundle ~= nil and native.asset_exists(name)
end

function assets.list()
    return if bundle then bundle.list() else {}
end

local function size(operation, name)
    local bytes = if bundle then native.asset_size(name) else nil
    if bytes == nil then
        error(failure(operation, name, "ENOENT", nil, "unknown embedded asset"), 0)
    end
    return bytes
end

function assets.stat(name)
    size("stat", name)
    return native.asset_stat(name)
end

function assets.size(name)
    return size("size", name)
end

function assets.hash(name, algorithm)
    size("hash", name)
    if algorithm ~= "sha224" and algorithm ~= "sha256" and algorithm ~= "sha384" and algorithm ~= "sha512" then
        error(failure("hash", name, "EINVAL", nil, "expected sha224, sha256, sha384 or sha512"), 0)
    end
    return native.asset_hash(name, algorithm)
end

function assets.readRange(name, offset, length)
    local bytes = size("readRange", name)
    if type(offset) ~= "number" or type(length) ~= "number"
        or offset < 0 or offset > bytes or length < 0 or length > bytes - offset
        or offset % 1 ~= 0 or length % 1 ~= 0 then
        error(failure("readRange", name, "EINVAL", nil, "expected a nonnegative integer range within the asset"), 0)
    end
    return native.asset_range(name, offset, length)
end

function assets.read(name)
    size("read", name)
    return bundle.read(name)
end

function assets.extract(name, outputPath, options)
    return Promise.new(function(resolve, reject)
        local function fail(code, osCode, message)
            reject(failure("extract", outputPath, code, osCode, message))
        end
        if not bundle then return fail("ENOENT", nil, "no application bundle") end
        if options ~= nil and (type(options) ~= "table"
            or (options.overwrite ~= nil and type(options.overwrite) ~= "boolean")
            or (options.sha256 ~= nil and type(options.sha256) ~= "string")
            or (options.onProgress ~= nil and type(options.onProgress) ~= "function")) then
            return fail("EINVAL", nil, "expected overwrite boolean, sha256 string and onProgress function")
        end
        native.asset_extract(name, outputPath, options ~= nil and options.overwrite == true,
            if options then options.sha256 else nil, if options then options.onProgress else nil, resolve, fail)
    end)
end
function assets.reader(name, chunkSize)
    local stream = require("@xtx/stream")
    local length, offset = size("reader",name), 0
    return stream.readable(function(n)
        if offset == length then return nil end
        local bytes = assets.readRange(name, offset, math.min(length-offset,n))
        offset += #bytes
        return bytes
    end, nil, chunkSize or 262144)
end
return assets
