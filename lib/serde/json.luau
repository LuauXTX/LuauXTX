--!strict
local json = {}
local MAX_BYTES = 2 * 1024 * 1024
local MAX_DEPTH = 64
local MAX_VALUES = 100000

-- Null must occupy a slot in arrays and objects. Remember only the shape of
-- empty objects, without changing the metatable of tables returned to callers.
local null = table.freeze({})
json.null = null
local objects = setmetatable({}, { __mode = "k" }) :: {[any]: boolean}

function json.emptyObject(): {[string]: any}
    local result = {}
    objects[result] = true
    return result
end

-- An unmarked empty Luau table still encodes as [] for compatibility.
-- Infer populated tables from their current keys, even after mutation.
local function shape(value: any): string?
    if type(value) ~= "table" or rawequal(value, null) then return nil end
    local count, largest, strings = 0, 0, 0
    for key in pairs(value) do
        count += 1
        if type(key) == "string" then
            strings += 1
        elseif type(key) == "number" and key >= 1 and key % 1 == 0 then
            largest = math.max(largest, key)
        else
            return nil
        end
    end
    if count == 0 then return if objects[value] then "object" else "array" end
    if strings == count then return "object" end
    if strings == 0 and largest == count then return "array" end
    return nil
end

function json.object(value: any): boolean
    return shape(value) == "object"
end

function json.isArray(value: any): boolean
    return shape(value) == "array"
end

local escapes = {
    ['"'] = '\\"', ["\\"] = "\\\\", ["\b"] = "\\b", ["\f"] = "\\f",
    ["\n"] = "\\n", ["\r"] = "\\r", ["\t"] = "\\t",
}

local function escape(c: string): string
    return escapes[c] or string.format("\\u%04x", string.byte(c))
end

local function quote(text: string): string
    if not utf8.len(text) then error("json.encode: invalid UTF-8 in string", 0) end
    return '"' .. text:gsub('[%z\1-\31\\"]', escape) .. '"'
end

local function stringify(value: any, pretty: boolean): string
    local output: {string} = {}
    local active: {[any]: boolean} = {}
    local count = 0

    local function write(v: any, depth: number)
        count += 1
        if depth > MAX_DEPTH or count > MAX_VALUES then
            error("json.encode: nesting or value limit exceeded", 0)
        end
        if v == nil or rawequal(v, null) then
            table.insert(output, "null")
        elseif type(v) == "string" then
            table.insert(output, quote(v))
        elseif type(v) == "number" then
            if v ~= v or math.abs(v) == math.huge then error("json.encode: non-finite number", 0) end
            table.insert(output, tostring(v))
        elseif type(v) == "boolean" then
            table.insert(output, tostring(v))
        elseif type(v) == "table" then
            if active[v] then error("json.encode: circular reference", 0) end
            active[v] = true
            local kind = shape(v)
            if not kind then error("json.encode: expected string keys or a dense array", 0) end
            local array = kind == "array"
            local keys: {string} = {}
            if not array then
                for key in pairs(v) do table.insert(keys, key :: string) end
                table.sort(keys)
            end
            table.insert(output, if array then "[" else "{")
            local size = if array then rawlen(v) else #keys
            for i = 1, size do
                if i > 1 then table.insert(output, ",") end
                if pretty then table.insert(output, "\n" .. string.rep("  ", depth + 1)) end
                if array then
                    write(v[i], depth + 1)
                else
                    local key = keys[i]
                    table.insert(output, quote(key) .. (if pretty then ": " else ":"))
                    write(v[key], depth + 1)
                end
            end
            if pretty and size > 0 then table.insert(output, "\n" .. string.rep("  ", depth)) end
            table.insert(output, if array then "]" else "}")
            active[v] = nil
        else
            error("json.encode: unsupported value of type " .. type(v), 0)
        end
    end

    write(value, 0)
    if pretty then table.insert(output, "\n") end
    return table.concat(output)
end

function json.encode(value: any): string
    return stringify(value, false)
end

function json.pretty(value: any): string
    return stringify(value, true)
end

local unescape: {[string]: string} = {
    ['"'] = '"', ["\\"] = "\\", ["/"] = "/", b = "\b", f = "\f", n = "\n", r = "\r", t = "\t",
}

