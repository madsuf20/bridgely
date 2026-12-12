//! Smart connect over USB without a phone: the "phone" node serves the tunnel port on this
//! machine and the PC node attaches to it directly (adb forward would sit in between).
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use bridgely_core::proto::PathKind;
use bridgely_core::{Config, Event, Node, Platform};

fn node(root: &std::path::Path, name: &str, platform: Platform) -> (Node, Receiver<Event>) {
    let (tx, rx) = channel();
    let cfg = Config {
        data_dir: root.join(name),
        download_dir: root.join(format!("{name}-downloads")),
        name: name.into(),
        platform,
        key_protector: None,
        auto_accept_files: true,
        free_space: None,
    };
    (Node::start(cfg, move |e| drop(tx.send(e))).unwrap(), rx)
}

fn wait(rx: &Receiver<Event>, what: &str, secs: u64, pred: impl Fn(&Event) -> bool) -> Option<Event> {
    let end = Instant::now() + Duration::from_secs(secs);
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(e) if pred(&e) => return Some(e),
            Ok(e) => eprintln!("[{what}] {e:?}"),
            Err(_) => break,
        }
    }
    None
}

#[test]
#[ignore = "binds the fixed tunnel ports 47210 and 47212: run alone, with Bridgely closed"]
fn link_moves_onto_the_usb_tunnel() {
    let root = std::env::temp_dir().join(format!("bridgely-usb-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (pc, pc_rx) = node(&root, "pc", Platform::Windows);
    let (hp, hp_rx) = node(&root, "hp", Platform::Android);
    hp.pair_with(&pc.pair_code()).unwrap();
    let Some(Event::PairOtp { code, .. }) = wait(&pc_rx, "otp", 60, |e| matches!(e, Event::PairOtp { .. })) else { panic!("no otp") };
    wait(&hp_rx, "ask", 60, |e| matches!(e, Event::OtpRequired { .. })).unwrap();
    hp.submit_otp(&code).unwrap();
    wait(&pc_rx, "connected", 60, |e| matches!(e, Event::Connected { .. })).expect("connected");

    pc.usb_attach(bridgely_core::usb::PORT); // no adb here: the phone node listens on this machine
    let usb = wait(&pc_rx, "path", 30, |e| matches!(e, Event::Path { kind: PathKind::Usb }));
    assert!(usb.is_some(), "link never moved onto the tunnel");

    // the PC app restarts while the cable stays in: the tunnel is up before the link
    drop((pc, pc_rx));
    let (pc, pc_rx) = node(&root, "pc", Platform::Windows);
    pc.usb_attach(bridgely_core::usb::PORT);
    let back = wait(&pc_rx, "reconnect", 90, |e| matches!(e, Event::Connected { .. }));
    let _ = std::fs::remove_dir_all(&root);
    assert!(back.is_some(), "no reconnect with the tunnel attached first");
    drop(hp);
}
