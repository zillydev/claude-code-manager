//! One ready notification per peer keeps disconnects ahead of every queued frame except the current round.
use super::conn::{Msg, refused};
use crate::machine::ConnId;
use ccm_core::transport::framing;
use ccm_domain::backend::wire::{ClientFrame, ServerFrame};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{self, Receiver, Sender, SyncSender},
    },
};

struct Queue<T> {
    bytes: usize,
    limit: usize,
    items: VecDeque<(usize, T)>,
}

impl<T> Queue<T> {
    fn new(limit: usize) -> Self {
        Self {
            bytes: 0,
            limit,
            items: VecDeque::new(),
        }
    }
    fn push(&mut self, cost: usize, item: T) -> Result<bool, ()> {
        if self.items.len() >= 256 || cost > self.limit - self.bytes {
            return Err(());
        }
        self.bytes += cost;
        self.items.push_back((cost, item));
        Ok(self.items.len() == 1)
    }
    fn pop(&mut self) -> Option<T> {
        let (bytes, value) = self.items.pop_front()?;
        self.bytes -= bytes;
        Some(value)
    }
}

#[derive(Clone)]
pub struct Input {
    queue: Arc<Mutex<Queue<(ClientFrame, usize)>>>,
    tx: Sender<Msg>,
    conn: ConnId,
}
impl Input {
    pub fn new(conn: ConnId, tx: Sender<Msg>) -> Self {
        Self {
            queue: Arc::new(Mutex::new(Queue::new(framing::MAX_MESSAGE))),
            conn,
            tx,
        }
    }
    pub fn push(&self, frame: ClientFrame, bytes: usize) -> Result<(), ()> {
        if self
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(bytes, (frame, bytes))?
        {
            self.signal()?;
        }
        Ok(())
    }
    fn signal(&self) -> Result<(), ()> {
        self.tx.send(Msg::Ui { conn: self.conn }).map_err(|_| ())
    }
    pub fn pop(&self) -> Option<(ClientFrame, usize)> {
        let mut q = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        let frame = q.pop()?;
        if !q.items.is_empty() {
            self.signal().ok();
        }
        Some(frame)
    }
}

type Packet = (Vec<u8>, bool);
struct Lanes {
    control: Queue<Packet>,
    data: Queue<Packet>,
}
#[derive(Clone)]
pub struct Output {
    lanes: Arc<Mutex<Lanes>>,
    wake: SyncSender<()>,
}
pub struct Writer {
    lanes: Arc<Mutex<Lanes>>,
    rx: Receiver<()>,
}
pub fn output() -> (Output, Writer) {
    let lanes = Arc::new(Mutex::new(Lanes {
        control: Queue::new(8192),
        data: Queue::new(framing::MAX_MESSAGE),
    }));
    let (wake, rx) = mpsc::sync_channel(1);
    (
        Output {
            lanes: lanes.clone(),
            wake,
        },
        Writer { lanes, rx },
    )
}
impl Output {
    pub fn try_send(&self, frame: ServerFrame) -> Result<(), ()> {
        let bytes = framing::encode(&frame)
            .or_else(|err| framing::encode(&refused(&frame, err.to_string())))
            .map_err(|_| ())?;
        let mut lanes = self.lanes.lock().unwrap_or_else(PoisonError::into_inner);
        let q = if matches!(frame, ServerFrame::Pong(_)) {
            &mut lanes.control
        } else {
            &mut lanes.data
        };
        q.push(bytes.len(), (bytes, matches!(frame, ServerFrame::Detached)))?;
        match self.wake.try_send(()) {
            Err(mpsc::TrySendError::Disconnected(_)) => Err(()),
            _ => Ok(()),
        }
    }
}
impl Iterator for Writer {
    type Item = Packet;
    fn next(&mut self) -> Option<Packet> {
        loop {
            {
                let mut lanes = self.lanes.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(item) = lanes.control.pop().or_else(|| lanes.data.pop()) {
                    return Some(item);
                }
            }
            self.rx.recv().ok()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bytes_limit_data_and_control_overtakes_queued_replies() {
        let mut queue = Queue::new(100);
        assert_eq!(queue.push(99, 1), Ok(true));
        assert_eq!(queue.push(2, 2), Err(()));
        assert_eq!(queue.pop(), Some(1));
        assert_eq!(queue.push(100, 3), Ok(true));
        let (out, mut writer) = output();
        for op_id in 0..256 {
            out.try_send(ServerFrame::Ack { op_id }).unwrap();
        }
        assert!(out.try_send(ServerFrame::Detached).is_err());
        out.try_send(ServerFrame::Pong(9)).unwrap();
        assert_eq!(
            writer.next().unwrap().0,
            framing::encode(&ServerFrame::Pong(9)).unwrap()
        );
    }
    #[test]
    fn one_pending_notification_per_peer() {
        let (tx, rx) = mpsc::channel();
        let input = Input::new(1, tx.clone());
        for _ in 0..255 {
            input.push(ClientFrame::Detach, 2).unwrap();
        }
        tx.send(Msg::Gone { conn: 2 }).unwrap();
        assert!(matches!(rx.recv(), Ok(Msg::Ui { conn: 1 })));
        input.pop();
        assert!(matches!(rx.recv(), Ok(Msg::Gone { conn: 2 })));
        assert!(matches!(rx.recv(), Ok(Msg::Ui { conn: 1 })));
        assert!(
            input
                .push(ClientFrame::Detach, framing::MAX_MESSAGE)
                .is_err()
        );
    }
}
