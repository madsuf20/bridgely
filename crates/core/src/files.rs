//! File transfer: offer -> answer -> one uni stream with the bytes.
//!
//! The sender hashes the file (BLAKE3) and offers it. The receiver keeps unfinished downloads as
//! `<data_dir>/partial/<hash>.part`; when the same content is offered again (after a dropped
//! connection, or sent again by the user) it answers with the partial length and the sender
//! continues from there. A finished download is accepted only if its BLAKE3 hash matches the offer.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use iroh::endpoint::RecvStream;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use crate::proto::{self, Frame, StreamKind};
use crate::{Event, Inner};

const CHUNK: usize = 256 * 1024;
/// Bigger files are never accepted without asking, even with auto-accept on.
const AUTO_ACCEPT_MAX: u64 = 2 << 30;
/// Room left free on the disk after a file is in.
const DISK_RESERVE: u64 = 1 << 30;
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

pub(crate) struct Files {
    partial_dir: PathBuf,
    outgoing: Mutex<HashMap<u64, Outgoing>>,
    incoming: Mutex<HashMap<u64, Incoming>>,
}

#[derive(Clone)]
struct Outgoing {
    path: PathBuf,
    name: String,
    size: u64,
    hash: [u8; 32],
    /// A stream for it is running (do not start a second one on a duplicate answer).
    sending: bool,
}

#[derive(Clone)]
struct Incoming {
    name: String,
    size: u64,
    hash: [u8; 32],
    accepted: bool,
}

impl Files {
    pub(crate) fn new(data_dir: &Path) -> Files {
        Files { partial_dir: data_dir.join("partial"), outgoing: Default::default(), incoming: Default::default() }
    }

    fn partial(&self, hash: &[u8; 32]) -> PathBuf {
        self.partial_dir.join(format!("{}.part", data_encoding::HEXLOWER.encode(hash)))
    }
}

async fn hash_file(path: PathBuf) -> Result<[u8; 32]> {
    tokio::task::spawn_blocking(move || {
        let mut h = blake3::Hasher::new();
        std::io::copy(&mut std::fs::File::open(&path)?, &mut h)?;
        Ok(*h.finalize().as_bytes())
    })
    .await?
}

/// Sender: hash, remember, offer (now if connected, otherwise on the next connect).
pub(crate) async fn offer(inner: Arc<Inner>, id: u64, path: PathBuf) {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
    let res: Result<()> = async {
        let size = tokio::fs::metadata(&path).await.context("file tidak bisa dibaca")?.len();
        let hash = hash_file(path.clone()).await?;
        let out = Outgoing { path, name: name.clone(), size, hash, sending: false };
        inner.files.outgoing.lock().unwrap().insert(id, out);
        inner.send(Frame::FileOffer { id, name: name.clone(), size, hash });
        Ok(())
    }
    .await;
    if let Err(e) = res {
        inner.emit(Event::FileFailed { id, name, reason: format!("{e:#}"), incoming: false });
    }
}

/// After a reconnect: offer again everything not finished; the receiver resumes from its partial.
pub(crate) fn resume_outgoing(inner: &Inner) {
    let mut out = inner.files.outgoing.lock().unwrap();
    for (id, o) in out.iter_mut() {
        o.sending = false;
        inner.send(Frame::FileOffer { id: *id, name: o.name.clone(), size: o.size, hash: o.hash });
    }
}

/// Receiver: an offer arrived.
pub(crate) fn offered(inner: &Arc<Inner>, id: u64, name: String, size: u64, hash: [u8; 32]) {
    let name = proto::safe_file_name(&name);
    let room = inner.cfg.free_space.and_then(|f| f(&inner.cfg.data_dir));
    if room.is_some_and(|room| size.saturating_add(DISK_RESERVE) > room) {
        inner.send(Frame::FileAnswer { id, accept: false, offset: 0 });
        inner.emit(Event::FileFailed { id, name, reason: "ruang disk tidak cukup".into(), incoming: true });
        return;
    }
    // a partial of the same content means the user already accepted it once
    let resuming = inner.files.partial(&hash).exists();
    let auto = resuming || (inner.auto_accept.load(std::sync::atomic::Ordering::Relaxed) && size <= AUTO_ACCEPT_MAX);
    inner.files.incoming.lock().unwrap().insert(id, Incoming { name: name.clone(), size, hash, accepted: false });
    if auto {
        tokio::spawn(answer(inner.clone(), id, true));
    } else {
        inner.emit(Event::FileOffer { id, name, size });
    }
}

/// Receiver: the user (or auto-accept) answered an offer.
pub(crate) async fn answer(inner: Arc<Inner>, id: u64, accept: bool) {
    let Some(inc) = inner.files.incoming.lock().unwrap().get(&id).cloned() else { return };
    if !accept {
        inner.files.incoming.lock().unwrap().remove(&id);
        inner.send(Frame::FileAnswer { id, accept: false, offset: 0 });
        return;
    }
    let part = inner.files.partial(&inc.hash);
    let mut offset = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
    if offset > inc.size {
        let _ = tokio::fs::remove_file(&part).await;
        offset = 0;
    }
    if let Some(i) = inner.files.incoming.lock().unwrap().get_mut(&id) {
        i.accepted = true;
    }
    inner.send(Frame::FileAnswer { id, accept: true, offset });
}

