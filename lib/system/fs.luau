local native = ...
local Promise = require("@luauxtx/async/promise")

local fs = {}
local errorMeta = {
    __tostring = function(err)
        return string.format("fs.%s(%q) failed: %s", err.operation, err.path, err.message)
    end,
}

local function failure(operation, path, code, osCode, message)
    return setmetatable({
        operation = operation, path = path, code = code, osCode = osCode, message = message,
    }, errorMeta)
end

local function async(operation, path, start)
    return Promise.new(function(resolve, reject)
        start(resolve, function(code, osCode, message)
            reject(failure(operation, path, code, osCode, message))
        end)
    end)
end

local function option(options, key, default)
    if options == nil then return default end
    if type(options) ~= "table" then error("expected filesystem options table", 3) end
    local value = options[key]
    if value == nil then return default end
    if type(value) ~= "boolean" then error(key .. " must be boolean", 3) end
    return value
end

function fs.read(path)
    return async("read", path, function(resolve, reject)
        native.fs_read(path, resolve, reject)
    end)
end

function fs.write(path, contents, options)
    return async("write", path, function(resolve, reject)
        native.fs_write(path, contents, option(options, "overwrite", true),
            option(options, "atomic", false), resolve, reject)
    end)
end

function fs.readSync(path)
    local data, code, osCode, message = native.fs_read_sync(path)
    if code then error(failure("readSync", path, code, osCode, message), 0) end
    return data
end

function fs.writeSync(path, contents)
    local code, osCode, message = native.fs_write_sync(path, contents)
    if code then error(failure("writeSync", path, code, osCode, message), 0) end
end

function fs.exists(path)
    return native.fs_exists(path)
end

function fs.mkdir(path, recursive)
    return async("mkdir", path, function(resolve, reject)
        native.fs_mkdir(path, recursive == true, resolve, reject)
    end)
end

function fs.copy(source, destination, recursive)
    return async("copy", source, function(resolve, reject)
        native.fs_copy(source, destination, recursive == true, resolve, reject)
    end)
end

function fs.remove(path, recursive)
    return async("remove", path, function(resolve, reject)
        native.fs_remove(path, recursive == true, resolve, reject)
    end)
end

function fs.rename(source, destination, options)
    return async("rename", source, function(resolve, reject)
        native.fs_rename(source, destination, option(options, "overwrite", true), resolve, reject)
    end)
end

function fs.symlink(target, path)
    return async("symlink", path, function(resolve, reject)
        native.fs_symlink(target, path, resolve, reject)
    end)
end

function fs.readDir(path, options)
    return async("readDir", path, function(resolve, reject)
        native.fs_read_dir(path, option(options, "metadata", false),
            option(options, "followSymlinks", true), resolve, reject)
    end)
end

function fs.stat(path, options)
    return async("stat", path, function(resolve, reject)
        native.fs_stat(path, option(options, "followSymlinks", true), resolve, reject)
    end)
end

function fs.lstat(path)
    return async("lstat", path, function(resolve, reject)
        native.fs_stat(path, false, resolve, reject)
    end)
end

function fs.checkPath(path, options)
    return async("checkPath", path, function(resolve, reject)
        native.fs_check_path(path, option(options, "rejectSymlinks", true),
            option(options, "rejectReparsePoints", true), option(options, "allowMissing", false),
            option(options, "recursive", false), resolve, reject)
    end)
end

function fs.realpath(path)
    return async("realpath", path, function(resolve, reject)
        native.fs_realpath(path, resolve, reject)
    end)
end

function fs.open(path, mode)
    return Promise.run(function()
        local file = native.file_open(path, mode or "r")
        local handle = {}
        for _, name in {"read", "write", "seek", "flush", "truncate", "close"} do
            handle[name] = function(_, ...) return Promise.run(file[name], file, ...) end
        end
        return handle
    end)
end

function fs.map(path)
    return Promise.run(native.file_map, path)
end

function fs.watch(path, options)
    local handle = native.file_watch(path, option(options, "recursive", false))
    local watcher = {}
    function watcher:close() handle:close() end
    watcher.cancel = watcher.close
    function watcher:next() return Promise.cancellable(handle.next, handle) end
    function watcher:onChange(callback)
        assert(not self.done and type(callback) == "function", "expected one watcher callback")
        self.done = Promise.run(function()
            while true do
                local event = handle:next()
                if not event then return end
                callback(event)
            end
        end)
        self.done:catch(function() self:close() end)
        return self.done
    end
    return watcher
end

function fs.reader(path, chunkSize)
    local stream = require("@xtx/stream")
    return fs.open(path):andThen(function(file) return stream.reader(file, chunkSize) end)
end
function fs.writer(path, mode)
    local stream = require("@xtx/stream")
    return fs.open(path, mode or "wx"):andThen(stream.writer)
end

return fs
