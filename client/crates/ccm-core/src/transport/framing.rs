//! A message is one length-prefixed JSON value or contiguous JSON chunks, each within the physical frame limit.
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};

pub const BRIDGE_READY: &[u8] = b"\nCCM-BRIDGE-READY\n";
pub const PREFACE: &[u8; 8] = b"\0CCM-UI\n";
pub const MAX_FRAME: usize = 32 * 1024 * 1024;
pub const MAX_MESSAGE: usize = 4 * MAX_FRAME;
// JSON already escapes controls. Quoting a piece of it can at most double its size.
const CHUNK: usize = MAX_FRAME / 2 - 128;

#[derive(Serialize, Deserialize)]
struct Part<'a> {
    ccm_chunk: std::borrow::Cow<'a, str>,
    more: bool,
}

#[derive(Debug)]
struct Oversize;
impl std::fmt::Display for Oversize {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CCM message exceeds the {} MiB transfer limit", MAX_MESSAGE >> 20)
    }
}
impl std::error::Error for Oversize {}
fn oversize() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, Oversize)
}
pub fn too_large(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|e| e.is::<Oversize>())
}

fn packet(source: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut header = [0; 4];
    source.read_exact(&mut header)?;
    let size = u32::from_be_bytes(header) as usize;
    if size == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "empty CCM frame"));
    }
    if size > MAX_FRAME {
        if io::copy(&mut source.take(size as u64), &mut io::sink())? != size as u64 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        return Err(oversize());
    }
    let mut bytes = vec![0; size];
    source.read_exact(&mut bytes)?;
    Ok(bytes)
}

