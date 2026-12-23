local native = ...
local Promise = require("@xtx/async/promise")
local task = require("@xtx/async/task")
local terminal = {size=native.term_size}
function terminal.write(data) native.output(false, data) end
function terminal.writeError(data) native.output(true, data) end
function terminal.flush() native.output(false) native.output(true) end
function terminal.isTTY() return native.tty("stdout") end
function terminal.capabilities()
    local tty = terminal.isTTY()
    return {stdout=tty, stderr=native.tty("stderr"), stdin=native.tty("stdin"),
        color=tty and not native.process.getenv("NO_COLOR") and native.process.getenv("TERM") ~= "dumb"}
end
local styles = {bold=1, dim=2, italic=3, underline=4, black=30, red=31, green=32, yellow=33, blue=34, magenta=35, cyan=36, white=37}
function terminal.style(text, style)
    local code = assert(styles[style], "unknown terminal style")
    if not terminal.capabilities().color then return text end
    return "\27[" .. code .. "m" .. text .. "\27[0m"
end
function terminal.moveTo(x, y) return native.term_control("move", x, y) end
function terminal.setCursorVisible(visible) return native.term_control(if visible then "show" else "hide") end
function terminal.clear() return native.term_control("clear") end
function terminal.clearLine() return native.term_control("line") end
function terminal.onResize(callback)
    return Promise.cancellable(function()
        local w,h = terminal.size()
        while w do
            task.wait(0.15)
            local x,y = terminal.size()
            if x and (x ~= w or y ~= h) then callback(x,y) end
            w,h = x,y
        end
    end)
end
return terminal
