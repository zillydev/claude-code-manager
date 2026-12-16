use ccm_core::Command;
use ccm_domain::backend::composer::{ComposerCommand, session_key};
use ccm_domain::backend::meta::TagDef;
use ccm_domain::backend::wire::WireEvent;
use ccm_domain::backend::{ComposerDoc, MetaCommand, MetaDoc};
use ccm_domain::{Event, MachineErrorKind, MachineId, MachineSnapshot, MachineStatus};

use super::super::Data;
use super::super::tests::{row, sid};
use super::{GRACE_MS, Link, QUIET_MS};

fn omarchy() -> MachineId {
    MachineId::Remote("8f0c6b8e-0000-4000-8000-000000000001".into())
}

fn on(machine: &MachineId, event: Event) -> Event {
    Event::MachineEvent { machine: machine.clone(), operation: None, payload: Box::new(WireEvent(event)) }
}

fn status(data: &mut Data, status: MachineStatus) {
    let snapshot =
        MachineSnapshot { id: Some(omarchy()), label: "omarchy".into(), status, home: Some("/home/z".into()), last_seen_ms: None };
    data.absorb(Event::Machine(snapshot));
}

fn connected() -> MachineStatus {
    MachineStatus::Connected { rtt_ms: 24, build_id: "b".into(), home: "/home/z".into(), os: "linux".into(), clock_offset_ms: 0 }
}

#[test]
fn remote_rows_merge_newest_first_and_route_to_their_machine() {
    let mut data = Data::default();
    data.absorb(Event::Sessions(vec![ccm_domain::SessionRow { mtime_ms: 10, ..row("mac") }]));
    data.absorb(on(&omarchy(), Event::Sessions(vec![ccm_domain::SessionRow { mtime_ms: 20, ..row("linux") }, row("mac")])));
    let ids: Vec<&str> = data.rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["linux", "mac"], "newest first, This Mac's copy winning a shared id");
    assert_eq!(data.machine_of(&sid("linux")), omarchy());
    assert_eq!(data.rows[0].machine, omarchy());
    assert_eq!(data.machine_of(&sid("mac")), MachineId::Local);
}

#[test]
fn a_draft_typed_while_offline_is_kept_and_sent_once_the_machine_reconnects() {
    let mut data = Data::default();
    status(&mut data, MachineStatus::Offline { last_seen_ms: None, reason: "gone".into() });
    data.absorb(on(&omarchy(), Event::Sessions(vec![row("linux")])));
    let key = session_key(&sid("linux"));
    data.compose(ComposerCommand::SetDraft { key: key.clone(), text: "re-run the build".into() });
    assert!(data.take_writes().is_empty(), "nothing goes to an unreachable machine");
    assert_eq!(data.composer.draft(&key), "re-run the build");
    // The reconnect's authoritative document lacks the draft; the held write stays on top of it.
    status(&mut data, connected());
    data.absorb(on(&omarchy(), Event::Composer { rev: 1, doc: ComposerDoc::default() }));
    assert_eq!(data.composer.draft(&key), "re-run the build");
    let writes = data.take_writes();
    assert_eq!(writes.len(), 1);
    assert!(matches!(&writes[0], (m, Command::Composer(ComposerCommand::SetDraft { .. })) if *m == omarchy()));
}

