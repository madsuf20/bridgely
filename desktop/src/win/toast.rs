//! Windows toasts (with inline reply and buttons) for phone notifications, calls and files.
//! The app is unpackaged, so its AppUserModelID is registered under HKCU first.
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::{IPropertyValue, TypedEventHandler};
use windows::UI::Notifications::{NotificationData, ToastActivatedEventArgs, ToastNotification, ToastNotificationManager, ToastNotifier};
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, IInspectable, Interface, PCWSTR};

use super::wide;

pub const AUMID: &str = "app.bridgely.desktop";
const GROUP: &str = "phone";

/// What the user did with a toast: the clicked button's argument and the reply text if any.
pub type OnActivate = Arc<dyn Fn(String, Option<String>) + Send + Sync>;

pub struct Toasts {
    notifier: ToastNotifier,
    /// Shown toasts by tag; their activation handlers live as long as they do.
    live: Mutex<HashMap<String, ToastNotification>>,
}

pub struct Button<'a> {
    pub label: &'a str,
    pub arg: &'a str,
    /// Sends the reply box text along.
    pub with_reply: bool,
}

pub struct Toast<'a> {
    pub tag: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub attribution: &'a str,
    pub icon: Option<&'a Path>,
    pub reply_placeholder: Option<&'a str>,
    pub buttons: &'a [Button<'a>],
    /// Argument when the toast body itself is clicked.
    pub launch: &'a str,
    pub urgent: bool,
}

fn register(icon: &Path) -> Result<()> {
    unsafe {
        let mut key = HKEY::default();
        let path = format!(r"Software\Classes\AppUserModelId\{AUMID}");
        RegCreateKeyExW(HKEY_CURRENT_USER, PCWSTR(wide(&path).as_ptr()), None, None, REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut key, None).ok()?;
        for (name, value) in [("DisplayName", "Bridgely".to_string()), ("IconUri", icon.display().to_string())] {
            let data: Vec<u8> = wide(&value).iter().flat_map(|c| c.to_le_bytes()).collect();
            RegSetValueExW(key, PCWSTR(wide(name).as_ptr()), None, REG_SZ, Some(&data)).ok()?;
        }
        let _ = RegCloseKey(key);
    }
    Ok(())
}

fn esc(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            '\'' => "&apos;".into(),
            c => c.to_string(),
        })
        .collect()
}

/// Toast tags are limited to 64 characters; notification keys are longer.
pub fn tag(key: &str) -> String {
    blake3::hash(key.as_bytes()).to_hex()[..32].to_string()
}

impl Toasts {
    pub fn new(app_icon: &Path) -> Result<Toasts> {
        register(app_icon)?;
        Ok(Toasts { notifier: ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))?, live: Mutex::default() })
    }

    pub fn show(&self, t: &Toast, on_activate: OnActivate) -> Result<()> {
        let mut xml = format!(
            r#"<toast launch="{}"{}><visual><binding template="ToastGeneric">"#,
            esc(t.launch),
            if t.urgent { r#" scenario="incomingCall""# } else { "" }
        );
        if let Some(icon) = t.icon {
            xml += &format!(r#"<image placement="appLogoOverride" hint-crop="circle" src="{}"/>"#, esc(&icon.display().to_string()));
        }
        xml += &format!("<text>{}</text>", esc(t.title));
        if !t.body.is_empty() {
            xml += &format!("<text>{}</text>", esc(t.body));
        }
        xml += &format!(r#"<text placement="attribution">{}</text></binding></visual><actions>"#, esc(t.attribution));
        if let Some(p) = t.reply_placeholder {
            xml += &format!(r#"<input id="reply" type="text" placeHolderContent="{}"/>"#, esc(p));
        }
        for b in t.buttons {
            xml += &format!(
                r#"<action content="{}" arguments="{}"{}/>"#,
                esc(b.label),
                esc(b.arg),
                if b.with_reply { r#" hint-inputId="reply""# } else { "" }
            );
        }
        xml += "</actions></toast>";

        self.show_xml(t.tag, &xml, None, on_activate)
    }

    /// A file transfer toast with a progress bar; later calls with the same tag update it in place
    /// (a dismissed one stays away until the next transfer).
    pub fn progress(&self, tag: &str, fresh: bool, title: &str, file: &str, value: f64, status: &str, on_activate: OnActivate) -> Result<()> {
        let data = NotificationData::new()?;
        let values = data.Values()?;
        values.Insert(&HSTRING::from("value"), &HSTRING::from(format!("{:.3}", value.clamp(0.0, 1.0))))?;
        values.Insert(&HSTRING::from("status"), &HSTRING::from(status))?;
        if !fresh {
            self.notifier.UpdateWithTagAndGroup(&data, &HSTRING::from(tag), &HSTRING::from(GROUP))?;
            return Ok(());
        }
        let xml = format!(
            r#"<toast launch="open|4"><visual><binding template="ToastGeneric"><text>{}</text><progress title="{}" value="{{value}}" status="{{status}}"/></binding></visual></toast>"#,
            esc(title),
            esc(file)
        );
        self.show_xml(tag, &xml, Some(data), on_activate)
    }

    fn show_xml(&self, tag: &str, xml: &str, data: Option<NotificationData>, on_activate: OnActivate) -> Result<()> {
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(xml))?;
        let toast = ToastNotification::CreateToastNotification(&doc)?;
        if let Some(d) = data {
            toast.SetData(&d)?;
        }
        toast.SetTag(&HSTRING::from(tag))?;
        toast.SetGroup(&HSTRING::from(GROUP))?;
        toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                let a: ToastActivatedEventArgs = args.cast()?;
                let reply = a
                    .UserInput()
                    .ok()
                    .and_then(|input| input.Lookup(&HSTRING::from("reply")).ok())
                    .and_then(|v| v.cast::<IPropertyValue>().ok())
                    .and_then(|v| v.GetString().ok())
                    .map(|s| s.to_string());
                on_activate(a.Arguments()?.to_string(), reply);
            }
            Ok(())
        }))?;
        self.notifier.Show(&toast)?;
        let mut live = self.live.lock().unwrap();
        // shortcut: old toasts lose their buttons past 300 live ones; fine for a chat-heavy day
        if live.len() > 300 {
            live.clear();
        }
        live.insert(tag.to_string(), toast);
        Ok(())
    }

    pub fn remove(&self, tag: &str) {
        if self.live.lock().unwrap().remove(tag).is_some() {
            if let Ok(h) = ToastNotificationManager::History() {
                let _ = h.RemoveGroupedTagWithId(&HSTRING::from(tag), &HSTRING::from(GROUP), &HSTRING::from(AUMID));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn escaping_and_tags() {
        assert_eq!(super::esc("a<b>&\"c'\u{7}"), "a&lt;b&gt;&amp;&quot;c&apos;");
        assert_eq!(super::tag("0|com.whatsapp|1|x|10123").len(), 32);
    }
}
