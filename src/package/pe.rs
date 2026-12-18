use super::Result;
use std::path::PathBuf;
#[derive(Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Windows {
    pub subsystem: Option<String>,
    pub execution_level: Option<String>,
    pub icon: Option<PathBuf>,
    product_name: Option<String>,
    company_name: Option<String>,
    file_version: Option<String>,
    product_version: Option<String>,
    description: Option<String>,
}

impl Windows {
    fn has_version(&self) -> bool {
        self.product_name.is_some()
            || self.company_name.is_some()
            || self.file_version.is_some()
            || self.product_version.is_some()
            || self.description.is_some()
    }
    pub fn apply(&self, image: &mut [u8]) -> Result<()> {
        if !matches!(
            self.execution_level.as_deref(),
            None | Some("asInvoker" | "highestAvailable" | "requireAdministrator")
        ) {
            return Err("invalid Windows executionLevel".into());
        }
        if !cfg!(windows) && (self.has_version() || self.execution_level.is_some()) {
            return Err("Windows resources require a Windows build host".into());
        }
        let subsystem: u16 = match self.subsystem.as_deref().unwrap_or("console") {
            "console" => 3,
            "windows" => 2,
            _ => return Err("subsystem must be console or windows".into()),
        };
        // Both PE32 and PE32+ place Subsystem at optional header offset 68.
        let invalid = "invalid Windows PE launcher";
        let offset =
            u32::from_le_bytes(image.get(0x3c..0x40).ok_or(invalid)?.try_into().unwrap()) as usize;
        let pe = image
            .get_mut(offset..)
            .filter(|s| s.len() >= 94)
            .ok_or(invalid)?;
        if &pe[..4] != b"PE\0\0" || !matches!(&pe[24..26], [11, 1] | [11, 2]) {
            return Err(invalid.into());
        }
        pe[92..94].copy_from_slice(&subsystem.to_le_bytes());
        Ok(())
    }

    #[cfg(windows)]
    pub fn version(&self) -> Result<Vec<u8>> {
        if !self.has_version() {
            return Ok(Vec::new());
        }
        fn numbers(value: &str) -> Result<[u32; 2]> {
            let mut digits = [0u16; 4];
            for (i, s) in value.split('.').enumerate() {
                if i >= 4 || !s.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(format!("invalid version {value}"));
                }
                digits[i] = s.parse().map_err(|_| format!("invalid version {value}"))?;
            }
            Ok([
                (digits[0] as u32) << 16 | digits[1] as u32,
                (digits[2] as u32) << 16 | digits[3] as u32,
            ])
        }
        let file = self.file_version.as_deref().unwrap_or("0.0.0.0");
        let product = self.product_version.as_deref().unwrap_or(file);
        let [fm, fl] = numbers(file)?;
        let [pm, pl] = numbers(product)?;
        let fixed = [
            0xfeef04bdu32,
            0x10000,
            fm,
            fl,
            pm,
            pl,
            0x3f,
            0,
            0x40004,
            1,
            0,
            0,
            0,
        ]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
        let mut strings = vec![];
        for (key, value) in [
            ("ProductName", self.product_name.as_deref()),
            ("CompanyName", self.company_name.as_deref()),
            ("FileDescription", self.description.as_deref()),
            ("FileVersion", Some(file)),
            ("ProductVersion", Some(product)),
        ] {
            if let Some(value) = value {
                if value.contains('\0') || value.len() > 32766 {
                    return Err(format!("invalid {key} resource"));
                }
                strings.push(block(key, true, &wide(value), vec![])?);
            }
        }
        let text = block("040904B0", true, &[], strings)?;
        let translation = block("Translation", false, &[9, 4, 176, 4], vec![])?;
        block(
            "VS_VERSION_INFO",
            false,
            &fixed,
            vec![
                block("StringFileInfo", true, &[], vec![text])?,
                block("VarFileInfo", true, &[], vec![translation])?,
            ],
        )
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

// VERSIONINFO children begin on DWORD boundaries. Text lengths are UTF-16
// code units, while binary lengths and total block sizes are bytes.
#[cfg(windows)]
fn block(key: &str, text: bool, value: &[u8], children: Vec<Vec<u8>>) -> Result<Vec<u8>> {
    let mut out = vec![0, 0];
    let len = if text { value.len() / 2 } else { value.len() };
    out.extend((len as u16).to_le_bytes());
    out.extend((text as u16).to_le_bytes());
    out.extend(wide(key));
    out.resize(out.len().next_multiple_of(4), 0);
    out.extend(value);
    for child in children {
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend(child);
    }
    let len = u16::try_from(out.len()).map_err(|_| "VERSIONINFO exceeds 65535 bytes")?;
    out[..2].copy_from_slice(&len.to_le_bytes());
    Ok(out)
}
