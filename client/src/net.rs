//! Network + decode thread: reads the agent's stream, decodes H.264 with zero
//! frame delay and publishes the latest picture for the render thread.
//! Protocol: see agent/main.swift.

use std::io::{self, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use openh264::decoder::Decoder;
use openh264::formats::YUVSource;
use winit::event_loop::EventLoopProxy;

use crate::tunnel::Tunnel;

const VIDEO: u8 = 1;
const INFO: u8 = 2;
const PONG: u8 = 3;
const PING: u8 = 10;
const KEYFRAME_REQUEST: u8 = 11;
pub const MOUSE_MOVE: u8 = 20;
pub const MOUSE_BUTTON: u8 = 21;
pub const SCROLL: u8 = 22;
pub const KEY: u8 = 23;

#[derive(Debug, Clone)]
pub enum UserEvent {
    NewFrame,
    Status(String),
}

/// Tightly packed I420 picture (strides == widths).
#[derive(Default)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

#[derive(Default)]
pub struct Slot {
    pub frame: Frame,
    /// Set by the network thread, cleared by the renderer once uploaded.
    pub fresh: bool,
}

#[derive(Default)]
pub struct Stats {
    pub frames: AtomicU64,
    pub bytes: AtomicU64,
    pub decode_us: AtomicU64,
    pub rtt_us: AtomicU64,
}

#[derive(Default)]
pub struct Shared {
    pub slot: Mutex<Slot>,
    pub stats: Stats,
    /// Write half of the current connection (None while disconnected).
    writer: Mutex<Option<Arc<Mutex<TcpStream>>>>,
}

impl Shared {
    /// Sends an input message to the Mac; silently dropped while disconnected.
    pub fn send(&self, kind: u8, payload: &[u8]) {
        let w = self.writer.lock().unwrap().clone();
        if let Some(w) = w {
            let _ = write_msg(&w, kind, payload);
        }
    }
}

static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);
fn now_us() -> u64 {
    EPOCH.elapsed().as_micros() as u64
}

/// Where the agent is reached.
#[derive(Clone, Debug)]
pub enum Target {
    /// Through an SSH tunnel to this host (default; the agent listens on loopback only).
    Ssh { host: String, port: u16 },
    /// Plain TCP to host:port (agent started with --listen-any; no authentication).
    Direct(String),
}

/// Resolves the target to a local address, opening/reusing the SSH tunnel if needed.
fn resolve(target: &Target, tunnel: &mut Option<Tunnel>) -> io::Result<String> {
    match target {
        Target::Direct(addr) => Ok(addr.clone()),
        Target::Ssh { host, port } => {
            if !tunnel.as_mut().is_some_and(|t| t.alive()) {
                *tunnel = None;
                *tunnel = Some(Tunnel::open(host, *port)?);
            }
            Ok(format!("127.0.0.1:{}", tunnel.as_ref().unwrap().local_port))
        }
    }
}

fn describe(target: &Target) -> String {
    match target {
        Target::Ssh { host, .. } => format!("{host} via SSH"),
        Target::Direct(addr) => addr.clone(),
    }
}

pub fn spawn(target: Target, shared: Arc<Shared>, proxy: EventLoopProxy<UserEvent>) {
    thread::Builder::new()
        .name("net".into())
        .spawn(move || {
            let mut tunnel = None;
            loop {
                let _ = proxy.send_event(UserEvent::Status(format!("connexion \u{e0} {}\u{2026}", describe(&target))));
                let result = resolve(&target, &mut tunnel).and_then(|addr| session(&addr, &shared, &proxy));
                if let Err(e) = result {
                    eprintln!("session ended: {e}");
                    let _ = proxy.send_event(UserEvent::Status(format!("d\u{e9}connect\u{e9} ({e})")));
                }
                thread::sleep(Duration::from_secs(1));
            }
        })
        .expect("spawn net thread");
}

fn write_msg(w: &Mutex<TcpStream>, kind: u8, payload: &[u8]) -> io::Result<()> {
    let mut msg = Vec::with_capacity(5 + payload.len());
    msg.push(kind);
    msg.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    msg.extend_from_slice(payload);
    w.lock().unwrap().write_all(&msg)
}

