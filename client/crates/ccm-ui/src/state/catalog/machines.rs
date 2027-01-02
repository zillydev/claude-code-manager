//! Every machine's own documents, as its daemon reported them, and the merged views every window reads: rows newest
//! first, This Mac's copy winning an id two machines list, and tags merged by name with This Mac's colour first.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ccm_core::Command;
use ccm_domain::backend::chat::ChatInfo;
use ccm_domain::backend::meta::TagDef;
use ccm_domain::backend::wire::{ARCHIVE, AUTOMATIONS, CLAIM_HOSTS, DRAFT_ATTACHMENTS, FORK_TAGS, OPENCODE, PROMPT_STASH, USAGE};
use ccm_domain::backend::{ComposerDoc, MetaDoc, SessionActivity};
use ccm_domain::machines::host::Floors;
use ccm_domain::{MachineErrorKind, MachineId, MachineSnapshot, MachineStatus, Provider, SessionId, SessionRow};

use super::Data;

/// What `This Mac` is called wherever a machine is named.
pub const THIS_MAC: &str = "This Mac";
/// A dropped connection reads as connected this long, so a blip never shows.
pub const QUIET_MS: i64 = 3_000;
/// After this long without a connection a remote reads as offline.
pub const GRACE_MS: i64 = 20_000;

/// One machine's documents and the writes it has not answered.
#[derive(Clone, Debug, Default)]
pub struct Docs {
    pub rows: Arc<Vec<SessionRow>>,
    pub activity: Arc<Vec<SessionActivity>>,
    pub meta: Arc<MetaDoc>,
    pub(super) meta_rev: Option<u64>,
    pub(super) meta_pending: usize,
    pub composer: Arc<ComposerDoc>,
    pub(super) composer_pending: usize,
    pub infos: Arc<BTreeMap<Provider, ChatInfo>>,
    pub programs: BTreeMap<Provider, Result<String, String>>,
    pub tools: Arc<Vec<(String, u64)>>,
    pub warnings: Arc<Vec<String>>,
    pub(super) floors: Floors,
    /// Its first list arrived (live or from the offline cache).
    pub listed: bool,
    /// Document writes made while it was unreachable, sent once it reconnects.
    pub(super) outbox: Vec<Command>,
    /// Its drafts hold images its daemon cannot store, which this app alone has.
    pub(super) unkept_images: bool,
    /// Drafts, picks and stash blobs sent and not yet answered, oldest first: a dropped connection hands them back to
    /// `outbox`.
    pub(super) inflight: Vec<Command>,
    /// Connected again, and that kind's stored document not yet in.
    pub(super) resync_meta: bool,
    pub(super) resync_composer: bool,
}

/// A machine as the connection supervisor last described it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Machine {
    /// `None` until a configured machine first answers and pins its identity.
    pub id: Option<MachineId>,
    pub label: String,
    pub status: MachineStatus,
    pub home: Option<String>,
    /// When this app last saw it lose (or never have) its connection, reset on wake.
    pub down_since: Option<i64>,
    /// When its daemon last said anything, on this Mac's clock.
    pub last_seen_ms: Option<i64>,
    /// What its daemon offered when it last connected, kept while it is away; `None` until it first connects.
    pub capabilities: Option<Vec<String>>,
    /// Why it last failed to connect or lost its connection, kept through the retries until it connects.
    pub why: Option<String>,
}

/// How a machine reads at a moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Up,
    /// Its connection dropped more than `QUIET_MS` ago.
    Reconnecting,
    Offline,
}

impl Machine {
    pub fn link(&self, now_ms: i64) -> Link {
        let down = match &self.status {
            MachineStatus::Connected { .. } => return Link::Up,
            MachineStatus::Error { kind, .. } if *kind != MachineErrorKind::Unreachable => return Link::Offline,
            _ => now_ms - self.down_since.unwrap_or(now_ms),
        };
        if down < QUIET_MS {
            Link::Up
        } else if down < GRACE_MS {
            Link::Reconnecting
        } else {
            Link::Offline
        }
    }

    /// When `link` next changes on its own, if it does.
    pub fn next_change(&self, now_ms: i64) -> Option<i64> {
        let since = self.down_since.filter(|_| !matches!(self.status, MachineStatus::Connected { .. } | MachineStatus::Error { .. }))?;
        [since + QUIET_MS, since + GRACE_MS].into_iter().find(|at| *at > now_ms)
    }

