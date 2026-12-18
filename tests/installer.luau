--!strict
local root, platform = ...
local registry = require("@luauxtx/system/registry")
local sys = require("@xtx/system/os")
local assets = require("@luauxtx/assets")
assert(registry == require("@xtx/system/registry"))
assert(sys.platform() == platform and #sys.arch() > 0 and sys.time() > 0)
assert(require("@xtx/system/process") == require("@xtx/process"))
assert(not assets.exists("file") and #assets.list() == 0)
local function fails(code, f)
    local ok, e = pcall(f)
    assert(not ok and type(e) == "table" and e.code == code and e.message, tostring(e))
end
fails("ENOENT", function() assets.extract("missing", "out"):await() end)
if platform ~= "windows" then
    fails("ENOTSUP", function() registry.open("HKCU", root) end)
    fails("ENOTSUP", function() process.elevate({executable="missing"}):await() end)
    assert(not pcall(process.isElevated) and not pcall(sys.knownFolder, "StartMenu"))
    return
end
assert(type(process.isElevated()) == "boolean")
assert(sys.version():match("^%d+%.%d+%.%d+$"))
for _, name in {"ProgramFiles", "LocalAppData", "StartMenu", "ProgramData", "CommonPrograms", "Desktop"} do
    assert(#sys.knownFolder(name) > 2)
end
assert(not pcall(sys.knownFolder, "Unknown"))
-- No actual elevation requests in automated tests.
fails("EINVAL", function() process.elevate({executable="relative.exe"}):await() end)
fails("EINVAL", function() process.elevate({executable=process.executable,args={"a\0b"}}):await() end)
fails("ENOENT", function() process.elevate({executable=process.executableDir.."/missing-application.exe",wait=true}):await() end)
fails("EINVAL", function() registry.deleteKey("HKCU","",{recursive=true}) end)
fails("EINVAL", function() registry.create("HKCU",root,{view=16}) end)
for _, view in {32,64} do
    local opts={view=view}
    local sub=root.."/测试"
    fails("ENOENT", function() registry.open("HKCU",sub,opts) end)
    local k=registry.create("HKCU",sub,opts)
    k:set("Version","1.0.0")
    k:set("","默认")
    k:set("DWORD",4294967295,"dword")
    k:set("Large","18446744073709551615","qword")
    k:set("Small",4294967296,"qword")
    k:set("Raw","\0\xFFa","binary")
    k:set("Multi",{"héllo","世界"},"multiString")
    k:set("Empty",{},"multiString")
    assert(#k:values()==8 and k:get("")=="默认")
    local n,kind=k:get("DWORD")
    assert(n==4294967295 and kind=="dword")
    assert(k:get("Large")=="18446744073709551615" and k:get("Small")==4294967296)
    assert(k:get("Raw")=="\0\xFFa" and #k:get("Empty")==0)
    assert(table.concat(k:get("Multi"),",")=="héllo,世界")
    fails("EINVAL",function() k:set("Bad",-1,"dword") end)
    fails("EINVAL",function() k:set("Bad",4294967296,"dword") end)
    fails("EINVAL",function() k:set("Bad","a\0b") end)
    local ro=registry.open("HKCU",sub,{readOnly=true,view=view})
    assert(ro:get("Version")=="1.0.0")
    fails("EACCES",function() ro:set("Version","changed") end)
    ro:close()
    k:deleteValue("Version")
    fails("ENOENT",function() k:get("Version") end)
    k:close()
    k:close()
    fails("EBADF",function() k:get("Raw") end)
    local parent=registry.open("HKCU",root,opts)
    assert(parent:keys()[1]=="测试")
    parent:close()
    assert(not pcall(registry.deleteKey,"HKCU",root,opts))
    fails("EINVAL",function() registry.deleteKey("HKCU",root,{recursive=1,view=view}) end)
    if view==32 then registry.deleteKey("HKCU",sub,opts) end
    registry.deleteKey("HKCU",root,{recursive=true,view=view})
    fails("ENOENT",function() registry.open("HKCU",root,opts) end)
end
