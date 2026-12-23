local native = ...
assert(native.process, "@luauxtx/process requires native process bindings")
local Promise = require("@xtx/async/promise")
function native.process.inspectRuntime(path)
    return Promise.new(function(resolve, reject)
        native.inspect_runtime(path, function(size, sha256, version, reason, isPE, abiVersion)
            resolve({
                size = size, sha256 = sha256, version = version, compatible = reason == nil,
                reason = reason, isPE = isPE, abiVersion = abiVersion,
            })
        end, function(code, osCode, message)
            reject(setmetatable({operation = "inspectRuntime", path = path, code = code, osCode = osCode, message = message},
                {__tostring = function(e) return "process.inspectRuntime failed: " .. e.message end}))
        end)
    end)
end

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
function native.process.start(command, args, options)
    local stream = require("@xtx/stream")
    local handle, pid, input, output, errors = native.interactive(command, args, options)
    local child = {pid=pid, stdin=stream.writer(input), stdout=stream.reader(output), stderr=stream.reader(errors)}
    function child:wait() return Promise.run(handle.wait, handle) end
    function child:terminate() handle:terminate() return self:wait() end
    child.cancel = child.terminate
    function child:onExit(callback) return self:wait():andThen(callback) end
    return child
end
return native.process
