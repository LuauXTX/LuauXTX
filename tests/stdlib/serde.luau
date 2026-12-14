local json = require("@luauxtx/serde/json")
assert(json == require("@xtx/serde/json"))

local function rejects(fn, input, reason, ...)
    local ok, message = pcall(fn, input, ...)
    assert(not ok, "unexpected success for " .. tostring(input):sub(1, 80))
    assert(tostring(message):find(reason, 1, true), tostring(message))
end

local data = json.decode([[ {"z": [null, {}, [], 1, null], "a": null, "a2": false} ]])
assert(data.a == json.null and data.a2 == false and #data.z == 5)
assert(data.z[1] == json.null and data.z[5] == json.null)
assert(json.object(data) and json.object(data.z[2]) and json.isArray(data.z[3]))
assert(not json.object(json.null) and not json.isArray(json.null))
assert(json.encode(data) == '{"a":null,"a2":false,"z":[null,{},[],1,null]}')
assert(json.decode("null") == json.null and json.encode(nil) == "null")
assert(json.encode({}) == "[]" and json.encode(json.emptyObject()) == "{}")
assert(json.encode(json.decode("{}")) == "{}")
assert(json.encode(setmetatable({1,2}, {__len = function() return 0 end})) == "[1,2]")
local sources = json.decode("[]")
sources.photos = { path = "C:\\photos" }
assert(json.encode(sources) == [[{"photos":{"path":"C:\\photos"}}]])
assert(json.pretty({z = {true, false}, a = json.null}) == '{\n  "a": null,\n  "z": [\n    true,\n    false\n  ]\n}\n')
assert(json.pretty(json.emptyObject()) == "{}\n")
assert(json.encode(json.decode(json.pretty(data))) == json.encode(data))
assert(json.decode([["\u00e9\u6f22\uD83D\uDE80"]]) == "é漢🚀")
assert(json.decode([["\"\\\/\b\f\n\r\t"]]) == '"\\/\b\f\n\r\t')
for i = 0, 31 do
    local character = string.char(i)
    assert(json.decode(json.encode(character)) == character)
    assert(not json.encode(character):find(character, 1, true))
    rejects(json.decode, '"' .. character .. '"', "control")
end
for _, pair in ipairs({{"0",0}, {"-0",0}, {"0.012",0.012}, {"-3.5e-2",-0.035}, {"1E+3",1000}}) do
    assert(json.decode(" \t\r\n" .. pair[1] .. " ") == pair[2])
end
for _, s in ipairs({
    "", " ", "+1", "01", "-01", "1.", ".2", "-.5", "1e", "1e+", "1e999", "0xff", "NaN",
    "true false", "falsey", "[]x", "[1,,2]", "[1,]", "{a:1}", '{"a":1,}',
    [["\x20"]], [["\u12"]], [["\uD800"]], [["\uDE00"]], [["\uD800\u0000"]], [["\u0xyz"]],
    '"unterminated', "\vnull", "\ftrue", "[", "{", '"abc\\',
}) do
    rejects(json.decode, s, "byte")
end
rejects(json.decode, [[{"x":null,"\u0078":0}]], "duplicate")
rejects(json.decode, [[{"x":false,"x":true}]], "duplicate")
rejects(json.decode, '"\255"', "UTF-8")
rejects(json.decode, '"\237\160\128"', "UTF-8")
rejects(json.encode, "\255", "UTF-8")
rejects(json.decode, "[123]", "limit", 4)
assert(json.decode("[123]", 5)[1] == 123)
rejects(json.decode, string.rep("[", 1000) .. string.rep("]", 1000), "nesting")
rejects(json.decode, "[" .. string.rep("0,", 100000) .. "0]", "value limit")
rejects(json.decode, string.rep(" ", 2 * 1024 * 1024) .. "1", "byte limit")
for _, bad in ipairs({math.huge, -math.huge, 0/0, function() end, {[2] = 1}, {1, a = 2}, {[false] = "x"}}) do
    rejects(json.encode, bad, "json.encode")
end
local cycle = {}
cycle.self = cycle
rejects(json.encode, cycle, "circular")
rejects(json.pretty, cycle, "circular")
local shared = { x = 1 }
assert(json.encode({shared, shared}) == '[{"x":1},{"x":1}]')

local toml = require("@xtx/serde/toml")
local yaml = require("@xtx/serde/yaml")
local tricky = 'a "quote", a backslash \\, a # comment: text\nline two\té'
local sample = {
    ["section.name"] = { ["key=#"] = tricky, nested = {enabled = true, count = 42} },
    title = "C:\\projects\\src",
}
for _, format in ipairs({toml, yaml}) do
    local encoded = format.encode(sample)
    assert(json.encode(format.decode(encoded)) == json.encode(sample), encoded)
    assert(format.encode(format.decode(encoded)) == encoded)
    rejects(format.encode, cycle, "circular")
    rejects(format.encode, {v = math.huge}, "non-finite")
end

local manifest = toml.decode([[
[package] # heading
name = "C:\\src\\x #1" # name
'build.version' = 12
]])
assert(manifest.package.name == "C:\\src\\x #1" and manifest.package["build.version"] == 12)
rejects(toml.decode, 'a = false\na = 2', "duplicate")
rejects(toml.decode, '[a]\n[a]', "duplicate")
rejects(toml.decode, 'a = false\n[a]', "conflicting")
rejects(toml.decode, 'key = "unterminated', "unterminated")
rejects(toml.encode, {a = json.null}, "unsupported")

local items = yaml.decode([[
list:
  - name: "a: b # c" # comment
    url: 'https://example.com/#fragment'
  - name: 'it''s here'
    nested:
      - "C:\\folder"
      - null
      - false
]])
assert(items.list[1].name == "a: b # c" and items.list[1].url == "https://example.com/#fragment")
assert(items.list[2].name == "it's here")
assert(items.list[2].nested[1] == "C:\\folder" and items.list[2].nested[2] == yaml.null and items.list[2].nested[3] == false)
assert(json.encode(yaml.decode(yaml.encode(items))) == json.encode(items))
assert(json.encode(yaml.decode(yaml.encode({{}, json.emptyObject(), yaml.null}))) == "[[],{},null]")
rejects(yaml.decode, "k: null\nk: 2", "duplicate")
rejects(yaml.decode, "a: 1\n- b", "mixed")
rejects(yaml.decode, 'key: "unfinished', "unterminated")
