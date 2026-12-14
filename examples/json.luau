--!strict
local json = require("@xtx/serde/json")

local config = json.decode([[{"name":"Rixcal","labels":["\u2605",null],"sources":{}}]])
assert(config.labels[2] == json.null and json.isArray(config.labels))
assert(json.object(config.sources))
config.settings = json.emptyObject()
print(json.pretty(config))

local ok, reason = pcall(json.decode, '{"name":"one","name":"two"}', 1024)
assert(not ok)
print(reason)
