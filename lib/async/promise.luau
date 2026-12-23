local native = ...
local task = require("@luauxtx/async/task")

local Promise = {}
Promise.__index = Promise

local pending = setmetatable({}, {__mode="k"})
function Promise._new()
    local promise = setmetatable({ _state = "pending", _values = nil, _handlers = {} }, Promise)
    pending[promise] = true
    return promise
end
function Promise._active()
    local count = 0
    for _ in pending do count += 1 end
    return count
end

function Promise:_settle(state, ...)
    if self._state ~= "pending" then
        return
    end

    pending[self] = nil
    self._state = state
    self._token = nil
    self._values = table.pack(...)
    if self._wake then
        self._wake()
        self._wait, self._wake = nil, nil
    end
    for _, handler in ipairs(self._handlers) do
        task.defer(handler)
    end
    self._handlers = {}
end

function Promise:_resolve(...)
    self:_settle("fulfilled", ...)
end

function Promise:_reject(reason)
    self:_settle("rejected", reason)
end

function Promise.new(executor)
    local promise = Promise._new()
    local ok, reason = pcall(executor, function(...) promise:_resolve(...) end, function(error) promise:_reject(error) end)
    if not ok then
        promise:_reject(reason)
    end
    return promise
end

-- Run a yielding operation on the current VM's task scheduler.
function Promise.run(callback, ...)
    local args = table.pack(...)
    return Promise.new(function(resolve, reject)
        task.spawn(function()
            local values = table.pack(pcall(callback, table.unpack(args, 1, args.n)))
            if values[1] then resolve(table.unpack(values, 2, values.n)) else reject(values[2]) end
        end)
    end)
end

-- Cancellable operations own a native cancellation token. Ordinary
-- Promises cannot undo their executors and therefore return false.
function Promise.cancellable(callback, ...)
    local token = native.cancel_token()
    local result = Promise.run(token.run, token, callback, ...)
    result._token = token
    return result
end

function Promise:cancel()
    if not self._token or self._state ~= "pending" then return false end
    self._token:cancel()
    return true
end

function Promise.resolve(...)
    local promise = Promise._new()
    promise:_resolve(...)
    return promise
end

function Promise.reject(reason)
    local promise = Promise._new()
    promise:_reject(reason)
    return promise
end

function Promise:andThen(on_fulfilled, on_rejected)
    local next_promise = Promise._new()

    local function handle()
        local values = self._values
        local callback = if self._state == "fulfilled" then on_fulfilled else on_rejected
        if type(callback) ~= "function" then
            next_promise:_settle(self._state, table.unpack(values, 1, values.n))
            return
        end

        local result = table.pack(pcall(callback, table.unpack(values, 1, values.n)))
        if not result[1] then
            next_promise:_reject(result[2])
            return
        end

        local first = result[2]
        if type(first) == "table" and getmetatable(first) == Promise then
            first:andThen(
                function(...) next_promise:_resolve(...) end,
                function(reason) next_promise:_reject(reason) end
            )
        else
            next_promise:_resolve(table.unpack(result, 2, result.n))
        end
    end

    if self._state == "pending" then
        table.insert(self._handlers, handle)
    else
        task.defer(handle)
    end
    return next_promise
end

function Promise:catch(on_rejected)
    return self:andThen(nil, on_rejected)
end

function Promise:await()
    while self._state == "pending" do
        if native.promise_signal then
            if not self._wait then
                self._wait, self._wake = native.promise_signal()
            end
            self._wait()
        else
            task.wait(0.001)
        end
    end
    if self._state == "rejected" then
        error(self._values[1], 2)
    end
    return table.unpack(self._values, 1, self._values.n)
end

function Promise.all(values)
    local result = Promise._new()
    local remaining = #values
    local resolved = {}
    if remaining == 0 then
        result:_resolve(resolved)
        return result
    end

    for index, value in ipairs(values) do
        if type(value) == "table" and getmetatable(value) == Promise then
            value:andThen(
                function(resolved_value)
                    resolved[index] = resolved_value
                    remaining -= 1
                    if remaining == 0 then result:_resolve(resolved) end
                end,
                function(reason) result:_reject(reason) end
            )
        else
            resolved[index] = value
            remaining -= 1
            if remaining == 0 then result:_resolve(resolved) end
        end
    end
    return result
end

return Promise
