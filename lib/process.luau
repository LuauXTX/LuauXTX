local native = ...
assert(native.process, "@luauxtx/process requires native process bindings")
local Promise = require("@xtx/async/promise")
function native.process.elevate(options)
    return Promise.new(function(resolve, reject)
        local function fail(code, osCode, message)
            reject(setmetatable({operation = "elevate", code = code, osCode = osCode, message = message},
                {__tostring = function(e) return "process.elevate failed: " .. e.message end}))
        end
        if type(options) ~= "table" or type(options.executable) ~= "string"
            or (options.wait ~= nil and type(options.wait) ~= "boolean")
            or (options.args ~= nil and type(options.args) ~= "table") then
            return fail("EINVAL", nil, "expected executable, optional args array and wait boolean")
        end
        local args = options.args or {}
        local count = 0
        for i, arg in pairs(args) do
            if type(i) ~= "number" or i < 1 or i % 1 ~= 0 or i > #args or type(arg) ~= "string" then
                return fail("EINVAL", nil, "expected a dense array of strings")
            end
            count += 1
        end
        if count ~= #args then return fail("EINVAL", nil, "missing argument") end
        native.elevate(options.executable, args, options.wait == true, function(pid, code)
            resolve({pid = pid, code = code})
        end, fail)
    end)
end
return native.process
