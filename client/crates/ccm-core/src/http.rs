//! HTTP/1.1 to one known server on this machine, a CLI's background service: a connection per call, every wait bounded,
//! and every socket held where `Abort` can shut it down from another thread.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::timing;
use crate::util::lock;

/// The most a response's status and headers may take.
const HEAD_MAX: u64 = 64 * 1024;
/// The most one body or one event may take: an event repeats its prompt's images whole.
const BODY_MAX: u64 = 128 * 1024 * 1024;

/// Where the server listens and what lets a caller in. It holds the password, so it is not `Debug`.
#[derive(Clone)]
pub struct Endpoint {
    pub addr: SocketAddr,
    pub authorization: String,
}

impl Endpoint {
    /// The server at `url`, `http://<IP address or localhost>:<port>`. Any other host is refused, since the password
    /// would go there.
    pub fn new(url: &str, password: &str) -> io::Result<Endpoint> {
        let refused = || io::Error::new(ErrorKind::InvalidInput, format!("{url} is not http://, an IP address or localhost, and a port"));
        let host = url.strip_prefix("http://").map(|host| host.strip_suffix('/').unwrap_or(host)).ok_or_else(refused)?;
        let addr = match host.strip_prefix("localhost:") {
            Some(port) => {
                let port: u16 = port.parse().map_err(|_| refused())?;
                ("localhost", port).to_socket_addrs()?.find(|addr| addr.ip().is_loopback())
            }
            None => host.parse().ok(),
        };
        let mut addr = addr.ok_or_else(refused)?;
        if addr.ip().is_unspecified() {
            addr.set_ip(if addr.is_ipv4() { Ipv4Addr::LOCALHOST.into() } else { Ipv6Addr::LOCALHOST.into() });
        }
        Ok(Endpoint { addr, authorization: format!("Basic {}", STANDARD.encode(format!("opencode:{password}"))) })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    fn name(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
        }
    }
}

/// Ends, from any thread, the calls it was handed to.
#[derive(Clone, Default)]
pub struct Abort(Arc<Mutex<Held>>);

#[derive(Default)]
struct Held {
    aborted: bool,
    next: u64,
    sockets: BTreeMap<u64, TcpStream>,
}

impl Abort {
    /// Ends every call under way, and every later one as it starts; idempotent.
    pub fn abort(&self) {
        let mut held = lock(&self.0);
        held.aborted = true;
        for socket in held.sockets.values() {
            socket.shutdown(Shutdown::Both).ok();
        }
    }

    pub fn aborted(&self) -> bool {
        lock(&self.0).aborted
    }

    fn hold(&self, socket: &TcpStream) -> io::Result<Hold<'_>> {
        let mut held = lock(&self.0);
        if held.aborted {
            return Err(cut());
        }
        let id = held.next;
        held.next += 1;
        held.sockets.insert(id, socket.try_clone()?);
        Ok(Hold { abort: self, id })
    }

    /// `ended`, unless the abort is what ended it: a shut socket reads as the end of a body.
    fn unless_cut<T>(&self, ended: io::Result<T>) -> io::Result<T> {
        if self.aborted() { Err(cut()) } else { ended }
    }
}

struct Hold<'a> {
    abort: &'a Abort,
    id: u64,
}

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        lock(&self.abort.0).sockets.remove(&self.id);
    }
}

fn cut() -> io::Error {
    io::Error::new(ErrorKind::ConnectionAborted, "the call was cut off")
}

fn invalid(why: impl Into<String>) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, why.into())
}

/// One call and its whole answer, `within` in all: the status and the body.
pub fn call(to: &Endpoint, method: Method, path: &str, body: Option<&[u8]>, within: Duration, abort: &Abort) -> io::Result<(u16, Vec<u8>)> {
    let limit = Limit::By(Instant::now() + within);
    abort.unless_cut(ask(to, method, path, body, limit, abort).and_then(|(answer, _held)| Ok((answer.status, whole(answer.body)?))))
}

