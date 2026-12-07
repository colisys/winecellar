use std::path::Path;

use crate::error::{IoContext, Result};
use crate::formula::{RegistryEntry, RegistryValueType};
use crate::settings::WinArch;
use crate::wine::{self, WineInstall};

pub fn build_reg_text(entries: &[RegistryEntry]) -> String {
    let mut groups: Vec<(String, Vec<&RegistryEntry>)> = Vec::new();
    for entry in entries {
        let key = normalize_key(&entry.key);
        if let Some(group) = groups.iter_mut().find(|(k, _)| *k == key) {
            group.1.push(entry);
        } else {
            groups.push((key, vec![entry]));
        }
    }

    let mut out = String::from("Windows Registry Editor Version 5.00\r\n\r\n");
    for (key, values) in groups {
        out.push('[');
        out.push_str(&key);
        out.push_str("]\r\n");
        for value in values {
            match value.value_type {
                RegistryValueType::String => {
                    out.push('"');
                    out.push_str(&escape_name(&value.name));
                    out.push_str("\"=\"");
                    out.push_str(&escape_string(&value.value));
                    out.push_str("\"\r\n");
                }
                RegistryValueType::Dword => {
                    let parsed = value
                        .value
                        .trim()
                        .strip_prefix("0x")
                        .and_then(|v| u32::from_str_radix(v, 16).ok())
                        .or_else(|| value.value.trim().parse::<u32>().ok())
                        .unwrap_or(0);
                    out.push('"');
                    out.push_str(&escape_name(&value.name));
                    out.push_str("\"=dword:");
                    out.push_str(&format!("{parsed:08x}"));
                    out.push_str("\r\n");
                }
            }
        }
        out.push_str("\r\n");
    }
    out
}

pub fn apply_registry(
    install: &WineInstall,
    prefix: &Path,
    arch: WinArch,
    entries: &[RegistryEntry],
    work_dir: &Path,
) -> Result<()> {
    if entries.is_empty() {
        return Ok(());
    }
    let text = build_reg_text(entries);
    let file = work_dir.join("winecellar-registry.reg");
    // UTF-16LE with BOM is what regedit expects for non-ASCII values.
    let mut bytes = Vec::with_capacity(2 + text.len() * 2);
    bytes.extend_from_slice(&[0xFF, 0xFE]);
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(&file, bytes).at(&file)?;
    wine::regedit(install, prefix, arch, &file)
}

fn normalize_key(key: &str) -> String {
    let key = key.replace('/', "\\");
    let mut parts = key.splitn(2, '\\');
    let upper = parts.next().unwrap_or("").to_ascii_uppercase();
    let root = match upper.as_str() {
        "HKCU" | "HKEY_CURRENT_USER" => "HKEY_CURRENT_USER",
        "HKLM" | "HKEY_LOCAL_MACHINE" => "HKEY_LOCAL_MACHINE",
        "HKCR" | "HKEY_CLASSES_ROOT" => "HKEY_CLASSES_ROOT",
        "HKU" | "HKEY_USERS" => "HKEY_USERS",
        "HKCC" | "HKEY_CURRENT_CONFIG" => "HKEY_CURRENT_CONFIG",
        other => other,
    };
    match parts.next() {
        Some(rest) => format!("{root}\\{rest}"),
        None => root.to_string(),
    }
}

fn escape_name(name: &str) -> String {
    name.replace('\\', "\\\\").replace('"', "\\\"")
}

fn escape_string(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\r', "")
        .replace('\n', "\\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reg_text_expands_hkcu_and_types() {
        let entries = vec![
            RegistryEntry {
                key: "HKCU\\Software\\Wine\\DllOverrides".into(),
                name: "ddraw".into(),
                value: "native".into(),
                value_type: RegistryValueType::String,
            },
            RegistryEntry {
                key: "HKCU\\Software\\Wine".into(),
                name: "Flag".into(),
                value: "1".into(),
                value_type: RegistryValueType::Dword,
            },
        ];
        let text = build_reg_text(&entries);
        assert!(text.contains("[HKEY_CURRENT_USER\\Software\\Wine\\DllOverrides]"));
        assert!(text.contains("\"ddraw\"=\"native\""));
        assert!(text.contains("\"Flag\"=dword:00000001"));
    }
}