#[test]
fn a_remote_reads_up_quietly_then_reconnecting_then_offline_and_a_wake_restarts_the_grace() {
    let mut data = Data { now_ms: 1_000, ..Data::default() };
    status(&mut data, connected());
    assert_eq!(data.link_of(&omarchy(), 1_000), Link::Up);
    status(&mut data, MachineStatus::Offline { last_seen_ms: Some(0), reason: "gone".into() });
    assert_eq!(data.link_of(&omarchy(), 1_000 + QUIET_MS - 1), Link::Up);
    assert_eq!(data.link_of(&omarchy(), 1_000 + QUIET_MS), Link::Reconnecting);
    assert_eq!(data.link_of(&omarchy(), 1_000 + GRACE_MS), Link::Offline);
    let woke = 10_000_000;
    status(&mut data, MachineStatus::Reconnecting { since_ms: woke, attempt: 1 });
    assert_eq!(data.link_of(&omarchy(), woke + 1), Link::Up, "a wake's reconnect never flashes offline");
    status(&mut data, MachineStatus::Error { kind: MachineErrorKind::NoCcm, message: "no ccm".into() });
    assert_eq!(data.link_of(&omarchy(), woke + 1), Link::Offline, "a refusal is not worth waiting out");
    assert_eq!(data.link_of(&MachineId::Local, woke + 1), Link::Up);
}

#[test]
fn connection_failures_never_reach_the_failure_banner() {
    let mut data = Data::default();
    data.absorb(on(&omarchy(), Event::Failed { what: "daemon".into(), error: "disconnected".into() }));
    data.absorb(on(&omarchy(), Event::Failed { what: "reattach".into(), error: "x".into() }));
    assert_eq!(data.failure, None);
    data.absorb(on(&omarchy(), Event::Failed { what: "fork".into(), error: "no such message".into() }));
    assert!(data.failure.is_some(), "a command the user ran on that machine still reports");
}

#[test]
fn tags_merge_by_name_in_this_macs_colour_and_a_remote_registers_one_it_lacks_in_that_colour() {
    let mut data = Data::default();
    status(&mut data, connected());
    let tag = |name: &str, color: &str| TagDef { name: name.into(), color: color.into(), archived: false };
    let local = MetaDoc { tags: vec![tag("bug", "#f85149")], ..MetaDoc::default() };
    let remote = MetaDoc { tags: vec![tag("Bug", "#3fb950"), tag("infra", "#a371f7")], ..MetaDoc::default() };
    data.absorb(Event::Meta { rev: 1, doc: local });
    data.absorb(on(&omarchy(), Event::Meta { rev: 1, doc: remote.clone() }));
    data.absorb(on(&omarchy(), Event::Sessions(vec![row("linux")])));
    assert_eq!(data.meta.tags, vec![tag("bug", "#f85149"), tag("infra", "#a371f7")]);
    data.take_writes();
    let local_only = MetaDoc { tags: vec![tag("bug", "#f85149"), tag("ux", "#db61a2")], ..MetaDoc::default() };
    data.absorb(Event::Meta { rev: 2, doc: local_only });
    data.sending_meta(MetaCommand::SetTags { session: sid("linux"), tags: vec!["ux".into(), "infra".into()] });
    let writes = data.take_writes();
    let [(machine, Command::Meta(MetaCommand::Save { next, .. }))] = writes.as_slice() else { panic!("one save: {writes:?}") };
    assert_eq!(*machine, omarchy());
    assert!(next.tags.contains(&tag("ux", "#db61a2")), "registered in the colour the list shows: {:?}", next.tags);
}

fn chat_on(machine: &MachineId, seq: u64, event: ccm_domain::backend::chat::ChatEvent) -> Event {
    let envelope = ccm_domain::backend::chat::ChatEnvelope { session: sid("linux"), host: 1, seq, event };
    on(machine, Event::Chat(envelope))
}

/// omarchy connected, listing `linux`.
fn linked() -> Data {
    let mut data = Data::default();
    status(&mut data, connected());
    data.absorb(on(&omarchy(), Event::Sessions(vec![row("linux")])));
    data
}

