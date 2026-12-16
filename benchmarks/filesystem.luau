-- From the repository root: luauxtx benchmarks/filesystem.luau -- 1000
local fs = require("@xtx/system/fs")
local path = require("@xtx/system/path")
local uuid = require("@xtx/crypto/uuid")
local n = tonumber((...)) or 1000
assert(n > 0 and n % 1 == 0, "pass a positive file count")
local root = path.join(process.cwd(), ".xtx-bench-" .. uuid.v4())
local source = path.join(root, "source")
local copy = path.join(root, "copy")
local payload = string.rep("0123456789abcdef", 64)
local function scan(dir, metadata)
    local count, bytes = 0, 0
    local entries = fs.readDir(dir, {metadata = metadata, followSymlinks = false}):await()
    for _, entry in ipairs(entries) do
        local filename = path.join(dir, if metadata then entry.name else entry)
        local info = if metadata then entry else fs.lstat(filename):await()
        assert(not info.isSymlink and not info.isReparsePoint)
        if info.isDirectory then
            local files, size = scan(filename, metadata)
            count += files
            bytes += size
        else
            count += 1
            bytes += info.size
        end
    end
    return count, bytes
end
local function verify(dir, metadata)
    local count, bytes = scan(dir, metadata)
    assert(count == n and bytes == n * #payload)
end
local function measure(label, work)
    local start = os.clock()
    work()
    local elapsed = os.clock() - start
    print(string.format("%-25s %9.2f ms   %10.0f files/s", label, elapsed * 1000, n / elapsed))
end

fs.mkdir(root, false):await()
local ok, issue = pcall(function()
    fs.mkdir(source, false):await()
    for i = 1, n do
        local dir = path.join(source, tostring(math.floor((i - 1) / 100)))
        if (i - 1) % 100 == 0 then fs.mkdir(dir, false):await() end
        fs.writeSync(path.join(dir, tostring(i)), payload)
    end
    print(string.format("%d files of %d bytes, up to 100 per folder", n, #payload))
    verify(source, true) -- warm the cache
    measure("readDir + lstat", function() verify(source, false) end)
    measure("readDir with metadata", function() verify(source, true) end)
    measure("recursive checkPath", function() assert(fs.checkPath(source, {recursive = true}):await()) end)
    measure("recursive copy", function() fs.copy(source, copy, true):await() end)
    verify(copy, true)
end)
assert(path.dirname(root) == path.normalize(process.cwd()) and fs.checkPath(root, {recursive = true}):await())
fs.remove(root, true):await()
if not ok then error(issue) end
