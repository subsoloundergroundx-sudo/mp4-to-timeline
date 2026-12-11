//! Phone -> PC link: lets the Android companion app send a video file over
//! the local Wi-Fi straight into the plugin.
//!
//! * UDP discovery: the phone broadcasts `MP4TT1 DISCOVER`, the PC answers
//!   `MP4TT1 HERE <tcp_port> <pc name>`. Uses a private magic string + ports,
//!   so it never talks to (or answers) other apps.
//! * Pairing: the plugin shows a 6-digit code. `PAIR <code> <device>` returns a
//!   long random token that the phone stores. Every later `SEND` must carry it.
//! * Transfer: `SEND <token> <size> <urlencoded name>\n` + raw bytes, answer `OK`.
//!
//! Std-only networking (plus the OS RNG), no GUI types, so it is unit-tested
//! on every platform.

use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const MAGIC: &str = "MP4TT1";
pub const DEFAULT_TCP_PORT: u16 = 47653;
pub const DEFAULT_UDP_PORT: u16 = 47654;
/// Canal de toques dos pads (UDP, sem confirmação: latência mínima).
pub const DEFAULT_PAD_PORT: u16 = 47655;
/// Recebe (pad, ligado?) do celular. Chamado na thread do canal de toques.
pub type PadHandler = std::sync::Arc<dyn Fn(u8, bool) + Send + Sync>;
/// Devolve a onda de cada pad (`SampleBank::slice_peaks`) para o celular desenhar.
pub type PeaksProvider = std::sync::Arc<dyn Fn() -> Vec<Vec<u8>> + Send + Sync>;
/// Colunas de onda por pad enviadas ao celular.
pub const PEAK_COLUMNS: usize = 44;
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_PAIR_FAILS: u32 = 5;

pub struct Config {
    /// 0 = let the OS pick (used by tests; discovery still announces it).
    pub tcp_port: u16,
    pub udp_port: u16,
    pub inbox_dir: PathBuf,
    pub store_path: PathBuf,
    pub pc_name: String,
}

struct Inner {
    cfg: Config,
    tcp_port: u16,
    udp_port: u16,
    code: Mutex<String>,
    fails: Mutex<u32>,
    tokens: Mutex<Vec<(String, String)>>,
    received: Mutex<Vec<PathBuf>>,
    pad_handler: Mutex<Option<PadHandler>>,
    peaks_provider: Mutex<Option<PeaksProvider>>,
    status: Mutex<String>,
}

pub struct PhoneLink {
    inner: Arc<Inner>,
}

fn rand_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).expect("OS random number generator");
    b
}

fn new_code() -> String {
    let n = u32::from_le_bytes(rand_bytes::<4>()) % 1_000_000;
    format!("{n:06}")
}

