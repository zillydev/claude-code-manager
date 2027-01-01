//! One socket carries one-line CLI requests and persistent, independently written UI streams.

use super::{endpoint::Acceptor, queues};
use ccm_core::transport::framing;
use ccm_domain::backend::wire::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use crate::machine::ConnId;
use crate::protocol::{Envelope, Response, line};

/// One response line for a connection; the connection ends after `last`.
pub struct Reply {
    pub line: String,
    pub last: bool,
    pub flushed: Option<Sender<()>>,
}

/// What reaches the daemon's loop.
pub enum Msg {
    Shutdown,
    Attach {
        conn: ConnId,
        attach: Attach,
        reply: queues::Output,
        input: queues::Input,
        socket: UnixStream,
        epoch: String,
    },
    Ui {
        conn: ConnId,
    },
    Request {
        conn: ConnId,
        envelope: Envelope,
        reply: Sender<Reply>,
    },
    /// The thread making the fork `conn` asked for is done.
    Forked {
        conn: ConnId,
        made: Result<Box<crate::machine::Forked>, String>,
    },
    /// The client went away before its last reply.
    Gone {
        conn: ConnId,
    },
    /// The hosts queued events, or the clock moved.
    Wake,
}

/// Accepts until the endpoint stops.
pub fn accept(
    acceptor: &Acceptor,
    loop_tx: &Sender<Msg>,
    hello: &Welcome,
    clock: &Arc<dyn crate::clock::Clock>,
) {
    #[cfg(test)]
    super::tests::inject_panic();
    let next = AtomicU64::new(1);
    while let Some(stream) = acceptor.accept() {
        let Ok(stream) = stream else { continue };
        if ccm_core::transport::local::verify_peer(&stream).is_err() {
            continue;
        }
        let conn = next.fetch_add(1, Ordering::SeqCst);
        let tx = loop_tx.clone();
        let mut welcome = hello.clone();
        welcome.client_id = conn;
        let time = clock.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("ccm-orch-conn-{conn}"))
            .spawn(move || serve(stream, conn, &tx, welcome, time));
        if let Err(err) = spawned {
            eprintln!("ccm-orch: could not start a connection thread: {err}");
        }
    }
}

fn serve(
    stream: UnixStream,
    conn: ConnId,
    loop_tx: &Sender<Msg>,
    welcome: Welcome,
    clock: Arc<dyn crate::clock::Clock>,
) {
    let Ok(read) = stream.try_clone() else { return };
    let mut writer = stream;
    let mut reader = BufReader::new(read);
    if matches!(reader.fill_buf(), Ok([0, ..])) {
        duplex(reader, writer, loop_tx, welcome, &*clock);
        return;
    }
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
    if let Err(err) = hang_up_watch(reader, conn, loop_tx) {
        loop_tx.send(Msg::Gone { conn }).ok();
        eprintln!("ccm-orch: could not watch connection {conn} for a hang-up: {err}");
        return;
    }
    write_replies(&mut writer, &replies, conn, loop_tx);
    // Ends the hang-up watch, whose read now returns.
    writer.shutdown(Shutdown::Both).ok();
}

/// A client writes its one line and then only reads: its side ending (a `wait` or `watch` it gave up on) reaches the
/// loop as `Gone` at once, so its waiter never takes a wake (a note's, a quiet warning) a later wait is owed.
fn hang_up_watch(
    mut reader: BufReader<UnixStream>,
    conn: ConnId,
    loop_tx: &Sender<Msg>,
) -> std::io::Result<()> {
    let tx = loop_tx.clone();
    std::thread::Builder::new()
        .name(format!("ccm-orch-hangup-{conn}"))
        .spawn(move || {
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
            tx.send(Msg::Gone { conn }).ok();
        })?;
    Ok(())
}

