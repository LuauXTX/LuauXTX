# Desktop, CLI and worker APIs in LuauXTX 0.4

These APIs run in the native host. Use either `@luauxtx/` or `@xtx/` in imports.
Run the [examples](../examples/desktop) with the 0.4 CLI from that directory.

```sh
luauxtx main.luau
luauxtx interactive.luau
luauxtx watch.luau
luauxtx --allow-ipc ipc.luau
luauxtx --allow-ffi layout.luau
luauxtx build main.luau --include lines.txt --compress --standalone -o demo.exe
luauxtx build main.luau --include lines.txt --compress --shared -o shared.exe
```

`main.luau` counts lines using a worker pool, compression, SQLite and XML.
The compiled examples read the bundled text even outside the project.
Pass a trusted URL to `download.luau` for a streaming byte count.
Run `desktop.luau copy` only to **replace** the clipboard, or
`desktop.luau notify` to send a test notification.

## Async operations

Use `:await()` on a Promise to get its result. Wrap the call and await in
`pcall` to catch both argument errors and asynchronous failures.
`Promise.run(fn, ...)` schedules a yielding callback on this VM.
`Promise.cancellable(fn, ...)` lets a caller interrupt an outstanding wait.
`promise:cancel()` returns true when it requests cancellation. Await the
rejection before reusing an exclusive resource. Ordinary promises and settled
operations return false. Cancellation cannot preempt synchronous Luau code,
reverse writes, or automatically cancel independent promises started by a
callback. Explicitly close resources you own, including on errors.

## Files and live reload

`@xtx/system/fs` retains the original convenience functions.

| Call | Result |
| --- | --- |
| `fs.open(path, mode?):await()` | A file handle. Use `r` (default), `r+` for read/write, `a` to append, `wx` to create exclusively, or `w` / `w+` to create or truncate. |
| `file:read(n?):await()` | Up to n binary bytes or nil at EOF. |
| `file:write(bytes):await()` | Byte count after writing a binary string or buffer at the current position. |
| `file:seek(offset, origin?):await()` | New zero-based position relative to `start` (default), `current` or `end`. |
| `file:truncate(size):await()` | Set the file length in bytes. |
| `file:flush():await()`, `file:close():await()` | Sync file data to storage, or flush pending writes and release the handle. |
| `fs.reader(path, chunkSize?):await()`, `fs.writer(path, mode?):await()` | Owning streams. Writer defaults to `wx`. Pass `a` or `w` explicitly to append or replace. |
| `fs.map(path):await()` | Read-only mapping. Use synchronous `:size()`, `:read(offset, length)` and `:close()`. |

Each file serializes access. Await sequential operations to control ordering.
Mapping copies a regular file into private temporary storage on a blocking
thread and maps that copy. This costs disk space and one copy but prevents
later truncation of the source from invalidating mapped pages. Avoid concurrent
writes during capture. Bounds, integer offsets and closed state are checked.

`fs.watch(path, {recursive=true})` starts immediately. The default is
nonrecursive. Choose `watcher:next():await()` (nil on close) or register a
single `watcher:onChange(callback)`. The latter returns a Promise for the
loop. Call `:close()` or `:cancel()` to stop it. Cancelling one pending
`:next()` leaves the watcher open. Event fields include `kind` (create,
modify, delete, rename or rescan), `paths`, optional `path` and optional
`oldPath`. The OS can split renames, coalesce events or issue duplicates.
Debounce editor saves and rescan on loss. Queue overflow disconnects the
watcher after 1,024 pending events. Recreate it after handling the error.

```luau
local modules = require("@xtx/modules")
local view = require("./view")
local id = modules.resolve("./view")
-- Call this after a debounced save, keeping the window and state outside view.
local function refresh()
    local ok, nextView = pcall(modules.reload, id, true)
    if ok then view = nextView else print(nextView) end
end
```

`modules.resolve(spec)` uses the entry script's directory and returns the
canonical identity. Pass that ID to `isLoaded`, `dependencies` and
`dependents`. `loaded()` lists cached modules. Edges track successful
requires made by file modules, including their later callbacks. Built-in
aliases share an identity. The entry script itself is outside the cache.
`invalidate(spec, recursive?)` evicts entries and returns the count.
`reload(spec, recursive?)` returns the new export. Set recursive to true
to include transitive **dependents**. Unaffected modules keep their identity.
Use a separate state module and replace application references after success.
A failed reload restores cache entries and dependency edges. It cannot undo
mutations, open windows, timers or other side effects. Avoid them at module
scope. Built-ins are immutable through this API. Bundles reload embedded
bytecode. Use source mode to pick up editor changes.

