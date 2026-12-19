//! Validate the actual PE export directory, never just a matching byte sequence.
use super::{TARGET, architecture, runtime_info, runtime_template};
use object::{
    LittleEndian as LE, pe,
    read::{
        ReadRef,
        pe::{ExportTarget, ImageNtHeaders, NativePeFile},
    },
};
use std::collections::HashMap;

const HOST_API: &[&str] = &[
    "luauxtx_abi_version",
    "luauxtx_init",
    "luauxtx_load_bundle",
    "luauxtx_execute",
    "luauxtx_last_error",
    "luauxtx_shutdown",
];
const QUERIES: &[&str] = &[
    "luauxtx_runtime_version",
    "luauxtx_luau_version",
    "luauxtx_bundle_version",
    "luauxtx_bytecode_version",
    "luauxtx_bytecode_type_version",
];

pub fn inspect<'a, R: ReadRef<'a>>(data: R) -> Result<Option<String>, String> {
    let file = NativePeFile::parse(data)
        .map_err(|e| format!("invalid PE or incompatible runtime architecture: {e}"))?;
    let header = file.nt_headers().file_header();
    if !header.characteristics.get(LE).contains(pe::IMAGE_FILE_DLL) {
        return Err("not a PE DLL".into());
    }
    let machine = header.machine.get(LE);
    if !matches!(
        (architecture(), machine),
        ("x64", pe::IMAGE_FILE_MACHINE_AMD64)
            | ("arm64", pe::IMAGE_FILE_MACHINE_ARM64)
            | ("x86", pe::IMAGE_FILE_MACHINE_I386)
    ) {
        return Err(format!(
            "incompatible runtime architecture, expected {}",
            architecture()
        ));
    }
    let table = file
        .export_table()
        .map_err(|e| e.to_string())?
        .ok_or("missing PE exports")?;
    let sections = file.section_table();
    let mut exports = HashMap::new();
    for (ptr, index) in table.name_iter() {
        let name = table.name_from_pointer(ptr).map_err(|e| e.to_string())?;
        if !name.starts_with(b"luauxtx_") {
            continue;
        }
        let name = std::str::from_utf8(name).map_err(|e| e.to_string())?;
        let ExportTarget::Address(addr) =
            table.target_by_index(index).map_err(|e| e.to_string())?
        else {
            return Err(format!("forwarded runtime export {name}"));
        };
        let section = sections
            .section_containing(addr)
            .ok_or("invalid runtime export address")?;
        let (offset, len) = section
            .pe_file_range_at(addr)
            .ok_or("missing runtime export data")?;
        let code = section
            .characteristics
            .get(LE)
            .contains(pe::IMAGE_SCN_MEM_EXECUTE);
        if exports.insert(name, (offset, len, code)).is_some() {
            return Err(format!("duplicate export {name}"));
        }
    }
    let require = |name: &str| match exports.get(name) {
        Some((_, _, true)) => Ok(()),
        _ => Err(format!("missing required function export {name}")),
    };
    let bytes = |name: &str, size: usize| -> Result<&'a [u8], String> {
        let &(offset, len, false) = exports
            .get(name)
            .ok_or_else(|| format!("missing runtime marker {name}"))?
        else {
            return Err(format!("invalid runtime marker {name}"));
        };
        if (len as usize) < size {
            return Err(format!("short runtime marker {name}"));
        }
        data.read_bytes_at(offset.into(), size as u64)
            .map_err(|_| format!("truncated runtime marker {name}"))
    };
    for name in HOST_API {
        require(name)?;
    }
    let marker = runtime_template(TARGET);
    if bytes("luauxtx_runtime_template_v1", marker.len())? != marker {
        return Err(format!(
            "incompatible runtime target or Luau revision for {TARGET}"
        ));
    }
    if !exports.contains_key("luauxtx_runtime_info_v1")
        && !QUERIES.iter().any(|name| exports.contains_key(name))
    {
        // Original v1 DLLs have the exact target/revision marker and the
        // original host API. Their load_bundle performs the final check.
        return Ok(None);
    }
    for name in QUERIES {
        require(name)?;
    }
    let expected = runtime_info();
    let info = bytes("luauxtx_runtime_info_v1", expected.len())?;
    if info[..16] != expected[..16] {
        return Err("invalid runtime compatibility record".into());
    }
    if info[16..20] != expected[16..20] {
        return Err("incompatible shared runtime ABI".into());
    }
    if info[20..24] != expected[20..24] {
        return Err("incompatible bundle format".into());
    }
    if info[24..26] != expected[24..26] {
        return Err("incompatible Luau bytecode".into());
    }
    let release = std::ffi::CStr::from_bytes_until_nul(&info[26..])
        .map_err(|e| e.to_string())?
        .to_str()
        .map_err(|e| e.to_string())?;
    if release.is_empty() {
        return Err("missing runtime release".into());
    }
    Ok(Some(release.to_owned()))
}
