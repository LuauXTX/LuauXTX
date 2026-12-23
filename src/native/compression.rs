use super::*;
use async_compression::tokio::bufread::{GzipDecoder, GzipEncoder, ZstdDecoder, ZstdEncoder};
use std::{
    collections::BTreeMap,
    io::{self, Read},
};
use tokio::io::BufReader;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}
fn safe(name: &str) -> io::Result<()> {
    let path = name.strip_suffix('/').unwrap_or(name);
    if path.len() > 4096
        || path.contains(['\\', ':', '\0'])
        || path.split('/').any(|component| {
            let stem = component
                .split('.')
                .next()
                .unwrap_or("")
                .trim_end()
                .to_ascii_uppercase();
            component.is_empty()
                || component.ends_with(['.', ' '])
                || matches!(
                    stem.as_str(),
                    "NUL" | "CON" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
                )
                || (stem.starts_with("LPT") || stem.starts_with("COM")) && stem.chars().count() == 4
        })
    {
        return Err(invalid("unsafe ZIP entry path"));
    }
    Ok(())
}
fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}
fn create(dest: PathBuf, items: BTreeMap<String, String>) -> io::Result<()> {
    let mut blob = tempfile::NamedTempFile::new_in(parent(&dest))?;
    {
        let mut zip = ZipWriter::new(&mut blob);
        for (name, source) in items {
            safe(&name)?;
            if name.ends_with('/') || !fs::symlink_metadata(&source)?.is_file() {
                return Err(invalid("expected regular file"));
            }
            zip.start_file(name, SimpleFileOptions::default())?;
            io::copy(&mut fs::File::open(source)?, &mut zip)?;
        }
        zip.finish()?;
    }
    blob.persist_noclobber(dest).map_err(|e| e.error)?;
    Ok(())
}
fn extract(source: String, dest: PathBuf, mut limit: u64) -> io::Result<()> {
    let mut archive = ZipArchive::new(fs::File::open(source)?)?;
    if archive.len() > 10000 {
        return Err(invalid("too many ZIP entries"));
    }
    let staging = tempfile::tempdir_in(parent(&dest))?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        safe(entry.name())?;
        if entry.is_symlink()
            || entry
                .unix_mode()
                .is_some_and(|mode| !matches!(mode & 0o170000, 0 | 0o040000 | 0o100000))
        {
            return Err(invalid("ZIP links and special files forbidden"));
        }
        let out = staging.path().join(entry.name());
        if entry.is_dir() {
            fs::create_dir_all(out)?;
            continue;
        }
        if entry.size() > limit {
            return Err(invalid("ZIP output exceeds limit"));
        }
        fs::create_dir_all(parent(&out))?;
        let mut file = fs::File::create_new(out)?;
        let bytes = io::copy(
            &mut Read::by_ref(&mut entry).take(limit.saturating_add(1)),
            &mut file,
        )?;
        if bytes != entry.size() || bytes > limit {
            return Err(invalid("invalid ZIP expanded length"));
        }
        limit -= bytes;
    }
    filesystem::rename_path(staging.path(), &dest, false)?;
    let _ = staging.keep();
    Ok(())
}
pub(super) fn install(lua: &Lua, n: &Table) -> LuaResult<()> {
    n.set(
        "codec",
        lua.create_function(|_, (format, decode): (String, bool)| {
            let (input, output) = tokio::io::duplex(65536);
            let buf = BufReader::new(input);
            let r = match (format.as_str(), decode) {
                ("gzip", false) => pipes::reader(GzipEncoder::new(buf)),
                ("zstd", false) => pipes::reader(ZstdEncoder::new(buf)),
                ("gzip", true) => {
                    let mut d = GzipDecoder::new(buf);
                    d.multiple_members(true);
                    pipes::reader(d)
                }
                ("zstd", true) => {
                    let mut d = ZstdDecoder::new(buf);
                    d.multiple_members(true);
                    pipes::reader(d)
                }
                _ => return Err(LuaError::runtime("expected gzip or zstd")),
            };
            Ok((r, pipes::writer(output)))
        })?,
    )?;
    n.set(
        "zip_create",
        lua.create_async_function(
            |_, (dest, items): (String, BTreeMap<String, String>)| async move {
                Ok(
                    tokio::task::spawn_blocking(move || create(dest.into(), items))
                        .await
                        .map_err(LuaError::external)??,
                )
            },
        )?,
    )?;
    n.set(
        "zip_extract",
        lua.create_async_function(|_, (source, dest, max): (String, String, u64)| async move {
            Ok(
                tokio::task::spawn_blocking(move || extract(source, dest.into(), max))
                    .await
                    .map_err(LuaError::external)??,
            )
        })?,
    )?;
    n.set(
        "zip_entry",
        lua.create_function(|_, (source, name, max): (String, String, u64)| {
            let (tx, rx) = mpsc::channel::<io::Result<std::io::Cursor<Vec<u8>>>>(2);
            tokio::task::spawn_blocking(move || {
                let result = (|| -> io::Result<()> {
                    safe(&name)?;
                    let mut archive = ZipArchive::new(fs::File::open(source)?)?;
                    let mut entry = archive.by_name(&name)?;
                    if !entry.is_file() || entry.is_symlink() || entry.size() > max {
                        return Err(invalid("invalid or oversized ZIP entry"));
                    }
                    let mut left = entry.size();
                    loop {
                        let mut b = vec![0; 65536];
                        let n = entry.read(&mut b)?;
                        if n == 0 {
                            break;
                        }
                        left = left
                            .checked_sub(n as u64)
                            .ok_or_else(|| invalid("invalid expanded length"))?;
                        b.truncate(n);
                        if tx.blocking_send(Ok(std::io::Cursor::new(b))).is_err() {
                            return Ok(());
                        }
                    }
                    if left != 0 {
                        return Err(invalid("short ZIP entry"));
                    }
                    Ok(())
                })();
                if let Err(e) = result {
                    let _ = tx.blocking_send(Err(e));
                }
            });
            let stream = futures_util::stream::unfold(rx, |mut rx| async move {
                rx.recv().await.map(|data| (data, rx))
            });
            Ok(pipes::reader(tokio_util::io::StreamReader::new(Box::pin(
                stream,
            ))))
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_unsafe_archives_without_publishing_partial_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("result");
        let archive = tmp.path().join("bad.zip");
        for link in [false, true] {
            let mut w = ZipWriter::new(fs::File::create(&archive).unwrap());
            w.start_file("good.txt", SimpleFileOptions::default())
                .unwrap();
            if link {
                w.add_symlink("link", "../outside", SimpleFileOptions::default())
                    .unwrap();
            } else {
                w.start_file("../outside", SimpleFileOptions::default())
                    .unwrap();
            }
            w.finish().unwrap();
            assert!(extract(archive.to_str().unwrap().into(), dest.clone(), 1024).is_err());
            assert!(!dest.exists() && !tmp.path().join("outside").exists());
            assert_eq!(tmp.path().read_dir().unwrap().count(), 1);
        }
    }

    #[test]
    fn zip_paths() {
        for bad in [
            "../win",
            "a/../../b",
            "C:/b",
            "a:b",
            "/root",
            "bad\\file",
            "CON.txt",
            "a//b",
            "./x",
            "a/.. /x",
        ] {
            assert!(safe(bad).is_err(), "{bad}")
        }
        assert!(safe("目录/file.bin").is_ok());
    }
}
