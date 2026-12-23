use super::*;
use mlua::UserDataMethods;
use rusqlite::{Connection, params_from_iter, types::Value as Sql};
use std::sync::Mutex as Lock;

struct Null;
impl UserData for Null {}
type Row = Vec<(String, Sql)>;
struct Db(Arc<Lock<Option<Connection>>>);
struct Cursor {
    rows: Mutex<mpsc::Receiver<Row>>,
    job: Mutex<Option<tokio::task::JoinHandle<rusqlite::Result<()>>>>,
}
fn input(v: Value) -> LuaResult<Sql> {
    Ok(match v {
        Value::Integer(n) => Sql::Integer(n as i64),
        Value::Number(n) if n.fract() == 0. && n.abs() <= 9007199254740991. => {
            Sql::Integer(n as i64)
        }
        Value::Number(n) if n.is_finite() => Sql::Real(n),
        Value::Boolean(b) => Sql::Integer(b.into()),
        Value::String(s) => Sql::Text(s.to_str()?.to_owned()),
        Value::Buffer(b) => Sql::Blob(b.to_vec()),
        Value::UserData(u) if u.is::<Null>() => Sql::Null,
        _ => return Err(LuaError::runtime("unsupported SQLite parameter")),
    })
}
fn params(t: Table) -> LuaResult<Vec<Sql>> {
    let len = t.raw_len();
    for pair in t.clone().pairs::<Value, Value>() {
        if !matches!(pair?.0,Value::Integer(i) if i>0 && i as usize<=len) {
            return Err(LuaError::runtime("expected positional SQL parameters"));
        }
    }
    (1..=len).map(|i| input(t.raw_get(i)?)).collect()
}
fn decode(lua: &Lua, row: Row, null: AnyUserData) -> LuaResult<Table> {
    let result = lua.create_table()?;
    for (k, v) in row {
        match v {
            Sql::Null => result.set(k, null.clone())?,
            Sql::Integer(n) if n.unsigned_abs() > 9007199254740991 => {
                result.set(k, n.to_string())?
            }
            Sql::Integer(n) => result.set(k, n)?,
            Sql::Real(n) => result.set(k, n)?,
            Sql::Text(s) => result.set(k, s)?,
            Sql::Blob(b) => result.set(k, lua.create_buffer(b)?)?,
        }
    }
    Ok(result)
}
impl Cursor {
    async fn finish(&self) -> LuaResult<()> {
        if let Some(job) = self.job.lock().await.take() {
            job.await
                .map_err(LuaError::external)?
                .map_err(LuaError::external)?
        }
        Ok(())
    }
}
impl UserData for Cursor {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_async_method("next", |lua, s, null: AnyUserData| async move {
            let mut rows = s.rows.lock().await;
            if let Some(row) = rows.recv().await {
                return Ok(Some(decode(&lua, row, null)?));
            }
            s.finish().await?;
            Ok(None)
        });
        m.add_async_method("close", |_, s, ()| async move {
            s.rows.lock().await.close();
            s.finish().await
        });
    }
}
impl UserData for Db {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_async_method(
            "command",
            |_, s, (op, sql, t): (String, String, Table)| async move {
                let values = params(t)?;
                let db = s.0.clone();
                tokio::task::spawn_blocking(move || {
                    let mut lock = db.lock().map_err(|_| "database poisoned".to_owned())?;
                    if op == "close" {
                        lock.take();
                        return Ok(0);
                    }
                    let db = lock.as_mut().ok_or_else(|| "database closed".to_owned())?;
                    if op == "release" {
                        db.flush_prepared_statement_cache();
                        return Ok(0);
                    }
                    let mut stmt = db.prepare_cached(&sql).map_err(|e| e.to_string())?;
                    if op == "prepare" {
                        return Ok(0);
                    }
                    stmt.execute(params_from_iter(values))
                        .map_err(|e| e.to_string())
                })
                .await
                .map_err(LuaError::external)?
                .map_err(LuaError::runtime)
            },
        );
        m.add_method("rows", |_, s, (sql, t): (String, Table)| {
            let values = params(t)?;
            let db = s.0.clone();
            let (tx, rx) = mpsc::channel(16);
            let job = tokio::task::spawn_blocking(move || {
                let lock = db.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
                let mut stmt = lock
                    .as_ref()
                    .ok_or(rusqlite::Error::InvalidQuery)?
                    .prepare_cached(&sql)?;
                let names = stmt
                    .column_names()
                    .into_iter()
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                let mut rows = stmt.query(params_from_iter(values))?;
                while let Some(row) = rows.next()? {
                    let values = names
                        .iter()
                        .enumerate()
                        .map(|(i, k)| Ok((k.clone(), row.get::<_, Sql>(i)?)))
                        .collect::<rusqlite::Result<_>>()?;
                    if tx.blocking_send(values).is_err() {
                        break;
                    }
                }
                Ok(())
            });
            Ok(Cursor {
                rows: Mutex::new(rx),
                job: Mutex::new(Some(job)),
            })
        });
    }
}
pub(super) fn install(lua: &Lua, n: &Table) -> LuaResult<()> {
    n.set("sql_null", Null)?;
    n.set(
        "sql_open",
        lua.create_async_function(|_, name: String| async move {
            let conn = tokio::task::spawn_blocking(move || Connection::open(name))
                .await
                .map_err(LuaError::external)?
                .map_err(LuaError::external)?;
            Ok(Db(Arc::new(Lock::new(Some(conn)))))
        })?,
    )
}
