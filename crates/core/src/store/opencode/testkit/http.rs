//! HTTP/1.1 on loopback, as much as the test kit's servers and the service behind a tee speak: one request a connection.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use serde_json::Value;

/// How long a peer may leave what it is sent unread before it counts as gone.
const UNREAD: Duration = Duration::from_secs(10);

/// How long a service may keep a caller waiting: OpenCode's event stream says something every 15 s.
const SILENT: Duration = Duration::from_secs(60);

/// How long a caller that was answered may take to hang up.
const HANGS_UP: Duration = Duration::from_secs(5);

/// Hands each request that comes to `listener` to a thread of its own, until dropped.
pub(super) struct Server {
    at: SocketAddr,
    over: Arc<AtomicBool>,
}

impl Server {
    pub fn start(listener: TcpListener, serve: impl Fn(Asked) + Send + Sync + 'static) -> io::Result<Server> {
        let server = Server { at: listener.local_addr()?, over: Arc::default() };
        let (serve, over) = (Arc::new(serve), Arc::clone(&server.over));
        thread::spawn(move || {
            for socket in listener.incoming() {
                if over.load(Ordering::SeqCst) {
                    return;
                }
                let serve = Arc::clone(&serve);
                thread::spawn(move || {
                    if let Ok(asked) = socket.and_then(Asked::read) {
                        serve(asked);
                    }
                });
            }
        });
        Ok(server)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.over.store(true, Ordering::SeqCst);
        // Wakes the thread that waits for the next connection.
        TcpStream::connect(self.at).ok();
    }
}

/// A request, its connection open for the answer. Dropped without one, the caller sees the connection end.
pub(super) struct Asked {
    pub method: String,
    pub path: String,
    pub authorization: Option<String>,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
    socket: TcpStream,
}

impl Asked {
    fn read(socket: TcpStream) -> io::Result<Asked> {
        socket.set_nodelay(true)?;
        socket.set_write_timeout(Some(UNREAD))?;
        let mut from = BufReader::new(socket.try_clone()?);
        let (first, mut headers) = head(&mut from)?;
        let mut words = first.split(' ').map(str::to_owned);
        let (Some(method), Some(path)) = (words.next(), words.next()) else { return Err(invalid(&first)) };
        headers.entry("content-length".to_owned()).or_insert_with(|| "0".to_owned());
        let mut body = Vec::new();
        framed(from, &headers)?.read_to_end(&mut body)?;
        let mut header = |name: &str| headers.remove(name);
        Ok(Asked { method, path, authorization: header("authorization"), content_type: header("content-type"), body, socket })
    }

    pub fn answer(mut self, status: u16, body: &[u8]) {
        let head = format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        self.socket.write_all(&[head.as_bytes(), body].concat()).ok();
    }

    /// `Null` stands for no body.
    pub fn answer_json(self, status: u16, body: &Value) {
        let text = if body.is_null() { String::new() } else { body.to_string() };
        self.answer(status, text.as_bytes());
    }

    /// Answers and waits until the caller has read it and hung up.
    pub fn answer_and_wait(self, status: u16, body: &Value) {
        let caller = self.socket.try_clone();
        self.answer_json(status, body);
        if let Ok(mut caller) = caller {
            caller.set_read_timeout(Some(HANGS_UP)).ok();
            caller.read_exact(&mut [0]).ok();
        }
    }

    /// Answers with an event stream, kept open until the `Events` go.
    pub fn stream(mut self) -> io::Result<Events> {
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
        self.socket.write_all(head.as_bytes())?;
        Ok(Events(self.socket))
    }
}

/// An event stream some client reads.
pub(super) struct Events(TcpStream);

impl Events {
    pub fn send(&self, data: &str) -> io::Result<()> {
        self.write(&format!("data: {data}\n\n"))
    }

    pub fn write(&self, text: &str) -> io::Result<()> {
        (&self.0).write_all(format!("{:x}\r\n{text}\r\n", text.len()).as_bytes())
    }

