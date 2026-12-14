--!strict
local native = ...
local path = {}

-- Keep the root separate so that parent components can never pop a drive
-- or the server/share pair. A bare drive prefix is relative to that drive.
local function splitRoot(value: string): (string, string)
    local s = value:gsub("\\", "/")
    local extendedDrive = s:match("^//%?/%a:/")
    if extendedDrive then return extendedDrive, s:sub(#extendedDrive + 1) end
    local extendedShare, rest = s:match("^(//%?/[Uu][Nn][Cc]/[^/]+/[^/]+)(.*)$")
    if extendedShare and rest then return extendedShare, rest end
    local drive = s:match("^%a:")
    if drive then
        if s:sub(3, 3) == "/" then return drive .. "/", s:sub(4) end
        return drive, s:sub(3)
    end
    local host, share, tail = s:match("^//([^/]+)/+([^/]+)(.*)$")
    if host and share and tail and host ~= "." and host ~= ".." and share ~= "." and share ~= ".." then
        return "//" .. host .. "/" .. share, tail
    end
    if s:sub(1, 1) == "/" then return "/", s:sub(2) end
    return "", s
end

local function rooted(root: string): boolean
    return root ~= "" and root:sub(-1) ~= ":"
end

local function components(value: string): (string, {string})
    local root, tail = splitRoot(value)
    local parts: {string} = {}
    for part in tail:gmatch("[^/]+") do
        if part == ".." then
            if #parts > 0 and parts[#parts] ~= ".." then
                table.remove(parts)
            elseif not rooted(root) then
                table.insert(parts, part)
            end
        elseif part ~= "." then
            table.insert(parts, part)
        end
    end
    return root, parts
end

local function render(root: string, tail: string): string
    if tail == "" then return if root == "" then "." else root end
    if root:sub(1, 2) == "//" and root:sub(-1) ~= "/" then return root .. "/" .. tail end
    return root .. tail
end

function path.normalize(value: string): string
    local root, parts = components(value)
    return render(root, table.concat(parts, "/"))
end

function path.parts(value: string): {string}
    local root, parts = components(value)
    if root ~= "" then table.insert(parts, 1, root) end
    return parts
end

function path.join(...: string): string
    local pieces: {string} = {}
    for _, piece in ipairs({...}) do
        if piece == "" then continue end
        if #pieces > 0 then
            local previous = pieces[#pieces]
            local trimmed = piece:gsub("^[/\\]+", "")
            if #pieces == 1 and previous:match("^%a:$") and piece == trimmed then
                pieces[#pieces] = previous .. trimmed
                continue
            end
            if not previous:match("[/\\]$") then table.insert(pieces, "/") end
            piece = trimmed
        end
        if piece ~= "" then table.insert(pieces, piece) end
    end
    return path.normalize(table.concat(pieces))
end

function path.isAbsolute(value: string): boolean
    local root = splitRoot(tostring(value))
    return rooted(root)
end

function path.absolute(value: string): string
    local root, tail = splitRoot(value)
    if native.drive_cwd and root == "/" and value:sub(1, 1) == "\\" then
        local volume = splitRoot(native.process.cwd())
        return path.join(volume, tail)
    end
    if rooted(root) then return path.normalize(value) end
    if not native.process then error("path.absolute requires a working directory on this host", 2) end
    local base = native.process.cwd()
    if root ~= "" and base:sub(1, 2):lower() ~= root:lower() then
        if not native.drive_cwd then
            error("path.absolute cannot determine the working directory for drive " .. root, 2)
        end
        base = native.drive_cwd(root)
    end
    return path.join(base, tail)
end

local function comparableRoot(root: string): string
    return (root:lower():gsub("^//%?/unc/", "//"):gsub("^//%?/(%a:/)$", "%1"))
end

function path.relative(from: string, to: string): string
    local sourceRoot, source = components(path.absolute(from))
    local targetRoot, target = components(path.absolute(to))
    if comparableRoot(sourceRoot) ~= comparableRoot(targetRoot) then
        error(string.format("path.relative cannot cross different roots (%s and %s)", sourceRoot, targetRoot), 2)
    end
    local windows = sourceRoot ~= "/"
    local i = 1
    while i <= #source and i <= #target do
        local a, b = source[i], target[i]
        if a ~= b and not (windows and a:lower() == b:lower()) then break end
        i += 1
    end
    local result: {string} = {}
    for _ = i, #source do table.insert(result, "..") end
    for j = i, #target do table.insert(result, target[j]) end
    return if #result > 0 then table.concat(result, "/") else "."
end

function path.basename(value: string): string
    local _, tail = splitRoot(tostring(value))
    return tail:gsub("/+$", ""):match("([^/]+)$") or ""
end

function path.dirname(value: string): string
    local root, tail = splitRoot(tostring(value))
    tail = tail:gsub("^/+", ""):gsub("/+$", "")
    local directory = tail:match("^(.*)/[^/]+$")
    return render(root, if directory then directory:gsub("/+$", "") else "")
end

function path.extname(value: string): string
    local name = path.basename(value)
    return name:match("(%.[^%.]+)$") or ""
end

return path
