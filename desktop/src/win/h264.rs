//! H.264 with the codecs that ship with Windows (Media Foundation): the phone's screen is decoded
//! here, the PC's screen is encoded for the phone. Using Windows' own codecs means no codec code
//! of ours to license and the decoder may use the GPU. Both run synchronously on the calling
//! thread, which must have COM initialized (win::init_mta).
use anyhow::{Context, Result, bail};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, Interface};

/// MF_VERSION (MF_SDK_VERSION << 16 | MF_API_VERSION)
const MF_VERSION: u32 = 0x0002_0070;

fn startup() -> Result<()> {
    // reference counted: every decoder/encoder keeps one, released on drop
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).context("Media Foundation tidak tersedia") }
}

fn pack(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | lo as u64
}

fn video_type(subtype: &GUID, w: u32, h: u32, fps: u32) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        if w > 0 {
            t.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h))?;
            t.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        }
        Ok(t)
    }
}

fn sample(data: &[u8], time: i64) -> Result<IMFSample> {
    unsafe {
        let buf = MFCreateMemoryBuffer(data.len() as u32)?;
        let mut p = std::ptr::null_mut();
        buf.Lock(&mut p, None, None)?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        buf.Unlock()?;
        buf.SetCurrentLength(data.len() as u32)?;
        let s = MFCreateSample()?;
        s.AddBuffer(&buf)?;
        s.SetSampleTime(time)?;
        Ok(s)
    }
}

fn with_bytes<R>(s: &IMFSample, f: impl FnOnce(&[u8]) -> R) -> Result<R> {
    unsafe {
        let buf = s.ConvertToContiguousBuffer()?;
        let mut p = std::ptr::null_mut();
        let mut len = 0;
        buf.Lock(&mut p, None, Some(&mut len))?;
        let r = f(std::slice::from_raw_parts(p, len as usize));
        buf.Unlock()?;
        Ok(r)
    }
}

enum Out {
    Sample(IMFSample),
    NeedInput,
    StreamChange,
}

