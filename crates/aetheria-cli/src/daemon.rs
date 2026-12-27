//! Persistent `aetheriad` JSON-RPC 2.0 daemon listening over a Unix domain socket
//! (`0600` perms, stale-socket cleanup), loopback HTTP/1.1 (`POST /rpc`, `GET /health`,
//! CORS preflight `OPTIONS /rpc`), or both concurrently.
//!
//! Uses a single-writer [`tokio::task::LocalSet`] owning [`SessionManager`] directly
//! (no `Send` requirement on `dyn SimHooks`) while serving concurrent clients.

use std::cell::RefCell;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use aetheria_protocol::{
    CapabilitySet, JsonRpcRequest, JsonRpcResponse, ProtocolError, SessionManager,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream, UnixListener, UnixStream};
use tokio::sync::{Notify, oneshot, watch};
use tokio::task::LocalSet;

use crate::watcher::{SharedSpecWatcher, SpecWatcher, SpecWatcherConfig, spawn_watch_loop};

/// Maximum accepted HTTP request body size (`16 MiB`).
const MAX_HTTP_BODY_BYTES: usize = 16 * 1024 * 1024;

/// Configuration for [`run_daemon`].
#[derive(Clone, Debug)]
pub struct DaemonConfig {
    /// Optional Unix domain socket path.
    pub socket_path: Option<PathBuf>,
    /// Optional HTTP JSON-RPC 2.0 bind address (must be loopback unless `allow_remote == true`).
    pub http_addr: Option<SocketAddr>,
    /// Explicitly permits binding `http_addr` to a non-loopback IP (ADR-0004 §5).
    pub allow_remote: bool,
    /// Idle shutdown timeout in seconds (`0` disables idle shutdown).
    pub idle_ttl_secs: u64,
    /// Capabilities granted to connected clients.
    pub caps: CapabilitySet,
}

/// Ensures the Unix socket file is removed when leaving scope.
struct SocketCleanupGuard {
    path: PathBuf,
}

impl Drop for SocketCleanupGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Bound listener addresses reported back once the daemon is ready.
#[derive(Clone, Debug)]
pub struct BoundAddresses {
    /// Bound Unix domain socket path, if enabled.
    pub socket_path: Option<PathBuf>,
    /// Bound HTTP TCP socket address, if enabled.
    pub http_addr: Option<SocketAddr>,
}

/// Starts the daemon on the configured Unix socket and/or HTTP endpoint and runs until
/// `shutdown_rx` transitions to `true` or the idle TTL expires.
pub async fn run_daemon(
    config: DaemonConfig,
    sessions: SessionManager,
    shutdown_rx: watch::Receiver<bool>,
    ready_notify: Option<Arc<Notify>>,
) -> io::Result<()> {
    run_daemon_with_watcher(config, None, sessions, shutdown_rx, ready_notify, None).await
}

/// Same as [`run_daemon`], additionally sending the actual bound addresses (useful for
/// ephemeral `127.0.0.1:0` tests).
pub async fn run_daemon_with_addrs(
    config: DaemonConfig,
    sessions: SessionManager,
    shutdown_rx: watch::Receiver<bool>,
    ready_notify: Option<Arc<Notify>>,
    bound_tx: Option<oneshot::Sender<BoundAddresses>>,
) -> io::Result<()> {
    run_daemon_with_watcher(config, None, sessions, shutdown_rx, ready_notify, bound_tx).await
}

