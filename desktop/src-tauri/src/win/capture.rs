//! PC screen for the phone (remote desktop): GDI capture of the primary screen, scaled and
//! JPEG-encoded, with the mouse cursor drawn in.
use anyhow::{Result, bail};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN,
};

pub fn screen_size() -> (u32, u32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN) as u32, GetSystemMetrics(SM_CYSCREEN) as u32) }
}

/// The capture size that fits `max` on the long side, with even dimensions.
pub fn fit(w: u32, h: u32, max: u32) -> (u32, u32) {
    let scale = (max as f64 / w.max(h) as f64).min(1.0);
    (((w as f64 * scale) as u32) & !1, ((h as f64 * scale) as u32) & !1)
}

pub struct Grabber {
    src_w: i32,
    src_h: i32,
    w: i32,
    h: i32,
    screen: HDC,
    mem: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bgra: Vec<u8>,
}

impl Grabber {
    pub fn new(max: u32) -> Result<Grabber> {
        let (sw, sh) = screen_size();
        let (w, h) = fit(sw, sh, max);
        if w == 0 || h == 0 {
            bail!("layar tidak terbaca");
        }
        unsafe {
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let bmp = CreateCompatibleBitmap(screen, w as i32, h as i32);
            let old = SelectObject(mem, bmp.into());
            SetStretchBltMode(mem, HALFTONE);
            Ok(Grabber { src_w: sw as i32, src_h: sh as i32, w: w as i32, h: h as i32, screen, mem, bmp, old, bgra: vec![0; (w * h * 4) as usize] })
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.w as u32, self.h as u32)
    }

    pub fn jpeg(&mut self, quality: u8) -> Result<Vec<u8>> {
        unsafe {
            StretchBlt(self.mem, 0, 0, self.w, self.h, Some(self.screen), 0, 0, self.src_w, self.src_h, SRCCOPY | CAPTUREBLT).ok()?;
            let mut ci = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
            if GetCursorInfo(&mut ci).is_ok() && ci.flags == CURSOR_SHOWING {
                let POINT { x, y } = ci.ptScreenPos;
                let (sx, sy) = (x * self.w / self.src_w, y * self.h / self.src_h);
                let _ = DrawIconEx(self.mem, sx, sy, ci.hCursor.into(), 0, 0, 0, None, DI_NORMAL);
            }
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: self.w,
                    biHeight: -self.h, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            if GetDIBits(self.mem, self.bmp, 0, self.h as u32, Some(self.bgra.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS) == 0 {
                bail!("GetDIBits gagal");
            }
        }
        let rgb: Vec<u8> = self.bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
        let mut out = Vec::with_capacity(rgb.len() / 8);
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality).encode(&rgb, self.w as u32, self.h as u32, image::ExtendedColorType::Rgb8)?;
        Ok(out)
    }
}

impl Drop for Grabber {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.mem);
            ReleaseDC(None, self.screen);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn fit_keeps_aspect_and_even_sizes() {
        assert_eq!(super::fit(1920, 1200, 1280), (1280, 800));
        assert_eq!(super::fit(1366, 768, 1280), (1280, 718));
        assert_eq!(super::fit(800, 600, 1280), (800, 600));
    }

    #[test]
    fn grabs_a_jpeg() {
        let mut g = super::Grabber::new(640).unwrap();
        let j = g.jpeg(60).unwrap();
        assert_eq!(&j[..2], &[0xFF, 0xD8]);
    }
}