    pub fn rtt_ms(&self) -> Option<u64> {
        match self.status {
            MachineStatus::Connected { rtt_ms, .. } => Some(rtt_ms),
            _ => None,
        }
    }
}

impl Docs {
    /// Its stored names, tags and kept workers arrived.
    pub fn meta_read(&self) -> bool {
        self.meta_rev.is_some()
    }

    /// The oldest composer write was answered: it leaves `inflight` with the stash blob writes sent ahead of it.
    pub(super) fn composer_answered(&mut self) {
        let through = self.inflight.iter().position(|c| matches!(c, Command::Composer(_))).map_or(0, |at| at + 1);
        self.inflight.drain(..through);
    }
}

impl Data {
    /// `machine`'s documents, made on first use.
    pub(super) fn docs_mut(&mut self, machine: &MachineId) -> &mut Docs {
        self.docs.entry(machine.clone()).or_default()
    }

    /// This Mac's stored meta's rev, once loaded.
    pub fn meta_rev(&self) -> Option<u64> {
        self.docs.get(&MachineId::Local)?.meta_rev
    }

    pub fn docs_of(&self, machine: &MachineId) -> Option<&Docs> {
        self.docs.get(machine)
    }

    /// This Mac, then the remotes in the order they were configured.
    pub fn order(&self) -> Vec<MachineId> {
        let mut order = vec![MachineId::Local];
        order.extend(self.machines.iter().filter_map(|m| m.id.clone()).filter(|id| *id != MachineId::Local));
        order.extend(self.docs.keys().filter(|id| !order.contains(id)).cloned().collect::<Vec<_>>());
        order
    }

    /// The configured remotes, connected or not.
    pub fn remotes(&self) -> impl Iterator<Item = &Machine> {
        self.machines.iter().filter(|m| m.id.as_ref() != Some(&MachineId::Local))
    }

    pub fn has_remotes(&self) -> bool {
        self.remotes().next().is_some()
    }

    pub fn machine(&self, id: &MachineId) -> Option<&Machine> {
        self.machines.iter().find(|m| m.id.as_ref() == Some(id))
    }

    /// The name a machine goes by; `This Mac` for the local one.
    pub fn label_of(&self, id: &MachineId) -> String {
        match id {
            MachineId::Local => THIS_MAC.to_owned(),
            MachineId::Remote(uuid) => self.machine(id).map_or_else(|| uuid.clone(), |m| m.label.clone()),
        }
    }

    /// Whether `id`'s daemon offers `capability`, as it last said on connecting. Before then a remote's is unknown
    /// (`None`) and This Mac's is taken as yes, since an in-process backend never says.
    fn offers(&self, id: &MachineId, capability: &str) -> Option<bool> {
        match self.machine(id).and_then(|m| m.capabilities.as_ref()) {
            Some(capabilities) => Some(capabilities.iter().any(|c| c == capability)),
            None => (*id == MachineId::Local).then_some(true),
        }
    }

    /// Whether `id`'s daemon stores stashed prompts.
    pub fn takes_stashes(&self, id: &MachineId) -> Option<bool> {
        self.offers(id, PROMPT_STASH)
    }

    /// Whether `id`'s daemon stores the images of drafts.
    pub fn keeps_draft_images(&self, id: &MachineId) -> Option<bool> {
        self.offers(id, DRAFT_ATTACHMENTS)
    }

    /// Whether `id`'s daemon gives a fork its source's tags.
    pub fn tags_forks(&self, id: &MachineId) -> Option<bool> {
        self.offers(id, FORK_TAGS)
    }

    /// Whether `id`'s daemon archives sessions.
    pub fn archives(&self, id: &MachineId) -> Option<bool> {
        self.offers(id, ARCHIVE)
    }

    /// Whether This Mac's daemon fetches account limits.
    pub fn takes_usage(&self) -> bool {
        self.offers(&MachineId::Local, USAGE) == Some(true)
    }

    /// Whether automations can be worked here, which takes This Mac's daemon.
    pub fn works_automations(&self) -> bool {
        self.offers(&MachineId::Local, AUTOMATIONS) == Some(true)
    }

