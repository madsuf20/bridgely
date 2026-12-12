//! What plays on the PC (any app using the system media controls) and controlling it.
use bridgely_core::proto::{MediaCmd, MediaInfo};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager as Manager, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};

fn manager() -> windows::core::Result<Manager> {
    Manager::RequestAsync()?.join()
}

pub fn current() -> MediaInfo {
    let none = MediaInfo { active: false, app: String::new(), title: String::new(), artist: String::new(), playing: false };
    let get = || -> windows::core::Result<MediaInfo> {
        let s = manager()?.GetCurrentSession()?;
        let props = s.TryGetMediaPropertiesAsync()?.join()?;
        let playing = s.GetPlaybackInfo()?.PlaybackStatus()? == Status::Playing;
        Ok(MediaInfo {
            active: true,
            app: app_name(&s.SourceAppUserModelId()?.to_string()),
            title: props.Title()?.to_string(),
            artist: props.Artist()?.to_string(),
            playing,
        })
    };
    get().unwrap_or(none)
}

/// Cover of what plays now, as a JPEG of at most 300 px (None: no cover or nothing plays).
pub fn art() -> Option<Vec<u8>> {
    use windows::Storage::Streams::{DataReader, InputStreamOptions};
    let get = || -> windows::core::Result<Vec<u8>> {
        let s = manager()?.GetCurrentSession()?;
        let stream = s.TryGetMediaPropertiesAsync()?.join()?.Thumbnail()?.OpenReadAsync()?.join()?;
        let size = stream.Size()?.min(8 << 20) as u32;
        let reader = DataReader::CreateDataReader(&stream)?;
        reader.SetInputStreamOptions(InputStreamOptions::ReadAhead)?;
        let n = reader.LoadAsync(size)?.join()?;
        let mut buf = vec![0u8; n as usize];
        reader.ReadBytes(&mut buf)?;
        Ok(buf)
    };
    let img = image::load_from_memory(&get().ok()?).ok()?.thumbnail(300, 300).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode_image(&img).ok()?;
    Some(out)
}

pub fn command(cmd: MediaCmd) {
    let run = || -> windows::core::Result<bool> {
        let s = manager()?.GetCurrentSession()?;
        match cmd {
            MediaCmd::Toggle => s.TryTogglePlayPauseAsync()?.join(),
            MediaCmd::Next => s.TrySkipNextAsync()?.join(),
            MediaCmd::Previous => s.TrySkipPreviousAsync()?.join(),
        }
    };
    let _ = run();
}

/// "Spotify.exe" / "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic" -> a readable name.
fn app_name(aumid: &str) -> String {
    let last = aumid.rsplit(['!', '\\']).next().unwrap_or(aumid);
    let base = last.trim_end_matches(".exe").trim_end_matches(".EXE");
    let base = base.rsplit('.').next().unwrap_or(base);
    match base.to_ascii_lowercase().as_str() {
        "msedge" => "Microsoft Edge".into(),
        "chrome" => "Google Chrome".into(),
        "zunemusic" => "Media Player".into(),
        _ => base.to_string(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn app_names() {
        assert_eq!(super::app_name("Spotify.exe"), "Spotify");
        assert_eq!(super::app_name("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), "Media Player");
        assert_eq!(super::app_name("C:\\x\\msedge.exe"), "Microsoft Edge");
    }
}