/// Streams `path`'s events, one `f` per record, its `data:` lines joined, until the server ends the stream. An error once
/// not even a comment came for `silence`; `ResourceBusy` for a server not ready yet, `InvalidData` for no stream at all.
pub fn events(to: &Endpoint, path: &str, silence: Duration, abort: &Abort, f: impl FnMut(&str)) -> io::Result<()> {
    abort.unless_cut(ask(to, Method::Get, path, None, Limit::Each(silence), abort).and_then(|(answer, _held)| match answer.status {
        200 if answer.event_stream => records(answer.body, f),
        200 => Err(invalid(format!("GET {path} answered with no event stream"))),
        503 => Err(io::Error::new(ErrorKind::ResourceBusy, format!("GET {path} answered 503"))),
        status => Err(invalid(format!("GET {path} answered {status}"))),
    }))
}

/// `segment` percent-encoded, to stand as one path segment or query value.
pub fn encode(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            write!(out, "%{byte:02X}").ok();
        }
    }
    out
}

/// How long the server may keep a caller waiting.
#[derive(Clone, Copy)]
enum Limit {
    /// For everything.
    By(Instant),
    /// For each piece.
    Each(Duration),
}

impl Limit {
    fn left(self) -> io::Result<Duration> {
        let left = match self {
            Limit::By(deadline) => deadline.saturating_duration_since(Instant::now()),
            Limit::Each(piece) => piece,
        };
        if left.is_zero() { Err(late()) } else { Ok(left) }
    }
}

fn late() -> io::Error {
    io::Error::new(ErrorKind::TimedOut, "no answer in time")
}

/// A read or write the socket's own timeout ended fails with `WouldBlock`.
fn timed<T>(done: io::Result<T>) -> io::Result<T> {
    done.map_err(|err| if err.kind() == ErrorKind::WouldBlock { late() } else { err })
}

/// Its timeouts are set without a look at the result: macOS refuses one on a socket the server has reset, which never
/// blocks again and may still hold the answer.
struct Socket {
    tcp: TcpStream,
    limit: Limit,
}

impl Read for Socket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.tcp.set_read_timeout(Some(self.limit.left()?)).ok();
        timed(self.tcp.read(buf))
    }
}

impl Write for Socket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.tcp.set_write_timeout(Some(self.limit.left()?)).ok();
        timed(self.tcp.write(buf))
    }

    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
    }
}

struct Answer<R> {
    status: u16,
    /// By its `Content-Type`.
    event_stream: bool,
    body: Body<R>,
}

/// An answer `abort` can cut while the `Hold` lives.
type Asked<'a> = (Answer<BufReader<Socket>>, Hold<'a>);

fn ask<'a>(to: &Endpoint, method: Method, path: &str, body: Option<&[u8]>, limit: Limit, abort: &'a Abort) -> io::Result<Asked<'a>> {
    if !path.starts_with('/') || !path.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(io::Error::new(ErrorKind::InvalidInput, format!("{path:?} is not an encoded path")));
    }
    let tcp = TcpStream::connect_timeout(&to.addr, limit.left()?.min(timing::HTTP_CONNECT))?;
    let held = abort.hold(&tcp)?;
    tcp.set_nodelay(true)?;
    let mut socket = Socket { tcp, limit };
    let (name, addr, authorization) = (method.name(), to.addr, &to.authorization);
    let body = body.unwrap_or_default();
    let head = format!(
        "{name} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nAuthorization: {authorization}\r\n\
         Accept: application/json, text/event-stream\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    socket.write_all(head.as_bytes())?;
    socket.write_all(body)?;
    Ok((answer(BufReader::new(socket))?, held))
}

