//! Clipboard text sync. Changes are noticed through the clipboard sequence number (cheap to poll).
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;

#[derive(Clone, Default)]
pub struct Clipboard {
    /// Text last set from or sent to the phone: never sent back (no echo loop).
    last: Arc<Mutex<String>>,
}

impl Clipboard {
    pub fn watch(&self, on_change: impl Fn(String) + Send + 'static) {
        let last = self.last.clone();
        std::thread::spawn(move || {
            let mut seq = unsafe { GetClipboardSequenceNumber() };
            loop {
                std::thread::sleep(Duration::from_millis(400));
                let now = unsafe { GetClipboardSequenceNumber() };
                if now == seq {
                    continue;
                }
                seq = now;
                let Ok(text) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) else { continue };
                let mut l = last.lock().unwrap();
                if text.is_empty() || *l == text {
                    continue;
                }
                *l = text.clone();
                drop(l);
                on_change(text);
            }
        });
    }

    pub fn set(&self, text: &str) -> anyhow::Result<()> {
        *self.last.lock().unwrap() = text.to_string();
        arboard::Clipboard::new()?.set_text(text)?;
        Ok(())
    }
}
