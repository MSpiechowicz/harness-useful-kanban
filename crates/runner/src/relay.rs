//! The relay that lets a container reach the daemon's `/mcp`.
//!
//! The daemon listens on the runner machine's loopback, which a container on the Docker bridge network cannot reach.
//! The runner starts a [`Relay`] on the bridge gateway address instead; the container calls
//! `http://harness-kanban-board:<port>/mcp` (the runner gives it that name with `--add-host`) and the relay passes the
//! call on to the daemon. It sets `Host` to the daemon's own address, so the daemon's host guard accepts the call.
//!
//! The relay is not a general proxy. It forwards `POST /mcp` and nothing else: any other method or path, a `Host` that is
//! not the relay's own address (a rebound DNS name), an `Origin` (a browser) and an `Upgrade` are refused before the
//! daemon is contacted, and so is a body over [`MAX_BODY`]. `Authorization` is passed on, `Cookie` and the hop-by-hop
//! headers are not. The response is streamed back as it arrives, so an event stream works.
//!
//! Dropping the [`Relay`] closes the port and ends every call in flight.

use std::convert::Infallible;
use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Body, Frame, Incoming, SizeHint};
use hyper::header::{
    CONNECTION, CONTENT_LENGTH, COOKIE, EXPECT, HOST, HeaderMap, HeaderName, HeaderValue, ORIGIN, UPGRADE,
};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::timeout;

/// The name containers use for the board. The runner maps it to the gateway address with `--add-host`.
pub const BOARD_HOST: &str = "harness-kanban-board";

/// The largest request body the relay passes on (4 MiB). A larger one gets `413`.
pub const MAX_BODY: usize = 4 * 1024 * 1024;

/// How long the daemon has to accept the connection before the relay answers `502`.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a caller has to send its request head, and then its body.
const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// How many connections the relay serves at once; more wait to be accepted.
const MAX_CONNECTIONS: usize = 64;

/// The one path the relay forwards.
const PATH: &str = "/mcp";

type RelayBody = BoxBody<Bytes, hyper::Error>;

/// A running relay: it accepts on its address until dropped.
pub struct Relay {
    local: SocketAddr,
    url: String,
    accept: AbortHandle,
}

impl Relay {
    /// Starts relaying from `bind` (port 0 picks one) to the daemon at `upstream` (`host:port`). `advertised_host` is the
    /// name containers call the relay by; it is the host in [`Relay::url`] and the one `Host` the relay accepts besides
    /// the bind address itself.
    pub async fn start(bind: SocketAddr, advertised_host: &str, upstream: &str) -> io::Result<Relay> {
        let upstream_host = HeaderValue::from_str(upstream)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "the upstream address is not a valid host"))?;
        let listener = TcpListener::bind(bind).await?;
        let local = listener.local_addr()?;
        let port = local.port();
        let shared = Arc::new(Shared {
            hosts: [
                format!("{advertised_host}:{port}"),
                SocketAddr::new(local.ip(), port).to_string(),
            ],
            upstream: upstream.to_owned(),
            upstream_host,
        });
        let accept = tokio::spawn(accept_loop(listener, shared)).abort_handle();
        Ok(Relay {
            local,
            url: format!("http://{advertised_host}:{port}"),
            accept,
        })
    }

    /// The address the relay listens on.
    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    /// The address containers call, without a trailing slash: `http://<advertised host>:<port>`. Append `/mcp`.
    pub fn url(&self) -> String {
        self.url.clone()
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        // The accept task owns the connection tasks, so they end with it.
        self.accept.abort();
    }
}

impl fmt::Debug for Relay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Relay")
            .field("local", &self.local)
            .field("url", &self.url)
            .finish()
    }
}

/// What every connection of a relay shares.
struct Shared {
    /// The `Host` values the relay accepts, in lower or any case.
    hosts: [String; 2],
    /// Where the daemon is, `host:port`; also the `Host` the daemon is called with.
    upstream: String,
    upstream_host: HeaderValue,
}

async fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    // Dropping the set (when this task is aborted) aborts every connection in it.
    let mut connections = JoinSet::new();
    loop {
        let Ok(permit) = slots.clone().acquire_owned().await else {
            return;
        };
        let Ok((stream, _)) = listener.accept().await else {
            // A failed accept (no file descriptors left, a connection reset on the way) is not the end of the relay.
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        while connections.try_join_next().is_some() {}
        let shared = shared.clone();
        connections.spawn(async move {
            serve(stream, shared).await;
            drop(permit);
        });
    }
}

async fn serve(stream: TcpStream, shared: Arc<Shared>) {
    let service = service_fn(move |request| {
        let shared = shared.clone();
        async move { Ok::<_, Infallible>(handle(&shared, request).await) }
    });
    let mut server = hyper::server::conn::http1::Builder::new();
    server.timer(TokioTimer::new()).header_read_timeout(READ_TIMEOUT);
    // A caller that goes away, or sends garbage, is not worth a word.
    let _ = server.serve_connection(TokioIo::new(stream), service).await;
}

/// Answers one request: refuses it, or forwards it.
async fn handle(shared: &Shared, request: Request<Incoming>) -> Response<RelayBody> {
    match check(shared, &request) {
        Ok(()) => forward(shared, request).await.unwrap_or_else(|refusal| refusal),
        Err(refusal) => refusal,
    }
}

/// Whether the request is one the relay forwards; the refusal otherwise.
fn check(shared: &Shared, request: &Request<Incoming>) -> Result<(), Response<RelayBody>> {
    if request.method() != Method::POST {
        let mut response = text(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
        response
            .headers_mut()
            .insert(hyper::header::ALLOW, HeaderValue::from_static("POST"));
        return Err(response);
    }
    if request.uri().path() != PATH {
        return Err(text(StatusCode::NOT_FOUND, "not found"));
    }
    let mut hosts = request.headers().get_all(HOST).iter();
    let host_ok = match (hosts.next(), hosts.next()) {
        (Some(host), None) => host
            .to_str()
            .is_ok_and(|host| shared.hosts.iter().any(|own| own.eq_ignore_ascii_case(host))),
        _ => false,
    };
    if !host_ok {
        return Err(text(StatusCode::FORBIDDEN, "host not allowed"));
    }
    if request.headers().contains_key(ORIGIN) {
        return Err(text(StatusCode::FORBIDDEN, "origin not allowed"));
    }
    if request.headers().contains_key(UPGRADE) {
        return Err(text(StatusCode::BAD_REQUEST, "upgrade not supported"));
    }
    let declared = request
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|length| length > MAX_BODY as u64) {
        return Err(text(StatusCode::PAYLOAD_TOO_LARGE, "body too large"));
    }
    Ok(())
}

/// Reads the body, calls the daemon and hands back its response. The `Err` is the response to give instead.
async fn forward(shared: &Shared, request: Request<Incoming>) -> Result<Response<RelayBody>, Response<RelayBody>> {
    let (parts, body) = request.into_parts();
    // The whole body is read first: an oversize one is refused before the daemon hears of the call.
    let body = match timeout(READ_TIMEOUT, Limited::new(body, MAX_BODY).collect()).await {
        Err(_) => return Err(text(StatusCode::REQUEST_TIMEOUT, "request body too slow")),
        Ok(Err(error)) if error.is::<LengthLimitError>() => {
            return Err(text(StatusCode::PAYLOAD_TOO_LARGE, "body too large"));
        }
        Ok(Err(_)) => return Err(text(StatusCode::BAD_REQUEST, "bad request body")),
        Ok(Ok(collected)) => collected.to_bytes(),
    };

    let mut upstream = Request::new(Full::new(body));
    *upstream.method_mut() = Method::POST;
    *upstream.uri_mut() = parts
        .uri
        .path_and_query()
        .and_then(|target| target.as_str().parse().ok())
        .ok_or_else(|| text(StatusCode::BAD_REQUEST, "bad request target"))?;
    *upstream.headers_mut() = request_headers(&parts.headers, &shared.upstream_host);

    let unreachable = || text(StatusCode::BAD_GATEWAY, "the board is not reachable");
    let stream = match timeout(CONNECT_TIMEOUT, TcpStream::connect(shared.upstream.as_str())).await {
        Ok(Ok(stream)) => stream,
        _ => return Err(unreachable()),
    };
    let Ok((mut sender, connection)) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await else {
        return Err(unreachable());
    };
    let driver = tokio::spawn(async move {
        let _ = connection.await;
    });
    let driver = AbortOnDrop(driver.abort_handle());
    let Ok(response) = sender.send_request(upstream).await else {
        return Err(unreachable());
    };

    let (mut head, body) = response.into_parts();
    strip_hop_by_hop(&mut head.headers);
    // The connection to the daemon lives as long as its body is being read, and no longer.
    Ok(Response::from_parts(head, Guarded { body, _driver: driver }.boxed()))
}

