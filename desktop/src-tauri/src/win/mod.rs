//! Windows integrations. Everything here talks to Win32 / WinRT through the `windows` crate.
pub mod autostart;
pub mod capture;
pub mod clipboard;
pub mod dpapi;
pub mod input;
pub mod media;
pub mod power;
pub mod toast;
pub mod wallpaper;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn lock_workstation() -> bool {
    unsafe { windows::Win32::System::Shutdown::LockWorkStation().is_ok() }
}

/// WinRT calls from background threads need the process in the multithreaded apartment.
pub fn init_mta() {
    unsafe {
        let _ = windows::Win32::System::Com::CoIncrementMTAUsage();
    }
}
