--!strict
-- Block mappings and sequences with scalar values, not the full YAML grammar.
local json = require("@luauxtx/serde/json")
local yaml = { null = json.null }
type Node = { [any]: any }
type Frame = { indent: number, node: Node, array: boolean? }

local function trim(s: string): string
    return s:match("^%s*(.-)%s*$") or ""
end

-- Recognize comments and mapping separators only outside quoted scalars.
local function scan(s: string): (string, number?)
    local quote, escaped = "", false
    local colon: number? = nil
    for i = 1, #s do
        local c = s:sub(i, i)
        if escaped then
            escaped = false
        elseif quote == '"' and c == "\\" then
            escaped = true
        elseif quote ~= "" then
            if c == quote then quote = "" end
        elseif c == "#" and (i == 1 or s:sub(i - 1, i - 1):match("%s")) then
            return trim(s:sub(1, i - 1)), colon
        elseif (c == '"' or c == "'") and (i == 1 or s:sub(i - 1, i - 1):match("%s")) then
            quote = c
        elseif c == ":" and not colon and (i == #s or s:sub(i + 1, i + 1):match("%s")) then
            colon = i
        end
    end
    if quote ~= "" then error("yaml.decode: unterminated string", 0) end
    return s, colon
end

local function unquote(s: string): string
    if s:sub(1, 1) == '"' then return json.decode(s) end
    if s:sub(1, 1) == "'" then return (s:sub(2, -2):gsub("''", "'")) end
    return s
end

local function scalar(s: string): any
    if s == "true" then return true end
    if s == "false" then return false end
    if s == "null" or s == "~" then return json.null end
    if s == "[]" then return {} end
    if s == "{}" then return json.emptyObject() end
    local n = tonumber(s)
    if n and math.abs(n) == math.huge then error("yaml.decode: non-finite number", 0) end
    return n or unquote(s)
end

function yaml.decode(text: string): Node
    local root: Node = {}
    local stack: {Frame} = { { indent = -1, node = root } }
    local function push(indent: number, node: Node, array: boolean?)
        if #stack > 64 then error("yaml.decode: nesting limit exceeded", 0) end
        table.insert(stack, { indent = indent, node = node, array = array })
    end
    for raw in text:gmatch("[^\r\n]+") do
        local indent = #(raw:match("^%s*") or "")
        local line, colon = scan(trim(raw))
        if line == "" or line == "---" or line == "..." then continue end
        if (line == "[]" or line == "{}") and not next(root) and indent == 0 then
            return scalar(line)
        end
        while #stack > 1 and indent <= stack[#stack].indent do table.remove(stack) end
        local frame = stack[#stack]
        local parent = frame.node
        local sequence = line == "-" or line:sub(1, 2) == "- "
        if frame.array ~= nil and frame.array ~= sequence then
            error("yaml.decode: mixed sequence and mapping", 0)
        end
        frame.array = sequence
        if sequence then
            local rest = trim(line:sub(2))
            if rest ~= "" and not colon then
                table.insert(parent, scalar(rest))
                continue
            end
            local child: Node = {}
            table.insert(parent, child)
            push(indent, child, if rest == "" then nil else false)
            if rest == "" then continue end
            parent = child
            indent += #line - #rest
            line, colon = scan(rest)
        end
        if not colon then error("yaml.decode: expected a mapping or sequence", 0) end
        local key = unquote(trim(line:sub(1, colon - 1)))
        if parent[key] ~= nil then error("yaml.decode: duplicate key " .. key, 0) end
        local value = trim(line:sub(colon + 1))
        if value == "" then
            parent[key] = {}
            push(indent, parent[key], nil)
        else
            parent[key] = scalar(value)
        end
    end
    return root
end

local function keyName(key: string): string
    return if key:match("^[%a_][%w_%-]*$") and key ~= "true" and key ~= "false" and key ~= "null"
        then key else json.encode(key)
end

function yaml.encode(value: Node, indentLevel: number?): string
    local lines: {string} = {}
    local active: {[Node]: boolean} = {}
    local function block(data: Node, level: number)
        if level > 64 then error("yaml.encode: nesting limit exceeded", 0) end
        if active[data] then error("yaml.encode: circular reference", 0) end
        active[data] = true
        local indent = string.rep("  ", level)
        local array = json.isArray(data)
        if not array and not json.object(data) then error("yaml.encode: invalid mapping keys", 0) end
        if not next(data) then table.insert(lines, indent .. json.encode(data)) end
        local keys: {any} = {}
        for key in pairs(data) do table.insert(keys, key) end
        table.sort(keys)
        for _, key in ipairs(keys) do
            local item = data[key]
            local label = indent .. (if array then "-" else keyName(key) .. ":")
            if type(item) == "table" and item ~= json.null and next(item) then
                table.insert(lines, label)
                block(item, level + 1)
            else
                table.insert(lines, label .. " " .. json.encode(item))
            end
        end
        active[data] = nil
    end
    block(value, indentLevel or 0)
    return table.concat(lines, "\n")
end

return yaml
