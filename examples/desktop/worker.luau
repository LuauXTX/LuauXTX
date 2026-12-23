--!strict
--!native
return function(chunk: string)
    local _, count = string.gsub(chunk, "\n", "")
    return count
end