/// The answer in `from`, past any `1xx` ahead of it.
fn answer<R: BufRead>(mut from: R) -> io::Result<Answer<R>> {
    let mut room = HEAD_MAX;
    loop {
        let first = line(&mut from, &mut room)?;
        let status = first.starts_with("HTTP/1.").then(|| first.split(' ').nth(1)?.parse().ok()).flatten();
        let status: u16 = status.ok_or_else(|| invalid("the answer is not HTTP"))?;
        let (mut framing, mut event_stream) = (Framing::ToEnd, false);
        loop {
            let header = line(&mut from, &mut room)?.to_ascii_lowercase();
            match header.split_once(':').map(|(name, value)| (name, value.trim())) {
                None if header.is_empty() => break,
                Some(("transfer-encoding", "chunked")) => framing = Framing::Chunked { left: 0, first: true },
                Some(("transfer-encoding", other)) => return Err(invalid(format!("the answer is encoded as {other}"))),
                Some(("content-length", length)) if matches!(framing, Framing::ToEnd) => {
                    framing = Framing::Exactly(length.parse().map_err(|_| invalid(format!("an answer {length} bytes long")))?);
                }
                Some(("content-type", kind)) => event_stream = kind.split(';').next().unwrap_or_default().trim() == "text/event-stream",
                _ => {}
            }
        }
        match status {
            100..=199 => continue,
            204 | 304 => framing = Framing::Exactly(0),
            _ => {}
        }
        return Ok(Answer { status, event_stream, body: Body { from, framing } });
    }
}

/// The next line without its end, taken out of `room`; `UnexpectedEof` when the stream ends before the line does.
fn line(from: &mut impl BufRead, room: &mut u64) -> io::Result<String> {
    let mut line = Vec::new();
    *room -= from.take(*room).read_until(b'\n', &mut line)? as u64;
    if line.pop_if(|last| *last == b'\n').is_none() {
        return Err(if *room == 0 { invalid("the answer is too long") } else { ErrorKind::UnexpectedEof.into() });
    }
    line.pop_if(|last| *last == b'\r');
    Ok(String::from_utf8(line).unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned()))
}

/// A body freed of its framing.
struct Body<R> {
    from: R,
    framing: Framing,
}

enum Framing {
    /// `left` of the current chunk; `first` until one was begun.
    Chunked { left: u64, first: bool },
    /// This many bytes more.
    Exactly(u64),
    /// Whatever comes until the server closes.
    ToEnd,
}

impl<R: BufRead> Read for Body<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Framing::Chunked { left: 0, first } = self.framing {
            let mut room = HEAD_MAX;
            if !first && !line(&mut self.from, &mut room)?.is_empty() {
                return Err(invalid("a chunk runs past its size"));
            }
            let size = line(&mut self.from, &mut room)?;
            let size = size.split(';').next().unwrap_or_default().trim();
            let left = u64::from_str_radix(size, 16).map_err(|_| invalid(format!("a chunk of size {size:?}")))?;
            self.framing = if left == 0 { Framing::Exactly(0) } else { Framing::Chunked { left, first: false } };
        }
        let left = match &mut self.framing {
            Framing::Chunked { left, .. } | Framing::Exactly(left) => left,
            Framing::ToEnd => return self.from.read(buf),
        };
        if *left == 0 || buf.is_empty() {
            return Ok(0);
        }
        let most = usize::try_from(*left).unwrap_or(usize::MAX).min(buf.len());
        let read = self.from.read(&mut buf[..most])?;
        if read == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        *left -= read as u64;
        Ok(read)
    }
}

fn whole(body: impl Read) -> io::Result<Vec<u8>> {
    let mut all = Vec::new();
    if body.take(BODY_MAX + 1).read_to_end(&mut all)? as u64 > BODY_MAX {
        return Err(invalid("the answer is too long"));
    }
    Ok(all)
}

