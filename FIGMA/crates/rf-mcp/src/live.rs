//! The live server: MCP over Streamable HTTP on `127.0.0.1`, for the running app.
//!
//! - A background thread runs a single-threaded tokio runtime; hyper serves rmcp's
//!   Streamable HTTP service (stateless, JSON responses) behind a guard that checks, in
//!   order: path `/mcp`, `Host` (DNS-rebinding defence, 403), `Origin` (403), the bearer
//!   token (401), body size (413), a rate limit (429), then at most `max_concurrent`
//!   requests at a time, each limited to `request_timeout`.
//! - The server thread never touches the editor: each tool call goes over a bounded channel
//!   to the UI thread, which is woken by `wake` and runs the calls in [`LiveServer::pump`].
//!   A call the UI does not answer within `ui_timeout` returns "the app is busy".

use std::convert::Infallible;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http::{header, Request, Response, StatusCode};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper_util::rt::{TokioIo, TokioTimer};
use rf_mcp_core::{Mode, ToolError, ToolOutput};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use serde_json::Value;
use tokio::sync::{oneshot, Semaphore};
use tower_service::Service;

use crate::shell::{Exec, RfServer};

/// Open connections beyond this are closed at once.
const MAX_CONNECTIONS: usize = 32;
/// Calls waiting for the UI beyond this are refused as busy.
const QUEUE: usize = 16;

/// Limits of the live server.
#[derive(Debug, Clone)]
pub struct LiveConfig {
    /// Where to write the discovery file for the bridge (`None`: no file).
    pub discovery: Option<PathBuf>,
    /// How long a call waits for the UI thread.
    pub ui_timeout: Duration,
    /// Limit for one HTTP request, waiting for a slot included.
    pub request_timeout: Duration,
    pub max_body: usize,
    pub max_concurrent: usize,
    /// Requests allowed at once before the rate limit applies, and the refill rate.
    pub burst: u32,
    pub per_second: f64,
}

impl Default for LiveConfig {
    fn default() -> Self {
        LiveConfig {
            discovery: None,
            ui_timeout: Duration::from_secs(20),
            request_timeout: Duration::from_secs(30),
            max_body: 2 * 1024 * 1024,
            max_concurrent: 4,
            burst: 50,
            per_second: 50.0,
        }
    }
}

/// A tool call waiting for the UI thread.
struct Call {
    name: String,
    args: Value,
    reply: oneshot::Sender<ToolOutput>,
}

/// What the guard checks, shared by all connections.
struct Guard {
    port: u16,
    token: String,
    max_body: usize,
    request_timeout: Duration,
    slots: Semaphore,
    bucket: Mutex<(f64, Instant)>,
    burst: f64,
    per_second: f64,
}

/// A running live server. Dropping it stops the server and removes the discovery file.
pub struct LiveServer {
    addr: SocketAddr,
    token: String,
    calls: Receiver<Call>,
    served: AtomicU64,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    discovery: Option<PathBuf>,
}

impl std::fmt::Debug for LiveServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveServer").field("addr", &self.addr).field("token", &"<redacted>").finish()
    }
}

/// 256 random bits from the OS, as 64 hex digits.
fn new_token() -> std::io::Result<String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| std::io::Error::other(format!("no OS random numbers: {e}")))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Equal-length byte strings compared without an early exit.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn busy() -> ToolOutput {
    ToolOutput::error(&ToolError::new("the app is busy (a dialog may be open, or it is working)", "retry in a few seconds"))
}

fn stopped() -> ToolOutput {
    ToolOutput::error(&ToolError::new("Assistant access was turned off in the app", "ask the user to turn Assistant access on again"))
}

