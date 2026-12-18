local native = ...
local api = native.registry
local registry = {}
local methods = {}
local errors = { __tostring = function(e)
    return string.format("registry.%s(%q) failed: %s", e.operation, e.path, e.message)
end }

local function checked(op, path, ok, value, kind, message)
    if not ok then
        error(setmetatable({operation = op, path = path, code = value, osCode = kind, message = message}, errors), 0)
    end
    return value, kind
end

local function access(op, root, path, options)
    if not api then return checked(op, path, false, "ENOTSUP", nil, "registry requires Windows") end
    options = options or {}
    if type(options) ~= "table" then error("expected registry options", 3) end
    local key = checked(op, path, api.access(op, root, path, options))
    if key then return setmetatable({handle = key, path = root .. "/" .. path}, {__index = methods}) end
end

function registry.open(root, path, options) return access("open", root, path, options) end
function registry.create(root, path, options) return access("create", root, path, options) end
function registry.deleteKey(root, path, options) access("deleteKey", root, path, options) end

function methods:get(name)
    return checked("get", self.path, api.get(self.handle, name))
end
function methods:set(name, value, kind)
    checked("set", self.path, api.set(self.handle, name, value, kind))
end
function methods:deleteValue(name)
    checked("deleteValue", self.path, api.deleteValue(self.handle, name))
end
function methods:keys()
    return (checked("keys", self.path, api.keys(self.handle)))
end
function methods:values()
    return (checked("values", self.path, api.values(self.handle)))
end
function methods:close()
    api.close(self.handle)
end
return registry
