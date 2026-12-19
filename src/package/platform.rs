pub(super) use super::pe::Windows;
use super::{Result, launcher};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub(super) fn target(request: Option<&str>) -> Result<String> {
    let target = match request.unwrap_or("host") {
        "host" => launcher::TARGET,
        "windows-x64" => "x86_64-pc-windows-msvc",
        "windows-arm64" => "aarch64-pc-windows-msvc",
        "linux-x64" => "x86_64-unknown-linux-gnu",
        "linux-arm64" => "aarch64-unknown-linux-gnu",
        "macos-x64" => "x86_64-apple-darwin",
        "macos-arm64" => "aarch64-apple-darwin",
        t => t,
    };
    if target.is_empty()
        || target.len() >= 39
        || !target
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        || !(target.contains("-windows-")
            || target.contains("-linux-")
            || target.ends_with("-apple-darwin"))
    {
        return Err(format!(
            "unsupported target {target:?}; host is {}",
            launcher::TARGET
        ));
    }
    Ok(target.into())
}

pub(super) fn suffix(target: &str) -> &'static str {
    if target.contains("-windows-") {
        ".exe"
    } else {
        ""
    }
}

fn runtime_name(target: &str) -> &'static str {
    if target.contains("-windows-") {
        "luauxtx.dll"
    } else if target.ends_with("-darwin") {
        "libluauxtx.dylib"
    } else {
        "libluauxtx.so"
    }
}

fn slot(image: &[u8], target: &str, shared: bool) -> Result<usize> {
    let pattern = launcher::template(target, shared);
    let mut found = memchr::memmem::find_iter(image, &pattern[..64])
        .filter(|&i| image.get(i + 112..i + 128) == Some(&pattern[112..]));
    let i = found.next().ok_or_else(|| {
        format!(
            "missing compatible {} launcher for {target}",
            if shared { "shared" } else { "standalone" }
        )
    })?;
    if found.next().is_some() || image[i + 64..i + 112].iter().any(|&b| b != 0) {
        return Err("ambiguous or already packaged launcher".into());
    }
    Ok(i)
}

fn runtime_image(from: &Path, target: &str, redistributable: bool) -> Result<Vec<u8>> {
    if !from.is_file() {
        return Err(format!(
            "shared runtime unavailable: {}. Install the matching launcher and runtime library.",
            from.display()
        ));
    }
    let image = fs::read(from).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    if target == launcher::TARGET {
        let release = launcher::inspection::inspect(image.as_slice())?;
        if redistributable && release.as_deref() != Some(launcher::RELEASE) {
            return Err(format!(
                "expected a matching {} runtime beside the CLI",
                launcher::RELEASE
            ));
        }
        return Ok(image);
    }
    // Other platforms and cross-target builds use the portable template.
    if memchr::memmem::find(&image, &launcher::runtime_template(target)).is_none() {
        return Err(format!(
            "incompatible prebuilt runtime for {target}: {}",
            from.display()
        ));
    }
    if redistributable && memchr::memmem::find(&image, &launcher::runtime_info()).is_none() {
        return Err(format!(
            "expected a matching {} runtime beside the CLI",
            launcher::RELEASE
        ));
    }
    Ok(image)
}

// Return true only when this invocation created the file.
fn write_new(to: &Path, image: &[u8]) -> Result<bool> {
    if to.try_exists().map_err(|e| e.to_string())? {
        if fs::metadata(to).map_err(|e| e.to_string())?.len() == image.len() as u64
            && image == fs::read(to).map_err(|e| e.to_string())?
        {
            return Ok(false);
        }
        return Err(format!(
            "a different shared runtime or metadata file already exists at {}",
            to.display()
        ));
    }
    let mut file = fs::File::create_new(to).map_err(|e| e.to_string())?;
    if let Err(e) = file.write_all(image) {
        drop(file);
        let _ = fs::remove_file(to);
        return Err(e.to_string());
    }
    Ok(true)
}