pub fn read<T: DeserializeOwned>(source: impl Read) -> io::Result<T> {
    read_sized(source).map(|(value, _)| value)
}
pub fn read_sized<T: DeserializeOwned>(mut source: impl Read) -> io::Result<(T, usize)> {
    let mut bytes = packet(&mut source)?;
    if bytes.starts_with(br#"{"ccm_chunk":"#) {
        let mut message = Vec::new();
        let mut oversized = false;
        loop {
            let part: Part = serde_json::from_slice(&bytes)?;
            oversized |= part.ccm_chunk.len() > CHUNK || part.ccm_chunk.len() > MAX_MESSAGE - message.len();
            if !oversized {
                message.extend_from_slice(part.ccm_chunk.as_bytes());
            }
            if !part.more {
                break;
            }
            bytes = packet(&mut source)?;
        }
        if oversized {
            return Err(oversize());
        }
        bytes = message;
    }
    serde_json::from_slice(&bytes).map(|value| (value, bytes.len())).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[derive(Default)]
struct Limited {
    bytes: Vec<u8>,
    overflow: bool,
}
impl Write for Limited {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_MESSAGE - self.bytes.len() {
            self.overflow = true;
            return Err(oversize());
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn send_packet(target: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    target.write_all(&(bytes.len() as u32).to_be_bytes())?;
    target.write_all(bytes)
}

pub fn write(target: impl Write, frame: &impl Serialize) -> io::Result<()> {
    write_encoded(target, &encode(frame)?)
}
pub fn encode(frame: &impl Serialize) -> io::Result<Vec<u8>> {
    // Validate the whole logical message before writing a header. Refusal leaves the next frame aligned.
    let mut buf = Limited::default();
    if let Err(e) = serde_json::to_writer(&mut buf, frame) {
        return Err(if buf.overflow { oversize() } else { e.into() });
    }
    Ok(buf.bytes)
}
pub fn write_encoded(mut target: impl Write, bytes: &[u8]) -> io::Result<()> {
    if bytes.len() <= MAX_FRAME {
        send_packet(&mut target, bytes)?;
    } else {
        let mut rest = std::str::from_utf8(bytes).map_err(io::Error::other)?;
        while !rest.is_empty() {
            let (piece, next) = rest.split_at(rest.floor_char_boundary(CHUNK.min(rest.len())));
            let part = Part { ccm_chunk: piece.into(), more: !next.is_empty() };
            send_packet(&mut target, &serde_json::to_vec(&part)?)?;
            rest = next;
        }
    }
    target.flush()
}

/// Reserve the longest op id. Count the JSON envelope and each attachment without copying their base64 buffers.
pub fn prompt_fits<'a>(
    session: &ccm_domain::SessionId,
    window: String,
    text: &str,
    mode: ccm_domain::backend::chat::SendMode,
    images: impl Iterator<Item = &'a ccm_domain::backend::chat::ImageAttachment>,
) -> bool {
    use ccm_domain::backend::{
        ChatCommand,
        chat::PromptId,
        wire::{ClientFrame, WireCommand},
    };
    struct Count(usize);
    impl Write for Count {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let command = ChatCommand::Send { prompt: PromptId("0".repeat(36)), text: text.into(), images: vec![], mode };
    let frame = ClientFrame::Command {
        op_id: u64::MAX,
        command: Box::new(WireCommand(crate::Command::Chat { session: session.clone(), window, command })),
    };
    let mut count = Count(0);
    if serde_json::to_writer(&mut count, &frame).is_err() {
        return false;
    }
    for (i, image) in images.enumerate() {
        count.0 += usize::from(i > 0);
        if count.0 + image.base64.len() > MAX_FRAME || serde_json::to_writer(&mut count, image).is_err() {
            return false;
        }
    }
    count.0 <= MAX_FRAME
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_boundaries_and_invalid_lengths() {
        let mut pair = Vec::new();
        write(&mut pair, &"é").unwrap_or_else(|e| panic!("{e}"));
        write(&mut pair, &7).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(&pair[..4], &4u32.to_be_bytes());
        let mut input = pair.as_slice();
        assert_eq!(read::<String>(&mut input).ok().as_deref(), Some("é"));
        assert_eq!(read::<u32>(&mut input).ok(), Some(7));
        for bad in [&[0, 0, 0, 0][..], &[255; 4], &[0, 0, 0, 1, 255], &[0, 0, 0, 3, 49]] {
            assert!(read::<String>(bad).is_err());
        }
    }
    #[test]
    fn large_utf8_payload_spans_bounded_packets_and_the_next_message_is_aligned() -> io::Result<()> {
        let text = "界".repeat(MAX_FRAME / 3 + 1);
        let mut stream = Vec::new();
        write(&mut stream, &text)?;
        let mut check = stream.as_slice();
        let mut n = 0;
        while !check.is_empty() {
            let p = packet(&mut check)?;
            assert!(p.len() <= MAX_FRAME);
            n += 1;
        }
        assert!(n > 1);
        write(&mut stream, &7)?;
        let mut input = stream.as_slice();
        assert!(read::<String>(&mut input)? == text);
        assert_eq!(read::<u32>(&mut input)?, 7);
        Ok(())
    }
    #[test]
    fn refused_message_writes_no_partial_packet() -> io::Result<()> {
        let mut stream = Vec::new();
        let text = "x".repeat(MAX_MESSAGE);
        assert!(write(&mut stream, &text).is_err_and(|e| too_large(&e)));
        write(&mut stream, &42)?;
        assert_eq!(read::<u64>(stream.as_slice())?, 42);
        Ok(())
    }
}

#[cfg(test)]
mod documents {
    use super::*;
    use ccm_domain::{
        Event, SessionId,
        backend::{
            ChatEnvelope, ChatEvent, Transcript, TranscriptDelta,
            chat::ChatSnapshot,
            wire::{ServerFrame, WireEvent},
        },
    };

    #[test]
    fn transcripts_deltas_and_snapshots_cross_the_chunk_boundary() -> io::Result<()> {
        let id = SessionId::new("large").map_err(io::Error::other)?;
        let check = |event: Event| -> io::Result<()> {
            let frame = ServerFrame::Event { operation: None, event: Box::new(WireEvent(event)) };
            let mut bytes = Vec::new();
            write(&mut bytes, &frame)?;
            assert!(bytes.len() > MAX_FRAME);
            assert!(read::<ServerFrame>(bytes.as_slice())? == frame, "a chunked document must reassemble before dispatch");
            Ok(())
        };
        let mut transcript = Transcript::fresh(id.clone(), None);
        transcript.latest_prompt = Some("x".repeat(MAX_FRAME));
        check(Event::Transcript { view: 1, transcript })?;
        let delta = TranscriptDelta { latest_prompt: Some("y".repeat(MAX_FRAME)), ..Default::default() };
        check(Event::TranscriptDelta { view: 1, delta })?;
        let stream = vec![ChatEvent::Delta { message_id: "m".into(), index: 1, text: "z".repeat(MAX_FRAME) }];
        let event = ChatEvent::Snapshot { snapshot: Box::new(ChatSnapshot { stream, ..Default::default() }) };
        check(Event::Chat(ChatEnvelope { session: id, host: 2, seq: 11, event }))
    }
}
