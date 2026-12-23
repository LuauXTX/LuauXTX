# Packaging native applications

Run `luauxtx build` on the developer machine. The builder compiles Luau files
to bytecode, indexes the project and attaches it to a prebuilt native launcher.
Recipients need no CLI, xtpkg, source tree or compiler. Shared builds need a
compatible runtime library.
Ordinary OS dependencies of the target launcher and any external programs
your application starts still apply.

## Quick start

In Rixcal's project directory, install dependencies once and build the app.
The last two commands use the user's existing Rixcal configuration. The backup
command requires a registered source and destination and writes a backup.

```powershell
xtpkg install
luauxtx build src/main.luau -o rixcal.exe
.\rixcal.exe sources list
.\rixcal.exe backup TestProject -d TestBackup
```

For a self-contained example, try [the xtcli project](../examples/packaged-cli).
Its manifest sets the entrypoint, includes a text resource and requests an
optimized, compressed build.

```powershell
cd examples/packaged-cli
xtpkg install
luauxtx build
.\greet.exe LuauXTX --loud
# HELLO, LUAUXTX!
```

On Linux or macOS run `./greet LuauXTX --loud`. Copy just the resulting
executable to another directory to test distribution.

## Choose a runtime

| Mode | Files to distribute | Use case |
| --- | --- | --- |
| `--standalone` (default) | One executable with LuauXTX and its standard library | Portable tools |
| `--shared` | One small launcher per app plus a matching runtime library in the same directory | Several apps in one directory |
| `--shared --no-bundle-runtime` (Windows) | Only the launcher with its embedded application bundle | Apps using a centrally installed redistributable |