    /// Whether `id`'s daemon decodes `Command::ClaimHosts` to re-home live hosts to restored windows.
    pub fn claims_hosts(&self, id: &MachineId) -> Option<bool> {
        self.offers(id, CLAIM_HOSTS)
    }

    /// Whether `id`'s daemon starts sessions of `provider`: OpenCode's only where it offers that.
    pub fn runs(&self, id: &MachineId, provider: Provider) -> bool {
        provider != Provider::OpenCode || self.offers(id, OPENCODE) == Some(true)
    }

    /// The providers whose account limits This Mac's daemon fetches.
    pub fn metered(&self) -> Vec<Provider> {
        Provider::ALL.into_iter().filter(|p| self.takes_usage() && self.runs(&MachineId::Local, *p)).collect()
    }

    /// `id` answers this moment, so an action (a send, an answer, a start, a delete) may go to it; unlike `link_of`, no
    /// grace hides a dropped connection.
    pub fn connected(&self, id: &MachineId) -> bool {
        *id == MachineId::Local || self.machine(id).is_some_and(|m| m.rtt_ms().is_some())
    }

    /// How `id` reads at `now_ms`; This Mac is always up.
    pub fn link_of(&self, id: &MachineId, now_ms: i64) -> Link {
        match id {
            MachineId::Local => Link::Up,
            remote => self.machine(remote).map_or(Link::Up, |m| m.link(now_ms)),
        }
    }

    /// The machine whose daemon owns `session`: the one that lists it, else the one that minted it.
    pub fn machine_of(&self, session: &SessionId) -> MachineId {
        self.owners.get(session).or_else(|| self.born.get(session)).cloned().unwrap_or_default()
    }

    /// Whether the list shows `session` as another machine's, so what `machine` says under that id is about a hidden copy.
    pub(super) fn elsewhere(&self, machine: &MachineId, session: &SessionId) -> bool {
        self.owners.get(session).is_some_and(|owner| owner != machine)
    }

    /// Records where `key`'s session lives when no list holds it yet; true when that changed anything.
    pub(in crate::state) fn locate(&mut self, key: &ccm_domain::SessionKey) -> bool {
        if self.owners.contains_key(&key.id) || self.born.get(&key.id) == Some(&key.machine) {
            return false;
        }
        self.born.insert(key.id.clone(), key.machine.clone());
        true
    }

    /// `machine`'s home folder, which `~` means there.
    pub fn home_of(&self, machine: &MachineId) -> Option<&str> {
        match machine {
            MachineId::Local => self.local_home.as_deref(),
            remote => self.machine(remote)?.home.as_deref(),
        }
    }

    /// A machine's connection moved: what it listed before may be stale, so its folders are asked again.
    pub(super) fn forget_listings(&mut self, machine: &MachineId) {
        if self.listings.keys().any(|(m, _)| m == machine) {
            Arc::make_mut(&mut self.listings).retain(|(m, _), _| m != machine);
            self.versions.listings += 1;
        }
    }

    /// Every machine's home and every remote's name, for showing and reading folders.
    pub fn places(&self) -> crate::list::projects::Places {
        let homes = self.order().into_iter().filter_map(|id| Some((id.clone(), self.home_of(&id)?.to_owned()))).collect();
        let labels = self.remotes().filter_map(|m| Some((m.id.clone()?, m.label.clone()))).collect();
        crate::list::projects::Places { homes, labels }
    }

    /// The `ssh` destination `machine` is configured with.
    pub fn ssh_target(&self, machine: &MachineId) -> Option<&str> {
        let label = &self.machine(machine)?.label;
        let machines = &self.settings.as_ref()?.device.machines;
        machines.iter().find(|m| m.label == *label).map(|m| m.ssh_target.as_str())
    }

    /// What `provider`'s CLI offers on `machine`.
    pub fn info_on(&self, machine: &MachineId, provider: Provider) -> Option<&ChatInfo> {
        self.docs.get(machine)?.infos.get(&provider)
    }