/// Same as [`run_daemon_with_addrs`], optionally starting a [`SpecWatcher`] polling loop
/// inside the single-writer [`LocalSet`] for live `.toml` hot-reloading.
pub async fn run_daemon_with_watcher(
    config: DaemonConfig,
    watcher: Option<SpecWatcherConfig>,
    sessions: SessionManager,
    mut shutdown_rx: watch::Receiver<bool>,
    ready_notify: Option<Arc<Notify>>,
    bound_tx: Option<oneshot::Sender<BoundAddresses>>,
) -> io::Result<()> {
    if config.socket_path.is_none() && config.http_addr.is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "at least one of socket_path or http_addr must be configured",
        ));
    }

    if let Some(addr) = config.http_addr
        && !addr.ip().is_loopback()
        && !config.allow_remote
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "refusing to bind non-loopback HTTP address {addr} without --allow-remote (ADR-0004 §5)"
            ),
        ));
    }

    let mut _cleanup: Option<SocketCleanupGuard> = None;
    let unix_listener = if let Some(ref sock_path) = config.socket_path {
        prepare_socket_parent(sock_path)?;
        if sock_path.exists() {
            std::fs::remove_file(sock_path)?;
        }
        let listener = UnixListener::bind(sock_path)?;
        set_socket_permissions_0600(sock_path)?;
        _cleanup = Some(SocketCleanupGuard {
            path: sock_path.clone(),
        });
        tracing::info!(
            socket = %sock_path.display(),
            idle_ttl_secs = config.idle_ttl_secs,
            "aetheriad unix socket listening"
        );
        Some(listener)
    } else {
        None
    };

    let (http_listener, bound_http_addr) = if let Some(addr) = config.http_addr {
        let listener = TcpListener::bind(addr).await?;
        let local_addr = listener.local_addr()?;
        tracing::info!(
            http = %local_addr,
            allow_remote = config.allow_remote,
            idle_ttl_secs = config.idle_ttl_secs,
            "aetheriad HTTP JSON-RPC listening"
        );
        (Some(listener), Some(local_addr))
    } else {
        (None, None)
    };

    let initial_watcher = match watcher {
        Some(cfg) => {
            let poll_ms = cfg.poll_interval_ms;
            let w = SpecWatcher::new(&cfg.watch_dir)?;
            tracing::info!(
                watch_dir = %w.watch_dir().display(),
                poll_interval_ms = poll_ms,
                spec_hash = %w.current_hash(),
                "aetheriad spec watcher initialized"
            );
            Some((w, poll_ms))
        }
        None => None,
    };

    if let Some(tx) = bound_tx {
        let _ = tx.send(BoundAddresses {
            socket_path: config.socket_path.clone(),
            http_addr: bound_http_addr,
        });
    }
    if let Some(notify) = ready_notify {
        notify.notify_waiters();
    }

    let shared_sessions = Rc::new(RefCell::new(sessions));
    let shared_watcher: Option<(SharedSpecWatcher, u64)> =
        initial_watcher.map(|(w, ms)| (Rc::new(RefCell::new(w)), ms));
    let activity = Arc::new(Notify::new());
    let local = LocalSet::new();

    local
        .run_until(async move {
            if let Some((ref w, interval_ms)) = shared_watcher {
                spawn_watch_loop(
                    Rc::clone(w),
                    Rc::clone(&shared_sessions),
                    config.caps.clone(),
                    interval_ms,
                    Arc::clone(&activity),
                );
            }
            loop {
                let idle_sleep = if config.idle_ttl_secs > 0 {
                    Some(tokio::time::sleep(Duration::from_secs(config.idle_ttl_secs)))
                } else {
                    None
                };

                tokio::select! {
                    accept_res = async {
                        match unix_listener.as_ref() {
                            Some(l) => l.accept().await,
                            None => std::future::pending().await,
                        }
                    } => {
                        match accept_res {
                            Ok((stream, _addr)) => {
                                activity.notify_waiters();
                                let sess = Rc::clone(&shared_sessions);
                                let caps = config.caps.clone();
                                let act = Arc::clone(&activity);
                                tokio::task::spawn_local(async move {
                                    if let Err(err) = handle_unix_client(stream, sess, caps, act).await {
                                        tracing::warn!(error = %err, "unix client closed with error");
                                    }
                                });
                            }
                            Err(err) => {
                                tracing::error!(error = %err, "unix accept failed");
                                return Err(err);
                            }
                        }
                    }
                    accept_res = async {
                        match http_listener.as_ref() {
                            Some(l) => l.accept().await,
                            None => std::future::pending().await,
                        }
                    } => {
                        match accept_res {
                            Ok((stream, _peer)) => {
                                activity.notify_waiters();
                                let sess = Rc::clone(&shared_sessions);
                                let caps = config.caps.clone();
                                let act = Arc::clone(&activity);
                                let watch_handle = shared_watcher.as_ref().map(|(w, _)| Rc::clone(w));
                                tokio::task::spawn_local(async move {
                                    if let Err(err) =
                                        handle_http_client(stream, sess, caps, act, watch_handle)
                                            .await
                                    {
                                        tracing::warn!(error = %err, "http client closed with error");
                                    }
                                });
                            }
                            Err(err) => {
                                tracing::error!(error = %err, "http accept failed");
                                return Err(err);
                            }
                        }
                    }
                    _ = activity.notified() => {
                        // Reset idle timer.
                    }
                    _ = async {
                        if let Some(timer) = idle_sleep {
                            timer.await;
                        } else {
                            std::future::pending::<()>().await;
                        }
                    } => {
                        tracing::info!("aetheriad idle TTL reached; shutting down");
                        break;
                    }
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            tracing::info!("aetheriad shutdown requested");
                            break;
                        }
                    }
                }
            }
            Ok(())
        })
        .await
}

async fn handle_unix_client(
    stream: UnixStream,
    sessions: Rc<RefCell<SessionManager>>,
    caps: CapabilitySet,
    activity: Arc<Notify>,
) -> io::Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();

    loop {
        line.clear();
        let n = reader.read_line(&mut line).await?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        activity.notify_waiters();

        let response = match serde_json::from_str::<JsonRpcRequest>(trimmed) {
            Ok(req) => sessions.borrow_mut().dispatch(&req, &caps),
            Err(err) => JsonRpcResponse::err(
                serde_json::Value::Null,
                ProtocolError::invalid_params(format!("Malformed JSON-RPC request: {err}")),
            ),
        };

        let mut encoded = serde_json::to_string(&response)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        encoded.push('\n');
        write_half.write_all(encoded.as_bytes()).await?;
        write_half.flush().await?;
    }

    Ok(())
}

