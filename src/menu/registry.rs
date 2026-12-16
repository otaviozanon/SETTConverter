// Raw HKCU registry access for the context menu.

use anyhow::{Result, bail};
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegOpenKeyExW, RegSetValueExW,
};

use crate::win::wide;

pub(super) const ROOT: &str = "SETTConverter";
pub(super) const FOLDER_KEY: &str = "Software\\Classes\\Directory\\shell\\SETTConverter";
pub(super) const BACKGROUND_KEY: &str =
    "Software\\Classes\\Directory\\Background\\shell\\SETTConverter";
/// Language the labels were written in, stored on every base key.
pub(super) const LANG_VALUE: &str = "SETTLang";
/// Points Explorer at this verb's `shell` subkey; Windows 11 25H2 no longer
/// builds the cascade from an empty `SubCommands` value.
pub(super) const EXTENDED_VALUE: &str = "ExtendedSubCommandsKey";
/// ECF_SEPARATORBEFORE: draws a separator above the entry.
const SEPARATOR_BEFORE: u32 = 0x20;

pub(super) fn read_string(key: &str, name: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{REG_SZ, RegQueryValueExW};
    let key_w = wide(key);
    let name_w = wide(name);
    unsafe {
        let mut handle: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, key_w.as_ptr(), 0, KEY_READ, &mut handle)
            != ERROR_SUCCESS
        {
            return None;
        }
        let mut kind = REG_SZ;
        let mut size = 0u32;
        let status = RegQueryValueExW(
            handle,
            name_w.as_ptr(),
            std::ptr::null_mut(),
            &mut kind,
            std::ptr::null_mut(),
            &mut size,
        );
        if status != ERROR_SUCCESS || size < 4 {
            RegCloseKey(handle);
            return None;
        }
        let mut buffer = vec![0u16; (size / 2) as usize];
        let status = RegQueryValueExW(
            handle,
            name_w.as_ptr(),
            std::ptr::null_mut(),
            &mut kind,
            buffer.as_mut_ptr() as *mut u8,
            &mut size,
        );
        RegCloseKey(handle);
        if status != ERROR_SUCCESS {
            return None;
        }
        buffer.truncate(buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len()));
        Some(String::from_utf16_lossy(&buffer))
    }
}

pub(super) fn write_base(key: &str, exe: &str, lang: &str) -> Result<()> {
    set_string(key, "MUIVerb", ROOT)?;
    set_string(key, "Icon", exe)?;
    set_string(key, LANG_VALUE, lang)?;
    set_string(key, EXTENDED_VALUE, extended_path(key))
}

/// HKCR merges HKCU\Software\Classes, so the path is relative to that root.
fn extended_path(key: &str) -> &str {
    key.strip_prefix("Software\\Classes\\").unwrap_or(key)
}

pub(super) fn write_command(key: &str, label: &str, command: &str) -> Result<()> {
    let child = format!("{key}\\shell\\{label}");
    set_string(&child, "MUIVerb", label)?;
    set_string(&format!("{child}\\command"), "", command)
}

/// Last entry of the submenu: subkeys sort by name, the label comes from MUIVerb.
pub(super) fn write_last_command(key: &str, name: &str, label: &str, command: &str) -> Result<()> {
    let child = format!("{key}\\shell\\{name}");
    set_string(&child, "MUIVerb", label)?;
    set_value(
        &child,
        "CommandFlags",
        REG_DWORD,
        &SEPARATOR_BEFORE.to_le_bytes(),
    )?;
    set_string(&format!("{child}\\command"), "", command)
}

fn set_string(key: &str, name: &str, value: &str) -> Result<()> {
    let value_w = wide(value);
    let bytes: Vec<u8> = value_w.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    set_value(key, name, REG_SZ, &bytes)
}

fn set_value(key: &str, name: &str, kind: u32, data: &[u8]) -> Result<()> {
    let key_w = wide(key);
    let name_w = wide(name);
    unsafe {
        let mut handle: HKEY = std::ptr::null_mut();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            key_w.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            std::ptr::null(),
            &mut handle,
            std::ptr::null_mut(),
        );
        if status != ERROR_SUCCESS {
            bail!("RegCreateKeyExW({key}) falhou: {status}");
        }
        let status = RegSetValueExW(
            handle,
            name_w.as_ptr(),
            0,
            kind,
            data.as_ptr(),
            data.len() as u32,
        );
        RegCloseKey(handle);
        if status != ERROR_SUCCESS {
            bail!("RegSetValueExW({key}\\{name}) falhou: {status}");
        }
    }
    Ok(())
}

pub(super) fn delete_tree(key: &str) {
    let key_w = wide(key);
    unsafe {
        RegDeleteTreeW(HKEY_CURRENT_USER, key_w.as_ptr());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extended_path_is_relative_to_classes() {
        assert_eq!(
            extended_path("Software\\Classes\\SystemFileAssociations\\.png\\shell\\SETTConverter"),
            "SystemFileAssociations\\.png\\shell\\SETTConverter"
        );
        assert_eq!(extended_path(FOLDER_KEY), "Directory\\shell\\SETTConverter");
        assert_eq!(
            extended_path(BACKGROUND_KEY),
            "Directory\\Background\\shell\\SETTConverter"
        );
    }
}
