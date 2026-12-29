//! The HTTP client against a loopback server in the test: what a call sends, what its answer comes to, and how a
//! deadline, a silence and an abort end one. How bytes become an answer is tested beside the parser.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ccm_core::http::{Abort, Endpoint, Method, call, encode, events};
use ccm_core::timing;

use crate::NEVER;

/// One request, its connection left to the test to answer.
pub struct Asked {
    pub head: String,
    pub body: String,
    socket: TcpStream,
}

impl Asked {
    /// `GET /path`, say.
    pub fn line(&self) -> &str {
        self.head.lines().next().and_then(|l| l.strip_suffix(" HTTP/1.1")).unwrap_or_else(|| panic!("{:?}", self.head))
    }

    pub fn answer(self, status: u16, body: &str) {
        self.reply(status, body);
    }

    fn reply(&self, status: u16, body: &str) {
        self.write(&format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n{body}", body.len()));
    }

    /// Answers with an event stream, kept open until this is dropped.
    pub fn stream(self) -> Self {
        self.write("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n");
        self
    }

    pub fn event(&self, data: &str) {
        self.chunk(&format!("data: {data}\n\n"));
    }

    fn chunk(&self, text: &str) {
        self.write(&format!("{:x}\r\n{text}\r\n", text.len()));
    }

    fn write(&self, text: &str) {
        (&self.socket).write_all(text.as_bytes()).unwrap();
    }

    /// Waits until the client has let go of the connection.
    pub fn gone(mut self) {
        self.socket.set_read_timeout(Some(NEVER)).unwrap();
        assert!(matches!(self.socket.read(&mut [0; 1]), Ok(0)), "the client still holds {:?}", self.head);
    }
}

/// A server that hands the test each request as it comes.
pub struct Server {
    url: String,
    asked: mpsc::Receiver<Asked>,
}

impl Server {
    pub fn new() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, asked) = mpsc::channel();
        std::thread::spawn(move || {
            for socket in listener.incoming() {
                if read(socket.unwrap()).is_some_and(|asked| tx.send(asked).is_err()) {
                    return;
                }
            }
        });
        Server { url, asked }
    }

    /// One that answers each request as `answer` says, its address, and the requests, each there before its answer is.
    pub fn answering(answer: impl Fn(&Asked) -> (u16, String) + Send + 'static) -> (String, mpsc::Receiver<Asked>) {
        let server = Server::new();
        let url = server.url.clone();
        let (tx, seen) = mpsc::channel();
        std::thread::spawn(move || {
            for asked in &server.asked {
                let (status, body) = answer(&asked);
                let seen = Asked { head: asked.head.clone(), body: asked.body.clone(), socket: asked.socket.try_clone().unwrap() };
                tx.send(seen).ok();
                asked.reply(status, &body);
            }
        });
        (url, seen)
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn endpoint(&self) -> Endpoint {
        Endpoint::new(&self.url, "s3cret").unwrap()
    }

    pub fn next(&self) -> Asked {
        self.asked.recv_timeout(NEVER).unwrap_or_else(|_| panic!("no request came"))
    }

    /// The next request, if it is there.
    pub fn came(&self) -> Option<Asked> {
        self.asked.try_recv().ok()
    }

    pub fn quiet(&self) -> bool {
        self.came().is_none()
    }
}

/// The request on `socket`; none when the client leaves before the end of one.
fn read(mut socket: TcpStream) -> Option<Asked> {
    let mut raw = Vec::new();
    let mut byte = [0];
    while !raw.ends_with(b"\r\n\r\n") {
        socket.read_exact(&mut byte).ok()?;
        raw.push(byte[0]);
    }
    let head = String::from_utf8(raw).unwrap();
    let length = head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).map_or(0, |n| n.parse().unwrap());
    let mut body = vec![0; length];
    socket.read_exact(&mut body).ok()?;
    Some(Asked { head, body: String::from_utf8(body).unwrap(), socket })
}

/// Runs `body` beside the test; what it came to.
fn beside<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> mpsc::Receiver<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(body()).ok());
    rx
}