impl LiveServer {
    /// Starts serving on `127.0.0.1` at an OS-assigned port. `wake` is called (from the
    /// server thread) whenever a call is waiting for [`LiveServer::pump`].
    pub fn start(cfg: LiveConfig, wake: Arc<dyn Fn() + Send + Sync>) -> std::io::Result<LiveServer> {
        let token = new_token()?;
        // Loopback by construction: no other address can be bound here.
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        assert!(addr.ip().is_loopback(), "the live server binds loopback only");
        let (tx, calls) = sync_channel::<Call>(QUEUE);
        let exec = exec(tx, wake, cfg.ui_timeout);
        let port = addr.port();
        let guard = Arc::new(Guard {
            port,
            token: token.clone(),
            max_body: cfg.max_body,
            request_timeout: cfg.request_timeout,
            slots: Semaphore::new(cfg.max_concurrent.max(1)),
            bucket: Mutex::new((f64::from(cfg.burst), Instant::now())),
            burst: f64::from(cfg.burst),
            per_second: cfg.per_second,
        });
        let hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
        let config = StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_sse_keep_alive(None)
            .with_allowed_hosts(hosts)
            .with_max_request_body_bytes(cfg.max_body);
        let service = StreamableHttpService::new(move || Ok(RfServer::new(Mode::Live, exec.clone())), Arc::new(NeverSessionManager::default()), config);
        let (stop, stopped) = oneshot::channel();
        let thread = std::thread::Builder::new().name("rf-mcp-server".into()).spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
            rt.block_on(serve(listener, guard, service, stopped));
            rt.shutdown_timeout(Duration::from_secs(1));
        })?;
        let mut server = LiveServer { addr, token, calls, served: AtomicU64::new(0), stop: Some(stop), thread: Some(thread), discovery: None };
        if let Some(path) = cfg.discovery {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            crate::discovery::write(&path, port, &server.token, now)?; // on error, drop stops the server
            server.discovery = Some(path);
        }
        Ok(server)
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The access token. Never log it.
    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn discovery_path(&self) -> Option<&Path> {
        self.discovery.as_deref()
    }

    /// Tool calls run so far.
    pub fn served(&self) -> u64 {
        self.served.load(Ordering::Relaxed)
    }

    /// Runs up to `max` waiting calls with `run` (on the UI thread); calls whose client
    /// already gave up are skipped. True when `max` were run (more may be waiting: wake again).
    pub fn pump(&self, max: usize, mut run: impl FnMut(&str, Value) -> ToolOutput) -> bool {
        let mut n = 0;
        while n < max {
            let Ok(call) = self.calls.try_recv() else { return false };
            if call.reply.is_closed() {
                continue;
            }
            let out = run(&call.name, call.args);
            self.served.fetch_add(1, Ordering::Relaxed);
            let _ = call.reply.send(out);
            n += 1;
        }
        true
    }

    /// Stops serving and removes the discovery file. Called on drop.
    pub fn stop(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        if let Some(p) = self.discovery.take() {
            crate::discovery::remove_if_ours(&p, self.addr.port());
        }
    }
}

impl Drop for LiveServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Sends each call to the UI thread and waits for its answer.
fn exec(tx: SyncSender<Call>, wake: Arc<dyn Fn() + Send + Sync>, ui_timeout: Duration) -> Exec {
    let tx = Arc::new(Mutex::new(tx));
    Arc::new(move |name, args| {
        let (tx, wake) = (tx.clone(), wake.clone());
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            let sent = tx.lock().unwrap_or_else(|e| e.into_inner()).try_send(Call { name, args, reply });
            match sent {
                Ok(()) => wake(),
                Err(TrySendError::Full(_)) => return busy(),
                Err(TrySendError::Disconnected(_)) => return stopped(),
            }
            match tokio::time::timeout(ui_timeout, answer).await {
                Ok(Ok(out)) => out,
                Ok(Err(_)) => stopped(),
                Err(_) => busy(),
            }
        })
    })
}

type Body = BoxBody<Bytes, Infallible>;

fn plain(status: StatusCode, text: &'static str) -> Response<Body> {
    let mut r = Response::new(Full::new(Bytes::from_static(text.as_bytes())).boxed());
    *r.status_mut() = status;
    r.headers_mut().insert(header::CONTENT_TYPE, header::HeaderValue::from_static("text/plain"));
    if status == StatusCode::UNAUTHORIZED {
        r.headers_mut().insert(header::WWW_AUTHENTICATE, header::HeaderValue::from_static("Bearer"));
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        r.headers_mut().insert(header::RETRY_AFTER, header::HeaderValue::from_static("1"));
    }
    r
}

/// `Host` must name this server on loopback: `127.0.0.1:<port>` or `localhost:<port>`.
fn host_ok(headers: &http::HeaderMap, port: u16) -> bool {
    let Some(h) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else { return false };
    let h = h.to_ascii_lowercase();
    h == format!("127.0.0.1:{port}") || h == format!("localhost:{port}")
}

/// No `Origin` (native clients), `null`, or a page served from this computer.
fn origin_ok(headers: &http::HeaderMap) -> bool {
    let mut all = headers.get_all(header::ORIGIN).iter();
    let Some(o) = all.next() else { return true };
    if all.next().is_some() {
        return false;
    }
    let Ok(o) = o.to_str() else { return false };
    if o == "null" {
        return true;
    }
    let Some(rest) = o.strip_prefix("http://").or_else(|| o.strip_prefix("https://")) else { return false };
    let host = match rest.strip_prefix("[::1]") {
        Some(port) => return port.is_empty() || port.strip_prefix(':').is_some_and(|p| p.parse::<u16>().is_ok()),
        None => rest,
    };
    let (name, port) = host.split_once(':').unwrap_or((host, ""));
    matches!(name.to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1") && (port.is_empty() || port.parse::<u16>().is_ok())
}

fn auth_ok(headers: &http::HeaderMap, token: &str) -> bool {
    let Some(v) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) else { return false };
    let Some((scheme, value)) = v.split_once(' ') else { return false };
    scheme.eq_ignore_ascii_case("bearer") && ct_eq(value.trim().as_bytes(), token.as_bytes())
}

