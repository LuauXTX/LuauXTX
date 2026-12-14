--!strict
-- Scalar values and nested sections. This is a subset of TOML.
local json = require("@luauxtx/serde/json")
local toml = {}
type Map = { [string]: any }

local function trim(s: string): string
    return s:match("^%s*(.-)%s*$") or ""
end

-- Find separators outside quoted keys and string values.
local function separator(text: string, wanted: string): number?
    local quote = ""
    local escaped = false
    for i = 1, #text do
        local c = text:sub(i, i)
        if escaped then
            escaped = false
        elseif quote == '"' and c == "\\" then
            escaped = true
        elseif quote ~= "" then
            if c == quote then quote = "" end
        elseif c == '"' or c == "'" then
            quote = c
        elseif c == wanted then
            return i
        end
    end
    if quote ~= "" then error("toml.decode: unterminated string", 0) end
    return nil
end

local function unquote(s: string): string
    if s:sub(1, 1) == '"' then return json.decode(s) end
    if s:sub(1, 1) == "'" then return s:sub(2, -2) end
    return s
end

local function primitive(s: string): any
    if s == "true" then return true end
    if s == "false" then return false end
    if s:sub(1, 1) == '"' or s:sub(1, 1) == "'" then return unquote(s) end
    local n = tonumber(s)
    if n and math.abs(n) == math.huge then error("toml.decode: non-finite number", 0) end
    return n or s
end

function toml.decode(text: string): Map
    local root: Map = {}
    local section = root
    local declared: {[Map]: boolean} = {}
    for raw in text:gmatch("[^\r\n]+") do
        local comment = separator(raw, "#")
        local line = trim(if comment then raw:sub(1, comment - 1) else raw)
        if line == "" then continue end
        if line:sub(1, 1) == "[" and line:sub(-1) == "]" then
            local rest = line:sub(2, -2)
            section = root
            local depth = 0
            while true do
                depth += 1
                if depth > 64 then error("toml.decode: nesting limit exceeded", 0) end
                local dot = separator(rest, ".")
                local key = unquote(trim(if dot then rest:sub(1, dot - 1) else rest))
                if section[key] == nil then section[key] = {} end
                if type(section[key]) ~= "table" then error("toml.decode: conflicting section " .. key, 0) end
                section = section[key]
                if not dot then break end
                rest = rest:sub(dot + 1)
            end
            if declared[section] then error("toml.decode: duplicate section " .. line, 0) end
            declared[section] = true
        else
            local equals = separator(line, "=")
            if not equals then error("toml.decode: expected key = value", 0) end
            local key = unquote(trim(line:sub(1, equals - 1)))
            if section[key] ~= nil then error("toml.decode: duplicate key " .. key, 0) end
            section[key] = primitive(trim(line:sub(equals + 1)))
        end
    end
    return root
end

local function quoted(text: string): string
    return (json.encode(text):gsub("\127", "\\u007f"))
end

local function keyName(key: string): string
    return if key:match("^[%w_%-]+$") then key else quoted(key)
end

function toml.encode(value: Map, prefix: string?): string
    local lines: {string} = {}
    local active: {[Map]: boolean} = {}
    local function section(data: Map, name: string, depth: number)
        if depth > 64 then error("toml.encode: nesting limit exceeded", 0) end
        if active[data] then error("toml.encode: circular reference", 0) end
        active[data] = true
        local keys: {string} = {}
        for key in pairs(data) do
            if type(key) ~= "string" then error("toml.encode: expected string keys", 0) end
            table.insert(keys, key)
        end
        table.sort(keys)
        for _, key in ipairs(keys) do
            local v = data[key]
            if v == json.null then error("toml.encode: null is unsupported", 0) end
            if type(v) ~= "table" then
                local text = if type(v) == "string" then quoted(v) else json.encode(v)
                table.insert(lines, keyName(key) .. " = " .. text)
            end
        end
        for _, key in ipairs(keys) do
            if type(data[key]) == "table" then
                local child = if name == "" then keyName(key) else name .. "." .. keyName(key)
                if #lines > 0 then table.insert(lines, "") end
                table.insert(lines, "[" .. child .. "]")
                section(data[key], child, depth + 1)
            end
        end
        active[data] = nil
    end
    section(value, prefix or "", 0)
    return table.concat(lines, "\n")
end

return toml
