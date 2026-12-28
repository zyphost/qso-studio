//! QSO Studio on the local network: http://<this computer>:8075 is the app, for
//! the desktop window and for a phone or tablet: the same pages and controls. The page itself is
//! Resources/web, built into the program; its data comes from /api/... (JSON).
//!
//! Anyone on the network can use it, controls included. What keeps other web sites (open in a
//! browser on the network) out: requests must name this computer as their Host (no DNS
//! rebinding), and actions must be JSON from this page's own origin, which a page elsewhere can't
//! send (no CORS here, so the browser's preflight fails).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct ActionResult {
    pub ok: bool,
    pub message: String,
}

impl ActionResult {
    pub fn ok() -> ActionResult {
        ActionResult { ok: true, message: String::new() }
    }
    pub fn ok_with(m: impl Into<String>) -> ActionResult {
        ActionResult { ok: true, message: m.into() }
    }
    pub fn fail(m: impl Into<String>) -> ActionResult {
        ActionResult { ok: false, message: m.into() }
    }
}

/// What the server asks the station for.
pub trait Handler: Send + Sync + 'static {
    fn support_report(&self) -> Option<Vec<u8>> {
        None
    }

    /// A PNG for GET /api/sstv-image, and whether it changes (a preview) or never does.
    fn sstv_image(&self, _query: &HashMap<String, String>, _local: bool) -> Option<(Vec<u8>, bool)> {
        None
    }

    /// POST /api/sstv-picture from this computer's page: a PNG to send by SSTV.
    fn sstv_picture(&self, _query: &HashMap<String, String>, _png: &[u8]) -> ActionResult {
        ActionResult::fail("Not available")
    }

    /// JSON for GET /api/<name>; None: not found.
    fn api(&self, name: &str, query: &HashMap<String, String>, local: bool) -> Option<Vec<u8>>;
    /// Runs a control action.
    fn perform(&self, action: &str, value: Option<&str>, local: bool) -> ActionResult;
}

struct File {
    kind: &'static str,
    data: Vec<u8>,
}

// The page, built in. (QSOSTUDIO_WEB_DIR serves it from a folder instead, read on every request,
// for working on it.)
const BUILT_IN: &[(&str, &[u8])] = &[
    ("/index.html", include_bytes!("../../../Resources/web/index.html")),
    ("/app.js", include_bytes!("../../../Resources/web/app.js")),
    ("/themes.js", include_bytes!("../../../Resources/web/themes.js")),
    ("/app.css", include_bytes!("../../../Resources/web/app.css")),
    ("/manifest.webmanifest", include_bytes!("../../../Resources/web/manifest.webmanifest")),
    ("/vendor/leaflet.js", include_bytes!("../../../Resources/web/vendor/leaflet.js")),
    ("/vendor/leaflet.css", include_bytes!("../../../Resources/web/vendor/leaflet.css")),
    ("/vendor/LICENSE-leaflet.txt", include_bytes!("../../../Resources/web/vendor/LICENSE-leaflet.txt")),
    ("/vendor/political.json", include_bytes!("../../../Resources/web/vendor/political.json")),
    ("/vendor/LICENSE-naturalearth.txt", include_bytes!("../../../Resources/web/vendor/LICENSE-naturalearth.txt")),
    ("/icon-180.png", include_bytes!("../../../Resources/icons/icon-180.png")),
    ("/icon-512.png", include_bytes!("../../../Resources/icons/icon-512.png")),
    ("/icon-32.png", include_bytes!("../../../Resources/icons/icon-32.png")),
];

fn content_type(path: &str) -> Option<&'static str> {
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "webmanifest" => "application/manifest+json",
        "json" => "application/json",
        "txt" => "text/plain; charset=utf-8",
        _ => return None,
    })
}

/// The page's files, and its version stamp: index.html gets it on its script and style links
/// ("?v=…", from the files' contents), so a phone never runs a stale copy after an update.
fn load_files() -> (HashMap<String, File>, String) {
    let mut raw: Vec<(String, Vec<u8>)> = Vec::new();
    if let Some(dir) = dev_dir() {
        fn walk(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<(String, Vec<u8>)>) {
            let Ok(rd) = std::fs::read_dir(dir) else { return };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(root, &p, out);
                } else if let Ok(d) = std::fs::read(&p) {
                    let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                    out.push((format!("/{rel}"), d));
                }
            }
        }
        walk(&dir, &dir, &mut raw);
        for (p, d) in BUILT_IN.iter().filter(|(p, _)| p.starts_with("/icon-")) {
            raw.push((p.to_string(), d.to_vec()));
        }
    } else {
        raw = BUILT_IN.iter().map(|(p, d)| (p.to_string(), d.to_vec())).collect();
    }
    raw.sort_by(|a, b| a.0.cmp(&b.0));
    let mut stamp: u64 = 1469598103934665603;
    let mut out = HashMap::new();
    for (p, d) in raw {
        let Some(kind) = content_type(&p) else { continue };
        for b in &d {
            stamp = (stamp ^ *b as u64).wrapping_mul(1099511628211);
        }
        out.insert(p, File { kind, data: d });
    }
    let v = radix36(stamp % 0xFFFF_FFFF);
    if let Some(page) = out.get_mut("/index.html") {
        let html = String::from_utf8_lossy(&page.data).replace("{{v}}", &v);
        page.data = html.into_bytes();
    }
    (out, v)
}

fn radix36(mut n: u64) -> String {
    const D: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut s = Vec::new();
    while n > 0 {
        s.push(D[(n % 36) as usize]);
        n /= 36;
    }
    s.reverse();
    String::from_utf8(s).unwrap()
}

fn dev_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("QSOSTUDIO_WEB_DIR").map(std::path::PathBuf::from)
}

/// The page runs only its own scripts and talks only to this server; map tiles come from Esri.
/// No other site may show it in a frame (so it can't be overlaid to trick a tap on a control).
const PAGE_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
img-src 'self' data: https://server.arcgisonline.com; connect-src 'self'; object-src 'none'; \
base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// Connections open at once; past this new ones are refused, so a device on the network can't
/// tie the server up with idle connections.
const MAX_CONNECTIONS: usize = 32;
/// Kept for this computer (the desktop window's Stop and Halt Tx) however busy the network is.
const LOOPBACK_RESERVED: usize = 4;
/// One device on the network can't hold more than this many at once.
const MAX_PER_PEER: usize = 8;
/// A request must have arrived within this long of being accepted, however slowly it trickles in.
const REQUEST_DEADLINE: Duration = Duration::from_secs(15);