/// The headers the daemon gets: the caller's, without the ones that are not the relay's to pass on.
fn request_headers(from: &HeaderMap, upstream_host: &HeaderValue) -> HeaderMap {
    let mut headers = from.clone();
    strip_hop_by_hop(&mut headers);
    // The body is sent whole, so its length is set again; a 100-continue was answered by the relay's own server.
    for name in [COOKIE, HOST, CONTENT_LENGTH, EXPECT] {
        headers.remove(name);
    }
    headers.insert(HOST, upstream_host.clone());
    headers
}

/// Removes the hop-by-hop headers (RFC 9110 7.6.1) and the ones the `Connection` header names.
fn strip_hop_by_hop(headers: &mut HeaderMap) {
    let named: Vec<HeaderName> = headers
        .get_all(CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|token| HeaderName::from_bytes(token.trim().as_bytes()).ok())
        .collect();
    for name in named {
        headers.remove(name);
    }
    let fixed: Vec<HeaderName> = headers
        .keys()
        .filter(|name| {
            matches!(
                name.as_str(),
                "connection" | "keep-alive" | "te" | "trailer" | "transfer-encoding" | "upgrade"
            ) || name.as_str().starts_with("proxy-")
        })
        .cloned()
        .collect();
    for name in fixed {
        headers.remove(name);
    }
}

