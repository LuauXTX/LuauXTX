assert(require("@xtx/system/fs") == fs)
assert(require("@xtx/async/promise") == require("@luauxtx/async/promise"))
for _, name in { "@luauxtx/ffi", "@xtx/ffi", "ffi" } do
    local ok, err = pcall(require, name)
    assert(not ok and string.find(tostring(err), "--allow-ffi", 1, true), tostring(err))
end
