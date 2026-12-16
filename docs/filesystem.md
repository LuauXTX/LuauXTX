# Native filesystem

`require("@luauxtx/system/fs")`, `require("@xtx/system/fs")` and the global
`fs` share a module. Operations return Promises except for `exists`,
`readSync` and `writeSync`. Each asynchronous call runs on Tokio's blocking
pool. Pending native Promise waiters wake on settlement without a timer
poll. The native filesystem uses no helper processes.

## Inspect and scan

```luau
local fs = require("@xtx/system/fs")
for _, entry in ipairs(fs.readDir(".", {
    metadata = true, followSymlinks = false,
}):await()) do
    if entry.isFile and not entry.isReparsePoint and not entry.isSymlink then
        print(entry.name, entry.size, entry.modifiedAt)
    end
end
```

- `fs.stat(path, options?)` follows the final link by default.
  `fs.lstat(path)` and `fs.stat(path, {followSymlinks = false})` inspect the
  final entry itself. Both still resolve intermediate directories.
- `fs.readDir(path)` returns an array of immediate entry names in filesystem
  order. With `metadata = true`, each entry includes `name` and all stat
  fields. One Promise covers the entire directory. By default it follows
  final links, so a dangling link can reject the listing. Set
  `followSymlinks = false` to inspect links themselves. Enumeration and
  metadata failures reject the operation instead of returning a partial list.
- `fs.realpath(path)` resolves an existing path through links with Rust's
  `canonicalize`. Windows may return a verbatim path beginning with
  `\\?\`, including `\\?\UNC\` for a share. Keep native separators in
  verbatim paths. [Lexical path operations](paths.md) also work on missing paths.
- `fs.exists(path)` remains a synchronous boolean check. It can return false
  on access errors. Use `stat` or `checkPath` for error details.

| Metadata | Meaning |
| --- | --- |
| `isFile`, `isDirectory` | Regular file or directory status of the inspected object. |
| `isSymlink` | Symbolic link status reported by Rust. |
| `isReparsePoint` | Windows reparse attribute, including junctions and some cloud placeholders. Always false on Unix. Check both flags when skipping links. |
| `size` | Length in bytes. Directory sizes are platform metadata and exclude recursive file totals. |
| `createdAt`, `modifiedAt`, `accessedAt` | Seconds since the Unix epoch, possibly fractional or negative. Unavailable timestamps are nil. Creation time may be absent on Unix. Precision and access-time updates depend on the filesystem. |

Paths are UTF-8 strings. Existing name and canonical path conversions use
replacement characters for OS names that cannot be represented as UTF-8.

## Check components

```luau
local present = fs.checkPath("store/incoming/item", {
    rejectSymlinks = true,
    rejectReparsePoints = true,
    allowMissing = true,
}):await()
print(present)
fs.checkPath("store", {recursive = true}):await()
```

Both rejection flags default to true. `allowMissing` and `recursive` default
to false. Success returns true. The first missing component rejects with
`ENOENT` or returns false when missing components are allowed. An unavailable
Windows drive or share root still raises an error. Access errors, invalid
intermediate directories and errors while scanning descendants always reject.

A forbidden link or reparse point raises `EINVAL`. Disabling the relevant
flags permits inspection of such a leaf or descendant. The walker skips
its target and refuses to descend through a linked intermediate component.
On Windows, a symbolic link can set both flags. Recursive checks inspect the
whole reachable subtree, including immediate children.

Unix checks use descriptor-relative `statat` and `openat` with no-follow
flags. Windows checks walk drive or UNC components with
`FILE_FLAG_OPEN_REPARSE_POINT` and hold ancestor handles without delete
sharing. Windows rejects explicit `..` components before Win32 can normalize
them. On Unix, `..` uses normal directory semantics. Traversal can encounter
permission, open-handle or path-length limits.

**A check is a point-in-time observation.** The handles close before a later
copy, rename or removal. Another process can replace components between
calls. Windows in-place reparse changes and concurrent directory mutations
can also race inspection. Use trusted parents, validate destination-relative
names separately, and reject absolute paths and traversal in application
code. This API provides no sandbox, snapshot, or protection against hard
links and mount crossings.

## Write, rename and copy

```luau
fs.write("new.bin", buffer.fromstring("a\0b"), {
    atomic = true, overwrite = false,
}):await()
fs.rename("new.bin", "published.bin", {overwrite = false}):await()
```

| `fs.write(path, contents, options?)` | Behavior |
| --- | --- |
| Default | Create or truncate. Writes raw bytes from a string or buffer, including embedded nulls. |
| `overwrite = false` | Create exclusively. Readers may observe partial contents if the write fails or is still running. |
| `atomic = true` | Write an exclusive temporary sibling, close it, then rename it into place. Replacing an existing file creates a new file identity and can change permissions or other metadata. |
| Both | Publish the sibling only if the destination is still absent. Losing writers cannot replace the winner. |

The runtime snapshots mutable buffers when called. Atomic writes attempt to
remove staging files after a failure. A crash, disconnect or cleanup failure
can leave a `.luauxtx-*.tmp` sibling. Publication uses the filesystem's rename
semantics and does not guarantee persistence after power loss. Use a trusted,
stable parent directory.

`fs.rename(source, destination, options?)` uses the existing platform rename
by default. With `overwrite = false`, files and directories use Windows
`MoveFileExW` without replacement or cross-volume copy, Linux
`renameat2(RENAME_NOREPLACE)`, or macOS `renameatx_np(RENAME_EXCL)`.
Unsupported kernels or filesystems return an error. There is no check-then-move
fallback. Cross-filesystem renames fail with `EXDEV` when reported by the OS.
Windows retries transient access and sharing errors for up to 1.6 seconds.

`fs.read(path)` and `fs.readSync(path)` read UTF-8 text. `fs.writeSync(path,
contents)` is a blocking create-or-truncate write. For large binary transfers,
`fs.copy(source, destination, recursive?)` copies natively, creates missing
parents, follows source links and can overwrite existing files. Use a private
staging location followed by a no-replace rename for exclusive publication.
`fs.mkdir(path, recursive?)`, `fs.remove(path, recursive?)` and
`fs.symlink(target, path)` keep their existing call signatures. Pass true for
creating parents, copying trees or deleting nonempty directories. Removing
a final link removes the link itself. Windows may require symlink privileges.

## Filesystem errors

```luau
local ok, result = pcall(function()
    return fs.stat("missing"):await()
end)
if not ok then
    print(result.operation, result.path, result.code, result.osCode, result.message)
end
```

I/O errors retain their table identity through rejection, `:catch()` and
`:await()`. `tostring(error)` includes the operation, path and OS message.
For copy and rename, `path` is the source. For symlink creation it is the
new link path. `osCode` is nil when the error has no native number.
Argument type errors can still be ordinary Luau errors.

Codes include `ENOENT`, `EEXIST`, `EACCES`, `EPERM`, `ENOTDIR`, `EISDIR`,
`ENOTEMPTY`, `EXDEV`, `ENOSPC`, `EBUSY`, `EINVAL`, `ELOOP`, `ENOTSUP`
and fallback `EIO`. Different systems can report different errors for
the same operation.

## Benchmark

Run `cargo run --release -- benchmarks/filesystem.luau -- 1000` in a writable
working directory. The benchmark creates an isolated tree of 1 KiB files,
warms the scan, compares names plus per-entry lstat with metadata listings,
times recursive validation and native directory copying, verifies file
counts and total bytes, and removes the fixture.