    /// Takes a supervisor's snapshot: an unpinned machine is matched by its label until it pins.
    pub(super) fn machine_changed(&mut self, snapshot: MachineSnapshot) {
        let now = self.now_ms;
        let machines = Arc::make_mut(&mut self.machines);
        let at = machines.iter().position(|m| (m.id.is_some() && m.id == snapshot.id) || (m.id.is_none() && m.label == snapshot.label));
        let was = at.and_then(|at| machines.get(at)).cloned();
        let down_since = match &snapshot.status {
            MachineStatus::Connected { .. } => None,
            MachineStatus::Reconnecting { since_ms, .. } => Some(was.as_ref().and_then(|m| m.down_since).unwrap_or(now).max(*since_ms)),
            _ => Some(was.as_ref().and_then(|m| m.down_since).unwrap_or(now)),
        };
        let home = snapshot.home.or_else(|| was.as_ref().and_then(|m| m.home.clone()));
        let last_seen_ms = snapshot.last_seen_ms.or_else(|| was.as_ref().and_then(|m| m.last_seen_ms));
        let why = match &snapshot.status {
            MachineStatus::Connected { .. } => None,
            MachineStatus::Offline { reason: why, .. } | MachineStatus::Error { message: why, .. } => failure_line(why),
            MachineStatus::Connecting | MachineStatus::Reconnecting { .. } => was.as_ref().and_then(|m| m.why.clone()),
        };
        let capabilities = match &snapshot.status {
            MachineStatus::Connected { capabilities, .. } => Some(capabilities.clone()),
            _ => was.and_then(|m| m.capabilities),
        };
        let (id, label, status) = (snapshot.id, snapshot.label, snapshot.status);
        let machine = Machine { id, label, status, home, down_since, last_seen_ms, capabilities, why };
        match at {
            Some(at) => machines[at] = machine,
            None => machines.push(machine),
        }
        self.versions.machines += 1;
    }

    /// The merged activity after a machine's hosts changed, without those of copies no list shows; This Mac alone shares
    /// its own.
    pub(super) fn merge_activity(&mut self) {
        self.activity = match self.local_only() {
            Some(local) => Arc::clone(&local.activity),
            None => {
                let order = self.order();
                let parts = order.iter().filter_map(|id| Some((id, self.docs.get(id)?)));
                let shown = parts.flat_map(|(id, d)| d.activity.iter().filter(|a| !self.elsewhere(id, &a.session)));
                Arc::new(shown.cloned().collect())
            }
        };
    }

    /// This Mac's documents when no other machine has any, which the merged views then share as they are.
    fn local_only(&self) -> Option<&Docs> {
        self.docs.keys().all(|id| *id == MachineId::Local).then(|| self.docs.get(&MachineId::Local)).flatten()
    }