impl Guard {
    fn take_token(&self) -> bool {
        let mut b = self.bucket.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        b.0 = (b.0 + now.duration_since(b.1).as_secs_f64() * self.per_second).min(self.burst);
        b.1 = now;
        if b.0 >= 1.0 {
            b.0 -= 1.0;
            true
        } else {
            false
        }
    }
}

/// The refusal for a request, if any; checked before anything is read.
fn refusal(req: &Request<Incoming>, g: &Guard) -> Option<(StatusCode, &'static str)> {
    if req.uri().path() != "/mcp" {
        return Some((StatusCode::NOT_FOUND, "Not Found"));
    }
    if !host_ok(req.headers(), g.port) || !origin_ok(req.headers()) {
        return Some((StatusCode::FORBIDDEN, "Forbidden"));
    }
    if !auth_ok(req.headers(), &g.token) {
        return Some((StatusCode::UNAUTHORIZED, "Unauthorized"));
    }
    let length = req.headers().get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    if length.is_some_and(|n| n > g.max_body as u64) {
        return Some((StatusCode::PAYLOAD_TOO_LARGE, "Payload Too Large"));
    }
    if !g.take_token() {
        return Some((StatusCode::TOO_MANY_REQUESTS, "Too Many Requests"));
    }
    None
}

/// Reads and discards a refused request's body, within a size and time bound. Closing a
/// socket with unread data resets the connection on Windows, and the client then loses
/// the refusal it was about to read.
async fn drain(mut body: Incoming, cap: usize) {
    let read = async {
        let mut left = cap;
        while let Some(Ok(frame)) = body.frame().await {
            left = left.saturating_sub(frame.data_ref().map_or(0, |d| d.len()));
            if left == 0 {
                break;
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(2), read).await;
}

async fn handle(req: Request<Incoming>, g: Arc<Guard>, mut svc: StreamableHttpService<RfServer, NeverSessionManager>) -> Result<Response<Body>, Infallible> {
    if let Some((status, text)) = refusal(&req, &g) {
        drain(req.into_body(), g.max_body + 64 * 1024).await;
        return Ok(plain(status, text));
    }
    let work = async {
        let _slot = g.slots.acquire().await;
        svc.call(req).await
    };
    match tokio::time::timeout(g.request_timeout, work).await {
        Ok(Ok(r)) => Ok(r),
        Ok(Err(never)) => match never {},
        Err(_) => Ok(plain(StatusCode::SERVICE_UNAVAILABLE, "Timed Out")),
    }
}

async fn serve(listener: TcpListener, g: Arc<Guard>, svc: StreamableHttpService<RfServer, NeverSessionManager>, mut stop: oneshot::Receiver<()>) {
    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else { return };
    let conns = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let accepted = tokio::select! {
            _ = &mut stop => return,
            r = listener.accept() => r,
        };
        let Ok((stream, peer)) = accepted else {
            // Out of file handles or similar: do not spin.
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let Ok(permit) = conns.clone().try_acquire_owned() else { continue };
        if !peer.ip().is_loopback() {
            continue;
        }
        let (g, svc) = (g.clone(), svc.clone());
        tokio::spawn(async move {
            let _permit = permit;
            let service = hyper::service::service_fn(move |req| handle(req, g.clone(), svc.clone()));
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(10))
                .max_buf_size(64 * 1024)
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_random_hex_and_compared_exactly() {
        let (a, b) = (new_token().unwrap(), new_token().unwrap());
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
        assert!(ct_eq(a.as_bytes(), a.as_bytes()));
        assert!(!ct_eq(a.as_bytes(), b.as_bytes()));
        assert!(!ct_eq(a.as_bytes(), &a.as_bytes()[1..]));
    }

    #[test]
    fn host_and_origin_rules() {
        let h = |pairs: &[(&str, &str)]| {
            let mut m = http::HeaderMap::new();
            for (k, v) in pairs {
                m.append(http::HeaderName::from_bytes(k.as_bytes()).unwrap(), v.parse().unwrap());
            }
            m
        };
        assert!(host_ok(&h(&[("host", "127.0.0.1:5000")]), 5000));
        assert!(host_ok(&h(&[("host", "LOCALHOST:5000")]), 5000));
        for bad in ["127.0.0.1:5001", "127.0.0.1", "evil.example:5000", "0.0.0.0:5000", "[::1]:5000"] {
            assert!(!host_ok(&h(&[("host", bad)]), 5000), "{bad}");
        }
        assert!(!host_ok(&h(&[]), 5000));
        assert!(origin_ok(&h(&[])));
        for good in ["null", "http://localhost:3000", "http://127.0.0.1", "https://localhost", "http://[::1]:8080"] {
            assert!(origin_ok(&h(&[("origin", good)])), "{good}");
        }
        for bad in ["https://evil.example", "http://localhost.evil.example", "http://127.0.0.1.nip.io", "file://", "http://localhost:x"] {
            assert!(!origin_ok(&h(&[("origin", bad)])), "{bad}");
        }
        assert!(!origin_ok(&h(&[("origin", "null"), ("origin", "null")])));
    }
}