/// A response must be taken within this long, so a device that stops reading (or reads a byte at
/// a time) can't keep its connection forever. A whole log on slow Wi-Fi takes a few seconds.
const RESPONSE_DEADLINE: Duration = Duration::from_secs(60);

/// The connections open now, in all and from each address on the network.
#[derive(Default)]
struct Slots {
    open: usize,
    by_peer: HashMap<IpAddr, usize>,
}

impl Slots {
    /// Takes a slot for `peer`, if its share and the total allow.
    fn take(&mut self, peer: IpAddr) -> bool {
        if peer.is_loopback() {
            if self.open >= MAX_CONNECTIONS {
                return false;
            }
        } else {
            let mine = self.by_peer.get(&peer).copied().unwrap_or(0);
            if self.open >= MAX_CONNECTIONS - LOOPBACK_RESERVED || mine >= MAX_PER_PEER {
                return false;
            }
            self.by_peer.insert(peer, mine + 1);
        }
        self.open += 1;
        true
    }

    fn give_back(&mut self, peer: IpAddr) {
        self.open = self.open.saturating_sub(1);
        if let Some(n) = self.by_peer.get_mut(&peer) {
            *n -= 1;
            if *n == 0 {
                self.by_peer.remove(&peer);
            }
        }
    }
}

/// One connection's slot, held for as long as its thread runs.
struct Slot<'a> {
    server: &'a WebServer,
    peer: IpAddr,
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.server.slots().give_back(self.peer);
    }
}

pub(crate) fn bind(port: u16, local_only: bool) -> std::io::Result<TcpListener> {
    let ip = if local_only { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED };
    #[cfg(windows)]
    {
        bind_exclusive(ip, port)
    }
    #[cfg(target_os = "macos")]
    {
        use socket2::{Domain, Socket, Type};

        // macOS permits overlapping loopback and wildcard listeners with SO_REUSEADDR.
        // Claim the requested address first, then check the other address while we
        // still hold the first. Only the requested socket ever starts listening.
        // Keep address reuse for prompt rebinding after an HTTP connection closes.
        let reserve = |addr: SocketAddr| -> std::io::Result<Socket> {
            let socket = Socket::new(Domain::IPV4, Type::STREAM, None)?;
            socket.set_reuse_address(true)?;
            socket.bind(&addr.into())?;
            Ok(socket)
        };
        let socket = reserve((ip, port).into())?;
        let bound = socket.local_addr()?.as_socket().expect("bound IPv4 socket");
        let other = if local_only { Ipv4Addr::UNSPECIFIED } else { Ipv4Addr::LOCALHOST };
        let _guard = reserve((other, bound.port()).into())?;
        socket.listen(128)?;
        Ok(socket.into())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        TcpListener::bind((ip, port))
    }
}

#[cfg(windows)]
fn bind_exclusive(ip: Ipv4Addr, port: u16) -> std::io::Result<TcpListener> {
    use std::io::Error;
    use std::mem::{size_of, MaybeUninit};
    use std::os::windows::io::{AsRawSocket, FromRawSocket, OwnedSocket};
    use std::ptr::{from_ref, null};
    use std::sync::OnceLock;
    use windows_sys::Win32::Networking::WinSock as ws;

    // Keep the Winsock session alive for the process, as std does for its own sockets.
    static WINSOCK: OnceLock<i32> = OnceLock::new();
    let init = *WINSOCK.get_or_init(|| {
        let mut data = MaybeUninit::uninit();
        // Winsock receives writable storage for its WSADATA result.
        unsafe { ws::WSAStartup(0x0202, data.as_mut_ptr()) }
    });
    if init != 0 {
        return Err(Error::from_raw_os_error(init));
    }

    // A default Windows wildcard listener can overlap a loopback listener on the same port.
    // Reserve this socket exclusively before bind and keep it for the server.
    // Null protocol info selects the IPv4 TCP provider from the three explicit arguments.
    let raw = unsafe {
        ws::WSASocketW(ws::AF_INET.into(), ws::SOCK_STREAM, ws::IPPROTO_TCP, null(), 0, ws::WSA_FLAG_NO_HANDLE_INHERIT | ws::WSA_FLAG_OVERLAPPED)
    };
    if raw == ws::INVALID_SOCKET {
        return Err(Error::from_raw_os_error(unsafe { ws::WSAGetLastError() }));
    }
    // Successful WSASocketW returns an owned socket; close it on all early returns.
    let socket = unsafe { OwnedSocket::from_raw_socket(raw as _) };
    let enabled = 1_i32;
    let address = ws::SOCKADDR_IN {
        sin_family: ws::AF_INET,
        sin_port: port.to_be(),
        // The octets are already in network order. Preserve those bytes in S_addr's memory.
        sin_addr: ws::IN_ADDR { S_un: ws::IN_ADDR_0 { S_addr: u32::from_ne_bytes(ip.octets()) } },
        sin_zero: [0; 8],
    };
    let raw = socket.as_raw_socket() as ws::SOCKET;
    // The option and sockaddr pointers reference initialized objects of the passed sizes.
    unsafe {
        if ws::setsockopt(raw, ws::SOL_SOCKET, ws::SO_EXCLUSIVEADDRUSE, from_ref(&enabled).cast(), size_of::<i32>() as i32) == ws::SOCKET_ERROR
            || ws::bind(raw, from_ref(&address).cast(), size_of::<ws::SOCKADDR_IN>() as i32) == ws::SOCKET_ERROR
            || ws::listen(raw, 128) == ws::SOCKET_ERROR
        {
            return Err(Error::from_raw_os_error(ws::WSAGetLastError()));
        }
    }
    Ok(TcpListener::from(socket))
}

// A dry run must never open an existing live station on a conflicting port.
fn instance_path(simulated: bool) -> &'static str {
    if simulated { "/api/qso-studio-dry-run" } else { "/api/qso-studio-instance" }
}

const INSTANCE_RESPONSE: &[u8] = b"HTTP/1.1 204 No Content\r\nX-QSO-Studio-Instance: 1\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";

