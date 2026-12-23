use super::*;
use futures_util::TryStreamExt;
use tokio_util::io::{ReaderStream, StreamReader};

pub(super) fn install(lua: &Lua, n: &Table) -> LuaResult<()> {
    n.set(
        "http_request",
        lua.create_async_function(
            |_, (url, opts, pull): (String, Table, Option<Function>)| async move {
                let ms = |key| {
                    opts.get::<Option<u32>>(key)
                        .map(|v| v.map(|ms| Duration::from_millis(ms.into())))
                };
                let mut client = reqwest::Client::builder();
                if let Some(d) = ms("connectTimeoutMs")? {
                    client = client.connect_timeout(d);
                }
                let timeout = ms("timeoutMs")?;
                if let Some(d) = timeout {
                    client = client.timeout(d);
                }
                let method = opts
                    .get::<Option<String>>("method")?
                    .unwrap_or_else(|| "GET".into());
                let mut request = client
                    .build()
                    .map_err(LuaError::external)?
                    .request(method.parse().map_err(LuaError::external)?, &url);
                if let Some(headers) = opts.get::<Option<Table>>("headers")? {
                    for pair in headers.pairs::<String, String>() {
                        let (k, v) = pair?;
                        if ["transfer-encoding", "content-length"]
                            .iter()
                            .any(|name| k.eq_ignore_ascii_case(name))
                        {
                            return Err(LuaError::runtime("HTTP body framing is automatic"));
                        }
                        request = request.header(k, v);
                    }
                }
                let progress = opts.get::<Option<Function>>("onUpload")?;
                let response = async move {
                    let r = if let Some(pull) = pull {
                        let (rx, mut tx) = tokio::io::duplex(65536);
                        let req = request.body(reqwest::Body::wrap_stream(ReaderStream::new(rx)));
                        let upload = async move {
                            let mut sent = 0u64;
                            while let Some(data) = pull.call_async::<Option<LuaString>>(()).await? {
                                let bytes = data.as_bytes();
                                tx.write_all(&bytes).await?;
                                sent += bytes.len() as u64;
                                if let Some(cb) = &progress {
                                    cb.call_async::<()>((sent, Value::Nil)).await?;
                                }
                            }
                            tx.shutdown().await?;
                            Ok::<_, LuaError>(())
                        };
                        let send = req.send();
                        tokio::pin!(send);
                        tokio::select! {r=&mut send=>r,result=upload=>{result?;send.await}}
                    } else {
                        let data = opts.get::<Value>("body")?;
                        if !data.is_nil() {
                            let data = filesystem::bytes(data)?;
                            if let Some(cb) = progress {
                                cb.call_async::<()>((data.len(), data.len())).await?;
                            }
                            request = request.body(data);
                        }
                        request.send().await
                    };
                    r.map_err(|e| LuaError::runtime(format!("http.fetch({url:?}) failed: {e}")))
                };
                let response = if let Some(t) = timeout {
                    tokio::time::timeout(t, response)
                        .await
                        .map_err(|_| LuaError::runtime("HTTP timeout"))??
                } else {
                    response.await?
                };
                let status = response.status().as_u16();
                let length = response.content_length();
                let stream =
                    StreamReader::new(response.bytes_stream().map_err(std::io::Error::other));
                Ok((status, length, pipes::reader(stream)))
            },
        )?,
    )
}
