//! PC screen for the phone (remote desktop): the primary screen with the mouse cursor drawn in,
//! scaled to fit. DXGI desktop duplication when it can (the GPU hands over only changed frames,
//! a few ms each); GDI otherwise (remote sessions, a scaled picture), which costs ~60 ms a frame.
//! Encoded as H.264 (win::h264), JPEG when no encoder is available.
use anyhow::{Context, Result, bail};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN,
};
use windows::core::Interface;

pub fn screen_size() -> (u32, u32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN) as u32, GetSystemMetrics(SM_CYSCREEN) as u32) }
}

/// The capture size that fits `max` on the long side, with even dimensions.
pub fn fit(w: u32, h: u32, max: u32) -> (u32, u32) {
    let scale = (max as f64 / w.max(h) as f64).min(1.0);
    (((w as f64 * scale) as u32) & !1, ((h as f64 * scale) as u32) & !1)
}

/// Desktop duplication of the primary output.
struct Dupl {
    ctx: ID3D11DeviceContext,
    dup: IDXGIOutputDuplication,
    staging: ID3D11Texture2D,
}

impl Dupl {
    fn new(w: u32, h: u32) -> Result<Dupl> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            // the output at (0,0) is the primary screen; on hybrid laptops it hangs off the iGPU
            for a in 0.. {
                let Ok(adapter) = factory.EnumAdapters1(a) else { break };
                for o in 0.. {
                    let Ok(output) = adapter.EnumOutputs(o) else { break };
                    let d = output.GetDesc()?;
                    if !d.AttachedToDesktop.as_bool() || d.DesktopCoordinates.left != 0 || d.DesktopCoordinates.top != 0 {
                        continue;
                    }
                    let mut dev = None;
                    let mut ctx = None;
                    D3D11CreateDevice(&adapter, D3D_DRIVER_TYPE_UNKNOWN, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?;
                    let (dev, ctx) = (dev.context("d3d11")?, ctx.context("d3d11")?);
                    let dup = output.cast::<IDXGIOutput1>()?.DuplicateOutput(&dev)?;
                    let mode = dup.GetDesc().ModeDesc;
                    if (mode.Width, mode.Height) != (w, h) {
                        bail!("layar diputar atau ukurannya lain ({}x{})", mode.Width, mode.Height);
                    }
                    let desc = D3D11_TEXTURE2D_DESC {
                        Width: w,
                        Height: h,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Usage: D3D11_USAGE_STAGING,
                        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                        ..Default::default()
                    };
                    let mut staging = None;
                    dev.CreateTexture2D(&desc, None, Some(&mut staging))?;
                    return Ok(Dupl { ctx, dup, staging: staging.context("staging")? });
                }
            }
            bail!("layar utama tidak ditemukan")
        }
    }

    /// Copies a new frame into `dst` (rows of `w * 4` bytes); false if nothing changed in `wait_ms`.
    fn frame(&mut self, wait_ms: u32, dst: &mut [u8], w: usize, h: usize) -> Result<bool> {
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res = None;
            match self.dup.AcquireNextFrame(wait_ms, &mut info, &mut res) {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
                Err(e) => return Err(e.into()),
            }
            let copied = (|| -> Result<()> {
                let tex: ID3D11Texture2D = res.context("frame")?.cast()?;
                self.ctx.CopyResource(&self.staging, &tex);
                Ok(())
            })();
            let _ = self.dup.ReleaseFrame();
            copied?;
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let src = std::slice::from_raw_parts(map.pData as *const u8, map.RowPitch as usize * h);
            for y in 0..h {
                dst[y * w * 4..(y + 1) * w * 4].copy_from_slice(&src[y * map.RowPitch as usize..][..w * 4]);
            }
            self.ctx.Unmap(&self.staging, 0);
            Ok(true)
        }
    }
}

pub struct Grabber {
    src_w: i32,
    src_h: i32,
    w: i32,
    h: i32,
    screen: HDC,
    mem: HDC,
    /// DIB section selected into `mem`: the picture, readable in place
    bmp: HBITMAP,
    bits: *mut u8,
    old: HGDIOBJ,
    dupl: Option<Dupl>,
}