    /// Ends it as whole. One that is only dropped was cut off.
    pub fn end(self) -> io::Result<()> {
        (&self.0).write_all(b"0\r\n\r\n")
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        self.0.shutdown(Shutdown::Both).ok();
    }
}

/// An answer's status and the body still to read, an error where it was cut off. Shutting `socket` down cuts it.
pub(super) struct Answer {
    pub status: u16,
    pub body: Box<dyn BufRead + Send>,
    pub socket: TcpStream,
}

pub(super) fn ask(to: SocketAddr, authorization: &str, method: &str, path: &str, body: &[u8]) -> io::Result<Answer> {
    let mut socket = TcpStream::connect(to)?;
    socket.set_read_timeout(Some(SILENT))?;
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {to}\r\nConnection: close\r\nAuthorization: {authorization}\r\n\
         Accept: application/json, text/event-stream\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    socket.write_all(&[head.as_bytes(), body].concat())?;
    let mut from = BufReader::new(socket.try_clone()?);
    let (first, headers) = head_of_answer(&mut from)?;
    let status = first.split(' ').nth(1).and_then(|status| status.parse().ok()).ok_or_else(|| invalid(&first))?;
    let body: Box<dyn BufRead + Send> = if status == 204 { Box::new(io::empty()) } else { framed(from, &headers)? };
    Ok(Answer { status, body, socket })
}

/// The last line of each record of an event stream, which is the only one of OpenCode's, once the record is whole: a
/// service that is killed leaves off anywhere.
pub(super) fn records(stream: impl BufRead) -> impl Iterator<Item = String> {
    let mut lines = stream.lines();
    std::iter::from_fn(move || {
        let mut last = String::new();
        loop {
            let line = lines.next()?.ok()?;
            if !line.is_empty() {
                last = line;
            } else if !last.is_empty() {
                return Some(last);
            }
        }
    })
}

fn head_of_answer(from: &mut impl BufRead) -> io::Result<(String, HashMap<String, String>)> {
    let (first, headers) = head(from)?;
    if first.starts_with("HTTP/1.") { Ok((first, headers)) } else { Err(invalid(&first)) }
}

/// The first line and the headers, their names in lower case.
fn head(from: &mut impl BufRead) -> io::Result<(String, HashMap<String, String>)> {
    let mut line = || {
        let mut line = String::new();
        match from.read_line(&mut line)? {
            0 => Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
            _ => Ok(line.trim_end().to_owned()),
        }
    };
    let first = line()?;
    let mut headers = HashMap::new();
    loop {
        let header = line()?;
        match header.split_once(':') {
            Some((name, value)) => headers.insert(name.to_ascii_lowercase(), value.trim().to_owned()),
            None if header.is_empty() => return Ok((first, headers)),
            None => return Err(invalid(&header)),
        };
    }
}

/// The body behind `headers`: in chunks, of a length told, or whatever comes until the end.
fn framed(from: BufReader<TcpStream>, headers: &HashMap<String, String>) -> io::Result<Box<dyn BufRead + Send>> {
    if headers.get("transfer-encoding").is_some_and(|encoding| encoding.eq_ignore_ascii_case("chunked")) {
        return Ok(Box::new(BufReader::new(Chunks { from, left: 0 })));
    }
    Ok(match headers.get("content-length") {
        Some(length) => Box::new(from.take(length.parse().map_err(|_| invalid(length))?)),
        None => Box::new(from),
    })
}

struct Chunks<R> {
    from: R,
    /// Of the chunk being read.
    left: usize,
}

impl<R: BufRead> Read for Chunks<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            // The end of the last chunk, then the size of the next.
            let mut size = String::new();
            while size.trim().is_empty() {
                size.clear();
                if self.from.read_line(&mut size)? == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
            }
            self.left = usize::from_str_radix(size.trim(), 16).map_err(|_| invalid(&size))?;
            if self.left == 0 {
                return Ok(0);
            }
        }
        let most = buf.len().min(self.left);
        let read = self.from.read(&mut buf[..most])?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= read;
        Ok(read)
    }
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{what:?} is no HTTP the test kit speaks"))
}
