use crate::util::{lock, thread};
use std::{
    fs::File,
    io::{self, Read, Write},
    sync::{Arc, Mutex},
};
const LIMIT: usize = 10 * 1024 * 1024;
const TRUNCATED: &[u8] = b"\n[log truncated at 10 MiB]\n";

pub(super) struct Log {
    file: File,
    left: usize,
}
impl Log {
    pub fn new(file: File) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self { file, left: LIMIT - TRUNCATED.len() }))
    }
    fn write(&mut self, stream: &str, line: &[u8]) -> io::Result<()> {
        if self.left == 0 {
            return Ok(());
        }
        let stamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let prefix = format!("{stamp} {stream} ");
        for bytes in [prefix.as_bytes(), line, b"\n"] {
            let n = self.left.min(bytes.len());
            self.file.write_all(&bytes[..n])?;
            self.left -= n;
            if self.left == 0 {
                self.file.write_all(TRUNCATED)?;
                break;
            }
        }
        Ok(())
    }
    pub fn drain(
        log: Arc<Mutex<Self>>,
        stream: &'static str,
        mut pipe: impl Read + Send + 'static,
        done: std::sync::mpsc::Sender<()>,
    ) -> io::Result<()> {
        thread("ccm-script-log", move || {
            let mut buf = [0u8; 65536];
            let mut line = Vec::new();
            loop {
                let n = match pipe.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                if lock(&log).left == 0 {
                    continue;
                }
                for part in buf[..n].split_inclusive(|&b| b == b'\n') {
                    line.extend_from_slice(part.strip_suffix(b"\n").unwrap_or(part));
                    if part.ends_with(b"\n") || line.len() >= LIMIT {
                        lock(&log).write(stream, &line).ok();
                        line.clear();
                    }
                }
            }
            if !line.is_empty() {
                lock(&log).write(stream, &line).ok();
            }
            done.send(()).ok();
        })?;
        Ok(())
    }
}
