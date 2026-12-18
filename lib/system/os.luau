local native = ...
if not native.system_os then return os end
local system = table.clone(os)
for name, fn in pairs(native.system_os) do system[name] = fn end
return system
