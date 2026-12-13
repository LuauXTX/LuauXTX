--!native
-- Run the same workloads with --no-native, --native and --native-all.
-- Capture library functions before timing so global lookups stay outside hot loops.
local clock = os.clock
local sort = table.sort
local n = tonumber((...)) or 1000000
assert(n > 0 and n % 1 == 0, "pass a positive integer iteration count")

local function numeric(count: number): number
    local x = 0.25
    for _ = 1, count do
        x = 3.75 * x * (1 - x)
    end
    return x
end

local function loops(count: number): number
    local sum = 0
    for i = 1, count do
        if i % 3 == 0 then
            sum += i
        else
            sum -= 1
        end
    end
    return sum
end

local function step(x: number): number
    return x * 0.99999 + 1
end

-- Pass the callee as an argument so the compiler cannot inline a known local.
local function calls(count: number, f: (number) -> number): number
    local x = 0
    for _ = 1, count do
        x = f(x)
    end
    return x
end

local function measure(name: string, workload: (number) -> number)
    local expected = workload(n)
    local times = {}
    for i = 1, 7 do
        local start = clock()
        local value = workload(n)
        times[i] = (clock() - start) * 1000
        assert(value == expected)
    end
    sort(times)
    print(string.format("%-8s %9.3f ms   checksum %.12g", name, times[4], expected))
end

measure("numeric", numeric)
measure("loops", loops)
measure("calls", function(count) return calls(count, step) end)
