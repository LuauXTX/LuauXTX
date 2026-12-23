local action = ...
if action == "copy" then
    require("@xtx/system/clipboard").writeText("Hello from LuauXTX")
elseif action == "notify" then
    local notify = require("@xtx/system/notify")
    assert(notify.supported(), "Notifications unavailable")
    notify.show("LuauXTX", "The example finished."):await()
else
    print("Pass copy to replace the clipboard or notify to display a notification.")
end
