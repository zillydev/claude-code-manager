use super::*;
impl ConnectionSupervisor {
    pub(super) fn start(self: &Arc<Self>, initial: Option<Attach>) -> Result<Welcome, ConnectError> {
        let Connection { mut reader, mut writer, close } = self.endpoint.open()?;
        let sent = Instant::now();
        let mut guard = Closing(Some(close.clone()));
        let (ready, deadline) = mpsc::channel::<()>();
        let abort = close.clone();
        thread("ccm-handshake", move || {
            if matches!(deadline.recv_timeout(Duration::from_secs(5)), Err(mpsc::RecvTimeoutError::Timeout)) {
                abort();
            }
        })
        .map_err(|e| e.to_string())?;
        writer
            .write_all(framing::PREFACE)
            .and_then(|_| framing::write(&mut writer, &ClientFrame::Hello(self.hello.clone())))
            .map_err(|e| e.to_string())?;
        let welcome = match framing::read(&mut reader).map_err(|e| e.to_string())? {
            ServerFrame::Welcome(w) if w.protocol == PROTOCOL => w,
            ServerFrame::Error { message, .. } => return Err(ConnectError::incompatible(message)),
            _ => return Err(ConnectError::incompatible("incompatible daemon handshake".into())),
        };
        let now = (self.timing.now)();
        let rtt_ms = u64::try_from(sent.elapsed().as_millis()).unwrap_or(u64::MAX);
        let offset = welcome.server_now_ms.saturating_sub(now).saturating_add((rtt_ms / 2) as i64);
        let old = lock(&self.state).welcome.clone();
        if lock(&self.state).quitting {
            return Err("detached".to_owned().into());
        }
        self.endpoint.verify(&welcome, old.as_ref())?;
        let reconnect = initial.is_none();
        let attach = initial.unwrap_or_else(|| Attach { local_preferences: self.local_preferences, ..Default::default() });
        let attach = Attach { capabilities: desktop_capabilities(), ..attach };
        framing::write(&mut writer, &ClientFrame::Attach(attach)).map_err(|e| e.to_string())?;
        ready.send(()).ok();
        let mut s = lock(&self.state);
        if s.quitting {
            return Err("detached".to_owned().into());
        }
        if let Some(old) = &s.welcome {
            let epoch_changed = old.daemon_epoch != welcome.daemon_epoch;
            s.events.push((None, Event::Reattached { epoch_changed }));
        }
        let replay = if reconnect { s.replay.commands(&welcome.capabilities, self.skew(offset)) } else { Vec::new() };
        let (tx, rx) = mpsc::sync_channel(256);
        s.documents = Default::default();
        s.generation += 1;
        let generation = s.generation;
        s.welcome = Some(welcome.clone());
        guard.0.take();
        s.link = Some(Link { tx, close });
        let write = self.clone();
        let writing = thread("ccm-ui-write", move || {
            let replay = replay.into_iter().map(|cmd| ClientFrame::Command { op_id: write.id(), command: Box::new(WireCommand(cmd)) });
            // A successful round trip resets the retry delay.
            for frame in replay.chain(reconnect.then_some(ClientFrame::Ping(0))).chain(rx) {
                if let Err(e) = framing::write(&mut writer, &frame) {
                    if framing::too_large(&e) {
                        let op_id = match frame {
                            ClientFrame::Command { op_id, .. } | ClientFrame::StopSessions { op_id, .. } => Some(op_id),
                            _ => None,
                        };
                        write.receive(generation, ServerFrame::Error { op_id, message: e.to_string() });
                        continue;
                    }
                    write.lost(generation, e.to_string());
                    break;
                }
                if matches!(frame, ClientFrame::Detach) {
                    break;
                }
                // A full channel defers image reads until the writer makes space.
                let mut state = lock(&write.state);
                if state.generation != generation || state.link.is_none() {
                    break;
                }
                state.dispatch_reads();
            }
        });
        let read = self.clone();
        let started = writing.and_then(|()| {
            thread("ccm-ui-read", move || {
                loop {
                    let frame = match framing::read(&mut reader) {
                        Ok(frame) => frame,
                        Err(e) if framing::too_large(&e) => ServerFrame::Error { op_id: None, message: e.to_string() },
                        Err(e) => return read.lost(generation, e.to_string()),
                    };
                    if !read.receive(generation, frame) {
                        return read.lost(generation, "daemon stream ended".into());
                    }
                }
            })
        });
        if let Err(e) = started {
            if let Some(link) = s.link.take() {
                (link.close)();
            }
            return Err(e.to_string().into());
        }
        s.dispatch_reads();
        s.since = None;
        s.clock_offset_ms = offset;
        let snapshot = MachineSnapshot {
            id: Some(self.endpoint.id(&welcome)),
            label: self.endpoint.label().into(),
            last_seen_ms: Some(now),
            home: Some(welcome.home.clone()),
            status: MachineStatus::Connected {
                rtt_ms,
                build_id: welcome.build_id.clone(),
                os: welcome.os.clone(),
                home: welcome.home.clone(),
                clock_offset_ms: offset,
                capabilities: welcome.capabilities.clone(),
            },
        };
        s.publish(snapshot);
        let wakers = s.wakers.clone();
        drop(s);
        notify(wakers);
        Ok(welcome)
    }
}

