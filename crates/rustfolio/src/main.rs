//! RustFolio server binary.
//!
//! ```text
//! RUSTFOLIO_WEB_ROOT=/path/to/web  RUSTFOLIO_LISTEN=0.0.0.0:8080  rustfolio
//! ```
//! The web root holds wp-admin/, wp-includes/, wp-content/ and wp-config.php. The default
//! listen address is `127.0.0.1:8090`; containers use `RUSTFOLIO_LISTEN=0.0.0.0:8080`.
//! Limits, workers and trusted proxies: see [`rustfolio::server`].

use rustfolio::server::ServerOptions;
use rustfolio::{boot, http_server, static_files};
use tower_http::compression::CompressionLayer;

/// jemalloc: far less fragmentation and per-thread arena growth than glibc malloc under
/// concurrent WordPress requests (build with `--no-default-features` for the system allocator).
#[cfg(feature = "jemalloc")]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let opts = match ServerOptions::from_env() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("RustFolio failed to start: {e}");
            std::process::exit(2);
        }
    };
    // The async runtime only does I/O (connections, static files); WordPress requests run on
    // the worker pool. Its blocking pool (file reads) is bounded too.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("rf-io")
        .max_blocking_threads(64)
        .build()
        .unwrap_or_else(|e| {
            eprintln!("RustFolio failed to start: cannot start the runtime: {e}");
            std::process::exit(1);
        });
    rt.block_on(run(opts));
}

async fn run(opts: ServerOptions) {
    // Without wp-config.php the server runs rf-install's setup-config.php flow and boots
    // fully once the file exists.
    let booted = match boot::boot_any() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("RustFolio failed to start: {e}");
            std::process::exit(1);
        }
    };
    let listen = match &booted {
        boot::Booted::Normal(app) | boot::Booted::NoConfig(app, _) => app.cfg.listen.clone(),
    };
    if matches!(booted, boot::Booted::NoConfig(..)) {
        tracing::warn!("no wp-config.php: serving the setup-config.php installer");
    }
    let served = match http_server::Served::with_options(booted, opts.clone()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("RustFolio failed to start: cannot start worker threads: {e}");
            std::process::exit(1);
        }
    };
    let router = axum::Router::new()
        .fallback(http_server::handle)
        .layer(CompressionLayer::new().compress_when(static_files::compression_predicate()))
        // Outside the compression layer: sees the compressed response.
        .layer(axum::middleware::map_response(etag_per_encoding))
        .with_state(served);
    let listener = tokio::net::TcpListener::bind(&listen).await.unwrap_or_else(|e| {
        eprintln!("cannot bind {listen}: {e}");
        std::process::exit(1);
    });
    tracing::info!(
        "RustFolio {} (WordPress {}) listening on http://{listen} ({} workers, queue {})",
        rf_core::RUSTFOLIO_VERSION,
        rf_core::WP_VERSION,
        opts.workers,
        opts.queue
    );
    rustfolio::server::serve(listener, router, &opts).await;
}

async fn etag_per_encoding(r: axum::response::Response) -> axum::response::Response {
    static_files::etag_per_encoding(r)
}
