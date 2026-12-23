# LuauXTX

LuauXTX is an early Node-style runtime for trusted Luau scripts. Rust hosts the
official Luau VM; Tokio provides its event loop and asynchronous system APIs.

## Desktop and CLI applications

The [0.4 API guide](docs/desktop.md) covers parallel workers, file watching,
module reload, terminal input, binary streams, interactive subprocesses, local IPC,
HTTP, compression, SQLite, XML and diagnostics. Try the
[runnable examples](examples/desktop) or run the integration tests with
`cargo test --locked -p luauxtx --test desktop`. Use `--allow-ipc` before
the script for local IPC. FFI still needs its own `--allow-ffi` grant.

## Standard library

Public runtime APIs are implemented in Luau under [`lib/`](lib/) and bundled
into the executable at compile time. Rust exposes private callback-based host
primitives to those modules only; user scripts receive the public `Promise`,
`task`, `fs`, and `http` APIs instead.

- [`lib/async/promise.luau`](lib/async/promise.luau) implements promise state and chaining.
- [`lib/async/task.luau`](lib/async/task.luau) wraps coroutine scheduling and timers.
- [`lib/system/fs.luau`](lib/system/fs.luau) turns filesystem completions into promises.
- [Path manipulation](docs/paths.md) covers working directories, drives, UNC shares and portable components.
- [Serialization](docs/serde.md) covers UTF-16 buffers, strict JSON, explicit nulls and the TOML/YAML subsets.
- [`lib/net/http/client.luau`](lib/net/http/client.luau) provides HTTP client requests.
- [`lib/net/http/server.luau`](lib/net/http/server.luau) provides a small HTTP server.

To add a built-in module, create a `.luau` file in `lib/` and rebuild. Module
names follow their path, so `lib/system/path.luau` is loaded with
`require("@luauxtx/system/path")` and `lib/crypto/base64.luau` is loaded with
`require("@luauxtx/crypto/base64")`. `@luauxtx/` is a virtual native namespace;
it is not a directory under `lib/`. For example, `@luauxtx/gfx` maps to
`lib/gfx.luau`. The shorter `@xtx/` prefix works for every built-in and shares
the same cache. For example, `require("@xtx/system/fs")` returns the same table
as `require("@luauxtx/system/fs")`.
Directory modules can use `init.luau`, such as `lib/json/init.luau` for
`require("@luauxtx/json")`. The build rejects duplicate module names.

```luau
local path = require("@luauxtx/system/path")
local json = require("@xtx/serde/json")
local file = path.absolute(path.join("", "src", "main.luau"))
print(json.pretty({ file = file, relative = path.relative(".", file) }))
```

## Run

```bash
cargo run -- examples/hello.luau world
luauxtx run main.luau --native
luauxtx run main.luau --native-all
luauxtx run main.luau --no-native
```

On supported x86-64 and ARM64 systems, LuauXTX uses Luau's native code
generator for files marked `--!native` and functions marked `@native` by
default. Use `--native-all` to try compiling every eligible function or
`--no-native` for the interpreter. See the [JIT guide and benchmarks](docs/jit.md).

## Package a native application

See [installer APIs](docs/installer-apis.md) for registry access, UAC,
Windows known folders, executable metadata and atomic asset extraction.

Run these commands in a project with its xtpkg dependencies installed.

```powershell
luauxtx build src/main.luau -o rixcal.exe
.\rixcal.exe sources list
.\rixcal.exe backup TestProject -d TestBackup
```