/// Identifies another QSO Studio listener on this computer after a bind conflict.
pub fn is_qso_studio(port: u16) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    let Ok(mut s) = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)) else { return false };
    let path = instance_path(crate::files::simulate());
    let request = format!("HEAD {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    if s.set_write_timeout(Some(Duration::from_millis(300))).is_err() || s.write_all(request.as_bytes()).is_err() {
        return false;
    }

    let mut response = [0; INSTANCE_RESPONSE.len()];
    let mut received = 0;
    while received < response.len() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || s.set_read_timeout(Some(remaining)).is_err() {
            return false;
        }
        match s.read(&mut response[received..]) {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Ok(0) | Err(_) => return false,
            Ok(n) => received += n,
        }
        if response[..received] != INSTANCE_RESPONSE[..received] {
            return false;
        }
    }
    true
}

pub struct WebServer {
    port: u16,
    handler: Arc<dyn Handler>,
    files: Mutex<(Arc<HashMap<String, File>>, String)>,
    running: AtomicBool,
    slots: Mutex<Slots>,
    /// "Web page on the local network" off: listen on localhost only (the desktop window still
    /// needs the server), and refuse anything that isn't from this computer.
    local_only: AtomicBool,
    /// Bumped when `local_only` changes, so the accept loop rebinds.
    generation: std::sync::atomic::AtomicU64,
    /// The address actually listened on.
    pub bound: Mutex<Option<SocketAddr>>,
}

impl WebServer {
    pub(crate) fn new(port: u16, local_only: bool, handler: Arc<dyn Handler>) -> Arc<WebServer> {
        let (f, v) = load_files();
        Arc::new(WebServer {
            port,
            handler,
            files: Mutex::new((Arc::new(f), v)),
            running: AtomicBool::new(false),
            slots: Mutex::new(Slots::default()),
            local_only: AtomicBool::new(local_only),
            generation: std::sync::atomic::AtomicU64::new(0),
            bound: Mutex::new(None),
        })
    }

    /// Serves the startup listener, then rebinds when the network setting changes.
    pub(crate) fn start(self: &Arc<Self>, listener: TcpListener) {
        self.running.store(true, Ordering::SeqCst);
        let gen = self.generation.load(Ordering::SeqCst);
        let me = self.clone();
        std::thread::Builder::new()
            .name("web".into())
            .spawn(move || {
                *me.bound.lock().unwrap() = listener.local_addr().ok();
                me.serve(listener, gen);
                let mut warned = false;
                while me.running.load(Ordering::SeqCst) {
                    let gen = me.generation.load(Ordering::SeqCst);
                    let local_only = me.local_only.load(Ordering::SeqCst);
                    match bind(me.port, local_only) {
                        Ok(l) => {
                            warned = false;
                            *me.bound.lock().unwrap() = l.local_addr().ok();
                            me.serve(l, gen);
                        }
                        Err(e) => {
                            *me.bound.lock().unwrap() = None;
                            if !warned {
                                eprintln!("QSO Studio: can't listen on port {}: {e} (trying again every 5 s)", me.port);
                                warned = true;
                            }
                            std::thread::sleep(Duration::from_secs(5));
                        }
                    }
                }
            })
            .expect("web thread");
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        self.wake();
    }