The shared library is `luauxtx.dll` on Windows, `libluauxtx.so` on Linux or
`libluauxtx.dylib` on macOS. The launcher loads the absolute path beside its
own executable first. Windows also supports [installed runtimes](#windows-runtime-discovery) and
[GUI subsystems](installer-apis.md#pe-resources-and-installed-runtimes).
Keep the installation directory trusted. Building a second
app in the same folder reuses an identical library. Stage a fresh directory
when upgrading a runtime. A different library already there stops the build.

```bash
luauxtx build src/main.luau --release --shared --compress -o dist/mytool
./dist/mytool --help
```

The developer can build the native toolchain once from this repository with
`cargo build --release --locked -p luauxtx`. Keep `luauxtx`, `luauxtx-shared`
and the shared library from `target/release` together for shared builds.
Both tools have an `.exe` suffix on Windows. Standalone builds for the host
only need the main CLI. No compiler is invoked during application packaging.

Windows launchers inherit the toolchain's C runtime linkage. A normal MSVC
build can require the Visual C++ redistributable. To build the x64 tools with
the C runtime linked statically, run the following in a fresh PowerShell
session from the LuauXTX checkout.

```powershell
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = "-C target-feature=+crt-static"
cargo build --release --locked -p luauxtx --target x86_64-pc-windows-msvc
```

Use the tools in `target/x86_64-pc-windows-msvc/release` for that distribution.
Third-party DLLs may have their own runtime requirements.

## Windows runtime discovery

```powershell
luauxtx build src/main.luau --standalone -o portable/rixcal.exe
luauxtx build src/main.luau --shared -o local/rixcal.exe
luauxtx build src/main.luau --shared --no-bundle-runtime -o installed/rixcal.exe
```

Both shared commands produce the same kind of launcher. The last command
skips copying the DLL and works with just the CLI and shared launcher on
the build machine. Use a fresh output folder. An existing DLL is left in
place and still takes priority. Standalone builds reject this option.

The Windows launcher tries the first compatible candidate in this order.

1. `luauxtx.dll` beside the application executable.
2. The current user's registration under `HKCU\Software\LuauXTX\Runtime\v1\x64`.
3. The machine registration under `HKLM\Software\LuauXTX\Runtime\v1\x64`.

The launcher reads the **64-bit registry view** and selects the application's
architecture (`x64`, `arm64` or `x86`). It reads only the matching ABI and
architecture key. It never scans unregistered directories. Each registration
points to one DLL directory on a local drive.

| Value | Registry type | Contents |
| --- | --- | --- |
| `InstallPath` | `REG_SZ` | Absolute directory containing `luauxtx.dll`, with folder names already expanded |
| `RuntimeVersion` | `REG_SZ` | Exact DLL release from `runtime.json` field `version` |
| `AbiVersion` | `REG_DWORD` | Numeric `abiVersion`, currently 1 |
| `Architecture` | `REG_SZ` | `architecture` matching the key and executable |

Legacy keys containing only `InstallPath` remain supported. Partial metadata
or a version that disagrees with the DLL invalidates a modern registration.
The launcher inspects the PE machine, required exports, target and compatibility
records before loading. It uses an absolute path and restricts dependency lookup
to the DLL directory and System32 with
[LoadLibraryExW](https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-loadlibraryexw).
Neither the working directory nor `PATH` supplies a runtime. The host checks
the C ABI and asks the runtime to validate the actual bundle. A failed check
allows the next candidate. Once execution begins the host never retries it.

Elevated processes and processes whose token cannot be queried skip HKCU.
Both local and machine DLLs must then reside under a native Program Files
folder. The launcher checks the resolved DLL and directories up to that folder
for trusted ownership and write permissions. It accepts administrators,
LocalSystem and TrustedInstaller as owners and writers and fails closed on
unrecognized grants. Protect the installation, its dependencies and registry
key. Compatibility checks do not verify a publisher's identity.

If no candidate works, the launcher exits unsuccessfully with the required
ABI, architecture and individual failures. Console applications write to
stderr. GUI applications display a native error dialog. The launcher never
downloads or installs software.

## Building a redistributable

Run the export command from the installer project with the matching host
runtime next to the developer CLI. This example embeds the two generated
assets into a standalone installer project that already has an entrypoint.

```powershell
luauxtx build-runtime --output dist/runtime
luauxtx build src/main.luau --standalone --subsystem windows --include "dist/runtime/**" -o xtsetup.exe
```

`build-runtime` (also `-o DIRECTORY` for the output) copies the same host
library used by ordinary shared builds. It needs no application source.
On Windows the files are `luauxtx.dll` and `runtime.json`. The JSON includes
`version`, `abiVersion`, `architecture`, `platform`, `filename`, exact output file `size` in bytes, lowercase
`sha256`, `target`, `bundleVersion`, `luauVersion`, `bytecodeVersion` and
`bytecodeTypeVersion`. Run it with each architecture's toolchain. Identical
outputs can be reused. Export a changed build into an empty directory.

For a custom installer, follow these steps.

1. Verify the source and sign the DLL before generating the final checksum.
   Include any additional GUI assets alongside the runtime glob and sign
   the finished executable. Use `@xtx/assets` to read the metadata.
2. Resolve the base with `require("@xtx/system/os").knownFolder("LocalAppData")`
   for a user install or `knownFolder("ProgramFiles")` for all users.
   `luauxtx build-runtime --help` prints these locations on Windows.
   The standard paths are `%LOCALAPPDATA%\LuauXTX\Runtime\v1\luauxtx.dll`
   and `%ProgramFiles%\LuauXTX\Runtime\v1\luauxtx.dll`. For multiple
   architectures use separate directories such as `v1\x64` and `v1\arm64`
   and register each absolute directory. A new ABI uses a separate version
   directory and registry branch.
3. Create the directory with appropriate permissions. Use
   `assets.extract("dist/runtime/luauxtx.dll", outputPath, {sha256 = metadata.sha256}):await()`.
   For upgrades stage a new protected directory and keep the old files
   until the switch succeeds. Never rely on an elevated install loading
   assets from an untrusted directory.
4. After verification use [the registry API](installer-apis.md#windows-registry)
   with `{view = 64}` and the four fields above. Use HKCU for a per-user
   install and HKLM with administrator consent for a machine install.
   Restore the previous registration on failure. Remove only the matching
   registration and owned files on uninstall.

## Build configuration

```text
luauxtx build [entrypoint] [options]
luauxtx build --help
```

LuauXTX searches upward from the entrypoint's directory, or the current
directory if omitted, for the nearest `xtpkg.toml`. Its directory is the
project root. Without a manifest, run the command from the project root and
supply an entrypoint. An entrypoint outside the working tree uses its own
directory as root, or the parent of `src` if directly inside `src`.

```toml
[build]
entrypoint = "src/main.luau"
output = "dist/rixcal.exe"
mode = "standalone"
profile = "release"
jit = "directives"
target = "host"
strip = false
compress = true
include = ["assets/**"]
exclude = ["tests/**", "local/**", "assets/private/**"]

[build.metadata]
name = "Rixcal"
version = "0.1.0"
description = "Automated backup manager"
# icon = "assets/icon.ico"
```

CLI options take precedence. CLI entrypoint, icon and output paths use the
working directory. Manifest paths and all glob patterns use the project root.
Repeated CLI include or exclude options replace the corresponding manifest
list. Quote patterns to prevent shell expansion.

| Option | Manifest key under `build` | Behavior |
| --- | --- | --- |
| positional file | `entrypoint` | Defaults to `[package].entry`. Must be a project `.lua` or `.luau` file. |
| `-o PATH`, `--output PATH` | `output` | Defaults to the app name in the root, plus `.exe` for Windows. An explicit path is used as written. |
| `--standalone`, `--shared` | `mode` | `standalone` or `shared` |
| `--no-bundle-runtime`, `--installed-runtime` (alias) | `installed_runtime` | Skip staging the runtime DLL for a shared Windows target. Off by default. |
| `--subsystem console`, `--subsystem windows` | `windows.subsystem` | Windows console (default) or graphical application. |
| `--execution-level LEVEL` | `windows.executionLevel` | Windows manifest level. Use `asInvoker` (default), `highestAvailable` or `requireAdministrator`. |
| `--debug`, `--release` | `profile` | `debug` (default, optimization 1, debug 2) or `release` (optimization 2, line info) |
| `--strip`, `--no-strip` | `strip` | Omit bytecode debug info, including line numbers. Off by default. |
| `--compress`, `--no-compress` | `compress` | Use zlib for the application bundle. Off by default. |
| `--native`, `--native-all`, `--no-native` | `jit` | `directives` (default), `all` or `off` |
| `--include GLOB` | `include` | Add assets and extra scripts. Repeatable. |
| `--exclude GLOB` | `exclude` | Omit files and directories. Takes precedence over inclusion. |
| `--icon FILE.ico` | `metadata.icon` | Apply a Windows icon on a Windows build host. |
| `--target TARGET` | `target` | Host by default. See prebuilt targets below. |

`[build.metadata]` accepts string values. Name, version and description fall
back to `[package]` values. The final fallback name is the entrypoint stem.
The builder consumes `icon` as a path. Other values are available at runtime.
A successful rebuild replaces a packaged output. The builder refuses to
replace scripts, directories or unrelated files.

## Modules and xtpkg

Run `xtpkg install` on the build machine after changing dependencies. The
builder uses installed files and `packages/.xtpkg-imports.json` maps, including
nested maps. It checks declared dependencies and map entries. It does not
fetch packages or run project scripts. Keep the lockfile for repeatable builds.

Registry-qualified names such as `require("tools:windows")` and
`require("tools:author/widget")` use exact import-map keys. A colon separates
the registry alias from a portable package name. The alias belongs to the
importing project or package. Map paths and entrypoints must still be safe
relative paths without colons or traversal. Keep the generated nested maps
and forwarding modules when copying a package tree. For shared builds, ship
a runtime with qualified-import support alongside the matching builder.

All ordinary project and installed `.lua` and `.luau` files are compiled,
including files selected dynamically at runtime. An unused script with a syntax
error therefore fails the build. Exclude unused trees explicitly.

```luau
local providers = { ["local"] = "../providers/local" }
local provider = require(providers[destination.type])
```

Relative imports use the importing module's directory, extension and `init`
lookup. Package names and aliases search the nearest applicable bundled import
map and then its ancestors. Imports of the same file share the module cache.
Circular imports produce the usual error. `@xtx/` and `@luauxtx/` always
select built-ins. Legacy built-in names still yield to local files. Absolute
imports, escapes above the project root and fallback to loose scripts on disk
are disabled in packaged applications.

By default the builder skips dotfiles, `*.d.luau`, hidden directories, `tests`,
`local`, `examples`, `benchmarks`, `node_modules`, `dist` and `target`.
An entrypoint inside a skipped directory enables its tree. Include specific
extra files when needed. Version-control directories (`.git`, `.hg`, `.svn`)
and links or reparse points are never traversed. A matched link is an error.

Globs use project-relative paths. `*` stays within a component, `**` spans
directories, and matching a directory includes its descendants. Use forward
slashes and match filename case. Inspect broad includes carefully since they
can add credentials, previous builds or other private files. Include required
dependency license notices in your distribution.

## Resources and runtime paths

```bash
luauxtx build src/main.luau --include "assets/**" --include "local/plugin.luau"
```

```luau
local process = require("@xtx/process")
local path = require("@xtx/system/path")
local bundle = process.bundle
local text = if bundle then bundle.read("assets/message.txt")
    else fs.read("assets/message.txt"):await()
print(text)
print(process.executable, process.executableDir, process.cwd())
local settings = path.join(process.executableDir, "settings.json")
```

* `process.bundle` is absent during ordinary script execution. In a packaged
  app it exposes `entrypoint`, `metadata`, `profile`, `jit` and `shared`.
* `bundle.read(name)` synchronously returns a binary Luau string for an exact
  project-relative asset name using `/`. Unknown assets and script names
  raise errors. `bundle.list()` returns the sorted asset names. Resources
  are read-only and stay in memory. No temporary project tree is created.
* [Embedded asset APIs](installer-apis.md#assets-and-extraction) support
  `isBundled()`, `stat`, `size`, `hash`, `readRange` and atomic extraction
  with progress callbacks. Use `require("@xtx/assets").isBundled()` to
  select your development or packaged code path.
* `process.executable` and `process.executableDir` identify the running
  executable and installation directory. `process.cwd()` tracks the caller's
  working directory and changes made with `process.chdir`. The ordinary `fs`
  API operates on the real filesystem. Store mutable data in a writable location.
* `...` receives application arguments. `process.argv` retains the usual
  layout with the executable at index 1, logical entrypoint at 2 and arguments
  starting at 3. `process.readLine()` blocks for one UTF-8 stdin line, removes
  the line ending and returns `nil` at EOF. Standard output, environment,
  `process.exit`, promises, networking and filesystem APIs use the native host.

The compiled bytecode retains `--!native` and `@native` directives. The
[existing JIT](jit.md) generates machine code at runtime on supported CPUs.
Uncompiled functions run through the interpreter. Unstripped stack traces
use logical project paths. The build profile controls bytecode optimization
independently of the native launcher's Rust build profile.

## Permissions and native dependencies

**Native libraries bypass the Luau sandbox and may crash the runtime.**
Only run trusted applications. The native host already provides filesystem,
network and process APIs. Packaging adds no implicit FFI permission.
Enable FFI for the entire application with an explicit first argument.

```powershell
.\mytool.exe --luauxtx-allow-ffi command
```

The launcher consumes that flag. A plain `--allow-ffi` is an application
argument. Use `--luauxtx-args` as the first argument to forward a literal
reserved flag, especially when forwarding arguments from another program.

Distribute trusted native dependencies for the target OS and architecture
as separate files alongside the app. Supply their OS-level dependencies too.
The OS loader needs a real file. Including a DLL as a resource only embeds
its bytes. Load it explicitly using the [FFI API](ffi.md).

```luau
local path = require("@xtx/system/path")
local ffi = require("@xtx/ffi")
local lib = ffi.load(path.join(process.executableDir, "plugin.dll"))
local add = lib:bind("add", {args = {"i32", "i32"}, returns = "i32"})
print(add(10, 20))
```

## Prebuilt targets and signing

Use `luauxtx build --help` to see the host triple. `--target` accepts `host`,
a Rust target triple for Windows, Linux or macOS, or the following aliases.

| Platform | x86-64 | ARM64 | Format |
| --- | --- | --- | --- |
| Windows MSVC | `windows-x64` | `windows-arm64` | PE |
| Linux GNU | `linux-x64` | `linux-arm64` | ELF |
| macOS | `macos-x64` | `macos-arm64` | Thin 64-bit Mach-O |

Build the tools for the desired target once. Place trusted, unmodified
artifacts of the matching version beside the builder in this layout for
cross-target packaging. For example, to build for Linux x86-64 from Windows
use `luauxtx build --target linux-x64 -o dist/greet` with these files.

```text
luauxtx.exe
launchers/
  x86_64-unknown-linux-gnu/
    luauxtx
    luauxtx-shared
    libluauxtx.so
```

Only the selected launcher is required. Shared builds also need its library
unless targeting a registered Windows runtime with `--no-bundle-runtime`.
Missing or incompatible artifacts stop packaging. The builder does not
download launchers or translate native dependencies. Test on the destination
OS, including its CPU, system libraries and graphics requirements.

* Windows resource updates require a Windows host. See the
  [manifest and version settings](installer-apis.md). Apply
  Authenticode signatures after packaging.
* Preserve executable permissions when distributing Unix binaries. Use
  `chmod +x` after transferring from Windows if necessary.
* macOS packaging extends `__LINKEDIT` in a thin launcher and replaces a
  final code signature. A macOS host ad-hoc signs the result with
  `/usr/bin/codesign`. Cross-built Mach-O files require signing on macOS.
  For public distribution sign the finished app and libraries with the
  appropriate identity, allow JIT where applicable and follow notarization
  requirements. Do not strip or rewrite a packaged binary afterward.

## Bundle format v1

All integers below are little-endian. A 128-byte locator in the launcher's
mapped read-only data identifies the appended payload. There is no dependency
on an end-of-file footer, so a signature may follow the payload.

| Byte offset | Size | Meaning |
| --- | --- | --- |
| 0 | 16 | ASCII `XTX_APP_SLOT_01!` |
| 16 | 1 | `S` standalone, `D` shared launcher or `R` library compatibility marker |
| 17 | 39 | NUL-padded target triple |
| 56 | 8 | NUL-padded Luau revision `0.736` |
| 64 | 8 | Absolute payload offset |
| 72 | 8 | Stored payload length |
| 80 | 32 | SHA-256 of stored payload, including codec byte |
| 112 | 16 | ASCII `XTX_END_SLOT_01!` |

Bytes 64 through 111 are zero in unused templates. The launcher bounds
checks the range against file size and verifies the digest. The first payload
byte selects the codec. Codec 0 stores raw files. New `--compress` builds
use codec 2 with a plain index and independently compressed blocks. Codec 1
is the legacy zlib stream covering the entire index and body. Current
runtimes read all three. Deploy an updated shared runtime before shipping
codec 2 apps. Older runtimes reject the new codec during bundle loading.
The decoded content starts with a 32-bit index length, UTF-8 JSON index
and contiguous file data. Stored and expanded bundles are limited to 256 MiB,
the index to 16 MiB and each input import map to 2 MiB.

The index contains `version` (1), `luau`, `target`, `entry`, `profile`, `jit`,
`shared`, `metadata`, `files` and `imports`. File keys are normalized UTF-8
paths sorted in lexical order. Each record has `offset` relative to the data
area, uncompressed `length` and a boolean `module`. For codec 2, the optional
`blocks` array gives strictly increasing end offsets relative to the start
of that stored file. Its last entry gives the exact stored byte count. Each
block is a zlib stream expanding to 256 KiB except for a possibly shorter
last block. Absent blocks mean raw storage. Module bytecode is validated at
startup. Assets remain in their stored representation until requested.
Modules contain Luau bytecode v9 with type encoding v3. `imports` maps project
directories (empty string for root) to alias-to-entrypoint maps. Stable key
ordering and omission of timestamps and absolute build paths make the bundle
reproducible with identical inputs and toolchains. Signing may change the
final executable.

The checksum detects corruption. It does **not** authenticate the publisher.
Verify provenance before running a binary or passing bytecode to the VM.

## Shared runtime ABI v1

The C declarations are in [include/luauxtx.h](../include/luauxtx.h). A host
must load a trusted library and check `luauxtx_abi_version() == 1` before
calling any other symbol. On the main thread, call `luauxtx_init`, then
`luauxtx_load_bundle` with the verified stored payload, then `luauxtx_execute`
with UTF-8 arguments excluding the executable. The library copies the bundle
and borrows arguments during execution. Serialize calls on each handle.

Load and execute return zero on success. On failure read the borrowed
`luauxtx_last_error` string before the next call. Release the handle once with
`luauxtx_shutdown`. Keep the library loaded for the process lifetime.
`process.exit` terminates the host process. The ABI version and the bundle's
Luau version, format, target and mode are independently checked.

The release string is independent of the ABI. An older application can use
a newer runtime with the same ABI, target, bundle format and Luau bytecode
compatibility. Version 1 requires the exact Luau revision and bytecode
header. A breaking change to the host contract requires a new ABI number.
New builds export these additive queries.

| C function | Result |
| --- | --- |
| `luauxtx_runtime_version()` | LuauXTX release string |
| `luauxtx_abi_version()` | C ABI number (1) |
| `luauxtx_bundle_version()` | Bundle format (1) |
| `luauxtx_luau_version()` | Luau revision string (0.736) |
| `luauxtx_bytecode_version()` | Bytecode version (9) |
| `luauxtx_bytecode_type_version()` | Serialized type encoding (3) |

Strings are borrowed for the DLL lifetime. The Windows loader recognizes
original ABI v1 DLLs by their exported v1 target and revision record and
complete original host API. These DLLs validate the bundle during load.
Modern DLLs also expose the read-only compatibility record
`luauxtx_runtime_info_v1` for inspection before code execution.


## Streaming assets and workers

Apps using the [0.4 APIs](desktop.md) need a 0.4-capable runtime. ABI 1
alone does not identify the standard library version. Ship the matching
DLL or check the installed redistributable version in your installer.

```luau
local assets = require("@xtx/assets")
local source = assets.reader("assets/video.mp4")
for bytes in source:chunks() do
    print(#bytes)
end
```

`assets.reader(name, chunkSize?)` adapts indexed range reads to a binary
stream. The default 256 KiB matches the compressed block size. Tiny reads
can repeatedly decode the same block. Each range decodes synchronously on
the calling VM. For verified atomic disk output use the existing
`assets.extract` with `sha256` and optional `onProgress`. A partial
read alone cannot verify an entire asset.

Include worker modules in the application project and resolve them from
the entry script's directory. Workers use the same embedded bundle with
independent module caches. To opt in to local pipes or sockets, launch
the app with `--luauxtx-allow-ipc` before application arguments. FFI
requires a separate `--luauxtx-allow-ffi` flag. Use `--luauxtx-args`
to pass literal application arguments that would otherwise be flags.
