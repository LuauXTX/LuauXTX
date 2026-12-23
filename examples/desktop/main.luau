--!strict
local assets = require("@xtx/assets")
local compression = require("@xtx/compression")
local diagnostics = require("@xtx/diagnostics")
local fs = require("@xtx/system/fs")
local modules = require("@xtx/modules")
local monitor = require("@xtx/system/monitor")
local power = require("@xtx/system/power")
local sqlite = require("@xtx/database/sqlite")
local terminal = require("@xtx/cli/terminal")
local thread = require("@xtx/thread")
local xml = require("@xtx/serde/xml")

local function count()
    local source = if assets.isBundled() then assets.reader("lines.txt") else fs.reader("lines.txt"):await()
    local zipped = compression.compress(source, "gzip")
    local chunks = compression.decompress(zipped, "gzip", 1024)
    local pool = thread.pool("./worker", 2)
    local first = pool:run(assert(chunks:read(6):await()))
    local count = 0
    for chunk in chunks:chunks() do
        count += pool:run(chunk):await()
    end
    count += first:await()
    pool:close():await()
    return count
end

local timings, total = diagnostics.measure(count)
local db = sqlite.open():await()
db:execute("CREATE TABLE sample (lines INTEGER)"):await()
db:transaction(function(tx)
    tx:execute("INSERT INTO sample VALUES (?)", {total}):await()
end):await()
local row = db:query("SELECT lines FROM sample"):await()[1]
db:close():await()
local report = xml.encode({name="report", attributes={lines=tostring(row.lines)}, children={}})
local attributes = assert(xml.decode(report).attributes)
assert(attributes.lines == "3")
terminal.write(terminal.style(report, "green") .. "\n")
terminal.flush()
print("Seconds", timings.seconds, "Modules", #modules.loaded(), "CPUs", thread.cores())
if monitor.supported() then print("Displays", #monitor.list()) end
local battery = power.status()
if battery then print("On AC", battery.ac) end