fn session(addr: &str, shared: &Shared, proxy: &EventLoopProxy<UserEvent>) -> io::Result<()> {
    let sock = addr
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "adresse introuvable"))?;
    let stream = TcpStream::connect_timeout(&sock, Duration::from_secs(3))?;
    stream.set_nodelay(true)?;
    let writer = Arc::new(Mutex::new(stream.try_clone()?));
    let mut reader = BufReader::with_capacity(1 << 20, stream);
    *shared.writer.lock().unwrap() = Some(writer.clone());
    struct ClearWriter<'a>(&'a Shared);
    impl Drop for ClearWriter<'_> {
        fn drop(&mut self) {
            *self.0.writer.lock().unwrap() = None;
        }
    }
    let _clear = ClearWriter(shared);

    // Ping every 500 ms to measure the round-trip time.
    let alive = Arc::new(AtomicBool::new(true));
    {
        let (writer, alive) = (writer.clone(), alive.clone());
        thread::spawn(move || {
            while alive.load(Relaxed) {
                if write_msg(&writer, PING, &now_us().to_le_bytes()).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(500));
            }
        });
    }
    struct StopPing(Arc<AtomicBool>);
    impl Drop for StopPing {
        fn drop(&mut self) {
            self.0.store(false, Relaxed);
        }
    }
    let _stop = StopPing(alive);

    let mut decoder = Decoder::new().map_err(io::Error::other)?;
    let mut buf = Vec::with_capacity(1 << 20);
    let mut last_kf_request: Option<Instant> = None;
    let mut header = [0u8; 5];

    loop {
        reader.read_exact(&mut header)?;
        let kind = header[0];
        let len = u32::from_le_bytes(header[1..5].try_into().unwrap()) as usize;
        if len > 64 << 20 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "message trop grand"));
        }
        buf.resize(len, 0);
        reader.read_exact(&mut buf)?;

        match kind {
            INFO if len >= 8 => {
                let w = u32::from_le_bytes(buf[0..4].try_into().unwrap());
                let h = u32::from_le_bytes(buf[4..8].try_into().unwrap());
                let _ = proxy.send_event(UserEvent::Status(format!("connecté · {w}×{h}")));
            }
            PONG if len >= 8 => {
                let sent = u64::from_le_bytes(buf[0..8].try_into().unwrap());
                shared.stats.rtt_us.store(now_us().saturating_sub(sent), Relaxed);
            }
            VIDEO if len > 9 => {
                let au = &buf[9..];
                shared.stats.bytes.fetch_add(au.len() as u64, Relaxed);
                let t0 = Instant::now();
                match decoder.decode(au) {
                    Ok(Some(yuv)) => {
                        publish(shared, &yuv);
                        shared.stats.decode_us.fetch_add(t0.elapsed().as_micros() as u64, Relaxed);
                        shared.stats.frames.fetch_add(1, Relaxed);
                        let _ = proxy.send_event(UserEvent::NewFrame);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        // Broken reference chain: ask for a fresh keyframe (at most every 250 ms).
                        if last_kf_request.is_none_or(|t| t.elapsed() > Duration::from_millis(250)) {
                            eprintln!("decode error ({e}), requesting keyframe");
                            write_msg(&writer, KEYFRAME_REQUEST, &[])?;
                            last_kf_request = Some(Instant::now());
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Copies the decoder's picture (which has padded strides) into the shared slot.
fn publish(shared: &Shared, yuv: &impl YUVSource) {
    let (w, h) = yuv.dimensions();
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let (sy, su, sv) = yuv.strides();
    let mut slot = shared.slot.lock().unwrap();
    let f = &mut slot.frame;
    f.width = w as u32;
    f.height = h as u32;
    pack(&mut f.y, yuv.y(), w, h, sy);
    pack(&mut f.u, yuv.u(), cw, ch, su);
    pack(&mut f.v, yuv.v(), cw, ch, sv);
    slot.fresh = true;
}

fn pack(dst: &mut Vec<u8>, src: &[u8], w: usize, h: usize, stride: usize) {
    dst.resize(w * h, 0);
    for (row, out) in dst.chunks_exact_mut(w).enumerate() {
        out.copy_from_slice(&src[row * stride..row * stride + w]);
    }
}

/// Connects, decodes the first picture and saves it as a PNG (debug helper:
/// `macremote-client --snapshot out.png [host[:port]]`).
pub fn snapshot(target: &Target, path: &str) -> io::Result<()> {
    let mut tunnel = None;
    let addr = resolve(target, &mut tunnel)?;
    let sock = addr
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "adresse introuvable"))?;
    let stream = TcpStream::connect_timeout(&sock, Duration::from_secs(3))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::with_capacity(1 << 20, stream);
    let mut decoder = Decoder::new().map_err(io::Error::other)?;
    let mut header = [0u8; 5];
    let mut buf = Vec::new();
    loop {
        reader.read_exact(&mut header)?;
        let len = u32::from_le_bytes(header[1..5].try_into().unwrap()) as usize;
        buf.resize(len, 0);
        reader.read_exact(&mut buf)?;
        if header[0] != VIDEO || len <= 9 {
            continue;
        }
        if let Ok(Some(yuv)) = decoder.decode(&buf[9..]) {
            let (w, h) = yuv.dimensions();
            let mut rgb = vec![0u8; w * h * 3];
            yuv.write_rgb8(&mut rgb);
            let file = std::io::BufWriter::new(std::fs::File::create(path)?);
            let mut enc = png::Encoder::new(file, w as u32, h as u32);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().map_err(io::Error::other)?.write_image_data(&rgb).map_err(io::Error::other)?;
            eprintln!("saved {w}x{h} to {path}");
            return Ok(());
        }
    }
}
