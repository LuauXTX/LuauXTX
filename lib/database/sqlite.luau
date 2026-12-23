local native = ...
local Promise = require("@xtx/async/promise")
local sqlite = {null=native.sql_null}

function sqlite.open(path)
    return Promise.run(function()
        local handle = native.sql_open(path or ":memory:")
        local busy,closed,transaction = false,false,nil
        local root
        local function session()
            local db = {}
            local function acquire()
                assert(not closed and (transaction or root)==db, "closed or inactive database session")
                assert(not busy,"database busy, await the operation or close its cursor")
                busy=true
            end
            local function command(op,sql,params)
                return Promise.run(function()
                    acquire()
                    local ok,result=pcall(handle.command,handle,op,sql,params or {})
                    busy=false
                    if not ok then error(result,0) end
                    return result
                end)
            end
            function db:execute(sql,params) return command("exec",sql,params) end
            function db:rows(sql,params)
                acquire()
                local ok,raw=pcall(handle.rows,handle,sql,params or {})
                if not ok then busy=false error(raw,2) end
                local cursor={}
                db.cursor=cursor
                function cursor:close()
                    if not self.closing then
                        self.closing=Promise.run(function()
                            local success,err=pcall(raw.close,raw)
                            db.cursor=nil
                            busy=false
                            if not success then error(err,0) end
                        end)
                    end
                    return self.closing
                end
                function cursor:next()
                    return Promise.run(function()
                        assert(not self.closing,"cursor closed")
                        local success,row=pcall(raw.next,raw,sqlite.null)
                        if not success or row==nil then self:close():await() end
                        if not success then error(row,0) end
                        return row
                    end)
                end
                return cursor
            end
            function db:query(sql,params)
                return Promise.run(function()
                    local rows={}
                    local cursor=self:rows(sql,params)
                    while true do
                        local row=cursor:next():await()
                        if not row then break end
                        table.insert(rows,row)
                    end
                    return rows
                end)
            end
            function db:prepare(sql)
                return command("prepare",sql):andThen(function()
                    local stmt={}
                    for _,method in {"execute","query","rows"} do
                        stmt[method]=function(self,params)
                            assert(not self.closed,"statement closed")
                            return db[method](db,sql,params)
                        end
                    end
                    function stmt:close()
                        self.closed=true
                        return command("release","")
                    end
                    return stmt
                end)
            end
            return db
        end
        root=session()
        function root:close()
            return Promise.run(function()
                if closed then return end
                assert(not transaction,"transaction active")
                if self.cursor then self.cursor:close():await() end
                assert(not busy,"database busy")
                closed=true
                handle:command("close","",{})
            end)
        end
        function root:transaction(callback)
            return Promise.run(function()
                assert(not closed and not busy and not transaction,"database unavailable")
                local tx=session()
                transaction=tx
                local began=false
                local ok,result=pcall(function()
                    tx:execute("BEGIN"):await()
                    began=true
                    local value=callback(tx)
                    if getmetatable(value)==Promise then value=value:await() end
                    if tx.cursor then tx.cursor:close():await() end
                    tx:execute("COMMIT"):await()
                    return value
                end)
                if not ok and began then
                    if tx.cursor then pcall(function() tx.cursor:close():await() end) end
                    local rolled,err=pcall(handle.command,handle,"exec","ROLLBACK",{})
                    if not rolled then
                        closed=true
                        pcall(handle.command,handle,"close","",{})
                        result=tostring(result).." (rollback failed: "..tostring(err)..")"
                    end
                end
                transaction=nil
                if not ok then error(result,0) end
                return result
            end)
        end
        return root
    end)
end
return sqlite
