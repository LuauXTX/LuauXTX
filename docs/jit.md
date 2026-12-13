# Luau native compilation

The CLI uses Luau's code generator through the vendored mlua 0.12.1 and
Luau 0.736. The default honors native directives in each chunk. Scripts
without directives normally run in the interpreter.

| Command | Behavior |
| --- | --- |
| `luauxtx run main.luau` or `luauxtx main.luau` | Respect native directives |
| `luauxtx run main.luau --native` | Explicitly select the default |
| `luauxtx run main.luau --native-all` | Try every eligible function, including cold code and unmarked siblings of marked functions |
| `luauxtx run main.luau --no-native` | Skip code generator initialization and compilation, even for marked functions |

With `run`, put native options before or after the script. End CLI options
with `--` to pass a flag through verbatim. Conflicting modes are errors.
With the original direct invocation, put options **before** the script.
Arguments after its path remain script arguments.

```sh
luauxtx --native-all main.luau
luauxtx run main.luau --no-native -- --native-all
luauxtx run --allow-ffi examples/ffi.luau --native -- ./example.dll
```

FFI permission is independent of JIT. Only `--allow-ffi` before the script
enables native libraries. See [FFI safety and examples](ffi.md).

## Choosing functions

Put `--!native` in a file's comment header, before executable code. It
applies to that chunk. Each required file, package, or built-in has its
own directives. To target just one function, omit the file directive and
use the attribute instead.

```luau
@native
local function sumSquares(count: number): number
    local total = 0
    for i = 1, count do
        total += i * i
    end
    return total
end

print(sumSquares(100)) -- 338350
```

The VM applies the selected policy when loading chunks, including modules
loaded later and code loaded through `loadstring`. The Rust `luauxtx::run`
entrypoint uses directive mode. `run_with_host` keeps the caller's VM settings.

## Compatibility and trade-offs

- Native builds enable code generation on x86-64 and ARM64. Luau checks CPU
  and runtime support, including AVX on x86-64 and applicable stack unwinding
  requirements. Unsupported systems use the interpreter. Explicit native
  options print a fallback notice on unsupported hosts. WebAssembly uses
  the interpreter.
- Compilation happens at load time. It costs startup time and executable
  memory. Luau can skip cold code such as a top-level chunk with no loops,
  decline large functions, or return to the interpreter during a call.
  Mutable global lookups can cause such exits. Local references and numeric
  type annotations are useful in hot loops.
- Native code rarely helps I/O waits. Measure a representative workload
  before selecting `--native-all` for short-lived scripts.

## Benchmarks

Build a release CLI and run [the benchmark](../benchmarks/jit.luau)
with the same iteration count in each mode. On Windows use
`target/release/luauxtx.exe`.

```sh
cargo build --release --locked -p luauxtx
target/release/luauxtx run benchmarks/jit.luau --no-native -- 1000000
target/release/luauxtx run benchmarks/jit.luau --native -- 1000000
target/release/luauxtx run benchmarks/jit.luau --native-all -- 1000000
```

Each row reports the median of seven timed runs after one warm-up and a
checksum. Compare checksums before comparing timings. The script measures
arithmetic, branching loops and indirect function calls. Startup and code
generation happen outside the timed sections. Measure the whole process
separately when startup matters.

## Implementation notes

mlua's standard JIT switch controls compilation of newly loaded chunks.
Its C entrypoint always requests Luau's default compilation flags. The
vendored mlua hook lets the runtime select Luau's C++ directive-only or
cold-function flags when creating the VM. The adapter in `src/codegen.cpp`
uses the linked backend and the matching headers in `vendor/luau736`.
The Rust build checks the linked Luau version. The native mode regression
test inspects live frames using Luau's `lua_incustomexecution` API.
