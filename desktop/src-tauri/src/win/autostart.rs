//! Start with Windows: a value under HKCU\...\Run.
use anyhow::Result;
use windows::Win32::System::Registry::*;
use windows::core::PCWSTR;

use super::wide;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "Bridgely";

pub fn set(on: bool) -> Result<()> {
    unsafe {
        let mut key = HKEY::default();
        RegCreateKeyExW(HKEY_CURRENT_USER, PCWSTR(wide(RUN).as_ptr()), None, None, REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut key, None).ok()?;
        let res = if on {
            let cmd = format!("\"{}\" --minimized", std::env::current_exe()?.display());
            let data: Vec<u8> = wide(&cmd).iter().flat_map(|c| c.to_le_bytes()).collect();
            RegSetValueExW(key, PCWSTR(wide(NAME).as_ptr()), None, REG_SZ, Some(&data)).ok()
        } else {
            let r = RegDeleteValueW(key, PCWSTR(wide(NAME).as_ptr()));
            if r == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND { Ok(()) } else { r.ok() }
        };
        let _ = RegCloseKey(key);
        Ok(res?)
    }
}
