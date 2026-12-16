local api = require("@xtx/system/fs")
assert(api == fs and require("@luauxtx/system/fs") == fs)
-- All current waiters and later await calls see exactly the same values.
local finish
local delayed = Promise.new(function(resolve) finish = resolve end)
local waiting = {}
for i = 1, 8 do
    waiting[i] = Promise.new(function(resolve)
        task.spawn(function() resolve(delayed:await()) end)
    end)
end
task.delay(0.01, function() finish(42, "ready") end)
for _, result in ipairs(Promise.all(waiting):await()) do assert(result == 42) end
local n, label = delayed:await()
assert(n == 42 and label == "ready")
local function fail(callback, code)
    local ok, err = pcall(callback)
    assert(not ok and type(err) == "table", tostring(err))
    assert(type(err.message) == "string" and type(err.operation) == "string")
    assert(tostring(err):find("fs." .. err.operation, 1, true))
    assert(not code or err.code == code, tostring(err) .. " code " .. tostring(err.code))
    return err
end

local missing = fs.stat("missing")
local err = fail(function() missing:await() end, "ENOENT")
assert(err.path == "missing" and err.operation == "stat" and type(err.osCode) == "number")
assert(missing:catch(function(e) assert(e == err) return 42 end):await() == 42)
assert(fail(function() missing:andThen(function() error("unreachable") end):await() end) == err)
assert(fail(function() Promise.all({missing}):await() end) == err)
assert(fail(function() fs.readSync("missing") end, "ENOENT").operation == "readSync")
fail(function() fs.writeSync("missing/file", "x") end, "ENOENT")
fail(function() fs.copy("missing", "new"):await() end, "ENOENT")
assert(fs.checkPath("."):catch(function() error("unexpected rejection") end):await())
assert(not fs.checkPath("missing/new", {allowMissing = true}):await())
fail(function() fs.checkPath("missing/new"):await() end, "ENOENT")
fail(function() fs.realpath("missing"):await() end, "ENOENT")
local link = "tree/deep/alias"
local info = fs.lstat(link):await()
local win = process.getenv("SystemRoot") ~= nil
if win then
    local drive = process.cwd():match("^%a:")
    if drive then assert(fs.checkPath(drive .. "/"):await()) end
    assert(fs.checkPath(fs.realpath("outside"):await()):await())
    assert(fs.checkPath([[tree\deep]]):await())
end
if win then assert(info.isReparsePoint) else assert(info.isSymlink and not info.isReparsePoint) end
assert(fs.stat(link, {followSymlinks = false}):await().isSymlink == info.isSymlink)
assert(fs.stat(link):await().isDirectory)
assert(fs.realpath(link):await() == fs.realpath("outside"):await())
assert(fs.checkPath("tree"):await())
fail(function() fs.checkPath(link):await() end, "EINVAL")
fail(function() fs.checkPath(link .. "/keep"):await() end, "EINVAL")
fail(function() fs.checkPath(link .. "/absent", {allowMissing = true}):await() end, "EINVAL")
fail(function() fs.checkPath("tree", {recursive = true}):await() end, "EINVAL")
assert(fs.checkPath("tree", {recursive = true, rejectSymlinks = false, rejectReparsePoints = false}):await())
local alias = fs.readDir("tree/deep", {metadata = true, followSymlinks = false}):await()[1]
assert(alias.name == "alias" and (alias.isSymlink or alias.isReparsePoint))
assert(fs.readDir("tree/deep", {metadata = true}):await()[1].isDirectory)
fs.rename("outside", "moved-away"):await()
fail(function() fs.checkPath(link, {allowMissing = true}):await() end, "EINVAL")
fail(function() fs.readDir("tree/deep", {metadata = true}):await() end, "ENOENT")
assert(fs.readDir("tree/deep", {metadata = true, followSymlinks = false}):await()[1].name == "alias")
fs.rename("moved-away", "outside"):await()
local linked, reason = pcall(function() fs.symlink(fs.realpath("outside/keep"):await(), "sym"):await() end)
if linked then
    assert(fs.lstat("sym"):await().isSymlink)
    assert(fs.stat("sym"):await().size == 4)
    fail(function() fs.checkPath("sym"):await() end, "EINVAL")
    fs.remove("sym"):await()
else
    assert(win and reason.osCode == 1314, tostring(reason))
    print("File symlink creation requires Windows symlink permission")
end

fs.mkdir("data"):await()
local name = "雪-🌳.txt"
local file = "data/" .. name
fs.write(file, "first", {overwrite = false}):await()
fail(function() fs.write(file, "bad", {overwrite = false}):await() end, "EEXIST")
fail(function() fs.write(file, "bad", {overwrite = false, atomic = true}):await() end, "EEXIST")
assert(fs.read(file):await() == "first")
fs.write(file, "second", {atomic = true}):await()
assert(fs.read(file):await() == "second")
assert(fs.readDir("data"):await()[1] == name)
local list = fs.readDir("data", {metadata = true, followSymlinks = false}):await()
assert(#list == 1 and list[1].name == name and list[1].size == 6)
assert(list[1].isFile and not list[1].isDirectory and not list[1].isSymlink)
for _, key in ipairs({"modifiedAt", "accessedAt", "createdAt"}) do
    assert(list[1][key] == nil or type(list[1][key]) == "number")
end
assert(fs.checkPath("data", {recursive = true}):await())
fail(function() fs.remove("data"):await() end, "ENOTEMPTY")
fail(function() fs.copy("data", "out"):await() end, "EISDIR")
assert(fs.stat(file):await().modifiedAt ~= nil)
fail(function() fs.checkPath(file .. "/other", {allowMissing = true}):await() end, "ENOTDIR")
local data = buffer.fromstring("\0\xff\x80A")
local writing = fs.write("binary", data, {atomic = true, overwrite = false})
buffer.writeu8(data, 0, 1)
writing:await()
fs.write("raw", "\xff\0"):await()
fs.write("old", "replacement"):await()
fail(function() fs.rename("old", file, {overwrite = false}):await() end, "EEXIST")
assert(fs.exists("old") and fs.read(file):await() == "second")
fs.rename("old", file):await()
assert(fs.read(file):await() == "replacement" and not fs.exists("old"))
fs.mkdir("empty"):await()
fail(function() fs.rename("data", "empty", {overwrite = false}):await() end, "EEXIST")
fs.rename("empty", "moved", {overwrite = false}):await()
assert(fs.stat("moved"):await().isDirectory)
fs.remove("moved"):await()

-- Launch all contenders before waiting for any of them.
for _, mode in ipairs({"exclusive", "atomic", "rename"}) do
    fs.mkdir(mode):await()
    local target = mode .. "/winner"
    local jobs = {}
    for i = 1, 16 do
        local payload = tostring(i)
        if mode == "rename" then
            local source = mode .. "/" .. payload
            fs.writeSync(source, payload)
            jobs[i] = fs.rename(source, target, {overwrite = false})
        else
            jobs[i] = fs.write(target, payload, {atomic = mode == "atomic", overwrite = false})
        end
    end
    local winner
    for i, job in ipairs(jobs) do
        local ok, issue = pcall(function() job:await() end)
        if ok then
            assert(not winner)
            winner = i
        else
            assert(issue.code == "EEXIST", tostring(issue))
            if mode == "rename" then assert(fs.exists(mode .. "/" .. i)) end
        end
    end
    assert(winner and fs.read(target):await() == tostring(winner))
    assert(#fs.readDir(mode):await() == (if mode == "rename" then 16 else 1))
end
