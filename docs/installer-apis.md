# Windows installer APIs in LuauXTX 0.2

These APIs run in the native CLI, standalone programs and the matching shared
runtime. They use Windows APIs directly. They require neither scripts launched
through a shell nor FFI permission. Normal account permissions and Windows
access control still apply. LuauXTX runs trusted scripts. Review dependencies
before granting administrator rights.

## Windows registry

```luau
local registry = require("@xtx/system/registry")
local key = registry.create("HKCU", "Software/Example/Settings", {view = 64})
key:set("Version", "1.0.0")
key:set("Enabled", 1, "dword")
key:set("Formats", {"zip", "directory"}, "multiString")
local value, kind = key:get("Version")
print(value, kind)
for _, name in key:values() do print(name) end
key:deleteValue("Version")
key:close()
```

`registry.open(hive, path, options?)` opens an existing key. Use
`registry.create` to create any missing parents and open the resulting key.
Hives accept HKCU, HKLM, HKCR, HKU, HKCC or their full names. Use either
slash direction between components. The root alone, empty components, dot
components and embedded NULs are invalid. The optional `view` is the number
32 or 64. Omitting it uses the process view. Handles request read and value-write
access by default. Use `{readOnly = true}` to query a protected key.

`key:get(name)` returns the value and its kind. `key:set(name, value, kind?)`
infers the usual kind or accepts one explicitly. Use an empty name for the
default value. `key:keys()` and `key:values()` enumerate immediate subkey and
value names in registry order. Call `key:close()` when done. Closing twice is
safe. Garbage collection also closes the native handle.

| Kind | Input and result |
| --- | --- |
| `string` | UTF-8 string (default for strings), stored as UTF-16. Existing expandable strings are read literally. |
| `dword` | Unsigned 32-bit integer (default for numbers). |
| `qword` | Unsigned 64-bit integer. Use decimal strings above 9007199254740991. Reads above this limit return decimal strings. |
| `binary` | Binary string or buffer (default for buffers). Reads return binary strings. |
| `multiString` | Dense array of nonempty strings (default for tables). An empty array is allowed. |

`registry.deleteKey(hive, path, options?)` refuses a key with subkeys unless
`recursive = true` is explicitly provided. Deleting a leaf also deletes its
values. Close outstanding handles before deleting. Use the same `view` as
when creating the key.

Registry operations are synchronous. Catch errors with `pcall`. Errors expose
`operation`, `path`, `code`, `osCode` when available, and `message`. Common
codes include `ENOENT` for a missing key or value, `EACCES` for insufficient
access, `EBADF` for a closed key and `EINVAL` for invalid data.

## Process and system

```luau
local system = require("@luauxtx/system/os")
local process = require("@luauxtx/process")
print(system.platform(), system.arch())
if system.platform() == "windows" then
    print(system.version(), system.knownFolder("LocalAppData"))
    print(process.isElevated())
end
```

`platform()` reports the host OS. `arch()` describes the running binary
(`x64`, `x86`, `arm64` or the Rust architecture name). `version()` reports the
Windows major, minor and build numbers. `knownFolder(name)` asks the Windows
shell for the configured path without creating a directory. Supported names
include `ProgramFiles`, `ProgramFilesX86`, `ProgramData`, `LocalAppData`,
`RoamingAppData`, `StartMenu`, `CommonStartMenu`, `Programs`, `CommonPrograms`,
`Desktop`, `PublicDesktop`, `Documents`, `Downloads`, `Profile`, `Windows` and
`System`. The module retains ordinary Luau `os` functions.

Use elevation only for an explicit user action that needs administrator
rights. For example, a packaged app could request a separate machine-wide
step after its user clicks an install button.

```luau
local function requestMachineStep()
    if process.isElevated() then return end
    return process.elevate({
        executable = process.executable,
        args = {"--machine-step"},
        wait = true,
    }):andThen(function(child)
        print(child.pid, child.code)
    end):catch(function(e)
        if e.code ~= "ECANCELED" then print(e.message) end
    end)
end
```

`process.elevate` accepts an absolute path to a real `.exe` and an optional
array of argument strings. It uses the Windows shell `runas` verb. Windows
controls consent and credential prompts. The Promise resolves with `pid` and,
when `wait = true`, the exit `code`. By default it resolves after launch.
Declining consent rejects with `ECANCELED` (Windows error 1223). Launch and
wait errors also reject. A nonzero child exit code is a completed launch.
The child receives only the supplied arguments. FFI permission is never
automatically forwarded. In script mode `process.executable` is the CLI, so
include the script path explicitly when relaunching a script.

On other native platforms, registry and elevation operations report
unsupported functionality. The Windows-specific OS methods and token query
raise descriptive errors. Asset access and platform and architecture queries
remain available.

## Assets and extraction

Generate the example assets with `luauxtx build-runtime --output runtime`
in the project root before building the standalone application.

```toml
[build]
entrypoint = "src/main.luau"
include = ["runtime/luauxtx.dll", "runtime/runtime.json"]
```

```luau
local assets = require("@luauxtx/assets")
local json = require("@xtx/serde/json")
local path = require("@xtx/system/path")
local system = require("@xtx/system/os")
if not assets.isBundled() then
    print("Development mode")
    return
end
local metadata = json.decode(assets.read("runtime/runtime.json"))
local info = assets.stat("runtime/luauxtx.dll")
assert(info.size == metadata.size)
assert(metadata.platform == system.platform() and metadata.architecture == system.arch())
assert(metadata.abiVersion == 1 and metadata.filename == "luauxtx.dll")
assert(type(metadata.sha256) == "string" and #metadata.sha256 == 64)
local output = path.join(system.knownFolder("LocalAppData"), "Example")
fs.mkdir(output, true):await()
assets.extract("runtime/luauxtx.dll", path.join(output, "luauxtx.dll"), {
    sha256 = metadata.sha256,
    onProgress = function(written, total)
        local percent = if total == 0 then 100 else written / total * 100
        print(string.format("%.1f%%", percent))
    end,
}):await()
```

