//! One bidirectional byte stream per attachment. Dropping a generation never replays commands.
pub mod framing;
pub mod local;
pub mod ssh;
pub mod ssh_config;
pub use crate::multi::DaemonBackend;
pub use ssh::SshBridgeTransport;

use crate::Waker;
use std::io::{Read, Write};

use std::path::PathBuf;

pub trait Transport: Send + Sync {
    fn open(&self) -> std::io::Result<Connection>;
}

pub struct Connection {
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub close: Waker,
}

#[derive(Clone)]
pub struct LocalSocketTransport(pub PathBuf);

impl Transport for LocalSocketTransport {
    fn open(&self) -> std::io::Result<Connection> {
        let socket = local::connect_socket(&self.0)?;
        let reader = Box::new(socket.try_clone()?);
        let writer = Box::new(socket.try_clone()?);
        Ok(Connection {
            reader,
            writer,
            close: std::sync::Arc::new(move || {
                socket.shutdown(std::net::Shutdown::Both).ok();
            }),
        })
    }
}
