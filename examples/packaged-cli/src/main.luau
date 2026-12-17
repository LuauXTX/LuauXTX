--!strict
--!native
local cli = require("xtcli")
local process = require("@xtx/process")
local bundle = assert(process.bundle, "Run luauxtx build first")
local app = cli.new({
    name = bundle.metadata.name,
    version = bundle.metadata.version,
    description = bundle.metadata.description,
})

app:command("greet", {
    description = "Greet someone using an embedded resource",
    default = true,
    arguments = { { name = "name", default = "world" } },
    flags = { loud = { type = "boolean", alias = "l", description = "Use uppercase" } },
    execute = function(args)
        local greeting = bundle.read("assets/greeting.txt"):gsub("%s+$", "")
        local text = greeting .. ", " .. args.name .. "!"
        print(if args.loud then text:upper() else text)
    end,
})
if not app:run({...}) then process.exit(1) end