    /// Only this computer (the setting is off), or the local network too. Takes effect at once:
    /// the server moves to the new address.
    pub fn set_local_only(&self, local: bool) {
        if self.local_only.swap(local, Ordering::SeqCst) != local {
            self.generation.fetch_add(1, Ordering::SeqCst);
            self.wake();
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Wakes the accept loop so it sees a change.
    fn wake(&self) {
        let _ = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], self.port)), Duration::from_millis(200));
    }

    fn serve(self: &Arc<Self>, l: TcpListener, gen: u64) {
        for s in l.incoming() {
            if !self.running.load(Ordering::SeqCst) || self.generation.load(Ordering::SeqCst) != gen {
                return;
            }
            let Ok(s) = s else { continue };
            let Ok(peer) = s.peer_addr().map(|a| a.ip()) else { continue };
            if self.local_only.load(Ordering::SeqCst) && !peer.is_loopback() {
                continue;
            }
            if !self.slots().take(peer) {
                drop(s);
                continue;
            }
            let me = self.clone();
            let spawned = std::thread::Builder::new().name("web-conn".into()).spawn(move || {
                // Given back however the connection ends, a panic in a handler included: a leaked
                // slot would shut a phone out for good after a few failures.
                let _slot = Slot { server: &me, peer };
                me.connection(s);
            });
            if spawned.is_err() {
                self.slots().give_back(peer);
            }
        }
    }

    /// The connection count stays usable after a panic elsewhere left its lock poisoned.
    fn slots(&self) -> std::sync::MutexGuard<'_, Slots> {
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn connection(&self, s: TcpStream) {
        self.connection_by(s, Instant::now() + REQUEST_DEADLINE);
    }

    fn connection_by(&self, mut s: TcpStream, deadline: Instant) {
        let local = s.peer_addr().is_ok_and(|peer| peer.ip().is_loopback());
        // Never hold a connection open: each read waits 10 s at most, and the whole request must
        // be in by the deadline (a byte every few seconds would otherwise keep it forever).
        let _ = s.set_nodelay(true);
        let mut buf = Vec::with_capacity(4096);
        let mut chunk = [0u8; 16_384];
        // Only new bytes are searched for the end of the head, and the head is read once: a
        // request trickled in a byte at a time costs no more than one sent whole.
        let mut scanned: usize = 0;
        let mut head: Option<(Request, usize, usize)> = None;
        let req = loop {
            if head.is_none() {
                let from = scanned.saturating_sub(3);
                if let Some(end) = find(&buf[from..], b"\r\n\r\n").map(|i| from + i) {
                    let (mut r, length) = read_head(&buf[..end]);
                    // Only this computer may send a picture larger than other requests.
                    if !local && length > BODY_LIMIT {
                        r.too_large = true;
                    }
                    head = Some((r, end + 4, length));
                }
                scanned = buf.len();
            }
            if let Some((mut r, start, length)) = head.take() {
                if complete(&mut r, length, &buf[start..]) {
                    break r;
                }
                head = Some((r, start, length));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let most = head.as_ref().map_or(0, |(_, start, length)| start + length).max(32_768);
            if buf.len() > most || left.is_zero() || s.set_read_timeout(Some(left.min(Duration::from_secs(10)))).is_err() {
                return;
            }
            match s.read(&mut chunk) {
                // Linux never restarts a socket read that has a timeout after a signal: try again,
                // within the same deadline, rather than drop a healthy request.
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        };
        if req.method.is_empty() {
            self.send(&mut s, "400 Bad Request", "text/plain", b"Bad request\n", false, "no-store", None);
        } else if req.too_large {
            let (kind, body) = too_large(&req.path);
            self.send(&mut s, "413 Content Too Large", kind, &body, false, "no-store", None);
        } else {
            self.respond(&mut s, &req);
        }
    }

    fn respond(&self, s: &mut TcpStream, r: &Request) {
        // Check the actual peer again after reading the request. Sharing may have been
        // disabled while the connection was waiting for its body.
        let local = s.peer_addr().is_ok_and(|peer| peer.ip().is_loopback());
        if !local && self.local_only.load(Ordering::SeqCst) {
            return;
        }
        if !host_allowed(r) {
            self.send(s, "421 Misdirected Request", "text/plain", b"Use this computer's address or name\n", false, "no-store", None);
            return;
        }
        if local && r.method == "HEAD" && r.path == instance_path(crate::files::simulate()) {
            let _ = write_by(s, INSTANCE_RESPONSE, Instant::now() + Duration::from_secs(10));
            return;
        }
        if dev_dir().is_some() {
            let (f, v) = load_files();
            *self.files.lock().unwrap_or_else(|e| e.into_inner()) = (Arc::new(f), v);
        }
        let files = self.files.lock().unwrap_or_else(|e| e.into_inner()).0.clone();
        let path = if r.path == "/" { "/index.html" } else { r.path.as_str() };
        let m = r.method.as_str();
        if (m == "GET" || m == "HEAD") && files.contains_key(path) {
            let f = &files[path];
            // The page itself is always fetched fresh; its scripts and styles carry a version
            // stamp, so they can be kept.
            let html = f.kind.starts_with("text/html");
            let cache = if html { "no-store" } else { "max-age=86400" };
            self.send(s, "200 OK", f.kind, &f.data, m == "HEAD", cache, if html { Some(PAGE_POLICY) } else { None });
        } else if r.path == "/api/support-report" {
            if !support_report_allowed(r, s.peer_addr().ok()) {
                self.send(s, "403 Forbidden", "text/plain", b"Support report is available from this computer's page\n", false, "no-store", None);
            } else if let Some(report) = self.handler.support_report() {
                self.send(s, "200 OK", "application/json", &report, false, "no-store", None);
            } else {
                self.send(s, "503 Service Unavailable", "text/plain", b"Support report unavailable\n", false, "no-store", None);
            }
        } else if m == "POST" && r.path == PICTURE_PATH {
            let res = if !local {
                ActionResult::fail("Send pictures from the station computer.")
            } else if !from_own_upload(r) {
                ActionResult::fail("Not from this page")
            } else {
                self.handler.sstv_picture(&r.query, &r.body)
            };
            let out = serde_json::json!({"ok": res.ok, "message": res.message}).to_string();
            self.send(s, if res.ok { "200 OK" } else { "403 Forbidden" }, "application/json", out.as_bytes(), false, "no-store", None);
        } else if m == "GET" && r.path == "/api/sstv-image" {
            match self.handler.sstv_image(&r.query, local) {
                Some((png, true)) => self.send(s, "200 OK", "image/png", &png, false, "no-store", None),
                Some((png, false)) => self.send(s, "200 OK", "image/png", &png, false, "private, max-age=604800, immutable", None),
                None => self.send(s, "404 Not Found", "text/plain", b"Not found\n", false, "no-store", None),
            }
        } else if m == "GET" && r.path.starts_with("/api/") && r.path != "/api/action" {
            let name = &r.path[5..];
            match self.handler.api(name, &r.query, local) {
                Some(body) => self.send(s, "200 OK", "application/json", &body, false, "no-store", None),
                None => self.send(s, "404 Not Found", "text/plain", b"Not found\n", false, "no-store", None),
            }
        } else if m == "POST" && r.path == "/api/action" {
            if !from_own_page(r) {
                let out = serde_json::json!({"ok": false, "message": "Not from this page"}).to_string();
                self.send(s, "403 Forbidden", "application/json", out.as_bytes(), false, "no-store", None);
                return;
            }
            let json: serde_json::Value = serde_json::from_slice(&r.body).unwrap_or(serde_json::Value::Null);
            let action = json.get("action").and_then(|v| v.as_str()).unwrap_or("");
            // The page sends every value as a string or null. Anything else is refused rather than
            // read as no value, which means "off" or "stop" to several controls.
            let res = match json.get("value").filter(|v| !v.is_null()) {
                Some(v) if !v.is_string() => ActionResult::fail("Send the action value as a string or null."),
                v => self.handler.perform(action, v.and_then(|v| v.as_str()), local),
            };
            let out = serde_json::json!({"ok": res.ok, "message": res.message}).to_string();
            self.send(s, if res.ok { "200 OK" } else { "403 Forbidden" }, "application/json", out.as_bytes(), false, "no-store", None);
        } else if r.path == "/" || r.path == "/api/action" {
            self.send(s, "405 Method Not Allowed", "text/plain", b"Method not allowed\n", false, "no-store", None);
        } else {
            self.send(s, "404 Not Found", "text/plain", b"Not found\n", false, "no-store", None);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn send(&self, s: &mut TcpStream, status: &str, kind: &str, body: &[u8], head: bool, cache: &str, csp: Option<&str>) {
        let version = self.files.lock().unwrap_or_else(|e| e.into_inner()).1.clone();
        let mut h = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n", body.len());
        h += &format!("Cache-Control: {cache}\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n");
        h += "X-Frame-Options: DENY\r\n";
        if let Some(c) = csp {
            h += &format!("Content-Security-Policy: {c}\r\n");
        }
        h += &format!("X-Page-Version: {version}\r\nConnection: close\r\n\r\n");
        let mut out = h.into_bytes();
        if !head {
            out.extend_from_slice(body);
        }
        let _ = write_by(s, &out, Instant::now() + RESPONSE_DEADLINE);
        let _ = s.shutdown(std::net::Shutdown::Write);
    }
}

/// Writes all of `data` by `deadline`. Each write waits 10 s at most, and the whole response must
/// be taken by the deadline: a reader that never stops taking a little would otherwise hold it.
fn write_by(s: &mut TcpStream, mut data: &[u8], deadline: Instant) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    while !data.is_empty() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Error::new(ErrorKind::TimedOut, "response not taken in time"));
        }
        s.set_write_timeout(Some(left.min(Duration::from_secs(10))))?;
        // Large blocking sends can spend the timeout transferring several buffers before
        // returning. Recheck the deadline at bounded intervals, even with large log downloads.
        match s.write(&data[..data.len().min(64 << 10)]) {
            Ok(0) => return Err(Error::from(ErrorKind::WriteZero)),
            Ok(n) => data = &data[n..],
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    s.flush()
}

#[derive(Default, Debug, Clone)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    pub too_large: bool,
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn unescape(s: &str) -> String {
    let plus = s.replace('+', " ");
    percent_encoding::percent_decode_str(&plus).decode_utf8_lossy().into_owned()
}

/// The most a request body may hold, but a picture to send.
const BODY_LIMIT: usize = 16_384;
/// Where the page sends a picture for SSTV, and the most it may hold (a PNG of the largest mode,
/// 800 × 616, is well under this).
const PICTURE_PATH: &str = "/api/sstv-picture";
const PICTURE_LIMIT: usize = 4 << 20;

/// The answer to a body over 16 kB. Actions answer in JSON like every other action reply, so
/// the page can show the message (a large certificate file, for instance).
fn too_large(path: &str) -> (&'static str, Vec<u8>) {
    if path == "/api/action" {
        let out = serde_json::json!({"ok": false, "message": "That's too large to send (16 KB at most)."});
        ("application/json", out.to_string().into_bytes())
    } else {
        ("text/plain", b"Too large\n".to_vec())
    }
}

/// A complete request (head and, per Content-Length, body), or None if more is needed. A
/// malformed one comes back with no method; one with a body over 16 kB, as `too_large`.
pub fn parse(buf: &[u8]) -> Option<Request> {
    let end = find(buf, b"\r\n\r\n")?;
    let (mut r, length) = read_head(&buf[..end]);
    complete(&mut r, length, &buf[end + 4..]).then_some(r)
}

/// The request line and headers (without the blank line), and the body length they declare.
fn read_head(head: &[u8]) -> (Request, usize) {
    let head = String::from_utf8_lossy(head);
    let mut lines = head.split("\r\n");
    let mut r = Request::default();
    let first: Vec<&str> = lines.next().unwrap_or("").split(' ').filter(|s| !s.is_empty()).collect();
    if first.len() != 3 || !first[2].starts_with("HTTP/1.") || !first[1].starts_with('/') {
        return (r, 0);
    }
    let method = first[0].to_string();
    let target = first[1];
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (target, None),
    };
    let path = path.to_string();
    if let Some(q) = query {
        for pair in q.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            r.query.insert(unescape(k), unescape(v));
        }
    }
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            r.headers.insert(k.to_ascii_lowercase(), v.trim().to_string());
        }
    }
    // A negative or unreadable length is malformed.
    let Some(length) = r.headers.get("content-length").map(|s| s.parse::<i64>().ok()).unwrap_or(Some(0)) else {
        return (Request::default(), 0);
    };
    if length < 0 || r.headers.contains_key("transfer-encoding") {
        return (Request::default(), 0);
    }
    r.method = method;
    r.path = path;
    let limit = if r.method == "POST" && r.path == PICTURE_PATH { PICTURE_LIMIT } else { BODY_LIMIT };
    if length as u64 > limit as u64 {
        r.too_large = true;
        return (r, 0);
    }
    (r, length as usize)
}