/// Sender: the receiver answered.
pub(crate) fn answered(inner: &Arc<Inner>, id: u64, accept: bool, offset: u64) {
    let mut out = inner.files.outgoing.lock().unwrap();
    let Some(o) = out.get_mut(&id) else { return };
    if !accept {
        let name = o.name.clone();
        out.remove(&id);
        drop(out);
        inner.emit(Event::FileFailed { id, name, reason: "ditolak oleh penerima".into(), incoming: false });
        return;
    }
    if o.sending {
        return;
    }
    o.sending = true;
    let o = o.clone();
    let inner = inner.clone();
    tokio::spawn(async move {
        match stream_file(&inner, id, &o, offset).await {
            Ok(()) => {
                inner.files.outgoing.lock().unwrap().remove(&id);
                inner.emit(Event::FileSent { id, name: o.name });
            }
            Err(e) => {
                let lost = inner.conn().map(|c| c.close_reason().is_some()).unwrap_or(true);
                if lost {
                    // kept: offered again after the reconnect and resumed
                    if let Some(x) = inner.files.outgoing.lock().unwrap().get_mut(&id) {
                        x.sending = false;
                    }
                } else {
                    inner.files.outgoing.lock().unwrap().remove(&id);
                    inner.emit(Event::FileFailed { id, name: o.name, reason: format!("{e:#}"), incoming: false });
                }
            }
        }
    });
}

async fn stream_file(inner: &Inner, id: u64, o: &Outgoing, offset: u64) -> Result<()> {
    ensure!(offset <= o.size, "offset di luar ukuran file");
    let conn = inner.conn()?;
    let mut file = tokio::fs::File::open(&o.path).await?;
    ensure!(file.metadata().await?.len() == o.size, "file berubah sejak dikirim");
    file.seek(std::io::SeekFrom::Start(offset)).await?;
    let mut s = conn.open_uni().await?;
    proto::write(&mut s, &Frame::Stream(StreamKind::File { id, offset })).await?;
    let mut buf = vec![0u8; CHUNK];
    let mut done = offset;
    let mut last = Instant::now();
    while done < o.size {
        let n = file.read(&mut buf).await?;
        ensure!(n > 0, "file terpotong saat dibaca");
        s.write_all(&buf[..n]).await?;
        done += n as u64;
        if last.elapsed() >= PROGRESS_EVERY {
            last = Instant::now();
            inner.emit(Event::FileProgress { id, name: o.name.clone(), done, total: o.size, incoming: false });
        }
    }
    s.finish()?;
    s.stopped().await?;
    Ok(())
}

/// Receiver: the bytes of an accepted offer, from `offset`.
pub(crate) async fn receive(inner: &Inner, id: u64, offset: u64, mut recv: RecvStream) {
    let Some(inc) = inner.files.incoming.lock().unwrap().get(&id).cloned() else { return };
    if !inc.accepted {
        return; // never asked for: ignore
    }
    match receive_inner(inner, id, &inc, offset, &mut recv).await {
        Ok(Some(path)) => {
            inner.files.incoming.lock().unwrap().remove(&id);
            inner.emit(Event::FileReceived { id, name: inc.name, path: path.display().to_string() });
        }
        Ok(None) => {} // interrupted: the partial stays for the resume
        Err(e) => {
            inner.files.incoming.lock().unwrap().remove(&id);
            inner.emit(Event::FileFailed { id, name: inc.name, reason: format!("{e:#}"), incoming: true });
        }
    }
}

/// `Ok(None)` when the stream broke off (resumable), `Err` when the content is wrong.
async fn receive_inner(inner: &Inner, id: u64, inc: &Incoming, offset: u64, recv: &mut RecvStream) -> Result<Option<PathBuf>> {
    tokio::fs::create_dir_all(&inner.files.partial_dir).await?;
    let part = inner.files.partial(&inc.hash);
    let mut file = tokio::fs::OpenOptions::new().create(true).append(true).open(&part).await?;
    if file.metadata().await?.len() != offset {
        drop(file);
        let _ = tokio::fs::remove_file(&part).await;
        bail!("data sebagian tidak cocok, kirim ulang");
    }
    let mut buf = vec![0u8; CHUNK];
    let mut done = offset;
    let mut last = Instant::now();
    while done < inc.size {
        let want = CHUNK.min((inc.size - done) as usize);
        let n = match recv.read(&mut buf[..want]).await {
            Ok(Some(n)) => n,
            Ok(None) | Err(_) => {
                file.flush().await?;
                return Ok(None);
            }
        };
        file.write_all(&buf[..n]).await?;
        done += n as u64;
        if last.elapsed() >= PROGRESS_EVERY {
            last = Instant::now();
            inner.emit(Event::FileProgress { id, name: inc.name.clone(), done, total: inc.size, incoming: true });
        }
    }
    file.flush().await?;
    drop(file);
    if hash_file(part.clone()).await? != inc.hash {
        let _ = tokio::fs::remove_file(&part).await;
        bail!("isi file tidak cocok dengan hash pengirim (rusak di jalan), kirim ulang");
    }
    // Mark of the Web: Windows treats the file as downloaded (SmartScreen, Office protected
    // view) instead of trusting whatever a phone sent; the stream moves with the rename
    #[cfg(windows)]
    tokio::fs::write(format!("{}:Zone.Identifier", part.display()), "[ZoneTransfer]
ZoneId=3
").await?;
    tokio::fs::create_dir_all(&inner.cfg.download_dir).await?;
    let dest = unique_path(&inner.cfg.download_dir, &inc.name);
    if tokio::fs::rename(&part, &dest).await.is_err() {
        // other volume: copy then remove
        tokio::fs::copy(&part, &dest).await?;
        tokio::fs::remove_file(&part).await?;
    }
    Ok(Some(dest))
}

fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let p = Path::new(name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let ext = p.extension().and_then(|s| s.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
    (0..)
        .map(|n| if n == 0 { dir.join(name) } else { dir.join(format!("{stem} ({n}){ext}")) })
        .find(|p| !p.exists())
        .unwrap()
}