fn new_token() -> String {
    rand_bytes::<16>().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                match std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(v) => {
                        out.push(v);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Keeps only safe filename characters (the name comes from the network).
pub fn sanitize_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' })
        .collect();
    let cleaned = cleaned.trim_matches(|c| c == '.' || c == ' ').to_string();
    let cleaned: String = cleaned.chars().take(100).collect();
    if cleaned.is_empty() {
        "video.mp4".to_string()
    } else {
        cleaned
    }
}

/// Extensões que o plugin aceita (o ffmpeg empacotado converte todas).
pub const MEDIA_EXTS: [&str; 11] = ["mp4", "mov", "mkv", "m4v", "webm", "wav", "mp3", "m4a", "aac", "flac", "ogg"];

/// `true` se o nome termina numa extensão de áudio/vídeo suportada.
pub fn is_supported_media(name: &str) -> bool {
    name.rsplit_once('.')
        .map(|(_, ext)| MEDIA_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub fn local_ip() -> Option<IpAddr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("8.8.8.8:80").ok()?; // UDP connect sends nothing
    Some(s.local_addr().ok()?.ip())
}

impl Inner {
    fn set_status(&self, msg: impl Into<String>) {
        if let Ok(mut s) = self.status.lock() {
            *s = msg.into();
        }
    }

    fn load_tokens(&self) {
        if let Ok(text) = fs::read_to_string(&self.cfg.store_path) {
            let mut v = self.tokens.lock().unwrap();
            for line in text.lines() {
                if let Some((t, n)) = line.split_once('\t') {
                    if t.len() == 32 {
                        v.push((t.to_string(), n.to_string()));
                    }
                }
            }
        }
    }

    fn add_token(&self, token: &str, device: &str) {
        self.tokens.lock().unwrap().push((token.to_string(), device.to_string()));
        if let Some(dir) = self.cfg.store_path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&self.cfg.store_path) {
            let _ = writeln!(f, "{token}\t{device}");
        }
    }

    fn token_ok(&self, token: &str) -> bool {
        self.tokens.lock().unwrap().iter().any(|(t, _)| t == token)
    }
}

/// Resposta do `PEAKS`: `OK <pads> <colunas> <hex...>`. Cada pad ocupa `cols`
/// bytes em hexadecimal (2 dígitos), na ordem dos pads; pads faltando saem zerados.
pub fn format_peaks(pads: &[Vec<u8>], cols: usize) -> String {
    let mut out = format!("OK {} {}", pads.len(), cols);
    for pad in pads {
        out.push(' ');
        for c in 0..cols {
            let v = pad.get(c).copied().unwrap_or(0);
            out.push_str(&format!("{v:02x}"));
        }
    }
    out
}

fn reply(stream: &mut TcpStream, line: &str) {
    let _ = stream.write_all(format!("{line}\n").as_bytes());
    let _ = stream.flush();
}

fn handle_conn(inner: Arc<Inner>, mut stream: TcpStream) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    (&mut reader).take(2048).read_line(&mut line)?;
    let parts: Vec<&str> = line.trim_end().split(' ').collect();
    if parts.len() < 2 || parts[0] != MAGIC {
        reply(&mut stream, "ERR proto");
        return Ok(());
    }
    match parts[1] {
        "HELLO" if parts.len() >= 3 => {
            if inner.token_ok(parts[2]) {
                reply(&mut stream, &format!("OK {}", url_encode(&inner.cfg.pc_name)));
            } else {
                reply(&mut stream, "ERR auth");
            }
        }
        "PAIR" if parts.len() >= 3 => {
            let device = parts.get(3).map(|d| url_decode(d)).unwrap_or_else(|| "celular".into());
            let ok = {
                let code = inner.code.lock().unwrap();
                parts[2] == code.as_str()
            };
            if ok {
                let token = new_token();
                inner.add_token(&token, &device);
                *inner.code.lock().unwrap() = new_code();
                *inner.fails.lock().unwrap() = 0;
                inner.set_status(format!("pareado com {device}"));
                reply(&mut stream, &format!("OK {token}"));
            } else {
                let mut f = inner.fails.lock().unwrap();
                *f += 1;
                if *f >= MAX_PAIR_FAILS {
                    *f = 0;
                    *inner.code.lock().unwrap() = new_code(); // brute-force guard
                }
                reply(&mut stream, "ERR code");
            }
        }
        "SEND" if parts.len() >= 5 => {
            if !inner.token_ok(parts[2]) {
                reply(&mut stream, "ERR auth");
                return Ok(());
            }
            let size: u64 = match parts[3].parse() {
                Ok(s) if s > 0 && s <= MAX_FILE_BYTES => s,
                _ => {
                    reply(&mut stream, "ERR size");
                    return Ok(());
                }
            };
            let name = sanitize_filename(&url_decode(parts[4]));
            if !is_supported_media(&name) {
                reply(&mut stream, "ERR type");
                return Ok(());
            }
            fs::create_dir_all(&inner.cfg.inbox_dir)?;
            let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            let path = inner.cfg.inbox_dir.join(format!("{ms}_{name}"));
            inner.set_status(format!("recebendo {name}..."));
            let mut file = fs::File::create(&path)?;
            let copied = io::copy(&mut (&mut reader).take(size), &mut file)?;
            drop(file);
            if copied != size {
                let _ = fs::remove_file(&path);
                inner.set_status("envio interrompido");
                reply(&mut stream, "ERR short");
            } else {
                inner.set_status(format!("recebido {name}"));
                inner.received.lock().unwrap().push(path);
                reply(&mut stream, "OK");
            }
        }
        "PEAKS" if parts.len() >= 3 => {
            if !inner.token_ok(parts[2]) {
                reply(&mut stream, "ERR auth");
                return Ok(());
            }
            let provider = inner.peaks_provider.lock().ok().and_then(|g| g.clone());
            match provider {
                Some(p) => reply(&mut stream, &format_peaks(&p(), PEAK_COLUMNS)),
                None => reply(&mut stream, "ERR nopeaks"),
            }
        }
        _ => reply(&mut stream, "ERR proto"),
    }
    Ok(())
}