/// Whether the request is all in: a malformed or too large one is, as it is; another once `body`
/// holds all `length` bytes, which then become its body.
fn complete(r: &mut Request, length: usize, body: &[u8]) -> bool {
    if r.method.is_empty() || r.too_large {
        return true;
    }
    if body.len() < length {
        return false;
    }
    r.body = body[..length].to_vec();
    true
}

/// An action from this page: JSON (a cross-site page would need CORS for that), and if the
/// browser names the page it came from, it's this server's own.
fn from_own_page(r: &Request) -> bool {
    let ct = r.headers.get("content-type").map(|s| s.to_ascii_lowercase()).unwrap_or_default();
    if ct.split(';').next().map(str::trim) != Some("application/json") {
        return false;
    }
    same_origin(r)
}

fn same_origin(r: &Request) -> bool {
    if let Some(site) = r.headers.get("sec-fetch-site").map(|s| s.to_ascii_lowercase()) {
        if site != "same-origin" && site != "none" {
            return false;
        }
    }
    let Some(origin) = r.headers.get("origin").filter(|o| !o.is_empty()) else { return true };
    let host = r.headers.get("host").map(|s| s.to_ascii_lowercase()).unwrap_or_default();
    origin.to_ascii_lowercase() == format!("http://{host}")
}

/// A picture from this page: PNG (another site's page would need CORS to send that type), and
/// if the browser names the page it came from, it's this server's own.
fn from_own_upload(r: &Request) -> bool {
    let ct = r.headers.get("content-type").map(|s| s.to_ascii_lowercase()).unwrap_or_default();
    ct.split(';').next().map(str::trim) == Some("image/png") && same_origin(r)
}

fn support_report_allowed(r: &Request, peer: Option<SocketAddr>) -> bool {
    peer.is_some_and(|addr| addr.ip().is_loopback()) && r.method == "POST" && from_own_page(r)
}

/// The Host header names this computer (localhost, one of its addresses, or its .local name), so
/// a web page on some other site can't reach the server through a DNS name it controls.
fn host_allowed(r: &Request) -> bool {
    let Some(h) = r.headers.get("host").map(|s| s.to_ascii_lowercase()).filter(|s| !s.is_empty()) else { return false };
    let h = if let Some(rest) = h.strip_prefix('[') {
        rest.split(']').next().unwrap_or("").to_string()
    } else if let Some(i) = h.rfind(':') {
        h[..i].to_string()
    } else {
        h
    };
    if ["localhost", "127.0.0.1", "::1"].contains(&h.as_str()) || own_names().contains(&h) {
        return true;
    }
    all_addresses().contains(&h)
}

/// This computer's names, lowercase, each with and without ".local" (its Bonjour / Avahi name):
/// only these, not every ".local" name, as a LAN's DNS can serve ".local" names of its own.
fn own_names() -> &'static [String] {
    static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        let run = |cmd: &str, args: &[&str]| {
            std::process::Command::new(cmd)
                .args(args)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        };
        let bonjour = if cfg!(target_os = "macos") { run("/usr/sbin/scutil", &["--get", "LocalHostName"]) } else { None };
        let found = [host_name(), run("hostname", &[]), bonjour];
        let mut names = Vec::new();
        for n in found.into_iter().flatten().map(|n| n.to_ascii_lowercase()).filter(|n| !n.is_empty()) {
            let short = n.strip_suffix(".local").unwrap_or(&n).to_string();
            for v in [format!("{short}.local"), short] {
                if !names.contains(&v) {
                    names.push(v);
                }
            }
        }
        names
    })
}

