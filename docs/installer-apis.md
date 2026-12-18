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

```toml
[build]
entrypoint = "src/main.luau"
include = ["runtime/luauxtx.dll", "runtime/sha256.txt"]
```

```luau
local assets = require("@luauxtx/assets")
local path = require("@xtx/system/path")
local system = require("@xtx/system/os")
local output = path.join(system.knownFolder("LocalAppData"), "Example")
fs.mkdir(output, true):await()
local digest = assets.read("runtime/sha256.txt"):match("^%x+")
assert(digest and #digest == 64)
assets.extract("runtime/luauxtx.dll", path.join(output, "luauxtx.dll"), {
    sha256 = digest,
}):await()
```

`exists`, `list`, `read` and `extract` are available on both the assets module
and `process.bundle`. The latter exists only in packaged apps. In script mode
the module has an empty inventory. Use exact project-relative asset names,
with forward slashes. Modules are never assets. `read` returns a binary string.
`extract` passes a borrowed slice of the in-memory bundle to the filesystem
worker. Compressed bundles are decoded once at launch. No Luau copy of a large
asset or extraction of unrelated files is needed.

Supply the complete destination filename with an existing parent. Both absolute
and working-directory-relative paths are supported. Parent traversal, symbolic
links and Windows reparse points are refused. Use a trusted directory. As with
[filesystem checks](filesystem.md), a concurrent attacker changing ancestors
between checks and a write is outside this protection. Bytes are written to
a unique temporary sibling and renamed atomically. Existing files reject with
`EEXIST` unless `overwrite = true`. Optional `sha256` checks 64 hexadecimal
digits before writing. A mismatch rejects with `EINVAL` and leaves the target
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

By default `--shared` still stages a library next to the app. To distribute
only the launcher with a separately installed DLL, use
`--shared --installed-runtime` or set `mode = "shared"` and
`installed_runtime = true` under `[build]`. Use a fresh output directory.
The option leaves any pre-existing local DLL in place.

Windows launchers try the following locations in order.

1. `luauxtx.dll` in the executable's own directory.
2. `HKCU\Software\LuauXTX\Runtime\v1\x64` in the 64-bit view, only for a
   confirmed unelevated process.
3. `HKLM\Software\LuauXTX\Runtime\v1\x64` in the 64-bit view.

Use `arm64` or `x86` in place of `x64` for those binaries. The `v1` segment
identifies the C ABI, independently of the runtime release. Each key holds
`InstallPath` as a string containing the absolute local directory, for
example `C:\Program Files\LuauXTX\Runtime\v1`. The launcher appends
`luauxtx.dll`, checks the PE machine type and registered runtime marker,
and checks the ABI export before using the runtime. It restricts dependency
lookup to the DLL directory and System32 using
[LoadLibraryExW](https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-loadlibraryexw).
Failing candidates are reported if none works. Keep the executable directory,
machine registry key and machine runtime directory protected from untrusted
writes, especially when elevating. Compatibility markers are not signatures.
