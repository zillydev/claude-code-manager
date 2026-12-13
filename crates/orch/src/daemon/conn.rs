//! The socket side: an accept thread hands each connection to a thread of its own, which reads one request line,
//! passes it to the daemon's loop and writes back every response line the loop sends, until the last one.

use std::io::{BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use crate::machine::ConnId;
use crate::protocol::{Envelope, Response, line};

/// One response line for a connection; the connection ends after `last`.
pub struct Reply {
    pub line: String,
    pub last: bool,
}

/// What reaches the daemon's loop.
pub enum Msg {
    Request {
        conn: ConnId,
        envelope: Envelope,
        reply: Sender<Reply>,
    },
    /// The client went away before its last reply.
    Gone { conn: ConnId },
    /// The hosts queued events, or the clock moved.
    Wake,
}

/// Accepts until `stop` is set (the loop then connects once to unblock it).
pub fn accept(listener: UnixListener, loop_tx: Sender<Msg>, stop: Arc<AtomicBool>) {
    let next = AtomicU64::new(1);
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else { continue };
        let conn = next.fetch_add(1, Ordering::SeqCst);
        let tx = loop_tx.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("ccm-orch-conn-{conn}"))
            .spawn(move || serve(stream, conn, &tx));
        if let Err(err) = spawned {
            eprintln!("ccm-orch: could not start a connection thread: {err}");
        }
    }
}

fn serve(stream: UnixStream, conn: ConnId, loop_tx: &Sender<Msg>) {
    let Ok(read) = stream.try_clone() else { return };
    let mut writer = stream;
    let mut reader = BufReader::new(read);
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    let envelope = match serde_json::from_str::<Envelope>(first.trim()) {
        Ok(envelope) => envelope,
        Err(err) => {
            let refused = Response::error(format!(
                "the daemon could not read the request ({err}); is this ccm older than the daemon?"
            ));
            writeln!(writer, "{}", line(&refused)).ok();
            return;
        }
    };
    let (reply, replies): (Sender<Reply>, Receiver<Reply>) = channel();
    if loop_tx
        .send(Msg::Request {
            conn,
            envelope,
            reply,
        })
        .is_err()
    {
        return;
    }
    hang_up_watch(reader, conn, loop_tx);
    write_replies(&mut writer, &replies, conn, loop_tx);
    // Ends the hang-up watch, whose read now returns.
    writer.shutdown(Shutdown::Both).ok();
}

/// A client writes its one line and then only reads: its side ending (a `wait` or `watch` it gave up on) reaches the
/// loop as `Gone` at once, so its waiter never takes a wake (a note's, a quiet warning) a later wait is owed.
fn hang_up_watch(mut reader: BufReader<UnixStream>, conn: ConnId, loop_tx: &Sender<Msg>) {
    let tx = loop_tx.clone();
    let watch = std::thread::Builder::new()
        .name(format!("ccm-orch-hangup-{conn}"))
        .spawn(move || {
            if matches!(reader.read_line(&mut String::new()), Ok(0) | Err(_)) {
                tx.send(Msg::Gone { conn }).ok();
            }
        });
    if let Err(err) = watch {
        eprintln!("ccm-orch: could not watch connection {conn} for a hang-up: {err}");
    }
}

fn write_replies(
    writer: &mut UnixStream,
    replies: &Receiver<Reply>,
    conn: ConnId,
    loop_tx: &Sender<Msg>,
) {
    for Reply { line, last } in replies {
        if writeln!(writer, "{line}")
            .and_then(|()| writer.flush())
            .is_err()
        {
            loop_tx.send(Msg::Gone { conn }).ok();
            return;
        }
        if last {
            return;
        }
    }
}
