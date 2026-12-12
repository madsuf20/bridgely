//! The desktop wallpaper, downscaled to a JPEG for the phone.
use anyhow::{Result, bail};
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};

pub fn path() -> Option<std::path::PathBuf> {
    let mut buf = [0u16; 520];
    unsafe {
        SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, Some(buf.as_mut_ptr().cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).ok()?;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let p = String::from_utf16_lossy(&buf[..end]);
    (!p.is_empty()).then(|| p.into())
}

pub fn jpeg(max: u32) -> Result<Vec<u8>> {
    let Some(p) = path() else { bail!("tidak ada wallpaper") };
    let img = image::open(p)?.thumbnail(max, max).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80).encode_image(&img)?;
    Ok(out)
}
