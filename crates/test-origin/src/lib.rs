//! Test-only loopback HTTP origin with scripted faults.
//!
//! This crate exists for deterministic provider tests: it scripts status codes,
//! headers and bodies per request, including `Retry-After`, 500-then-200,
//! truncated bodies, declared-length mismatches, stalled bodies and connections
//! dropped after headers. It records request and byte counters so a test can
//! prove that no extra request was made.
//!
//! It is a test dependency, never shipped behavior. The crate must only appear
//! under `[dev-dependencies]`; no production crate may depend on it, so it is
//! unreachable from a release build.
//!
//! Replies are served in order. Once the script is exhausted the last reply is
//! served again, which keeps a "500 then 200" script useful after recovery.
//! Every connection carries one request, is answered with
//! `Connection: close`, and is then closed.
//!
//! ```no_run
//! use carbon_test_origin::{Origin, Reply};
//!
//! let origin = Origin::start([
//!     Reply::new(429).retry_after(30),
//!     Reply::new(200).body(b"verified".to_vec()),
//! ])
//! .unwrap();
//! assert_eq!(origin.get("/version").unwrap().status, 429);
//! assert_eq!(origin.get("/version").unwrap().status, 200);
//! assert_eq!(origin.requests(), 2);
//! ```

use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const READ_TIMEOUT: Duration = Duration::from_secs(10);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_REQUEST_BODY_BYTES: usize = 8 * 1024 * 1024;

/// How much of a scripted body actually reaches the client.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BodyMode {
    /// Send the whole body.
    Complete,
    /// Send a prefix, then close the connection.
    TruncateAfter(usize),
    /// Send a prefix, wait, then close the connection.
    StallAfter { bytes: usize, delay: Duration },
}

/// One scripted HTTP reply.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    declared_length: Option<usize>,
    body_mode: BodyMode,
}

impl Reply {
    /// A reply with `status`, no headers and an empty body.
    pub fn new(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
            declared_length: None,
            body_mode: BodyMode::Complete,
        }
    }

    /// Replace the body sent when the reply is complete.
    pub fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }

    /// Add one response header.
    ///
    /// Header names and values must not contain CR or LF; a response must not
    /// let a test write a second response.
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let name = name.into();
        let value = value.into();
        assert!(
            !has_line_break(&name) && !has_line_break(&value),
            "a fault origin header must not contain CR or LF"
        );
        self.headers.push((name, value));
        self
    }

    /// Add a `Retry-After` header in delta-seconds form.
    pub fn retry_after(self, seconds: u64) -> Self {
        self.header("Retry-After", seconds.to_string())
    }

    /// Announce a `Content-Length` that differs from the real body length.
    ///
    /// This models a provider whose declared length is wrong so a consumer's
    /// size check can be exercised.
    pub fn declared_length(mut self, bytes: usize) -> Self {
        self.declared_length = Some(bytes);
        self
    }

    /// Send only the first `bytes` bytes of the body, then close the connection.
    ///
    /// `Content-Length` still announces the complete body.
    pub fn truncate_after(mut self, bytes: usize) -> Self {
        self.body_mode = BodyMode::TruncateAfter(bytes);
        self
    }

    /// Send the headers and close the connection before any body byte.
    pub fn drop_after_headers(mut self) -> Self {
        self.body_mode = BodyMode::TruncateAfter(0);
        self
    }

    /// Send the first `bytes` bytes of the body, wait `delay`, then close.
    ///
    /// This models a slow body so a caller's cancellation and read deadline can
    /// be tested against a response that never completes.
    pub fn stall_after(mut self, bytes: usize, delay: Duration) -> Self {
        self.body_mode = BodyMode::StallAfter { bytes, delay };
        self
    }
}

/// One observed request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestRecord {
    /// The request method.
    pub method: String,
    /// The requested target exactly as received.
    pub path: String,
    /// Request headers with lowercased names.
    pub headers: BTreeMap<String, String>,
    /// Declared request body bytes.
    pub body_bytes: u64,
    /// The status of the reply selected for this request.
    pub status: u16,
}

/// A client-visible response.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Exchange {
    /// The response status code.
    pub status: u16,
    /// Response headers with lowercased names, in wire order.
    pub headers: Vec<(String, String)>,
    /// Body bytes actually received before the connection closed.
    pub body: Vec<u8>,
    /// The `Content-Length` the response announced, if it announced one.
    pub declared_length: Option<usize>,
}

