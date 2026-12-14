# Lexical paths

Load `@luauxtx/system/path` or `@xtx/system/path`. All functions are synchronous.
They accept both slash styles and return forward slashes. They do not look up
the target, follow symbolic links, or check permissions.

```luau
local path = require("@xtx/system/path")
local file = path.join("", "src", "backup", "scanner.luau")
print(path.relative("src", file))  -- backup/scanner.luau
print(path.absolute(file))        -- relative to the process working directory
```

| Call | Result |
| --- | --- |
| `path.join(...)` | Joins fragments, skips empty strings and normalizes. Zero arguments or all empty strings produce `"."`. Later separators do not discard earlier fragments. |
| `path.normalize(value)` | Collapses repeated separators, removes `.` and cancels ordinary components against `..`. Preserves unresolved leading parents on relative paths. |
| `path.absolute(value)` | Resolves relative paths using the working directory at call time, including after `process.chdir`. An empty string selects that directory. |
| `path.relative(from, to)` | Treats `from` as a directory. Resolves both inputs, removes their common prefix and emits parents followed by the destination suffix. Equal locations give `"."`. |
| `path.parts(value)` | Returns normalized components with the root or drive prefix first. The empty path and `"."` give an empty array. |
| `path.isAbsolute(value)` | Recognizes rooted paths, fully qualified drive paths and UNC shares. A drive prefix without a slash is relative. |
| `path.basename(value)`, `path.dirname(value)` | Return the last name or its parent. A root is its own parent and has no basename. |
| `path.extname(value)` | Returns the final extension including the dot, or an empty string. |

## Roots and comparisons

| Input | Normalized | Parts |
| --- | --- | --- |
| `src/../main.luau` | `main.luau` | `{"main.luau"}` |
| `/../../file` | `/file` | `{"/", "file"}` |
| `C:\\a\..\file` | `C:/file` | `{"C:/", "file"}` |
| `C:dir\file` | `C:dir/file` | `{"C:", "dir", "file"}` |
| `\\host\share\..\x` | `//host/share/x` | `{"//host/share", "x"}` |

When two initial separators introduce a server and share, the pair is one
indivisible UNC root. Three or more initial separators collapse to a single
slash. Parents cannot escape a root. Extended Windows drive and UNC prefixes
are preserved lexically. As elsewhere, dot components are normalized.

Use `C:/` to start at a drive root. `path.join("C:", "dir")` preserves
the drive-relative form `C:dir`. On Windows, `path.absolute("C:dir")`
uses that drive's working directory, querying Rust's `std::path::absolute`
for a different drive. A leading single backslash uses the current volume
on Windows. A forward slash denotes a POSIX root. On other platforms
drive-relative resolution raises an error when no drive context exists.
Fully qualified drive and UNC paths work lexically on every host.

Windows drive and UNC comparisons ignore ASCII letter case. POSIX comparisons
are case-sensitive, including on macOS. Results keep the destination spelling.
Crossing roots, drives or shares raises an error. Use `pcall` when that is
expected.

```luau
local path = require("@luauxtx/system/path")
assert(path.relative("C:/Projects", "C:/Projects/Game/main.luau") == "Game/main.luau")
assert(path.relative("C:/Projects/Game", "C:/Projects/Other") == "../Other")
local ok, reason = pcall(path.relative, "C:/Projects", "D:/Backups")
assert(not ok)
print(reason)
```

Hosts without a process working directory can still use purely lexical
operations and fully qualified paths. Lexical comparisons alone do not
establish filesystem containment. See [the runnable example](../examples/paths.luau).
