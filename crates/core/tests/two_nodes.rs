//! Two nodes on this machine: pairing with OTP, typed messages, files (accept, reject, resume
//! after a dropped link, hash check), screen stream, forget.
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use bridgely_core::proto::{AppMsg, Codec, InputEvent, MouseButton, ScreenFormat};
use bridgely_core::{Config, Event, Node, Platform};

/// What the nodes report as free disk space (a fn pointer can't capture).
static FREE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);
fn free(_: &std::path::Path) -> Option<u64> {
    Some(FREE.load(std::sync::atomic::Ordering::SeqCst))
}

fn node(root: &std::path::Path, name: &str, auto_accept: bool) -> (Node, Receiver<Event>) {
    let (tx, rx) = channel();
    let cfg = Config {
        data_dir: root.join(name),
        download_dir: root.join(format!("{name}-downloads")),
        name: name.into(),
        platform: Platform::Other,
        key_protector: None,
        auto_accept_files: auto_accept,
        free_space: Some(free),
    };
    (Node::start(cfg, move |e| drop(tx.send(e))).unwrap(), rx)
}

fn wait(rx: &Receiver<Event>, what: &str, pred: impl Fn(&Event) -> bool) -> Event {
    loop {
        match rx.recv_timeout(Duration::from_secs(60)) {
            Ok(e) if pred(&e) => return e,
            Ok(Event::ScreenFrame { .. } | Event::FileProgress { .. }) => {}
            Ok(e) => eprintln!("[{what}] {e:?}"),
            Err(_) => panic!("timeout waiting for {what}"),
        }
    }
}

fn names(n: &Node) -> Vec<String> {
    n.peers().into_iter().map(|p| p.name).collect()
}

fn pair(pc: &Node, pc_rx: &Receiver<Event>, hp: &Node, hp_rx: &Receiver<Event>) {
    hp.pair_with(&pc.pair_code()).unwrap();
    let Event::PairOtp { code, .. } = wait(pc_rx, "otp shown", |e| matches!(e, Event::PairOtp { .. })) else { unreachable!() };
    wait(hp_rx, "otp asked", |e| matches!(e, Event::OtpRequired { attempts_left: 3, .. }));
    hp.submit_otp("12x").unwrap();
    wait(hp_rx, "otp asked again", |e| matches!(e, Event::OtpRequired { attempts_left: 2, .. }));
    hp.submit_otp(&format!("{} {}", &code[..3], &code[3..])).unwrap();
    wait(pc_rx, "pc connected", |e| matches!(e, Event::Connected { .. }));
    wait(hp_rx, "hp connected", |e| matches!(e, Event::Connected { .. }));
}