/// `f` for each record's data. A stream has no last record, so where the server stops, even mid-record, is its end.
fn records(body: impl Read, mut f: impl FnMut(&str)) -> io::Result<()> {
    let mut body = BufReader::new(body);
    let mut data: Option<String> = None;
    let mut room = BODY_MAX;
    loop {
        let line = match line(&mut body, &mut room) {
            Err(err) if err.kind() == ErrorKind::UnexpectedEof => return Ok(()),
            line => line?,
        };
        if line.is_empty() {
            if let Some(data) = data.take() {
                f(&data);
            }
            room = BODY_MAX;
        } else if let Some(more) = line.strip_prefix("data:") {
            let more = more.strip_prefix(' ').unwrap_or(more);
            match &mut data {
                Some(data) => {
                    data.push('\n');
                    data.push_str(more);
                }
                None => data = Some(more.to_owned()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// Gives one piece a read, as a socket gives what has arrived.
    struct Pieces<'a>(Vec<&'a [u8]>);

    impl Read for Pieces<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            while self.0.first().is_some_and(|piece| piece.is_empty()) {
                self.0.remove(0);
            }
            self.0.first_mut().map_or(Ok(0), |piece| piece.read(buf))
        }
    }

    fn cut_at<'a>(mut bytes: &'a [u8], cuts: &[usize]) -> Pieces<'a> {
        let mut pieces = Vec::new();
        for pair in [&[0], cuts].concat().windows(2) {
            let (piece, rest) = bytes.split_at(pair[1] - pair[0]);
            pieces.push(piece);
            bytes = rest;
        }
        pieces.push(bytes);
        Pieces(pieces)
    }

    /// Events of `captures/service-wire/basic.jsonl` as the service frames them, one chunk a record, with its
    /// comment line; the chunk ends cut records and even a character in two.
    fn stream() -> (Vec<u8>, Vec<&'static str>) {
        let records = vec![
            r#"{"id":"evt_2bc4343aa001mz4a10l3yJ8XR3","type":"server.connected","data":{"stream":"cf9567e6-2bc0-417c-8e27-8aa1b6ffe4d6"}}"#,
            r#"{"type":"session.text.delta","data":{"ordinal":0,"delta":"naïve – “quoted”\n"}}"#,
            r#"{"type":"session.execution.succeeded","data":{}}"#,
        ];
        let framed = format!("data: {}\n\n: heartbeat\n\ndata: {}\n\nevent: x\ndata: {}\n\n", records[0], records[1], records[2]);
        let split = framed.find('ï').unwrap() + 1;
        let mut raw = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nDate: x\r\n\r\n".to_vec();
        for chunk in [&framed.as_bytes()[..split], &framed.as_bytes()[split..]] {
            raw.extend(format!("{:x}\r\n", chunk.len()).bytes());
            raw.extend(chunk);
            raw.extend(b"\r\n");
        }
        raw.extend(b"0\r\n\r\n");
        (raw, records)
    }

    fn heard(pieces: Pieces) -> Vec<String> {
        let mut heard = Vec::new();
        let answer = answer(BufReader::new(pieces)).unwrap();
        assert_eq!((answer.status, answer.event_stream), (200, true));
        records(answer.body, |record| heard.push(record.to_owned())).unwrap();
        heard
    }

    #[test]
    fn a_stream_split_at_any_byte_gives_the_same_records() {
        let (raw, records) = stream();
        for at in 0..=raw.len() {
            assert_eq!(heard(cut_at(&raw, &[at])), records, "split at {at}");
        }
    }

    proptest! {
        #[test]
        fn a_stream_in_any_pieces_gives_the_same_records(cuts in prop::collection::btree_set(0usize..600, 0..40)) {
            let (raw, records) = stream();
            let cuts: Vec<usize> = cuts.into_iter().filter(|at| *at < raw.len()).collect();
            prop_assert_eq!(heard(cut_at(&raw, &cuts)), records);
        }

        /// However a body is framed and cut, it arrives whole; without its last byte it is an error, not a shorter body.
        #[test]
        fn a_framed_body_is_whole_or_an_error(
            body in prop::collection::vec(any::<u8>(), 1..200),
            chunks in prop::collection::btree_set(1usize..200, 0..6),
            cuts in prop::collection::btree_set(0usize..300, 0..12),
        ) {
            let mut chunked = b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n".to_vec();
            let ends: Vec<usize> = chunks.into_iter().filter(|at| *at < body.len()).collect();
            for piece in cut_at(&body, &ends).0 {
                chunked.extend(format!("{:X};x=y\r\n", piece.len()).bytes());
                chunked.extend(piece);
                chunked.extend(b"\r\n");
            }
            chunked.extend(b"0\r\n\r\n");
            let mut counted = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
            counted.extend(&body);
            for (raw, tail) in [(chunked, "0\r\n\r\n".len()), (counted, 0)] {
                let cuts: Vec<usize> = cuts.iter().copied().filter(|at| *at < raw.len()).collect();
                let read = |raw: &[u8]| answer(BufReader::new(cut_at(raw, &cuts))).and_then(|answer| whole(answer.body));
                prop_assert_eq!(&read(&raw).unwrap(), &body);
                let short = &raw[..raw.len() - tail - 1];
                let cuts: Vec<usize> = cuts.iter().copied().filter(|at| *at < short.len()).collect();
                let cut = answer(BufReader::new(cut_at(short, &cuts))).and_then(|answer| whole(answer.body));
                prop_assert_eq!(cut.unwrap_err().kind(), ErrorKind::UnexpectedEof);
            }
        }
    }

    #[test]
    fn a_records_data_lines_join_and_a_record_without_data_is_none() {
        let mut heard = Vec::new();
        let body = "data: a\ndata:b\r\ndata:\n\nid: 7\n\ndata: cut off";
        records(body.as_bytes(), |record| heard.push(record.to_owned())).unwrap();
        assert_eq!(heard, ["a\nb\n"]);
    }

    #[test]
    fn an_answer_without_a_length_runs_to_the_end_and_one_without_a_body_has_none() {
        let read = |raw: &str| answer(BufReader::new(raw.as_bytes())).and_then(|answer| Ok((answer.status, whole(answer.body)?)));
        assert_eq!(read("HTTP/1.0 500 Oops\r\n\r\nwhy").unwrap(), (500, b"why".to_vec()));
        assert_eq!(read("HTTP/1.1 204 No Content\r\n\r\nstray").unwrap(), (204, Vec::new()));
    }

    #[test]
    fn an_answer_that_is_not_http_or_never_ends_is_refused() {
        let kind = |raw: &[u8]| answer(BufReader::new(raw)).and_then(|answer| whole(answer.body)).unwrap_err().kind();
        assert_eq!(kind(b"SSH-2.0-OpenSSH_9.9\r\n"), ErrorKind::InvalidData);
        assert_eq!(kind(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip, chunked\r\n\r\n"), ErrorKind::InvalidData);
        assert_eq!(kind(b"HTTP/1.1 200 OK\r\nContent-Length: many\r\n\r\n"), ErrorKind::InvalidData);
        assert_eq!(kind(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\nab\r\n"), ErrorKind::InvalidData);
        let endless = [b"HTTP/1.1 200 OK\r\nX: ".to_vec(), vec![b'x'; 70_000]].concat();
        assert_eq!(kind(&endless), ErrorKind::InvalidData);
        let interim = b"HTTP/1.1 100 Continue\r\n\r\n".repeat(3000);
        assert_eq!(kind(&interim), ErrorKind::InvalidData);
        assert_eq!(whole(io::repeat(b'x')).unwrap_err().kind(), ErrorKind::InvalidData);
        assert_eq!(records(io::repeat(b'x'), |_| {}).unwrap_err().kind(), ErrorKind::InvalidData);
    }
}