function json.decode(text: string, limit: number?): any
    local maximum = if limit == nil then MAX_BYTES else limit
    if type(text) ~= "string" then error("json.decode: expected a string", 2) end
    if type(maximum) ~= "number" or maximum < 0 or maximum % 1 ~= 0 then
        error("json.decode: expected a nonnegative integer byte limit", 2)
    end
    if #text > maximum then error("json.decode: input exceeds byte limit", 2) end
    local length, bad = utf8.len(text)
    if not length then error("json.decode: invalid UTF-8 at byte " .. tostring(bad), 2) end

    local pos, count = 1, 0
    local function fail(reason: string): never
        error("json.decode at byte " .. pos .. ": " .. reason, 0)
    end

    local function space()
        pos = text:find("[^ \t\r\n]", pos) or #text + 1
    end

    local function hex4(): number
        local digits = text:sub(pos, pos + 3)
        if #digits ~= 4 or not digits:match("^%x+$") then fail("invalid Unicode escape") end
        pos += 4
        return tonumber(digits, 16) :: number
    end

    local function unicode(): string
        local cp = hex4()
        if cp >= 0xd800 and cp <= 0xdbff then
            if text:sub(pos, pos + 1) ~= "\\u" then fail("expected low surrogate") end
            pos += 2
            local low = hex4()
            if low < 0xdc00 or low > 0xdfff then fail("invalid low surrogate") end
            cp = 0x10000 + (cp - 0xd800) * 1024 + (low - 0xdc00)
        elseif cp >= 0xdc00 and cp <= 0xdfff then
            fail("unexpected low surrogate")
        end
        return utf8.char(cp)
    end

    local function readString(): string
        if text:byte(pos) ~= 34 then fail("expected a quoted string") end
        pos += 1
        local parts: {string} = {}
        while true do
            local start = pos
            pos = text:find('[%z\1-\31\\"]', pos) or #text + 1
            local marker = text:byte(pos)
            if not marker then fail("unterminated string") end
            if pos > start then table.insert(parts, text:sub(start, pos - 1)) end
            if marker == 34 then
                pos += 1
                return table.concat(parts)
            end
            if marker ~= 92 then fail("unescaped control character") end
            pos += 1
            local code = text:sub(pos, pos)
            if code ~= "u" and not unescape[code] then fail("invalid escape") end
            pos += 1
            table.insert(parts, if code == "u" then unicode() else unescape[code])
        end
    end

    local function digits()
        local first, last = text:find("^%d+", pos)
        if not first or not last then fail("expected a digit") end
        pos = (last :: number) + 1
    end

    local function readNumber(): number
        local start = pos
        if text:sub(pos, pos) == "-" then pos += 1 end
        if text:sub(pos, pos) == "0" then
            pos += 1
            if text:sub(pos, pos):match("%d") then fail("leading zero in number") end
        else
            digits()
        end
        if text:sub(pos, pos) == "." then
            pos += 1
            digits()
        end
        local exponent = text:sub(pos, pos)
        if exponent == "e" or exponent == "E" then
            pos += 1
            local sign = text:sub(pos, pos)
            if sign == "+" or sign == "-" then pos += 1 end
            digits()
        end
        local n = tonumber(text:sub(start, pos - 1))
        if not n or n ~= n or math.abs(n) == math.huge then fail("number out of range") end
        return n :: number
    end

    local function parse(depth: number): any
        count += 1
        if depth > MAX_DEPTH then fail("nesting limit exceeded") end
        if count > MAX_VALUES then fail("value limit exceeded") end
        space()
        local first = text:sub(pos, pos)
        if first == '"' then return readString() end
        if first == "[" or first == "{" then
            local object = first == "{"
            local close = if object then "}" else "]"
            local result: any = if object then json.emptyObject() else {}
            pos += 1
            space()
            if text:sub(pos, pos) == close then
                pos += 1
                return result
            end
            while true do
                if object then
                    space()
                    local key = readString()
                    if result[key] ~= nil then fail("duplicate object key") end
                    space()
                    if text:sub(pos, pos) ~= ":" then fail("expected ':'") end
                    pos += 1
                    result[key] = parse(depth + 1)
                else
                    table.insert(result, parse(depth + 1))
                end
                space()
                local separator = text:sub(pos, pos)
                if separator == close then
                    pos += 1
                    return result
                end
                if separator ~= "," then fail("expected ',' or '" .. close .. "'") end
                pos += 1
            end
        end
        if text:sub(pos, pos + 3) == "true" then
            pos += 4
            return true
        elseif text:sub(pos, pos + 4) == "false" then
            pos += 5
            return false
        elseif text:sub(pos, pos + 3) == "null" then
            pos += 4
            return null
        end
        if first == "-" or first:match("%d") then return readNumber() end
        return fail("expected a value")
    end

    local result = parse(0)
    space()
    if pos <= #text then fail("trailing data") end
    return result
end

return json
