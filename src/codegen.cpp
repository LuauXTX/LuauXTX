// mlua-sys exposes only the no-flags C convenience function. Use the same
// linked Luau backend with its C++ options, after mlua initializes the VM.
#include "Luau/Bytecode.h"
#include "Luau/CodeGen.h"
#include "lobject.h"

// Luau reports ordinary compilation failures through CompilationResult.
// Keep the bytecode path if the C++ backend throws (e.g. allocation failure).
static void tryCompile(lua_State* L, int index, unsigned flags) noexcept
{
    try
    {
        Luau::CodeGen::compile(L, index, flags);
    }
    catch (...)
    {
        // Exceptions must not cross the Rust callback boundary.
    }
}

extern "C" void xtx_compile_directives(lua_State* L, int index) noexcept
{
    tryCompile(L, index, Luau::CodeGen::CodeGen_OnlyNativeModules);
}

extern "C" void xtx_compile_all(lua_State* L, int index) noexcept
{
    // Luau 736 uses a root LPF_NATIVE_FUNCTION marker for chunks containing
    // @native but no --!native. Even with ColdFunctions, that marker narrows
    // the traversal to annotated children. Lift it only for this compilation.
    // The callback receives a newly loaded Lua closure, before first execution.
    Proto* root = static_cast<const Closure*>(lua_topointer(L, index))->l.p;
    const auto original = root->flags;
    root->flags &= ~LPF_NATIVE_FUNCTION;
    tryCompile(L, index, Luau::CodeGen::CodeGen_ColdFunctions);
    root->flags = original;
}
