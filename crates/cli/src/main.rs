//! bridgely — test tool for the core.
//!
//!   bridgely [--dir D] [--name N] code          show a pairing code, then wait (OTP shown here)
//!   bridgely [--dir D] [--name N] pair <code>   pair with a code; asks for the OTP
//!   bridgely [--dir D] [--name N] listen        stay connected, print everything, accept files
//!   bridgely [--dir D] [--name N] send <file>   send a file once connected, then exit
//!   bridgely [--dir D] [--name N] text <text>   send a text once connected, then exit
//!   bridgely [--dir D] peers | forget <name>
use std::io::BufRead;
use std::sync::mpsc::channel;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use bridgely_core::proto::AppMsg;
use bridgely_core::{Config, Event, Node, Platform};

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut opt = |flag: &str| -> Option<String> {
        let i = args.iter().position(|a| a == flag)?;
        args.remove(i);
        (i < args.len()).then(|| args.remove(i))
    };
    let dir = opt("--dir").map(Into::into).unwrap_or_else(|| std::env::temp_dir().join("bridgely-cli"));
    let name = opt("--name").unwrap_or_else(|| "bridgely-cli".into());
    let cmd = args.first().cloned().unwrap_or_default();
    let arg = args.get(1).cloned();

    let (tx, rx) = channel();
    let cfg = Config {
        download_dir: std::path::Path::new(&dir).join("downloads"),
        data_dir: dir,
        name,
        platform: Platform::Other,
        key_protector: None,
        auto_accept_files: true,
        free_space: None,
    };
    let node = Node::start(cfg, move |e| drop(tx.send(e)))?;
    println!("id: {}", node.id());

    let mut pending: Option<Box<dyn FnOnce(&Node)>> = match cmd.as_str() {
        "code" => {
            println!("kode pairing:\n{}", node.pair_code());
            None
        }
        "pair" => {
            node.pair_with(&arg.context("pair <kode>")?)?;
            None
        }
        "send" => {
            let f = arg.context("send <file>")?;
            Some(Box::new(move |n: &Node| { n.send_file(f.into()); }))
        }
        "text" => {
            let t = arg.context("text <teks>")?;
            Some(Box::new(move |n: &Node| { n.send(AppMsg::Text { text: t }); }))
        }
        "listen" => None,
        "peers" => {
            for p in node.peers() {
                println!("{} ({:?}) {}", p.name, p.platform, p.id);
            }
            return Ok(());
        }
        "forget" => return node.forget_peer(&arg.context("forget <nama>")?),
        _ => bail!("perintah: code | pair <kode> | listen | send <file> | text <teks> | peers | forget <nama>"),
    };
    let exit_after_send = pending.is_some();

    loop {
        let Ok(e) = rx.recv_timeout(Duration::from_secs(600)) else { bail!("tidak ada aktivitas 10 menit") };
        match &e {
            Event::FileProgress { name, done, total, .. } => {
                println!("  {name}: {}%", done * 100 / (*total).max(1));
                continue;
            }
            Event::ScreenFrame { .. } => continue,
            _ => println!("{e:?}"),
        }
        match e {
            Event::OtpRequired { peer, .. } => {
                println!("ketik OTP yang tampil di {peer}:");
                let mut line = String::new();
                std::io::stdin().lock().read_line(&mut line)?;
                node.submit_otp(line.trim())?;
            }
            Event::Connected { .. } => {
                if let Some(f) = pending.take() {
                    f(&node);
                }
                if exit_after_send && cmd == "text" {
                    std::thread::sleep(Duration::from_millis(500));
                    return Ok(());
                }
            }
            Event::FileSent { .. } | Event::FileFailed { .. } if exit_after_send => return Ok(()),
            _ => {}
        }
    }
}