impl PhoneLink {
    pub fn start(cfg: Config) -> io::Result<PhoneLink> {
        // Old transfers are not needed after a restart; videos are big.
        let _ = fs::remove_dir_all(&cfg.inbox_dir);

        let listener = TcpListener::bind(("0.0.0.0", cfg.tcp_port)).or_else(|_| TcpListener::bind(("0.0.0.0", 0)))?;
        let tcp_port = listener.local_addr()?.port();
        let udp = UdpSocket::bind(("0.0.0.0", cfg.udp_port)).ok();
        let udp_port = udp.as_ref().and_then(|u| u.local_addr().ok()).map(|a| a.port()).unwrap_or(0);

        let inner = Arc::new(Inner {
            cfg,
            tcp_port,
            udp_port,
            code: Mutex::new(new_code()),
            fails: Mutex::new(0),
            tokens: Mutex::new(Vec::new()),
            received: Mutex::new(Vec::new()),
            pad_handler: Mutex::new(None),
            peaks_provider: Mutex::new(None),
            status: Mutex::new(if udp.is_some() { "aguardando celular".into() } else { "descoberta indisponivel (porta UDP ocupada)".into() }),
        });
        inner.load_tokens();

        let acc = inner.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                let inner = acc.clone();
                std::thread::spawn(move || {
                    let _ = handle_conn(inner, conn);
                });
            }
        });

        if let Some(udp) = udp {
            let disc = inner.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 256];
                while let Ok((n, from)) = udp.recv_from(&mut buf) {
                    if String::from_utf8_lossy(&buf[..n]).trim() == format!("{MAGIC} DISCOVER") {
                        let msg = format!("{MAGIC} HERE {} {}", disc.tcp_port, url_encode(&disc.cfg.pc_name));
                        let _ = udp.send_to(msg.as_bytes(), from);
                    }
                }
            });
        }

        // Toques dos pads: "P <token> <pad> <1|0>" em UDP. Sem resposta, sem fila:
        // o pacote vai direto ao handler. Token inválido é descartado.
        if let Ok(pad_sock) = UdpSocket::bind(("0.0.0.0", DEFAULT_PAD_PORT)) {
            let pads = inner.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 96];
                while let Ok((n, _from)) = pad_sock.recv_from(&mut buf) {
                    let text = String::from_utf8_lossy(&buf[..n]);
                    let parts: Vec<&str> = text.trim().split(' ').collect();
                    if parts.len() != 4 || parts[0] != "P" || !pads.token_ok(parts[1]) {
                        continue;
                    }
                    let (Ok(idx), on) = (parts[2].parse::<u8>(), parts[3] == "1") else { continue };
                    let handler = pads.pad_handler.lock().ok().and_then(|g| g.clone());
                    if let Some(h) = handler {
                        h(idx, on);
                    }
                }
            });
        }

        Ok(PhoneLink { inner })
    }

    /// Liga o pedido `PEAKS` do celular a uma função que devolve a onda dos pads.
    pub fn set_peaks_provider(&self, p: PeaksProvider) {
        if let Ok(mut g) = self.inner.peaks_provider.lock() {
            *g = Some(p);
        }
    }

    /// Liga os toques do celular a uma função (ex.: `Shared::pad_press`).
    pub fn set_pad_handler(&self, h: PadHandler) {
        if let Ok(mut g) = self.inner.pad_handler.lock() {
            *g = Some(h);
        }
    }

    pub fn code(&self) -> String {
        self.inner.code.lock().unwrap().clone()
    }
    pub fn tcp_port(&self) -> u16 {
        self.inner.tcp_port
    }
    pub fn udp_port(&self) -> u16 {
        self.inner.udp_port
    }
    pub fn status(&self) -> String {
        self.inner.status.lock().unwrap().clone()
    }
    pub fn paired_count(&self) -> usize {
        self.inner.tokens.lock().unwrap().len()
    }
    /// Files fully received since the last call (oldest first).
    pub fn take_received(&self) -> Vec<PathBuf> {
        std::mem::take(&mut *self.inner.received.lock().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpStream;
    use std::path::Path;

    fn start() -> (PhoneLink, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let link = PhoneLink::start(Config {
            tcp_port: 0,
            udp_port: 0,
            inbox_dir: dir.path().join("inbox"),
            store_path: dir.path().join("paired.txt"),
            pc_name: "PC TESTE".into(),
        })
        .unwrap();
        (link, dir)
    }

    fn talk(port: u16, header: &str, body: &[u8]) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(header.as_bytes()).unwrap();
        s.write_all(b"\n").unwrap();
        s.write_all(body).unwrap();
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line).unwrap();
        line.trim().to_string()
    }

    #[test]
    fn url_roundtrip_and_sanitize() {
        let s = "meu vídeo (1).mp4";
        assert_eq!(url_decode(&url_encode(s)), s);
        assert_eq!(url_decode("a+b%20c"), "a b c");
        assert_eq!(sanitize_filename("../../evil/..\\x.mp4"), "x.mp4");
        assert_eq!(sanitize_filename("..."), "video.mp4");
    }

    #[test]
    fn pair_then_send_file() {
        let (link, _dir) = start();
        let port = link.tcp_port();

        assert_eq!(talk(port, "MP4TT1 PAIR 000000x Phone", b""), "ERR code");
        let reply = talk(port, &format!("MP4TT1 PAIR {} Pixel", link.code()), b"");
        let token = reply.strip_prefix("OK ").expect("paired").to_string();
        assert_eq!(token.len(), 32);
        assert_eq!(link.paired_count(), 1);

        assert_eq!(talk(port, "MP4TT1 SEND badtoken 5 a.mp4", b"hello"), "ERR auth");
        assert_eq!(talk(port, &format!("MP4TT1 SEND {token} 5 meu%20v%C3%ADdeo.mp4"), b"hello"), "OK");

        let got = link.take_received();
        assert_eq!(got.len(), 1);
        assert_eq!(fs::read(&got[0]).unwrap(), b"hello");
        assert!(got[0].file_name().unwrap().to_string_lossy().ends_with("meu vídeo.mp4"));
        assert!(link.take_received().is_empty());
    }

    #[test]
    fn audio_formats_are_accepted_and_other_files_rejected() {
        assert!(is_supported_media("loop.WAV") && is_supported_media("a.mp3") && is_supported_media("b.m4a"));
        assert!(is_supported_media("c.mp4") && !is_supported_media("virus.exe") && !is_supported_media("semextensao"));

        let (link, _dir) = start();
        let port = link.tcp_port();
        let token = talk(port, &format!("MP4TT1 PAIR {} P", link.code()), b"")[3..].to_string();
        for name in ["beat.wav", "musica.mp3", "voz.m4a"] {
            assert_eq!(talk(port, &format!("MP4TT1 SEND {token} 3 {name}"), b"abc"), "OK", "{name}");
        }
        assert_eq!(talk(port, &format!("MP4TT1 SEND {token} 3 virus.exe"), b"abc"), "ERR type");
        assert_eq!(link.take_received().len(), 3);
    }

    #[test]
    fn short_upload_is_rejected_and_removed() {
        let (link, _dir) = start();
        let port = link.tcp_port();
        let token = talk(port, &format!("MP4TT1 PAIR {} P", link.code()), b"")[3..].to_string();
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(format!("MP4TT1 SEND {token} 100 a.mp4\nonly10byte").as_bytes()).unwrap();
        s.shutdown(std::net::Shutdown::Write).unwrap();
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "ERR short");
        assert!(link.take_received().is_empty());
    }

    #[test]
    fn discovery_answers_only_the_magic_string() {
        let (link, _dir) = start();
        if link.udp_port() == 0 {
            return;
        }
        let c = UdpSocket::bind("127.0.0.1:0").unwrap();
        c.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        c.send_to(b"MP4TT1 DISCOVER", ("127.0.0.1", link.udp_port())).unwrap();
        let mut buf = [0u8; 128];
        let (n, _) = c.recv_from(&mut buf).unwrap();
        let msg = String::from_utf8_lossy(&buf[..n]).to_string();
        assert_eq!(msg, format!("MP4TT1 HERE {} PC%20TESTE", link.tcp_port()));

        c.send_to(b"hello", ("127.0.0.1", link.udp_port())).unwrap();
        c.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        assert!(c.recv_from(&mut buf).is_err());
    }

    #[test]
    fn pairing_survives_restart() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = |d: &Path| Config {
            tcp_port: 0,
            udp_port: 0,
            inbox_dir: d.join("inbox"),
            store_path: d.join("paired.txt"),
            pc_name: "PC".into(),
        };
        let a = PhoneLink::start(cfg(dir.path())).unwrap();
        let token = talk(a.tcp_port(), &format!("MP4TT1 PAIR {} P", a.code()), b"")[3..].to_string();
        let b = PhoneLink::start(cfg(dir.path())).unwrap();
        assert_eq!(talk(b.tcp_port(), &format!("MP4TT1 HELLO {token}"), b""), "OK PC");
    }
}

#[cfg(test)]
mod peaks_format_tests {
    use super::*;

    #[test]
    fn format_peaks_has_header_and_hex_per_pad() {
        let s = format_peaks(&[vec![0, 255, 16], vec![1]], 3);
        assert_eq!(s, "OK 2 3 00ff10 010000");
    }
}
