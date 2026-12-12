//! Mouse and keyboard input from the phone, replayed with SendInput on a dedicated thread
//! (ordered, and a burst never stalls the caller).
use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};

use bridgely_core::proto::{InputEvent, Key, MouseButton};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

static QUEUE: OnceLock<Sender<Vec<INPUT>>> = OnceLock::new();

fn queue() -> &'static Sender<Vec<INPUT>> {
    QUEUE.get_or_init(|| {
        let (tx, rx) = channel::<Vec<INPUT>>();
        std::thread::Builder::new()
            .name("remote input".into())
            .spawn(move || {
                for inputs in rx {
                    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
                }
            })
            .expect("input thread");
        tx
    })
}

pub fn send(event: InputEvent) {
    let inputs = match event {
        InputEvent::Move { dx, dy } => vec![mouse(MOUSEEVENTF_MOVE, dx, dy, 0)],
        InputEvent::MoveTo { x, y } => vec![mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE, x as i32, y as i32, 0)],
        InputEvent::Click { button } => {
            let (d, u) = buttons(button);
            vec![mouse(d, 0, 0, 0), mouse(u, 0, 0, 0)]
        }
        InputEvent::Button { button, down } => {
            let (d, u) = buttons(button);
            vec![mouse(if down { d } else { u }, 0, 0, 0)]
        }
        InputEvent::Scroll { dx, dy } => {
            let mut v = Vec::new();
            if dy != 0 {
                v.push(mouse(MOUSEEVENTF_WHEEL, 0, 0, dy));
            }
            if dx != 0 {
                v.push(mouse(MOUSEEVENTF_HWHEEL, 0, 0, dx));
            }
            v
        }
        // KEYEVENTF_UNICODE types any character regardless of the PC keyboard layout
        InputEvent::Text { text } => text
            .encode_utf16()
            .flat_map(|c| [key(VIRTUAL_KEY(0), c, KEYEVENTF_UNICODE), key(VIRTUAL_KEY(0), c, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)])
            .collect(),
        InputEvent::Key { key: k } => combo(k),
    };
    if !inputs.is_empty() {
        let _ = queue().send(inputs);
    }
}

fn combo(k: Key) -> Vec<INPUT> {
    let vks: &[VIRTUAL_KEY] = match k {
        Key::Enter => &[VK_RETURN],
        Key::Backspace => &[VK_BACK],
        Key::Escape => &[VK_ESCAPE],
        Key::Tab => &[VK_TAB],
        Key::Left => &[VK_LEFT],
        Key::Up => &[VK_UP],
        Key::Right => &[VK_RIGHT],
        Key::Down => &[VK_DOWN],
        Key::Windows => &[VK_LWIN],
        Key::AltTab => &[VK_MENU, VK_TAB],
        Key::Copy => &[VK_CONTROL, VIRTUAL_KEY(b'C' as u16)],
        Key::Paste => &[VK_CONTROL, VIRTUAL_KEY(b'V' as u16)],
        Key::VolumeUp => &[VK_VOLUME_UP],
        Key::VolumeDown => &[VK_VOLUME_DOWN],
        Key::Mute => &[VK_VOLUME_MUTE],
        Key::Delete => &[VK_DELETE],
        Key::Home => &[VK_HOME],
        Key::End => &[VK_END],
    };
    let ext = |vk: VIRTUAL_KEY| {
        if [VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN, VK_LWIN, VK_DELETE, VK_HOME, VK_END].contains(&vk) { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) }
    };
    vks.iter()
        .map(|&vk| key(vk, 0, ext(vk)))
        .chain(vks.iter().rev().map(|&vk| key(vk, 0, ext(vk) | KEYEVENTF_KEYUP)))
        .collect()
}

fn buttons(b: MouseButton) -> (MOUSE_EVENT_FLAGS, MOUSE_EVENT_FLAGS) {
    match b {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

fn key(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_presses_then_releases_in_reverse() {
        let v = combo(Key::Copy);
        assert_eq!(v.len(), 4);
        unsafe {
            assert_eq!(v[0].Anonymous.ki.wVk, VK_CONTROL);
            assert_eq!(v[1].Anonymous.ki.wVk.0, b'C' as u16);
            assert_eq!(v[2].Anonymous.ki.wVk.0, b'C' as u16);
            assert_eq!(v[3].Anonymous.ki.wVk, VK_CONTROL);
            assert!(v[3].Anonymous.ki.dwFlags.contains(KEYEVENTF_KEYUP));
        }
        assert_eq!(size_of::<INPUT>(), 40);
    }
}
