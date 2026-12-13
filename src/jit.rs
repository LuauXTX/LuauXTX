use mlua::{Lua, LuaOptions, Result, StdLib};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Directives,
    #[cfg(not(target_arch = "wasm32"))]
    All,
    #[cfg(not(target_arch = "wasm32"))]
    Disabled,
}

#[cfg(xtx_codegen)]
unsafe extern "C-unwind" {
    fn xtx_compile_directives(state: *mut mlua::lua_State, index: i32);
    fn xtx_compile_all(state: *mut mlua::lua_State, index: i32);
}

// The adapter includes VM headers. Reject layout changes even if a downstream
// workspace uses a different lockfile.
#[cfg(xtx_codegen)]
const _: () = assert!(
    matches!(mlua::ffi::luau_version().unwrap().as_bytes(), b"0.736"),
    "review vendor/luau736 and src/codegen.cpp when upgrading Luau"
);

impl Mode {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn supported() -> bool {
        #[cfg(xtx_codegen)]
        return unsafe { mlua::ffi::luau_codegen_supported() != 0 };
        #[cfg(not(xtx_codegen))]
        false
    }

    pub fn new_vm(self) -> Result<Lua> {
        let options = LuaOptions::new();
        // Both callbacks operate only on the just-loaded closure and leave
        // the stack unchanged. mlua checks CPU support before invoking them.
        #[cfg(xtx_codegen)]
        let options = unsafe {
            options.jit_compiler(match self {
                Self::Directives => Some(xtx_compile_directives),
                Self::All => Some(xtx_compile_all),
                Self::Disabled => None,
            })
        };
        Lua::new_with(StdLib::ALL_SAFE, options)
    }
}
