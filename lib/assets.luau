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

function assets.exists(name)
    return bundle ~= nil and native.asset_exists(name)
end

function assets.list()
    return if bundle then bundle.list() else {}
end

function assets.read(name)
    if not assets.exists(name) then
        error(failure("read", name, "ENOENT", nil, "unknown embedded asset"), 0)
    end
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
            or (options.sha256 ~= nil and type(options.sha256) ~= "string")) then
            return fail("EINVAL", nil, "expected overwrite boolean and sha256 string")
        end
        native.asset_extract(name, outputPath, options ~= nil and options.overwrite == true,
            if options then options.sha256 else nil, resolve, fail)
    end)
end
return assets