impl Exchange {
    /// The first value of `name`, compared case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Whether the received body length matches the announced length.
    pub fn is_complete(&self) -> bool {
        self.declared_length
            .is_none_or(|length| length == self.body.len())
    }
}

/// A loopback origin that serves a fixed script of replies.
pub struct Origin {
    addr: SocketAddr,
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

struct Shared {
    script: Vec<Reply>,
    next: AtomicU64,
    requests: AtomicU64,
    response_body_bytes: AtomicU64,
    request_body_bytes: AtomicU64,
    stop: AtomicBool,
    records: Mutex<Vec<RequestRecord>>,
}

impl Origin {
    /// Start an origin on an ephemeral loopback port.
    ///
    /// At least one reply is required. The last reply repeats after the script
    /// is exhausted.
    pub fn start(script: impl IntoIterator<Item = Reply>) -> io::Result<Self> {
        let script: Vec<Reply> = script.into_iter().collect();
        assert!(
            !script.is_empty(),
            "a fault origin needs at least one reply"
        );
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        let shared = Arc::new(Shared {
            script,
            next: AtomicU64::new(0),
            requests: AtomicU64::new(0),
            response_body_bytes: AtomicU64::new(0),
            request_body_bytes: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            records: Mutex::new(Vec::new()),
        });
        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("carbon-test-origin".to_owned())
            .spawn(move || run(listener, &worker_shared))?;
        Ok(Self {
            addr,
            shared,
            worker: Some(worker),
        })
    }

    /// The bound loopback address.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The origin root as `http://127.0.0.1:<port>`.
    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// An absolute URL for `path`, adding a leading slash when needed.
    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url(), absolute(path))
    }

    /// Issue one GET and read the reply to the end of the connection.
    pub fn get(&self, path: &str) -> io::Result<Exchange> {
        self.request("GET", path)
    }

    /// Issue one request and read the reply to the end of the connection.
    pub fn request(&self, method: &str, path: &str) -> io::Result<Exchange> {
        let mut stream = TcpStream::connect_timeout(&self.addr, CONNECT_TIMEOUT)?;
        stream.set_read_timeout(Some(READ_TIMEOUT))?;
        stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
        write!(
            stream,
            "{method} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            absolute(path),
            self.addr
        )?;
        stream.flush()?;

        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Err(invalid("fault origin closed without a response"));
        }
        let mut fields = line.split_whitespace();
        let version = fields.next().unwrap_or_default();
        if !version.starts_with("HTTP/1.") {
            return Err(invalid("fault origin response is not HTTP/1.x"));
        }
        let status: u16 = fields
            .next()
            .ok_or_else(|| invalid("fault origin response has no status"))?
            .parse()
            .map_err(|_| invalid("fault origin response status is not a number"))?;

        let mut headers = Vec::new();
        let mut declared_length = None;
        let mut total = line.len();
        loop {
            line.clear();
            if reader.read_line(&mut line)? == 0 {
                return Err(invalid("fault origin response ended inside its headers"));
            }
            if line == "\r\n" || line == "\n" {
                break;
            }
            total += line.len();
            if total > MAX_HEADER_BYTES {
                return Err(invalid("fault origin response headers are too large"));
            }
            let Some((name, value)) = line.split_once(':') else {
                return Err(invalid("fault origin response header has no colon"));
            };
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim().to_owned();
            if name == "content-length" {
                declared_length = value.parse().ok();
            }
            headers.push((name, value));
        }

        let mut body = Vec::new();
        reader.read_to_end(&mut body)?;
        Ok(Exchange {
            status,
            headers,
            body,
            declared_length,
        })
    }

    /// The number of fully parsed requests served.
    pub fn requests(&self) -> u64 {
        self.shared.requests.load(Ordering::SeqCst)
    }

    /// Response body bytes written, including truncated prefixes.
    pub fn response_body_bytes(&self) -> u64 {
        self.shared.response_body_bytes.load(Ordering::SeqCst)
    }

    /// Request body bytes read.
    pub fn request_body_bytes(&self) -> u64 {
        self.shared.request_body_bytes.load(Ordering::SeqCst)
    }

    /// A snapshot of the request log in arrival order.
    pub fn records(&self) -> Vec<RequestRecord> {
        self.shared
            .records
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for Origin {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        // Wake the idle accept loop without requesting a scripted reply.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_secs(2));
        if let Some(worker) = self.worker.take() {
            let result = worker.join();
            if !thread::panicking() {
                result.unwrap();
            }
        }
    }
}

