//! The HTTP server: accept loop with a connection cap and hyper timeouts, the bounded
//! worker pool that runs WordPress requests, and the request limits.
//!
//! | Environment variable | Default | Meaning |
//! |---|---|---|
//! | `RUSTFOLIO_LISTEN` | `127.0.0.1:8090` | listen address (`0.0.0.0:8080` in containers) |
//! | `RUSTFOLIO_WORKERS` | 2 × CPUs | request worker threads (64 MiB stacks); also the DB pool size |
//! | `RUSTFOLIO_QUEUE` | 8 × workers | requests waiting for a worker; beyond it → `503` + `Retry-After` |
//! | `RUSTFOLIO_MAX_CONNECTIONS` | 4096 | open client connections; beyond it new ones are closed |
//! | `RUSTFOLIO_HEADER_TIMEOUT` | 20 (s) | time to receive a request's headers (slowloris) |
//! | `RUSTFOLIO_BODY_TIMEOUT` | 60 (s) | time to receive a request body (`408`) |
//! | `RUSTFOLIO_MAX_BODY` | 8M | request body limit (PHP `post_max_size`), `413` above |
//! | `RUSTFOLIO_MAX_UPLOAD_BODY` | 64M | body limit of upload routes (async-upload.php, media REST …) |
//! | `RUSTFOLIO_TRUSTED_PROXIES` | (none) | comma-separated IPs/CIDRs whose `X-Forwarded-For/-Proto/-Host` are honoured |
//! | `RUSTFOLIO_PARITY` | see [`rf_core::Config::parity`] | WordPress behaviour for the static-file hardening switches |

use std::net::{IpAddr, SocketAddr};
use std::panic::AssertUnwindSafe;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Stack size of request worker threads (deeply recursive WordPress code paths: nested
/// blocks, serialized data, kses).
pub const WORKER_STACK: usize = 64 << 20;

/// Server limits and pool sizes (see the module docs for the environment variables).
#[derive(Debug, Clone)]
pub struct ServerOptions {
    pub workers: usize,
    pub queue: usize,
    pub worker_stack: usize,
    pub max_connections: usize,
    pub header_read_timeout: Duration,
    pub body_timeout: Duration,
    pub max_body: usize,
    pub max_upload_body: usize,
    pub trusted_proxies: Vec<IpNet>,
}

impl Default for ServerOptions {
    fn default() -> Self {
        let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
        let workers = (2 * cpus).max(2);
        ServerOptions {
            workers,
            queue: 8 * workers,
            worker_stack: WORKER_STACK,
            max_connections: 4096,
            header_read_timeout: Duration::from_secs(20),
            body_timeout: Duration::from_secs(60),
            max_body: 8 << 20,
            max_upload_body: 64 << 20,
            trusted_proxies: Vec::new(),
        }
    }
}

/// `8M`, `64m`, `1G`, `512K` or plain bytes.
pub fn parse_size(s: &str) -> Option<usize> {
    let s = s.trim();
    let (num, mul) = match s.chars().last()?.to_ascii_uppercase() {
        'K' => (&s[..s.len() - 1], 1usize << 10),
        'M' => (&s[..s.len() - 1], 1 << 20),
        'G' => (&s[..s.len() - 1], 1 << 30),
        _ => (s, 1),
    };
    num.trim().parse::<usize>().ok()?.checked_mul(mul)
}

impl ServerOptions {
    /// Defaults overridden by the `RUSTFOLIO_*` environment variables.
    pub fn from_env() -> Result<ServerOptions, String> {
        ServerOptions::from_lookup(&|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty()))
    }

    pub fn from_lookup(env: &dyn Fn(&str) -> Option<String>) -> Result<ServerOptions, String> {
        let mut o = ServerOptions::default();
        let num = |k: &str| -> Result<Option<usize>, String> {
            env(k).map(|v| v.trim().parse::<usize>().map_err(|_| format!("{k}={v}: not a number"))).transpose()
        };
        let size = |k: &str| -> Result<Option<usize>, String> {
            env(k).map(|v| parse_size(&v).ok_or_else(|| format!("{k}={v}: not a size (e.g. 8M)"))).transpose()
        };
        if let Some(w) = num("RUSTFOLIO_WORKERS")? {
            o.workers = w.max(1);
            o.queue = 8 * o.workers;
        }
        if let Some(q) = num("RUSTFOLIO_QUEUE")? {
            o.queue = q;
        }
        if let Some(c) = num("RUSTFOLIO_MAX_CONNECTIONS")? {
            o.max_connections = c.max(1);
        }
        if let Some(t) = num("RUSTFOLIO_HEADER_TIMEOUT")? {
            o.header_read_timeout = Duration::from_secs(t.max(1) as u64);
        }
        if let Some(t) = num("RUSTFOLIO_BODY_TIMEOUT")? {
            o.body_timeout = Duration::from_secs(t.max(1) as u64);
        }
        if let Some(b) = size("RUSTFOLIO_MAX_BODY")? {
            o.max_body = b;
        }
        if let Some(b) = size("RUSTFOLIO_MAX_UPLOAD_BODY")? {
            o.max_upload_body = b;
        }
        if let Some(p) = env("RUSTFOLIO_TRUSTED_PROXIES") {
            o.trusted_proxies = p
                .split([',', ' '])
                .filter(|s| !s.is_empty())
                .map(|s| IpNet::parse(s).ok_or_else(|| format!("RUSTFOLIO_TRUSTED_PROXIES: invalid address {s:?}")))
                .collect::<Result<_, _>>()?;
        }
        Ok(o)
    }

    /// Body limit for a request path (still percent-encoded) and query string: upload routes
    /// get [`ServerOptions::max_upload_body`].
    pub fn body_limit(&self, path: &str, query: &str) -> usize {
        if is_upload_route(path, query) { self.max_upload_body } else { self.max_body }
    }

    pub fn is_trusted_proxy(&self, ip: IpAddr) -> bool {
        self.trusted_proxies.iter().any(|n| n.contains(ip))
    }
}