fn write_replies(
    writer: &mut UnixStream,
    replies: &Receiver<Reply>,
    conn: ConnId,
    loop_tx: &Sender<Msg>,
) {
    for Reply {
        line,
        last,
        flushed,
    } in replies
    {
        if writeln!(writer, "{line}")
            .and_then(|()| writer.flush())
            .is_err()
        {
            loop_tx.send(Msg::Gone { conn }).ok();
            return;
        }
        if let Some(tx) = flushed {
            tx.send(()).ok();
        }
        if last {
            return;
        }
    }
}

fn duplex(
    mut reader: BufReader<UnixStream>,
    mut writer: UnixStream,
    tx: &Sender<Msg>,
    mut welcome: Welcome,
    clock: &dyn crate::clock::Clock,
) {
    let mut preface = [0; framing::PREFACE.len()];
    if reader.read_exact(&mut preface).is_err() || &preface != framing::PREFACE {
        return;
    }
    let Ok(ClientFrame::Hello(hello)) = framing::read(&mut reader) else {
        return;
    };
    if !hello.compatible() {
        framing::write(
            &mut writer,
            &ServerFrame::Error {
                op_id: None,
                message: "incompatible CCM protocol".into(),
            },
        )
        .ok();
        return;
    }
    welcome.server_now_ms = i64::try_from(clock.epoch_ms()).unwrap_or(i64::MAX);
    let conn = welcome.client_id;
    let epoch = welcome.daemon_epoch.clone();
    if framing::write(&mut writer, &ServerFrame::Welcome(welcome)).is_err() {
        return;
    }
    let Ok(ClientFrame::Attach(attach)) = framing::read(&mut reader) else {
        return;
    };
    let Ok(socket) = writer.try_clone() else {
        return;
    };
    let (reply, rx) = queues::output();
    let incoming = queues::Input::new(conn, tx.clone());
    let errors = reply.clone();
    if tx
        .send(Msg::Attach {
            conn,
            attach,
            input: incoming.clone(),
            reply,
            socket,
            epoch,
        })
        .is_err()
    {
        return;
    }
    let input = tx.clone();
    let reading = std::thread::Builder::new()
        .name(format!("ccm-read-{conn}"))
        .spawn(move || {
            loop {
                let (frame, size) = match framing::read_sized(&mut reader) {
                    Ok(frame) => frame,
                    Err(e) if framing::too_large(&e) => {
                        if errors
                            .try_send(ServerFrame::Error {
                                op_id: None,
                                message: e.to_string(),
                            })
                            .is_err()
                        {
                            break;
                        }
                        continue;
                    }
                    Err(_) => break,
                };
                if let ClientFrame::Ping(nonce) = frame {
                    if errors.try_send(ServerFrame::Pong(nonce)).is_err() {
                        break;
                    }
                    continue;
                }
                let detach = matches!(frame, ClientFrame::Detach);
                if incoming.push(frame, size).is_err() {
                    break;
                }
                if detach {
                    return;
                }
            }
            reader.get_ref().shutdown(Shutdown::Both).ok();
            input.send(Msg::Gone { conn }).ok();
        });
    if reading.is_ok() {
        for (bytes, last) in rx {
            if framing::write_encoded(&mut writer, &bytes).is_err() || last {
                break;
            }
        }
    }
    writer.shutdown(Shutdown::Both).ok();
    tx.send(Msg::Gone { conn }).ok();
}

pub(super) fn refused(frame: &ServerFrame, message: String) -> ServerFrame {
    use ccm_domain::Event;
    if let ServerFrame::Event { event, operation } = frame {
        if let Event::Transcript { view, .. } | Event::TranscriptDelta { view, .. } = &event.0 {
            return ServerFrame::Event {
                event: Box::new(WireEvent(Event::TranscriptFailed {
                    view: *view,
                    error: message,
                })),
                operation: operation.clone(),
            };
        }
        return ServerFrame::Error {
            op_id: operation.as_ref().map(|o| o.op_id),
            message,
        };
    }
    ServerFrame::Error {
        op_id: None,
        message,
    }
}