/// One ProcessOutput call, giving the MFT a sample of its own size when it doesn't make one.
fn pull(mft: &IMFTransform) -> Result<Out> {
    unsafe {
        let info = mft.GetOutputStreamInfo(0)?;
        let own = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32 != 0;
        let given = if own {
            None
        } else {
            let s = MFCreateSample()?;
            s.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(1))?)?;
            Some(s)
        };
        let mut out = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: std::mem::ManuallyDrop::new(given), dwStatus: 0, pEvents: std::mem::ManuallyDrop::new(None) }];
        let mut status = 0;
        let r = mft.ProcessOutput(0, &mut out, &mut status);
        let sample = std::mem::ManuallyDrop::take(&mut out[0].pSample);
        drop(std::mem::ManuallyDrop::take(&mut out[0].pEvents));
        match r {
            Ok(()) => Ok(sample.map(Out::Sample).unwrap_or(Out::NeedInput)),
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(Out::NeedInput),
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => Ok(Out::StreamChange),
            Err(e) => Err(e.into()),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// decoder

pub struct Decoder {
    mft: IMFTransform,
    /// output: NV12 rows of `stride` bytes, `alloc_h` rows of luma; the picture is `w` x `h`
    stride: u32,
    alloc_h: u32,
    w: u32,
    h: u32,
    time: i64,
}

impl Decoder {
    pub fn new() -> Result<Decoder> {
        startup()?;
        unsafe {
            let mft: IMFTransform = CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER).context("decoder H.264 Windows")?;
            // show each frame as soon as it is decoded instead of buffering for reordering
            if let Ok(a) = mft.GetAttributes() {
                let _ = a.SetUINT32(&MF_LOW_LATENCY, 1);
            }
            mft.SetInputType(0, &video_type(&MFVideoFormat_H264, 0, 0, 0)?, 0)?;
            let mut d = Decoder { mft, stride: 0, alloc_h: 0, w: 0, h: 0, time: 0 };
            d.pick_output()?;
            d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(d)
        }
    }

    /// NV12 output, and the picture size the stream announced.
    fn pick_output(&mut self) -> Result<()> {
        unsafe {
            for i in 0.. {
                let t = self.mft.GetOutputAvailableType(0, i)?;
                if t.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                    continue;
                }
                self.mft.SetOutputType(0, &t, 0)?;
                let size = t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
                let (aw, ah) = ((size >> 32) as u32, size as u32);
                self.stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| s as i32).unwrap_or(aw as i32).unsigned_abs().max(aw);
                self.alloc_h = ah;
                (self.w, self.h) = (aw, ah);
                // coded size is padded to 16; the visible part is the aperture
                let mut ap = MFVideoArea::default();
                if t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, std::slice::from_raw_parts_mut((&raw mut ap).cast(), size_of::<MFVideoArea>()), None).is_ok() {
                    (self.w, self.h) = (ap.Area.cx as u32, ap.Area.cy as u32);
                }
                return Ok(());
            }
            unreachable!()
        }
    }

    /// Feeds one Annex-B access unit; returns the newest decoded picture as RGBA, if any.
    pub fn decode(&mut self, data: &[u8]) -> Result<Option<(Vec<u8>, u32, u32)>> {
        self.time += 1;
        let input = sample(data, self.time)?;
        let mut latest = None;
        loop {
            match unsafe { self.mft.ProcessInput(0, &input, 0) } {
                Ok(()) => break,
                // full: take what it has decoded first
                Err(e) if e.code() == MF_E_NOTACCEPTING => {
                    if !self.drain(&mut latest)? {
                        bail!("decoder H.264 macet");
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        self.drain(&mut latest)?;
        Ok(latest)
    }

    /// Pulls every finished picture; false if there was none.
    fn drain(&mut self, latest: &mut Option<(Vec<u8>, u32, u32)>) -> Result<bool> {
        let mut any = false;
        loop {
            match pull(&self.mft)? {
                Out::NeedInput => return Ok(any),
                Out::StreamChange => self.pick_output()?,
                Out::Sample(s) => {
                    any = true;
                    let (w, h, stride, ah) = (self.w, self.h, self.stride, self.alloc_h);
                    *latest = with_bytes(&s, |nv12| nv12_to_rgba(nv12, stride as usize, ah as usize, w as usize, h as usize))?.map(|px| (px, w, h));
                }
            }
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
        }
    }
}

/// BT.601 limited range, what phone encoders produce. None if the buffer is short.
pub fn nv12_to_rgba(nv12: &[u8], stride: usize, rows: usize, w: usize, h: usize) -> Option<Vec<u8>> {
    let uv_at = stride * rows;
    if w == 0 || h == 0 || nv12.len() < uv_at + stride * h.div_ceil(2) - (stride - w) {
        return None;
    }
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let yrow = &nv12[y * stride..];
        let uvrow = &nv12[uv_at + (y / 2) * stride..];
        let o = &mut out[y * w * 4..(y + 1) * w * 4];
        for x in 0..w {
            let c = (yrow[x] as i32 - 16).max(0) * 298;
            let d = uvrow[x & !1] as i32 - 128;
            let e = uvrow[(x & !1) + 1] as i32 - 128;
            let px = &mut o[x * 4..x * 4 + 4];
            px[0] = ((c + 409 * e + 128) >> 8).clamp(0, 255) as u8;
            px[1] = ((c - 100 * d - 208 * e + 128) >> 8).clamp(0, 255) as u8;
            px[2] = ((c + 516 * d + 128) >> 8).clamp(0, 255) as u8;
            px[3] = 255;
        }
    }
    Some(out)
}

/// BGRA (top-down, tightly packed) to NV12, BT.601 limited range. `w` and `h` are even.
/// Written over whole rows with iterators so the compiler can vectorize it (~3x the indexed loop).
pub fn bgra_to_nv12(bgra: &[u8], w: usize, h: usize, out: &mut Vec<u8>) {
    out.resize(w * h * 3 / 2, 0);
    let (luma, chroma) = out.split_at_mut(w * h);
    for (dst, src) in luma.chunks_exact_mut(w).zip(bgra.chunks_exact(w * 4)) {
        for (l, p) in dst.iter_mut().zip(src.chunks_exact(4)) {
            *l = (((66 * p[2] as u32 + 129 * p[1] as u32 + 25 * p[0] as u32 + 128) >> 8) + 16) as u8;
        }
    }
    for (dst, rows) in chroma.chunks_exact_mut(w).zip(bgra.chunks_exact(w * 8)) {
        let (top, bottom) = rows.split_at(w * 4);
        for ((uv, a), b) in dst.chunks_exact_mut(2).zip(top.chunks_exact(8)).zip(bottom.chunks_exact(8)) {
            // average of the 2x2 block
            let avg = |i: usize| (a[i] as i32 + a[i + 4] as i32 + b[i] as i32 + b[i + 4] as i32) / 4;
            let (bl, g, r) = (avg(0), avg(1), avg(2));
            uv[0] = (((-38 * r - 74 * g + 112 * bl + 128) >> 8) + 128) as u8;
            uv[1] = (((112 * r - 94 * g - 18 * bl + 128) >> 8) + 128) as u8;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// encoder

/// One encoded frame: Annex-B, with flags as in proto (FRAME_KEY, FRAME_CONFIG).
pub type Packet = (u8, Vec<u8>);

pub struct Encoder {
    mft: IMFTransform,
    codec: Option<ICodecAPI>,
    /// set for a hardware (asynchronous) MFT: it says by event when it wants input or has output
    events: Option<IMFMediaEventGenerator>,
    need_input: u32,
    w: u32,
    h: u32,
    fps: u32,
    frame: i64,
    nv12: Vec<u8>,
    config: Vec<u8>,
    pub hardware: bool,
}

/// The GPU's H.264 encoders (QuickSync, NVENC, AMF), best first.
fn hardware_encoders() -> Vec<IMFTransform> {
    unsafe {
        let input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_NV12 };
        let output = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
        let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut n = 0u32;
        if MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER, Some(&input), Some(&output), &mut list, &mut n).is_err() || list.is_null() {
            return Vec::new();
        }
        let acts = std::slice::from_raw_parts_mut(list, n as usize);
        let mfts = acts.iter().flatten().filter_map(|a| a.ActivateObject::<IMFTransform>().ok()).collect();
        for a in acts.iter_mut() {
            drop(a.take());
        }
        windows::Win32::System::Com::CoTaskMemFree(Some(list as *const _));
        mfts
    }
}

impl Encoder {
    /// A hardware encoder if the GPU has one that takes this format, else Microsoft's software one.
    pub fn new(w: u32, h: u32, fps: u32, bitrate: u32) -> Result<Encoder> {
        // held while choosing; each Encoder holds its own from setup on
        startup()?;
        let chosen = (|| {
            for mft in hardware_encoders() {
                match Encoder::setup(mft, w, h, fps, bitrate, true) {
                    Ok(e) => return Ok(e),
                    Err(e) => eprintln!("hardware H.264 encoder skipped: {e:#}"),
                }
            }
            let mft: IMFTransform = unsafe { CoCreateInstance(&CLSID_MSH264EncoderMFT, None, CLSCTX_INPROC_SERVER) }.context("encoder H.264 Windows")?;
            Encoder::setup(mft, w, h, fps, bitrate, false)
        })();
        unsafe {
            let _ = MFShutdown();
        }
        chosen
    }

    fn setup(mft: IMFTransform, w: u32, h: u32, fps: u32, bitrate: u32, hardware: bool) -> Result<Encoder> {
        unsafe {
            let events = if hardware {
                let a = mft.GetAttributes()?;
                a.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                a.SetUINT32(&MF_LOW_LATENCY, 1)?;
                Some(mft.cast::<IMFMediaEventGenerator>()?)
            } else {
                None
            };
            let out = video_type(&MFVideoFormat_H264, w, h, fps)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
            let codec = mft.cast::<ICodecAPI>().ok();
            // from here every Encoder, also one that fails below, releases this through Drop
            startup()?;
            let e = Encoder { mft, codec, events, need_input: 0, w, h, fps, frame: 0, nv12: Vec::new(), config: Vec::new(), hardware };
            e.mft.SetOutputType(0, &out, 0)?;
            e.mft.SetInputType(0, &video_type(&MFVideoFormat_NV12, w, h, fps)?, 0)?;
            if let Some(c) = &e.codec {
                // no frame reordering or lookahead: each frame leaves as soon as it is encoded
                let _ = c.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
                let _ = c.SetValue(&CODECAPI_AVEncMPVGOPSize, &VARIANT::from(fps * 2));
                if !hardware {
                    // the software encoder otherwise starts a thread (and buffers) per core
                    let _ = c.SetValue(&CODECAPI_AVEncNumWorkerThreads, &VARIANT::from(2u32));
                }
            }
            e.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            e.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(e)
        }
    }

    /// Encodes one BGRA picture of the encoder's size. A config packet precedes a keyframe whose
    /// SPS/PPS changed; `key` asks for a keyframe (after frames were dropped).
    pub fn encode(&mut self, bgra: &[u8], key: bool) -> Result<Vec<Packet>> {
        bgra_to_nv12(bgra, self.w as usize, self.h as usize, &mut self.nv12);
        if key {
            if let Some(c) = &self.codec {
                let _ = unsafe { c.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32)) };
            }
        }
        let duration = 10_000_000 / self.fps as i64;
        let input = sample(&self.nv12, self.frame * duration)?;
        unsafe { input.SetSampleDuration(duration)? };
        self.frame += 1;
        let mut packets = Vec::new();
        if self.events.is_none() {
            unsafe { self.mft.ProcessInput(0, &input, 0)? };
            loop {
                match pull(&self.mft)? {
                    Out::NeedInput => return Ok(packets),
                    Out::StreamChange => bail!("encoder H.264 mengganti format"),
                    Out::Sample(s) => self.packet(&s, &mut packets)?,
                }
            }
        }
        // hardware: wait (blocking) until it asks for input, collecting output meanwhile
        while self.need_input == 0 {
            self.event(true, &mut packets)?;
        }
        self.need_input -= 1;
        unsafe { self.mft.ProcessInput(0, &input, 0)? };
        // then take whatever is ready, without waiting
        while self.event(false, &mut packets)? {}
        Ok(packets)
    }

    /// Handles one event of the async MFT; false when none was waiting (`wait` false).
    fn event(&mut self, wait: bool, packets: &mut Vec<Packet>) -> Result<bool> {
        let events = self.events.as_ref().unwrap();
        let ev = match unsafe { events.GetEvent(if wait { MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0) } else { MF_EVENT_FLAG_NO_WAIT }) } {
            Ok(ev) => ev,
            Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(false),
            Err(e) => return Err(e.into()),
        };
        match unsafe { ev.GetType()? } {
            t if t == METransformNeedInput.0 as u32 => self.need_input += 1,
            t if t == METransformHaveOutput.0 as u32 => {
                if let Out::Sample(s) = pull(&self.mft)? {
                    self.packet(&s, packets)?;
                }
            }
            _ => {}
        }
        Ok(true)
    }

    fn packet(&mut self, s: &IMFSample, packets: &mut Vec<Packet>) -> Result<()> {
        let data = with_bytes(s, |b| b.to_vec())?;
        let (config, rest) = split_config(&data);
        // some encoders don't flag clean points; an IDR slice (NAL type 5) is one
        let key = unsafe { s.GetUINT32(&MFSampleExtension_CleanPoint) }.unwrap_or(0) != 0 || has_idr(&rest);
        if !config.is_empty() && config != self.config {
            self.config = config.clone();
            packets.push((bridgely_core::proto::FRAME_CONFIG, config));
        }
        packets.push((if key { bridgely_core::proto::FRAME_KEY } else { 0 }, rest));
        Ok(())
    }
}