async fn handle_http_client(
    stream: TcpStream,
    sessions: Rc<RefCell<SessionManager>>,
    caps: CapabilitySet,
    activity: Arc<Notify>,
    watcher: Option<SharedSpecWatcher>,
) -> io::Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);

    let mut request_line = String::new();
    if reader.read_line(&mut request_line).await? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_target = parts.next().unwrap_or("/");
    let path = raw_target.split('?').next().unwrap_or("/");

    let mut content_length: usize = 0;
    let mut origin: Option<String> = None;

    let mut header_line = String::new();
    loop {
        header_line.clear();
        let n = reader.read_line(&mut header_line).await?;
        if n == 0 {
            break;
        }
        let trimmed = header_line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            let val = value.trim();
            if name.eq_ignore_ascii_case("content-length") {
                content_length = val.parse::<usize>().unwrap_or(0);
            } else if name.eq_ignore_ascii_case("origin") {
                origin = Some(val.to_string());
            }
        }
    }

    if content_length > MAX_HTTP_BODY_BYTES {
        let body = r#"{"error":"request body too large"}"#;
        write_http_response(
            &mut write_half,
            "413 Payload Too Large",
            "application/json",
            body.as_bytes(),
            origin.as_deref(),
        )
        .await?;
        return Ok(());
    }

    let mut body_buf = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body_buf).await?;
    }

    activity.notify_waiters();

    match (method, path) {
        ("OPTIONS", "/rpc") => {
            write_http_response(
                &mut write_half,
                "204 No Content",
                "text/plain",
                b"",
                origin.as_deref(),
            )
            .await?;
        }
        ("GET", "/health") => {
            let count = sessions.borrow().session_count();
            let body = format!(r#"{{"ok":true,"sessions":{count}}}"#);
            write_http_response(
                &mut write_half,
                "200 OK",
                "application/json",
                body.as_bytes(),
                origin.as_deref(),
            )
            .await?;
        }
        ("GET", "/watch") => {
            let (watching, events) = match watcher.as_ref() {
                Some(w) => (true, w.borrow().events()),
                None => (false, Vec::new()),
            };
            let payload = serde_json::json!({
                "watching": watching,
                "events": events,
            });
            let encoded = serde_json::to_vec(&payload)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            write_http_response(
                &mut write_half,
                "200 OK",
                "application/json",
                &encoded,
                origin.as_deref(),
            )
            .await?;
        }
        ("POST", "/rpc") => {
            let response = match serde_json::from_slice::<JsonRpcRequest>(&body_buf) {
                Ok(req) => sessions.borrow_mut().dispatch(&req, &caps),
                Err(err) => JsonRpcResponse::err(
                    serde_json::Value::Null,
                    ProtocolError::invalid_params(format!("Malformed JSON-RPC request: {err}")),
                ),
            };
            let encoded = serde_json::to_vec(&response)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            write_http_response(
                &mut write_half,
                "200 OK",
                "application/json",
                &encoded,
                origin.as_deref(),
            )
            .await?;
        }
        _ => {
            let body = r#"{"error":"not found"}"#;
            write_http_response(
                &mut write_half,
                "404 Not Found",
                "application/json",
                body.as_bytes(),
                origin.as_deref(),
            )
            .await?;
        }
    }

    Ok(())
}

fn cors_allow_origin(origin: Option<&str>) -> &str {
    if let Some(orig) = origin
        && (orig.starts_with("http://localhost")
            || orig.starts_with("http://127.0.0.1")
            || orig.starts_with("https://localhost")
            || orig.starts_with("https://127.0.0.1"))
    {
        return orig;
    }
    "*"
}

async fn write_http_response(
    writer: &mut tokio::net::tcp::OwnedWriteHalf,
    status: &str,
    content_type: &str,
    body: &[u8],
    origin: Option<&str>,
) -> io::Result<()> {
    let allow_origin = cors_allow_origin(origin);
    let headers = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: {allow_origin}\r\n\
         Access-Control-Allow-Methods: POST, GET, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    writer.write_all(headers.as_bytes()).await?;
    if !body.is_empty() {
        writer.write_all(body).await?;
    }
    writer.flush().await
}

fn prepare_socket_parent(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}

#[cfg(unix)]
fn set_socket_permissions_0600(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let perms = std::fs::Permissions::from_mode(0o600);
    std::fs::set_permissions(path, perms)
}

#[cfg(not(unix))]
fn set_socket_permissions_0600(_path: &Path) -> io::Result<()> {
    Ok(())
}
