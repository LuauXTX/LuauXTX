local native = ...
local Promise = require("@xtx/async/promise")
return {
    supported=function() return native.desktop_supported == true end,
    show=function(title, description, icon) return Promise.run(native.notify,title,description or "",icon) end,
}