fn has_idr(data: &[u8]) -> bool {
    data.windows(4).any(|w| w[0] == 0 && w[1] == 0 && w[2] == 1 && w[3] & 0x1f == 5)
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
        }
    }
}

/// Splits an Annex-B access unit into its SPS/PPS NAL units and the rest.
pub fn split_config(data: &[u8]) -> (Vec<u8>, Vec<u8>) {
    // NAL start offsets (at the 00 00 01 / 00 00 00 01 start code)
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push(if i > 0 && data[i - 1] == 0 { i - 1 } else { i });
            i += 3;
        } else {
            i += 1;
        }
    }
    let (mut config, mut rest) = (Vec::new(), Vec::new());
    if starts.first() != Some(&0) {
        rest.extend_from_slice(&data[..starts.first().copied().unwrap_or(data.len())]);
    }
    for (n, &s) in starts.iter().enumerate() {
        let end = starts.get(n + 1).copied().unwrap_or(data.len());
        let nal = &data[s..end];
        let header = nal.iter().position(|&b| b == 1).map(|p| nal.get(p + 1).copied().unwrap_or(0) & 0x1f).unwrap_or(0);
        if header == 7 || header == 8 { config.extend_from_slice(nal) } else { rest.extend_from_slice(nal) }
    }
    (config, rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_survive_nv12() {
        // 4x2: a green 2x2 block, then a white one (chroma is shared per 2x2 block)
        let mut bgra = Vec::new();
        for _ in 0..2 {
            for c in [[30u8, 200, 40], [30, 200, 40], [255, 255, 255], [255, 255, 255]] {
                bgra.extend_from_slice(&[c[2], c[1], c[0], 255]);
            }
        }
        let mut nv12 = Vec::new();
        bgra_to_nv12(&bgra, 4, 2, &mut nv12);
        let rgba = nv12_to_rgba(&nv12, 4, 2, 4, 2).unwrap();
        let near = |a: &[u8], b: [u8; 3]| a.iter().zip(b).all(|(&x, y)| x.abs_diff(y) <= 4);
        assert!(near(&rgba[0..3], [30, 200, 40]), "{:?}", &rgba[0..4]);
        assert!(near(&rgba[8..11], [255, 255, 255]), "{:?}", &rgba[8..12]);
        assert!(nv12_to_rgba(&nv12[..5], 4, 2, 4, 2).is_none());
    }

    #[test]
    fn config_is_split_from_keyframes() {
        let data = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 0, 1, 0x68, 3, 0, 0, 1, 0x65, 9, 9];
        let (c, r) = split_config(&data);
        assert_eq!(c, [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 0, 1, 0x68, 3]);
        assert_eq!(r, [0, 0, 1, 0x65, 9, 9]);
    }

    /// Windows' encoder output decodes again in Windows' decoder, at the right size and colour.
    #[test]
    fn round_trip_through_windows_codecs() {
        crate::win::init_mta();
        let (w, h) = (320u32, 240u32);
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for p in bgra.chunks_exact_mut(4) {
            p.copy_from_slice(&[40, 200, 30, 255]); // green
        }
        let mut enc = Encoder::new(w, h, 30, 1_000_000).unwrap();
        eprintln!("encoder: {}", if enc.hardware { "hardware" } else { "software" });
        let mut dec = Decoder::new().unwrap();
        let mut config = Vec::new();
        let mut got = None;
        for i in 0..30 {
            for (flags, data) in enc.encode(&bgra, i == 0).unwrap() {
                if flags & bridgely_core::proto::FRAME_CONFIG != 0 {
                    config = data;
                    continue;
                }
                let mut unit = if flags & bridgely_core::proto::FRAME_KEY != 0 { config.clone() } else { Vec::new() };
                unit.extend_from_slice(&data);
                if let Some(f) = dec.decode(&unit).unwrap() {
                    got = Some(f);
                }
            }
        }
        let (px, fw, fh) = got.expect("no decoded frame");
        assert_eq!((fw, fh), (w, h));
        let mid = ((h / 2 * w + w / 2) * 4) as usize;
        assert!(px[mid + 1] > 150 && px[mid] < 90 && px[mid + 2] < 90, "{:?}", &px[mid..mid + 4]);
    }
}