The same functions are available through `@xtx/assets`, `@luauxtx/assets`
and a packaged application's `process.bundle`. Use exact project-relative
asset names with forward slashes. Script modules are excluded.

| Function | Result |
| --- | --- |
| `isBundled()` | True in standalone and shared applications, including bundles without assets. False when running a script. |
| `exists(path)`, `list()` | Check membership or return sorted names. Script mode has an empty inventory. |
| `stat(path)` | Index metadata with `path`, logical byte count `size`, stored byte count `storedSize` and boolean `compressed`. |
| `size(path)` | Logical size in bytes without creating a metadata table. |
| `read(path)` | Entire uncompressed asset as a binary Luau string. |
| `readRange(path, offset, length)` | Exactly `length` bytes starting at zero-based `offset`. Both must be finite nonnegative integers. A zero-length read at EOF is valid. |
| `hash(path, algorithm)` | Lowercase hexadecimal digest of the uncompressed bytes. Use `"sha224"`, `"sha256"`, `"sha384"` or `"sha512"`. |
| `extract(path, outputPath, options?)` | Promise that resolves after a successful atomic rename and progress delivery. |

The queries are synchronous. Missing assets raise `ENOENT`. Invalid ranges
and algorithms raise `EINVAL`. For example, inspect a Windows executable
header with `assets.readRange("runtime/luauxtx.dll", 0, 2) == "MZ"`.
Use `assets.hash("runtime/luauxtx.dll", "sha256")` for a separate checksum.
For UI applications prefer supplying `sha256` during extraction to keep
the checksum work off the VM thread.

The launcher reads and checksums the stored payload at startup. Metadata
queries use only the index. Raw ranges borrow the requested bytes before
creating the result string. New compressed builds inflate only intersecting
256 KiB blocks. Repeated reads can decode the same block again. Empty files
use zero stored bytes. Legacy whole-stream zlib bundles are decompressed at
startup and report `compressed = true` and `storedSize = nil`, since their
individual compressed sizes cannot be recovered.

Extraction streams chunks through a filesystem worker. The optional
`onProgress(bytesWritten, totalBytes)` observer runs on the Luau executor.
Intermediate updates can be coalesced. The final pair is delivered after
publication, including `(0, 0)` for an empty asset. The Promise waits for
the callback to finish. Keep it short and avoid awaiting the same Promise.
An observer error is logged and stops further notifications. It does not
cancel the transfer. Handle extraction failures through the Promise.

Supply the complete destination filename with an existing parent. Both absolute
and working-directory-relative paths are supported. Parent traversal, symbolic
links and Windows reparse points are refused. Use a trusted directory. As with
[filesystem checks](filesystem.md), a concurrent attacker changing ancestors
between checks and a write is outside this protection. Bytes are written to
a unique temporary sibling and renamed atomically. Existing files reject with
`EEXIST` unless `overwrite = true`. Optional `sha256` checks 64 hexadecimal
digits while streaming to the temporary file, before publication. A mismatch rejects with `EINVAL` and leaves the target
intact. The Promise rejects with a structured error like the filesystem API.
A digest shipped with an executable cannot authenticate its publisher.

## PE resources and installed runtimes

```powershell
luauxtx build src/main.luau --subsystem windows -o installer.exe
```

```toml
[build.windows]
subsystem = "windows"
executionLevel = "asInvoker"
icon = "assets/installer.ico"
productName = "LuauXTX Runtime"
companyName = "LuauXTX"
fileVersion = "1.0.0"
productVersion = "1.0.0"
description = "LuauXTX Runtime Installer"
```

The default subsystem is `console`. `windows` selects a graphical executable
without an automatic console. Both launchers support the same PE resources.
CLI `--subsystem`, `--execution-level` and `--icon` override manifest settings.
Windows builds use an `asInvoker` manifest by default. Choose `highestAvailable`
or `requireAdministrator` explicitly to request elevation at startup. The
[Windows manifest reference](https://learn.microsoft.com/en-us/windows/win32/sbscs/application-manifests)
describes the account-dependent behavior. Versions take one to four decimal
components in 0–65535. Missing components are padded with zero in the fixed
version record. Apply any code signature after building. Resource updates
require a Windows build host.

For a shared Windows application use `--shared --no-bundle-runtime` to omit
the adjacent DLL. The original `--installed-runtime` alias and the manifest
pair `mode = "shared"`, `installed_runtime = true` still work.

See [Windows runtime discovery](packaging.md#windows-runtime-discovery)
for the 64-bit HKCU and HKLM registry layout, the four registration values
and elevated launch restrictions. [Building a redistributable](packaging.md#building-a-redistributable)
covers `build-runtime`, known folders, checksum verification and embedding
the runtime assets in a standalone installer.

## Inspect a runtime DLL on Windows

`local info = process.inspectRuntime(path):await()` reads a regular file on a worker thread without loading or executing it. It returns the byte count `size`, lowercase `sha256`, and the shared launcher's compatibility verdict `compatible`. The `isPE` flag distinguishes a parseable Windows image from invalid data. A compatible DLL includes `abiVersion` and can include a release `version`. Malformed and incompatible images include a diagnostic `reason`. Missing, inaccessible or unsafe paths reject the promise. Compare the digest against a trusted release manifest before installation. Compatibility alone does not authenticate a publisher.
