local monitor=require("@xtx/system/monitor")
local notify=require("@xtx/system/notify")
local power=require("@xtx/system/power")
local clip=require("@xtx/system/clipboard")
assert(type(notify.supported())=="boolean" and type(clip.readFiles)=="function")
assert(not pcall(clip.writeImage,{width=20,height=20,data=buffer.create(1)}))
assert(not pcall(clip.writeFiles,{"relative"}))
if monitor.supported() then
    for _,m in monitor.list() do
        assert(m.name and m.x and m.y and (not m.scale or m.scale>0))
    end
end
if power.supported() then
    local b=power.status()
    assert(not b.percent or (b.percent>=0 and b.percent<=100))
else
    assert(power.status()==nil)
end
