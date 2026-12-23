local codec=require("@xtx/compression")
local function reject(callback) assert(not pcall(callback)) end
local function binary(path)
    local parts={}
    local reader=fs.reader(path):await()
    for chunk in reader:chunks() do table.insert(parts,chunk) end
    return table.concat(parts)
end
local bytes=string.rep("\0XYz\255",80000)
fs.writeSync("a.bin",bytes)
for _,format in {"gzip","zstd"} do
    local compressed=codec.compress(fs.reader("a.bin"):await(),format)
    codec.decompress(compressed,format,#bytes):pipeTo(fs.writer(format):await()):await()
    assert(binary(format)==bytes)
    local limited=codec.decompress(codec.compress(fs.reader("a.bin"):await(),format),format,30)
    reject(function() limited:read():await() end)
end
local zip=codec.zip
reject(function() zip.create("bad.zip",{["../evil"]="a.bin"}):await() end)
zip.create("test.zip",{["folder/data"]="a.bin"}):await()
reject(function() zip.extract("test.zip","out",8):await() end)
assert(not fs.exists("out"))
zip.extract("test.zip","out"):await()
assert(binary("out/folder/data")==bytes)
reject(function() zip.extract("test.zip","out"):await() end)
zip.reader("test.zip","folder/data"):pipeTo(fs.writer("result"):await()):await()
assert(binary("result")==bytes)
