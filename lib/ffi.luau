local native = ...
if native.process and native.process.bundle then
    assert(native.ffi, "@luauxtx/ffi requires launching this application with --luauxtx-allow-ffi")
end
assert(native.ffi, "@luauxtx/ffi requires the native CLI with --allow-ffi")
return native.ffi
