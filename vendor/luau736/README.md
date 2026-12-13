These are the Luau 0.736 headers needed by `src/codegen.cpp`, copied from
`luau0-src 0.21.0+luau736` (Common/include, CodeGen/include, VM/include,
VM/src). The matching licenses come from the upstream 0.736 tag. The crate
builds the C++ implementation through mlua-sys but does not export an include
directory. Refresh these headers and check the VM layout, compiler flags and
native execution tests whenever that dependency changes.