/// This computer's name (Windows NetBIOS names and Linux host names work on most home networks).
fn host_name() -> Option<String> {
    std::env::var("COMPUTERNAME").ok().or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|s| s.trim().to_string()))
}

/// Every IPv4 address of this computer except loopback (Wi-Fi, Ethernet, and VPNs such as
/// Tailscale, so a phone on the VPN works too).
fn all_addresses() -> Vec<String> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.ip() {
            IpAddr::V4(v4) => Some(v4.to_string()),
            IpAddr::V6(_) => None,
        })
        .collect()
}

/// The addresses to show for a phone to use: the local network's (private ranges) first.
pub fn addresses() -> Vec<String> {
    let mut v: Vec<(u8, String)> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.ip() {
            IpAddr::V4(a) if !a.is_link_local() => {
                let rank = if a.is_private() { 0 } else if a.octets()[0] == 100 { 1 } else { 2 };
                Some((rank, a.to_string()))
            }
            _ => None,
        })
        .collect();
    v.sort();
    v.dedup_by(|a, b| a.1 == b.1);
    v.into_iter().map(|(_, a)| a).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_picture_to_send_may_be_larger_than_16_kb() {
        let head = |method: &str, path: &str, len: usize| format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: image/png\r\nContent-Length: {len}\r\n\r\n");
        // A picture's body is awaited; anything else that large is refused at once.
        assert!(parse(head("POST", PICTURE_PATH, 1 << 20).as_bytes()).is_none());
        for (method, path, len) in [("POST", "/api/action", 1 << 20), ("GET", PICTURE_PATH, 1 << 20), ("POST", PICTURE_PATH, PICTURE_LIMIT + 1)] {
            assert!(parse(head(method, path, len).as_bytes()).unwrap().too_large, "{method} {path} {len}");
        }
        let body = vec![7u8; 100_000];
        let mut raw = head("POST", PICTURE_PATH, body.len()).into_bytes();
        raw.extend(&body);
        let req = parse(&raw).unwrap();
        assert!(!req.too_large && req.body == body);
        assert!(from_own_upload(&req));
        let mut json = req.clone();
        json.headers.insert("content-type".into(), "application/json".into());
        assert!(!from_own_upload(&json), "only PNG, which a cross-site form can't send without CORS");
        let mut cross = req;
        cross.headers.insert("origin".into(), "http://example.com".into());
        assert!(!from_own_upload(&cross));
    }

    #[test]
    fn oversized_actions_get_a_json_answer() {
        let body = "x".repeat(20_000);
        let raw = format!("POST /api/action HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        let req = parse(raw.as_bytes()).unwrap();
        assert!(req.too_large);
        let (kind, out) = too_large(&req.path);
        assert_eq!(kind, "application/json");
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["message"].as_str().unwrap().contains("too large"));
        assert_eq!(too_large("/other").0, "text/plain");
    }

    #[test]
    fn parses_requests() {
        let r = parse(b"GET /api/log?scope=today&q=K1%20AB HTTP/1.1\r\nHost: localhost:8075\r\n\r\n").unwrap();
        assert_eq!(r.method, "GET");
        assert_eq!(r.path, "/api/log");
        assert_eq!(r.query["q"], "K1 AB");
        assert!(host_allowed(&r));
        assert!(parse(b"GET / HTTP/1.1\r\nHost: x").is_none());
        let p = parse(b"POST /api/action HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: 5\r\n\r\n{\"a\"").is_none();
        assert!(p);
        let bad = parse(b"POST /api/action HTTP/1.1\r\nContent-Length: -1\r\n\r\n").unwrap();
        assert!(bad.method.is_empty());
        let evil = parse(b"GET / HTTP/1.1\r\nHost: evil.example.com\r\n\r\n").unwrap();
        assert!(!host_allowed(&evil));
        // This computer's own .local name only, not any name under .local.
        let host = |h: &str| parse(format!("GET / HTTP/1.1\r\nHost: {h}\r\n\r\n").as_bytes()).unwrap();
        assert!(!host_allowed(&host("attacker.corp.local:8075")));
        if let Some(own) = own_names().iter().find(|n| n.ends_with(".local")) {
            assert!(host_allowed(&host(&format!("{own}:8075"))), "{own}");
        }
    }

    #[test]
    fn own_page_only() {
        let mk = |h: &[(&str, &str)]| {
            let mut r = Request::default();
            for (k, v) in h {
                r.headers.insert(k.to_string(), v.to_string());
            }
            r
        };
        assert!(from_own_page(&mk(&[("content-type", "application/json"), ("host", "localhost:8075"), ("origin", "http://localhost:8075")])));
        assert!(from_own_page(&mk(&[("content-type", "application/json; charset=utf-8")])));
        assert!(!from_own_page(&mk(&[("content-type", "application/jsonp")])));
        assert!(!from_own_page(&mk(&[("content-type", "text/plain")])));
        assert!(!from_own_page(&mk(&[("content-type", "application/json"), ("sec-fetch-site", "cross-site")])));
        assert!(!from_own_page(&mk(&[("content-type", "application/json"), ("host", "localhost:8075"), ("origin", "http://evil.com")])));
    }

    #[test]
    fn support_report_requires_local_same_origin_post() {
        let local = Some(SocketAddr::from(([127, 0, 0, 1], 12345)));
        let remote = Some(SocketAddr::from(([192, 0, 2, 1], 12345)));
        let request = |method, origin, content_type| {
            parse(format!("{method} /api/support-report HTTP/1.1\r\nHost: localhost:8075\r\nOrigin: {origin}\r\nContent-Type: {content_type}\r\n\r\n").as_bytes()).unwrap()
        };
        let post = request("POST", "http://localhost:8075", "application/json");
        assert!(support_report_allowed(&post, local));
        assert!(!support_report_allowed(&post, remote));
        assert!(!support_report_allowed(&post, None));
        assert!(!support_report_allowed(&request("GET", "http://localhost:8075", "application/json"), local));
        assert!(!support_report_allowed(&request("POST", "http://example.com", "application/json"), local));
        assert!(!support_report_allowed(&request("POST", "http://localhost:8075", "text/plain"), local));
    }

    #[test]
    fn support_report_http_response() {
        struct TestReport;
        impl Handler for TestReport {
            fn support_report(&self) -> Option<Vec<u8>> {
                Some(br#"{"events":["station_started"]}"#.to_vec())
            }
            fn api(&self, _: &str, _: &HashMap<String, String>, _: bool) -> Option<Vec<u8>> {
                None
            }
            fn perform(&self, _: &str, _: Option<&str>, _: bool) -> ActionResult {
                ActionResult::fail("unused")
            }
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = WebServer::new(address.port(), true, Arc::new(TestReport));
        for (origin, status) in [(format!("http://{address}"), 200), ("http://example.com".into(), 403)] {
            let mut client = TcpStream::connect(address).unwrap();
            client.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
            write!(client, "POST /api/support-report HTTP/1.1\r\nHost: {address}\r\nOrigin: {origin}\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}").unwrap();
            server.connection(listener.accept().unwrap().0);
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            assert!(response.starts_with(&format!("HTTP/1.1 {status} ")));
            assert!(response.contains("Cache-Control: no-store"));
            assert_eq!(response.contains("station_started"), status == 200);
        }
    }

    #[test]
    fn reserved_listener_becomes_the_qso_studio_server() {
        let _alone = crate::TEST_CHILDREN.write().unwrap_or_else(|e| e.into_inner());
        struct NoApi;

        impl Handler for NoApi {
            fn api(&self, _name: &str, _query: &HashMap<String, String>, _: bool) -> Option<Vec<u8>> {
                None
            }

            fn perform(&self, _action: &str, _value: Option<&str>, _: bool) -> ActionResult {
                panic!("startup probe must never perform an action")
            }
        }

        let listener = bind(0, true).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(bind(port, true).is_err(), "the startup listener must reserve its port");

        let server = WebServer::new(port, true, Arc::new(NoApi));
        server.start(listener);
        assert!(is_qso_studio(port));

        let mut other = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        let path = instance_path(!crate::files::simulate());
        other.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        write!(other, "HEAD {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").unwrap();
        let mut reply = Vec::new();
        other.read_to_end(&mut reply).unwrap();
        assert!(!reply.starts_with(INSTANCE_RESPONSE));
        drop(other);

        // A live probe has just used the loopback listener. Both address changes must rebind
        // promptly on the same port, including with exclusive sockets on Windows.
        for (local_only, ip) in [(false, Ipv4Addr::UNSPECIFIED), (true, Ipv4Addr::LOCALHOST)] {
            server.set_local_only(local_only);
            let expected = SocketAddr::from((ip, port));
            let deadline = Instant::now() + Duration::from_secs(2);
            while *server.bound.lock().unwrap() != Some(expected) {
                assert!(Instant::now() < deadline, "server did not rebind to {expected}");
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(is_qso_studio(port));
        }
        server.stop();
    }

    #[test]
    fn loopback_and_wildcard_listeners_cannot_both_reserve_a_port() {
        for local_only in [false, true] {
            let listener = bind(0, local_only).unwrap();
            let bound = listener.local_addr().unwrap();
            let expected = if local_only { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED };
            assert_eq!(bound.ip(), expected);
            assert!(bind(bound.port(), !local_only).is_err());
        }
    }

    #[test]
    fn unrelated_http_listener_is_not_qso_studio() {
        let listener = bind(0, true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let foreign = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut request = [0; 256];
            assert!(s.read(&mut request).unwrap() > 0);
            s.write_all(b"HTTP/1.1 200 OK\r\nX-Page-Version: other-app\r\nContent-Length: 0\r\n\r\n").unwrap();
        });

        assert!(!is_qso_studio(port));
        foreign.join().unwrap();
    }

    #[test]
    fn network_devices_cannot_take_this_computers_connections() {
        let lan = |n: u8| IpAddr::from([192, 0, 2, n]);
        let loopback = IpAddr::from(Ipv4Addr::LOCALHOST);
        let mut slots = Slots::default();
        for _ in 0..MAX_PER_PEER {
            assert!(slots.take(lan(1)));
        }
        assert!(!slots.take(lan(1)), "one device is capped");
        let mut n = 2;
        while slots.take(lan(n)) {
            n += 1;
        }
        assert_eq!(slots.open, MAX_CONNECTIONS - LOOPBACK_RESERVED);
        for _ in 0..LOOPBACK_RESERVED {
            assert!(slots.take(loopback));
        }
        assert!(!slots.take(loopback));
        slots.give_back(lan(1));
        assert!(!slots.take(lan(1)), "a freed slot stays clear of the reserve");
        slots.give_back(loopback);
        assert!(slots.take(loopback));
        for _ in 0..MAX_PER_PEER - 1 {
            slots.give_back(lan(1));
        }
        assert!(!slots.by_peer.contains_key(&lan(1)));
    }

    #[test]
    fn a_trickled_request_is_dropped_at_its_deadline() {
        struct NoApi;
        impl Handler for NoApi {
            fn api(&self, _: &str, _: &HashMap<String, String>, _: bool) -> Option<Vec<u8>> {
                None
            }
            fn perform(&self, _: &str, _: Option<&str>, _: bool) -> ActionResult {
                panic!("an unfinished request must never perform an action")
            }
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = WebServer::new(address.port(), true, Arc::new(NoApi));
        let stop = Arc::new(AtomicBool::new(false));
        let client = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                let mut c = TcpStream::connect(address).unwrap();
                let _ = c.write_all(b"GET / HTTP/1.1\r\n");
                // One header line well inside each read timeout, never the end of the request.
                while !stop.load(Ordering::SeqCst) && c.write_all(b"X-Slow: 1\r\n").is_ok() {
                    std::thread::sleep(Duration::from_millis(50));
                }
            })
        };
        let (s, _) = listener.accept().unwrap();
        let t0 = Instant::now();
        server.connection_by(s, Instant::now() + Duration::from_millis(400));
        let took = t0.elapsed();
        stop.store(true, Ordering::SeqCst);
        client.join().unwrap();
        // Without the deadline the trickle would keep it forever; the upper bound only allows for
        // a heavily loaded (or emulated) test machine.
        assert!(took >= Duration::from_millis(350) && took < Duration::from_secs(10), "{took:?}");
    }

    /// Sends `request` to a server on its own listener and returns the response.
    fn exchange(server: &Arc<WebServer>, listener: &TcpListener, request: &[u8]) -> String {
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        client.write_all(request).unwrap();
        server.connection(listener.accept().unwrap().0);
        let mut response = String::new();
        let _ = client.read_to_string(&mut response);
        response
    }

    #[test]
    fn action_values_must_be_strings_or_null() {
        struct Record(Mutex<Vec<(String, Option<String>)>>);
        impl Handler for Record {
            fn api(&self, _: &str, _: &HashMap<String, String>, _: bool) -> Option<Vec<u8>> {
                None
            }
            fn perform(&self, action: &str, value: Option<&str>, _: bool) -> ActionResult {
                self.0.lock().unwrap().push((action.into(), value.map(str::to_string)));
                ActionResult::ok()
            }
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let record = Arc::new(Record(Mutex::new(Vec::new())));
        let server = WebServer::new(address.port(), true, record.clone());
        let post = |body: &str| {
            let request = format!(
                "POST /api/action HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            exchange(&server, &listener, request.as_bytes())
        };
        // A number, boolean or object must never reach a control as "no value" (Tune "0", Manual off).
        for body in [r#"{"action":"tune","value":1}"#, r#"{"action":"manual","value":true}"#, r#"{"action":"set","value":{"k":"v"}}"#] {
            let response = post(body);
            assert!(response.starts_with("HTTP/1.1 403 ") && response.contains("string or null"), "{body}: {response}");
        }
        assert!(record.0.lock().unwrap().is_empty());
        assert!(post(r#"{"action":"tune","value":"1"}"#).starts_with("HTTP/1.1 200 "));
        assert!(post(r#"{"action":"stop","value":null}"#).starts_with("HTTP/1.1 200 "));
        assert!(post(r#"{"action":"stop"}"#).starts_with("HTTP/1.1 200 "));
        assert_eq!(
            *record.0.lock().unwrap(),
            [("tune".to_string(), Some("1".to_string())), ("stop".into(), None), ("stop".into(), None)]
        );
    }

    #[test]
    fn a_panicking_handler_gives_its_connection_back() {
        struct Panics;
        impl Handler for Panics {
            fn api(&self, _: &str, _: &HashMap<String, String>, _: bool) -> Option<Vec<u8>> {
                panic!("handler failure (expected by this test)")
            }
            fn perform(&self, _: &str, _: Option<&str>, _: bool) -> ActionResult {
                ActionResult::fail("unused")
            }
        }
        let listener = bind(0, true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = WebServer::new(port, true, Arc::new(Panics));
        server.start(listener);
        for _ in 0..MAX_CONNECTIONS + 4 {
            let mut c = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            write!(c, "GET /api/state HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").unwrap();
            let mut reply = Vec::new();
            let _ = c.read_to_end(&mut reply);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while server.slots().open > 0 {
            assert!(Instant::now() < deadline, "{} connection slots leaked", server.slots().open);
            std::thread::sleep(Duration::from_millis(10));
        }
        server.stop();
    }

    #[test]
    fn a_reader_that_stops_reading_is_dropped_at_the_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut s, _) = listener.accept().unwrap();
        #[cfg(windows)]
        {
            use std::mem::size_of;
            use std::os::windows::io::AsRawSocket;
            use std::ptr::from_ref;
            use windows_sys::Win32::Networking::WinSock as ws;

            // Winsock can queue a large single send on an automatically sized loopback socket.
            // Set explicit buffer sizes so the test reliably reaches a blocked write.
            let size: i32 = 4096;
            for (stream, opt) in [(&s, ws::SO_SNDBUF), (&client, ws::SO_RCVBUF)] {
                // SAFETY: the stream owns a live socket and size is a correctly sized option value.
                let status = unsafe {
                    ws::setsockopt(stream.as_raw_socket() as _, ws::SOL_SOCKET, opt, from_ref(&size).cast(), size_of::<i32>() as i32)
                };
                assert_ne!(status, ws::SOCKET_ERROR, "{}", std::io::Error::last_os_error());
            }
        }
        // More than the socket buffers hold, and the client never reads.
        let body = vec![b'x'; 64 << 20];
        let t0 = Instant::now();
        let result = write_by(&mut s, &body, Instant::now() + Duration::from_millis(300));
        let took = t0.elapsed();
        assert!(result.is_err(), "write succeeded in {took:?}");
        assert!(took >= Duration::from_millis(250) && took < Duration::from_secs(3), "{took:?}");
        drop(client);
    }

    #[test]
    fn requests_split_anywhere_parse_the_same() {
        let body = r#"{"action":"band","value":"20m"}"#;
        let whole = format!(
            "POST /api/action?x=1 HTTP/1.1\r\nHost: localhost:8075\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        struct Echo;
        impl Handler for Echo {
            fn api(&self, _: &str, _: &HashMap<String, String>, _: bool) -> Option<Vec<u8>> {
                None
            }
            fn perform(&self, action: &str, value: Option<&str>, _: bool) -> ActionResult {
                ActionResult::ok_with(format!("{action}={}", value.unwrap_or("")))
            }
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = WebServer::new(address.port(), true, Arc::new(Echo));
        // The end of the head split across reads, and the body sent a byte at a time.
        for split in [whole.find("\r\n\r\n").unwrap() + 2, whole.len() - body.len() + 3] {
            let (a, b) = whole.as_bytes().split_at(split);
            let (a, b) = (a.to_vec(), b.to_vec());
            let mut client = TcpStream::connect(address).unwrap();
            client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let writer = {
                let mut client = client.try_clone().unwrap();
                std::thread::spawn(move || {
                    client.write_all(&a).unwrap();
                    for byte in b {
                        std::thread::sleep(Duration::from_millis(1));
                        client.write_all(&[byte]).unwrap();
                    }
                })
            };
            server.connection(listener.accept().unwrap().0);
            writer.join().unwrap();
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            assert!(response.starts_with("HTTP/1.1 200 ") && response.contains("band=20m"), "{split}: {response}");
        }
        let parsed = parse(whole.as_bytes()).unwrap();
        assert_eq!((parsed.method.as_str(), parsed.path.as_str(), parsed.body.as_slice()), ("POST", "/api/action", body.as_bytes()));
        assert!(parse(&whole.as_bytes()[..whole.len() - 1]).is_none());
    }

    #[test]
    fn built_in_page_has_a_version() {
        let (f, v) = load_files();
        assert!(!v.is_empty());
        let html = String::from_utf8_lossy(&f["/index.html"].data).to_string();
        assert!(!html.contains("{{v}}"));
        assert!(f.contains_key("/app.js") && f.contains_key("/themes.js") && f.contains_key("/icon-180.png"));
    }
}