#[test]
fn pair_message_files_screen_forget() {
    let root = std::env::temp_dir().join(format!("bridgely-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();

    let (pc, pc_rx) = node(&root, "pc", false);
    let (hp, hp_rx) = node(&root, "hp", true);

    // a wrong token is refused and trusts nobody
    let bad = bridgely_core::proto::Ticket::decode(&pc.pair_code()).map(|mut t| { t.token = [9; 16]; t.encode() }).unwrap();
    hp.pair_with(&bad).unwrap();
    wait(&hp_rx, "bad pair refused", |e| matches!(e, Event::Error(_)));
    assert!(names(&pc).is_empty() && names(&hp).is_empty());

    pair(&pc, &pc_rx, &hp, &hp_rx);
    assert_eq!(names(&pc), ["hp"]);
    assert_eq!(names(&hp), ["pc"]);
    assert!(pc.peers()[0].connected);

    // typed messages, in order
    for i in 0..50 {
        assert!(hp.send(AppMsg::Input { event: InputEvent::Move { dx: i, dy: -i } }));
    }
    for i in 0..50 {
        let e = wait(&pc_rx, "input", |e| matches!(e, Event::App(AppMsg::Input { .. })));
        assert_eq!(e, Event::App(AppMsg::Input { event: InputEvent::Move { dx: i, dy: -i } }));
    }
    pc.send(AppMsg::Input { event: InputEvent::Click { button: MouseButton::Right } });
    wait(&hp_rx, "click", |e| matches!(e, Event::App(AppMsg::Input { event: InputEvent::Click { button: MouseButton::Right } })));

    // a message over the frame limit is dropped with an error; the link keeps working
    hp.send(AppMsg::Wallpaper { jpeg: vec![0; 5 << 20] });
    wait(&hp_rx, "oversize error", |e| matches!(e, Event::Error(m) if m.contains("terlalu besar")));
    hp.send(AppMsg::Text { text: "after".into() });
    wait(&pc_rx, "text after oversize", |e| matches!(e, Event::App(AppMsg::Text { text }) if text == "after"));

    // pc asks before accepting; a rejected file is reported to the sender
    let small = root.join("kecil.txt");
    std::fs::write(&small, b"halo").unwrap();
    let id = hp.send_file(small.clone());
    let Event::FileOffer { id: got, name, size } = wait(&pc_rx, "offer", |e| matches!(e, Event::FileOffer { .. })) else { unreachable!() };
    assert_eq!((got, name.as_str(), size), (id, "kecil.txt", 4));
    pc.answer_file(id, false);
    wait(&hp_rx, "rejected", |e| matches!(e, Event::FileFailed { id: x, .. } if *x == id));

    // a big file, link dropped at the first progress report: it resumes and arrives intact
    let big = root.join("besar.bin");
    let data: Vec<u8> = (0..256u32 << 20).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
    std::fs::write(&big, &data).unwrap();
    let id = pc.send_file(big.clone());
    let cut = loop {
        match hp_rx.recv_timeout(Duration::from_secs(60)).unwrap() {
            Event::FileProgress { id: x, done, incoming: true, .. } if x == id && done < 200 << 20 => break done,
            Event::FileReceived { .. } => panic!("transfer finished before it could be cut"),
            _ => {}
        }
    };
    hp.disconnect();
    wait(&hp_rx, "dropped", |e| matches!(e, Event::Disconnected { .. }));
    wait(&hp_rx, "back", |e| matches!(e, Event::Connected { .. }));
    let resumed_at = loop {
        match hp_rx.recv_timeout(Duration::from_secs(60)).unwrap() {
            Event::FileProgress { id: x, done, incoming: true, .. } if x == id => break Some(done),
            Event::FileReceived { id: x, .. } if x == id => break None,
            _ => {}
        }
    };
    if let Some(done) = resumed_at {
        assert!(done >= cut, "resumed from {done}, below the {cut} already received");
        wait(&hp_rx, "big received", |e| matches!(e, Event::FileReceived { id: x, .. } if *x == id));
    }
    let got = std::fs::read(root.join("hp-downloads").join("besar.bin")).unwrap();
    assert!(got == data, "file differs after resume");
    wait(&pc_rx, "big sent", |e| matches!(e, Event::FileSent { id: x, .. } if *x == id));
    // received files carry the Mark of the Web, so Windows warns before running them
    #[cfg(windows)]
    assert!(std::fs::read_to_string(root.join("hp-downloads").join("besar.bin:Zone.Identifier")).unwrap().contains("ZoneId=3"));

    // an offer that would fill the disk is refused even with auto-accept
    FREE.store(1 << 20, std::sync::atomic::Ordering::SeqCst);
    let id = pc.send_file(small.clone());
    let Event::FileFailed { reason, .. } = wait(&hp_rx, "no room", |e| matches!(e, Event::FileFailed { id: x, .. } if *x == id)) else { unreachable!() };
    assert!(reason.contains("ruang disk"), "{reason}");
    wait(&pc_rx, "refused for room", |e| matches!(e, Event::FileFailed { id: x, .. } if *x == id));
    FREE.store(u64::MAX, std::sync::atomic::Ordering::SeqCst);

    // screen stream
    let tx = hp.open_screen(ScreenFormat { codec: Codec::Jpeg, width: 4, height: 2 }).unwrap();
    wait(&pc_rx, "screen start", |e| matches!(e, Event::ScreenStarted { format } if format.width == 4));
    assert!(tx.send(7, 1, vec![1, 2, 3]).unwrap());
    let e = loop {
        match pc_rx.recv_timeout(Duration::from_secs(30)).unwrap() {
            e @ Event::ScreenFrame { .. } => break e,
            _ => {}
        }
    };
    assert_eq!(e, Event::ScreenFrame { ts_us: 7, flags: 1, data: vec![1, 2, 3] });
    drop(tx);
    wait(&pc_rx, "screen end", |e| matches!(e, Event::ScreenEnded));

    // three wrong OTPs: rejected, nobody new trusted
    let (tab, tab_rx) = node(&root, "tab", true);
    tab.pair_with(&pc.pair_code()).unwrap();
    let Event::PairOtp { code, .. } = wait(&pc_rx, "tab otp", |e| matches!(e, Event::PairOtp { .. })) else { unreachable!() };
    let wrong = format!("{:06}", (code.parse::<u32>().unwrap() + 1) % 1_000_000);
    for left in [3, 2, 1] {
        wait(&tab_rx, "otp asked", |e| matches!(e, Event::OtpRequired { attempts_left, .. } if *attempts_left == left));
        tab.submit_otp(&wrong).unwrap();
    }
    wait(&tab_rx, "rejected after 3 wrong", |e| matches!(e, Event::Error(_)));
    assert_eq!(names(&pc), ["hp"]);

    // forgetting drops the link and the trust
    pc.forget_peer("hp").unwrap();
    wait(&pc_rx, "forgotten", |e| matches!(e, Event::Disconnected { .. }));
    assert!(names(&pc).is_empty());
    assert!(pc.forget_peer("hp").is_err());
}