    /// The merged rows, activity, tools and warnings after a machine's part changed.
    pub(super) fn merge_lists(&mut self) {
        if let Some(local) = self.local_only() {
            let (rows, activity, tools, warnings) =
                (Arc::clone(&local.rows), Arc::clone(&local.activity), Arc::clone(&local.tools), Arc::clone(&local.warnings));
            (self.infos, self.programs) = (Arc::clone(&local.infos), local.programs.clone());
            (self.rows, self.activity, self.tools, self.warnings) = (rows, activity, tools, warnings);
            self.owners = Arc::default();
            return;
        }
        let order = self.order();
        let parts: Vec<(&MachineId, &Docs)> = order.iter().filter_map(|id| Some((id, self.docs.get(id)?))).collect();
        let mut owners = BTreeMap::new();
        let mut rows = Vec::new();
        for (id, docs) in &parts {
            for row in docs.rows.iter() {
                if !owners.contains_key(&row.id) {
                    owners.insert(row.id.clone(), (*id).clone());
                    rows.push(SessionRow { machine: (*id).clone(), ..row.clone() });
                }
            }
        }
        for (id, docs) in &parts {
            // Its parent is its own machine's copy, which another machine's hides: the shown one never spawned it.
            let hidden: BTreeSet<&SessionId> = docs.rows.iter().map(|r| &r.id).filter(|r| owners.get(*r) != Some(*id)).collect();
            if !hidden.is_empty() {
                for row in rows.iter_mut().filter(|r| r.machine == **id) {
                    row.spawned_by.take_if(|parent| hidden.contains(parent));
                }
            }
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.mtime_ms));
        let mut tools: BTreeMap<String, u64> = BTreeMap::new();
        for (name, n) in parts.iter().flat_map(|(_, d)| d.tools.iter()) {
            *tools.entry(name.clone()).or_default() += n;
        }
        let mut tools: Vec<(String, u64)> = tools.into_iter().collect();
        tools.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let warnings = parts
            .iter()
            .flat_map(|(id, d)| {
                let label = (**id != MachineId::Local).then(|| self.label_of(id));
                d.warnings.iter().map(move |w| label.as_ref().map_or_else(|| w.clone(), |l| format!("{l}: {w}")))
            })
            .collect();
        if let Some(local) = self.docs.get(&MachineId::Local) {
            self.infos = Arc::clone(&local.infos);
            self.programs = local.programs.clone();
        }
        self.owners = Arc::new(owners);
        self.rows = Arc::new(rows);
        self.tools = Arc::new(tools);
        self.warnings = Arc::new(warnings);
        self.merge_activity();
    }

    /// The merged meta and drafts after a machine's document changed.
    pub(super) fn merge_docs(&mut self) {
        if let Some(local) = self.local_only() {
            (self.meta, self.composer) = (Arc::clone(&local.meta), Arc::clone(&local.composer));
            return;
        }
        let order = self.order();
        let docs: Vec<&Docs> = order.iter().filter_map(|id| self.docs.get(id)).collect();
        let mut meta = merge_meta(docs.iter().map(|d| &*d.meta));
        // Its own machine takes a listed session's edits, so another's entry neither hides nor stands in for its own.
        for (id, machine) in self.owners.iter() {
            match self.docs.get(machine).and_then(|d| d.meta.sessions.get(id.as_str())) {
                Some(own) => meta.sessions.insert(id.to_string(), own.clone()),
                None => meta.sessions.remove(id.as_str()),
            };
        }
        self.meta = Arc::new(meta);
        let mut composer = merge_composer(docs.iter().map(|d| &*d.composer));
        // Workspaces are made on This Mac alone, and a remote's own desktop keeps its start screens under the same keys.
        composer.creations = self.docs.get(&MachineId::Local).map(|d| d.composer.creations.clone()).unwrap_or_default();
        self.composer = Arc::new(composer);
    }
}

/// The line of a connection failure to show: `ssh` prints its warnings and banners first and the refusal last.
fn failure_line(why: &str) -> Option<String> {
    const MAX: usize = 200;
    let line = why.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    Some(line.char_indices().nth(MAX).map_or_else(|| line.to_owned(), |(end, _)| format!("{}…", &line[..end])))
}

/// Every machine's meta in order: a session's entry from the first that holds it, and each tag once by name
/// (case-insensitively) in the first machine's colour.
fn merge_meta<'a>(docs: impl Iterator<Item = &'a MetaDoc>) -> MetaDoc {
    let mut merged = MetaDoc::default();
    for doc in docs {
        for (id, meta) in &doc.sessions {
            merged.sessions.entry(id.clone()).or_insert_with(|| meta.clone());
        }
        for tag in &doc.tags {
            if !merged.tags.iter().any(|t: &TagDef| t.name.eq_ignore_ascii_case(&tag.name)) {
                merged.tags.push(tag.clone());
            }
        }
    }
    merged
}

fn merge_composer<'a>(docs: impl Iterator<Item = &'a ComposerDoc>) -> ComposerDoc {
    let mut merged = ComposerDoc::default();
    for doc in docs {
        for (key, draft) in &doc.drafts {
            merged.drafts.entry(key.clone()).or_insert_with(|| draft.clone());
        }
        for (key, pick) in &doc.picks {
            merged.picks.entry(key.clone()).or_insert_with(|| pick.clone());
        }
        for (key, stashes) in &doc.stashes {
            merged.stashes.entry(key.clone()).or_insert_with(|| stashes.clone());
        }
    }
    merged
}

/// The tags `tags` names that `doc` lacks by name, each with the colour every window shows it in.
pub fn unregistered(doc: &MetaDoc, shown: &MetaDoc, tags: &[String]) -> Vec<TagDef> {
    let lacks = |name: &str| !doc.tags.iter().any(|t| t.name.eq_ignore_ascii_case(name));
    let mut seen = BTreeSet::new();
    tags.iter()
        .filter(|name| lacks(name) && seen.insert(name.to_lowercase()))
        .filter_map(|name| shown.tags.iter().find(|t| t.name.eq_ignore_ascii_case(name)).cloned())
        .collect()
}

#[cfg(test)]
mod tests;
