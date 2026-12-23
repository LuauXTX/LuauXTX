local url = assert(..., "provide a trusted HTTP(S) URL")
local response = http.stream(url, {
    connectTimeoutMs = 5000,
    timeoutMs = 30000,
    maxBytes = 8 * 1024 * 1024,
}):await()
if not response.ok then
    response.stream:cancel():await()
    error("HTTP status " .. tostring(response.status))
end
local length = 0
for chunk in response.stream:chunks() do length += #chunk end
print("Downloaded bytes", length)