pub(crate) fn build_runtime() -> Result<()> {
    let mut args = env::args_os().skip(2);
    let mut output = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!(
                    "Usage: luauxtx build-runtime --output DIRECTORY\nExport the host shared runtime and runtime.json. No application or installation is required."
                );
                #[cfg(windows)]
                for folder in ["LocalAppData", "ProgramFiles"] {
                    if let Ok(base) = crate::winhost::folder(folder) {
                        println!(
                            "{folder}: {base}\\LuauXTX\\Runtime\\v{}\\luauxtx.dll",
                            launcher::ABI_VERSION
                        );
                    }
                }
                return Ok(());
            }
            Some("-o" | "--output") if output.is_none() => {
                let dir = args
                    .next()
                    .filter(|s| !s.is_empty() && !s.to_string_lossy().starts_with('-'))
                    .ok_or("missing directory after --output")?;
                output = Some(PathBuf::from(dir));
            }
            _ => return Err(format!("unexpected build-runtime argument {arg:?}")),
        }
    }
    let dir = output.ok_or("usage: luauxtx build-runtime --output DIRECTORY")?;
    let name = runtime_name(launcher::TARGET);
    let source = env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(name);
    let image = runtime_image(&source, launcher::TARGET, true)?;
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let dll = dir.join(name);
    let created = write_new(&dll, &image)?;
    let metadata = || -> Result<()> {
        let size = fs::metadata(&dll)
            .map_err(|e| format!("{}: {e}", dll.display()))?
            .len();
        let mut json = serde_json::to_vec_pretty(&serde_json::json!({
            "version":launcher::RELEASE, "abiVersion":launcher::ABI_VERSION,
            "architecture":launcher::architecture(), "platform":env::consts::OS,
            "filename":name, "size":size, "sha256":format!("{:x}",Sha256::digest(&image)),
            "bundleVersion":launcher::BUNDLE_VERSION, "luauVersion":super::LUAU,
            "bytecodeVersion":launcher::BYTECODE[0], "bytecodeTypeVersion":launcher::BYTECODE[1],
            "target":launcher::TARGET,
        }))
        .map_err(|e| e.to_string())?;
        json.push(b'\n');
        write_new(&dir.join("runtime.json"), &json)?;
        Ok(())
    };
    if let Err(e) = metadata() {
        if created {
            let _ = fs::remove_file(&dll);
        }
        return Err(e);
    }
    println!("Exported {name} and runtime.json to {}", dir.display());
    Ok(())
}

// Search only the launcher region. Rebuilding a large application shouldn't
// require loading the previous bundle into memory alongside the new one.
fn packaged_output(path: &Path) -> std::io::Result<bool> {
    let mut file = fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut block = vec![0; 64 * 1024];
    let mut kept = 0;
    let mut base = 0_u64;
    loop {
        let read = file.read(&mut block[kept..])?;
        if read == 0 {
            return Ok(false);
        }
        let bytes = &block[..kept + read];
        for i in memchr::memmem::find_iter(bytes, b"XTX_APP_SLOT_01!") {
            let Some(record) = bytes.get(i..i + 128) else {
                break;
            };
            if !matches!(record[16], b'S' | b'D') || &record[112..] != b"XTX_END_SLOT_01!" {
                continue;
            }
            let offset = u64::from_le_bytes(record[64..72].try_into().unwrap());
            let length = u64::from_le_bytes(record[72..80].try_into().unwrap());
            if offset >= base + i as u64 + 128
                && (1..=launcher::LIMIT as u64).contains(&length)
                && offset.checked_add(length).is_some_and(|end| end <= size)
            {
                return Ok(true);
            }
        }
        let consumed = bytes.len().saturating_sub(127);
        kept = bytes.len() - consumed;
        block.copy_within(consumed..consumed + kept, 0);
        base += consumed as u64;
    }
}