/// A short plain-text response.
fn text(status: StatusCode, message: &'static str) -> Response<RelayBody> {
    let mut response = Response::new(
        Full::new(Bytes::from_static(message.as_bytes()))
            .map_err(|never| match never {})
            .boxed(),
    );
    *response.status_mut() = status;
    response.headers_mut().insert(
        hyper::header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response
}

/// Ends the task it holds when dropped.
struct AbortOnDrop(AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// A response body that keeps the connection to the daemon open while it is read.
struct Guarded {
    body: Incoming,
    _driver: AbortOnDrop,
}

impl Body for Guarded {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        Pin::new(&mut self.body).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::oneshot;

    use super::*;

    /// A stand-in daemon: records what it is sent and answers with a fixed body, or with a stream held open.
    struct Upstream {
        addr: SocketAddr,
        connections: Arc<AtomicUsize>,
        requests: Arc<Mutex<Vec<String>>>,
    }

    /// Reads one request (head and the body its `content-length` names) as text.
    async fn read_request(stream: &mut TcpStream) -> String {
        let mut raw = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = stream.read(&mut chunk).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&raw).to_string();
            if let Some(end) = text.find("\r\n\r\n") {
                let length = text
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if raw.len() >= end + 4 + length {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&raw).to_string()
    }

    /// `gate`: answer with one chunk, then the rest once the gate opens; without it, answer in full at once.
    async fn upstream(gate: Option<oneshot::Receiver<()>>) -> Upstream {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let connections = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (seen, log) = (connections.clone(), requests.clone());
        let mut gate = gate;
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                seen.fetch_add(1, Ordering::SeqCst);
                let request = read_request(&mut stream).await;
                log.lock().unwrap().push(request);
                match gate.take() {
                    None => {
                        let _ = stream
                            .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 11\r\nconnection: close\r\n\r\n{\"ok\":true}")
                            .await;
                    }
                    Some(gate) => {
                        let _ = stream
                            .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n6\r\nfirst\n\r\n")
                            .await;
                        let _ = gate.await;
                        let _ = stream.write_all(b"7\r\nsecond\n\r\n0\r\n\r\n").await;
                    }
                }
                let _ = stream.shutdown().await;
            }
        });
        Upstream {
            addr,
            connections,
            requests,
        }
    }

    async fn relay_to(upstream: SocketAddr) -> Relay {
        Relay::start(
            "127.0.0.1:0".parse().unwrap(),
            "harness-kanban-board",
            &upstream.to_string(),
        )
        .await
        .unwrap()
    }

    /// Sends `request` on a fresh connection and reads until the relay closes it (or fails, keeping what came).
    async fn exchange(addr: SocketAddr, request: Vec<u8>) -> String {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let (mut read, mut write) = stream.split();
        let writing = async move {
            let _ = write.write_all(&request).await;
        };
        let reading = async {
            let mut raw = Vec::new();
            let _ = read.read_to_end(&mut raw).await;
            String::from_utf8_lossy(&raw).to_string()
        };
        tokio::join!(writing, reading).1
    }

    fn post(host: &str, extra: &str, body: &str) -> Vec<u8> {
        format!(
            "POST /mcp HTTP/1.1\r\nhost: {host}\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }

    fn own_host(relay: &Relay) -> String {
        format!("harness-kanban-board:{}", relay.local_addr().port())
    }

    #[tokio::test]
    async fn forwards_a_post_with_the_host_rewritten() {
        let daemon = upstream(None).await;
        let relay = relay_to(daemon.addr).await;
        let request = post(
            &own_host(&relay),
            "authorization: Bearer secret\r\ncookie: session=1\r\ncontent-type: application/json\r\nkeep-alive: timeout=5\r\n",
            "{\"jsonrpc\":\"2.0\"}",
        );
        let response = exchange(relay.local_addr(), request).await;
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert!(response.ends_with("{\"ok\":true}"), "{response}");

        let seen = daemon.requests.lock().unwrap().clone();
        assert_eq!(seen.len(), 1);
        let seen = seen[0].to_ascii_lowercase();
        assert!(seen.starts_with("post /mcp http/1.1\r\n"), "{seen}");
        assert!(seen.contains(&format!("host: {}\r\n", daemon.addr)), "{seen}");
        assert!(seen.contains("authorization: bearer secret\r\n"), "{seen}");
        assert!(seen.contains("content-type: application/json\r\n"), "{seen}");
        assert!(!seen.contains("cookie"), "{seen}");
        assert!(!seen.contains("keep-alive"), "{seen}");
        assert!(!seen.contains("harness-kanban-board"), "{seen}");
        assert!(seen.ends_with("{\"jsonrpc\":\"2.0\"}"), "{seen}");
    }

    #[tokio::test]
    async fn passes_the_query_and_accepts_the_bind_address_as_host() {
        let daemon = upstream(None).await;
        let relay = relay_to(daemon.addr).await;
        let host = relay.local_addr().to_string();
        let request = format!(
            "POST /mcp?session=7 HTTP/1.1\r\nHOST: {host}\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{{}}"
        );
        let response = exchange(relay.local_addr(), request.into_bytes()).await;
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert!(daemon.requests.lock().unwrap()[0].starts_with("POST /mcp?session=7 HTTP/1.1"));
        assert_eq!(
            relay.url(),
            format!("http://harness-kanban-board:{}", relay.local_addr().port())
        );
    }

    #[tokio::test]
    async fn streams_a_chunk_before_the_daemon_has_finished() {
        let (open, gate) = oneshot::channel();
        let daemon = upstream(Some(gate)).await;
        let relay = relay_to(daemon.addr).await;
        let mut stream = TcpStream::connect(relay.local_addr()).await.unwrap();
        stream
            .write_all(&post(&own_host(&relay), "accept: text/event-stream\r\n", "{}"))
            .await
            .unwrap();

        let mut raw = Vec::new();
        let mut chunk = [0u8; 1024];
        timeout(Duration::from_secs(5), async {
            while !String::from_utf8_lossy(&raw).contains("first") {
                let n = stream.read(&mut chunk).await.unwrap();
                assert!(n > 0, "closed before the first chunk");
                raw.extend_from_slice(&chunk[..n]);
            }
        })
        .await
        .expect("the first chunk arrives while the daemon is still holding the stream");
        assert!(!String::from_utf8_lossy(&raw).contains("second"));

        open.send(()).unwrap();
        timeout(Duration::from_secs(5), stream.read_to_end(&mut raw))
            .await
            .unwrap()
            .unwrap();
        let text = String::from_utf8_lossy(&raw);
        assert!(text.contains("text/event-stream") && text.contains("second"), "{text}");
    }

    #[tokio::test]
    async fn refuses_without_calling_the_daemon() {
        let daemon = upstream(None).await;
        let relay = relay_to(daemon.addr).await;
        let own = own_host(&relay);
        let get = |path: &str| format!("GET {path} HTTP/1.1\r\nhost: {own}\r\nconnection: close\r\n\r\n").into_bytes();
        let post_to = |path: &str| {
            format!("POST {path} HTTP/1.1\r\nhost: {own}\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{{}}")
                .into_bytes()
        };
        let cases: Vec<(&str, Vec<u8>, &str)> = vec![
            ("GET /mcp", get("/mcp"), "HTTP/1.1 405"),
            ("GET /api/board", get("/api/board"), "HTTP/1.1 405"),
            ("POST /api/board", post_to("/api/board"), "HTTP/1.1 404"),
            ("POST /runner", post_to("/runner"), "HTTP/1.1 404"),
            ("POST /webhooks/x", post_to("/webhooks/x"), "HTTP/1.1 404"),
            ("POST /mcp/", post_to("/mcp/"), "HTTP/1.1 404"),
            ("foreign host", post("evil.example:80", "", "{}"), "HTTP/1.1 403"),
            (
                "right name, wrong port",
                post("harness-kanban-board:1", "", "{}"),
                "HTTP/1.1 403",
            ),
            (
                "the daemon's own host",
                post(&daemon.addr.to_string(), "", "{}"),
                "HTTP/1.1 403",
            ),
            (
                "origin",
                post(&own, "origin: http://evil.example\r\n", "{}"),
                "HTTP/1.1 403",
            ),
            (
                "upgrade",
                post(&own, "upgrade: websocket\r\nconnection: upgrade\r\n", "{}"),
                "HTTP/1.1 400",
            ),
            (
                "declared oversize",
                // Only declared: sending the body too races the early 413 and the close (a reset on Windows).
                format!(
                    "POST /mcp HTTP/1.1\r\nhost: {own}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    MAX_BODY + 1
                )
                .into_bytes(),
                "HTTP/1.1 413",
            ),
        ];
        for (name, request, status) in cases {
            let response = exchange(relay.local_addr(), request).await;
            assert!(response.starts_with(status), "{name}: {response}");
        }
        // No host at all.
        let response = exchange(
            relay.local_addr(),
            b"POST /mcp HTTP/1.0\r\ncontent-length: 2\r\n\r\n{}".to_vec(),
        )
        .await;
        assert!(response.starts_with("HTTP/1.0 403"), "{response}");
        // An oversize body that does not say so up front.
        let big = "x".repeat(MAX_BODY + 1);
        let chunked = format!(
            "POST /mcp HTTP/1.1\r\nhost: {own}\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n{:x}\r\n{big}\r\n0\r\n\r\n",
            big.len()
        );
        let response = exchange(relay.local_addr(), chunked.into_bytes()).await;
        assert!(response.starts_with("HTTP/1.1 413"), "{response}");

        assert_eq!(daemon.connections.load(Ordering::SeqCst), 0, "the daemon was contacted");
    }

    #[tokio::test]
    async fn answers_502_when_the_daemon_is_down() {
        let dead = {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            listener.local_addr().unwrap()
        };
        let relay = relay_to(dead).await;
        let response = exchange(relay.local_addr(), post(&own_host(&relay), "", "{}")).await;
        assert!(response.starts_with("HTTP/1.1 502"), "{response}");
        assert!(response.ends_with("the board is not reachable"), "{response}");
    }

    #[tokio::test]
    async fn dropping_the_relay_closes_the_port() {
        let daemon = upstream(None).await;
        let relay = relay_to(daemon.addr).await;
        let addr = relay.local_addr();
        assert!(TcpStream::connect(addr).await.is_ok());
        drop(relay);
        let mut refused = false;
        for _ in 0..50 {
            if TcpStream::connect(addr).await.is_err() {
                refused = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(refused, "the port still accepts after the relay was dropped");
    }

    #[tokio::test]
    async fn a_bad_upstream_address_is_refused_at_start() {
        let error = Relay::start("127.0.0.1:0".parse().unwrap(), "h", "bad\nhost")
            .await
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
}
