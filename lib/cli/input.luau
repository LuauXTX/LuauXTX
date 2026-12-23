local native = ...
local Promise = require("@xtx/async/promise")
local input = {}
function input.isTTY() return native.tty("stdin") end
function input.readLine(prompt) return Promise.cancellable(native.input, "line", prompt) end
function input.readPassword(prompt) return Promise.cancellable(native.input, "password", prompt) end
function input.readKey() return Promise.cancellable(native.input, "key") end
function input.readAll() return Promise.cancellable(native.input, "all") end
return input