#[test]
fn a_prompt_held_for_its_runs_pick_comes_back_to_the_box_when_its_machine_drops_never_sent_on_return() {
    use ccm_domain::backend::chat::{ChatCommand, PromptId, PromptStage, SendMode};
    let mut data = linked();
    let window = ccm_domain::WindowKeys::new().open("main");
    let prompt = PromptId("p1".into());
    let chat = data.chat_mut(&sid("linux"));
    chat.live.sent(prompt.clone(), "check the slice".into(), Vec::new(), false);
    chat.asked.insert(prompt.clone(), window.clone());
    let send = ChatCommand::Send { prompt: prompt.clone(), text: "check the slice".into(), images: Vec::new(), mode: SendMode::default() };
    chat.held.push((window.clone(), send));
    status(&mut data, MachineStatus::Offline { last_seen_ms: None, reason: "gone".into() });
    let chat = data.chat_of(&sid("linux")).unwrap();
    assert!(chat.held.is_empty(), "nothing is left to go out once the machine is back");
    assert!(chat.live.prompts().iter().all(|p| p.prompt != prompt || p.stage == PromptStage::Cancelled));
    assert_eq!(chat.unclaimed.iter().map(|h| (h.text.as_str(), h.to.as_ref())).collect::<Vec<_>>(), [("check the slice", Some(&window))]);
    status(&mut data, connected());
    assert!(data.take_writes().iter().all(|(_, c)| !matches!(c, Command::Chat { .. })));
}

#[test]
fn an_answer_in_flight_when_the_connection_died_frees_its_card_on_reattach() {
    use ccm_domain::machines::request::LockInput;
    let mut data = linked();
    data.absorb(chat_on(&omarchy(), 1, super::super::chat::tests::question("q1")));
    let lock = &mut data.chat_mut(&sid("linux")).lock;
    lock.step(LockInput::Shown { now_ms: 0, box_text: String::new() });
    lock.step(LockInput::Submit { text: "A".into(), at_ms: 1_000 });
    assert_eq!(data.chat_of(&sid("linux")).and_then(|c| c.lock.in_flight()), Some("q1"));
    data.absorb(on(&omarchy(), Event::Reattached { epoch_changed: false }));
    let chat = data.chat_of(&sid("linux")).unwrap();
    assert_eq!(chat.lock.in_flight(), None, "no settle comes over a dead socket");
    assert!(chat.line.is_some(), "the box says the answer was not confirmed");
}

#[test]
fn a_draft_the_dead_connection_never_answered_goes_again_after_reattach_and_a_bookmark_does_not() {
    let mut data = linked();
    data.take_writes();
    let key = session_key(&sid("linux"));
    data.compose(ComposerCommand::SetDraft { key: key.clone(), text: "keep me".into() });
    data.sending_meta(MetaCommand::ToggleBookmark { session: sid("linux"), message: "m1".into() });
    assert_eq!(data.take_writes().len(), 2, "both went out");
    data.absorb(on(&omarchy(), Event::Reattached { epoch_changed: false }));
    status(&mut data, connected());
    data.absorb(on(&omarchy(), Event::Meta { rev: 1, doc: MetaDoc::default() }));
    data.absorb(on(&omarchy(), Event::Composer { rev: 1, doc: ComposerDoc::default() }));
    assert_eq!(data.composer.draft(&key), "keep me", "the authoritative document never hides the unanswered draft");
    let again: Vec<Command> = data.take_writes().into_iter().map(|(_, c)| c).collect();
    assert_eq!(again, [Command::Composer(ComposerCommand::SetDraft { key, text: "keep me".into() })]);
}

#[test]
fn a_reconnect_drops_what_the_machine_listed_so_its_folders_are_asked_again() {
    let mut data = linked();
    let listing = ccm_domain::DirListing { path: "/home/z".into(), entries: Vec::new(), truncated: false };
    data.absorb(on(&omarchy(), Event::DirListing { path: "/home/z".into(), listing: Ok(listing) }));
    assert_eq!(data.listings.len(), 1);
    status(&mut data, MachineStatus::Offline { last_seen_ms: None, reason: "gone".into() });
    assert!(data.listings.is_empty());
    assert!(!data.connected(&omarchy()) && data.connected(&MachineId::Local));
}
