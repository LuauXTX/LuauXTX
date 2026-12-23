# Native libraries in LuauXTX

**Native libraries bypass the Luau sandbox and may crash the runtime.** Loading
a library can execute code before you call any exports. Enable FFI only when
you trust the script, all its dependencies, and the libraries they load.

The native CLI disables FFI by default. Put `--allow-ffi` **before** the entry
script. Permission applies to the entire VM, including imported packages.
Passing the flag as a script argument has no effect on permissions. The browser
and the Rust `luauxtx::run` host do not provide FFI. Disabling this module does
not isolate scripts from the CLI's other system and process APIs.

For [packaged applications](packaging.md#permissions-and-native-dependencies),
use `--luauxtx-allow-ffi` as the first application argument. Ship the native DLL,
shared object or dynamic library beside the executable.

## Try the example

From the repository root, build the [test library](../tests/ffi/library.rs)
with the same architecture as the runtime. Use the command for your platform.

| Platform | Build command |
| --- | --- |
| Windows | `rustc --edition=2024 --crate-type=cdylib tests/ffi/library.rs -o example.dll` |
| Linux | `rustc --edition=2024 --crate-type=cdylib tests/ffi/library.rs -o example.so` |
| macOS | `rustc --edition=2024 --crate-type=cdylib tests/ffi/library.rs -o example.dylib` |

Run [examples/ffi.luau](../examples/ffi.luau), replacing the extension as needed.

```sh
cargo run -- --allow-ffi examples/ffi.luau -- ./example.dll
```

The example prints `30` and `12`. With an installed CLI, use
`luauxtx --allow-ffi examples/ffi.luau -- ./example.dll`. You can replace
the library with your own C ABI exports without rebuilding LuauXTX.

```luau
local ffi = require("@xtx/ffi") -- also available as @luauxtx/ffi
local lib = ffi.load("./example.dll")
local add = lib:bind("add", "(i32, i32) -> i32")
print(add(10, 20))
```

`ffi.load(path)` uses the platform loader. Prefer an absolute path to a
trusted file. A path starting with `./` is relative to the process working
directory. Bare filenames follow platform search rules. Bound functions
keep their library loaded even if the original handle is garbage collected.
Calls are synchronous and block the calling thread.

## Binding several exports

Pass a table of export names and signatures to `ffi.load`. You can mix
strings and table descriptors. The call returns only after every symbol
and signature has been checked. Use a dot to call a bound function.

```luau
local lib = ffi.load("./example.dll", {
    add = "(i32, i32) -> i32",
    subtract = "(i32, i32) -> i32",
    multiply = { args = { "i32", "i32" }, returns = "i32" },
})
print(lib.multiply(lib.add(3, 4), lib.subtract(5, 2))) -- 21
```

The handle still supports `lib:bind`. The name `bind` is reserved in a bulk
declaration. To access an export named `bind`, use `lib:bind("bind", signature)`.
Use brackets for names that aren't valid Luau identifiers.

## Declaring signatures

`lib:bind(exportName, signature)` resolves the exact exported name and
prepares a fixed-arity function. String signatures have the form
`(argument, ...) -> result`. Whitespace between tokens is optional. Put an
ABI before the opening parenthesis to override the default. Examples include
`system(bool) -> bool`, `() -> string`, and `(pointer, u8) -> void`.

For the equivalent table form, use the library header to specify `args`
(a dense array of up to 64 types, or `{}`) and `returns` (one type).
The optional `abi` field selects the calling convention.

```luau
local add = lib:bind("add", { args = { "i32", "i32" }, returns = "i32", abi = "c" })
```

Both forms share type, ABI, and argument checks. Syntax errors report
the symbol, one-based byte offset, and expected token. In strict Luau,
an explicit `ffi.Bindings` annotation helps check a bulk declaration.

| ABI | Availability |
| --- | --- |
| `"c"` or `"cdecl"` | Default platform C ABI |
| `"system"` | Platform system ABI, including stdcall on 32-bit x86 Windows |
| `"stdcall"` | 32-bit x86 Windows |
| `"win64"` | x86-64 |
| `"sysv64"` | x86-64 Unix |

Unsupported conventions raise an error. Variadic functions, C++ member
functions, and exceptions crossing the ABI boundary are unsupported. Expose
a fixed C ABI wrapper when needed.

| Type | Luau representation |
| --- | --- |
| `i8`, `u8`, `i16`, `u16`, `i32`, `u32` | Integer in the declared signed or unsigned range |
| `i64`, `u64` | Integer or exact decimal string. Use strings outside ±9,007,199,254,740,991. Results outside this range are strings. |
| `isize`, `usize` | Signed and unsigned pointer-sized **integers**. They use the running process's width and the corresponding 32-bit or 64-bit conversion rules, including exact decimal strings on 64-bit hosts. Both work in signatures, callback arguments/results and struct fields. |
| `f32`, `f64` | Number, rounded to the declared precision |
| `bool` | Boolean for a one-byte C boolean. Use `i32` for a 32-bit Windows BOOL. |
| `string` | Read-only NUL-terminated byte string. Embedded NULs in arguments are rejected. A returned string is copied immediately, and NULL becomes `nil`. |
| `pointer`, `ptr` | A managed allocation, a borrowed view, an opaque pointer or `nil` for NULL. Addresses remain native pointers. Numeric addresses are rejected. |
| `void` | Return only. Produces zero Luau results. |

### Structs by value

Use `struct{u8, f64, i16}` or `{ struct = { ... } }` to describe 1–32 scalar fields in declaration
order. Values are arrays in that same order. libffi calculates C alignment
and padding. Fields can be integers, floats, or booleans. Packed layouts,
bitfields, unions, and nested types are unsupported.

```luau
local adjust = lib:bind("adjust", "(struct{u8, f64, i16}) -> struct{u8, f64, i16}")
local result = adjust({ 7, 3.25, -4 })
print(result[1], result[2], result[3]) -- 8, 6.5, -5
```

## Memory and pointers

`ffi.alloc(byteCount)` allocates 1 byte to 64 MiB of zeroed memory. Reads
and writes use zero-based byte offsets. Reads produce binary Luau strings.
Writes accept strings or Luau buffers, including embedded NUL bytes.

```luau
local store = lib:bind("store", { args = { "pointer", "u8" }, returns = "void" })
local bytes = ffi.alloc(4)
bytes:write(1, "B\0D")
store(bytes, 65)
assert(bytes:read(0, 4) == "AB\0D")
bytes:free()
```

Out-of-bounds access, double free, and use after free raise errors. Garbage
collection releases unreferenced allocations. Memory stays borrowed for
the duration of a native call. A callback cannot access or free that memory
through Luau during the call. A pointer returned into a supplied allocation
keeps it alive and becomes invalid after explicit free.

Native code **must** respect buffer lengths. The runtime cannot check native
loads or stores. Treat input memory and strings as borrowed for the call.
A returned `string` must remain readable and NUL-terminated until copied.
For library-owned resources use `pointer` and follow the library's lifetime
and release rules. Opaque pointers can be passed back to native functions.
LuauXTX cannot detect when a library frees them or automatically call its
destructor. Never write through a pointer to a read-only string.

### Ownership and bounds

| Value | Lifetime and permitted operations |
| --- | --- |
| `ffi.alloc(n)` | LuauXTX owns the bytes. Use `:read`, `:write` and `:free()`. Garbage collection also releases the allocation. |
| Opaque native handle | Use the API that created it. A handle may identify a resource without pointing at readable memory. Pass it back using `ptr` and use the documented native release function. |
| External memory pointer | The library or caller controls its lifetime. Only access bytes when the native contract guarantees a valid region and appropriate access. |
| `ffi.borrow(p, size)` | A non-owning view of the next `size` bytes. Use `:read`, `:write` and `:release()`. Releasing invalidates the view and its derived pointers and subviews. It leaves the original allocation alone. |

**Invalid external access can corrupt memory or crash the process, even in
`pcall`.** A declared view checks the bounds you supply. LuauXTX cannot
verify the actual external allocation, its permissions, or when the library
frees or moves it. Release views before unlocking, reallocating or freeing
the underlying resource. Native calls receive just the pointer and can ignore
view bounds. Never let native code retain a pointer into temporary storage.

The following operations all require the same FFI permission as `ffi.load`.
They reject null addresses, arithmetic overflow, invalidated tracked memory
and ranges outside known bounds. Sizes and offsets must be exact integers.

* `ffi.read(p, offset, length)` copies bytes into a string. Read in chunks of
  at most 64 MiB.
* `ffi.write(p, offset, data)` writes a string or buffer without a terminator.
* `ffi.copy(destination, source, length)` copies bytes, allowing overlap.
* `ffi.offset(p, bytes)` returns a derived pointer. The signed displacement
  may move backward inside the same region. The one-past-end address permits
  zero-length access only.
* `ffi.borrow(p, size)` can narrow existing bounds. Pointers derived from
  FFI input strings remain read-only in these memory operations.

```luau
local bytes = ffi.alloc(8)
local view = ffi.borrow(bytes, 4)
view:write(0, buffer.fromstring("A\0BC"))
ffi.copy(ffi.offset(bytes, 4), view, 4)
assert(ffi.read(bytes, 4, 4) == "A\0BC")
view:release()
bytes:free()
```

On Windows, run `luauxtx --allow-ffi examples/ffi-windows.luau`.
The [example](../examples/ffi-windows.luau) calls `GlobalSize` with a movable
`GlobalAlloc` handle. It accesses bytes through the pointer from `GlobalLock`,
then releases the view, unlocks the handle and calls `GlobalFree`.
For ordinary clipboard text use [native graphics](graphics.md#clipboard-text)
without enabling FFI.

## Callbacks

Nest a function signature in the argument list and pass a Luau function directly.
For example, `(i32, (i32) -> i32) -> i32` takes an integer and a callback.
You can also write `(i32, c(i32) -> i32) -> i32` or use a callback descriptor.
The inner signature has its own optional `abi`. It accepts scalar arguments
and a scalar or `void` result.

```luau
local transform: ffi.Callback = { callback = { args = { "i32" }, returns = "i32" } }
local twice = lib:bind("twice", { args = { "i32", transform }, returns = "i32" })
assert(twice(3, function(n: number) return n * 2 end) == 12)
```

Callbacks must run synchronously on the calling thread and cannot yield.
**Never use an API that stores a callback or calls it after returning.**
The executable callback is released when the outer call ends. A callback
error or wrong-thread invocation returns zero to native code for a non-void
result and raises a Luau error after the native function returns. A wrong-thread
invocation never enters the VM.

## Handling errors

`ffi.lastError()` returns the Windows last-error code or Unix `errno`
captured on this OS thread immediately after the most recent bound call
returned through libffi. The initial value is zero on a fresh thread.
The snapshot is taken before callback checks and result conversion, including
for `void` and NULL returns. Reading it does not clear it. Another bound
call on that thread replaces it, even from another Luau coroutine.

Check the function's documented failure result first. Successful functions
may leave an older error code in place. Some libraries use a return code or
their own error channel. LuauXTX does not reset the OS error slot before calls.

```luau
local ptr = kernel32.GlobalLock(handle)
if ptr == nil then
    error("GlobalLock failed with Windows error " .. ffi.lastError())
end
```

Use `pcall` for loader errors, missing symbols, malformed signatures,
argument errors, and callback failures.

```luau
local ok, err = pcall(function()
    lib:bind("missing_export", { args = {}, returns = "void" })
end)
if not ok then print(err) end
```

The loader cannot verify that a valid declaration matches the native export.
A wrong ABI, invalid pointer, or native fault can terminate the process even
inside `pcall`. Run `cargo test --locked -p luauxtx --test ffi` to compile
a temporary shared library and exercise the CLI and example on your system.


## Layout and pointer fields

In 0.4, `ffi.layout(spec, abi?)` uses the target's libffi layout rules.
Use a scalar, pointer, string pointer, `{struct={...}}` or
`{array=element, count=n}`. The result has `size` and `alignment` in
bytes. Structs include `fields`, arrays include `element`, and both
provide one-based lists of zero-based byte `offsets`. Layouts have a
4,096-node budget and bounded nesting. Use `ffi.layout("usize").size`
for native pointer width. Unsupported calling conventions are errors.

```luau
local ffi = require("@xtx/ffi")
local layout = ffi.layout({struct={"u32", {array="u16", count=3}, "ptr"}}, "system")
local offset = assert(layout.offsets)[3]
local slot = ffi.alloc(layout.size, layout.alignment)
local target = ffi.alloc(4)
target:write(0, "demo")
ffi.writePointer(slot, target, offset)
local value = assert(ffi.readPointer(slot, offset))
print(ffi.read(value, 0, 4))
ffi.writePointer(slot, nil, offset)
slot:free()
target:free()
```

`ffi.alloc(bytes, alignment?)` accepts power-of-two alignments up to 65,536.
Only the requested bytes are accessible. `writePointer(slot, value, offset?)`
stores a native address directly. `readPointer(slot, offset?)` returns a
pointer or nil for null. The default offset is zero. Both check the entire
pointer-sized field for managed slots. Keep the exact target userdata and
its owner alive while the address is in use. Managed slots keep weak
provenance for an unchanged field written through this API. Expired or
freed managed targets are rejected when that provenance is available.

Raw copies, external slots, and values changed by native code can lose
provenance. Treat untracked addresses as unsafe external pointers with
unknown bounds and lifetime. Pointer fields never transfer ownership.
Use these functions as ffixit's pointer codecs. Nested layout inspection
does not extend the by-value calling ABI. Pass complex records by pointer
when the native declaration allows. Callbacks remain synchronous and
call-scoped. Never let native code retain them after the call.