// the GDI handles and the DIB are used from one thread at a time
unsafe impl Send for Grabber {}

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
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32), // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old = SelectObject(mem, bmp.into());
            SetStretchBltMode(mem, HALFTONE);
            // shortcut: duplication only at the screen's own size; a scaled picture (screens above 1920) goes through GDI, scale on the GPU if that matters
            let dupl = if (w, h) == (sw, sh) { Dupl::new(w, h).map_err(|e| eprintln!("desktop duplication: {e:#}")).ok() } else { None };
            Ok(Grabber { src_w: sw as i32, src_h: sh as i32, w: w as i32, h: h as i32, screen, mem, bmp, bits: bits.cast(), old, dupl })
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.w as u32, self.h as u32)
    }

    pub fn uses_gpu(&self) -> bool {
        self.dupl.is_some()
    }

    /// The current picture, top-down BGRA rows of `size().0 * 4` bytes.
    pub fn pixels(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.bits, (self.w * self.h * 4) as usize) }
    }

    /// Takes a new picture into `pixels()`. With duplication this waits up to `wait_ms` for the
    /// screen to change and returns false if it didn't; GDI always takes one and returns true.
    pub fn grab(&mut self, wait_ms: u32) -> Result<bool> {
        let (w, h) = (self.w as usize, self.h as usize);
        if let Some(d) = self.dupl.as_mut() {
            let dst = unsafe { std::slice::from_raw_parts_mut(self.bits, w * h * 4) };
            match d.frame(wait_ms, dst, w, h) {
                Ok(false) => return Ok(false),
                Ok(true) => {
                    self.draw_cursor();
                    return Ok(true);
                }
                // desktop switch (UAC, lock screen), mode change: start over, GDI meanwhile
                Err(e) => {
                    eprintln!("desktop duplication lost: {e:#}");
                    self.dupl = Dupl::new(w as u32, h as u32).ok();
                }
            }
        }
        unsafe {
            if (self.w, self.h) == (self.src_w, self.src_h) {
                BitBlt(self.mem, 0, 0, self.w, self.h, Some(self.screen), 0, 0, SRCCOPY)?;
            } else {
                StretchBlt(self.mem, 0, 0, self.w, self.h, Some(self.screen), 0, 0, self.src_w, self.src_h, SRCCOPY).ok()?;
            }
        }
        self.draw_cursor();
        Ok(true)
    }

    fn draw_cursor(&mut self) {
        unsafe {
            let mut ci = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
            if GetCursorInfo(&mut ci).is_ok() && ci.flags == CURSOR_SHOWING {
                let POINT { x, y } = ci.ptScreenPos;
                let (sx, sy) = (x * self.w / self.src_w, y * self.h / self.src_h);
                let _ = DrawIconEx(self.mem, sx, sy, ci.hCursor.into(), 0, 0, 0, None, DI_NORMAL);
            }
            // GDI may batch: make sure the bits are written before they are read
            let _ = GdiFlush();
        }
    }

    pub fn jpeg(&mut self, quality: u8) -> Result<Vec<u8>> {
        self.grab(0)?;
        let rgb: Vec<u8> = self.pixels().chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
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

    /// cargo test --release -p bridgely-windows bench_capture -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_capture() {
        crate::win::init_mta();
        let mut g = super::Grabber::new(1920).unwrap();
        let (w, h) = g.size();
        let mut enc = crate::win::h264::Encoder::new(w, h, 30, 6_000_000).unwrap();
        let n = 60;
        let (mut tg, mut te, mut fresh) = (0f64, 0f64, 0);
        for _ in 0..n {
            let t = std::time::Instant::now();
            fresh += g.grab(33).unwrap() as u32;
            tg += t.elapsed().as_secs_f64();
            let t = std::time::Instant::now();
            enc.encode(g.pixels(), false).unwrap();
            te += t.elapsed().as_secs_f64();
        }
        eprintln!(
            "{w}x{h} gpu={}: grab {:.1} ms (incl. waiting for change; {fresh}/{n} new), encode {:.1} ms per frame",
            g.uses_gpu(),
            tg * 1e3 / n as f64,
            te * 1e3 / n as f64
        );
    }
}
