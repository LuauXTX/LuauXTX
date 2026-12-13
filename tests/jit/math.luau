@native
local function square(x: number): number
    return x * x
end

local function total(count: number): number
    local result = 0
    for i = 1, count do
        result += square(i)
    end
    return result
end

return {
    square = square,
    total = total,
    half = function(x: number) return x / 2 end,
    fail = function() error("expected failure") end,
}