## Terminal

`@xtx/cli/input` provides `isTTY()`, `readLine(prompt?)`,
`readPassword(prompt?)`, `readAll()` and `readKey()`. All reads return
cancellable promises. Only one input operation can own stdin across VMs,
including the older synchronous process reader. Line reads strip line endings
and return nil at EOF. Redirected readAll preserves bytes. Key reads require
a terminal and return `{name, text?, ctrl, alt, shift}`. Ctrl+C interrupts
the read. Ctrl+D or Ctrl+Z ends interactive text input. The raw mode guard
restores the prior mode on completion, interruption or cancellation. Password
reads suppress echo. Prompts go to stderr only for interactive input.

`@xtx/cli/terminal` exports `write(text)`, `writeError(text)`, `flush()`,
`isTTY()` (stdout), `capabilities()` with stdin/stdout/stderr/color flags and
`size()` returning columns and rows when available. Use zero-based
`moveTo(x,y)`, `clear()`, `clearLine()` and `setCursorVisible(visible)`.
Controls return false when redirected. `style(text, style)` accepts bold,
dim, italic, underline or a basic ANSI color. It respects redirection,
NO_COLOR and TERM=dumb. `onResize(function(width,height) ... end)`
returns a cancellable polling loop. Changes are sampled every 150 ms.

## Streams, subprocesses and HTTP

`@xtx/stream` uses pull-based binary streams. Default reads are 64 KiB.
Request 1 byte through 16 MiB. A transform can change output length.
A readable's `:read(n?):await()` returns a string or nil at EOF.
`for bytes in reader:chunks() do ... end` yields while waiting for each
chunk. Cancel or close the stream if breaking early. `:onData(callback)`
returns the Promise for consuming the stream. A writable's
`:write(stringOrBuffer):await()` resolves with the input byte count.
Await each operation before starting another on the same endpoint.

- `stream.readable(pull, close?, chunkSize?)` calls pull with the requested
  size. Return binary data or nil at EOF.
- `stream.writable(push, close?)` calls push with each byte string.
- `stream.reader(handle, chunkSize?)` and `stream.writer(handle)` adapt
  read/close and write/close handles.
- `stream.transform(source, convert, finish?)` converts each chunk. Return
  nil to skip one. Finish may supply one final chunk. Stream callbacks may
  yield or return promises.
- `source:pipeTo(target):await()` waits for each write before pulling more,
  closes both ends at EOF and cancels them on failure. Cancel the pipe
  Promise to stop both ends. Standalone endpoints also provide
  `:close():await()` and `:cancel():await()`. A failed or cancelled write
  may already have transferred some bytes.

Use `process.start(executable, args?, options?)` for an interactive child.
The original `process.spawn` contract remains unchanged. Arguments are
passed separately to the OS. Options include `cwd`, `env` (a string map),
`clearEnv` and `timeoutMs`. Hold the child object while using its `pid`,
`stdin`, `stdout` and `stderr`. Drain both outputs concurrently to prevent
pipe deadlocks. Close stdin to send EOF. `:wait():await()` and
`:onExit(callback)` observe the same exit record with `code` (-1 when
unavailable), `timedOut` and `terminated`. `:terminate()` and `:cancel()`
request termination of the direct child and return a wait Promise.

`@xtx/net/http/client` and global `http` offer `fetch(url, options?)`
for a buffered response with `body` and `:text()`, or `stream(url, options?)`
for a readable `stream`. Both return promises and include `status`, `ok`
and optional `contentLength`. HTTP errors such as 404 still have responses.
TLS verification remains enabled.

```luau
local response = http.stream(url, {
    method = "POST", body = fs.reader("input.bin"):await(),
    headers = {["Content-Type"]="application/octet-stream"},
    connectTimeoutMs = 5000, timeoutMs = 60000, maxBytes = 8388608,
    onDownload = function(bytes, total) print(bytes, total) end,
}):await()
response.stream:pipeTo(fs.writer("reply.bin"):await()):await()
```