#[test]
fn a_call_sends_its_request_and_gives_back_the_status_and_body() {
    let server = Server::new();
    let to = server.endpoint();
    let answered = beside(move || {
        let path = format!("/api/x?location[directory]={}", encode("/a b/é&c"));
        let body = Some(r#"{"text":"é"}"#.as_bytes());
        [call(&to, Method::Patch, &path, body, NEVER, &Abort::default()), call(&to, Method::Post, "/api/y", None, NEVER, &Abort::default())]
    });
    let first = server.next();
    assert_eq!((first.line(), first.body.as_str()), ("PATCH /api/x?location[directory]=%2Fa%20b%2F%C3%A9%26c", r#"{"text":"é"}"#));
    for header in ["Connection: close", "Authorization: Basic b3BlbmNvZGU6czNjcmV0", "Content-Type: application/json"] {
        assert!(first.head.lines().any(|l| l == header), "{header} is not in {:?}", first.head);
    }
    first.answer(409, "no");
    let second = server.next();
    assert_eq!((second.line(), second.body.as_str()), ("POST /api/y", ""));
    second.answer(204, "");
    let [first, second] = answered.recv_timeout(NEVER).unwrap();
    assert_eq!((first.unwrap(), second.unwrap()), ((409, b"no".to_vec()), (204, Vec::new())));
}

#[test]
fn a_path_that_would_break_the_request_is_not_sent() {
    let server = Server::new();
    for path in ["/a b", "/a\r\nX: y", "api", "/é"] {
        let refused = call(&server.endpoint(), Method::Get, path, None, NEVER, &Abort::default());
        assert_eq!(refused.unwrap_err().kind(), ErrorKind::InvalidInput, "{path:?}");
    }
    assert!(server.quiet());
}

#[test]
fn an_endpoint_is_an_address_on_the_network_never_a_name() {
    let at = |url: &str| Endpoint::new(url, "").map(|to| to.addr.to_string()).map_err(|err| err.kind());
    for (url, addr) in [
        ("http://127.0.0.1:4096", "127.0.0.1:4096"),
        ("http://[::1]:4096/", "[::1]:4096"),
        ("http://0.0.0.0:80", "127.0.0.1:80"),
        ("http://[::]:80", "[::1]:80"),
        ("http://192.168.1.7:80", "192.168.1.7:80"),
    ] {
        assert_eq!(at(url).as_deref(), Ok(addr), "{url}");
    }
    assert!(at("http://localhost:4096").is_ok_and(|addr| ["127.0.0.1:4096", "[::1]:4096"].contains(&addr.as_str())));
    for url in [
        "http://example.com:80",
        "http://localhost.example.com:80",
        "http://localhost:80@example.com:80",
        "https://127.0.0.1:80",
        "127.0.0.1:80",
        "http://127.0.0.1",
        "http://127.0.0.1:80/api",
    ] {
        assert_eq!(at(url), Err(ErrorKind::InvalidInput), "{url}");
    }
}

#[test]
fn a_call_nobody_takes_or_answers_fails_in_time() {
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let to = Endpoint::new(&format!("http://{}", closed.local_addr().unwrap()), "").unwrap();
    drop(closed);
    let get = |to: &Endpoint, within| call(to, Method::Get, "/", None, within, &Abort::default()).unwrap_err().kind();
    assert_eq!(get(&to, NEVER), ErrorKind::ConnectionRefused);
    assert_eq!(get(&Server::new().endpoint(), Duration::from_millis(50)), ErrorKind::TimedOut);
}

/// Every byte comes well within the time the whole answer has.
#[test]
fn an_answer_that_trickles_in_does_not_outlast_its_deadline() {
    let server = Server::new();
    let to = server.endpoint();
    let answered = beside(move || call(&to, Method::Get, "/", None, Duration::from_millis(200), &Abort::default()));
    let asked = server.next();
    asked.write("HTTP/1.1 200 OK\r\nContent-Length: 100000\r\n\r\n");
    let ended = timing::poll_every(NEVER, Duration::from_millis(5), || (&asked.socket).write_all(b"x").is_err());
    assert!(ended, "the call is still reading");
    assert_eq!(answered.recv_timeout(NEVER).unwrap().unwrap_err().kind(), ErrorKind::TimedOut);
}

/// A server that refuses a call without reading all of it resets the connection behind its answer.
#[test]
fn an_answer_is_read_though_the_connection_was_reset_behind_it() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let to = Endpoint::new(&format!("http://{}", listener.local_addr().unwrap()), "").unwrap();
    let body = "y".repeat(100_000);
    let long = body.clone();
    let served = beside(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket.read_exact(&mut [0; 10]).unwrap();
        socket.write_all(format!("HTTP/1.1 401 X\r\nContent-Length: {}\r\n\r\n{long}", long.len()).as_bytes()).unwrap();
    });
    let answered = call(&to, Method::Get, "/", None, NEVER, &Abort::default());
    served.recv_timeout(NEVER).unwrap();
    assert_eq!(answered.unwrap(), (401, body.into_bytes()));
}

#[test]
fn events_come_as_they_are_sent_until_the_server_ends_the_stream() {
    let server = Server::new();
    let to = server.endpoint();
    let (tx, heard) = mpsc::channel();
    let ended = beside(move || events(&to, "/api/event", NEVER, &Abort::default(), |event| tx.send(event.to_owned()).unwrap()));
    let stream = server.next().stream();
    assert_eq!(stream.line(), "GET /api/event");
    for event in ["1", "2"] {
        stream.event(event);
        assert_eq!(heard.recv_timeout(NEVER).as_deref(), Ok(event), "it waits for nothing behind it");
    }
    stream.chunk("data: cut o");
    drop(stream);
    ended.recv_timeout(NEVER).unwrap().unwrap();
    assert!(heard.try_recv().is_err(), "half an event is none");
}

#[test]
fn a_silent_stream_is_an_error_and_a_comment_breaks_the_silence() {
    let server = Server::new();
    let to = server.endpoint();
    let silence = Duration::from_secs(1);
    let ended = beside(move || (events(&to, "/", silence, &Abort::default(), |_| {}), Instant::now()));
    let stream = server.next().stream();
    let mut last = Instant::now();
    for _ in 0..12 {
        timing::poll_interval(silence / 10);
        last = Instant::now();
        stream.chunk(": heartbeat\n\n");
    }
    let (ended, at) = ended.recv_timeout(NEVER).unwrap();
    assert_eq!(ended.unwrap_err().kind(), ErrorKind::TimedOut);
    assert!(at > last + silence / 2, "the silence counts from the last comment");
}

#[test]
fn an_answer_that_is_no_stream_is_not_waited_on() {
    for (status, kind, why) in [
        (404, ErrorKind::InvalidData, "GET /api/event answered 404"),
        (200, ErrorKind::InvalidData, "GET /api/event answered with no event stream"),
        (503, ErrorKind::ResourceBusy, "GET /api/event answered 503"),
    ] {
        let server = Server::new();
        let to = server.endpoint();
        let ended = beside(move || events(&to, "/api/event", NEVER, &Abort::default(), |_| {}));
        server.next().answer(status, "{}");
        let err = ended.recv_timeout(NEVER).unwrap().unwrap_err();
        assert_eq!((err.kind(), err.to_string().as_str()), (kind, why));
    }
}

/// The quickest of a few, so that a busy machine does not count against it.
#[test]
fn an_abort_ends_a_blocked_stream_and_a_blocked_call_at_once() {
    let took = (0..5).map(|_| {
        let server = Server::new();
        let (abort, to) = (Abort::default(), server.endpoint());
        let (tx, heard) = mpsc::channel();
        let stream = {
            let (abort, to) = (abort.clone(), to.clone());
            beside(move || events(&to, "/", NEVER, &abort, |_| tx.send(()).unwrap()))
        };
        let open = server.next().stream();
        open.event("1");
        heard.recv_timeout(NEVER).unwrap();
        let answered = {
            let (abort, to) = (abort.clone(), to.clone());
            beside(move || call(&to, Method::Get, "/", None, NEVER, &abort))
        };
        let asked = server.next();
        let at = Instant::now();
        abort.abort();
        assert_eq!(stream.recv_timeout(NEVER).unwrap().unwrap_err().kind(), ErrorKind::ConnectionAborted);
        assert_eq!(answered.recv_timeout(NEVER).unwrap().unwrap_err().kind(), ErrorKind::ConnectionAborted);
        let took = at.elapsed();
        asked.gone();
        open.gone();
        assert_eq!(call(&to, Method::Get, "/", None, NEVER, &abort).unwrap_err().kind(), ErrorKind::ConnectionAborted);
        assert!(server.quiet(), "nothing is sent after an abort");
        took
    });
    let quickest = took.min().unwrap();
    assert!(quickest < Duration::from_millis(50), "{quickest:?}");
}

/// An answer with no length ends where the connection does, which an abort's shutdown also looks like.
#[test]
fn an_aborted_answer_is_never_taken_for_a_whole_one() {
    let server = Server::new();
    let (abort, to) = (Abort::default(), server.endpoint());
    let answered = {
        let abort = abort.clone();
        beside(move || call(&to, Method::Get, "/", None, NEVER, &abort))
    };
    let asked = server.next();
    asked.write("HTTP/1.1 200 OK\r\n\r\nhalf");
    abort.abort();
    assert_eq!(answered.recv_timeout(NEVER).unwrap().unwrap_err().kind(), ErrorKind::ConnectionAborted);
}