struct Request {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body_bytes: u64,
}

fn run(listener: TcpListener, shared: &Shared) {
    for incoming in listener.incoming() {
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = incoming else { break };
        // A client that hangs up must not stop the origin or fail another test.
        let _ = serve(stream, shared);
    }
}

fn serve(mut stream: TcpStream, shared: &Shared) -> io::Result<()> {
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;

    let request = {
        let mut reader = BufReader::new(&stream);
        read_request(&mut reader)?
    };
    let Some(request) = request else {
        return Ok(());
    };

    let index = shared.next.fetch_add(1, Ordering::SeqCst);
    let script_index = usize::try_from(index)
        .unwrap_or(usize::MAX)
        .min(shared.script.len() - 1);
    let reply = &shared.script[script_index];
    shared.requests.fetch_add(1, Ordering::SeqCst);
    shared
        .request_body_bytes
        .fetch_add(request.body_bytes, Ordering::SeqCst);
    shared
        .records
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(RequestRecord {
            method: request.method,
            path: request.path,
            headers: request.headers,
            body_bytes: request.body_bytes,
            status: reply.status,
        });

    write_reply(&mut stream, reply, &shared.response_body_bytes)
}

fn read_request(reader: &mut BufReader<&TcpStream>) -> io::Result<Option<Request>> {
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    if line.len() > MAX_HEADER_BYTES {
        return Err(invalid("fault origin request line is too long"));
    }
    let mut fields = line.split_whitespace();
    let method = fields
        .next()
        .ok_or_else(|| invalid("fault origin request line has no method"))?
        .to_owned();
    let path = fields
        .next()
        .ok_or_else(|| invalid("fault origin request line has no target"))?
        .to_owned();

    let mut headers = BTreeMap::new();
    let mut content_length = 0_u64;
    let mut total = line.len();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Err(invalid("fault origin request ended inside its headers"));
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        total += line.len();
        if total > MAX_HEADER_BYTES {
            return Err(invalid("fault origin request headers are too large"));
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(invalid("fault origin request header has no colon"));
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim().to_owned();
        if name == "content-length" {
            content_length = value
                .parse()
                .map_err(|_| invalid("fault origin request content-length is invalid"))?;
        }
        headers.insert(name, value);
    }

    if content_length > MAX_REQUEST_BODY_BYTES as u64 {
        return Err(invalid("fault origin request body is too large"));
    }
    if content_length != 0 {
        let mut body = vec![0; content_length as usize];
        reader.read_exact(&mut body)?;
    }

    Ok(Some(Request {
        method,
        path,
        headers,
        body_bytes: content_length,
    }))
}

fn write_reply(stream: &mut TcpStream, reply: &Reply, sent: &AtomicU64) -> io::Result<()> {
    let declared = reply.declared_length.unwrap_or(reply.body.len());
    let mut head = format!("HTTP/1.1 {} {}\r\n", reply.status, reason(reply.status));
    for (name, value) in &reply.headers {
        if name.eq_ignore_ascii_case("content-length") || name.eq_ignore_ascii_case("connection") {
            continue;
        }
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str(&format!(
        "Content-Length: {declared}\r\nConnection: close\r\n\r\n"
    ));
    stream.write_all(head.as_bytes())?;

    let (limit, delay) = match reply.body_mode {
        BodyMode::Complete => (reply.body.len(), None),
        BodyMode::TruncateAfter(bytes) => (bytes.min(reply.body.len()), None),
        BodyMode::StallAfter { bytes, delay } => (bytes.min(reply.body.len()), Some(delay)),
    };
    if limit != 0 {
        stream.write_all(&reply.body[..limit])?;
        sent.fetch_add(limit as u64, Ordering::SeqCst);
    }
    stream.flush()?;
    if let Some(delay) = delay {
        thread::sleep(delay);
    }
    Ok(())
}

fn absolute(path: &str) -> String {
    if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    }
}

fn has_line_break(value: &str) -> bool {
    value.contains('\r') || value.contains('\n')
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        410 => "Gone",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Status",
    }
}

#[cfg(test)]
mod tests;