struct Closing(Option<Waker>);
impl Drop for Closing {
    fn drop(&mut self) {
        if let Some(close) = self.0.take() {
            close();
        }
    }
}

pub(super) enum Endpoint {
    Local(Arc<dyn Transport>),
    Remote { config: MachineConfig, connector: Arc<dyn TransportConnector>, local: std::sync::Weak<DaemonBackend> },
}
impl Endpoint {
    fn open(&self) -> Result<Connection, ConnectError> {
        match self {
            Self::Local(t) => t.open().map_err(|e| e.to_string().into()),
            Self::Remote { config, connector, .. } => connector.connect(config),
        }
    }
    pub(super) fn label(&self) -> &str {
        match self {
            Self::Local(_) => "This Mac",
            Self::Remote { config, .. } => &config.label,
        }
    }
    fn id(&self, w: &Welcome) -> MachineId {
        match self {
            Self::Local(_) => MachineId::Local,
            Self::Remote { .. } => MachineId::Remote(w.machine_id.clone()),
        }
    }
    pub(super) fn verify(&self, w: &Welcome, old: Option<&Welcome>) -> Result<(), ConnectError> {
        for required in [PROJECTS, TODOS] {
            if matches!(self, Self::Local(_)) && !w.capabilities.iter().any(|c| c == required) {
                return Err(ConnectError::incompatible(format!("Local daemon lacks {required}. Restart with the matching CCM build.")));
            }
        }
        let mismatch = || ConnectError {
            kind: MachineErrorKind::IdentityMismatch,
            message: format!("{} has a different machine identity", self.label()),
        };
        if old.is_some_and(|o| o.machine_id != w.machine_id) {
            return Err(mismatch());
        }
        if let Self::Remote { config, local, .. } = self {
            if uuid::Uuid::parse_str(&w.machine_id).is_err() || config.id.as_ref().is_some_and(|id| id != &w.machine_id) {
                return Err(mismatch());
            }
            let local = local.upgrade().ok_or_else(|| "local connection closed".to_owned())?;
            if local.welcome().machine_id == w.machine_id {
                return Err(mismatch());
            }
            if config.id.is_none() && old.is_none() {
                let cmd = Command::PinMachine { target: config.ssh_target.clone(), id: w.machine_id.clone() };
                let committed =
                    local.request(|op_id| ClientFrame::Command { op_id, command: Box::new(WireCommand(cmd)) }, Duration::from_secs(3));
                let settings = crate::persist::ConfigStore::new(local.paths.config_dir.join("config.json")).peek();
                if let Some(message) = settings.pin_conflict(&config.ssh_target, &w.machine_id) {
                    return Err(ConnectError { kind: MachineErrorKind::IdentityMismatch, message });
                }
                let pinned = settings.machines.iter().find(|m| m.ssh_target == config.ssh_target).and_then(|m| m.id.as_ref());
                match pinned {
                    Some(id) if id == &w.machine_id => {}
                    Some(_) => return Err(mismatch()),
                    None => return Err(committed.err().unwrap_or_else(|| "machine identity could not be saved".to_owned()).into()),
                }
            }
        }
        Ok(())
    }
}
