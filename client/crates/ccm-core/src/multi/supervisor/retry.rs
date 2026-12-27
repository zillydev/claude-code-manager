use super::*;

impl State {
    pub(super) fn publish(&mut self, snapshot: MachineSnapshot) {
        self.snapshot = Some(snapshot.clone());
        if let Some((_, Event::Machine(last))) = self.events.last_mut()
            && !matches!(last.status, MachineStatus::Connected { .. })
            && !matches!(snapshot.status, MachineStatus::Connected { .. })
        {
            *last = snapshot;
        } else {
            self.events.push((None, Event::Machine(snapshot)));
        }
    }
    pub(super) fn offline(&mut self, reason: String) {
        if let Some(mut snapshot) = self.snapshot.clone() {
            snapshot.status = MachineStatus::Offline { last_seen_ms: snapshot.last_seen_ms, reason };
            self.publish(snapshot);
        }
    }
}

impl ConnectionSupervisor {
    /// What a measured `server_now - local_now` stands for here: This Mac's daemon shares its clock.
    pub(super) fn skew(&self, measured_ms: i64) -> i64 {
        match self.endpoint {
            Endpoint::Local(_) => 0,
            Endpoint::Remote { .. } => clock::skew(measured_ms),
        }
    }

    pub(super) fn retry(self: Arc<Self>, mut first: bool) {
        loop {
            let mut s = lock(&self.state);
            if !first {
                s.retries = s.retries.saturating_add(1);
                let deadline = Instant::now() + (self.timing.delay)(s.retries);
                while !s.quitting && !s.immediate && Instant::now() < deadline {
                    s = wait(&self.changed, s, deadline.saturating_duration_since(Instant::now()));
                }
            }
            if s.quitting || s.link.is_some() {
                return;
            }
            s.immediate = false;
            if !first && let Some(mut snapshot) = s.snapshot.clone() {
                let since_ms = *s.since.get_or_insert_with(|| (self.timing.now)());
                snapshot.status = MachineStatus::Reconnecting { since_ms, attempt: s.retries };
                s.publish(snapshot);
            }
            let wakers = s.wakers.clone();
            drop(s);
            notify(wakers);
            first = false;
            match self.start(None) {
                Ok(_) => return,
                Err(err) => {
                    let mut s = lock(&self.state);
                    if s.quitting {
                        return;
                    }
                    s.refused = matches!(err.kind, MachineErrorKind::IdentityMismatch | MachineErrorKind::Incompatible);
                    if s.refused {
                        for _ in 0..s.replay.give_up_asks() {
                            s.failed("new session", err.message.clone());
                        }
                    }
                    if err.kind == MachineErrorKind::Unreachable {
                        s.offline(err.message);
                    } else if let Some(mut snapshot) = s.snapshot.clone() {
                        snapshot.status = MachineStatus::Error { kind: err.kind, message: err.message };
                        s.publish(snapshot);
                    }
                    let (wakers, refused) = (s.wakers.clone(), s.refused);
                    drop(s);
                    notify(wakers);
                    if refused {
                        return;
                    }
                }
            }
        }
    }
}

impl DaemonBackend {
    pub(in crate::multi) fn remote(
        local: &Arc<Self>,
        config: MachineConfig,
        connector: Arc<dyn TransportConnector>,
        timing: Timing,
        snapshot: MachineSnapshot,
    ) -> Result<Self, String> {
        let mut state = State::default();
        state.publish(snapshot);
        let shared = Arc::new(ConnectionSupervisor {
            endpoint: Endpoint::Remote { config, connector, local: Arc::downgrade(local) },
            timing,
            hello: local.shared.hello.clone(),
            local_preferences: false,
            next: AtomicU64::new(1),
            state: Mutex::new(state),
            changed: Condvar::new(),
        });
        let start = shared.clone();
        thread("ccm-connect", move || start.retry(true)).map_err(|e| e.to_string())?;
        Ok(Self { paths: local.paths.clone(), shared })
    }
    pub fn snapshot(&self) -> MachineSnapshot {
        lock(&self.shared.state).snapshot.clone().unwrap_or_else(|| unreachable!("connection starts with a machine snapshot"))
    }
    pub(in crate::multi) fn generation(&self) -> Option<u64> {
        let s = lock(&self.shared.state);
        s.link.as_ref().map(|_| s.generation)
    }
    pub(in crate::multi) fn clock_offset_ms(&self) -> i64 {
        self.shared.skew(lock(&self.shared.state).clock_offset_ms)
    }
    /// Restarts a retrying remote's offline grace from the wake, then probes the link the sleep left suspect.
    pub(in crate::multi) fn woke(self: &Arc<Self>, now_ms: i64) {
        let mut s = lock(&self.shared.state);
        let retrying = |status: &MachineStatus| match status {
            MachineStatus::Offline { .. } | MachineStatus::Reconnecting { .. } => true,
            MachineStatus::Error { kind, .. } => !matches!(kind, MachineErrorKind::IdentityMismatch | MachineErrorKind::Incompatible),
            MachineStatus::Connecting | MachineStatus::Connected { .. } => false,
        };
        if matches!(self.shared.endpoint, Endpoint::Remote { .. })
            && !s.quitting
            && s.link.is_none()
            && let Some(mut snapshot) = s.snapshot.clone().filter(|m| retrying(&m.status))
        {
            s.since = Some(now_ms);
            snapshot.status = MachineStatus::Reconnecting { since_ms: now_ms, attempt: s.retries };
            s.publish(snapshot);
            let wakers = s.wakers.clone();
            drop(s);
            notify(wakers);
        } else {
            drop(s);
        }
        self.probe_now();
    }
    pub fn probe_now(self: &Arc<Self>) {
        let mut s = lock(&self.shared.state);
        if s.quitting || s.probing {
            return;
        }
        if s.link.is_none() {
            s.immediate = true;
            self.shared.changed.notify_all();
            return;
        }
        s.probing = true;
        drop(s);
        let daemon = self.clone();
        if thread("ccm-probe", move || {
            daemon.request(ClientFrame::Ping, daemon.shared.timing.probe_timeout).ok();
            lock(&daemon.shared.state).probing = false;
        })
        .is_err()
        {
            lock(&self.shared.state).probing = false;
        }
    }
}