Standalone builds contain the runtime, project bytecode and installed packages.
Use `--include "assets/**"` for resources, or `--shared` to distribute several
applications with one adjacent runtime library. On Windows, build with
`--shared --no-bundle-runtime` to use an installed runtime. Generate the
[redistributable payload](docs/packaging.md#building-a-redistributable)
with `luauxtx build-runtime --output dist/runtime`. See the
[packaging guide](docs/packaging.md) for manifest settings, targets, permissions,
the binary format and a [working xtcli project](examples/packaged-cli).

## Browser build

Install `wasm-bindgen-cli`, then build the browser crate from the repository
root. On this MSYS2 setup Luau's C++ build needs the installed WASI sysroot:

```powershell
cargo install wasm-bindgen-cli
$env:LUAU_CXXFLAGS = "--target=wasm32-wasip1 --sysroot=D:/Toolchains/msys64/ucrt64/share/wasi-sysroot"
cargo build -p luauxtx-web --target wasm32-unknown-unknown --release
wasm-bindgen --target web --out-dir web/demo/pkg target/wasm32-unknown-unknown/release/luauxtx_web.wasm
cd web/demo; python -m http.server
```

Open the printed local URL. The demo executes Luau through the exported `run`
function and uses the browser DOM binding to update its button.

The executable accepts a script followed by script arguments. A standalone
separator is optional:

```bash
luauxtx app.luau -- production 3000
```

## Available APIs

```lua
print(process.argv[3])
print(process.cwd())
print(process.getenv("HOME"))

fs.write("message.txt", "hello"):await()
print(fs.read("message.txt"):await())

local config = require("./config") -- .luau, .lua, or directory/init.luau
```

The [filesystem API](docs/filesystem.md) runs I/O on Tokio's blocking pool.
Use `fs.readDir(dir, {metadata = true, followSymlinks = false})` to scan a
directory in one Promise. Use `fs.checkPath` to inspect components and
`fs.realpath` to resolve links. Writes accept binary strings and buffers,
including [UTF-16](docs/serde.md#utf-16). Both writes and renames accept
`{overwrite = false}` for atomic exclusion of an existing destination.

`process.cwd()`, `process.chdir(path)`, and `process.exit(code?)` control the
current process. `process.spawn(command, args?, options?)` starts a program and
returns its PID. `process.exec(command, args?, options?)` waits and returns
`{ code, stdout, stderr }`. Arguments are arrays and are passed directly (no
shell); options may include `cwd` and `env = { NAME = "value" }`.

```lua
task.delay(0.5, function()
    print("later")
end)

local response = http.fetch("https://example.com"):await()
print(response.status, response.body)
```

`task.wait`, `task.spawn`, `task.defer`, and `task.delay` use the runtime event
loop. `Promise` supports `resolve`, `reject`, `all`, `andThen`, `catch`, and
`await`. HTTP currently provides an asynchronous `http.fetch(url)` GET client.

For a small HTTP server, use `require("@luauxtx/net/http/server")`. `createServer` takes
a function (or a `net/http/router` router), and `listen(port)` begins accepting
connections on `127.0.0.1`. Request bodies are strings; `res:send`,
`res:json`, `res:status`, and `res:header` build the response.

`require("@luauxtx/net/websocket")` supports both client and standalone server sockets.
`websocket.connect("ws://...")` (and `wss://`) returns a Promise for a socket;
use `socket:send`, `socket:sendBinary`, `socket:receive`, and `socket:close`.
`websocket.listen(port, handler)` accepts WebSocket connections on `127.0.0.1`.

`net/tcp` provides `connect(host, port)` and `listen(port, handler)`; connected
sockets expose Promise-based `send` and `receive`. `net/udp.bind(port)` returns
a datagram socket with `send(data, host, port)` and `receive`. `net/dns.lookup`
asynchronously resolves a hostname to an array of IP-address strings.

`require` caches module return values. Modules must return the value they
export. Native modules use `require("@luauxtx/system/fs")`,
`require("@luauxtx/system/path")`, `require("@luauxtx/net/http")`,
`require("@luauxtx/net/url")`, `require("@luauxtx/async/promise")`, and
`require("@luauxtx/async/task")`. `require("@luauxtx/process")` returns the
native process API. `process`, `fs`,
`http`, `task`, and `Promise` remain available as globals.

Unprefixed native names are compatibility fallbacks. For example,
`require("system/fs")` first checks for `system/fs.luau`, `system/fs.lua`, or
`system/fs/init.luau`/`init.lua` relative to the importing file; a matching local
module wins. If no local file matches, it loads the native module. Explicit
`@luauxtx/...` and `@xtx/...` imports bypass local files and packages and share the same native
cache as an unshadowed compatibility import. Unknown native names produce an
error without falling back to the filesystem. Native modules use the explicit
prefix for their own dependencies too.

The entry script may use `:await()`. Modules loaded by `require` execute
synchronously while loading, so asynchronous work belongs in exported
functions or in a promise returned by the module.

This runtime runs trusted local code. Its file APIs are not sandboxed.

## Native FFI

Use `require("@xtx/ffi")` to call exported functions in Windows DLLs, Linux
shared objects, and macOS dynamic libraries. The native CLI requires explicit
permission with `luauxtx --allow-ffi script.luau`. **Native libraries bypass
the Luau sandbox and may crash the runtime.** Enable FFI only for trusted
scripts, dependencies, and libraries.

```luau
local ffi = require("@xtx/ffi")
local lib = ffi.load("./example.dll", { add = "(i32, i32) -> i32" })
print(lib.add(10, 20))
local twice = lib:bind("twice", "(i32, (i32) -> i32) -> i32")
print(twice(3, function(n: number) return n * 2 end))
```

See the [FFI guide](docs/ffi.md) for signatures, memory, and callback lifetimes
and a [runnable example](examples/ffi.luau).

## Native 2D graphics

Use `require("@luauxtx/gfx")` for native windows, input/IME events, GPU drawing,
images, Unicode text, clipping, and affine transforms. This is a primitives
backend for third-party Luau GUI libraries, with no widgets or layout engine.
See the [complete graphics API](docs/graphics.md) and run
`luauxtx examples/graphics.luau` or `luauxtx examples/graphics-events.luau`.
Graphics uses an event-driven `gfx.run(...)` loop; ordinary CLI scripts keep
working without a display or GPU.

## Installed packages (native CLI)

Install a dependency with [XTPKG](https://github.com/LuauXTX/xtpkg), then require
it by its package name:

```bash
xtpkg add xtest
luauxtx src/main.luau
```

```luau
local xtest = require("xtest")
local scoped = require("scope/package") -- after installing scope/package
```

No import adapter or generated wrapper path is needed. Starting at the importing
file's directory, the native runtime checks `packages/.xtpkg-imports.json` at
each directory and walks up to the filesystem root. The nearest map containing
the requested name wins. A nearer map without that name allows the search to
continue. A malformed map or a broken matching entry produces an error with the
map path and package name; it does not silently load a different parent version.
Resolution follows the importing file, even if the working directory changes.

XTPKG already generates maps with this format:

```json
{
  "xtest": {
    "path": "./xtest",
    "entry": "src/main.luau",
    "version": "1.0.0"
  },
  "scope/package": {
    "path": "./scope/package",
    "entry": "init.lua",
    "version": "1.0.0"
  }
}
```

`path` is a directory relative to the map's `packages/` directory, and `entry`
is an exact `.lua` or `.luau` file relative to that package directory. Version,
revision, and other metadata do not affect runtime resolution. Paths must stay
inside their package installation; traversal, absolute map paths, device names,
and symlink entries escaping the package directory are rejected. Import maps
are limited to 2 MiB. Package names use XTPKG's lowercase `name` or
`scope/package` syntax; arbitrary package subpaths and Node's `@scope` syntax
are not supported.

Both flattened XTPKG dependencies and nested installations work. For example,
`packages/outer/packages/.xtpkg-imports.json` can select a private dependency
for modules inside `outer`; otherwise they find the project's shared packages.
An exported function keeps its defining module's resolution context when
called later, including from a timer or callback.

Use `@luauxtx/...` or `@xtx/...` to select native modules unambiguously. Legacy native aliases
prefer a matching relative file, then fall back to the native module. Other bare
names continue to use installed package maps. Relative
imports (`./module`, `../module`), absolute paths, `.lua`/`.luau` extension
lookup, and directory `init.lua`/`init.luau` imports continue to work. Existing
XTPKG wrappers such as `require("./packages/xtest")` also remain usable. Files
are cached by their canonical filesystem path, so bare imports, wrappers,
absolute paths, `..` paths, and symlinks share the entrypoint's export and run it
once per VM. Windows separator and case variants share that cache too. Failed
loads can be retried; circular imports report an error.

The loader only reads installed files. It does not invoke XTPKG, fetch missing
packages, or run installation hooks. Install packages explicitly before running
your script. Filesystem package loading belongs to the native CLI; the browser
host continues to expose embedded built-ins only.

## Tests

```bash
cargo test --locked -p luauxtx
```

The CLI integration suite covers package precedence, scoped names, nested and
flattened dependencies, deferred imports, canonical caching, map errors, and
portable path validation. CI runs the suite on Windows, Linux, and macOS.
File-symlink assertions on Windows require Developer Mode or symlink privilege;
the test reports a skip for those assertions if that privilege is unavailable.

## Next steps

- HTTP server and TCP APIs
- permissions and isolated script execution