/// Routes that accept file uploads (media, plugin/theme zips, imports, fonts).
pub fn is_upload_route(path: &str, query: &str) -> bool {
    let p = percent_encoding::percent_decode_str(path).decode_utf8_lossy().to_ascii_lowercase();
    let p = p.trim_end_matches('/');
    const SCRIPTS: [&str; 7] = [
        "/wp-admin/async-upload.php",
        "/wp-admin/media-new.php",
        "/wp-admin/media-upload.php",
        "/wp-admin/update.php",
        "/wp-admin/admin.php",
        "/wp-admin/theme-install.php",
        "/wp-admin/plugin-install.php",
    ];
    if SCRIPTS.iter().any(|s| p.ends_with(s)) {
        return true;
    }
    let rest = |s: &str| s.contains("/wp/v2/media") || s.contains("/wp/v2/font-families");
    if p.contains("/wp-json/") && rest(p) {
        return true;
    }
    let q = percent_encoding::percent_decode_str(query).decode_utf8_lossy().to_ascii_lowercase();
    q.contains("rest_route=") && rest(&q)
}

/// An IP network (`10.0.0.0/8`, `::1`, `fd00::/8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpNet {
    addr: IpAddr,
    prefix: u8,
}

impl IpNet {
    pub fn parse(s: &str) -> Option<IpNet> {
        let (a, p) = match s.split_once('/') {
            Some((a, p)) => (a, Some(p.parse::<u8>().ok()?)),
            None => (s, None),
        };
        let addr: IpAddr = a.trim_start_matches('[').trim_end_matches(']').parse().ok()?;
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = p.unwrap_or(max);
        (prefix <= max).then_some(IpNet { addr, prefix })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        let ip = match ip {
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
            v4 => v4,
        };
        match (self.addr, ip) {
            (IpAddr::V4(n), IpAddr::V4(a)) => {
                let mask = if self.prefix == 0 { 0 } else { u32::MAX << (32 - self.prefix) };
                (u32::from(n) & mask) == (u32::from(a) & mask)
            }
            (IpAddr::V6(n), IpAddr::V6(a)) => {
                let mask = if self.prefix == 0 { 0 } else { u128::MAX << (128 - self.prefix) };
                (u128::from(n) & mask) == (u128::from(a) & mask)
            }
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------------------
// Worker pool.

type Job = Box<dyn FnOnce() + Send + 'static>;

/// A fixed pool of named request threads with large stacks, fed by a bounded queue.
///
/// Replaces tokio's blocking pool for WordPress requests: that pool grows to 512 threads
/// (each with its own allocator caches) and queues without limit. Here the number of
/// threads is fixed and a full queue is answered with `503 Service Unavailable` +
/// `Retry-After` instead of piling up memory and latency.
pub struct WorkerPool {
    tx: SyncSender<Job>,
    workers: usize,
}

impl WorkerPool {
    /// Start `workers` threads (`rf-worker-N`, `stack` bytes each) and a queue of `queue`
    /// waiting jobs.
    pub fn new(workers: usize, queue: usize, stack: usize) -> std::io::Result<WorkerPool> {
        let (tx, rx) = sync_channel::<Job>(queue);
        let rx = Arc::new(Mutex::new(rx));
        for i in 0..workers.max(1) {
            let rx = rx.clone();
            std::thread::Builder::new().name(format!("rf-worker-{i}")).stack_size(stack).spawn(move || worker_loop(&rx))?;
        }
        Ok(WorkerPool { tx, workers: workers.max(1) })
    }

    /// Queue a job; `Err(job)` when the queue is full.
    pub fn try_submit(&self, job: Job) -> Result<(), Job> {
        match self.tx.try_send(job) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(j)) | Err(TrySendError::Disconnected(j)) => Err(j),
        }
    }

    pub fn workers(&self) -> usize {
        self.workers
    }
}

fn worker_loop(rx: &Mutex<Receiver<Job>>) {
    loop {
        let job = {
            let guard = rx.lock().unwrap_or_else(|e| e.into_inner());
            guard.recv()
        };
        let Ok(job) = job else { return };
        // A panicking request must not take the worker down (the job reports the panic
        // through its own channel).
        let _ = std::panic::catch_unwind(AssertUnwindSafe(job));
    }
}

// ---------------------------------------------------------------------------------------
// Accept loop.

/// Serve `router` on `listener` until the process ends: per-connection hyper (HTTP/1.1 and
/// HTTP/2) with `header_read_timeout`, at most `max_connections` open connections.
pub async fn serve(listener: tokio::net::TcpListener, router: axum::Router, opts: &ServerOptions) {
    use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
    use tower::ServiceExt;

    let conns = Arc::new(tokio::sync::Semaphore::new(opts.max_connections));
    let header_timeout = opts.header_read_timeout;
    loop {
        let (sock, peer) = match listener.accept().await {
            Ok(a) => a,
            Err(e) => {
                // EMFILE and friends: back off instead of spinning.
                tracing::warn!("accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let Ok(permit) = conns.clone().try_acquire_owned() else {
            tracing::warn!("connection limit reached; closing connection from {peer}");
            drop(sock);
            continue;
        };
        let _ = sock.set_nodelay(true);
        let router = router.clone();
        tokio::spawn(async move {
            let svc = hyper::service::service_fn(move |mut req: hyper::Request<hyper::body::Incoming>| {
                req.extensions_mut().insert(axum::extract::ConnectInfo::<SocketAddr>(peer));
                router.clone().oneshot(req.map(axum::body::Body::new))
            });
            let mut b = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new());
            b.http1().timer(TokioTimer::new()).header_read_timeout(header_timeout);
            b.http2().timer(TokioTimer::new()).keep_alive_interval(Some(Duration::from_secs(30)));
            if let Err(e) = b.serve_connection_with_upgrades(TokioIo::new(sock), svc).await {
                tracing::debug!("connection {peer}: {e}");
            }
            drop(permit);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_networks() {
        assert_eq!(parse_size("8M"), Some(8 << 20));
        assert_eq!(parse_size("64m"), Some(64 << 20));
        assert_eq!(parse_size("1G"), Some(1 << 30));
        assert_eq!(parse_size("1234"), Some(1234));
        assert_eq!(parse_size("x"), None);
        let n = IpNet::parse("10.0.0.0/8").unwrap();
        assert!(n.contains("10.1.2.3".parse().unwrap()));
        assert!(n.contains("::ffff:10.1.2.3".parse().unwrap()));
        assert!(!n.contains("11.0.0.1".parse().unwrap()));
        let one = IpNet::parse("127.0.0.1").unwrap();
        assert!(one.contains("127.0.0.1".parse().unwrap()) && !one.contains("127.0.0.2".parse().unwrap()));
        let v6 = IpNet::parse("fd00::/8").unwrap();
        assert!(v6.contains("fd12::1".parse().unwrap()) && !v6.contains("fe80::1".parse().unwrap()));
        assert!(IpNet::parse("10.0.0.0/33").is_none());
    }

    #[test]
    fn options_from_env() {
        let env = |k: &str| match k {
            "RUSTFOLIO_WORKERS" => Some("3".to_string()),
            "RUSTFOLIO_MAX_BODY" => Some("1M".to_string()),
            "RUSTFOLIO_TRUSTED_PROXIES" => Some("127.0.0.1, 10.0.0.0/8".to_string()),
            _ => None,
        };
        let o = ServerOptions::from_lookup(&env).unwrap();
        assert_eq!((o.workers, o.queue, o.max_body), (3, 24, 1 << 20));
        assert!(o.is_trusted_proxy("10.9.9.9".parse().unwrap()));
        assert!(!o.is_trusted_proxy("192.168.0.1".parse().unwrap()));
        assert!(ServerOptions::from_lookup(&|k| (k == "RUSTFOLIO_TRUSTED_PROXIES").then(|| "nope".into())).is_err());
        assert!(ServerOptions::default().trusted_proxies.is_empty());
    }

    #[test]
    fn upload_routes() {
        assert!(is_upload_route("/wp-admin/async-upload.php", ""));
        assert!(is_upload_route("/wp-json/wp/v2/media", ""));
        assert!(is_upload_route("/", "rest_route=%2Fwp%2Fv2%2Fmedia"));
        assert!(is_upload_route("/wp-admin/update.php", "action=upload-plugin"));
        assert!(!is_upload_route("/wp-login.php", ""));
        assert!(!is_upload_route("/xmlrpc.php", ""));
        assert!(!is_upload_route("/wp-json/wp/v2/posts", ""));
    }

    #[test]
    fn pool_bounds_queue_and_survives_panics() {
        let pool = WorkerPool::new(1, 1, 1 << 20).unwrap();
        let (gate_tx, gate_rx) = std::sync::mpsc::channel::<()>();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<u32>();
        // Occupy the worker, fill the queue, then the next submit is refused.
        let d = done_tx.clone();
        assert!(
            pool.try_submit(Box::new(move || {
                gate_rx.recv().unwrap();
                d.send(1).unwrap();
            }))
            .is_ok()
        );
        std::thread::sleep(Duration::from_millis(50));
        assert!(pool.try_submit(Box::new(|| panic!("boom"))).is_ok());
        assert!(pool.try_submit(Box::new(|| {})).is_err());
        gate_tx.send(()).unwrap();
        assert_eq!(done_rx.recv().unwrap(), 1);
        // The panicking job did not kill the only worker.
        std::thread::sleep(Duration::from_millis(50));
        let d = done_tx.clone();
        assert!(pool.try_submit(Box::new(move || d.send(2).unwrap())).is_ok());
        assert_eq!(done_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 2);
    }
}