Bodies may also be a string or buffer. Framing is automatic. `chunkSize`
controls reads. `maxBytes` defaults to 64 MiB for both APIs, including
responses without Content-Length. Enforcement happens during reception.
`onUpload(bytes,total?)` measures bytes submitted to the HTTP client,
which can precede network delivery. Totals may be unknown. Cancel the
pending request promise or cancel the returned stream after headers arrive.


## Workers and pools

`@xtx/thread` runs each worker on an OS thread with a separate VM, scheduler,
module cache and inherited native compilation mode, bundle and FFI/IPC grants.
`cores()` reports available parallelism, which can be capped by the OS.
`isWorker()` and `cancelled()` report the current context. Keep graphics,
process exit and working directory changes on the main thread. Scripts are
trusted and share the host process and its OS privileges.

```luau
-- worker.luau
return function(job) return {value = job.n * 2} end
```

```luau
local thread = require("@xtx/thread")
local w = thread.spawn("./worker")
w:send({n=21})
print(w:receive():await().value)
w:close()
w:join():await()
```

Resolve paths relative to the entry script, including bundled worker files.
Returning a function runs a request loop with one non-nil reply per message.
Alternatively, a script can call `thread.receive():await()` and
`thread.send(value)` directly. Receives return nil on clean EOF. Keep the
worker object alive. `:close()` closes its input, `:cancel()` interrupts it
and `:join():await()` reports completion or rejects on error or cancellation.
Shutdown requests cancellation and joins remaining worker threads. A blocking
native call must return before cancellation can finish.

Messages copy booleans, numbers, byte strings, buffers and plain tables keyed
by numbers, booleans or strings. Shared references become independent copies.
Functions, pointers, metatables and cycles are rejected. Each channel allows
32 queued messages. Sending fails when full. The per-message budget is 16 MiB
including a charge per value, with depth below 64.

`thread.pool(path, count?)` defaults to the smaller of cores and 32, with
1–256 workers allowed. Use a returning handler. `pool:run(job)` snapshots
the job and returns a Promise for one reply. Jobs run sequentially per worker,
distributed round-robin. Limit queued submissions in the application.
`pool:close():await()` drains and joins. `pool:cancel()` interrupts the pool.
A failed worker exits. Recreate the pool to replace it.

## Local IPC

Enable `@xtx/ipc` explicitly with `--allow-ipc` before the source script or
`--luauxtx-allow-ipc` before packaged arguments. Names contain 1–64 ASCII
letters, digits, underscores or hyphens. Windows uses local-only named pipes
with an owner ACL. Unix uses domain sockets under a checked private directory
in /tmp for the effective user. Neither mechanism authenticates application
identity. Use unpredictable names and validate input. A crashed Unix server
can leave a stale socket which this API refuses to replace automatically.

`ipc.listen(name)` returns a server. Use `:accept():await()` or
`:onConnection(callback)` for a sequential accept loop.
`ipc.connect(name):await()` returns a client. `server:close():await()`
stops accepts. Close established connections separately.

Use `connection:send(value):await()` and `:receive():await()` for binary
strings, buffers or JSON-compatible messages. The little-endian 32-bit
length includes a one-byte s, b or j tag. The maximum frame is 16 MiB.
Receive returns nil at clean EOF. Truncated frames reject. Alternatively,
use the raw `reader` and `writer` streams exclusively on both sides.
`:onClose(callback)` observes explicit closure or EOF detected by a framed
receive. `:close()` and `:cancel()` stop the connection asynchronously.

## Desktop integration

- `@xtx/system/clipboard` shares the graphics clipboard. Explicit
  `readText()`, `readImage()` and `readFiles()` return nil when content
  is absent. `writeText(text)`, `writeImage({width, height, data})` and
  `writeFiles(paths)` replace content. Use UTF-8 text, a width × height × 4
  RGBA byte buffer, or a nonempty array of absolute paths. Availability
  depends on the desktop session and clipboard backend. Handle errors with
  pcall. X11 may require the owner process to stay alive.
- `@xtx/system/notify` provides `show(title, description?, icon?):await()`.
  OS policy determines actual display and icon handling.
- `@xtx/system/monitor` provides `list()` with name, primary, x, y and,
  when reported, width, height, refreshRate (Hz), dpi and scale. Windows
  effective DPI and coordinates depend on process DPI awareness.
- `@xtx/system/power` provides `status()` with optional ac, hasBattery,
  charging, percent and secondsRemaining fields. Missing data stays nil.