pub(super) fn emit(
    output: &Path,
    target: &str,
    shared: bool,
    installed: bool,
    windows: &Windows,
    payload: &[u8],
) -> Result<()> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().unwrap();
    let base = if target == launcher::TARGET {
        dir.to_owned()
    } else {
        dir.join("launchers").join(target)
    };
    let source = if !shared && target == launcher::TARGET {
        exe.clone()
    } else {
        base.join(format!(
            "luauxtx{}{}",
            if shared { "-shared" } else { "" },
            suffix(target)
        ))
    };
    if !source.is_file() {
        return Err(format!(
            "prebuilt launcher unavailable for {target}: {}",
            source.display()
        ));
    }
    if windows.icon.is_some() && (!cfg!(windows) || suffix(target) != ".exe") {
        return Err("--icon requires a Windows host and Windows target".into());
    }
    let parent = output.parent().ok_or("missing output directory")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    if output.exists() {
        let existing = fs::canonicalize(output).map_err(|e| e.to_string())?;
        if existing == exe
            || existing == fs::canonicalize(&source).map_err(|e| e.to_string())?
            || !existing.is_file()
        {
            return Err("refusing to replace a launcher or directory".into());
        }
        if !packaged_output(&existing).map_err(|e| e.to_string())? {
            return Err(format!(
                "refusing to overwrite unrelated file {}",
                output.display()
            ));
        }
    }
    let temp: PathBuf = parent.join(format!(".xtx-build-{}.tmp", uuid::Uuid::new_v4()));
    let mut file = fs::File::create_new(&temp).map_err(|e| e.to_string())?;
    let result = (|| -> Result<()> {
        let mut image = fs::read(&source).map_err(|e| e.to_string())?;
        let mut pos = slot(&image, target, shared)? + 64;
        if suffix(target) == ".exe" {
            windows.apply(&mut image)?;
        }
        #[cfg(windows)]
        if suffix(target) == ".exe" {
            file.write_all(&image).map_err(|e| e.to_string())?;
            drop(file);
            set_resources(&temp, windows)?;
            image = fs::read(&temp).map_err(|e| e.to_string())?;
            pos = slot(&image, target, shared)? + 64;
            file = fs::OpenOptions::new()
                .write(true)
                .open(&temp)
                .map_err(|e| e.to_string())?;
        }
        if target.ends_with("-darwin") {
            prepare_macho(&mut image, payload.len())?;
        }
        if pos + 64 > image.len() {
            return Err("launcher locator outside executable".into());
        }
        let start = image.len() as u64;
        image[pos..pos + 8].copy_from_slice(&start.to_le_bytes());
        image[pos + 8..pos + 16].copy_from_slice(&(payload.len() as u64).to_le_bytes());
        image[pos + 16..pos + 48].copy_from_slice(&Sha256::digest(payload));
        file.write_all(&image)
            .and_then(|_| file.write_all(payload))
            .map_err(|e| e.to_string())?;
        drop(file);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temp, fs::Permissions::from_mode(0o755))
                .map_err(|e| e.to_string())?;
        }
        #[cfg(target_os = "macos")]
        if target.ends_with("-darwin") {
            let status = std::process::Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-"])
                .arg(&temp)
                .status()
                .map_err(|e| e.to_string())?;
            if !status.success() {
                return Err("could not ad-hoc sign Mach-O output".into());
            }
            let signed = fs::read(&temp).map_err(|e| e.to_string())?;
            if signed.get(image.len()..image.len() + payload.len()) != Some(payload)
                || signed.get(pos..pos + 48) != Some(&image[pos..pos + 48])
            {
                return Err("code signing changed the embedded application bundle".into());
            }
        }
        if shared {
            let lib = runtime_name(target);
            if output
                .file_name()
                .is_some_and(|s| s.eq_ignore_ascii_case(lib))
            {
                return Err("output conflicts with shared runtime".into());
            }
            if !installed {
                let image = runtime_image(&base.join(lib), target, false)?;
                write_new(&parent.join(lib), &image)?;
            }
        }
        fs::rename(&temp, output).map_err(|e| format!("cannot publish {}: {e}", output.display()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

// Keep the payload inside __LINKEDIT so that a later codesign invocation
// can place its signature after it. Only thin little-endian 64-bit images.
fn prepare_macho(image: &mut Vec<u8>, extra: usize) -> Result<()> {
    let invalid = "invalid or unsupported Mach-O launcher";
    let field = |at: usize| -> Result<usize> {
        Ok(u32::from_le_bytes(image.get(at..at + 4).ok_or(invalid)?.try_into().unwrap()) as usize)
    };
    if field(0)? != 0xfeedfacf {
        return Err(invalid.into());
    }
    let count = field(16)?;
    let mut pos = 32;
    let mut link = None;
    let mut signature = None;
    for _ in 0..count {
        let cmd = field(pos)?;
        let size = field(pos + 4)?;
        if size < 8 || pos + size > image.len() {
            return Err(invalid.into());
        }
        if cmd == 0x19 && size >= 72 && &image[pos + 8..pos + 19] == b"__LINKEDIT\0" {
            link = Some(pos)
        }
        if cmd == 0x1d {
            if size != 16 || pos + size != 32 + field(20)? {
                return Err("expected final LC_CODE_SIGNATURE".into());
            }
            signature = Some((pos, field(pos + 8)?, field(20)?));
        }
        pos += size;
    }
    let link = link.ok_or(invalid)?;
    if let Some((pos, offset, commands)) = signature {
        if offset < pos + 16 || offset > image.len() {
            return Err(invalid.into());
        }
        image.truncate(offset);
        image[pos..pos + 16].fill(0);
        image[16..20].copy_from_slice(&((count - 1) as u32).to_le_bytes());
        image[20..24].copy_from_slice(&((commands - 16) as u32).to_le_bytes());
    }
    let fileoff = u64::from_le_bytes(image[link + 40..link + 48].try_into().unwrap());
    let size = (image.len() as u64).checked_sub(fileoff).ok_or(invalid)? + extra as u64;
    image[link + 48..link + 56].copy_from_slice(&size.to_le_bytes());
    image[link + 32..link + 40].copy_from_slice(&size.next_multiple_of(16384).to_le_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognize_split_locator_and_reject_unrelated_files() {
        let path = env::temp_dir().join(format!("xtx-output-{}", uuid::Uuid::new_v4()));
        let mut data = vec![0; 65536 - 7];
        let start = data.len() + 128;
        let mut slot = launcher::template(launcher::TARGET, false);
        slot[64..72].copy_from_slice(&(start as u64).to_le_bytes());
        slot[72..80].copy_from_slice(&8u64.to_le_bytes());
        data.extend_from_slice(&slot);
        fs::write(&path, &data).unwrap();
        assert!(!packaged_output(&path).unwrap());
        data.extend_from_slice(b"12345678");
        fs::write(&path, &data).unwrap();
        assert!(packaged_output(&path).unwrap());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn macho_moves_the_end_of_linkedit_past_the_payload() {
        let mut image = vec![0u8; 512];
        for (at, field) in [
            (0, 0xfeedfacfu32),
            (16, 2),
            (20, 88),
            (32, 0x19),
            (36, 72),
            (72, 256),
            (104, 0x1d),
            (108, 16),
            (112, 400),
            (116, 112),
        ] {
            image[at..at + 4].copy_from_slice(&field.to_le_bytes());
        }
        image[40..50].copy_from_slice(b"__LINKEDIT");
        prepare_macho(&mut image, 64).unwrap();
        assert_eq!(image.len(), 400);
        assert_eq!(image[16], 1);
        assert_eq!(image[20], 72);
        assert_eq!(&image[80..88], &208u64.to_le_bytes());
        assert_eq!(&image[104..120], &[0; 16]);
        assert!(prepare_macho(&mut vec![0; 32], 32).is_err());
    }
}

#[cfg(windows)]
fn set_resources(file: &Path, options: &Windows) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{
        BeginUpdateResourceW, EndUpdateResourceW, UpdateResourceW,
    };
    let level = options.execution_level.as_deref().unwrap_or("asInvoker");
    let manifest = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="{level}" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
</assembly>"#
    );
    let version = options.version()?;
    let mut images = Vec::new();
    let mut group = Vec::new();
    let data;
    if let Some(path) = &options.icon {
        data = fs::read(path).map_err(|e| format!("cannot read icon: {e}"))?;
        if data.len() < 6 || data[..4] != [0, 0, 1, 0] {
            return Err("expected Windows ICO file".into());
        }
        let count = u16::from_le_bytes([data[4], data[5]]) as usize;
        if count == 0 || count > 256 || data.len() < 6 + 16 * count {
            return Err("invalid ICO directory".into());
        }
        group.extend_from_slice(&data[..6]);
        for (n, entry) in data[6..6 + 16 * count].chunks_exact(16).enumerate() {
            let size = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
            let offset = u32::from_le_bytes(entry[12..].try_into().unwrap()) as usize;
            if size == 0 || offset < 6 + 16 * count {
                return Err("invalid ICO image".into());
            }
            images.push(
                data.get(offset..offset.checked_add(size).ok_or("invalid ICO range")?)
                    .ok_or("truncated ICO image")?,
            );
            group.extend_from_slice(&entry[..12]);
            group.extend_from_slice(&((n + 1) as u16).to_le_bytes());
        }
    }
    let name: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: NUL-terminated path, MAKEINTRESOURCE identifiers, bounded
    // byte slices live through EndUpdateResourceW. Only the build copy changes.
    unsafe {
        let handle = BeginUpdateResourceW(name.as_ptr(), 0);
        if handle.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let update = |ty: usize, id: usize, bytes: &[u8]| {
            UpdateResourceW(
                handle,
                ty as *const u16,
                id as *const u16,
                0,
                bytes.as_ptr().cast(),
                bytes.len() as u32,
            ) != 0
        };
        let ok = images
            .iter()
            .enumerate()
            .all(|(i, img)| update(3, i + 1, img))
            && (images.is_empty() || update(14, 1, &group))
            && update(24, 1, manifest.as_bytes())
            && (version.is_empty() || update(16, 1, &version));
        if EndUpdateResourceW(handle, (!ok) as i32) == 0 || !ok {
            return Err(format!(
                "cannot set Windows resources: {}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}