Monitor, notification and power backends currently target Windows. Check
`supported()` before use. Elsewhere power returns nil and the other two
operations report unsupported. Windows x64 is the tested platform for 0.4.
Unix-specific paths require separate platform validation. Desktop features
are unavailable in the browser host.

## Compression and archives

```luau
local codec = require("@xtx/compression")
local packed = codec.compress(fs.reader("input.bin"):await(), "zstd")
packed:pipeTo(fs.writer("out.zst"):await()):await()
codec.zip.create("out.zip", {["docs/data.bin"]="input.bin"}):await()
codec.zip.extract("out.zip", "fresh-directory", 32*1024*1024):await()
```

`compress(source, format)` and `decompress(source, format, maxBytes?)`
return incremental readables for gzip and zstd. Consume or cancel them.
`zip.create(archive, entries)` streams regular source files into a new
archive. Map each entry name to a source path. `zip.reader(archive, name,
maxBytes?)` streams one entry. `zip.extract(archive, dest, maxBytes?)`
stages a new directory beside the destination and refuses replacement.
Use a trusted parent directory. Entry names use forward slashes. Unsafe
paths, links, special files and more than 10,000 entries are rejected on
extraction. The decompressed output limit defaults to 64 MiB per stream or
per whole extraction. Choose a smaller limit for untrusted input. This limit
does not bound CPU time, archive index memory or compressed input size.

## XML and SQLite

`@xtx/serde/xml` provides synchronous `decode(document)` and `encode(node)`.
Nodes have `name`, string-valued `attributes` and ordered `children` of
text and elements. Attribute order, comments, processing instructions and
CDATA boundaries are not preserved. Use UTF-8 XML 1.0. DTDs, external
entities and custom entities are disabled. The codec limits documents to
16 MiB, nesting to 64 levels and parser events to under 200,000.

```luau
local sqlite = require("@xtx/database/sqlite")
local db = sqlite.open():await()
db:execute("CREATE TABLE entries(name TEXT, payload BLOB)"):await()
db:transaction(function(tx)
    local insert = tx:prepare("INSERT INTO entries VALUES (?, ?)"):await()
    insert:execute({"example", buffer.fromstring("a\0b")}):await()
    insert:close():await()
end):await()
local cursor = db:rows("SELECT name FROM entries WHERE name = ?", {"example"})
local row = cursor:next():await()
if row then print(row.name) end
cursor:close():await()
db:close():await()
```

`sqlite.open(path?)` defaults to an in-memory database. Disk access and
queries run on blocking tasks. Each connection belongs to one VM and admits
one active operation or cursor. Use separate connections for independent
work. Await each command. Use only the supplied session inside a transaction.
Returning normally commits. A thrown error or rejected returned Promise
rolls back. Avoid manual transaction control inside the callback.

`execute(sql, params?)` resolves to the changed row count.
`query(sql, params?)` buffers all rows. Prefer `rows(sql, params?)` for
large results. The cursor closes at EOF, which returns nil. Explicitly
close on early exit. Use unique output column names. Prepared statements
use the connection's statement cache, expose the same operations with only
params, and have `:close():await()` to invalidate the wrapper and flush
the cache. Close the connection when done.

Parameters are dense positional arrays. Use `sqlite.null` for SQL NULL,
buffers for BLOBs, strings for text and booleans for 0/1. Integer results
outside the exact Luau numeric range use decimal strings. Bind large integer
inputs as decimal strings with an appropriate SQL cast.

## Diagnostics, assets and FFI

`@xtx/diagnostics` exposes `stats()` with elapsed seconds since VM setup,
`vmBytes` (Luau heap only), `gcRunning`, process-wide live `workers`,
`loadedModules`, and `pendingPromises` in the current VM. Pending promises
include chains and exclude unwrapped native tasks. `processCpuSeconds` is
cumulative kernel and user CPU time on Windows, otherwise nil. This API
does not sample stacks. `measure(fn, ...)` returns a table with seconds,
optional processCpuSeconds and vmDelta followed by the callback's results.
`collect()` forces VM garbage collection and returns before/after heap bytes.

Use [assets.reader](packaging.md#streaming-assets-and-workers) for embedded
resources, and [FFI layout and pointer fields](ffi.md#layout-and-pointer-fields)
for binding packages. Native calls still require explicit FFI permission.
