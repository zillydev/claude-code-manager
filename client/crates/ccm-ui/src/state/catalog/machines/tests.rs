use ccm_core::Command;
use ccm_domain::backend::composer::{ComposerCommand, StashAttachment, StashEntry, folder_key, session_key};
use ccm_domain::backend::meta::TagDef;
use ccm_domain::backend::wire::{DRAFT_ATTACHMENTS, PROMPT_STASH, WireEvent};
use ccm_domain::backend::{ComposerDoc, MetaCommand, MetaDoc};
use ccm_domain::{Event, MachineErrorKind, MachineId, MachineSnapshot, MachineStatus};

use super::super::tests::{row, sid};
use super::super::{Data, Picture};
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
    offering(&[PROMPT_STASH, DRAFT_ATTACHMENTS])
}

fn offering(capabilities: &[&str]) -> MachineStatus {
    MachineStatus::Connected {
        rtt_ms: 24,
        build_id: "b".into(),
        home: "/home/z".into(),
        os: "linux".into(),
        clock_offset_ms: 0,
        capabilities: capabilities.iter().map(|c| (*c).to_owned()).collect(),
    }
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
    data.compose(ComposerCommand::SetDraft { key: key.clone(), text: "re-run the build".into(), attachments: Vec::new() });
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
fn a_remotes_bookmark_previews_are_asked_when_it_is_back_and_never_wait_on_a_dead_connection() {
    let mut data = Data::default();
    let gone = || MachineStatus::Offline { last_seen_ms: None, reason: "gone".into() };
    status(&mut data, gone());
    data.absorb(on(&omarchy(), Event::Sessions(vec![row("linux")])));
    let mut doc = MetaDoc::default();
    doc.sessions.entry("linux".into()).or_default().bookmarks = vec!["m1".into()];
    data.absorb(on(&omarchy(), Event::Meta { rev: 1, doc }));
    assert!(data.ask_previews(true).is_empty(), "nothing is asked of a machine that is away");
    assert_eq!(data.preview(&sid("linux"), "m1"), None);
    let asks = [(sid("linux"), vec!["m1".to_owned()])];
    status(&mut data, connected());
    assert_eq!(data.ask_previews(false), asks, "it is back");
    status(&mut data, gone());
    status(&mut data, connected());
    assert_eq!(data.ask_previews(false), asks, "the first ask died with its connection");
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
    data.compose(ComposerCommand::SetDraft { key: key.clone(), text: "keep me".into(), attachments: Vec::new() });
    data.sending_meta(MetaCommand::ToggleBookmark { session: sid("linux"), message: "m1".into() });
    assert_eq!(data.take_writes().len(), 2, "both went out");
    data.absorb(on(&omarchy(), Event::Reattached { epoch_changed: false }));
    status(&mut data, connected());
    data.absorb(on(&omarchy(), Event::Meta { rev: 1, doc: MetaDoc::default() }));
    data.absorb(on(&omarchy(), Event::Composer { rev: 1, doc: ComposerDoc::default() }));
    assert_eq!(data.composer.draft(&key), "keep me", "the authoritative document never hides the unanswered draft");
    let again: Vec<Command> = data.take_writes().into_iter().map(|(_, c)| c).collect();
    assert_eq!(again, [Command::Composer(ComposerCommand::SetDraft { key, text: "keep me".into(), attachments: Vec::new() })]);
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

fn shot() -> ccm_domain::backend::chat::ImageAttachment {
    ccm_domain::backend::chat::ImageAttachment { media_type: "image/png".into(), base64: "iVBORw0K".into() }
}

fn stash(id: &str, blob: Option<&str>) -> StashEntry {
    let attachments = blob.map(|blob| StashAttachment { blob: blob.into(), name: None, media_type: "image/png".into(), bytes: 8 });
    StashEntry { id: id.into(), text: format!("stashed {id}"), attachments: attachments.into_iter().collect(), at_ms: 0 }
}

fn ids(data: &Data, key: &str) -> Vec<String> {
    data.composer.stashes(key).iter().map(|e| e.id.clone()).collect()
}

#[test]
fn a_stash_image_written_offline_goes_ahead_of_its_push_and_rides_inflight_until_the_push_is_answered() {
    let mut data = Data::default();
    status(&mut data, MachineStatus::Offline { last_seen_ms: None, reason: "gone".into() });
    data.absorb(on(&omarchy(), Event::Sessions(vec![row("linux")])));
    let key = session_key(&sid("linux"));
    data.write_stash_blob(omarchy(), "a.png".into(), shot());
    data.compose(ComposerCommand::PushStash { key: key.clone(), entry: stash("s1", Some("a.png")) });
    assert!(data.take_writes().is_empty(), "nothing goes to an unreachable machine");
    let resync = |data: &mut Data| {
        status(data, connected());
        data.absorb(on(&omarchy(), Event::Composer { rev: 1, doc: ComposerDoc::default() }));
        data.take_writes().into_iter().map(|(_, c)| c).collect::<Vec<_>>()
    };
    let held = |sent: &[Command]| matches!(sent, [Command::WriteStashBlob { blob, .. }, Command::Composer(ComposerCommand::PushStash { .. })] if blob == "a.png");
    assert!(held(&resync(&mut data)), "the image lands before the stash naming it");
    let lose = |data: &mut Data| {
        status(data, MachineStatus::Reconnecting { since_ms: 0, attempt: 1 });
        data.absorb(on(&omarchy(), Event::Reattached { epoch_changed: false }));
    };
    // The connection dies before the push is answered: both go again, still in order.
    lose(&mut data);
    assert!(held(&resync(&mut data)));
    // Answered: the image leaves `inflight` with the push behind it, so a later drop replays neither.
    data.absorb(on(&omarchy(), Event::Composer { rev: 2, doc: ComposerDoc::default() }));
    lose(&mut data);
    assert!(resync(&mut data).is_empty());
}

/// Each write as (to omarchy, kind).
fn kinds(writes: &[(MachineId, Command)]) -> Vec<(bool, &'static str)> {
    let kind = |c: &Command| match c {
        Command::WriteStashBlob { .. } => "blob",
        Command::ReadStashBlob { .. } => "read",
        Command::Composer(ComposerCommand::PushStash { .. }) => "push",
        Command::Composer(ComposerCommand::RemoveStash { .. }) => "remove",
        Command::Composer(ComposerCommand::SetDraft { .. }) => "draft",
        _ => "other",
    };
    writes.iter().map(|(m, c)| (*m == omarchy(), kind(c))).collect()
}

/// `linked`, with This Mac's stored stashes under `folder` as a fresh launch loads them: no image read yet.
fn relaunched(folder: &str, entries: impl IntoIterator<Item = StashEntry>) -> Data {
    let mut data = linked();
    let doc = entries
        .into_iter()
        .fold(ComposerDoc::default(), |doc, entry| doc.edited(ComposerCommand::PushStash { key: folder.to_owned(), entry }, 0));
    data.absorb(Event::Composer { rev: 1, doc });
    data.take_writes();
    data
}

#[test]
fn stashes_move_to_another_machine_with_their_read_images_newest_on_top() {
    let mut data = linked();
    let (folder, key) = (folder_key("/home/z/p"), session_key(&sid("linux")));
    data.write_stash_blob(MachineId::Local, "a.png".into(), shot());
    for entry in [stash("cached", Some("a.png")), stash("text", None)] {
        data.compose(ComposerCommand::PushStash { key: folder.clone(), entry });
    }
    data.take_writes();
    data.compose(ComposerCommand::MoveDraft { from: folder.clone(), to: key.clone() });
    let expected = [(true, "blob"), (true, "push"), (false, "remove"), (true, "push"), (false, "remove")];
    assert_eq!(kinds(&data.take_writes()), expected, "each entry's image goes first, then it is pushed there and only then removed here");
    assert_eq!(ids(&data, &key), ["text", "cached"], "newest stays on top");
    assert!(ids(&data, &folder).is_empty());
    assert!(matches!(data.stash_blobs.get(&omarchy()).and_then(|m| m.get("a.png")), Some(Picture::Read(_))));
}

#[test]
fn after_a_restart_a_move_waits_for_its_images_then_goes_in_order_and_one_gone_from_disk_moves_without_it() {
    let (folder, key) = (folder_key("/home/z/p"), session_key(&sid("linux")));
    let mut data = relaunched(&folder, [stash("gone", Some("a.png")), stash("kept", Some("b.png")), stash("text", None)]);
    data.compose(ComposerCommand::MoveDraft { from: folder.clone(), to: key.clone() });
    assert_eq!(kinds(&data.take_writes()), [(false, "read"), (false, "read")], "both images are asked of This Mac");
    assert_eq!(ids(&data, &folder), ["text", "kept", "gone"], "nothing moves before its images are read");
    data.absorb(Event::StashBlobRead { blob: "b.png".into(), read: Ok(shot()) });
    assert!(data.take_writes().is_empty(), "the oldest still waits, so nothing goes ahead of it");
    data.absorb(Event::StashBlobRead { blob: "a.png".into(), read: Err("not_found".into()) });
    let expected =
        [(true, "push"), (false, "remove"), (true, "blob"), (true, "push"), (false, "remove"), (true, "push"), (false, "remove")];
    assert_eq!(kinds(&data.take_writes()), expected, "the gone image is left behind, the read one goes first");
    assert_eq!(ids(&data, &key), ["text", "kept", "gone"]);
    assert!(ids(&data, &folder).is_empty());
    data.absorb(Event::StashBlobRead { blob: "b.png".into(), read: Ok(shot()) });
    assert!(data.take_writes().is_empty(), "the move is done and forgotten");
}

#[test]
fn a_failed_read_is_no_proof_the_image_is_gone_so_the_move_keeps_waiting() {
    let (folder, key) = (folder_key("/home/z/p"), session_key(&sid("linux")));
    let mut data = relaunched(&folder, [stash("shot", Some("a.png"))]);
    data.compose(ComposerCommand::MoveDraft { from: folder.clone(), to: key.clone() });
    data.take_writes();
    data.absorb(Event::StashBlobRead { blob: "a.png".into(), read: Err("disconnected".into()) });
    assert!(data.take_writes().is_empty(), "removing it here would delete an image that is still on disk");
    assert_eq!(ids(&data, &folder), ["shot"]);
}

#[test]
fn leaving_the_start_screen_before_the_images_are_read_calls_the_move_off() {
    let (folder, key) = (folder_key("/home/z/p"), session_key(&sid("linux")));
    let mut data = relaunched(&folder, [stash("shot", Some("a.png"))]);
    data.compose(ComposerCommand::MoveDraft { from: folder.clone(), to: key.clone() });
    data.compose(ComposerCommand::MoveDraft { from: key.clone(), to: folder.clone() });
    data.take_writes();
    data.absorb(Event::StashBlobRead { blob: "a.png".into(), read: Ok(shot()) });
    assert!(data.take_writes().is_empty(), "the read lands after the move was called off");
    assert_eq!(ids(&data, &folder), ["shot"]);
    assert!(ids(&data, &key).is_empty());
}

fn named(blob: &str) -> StashAttachment {
    StashAttachment { blob: blob.into(), name: None, media_type: "image/png".into(), bytes: 6 }
}

/// What `key`'s draft holds, its images by name.
fn drafted(data: &Data, key: &str) -> (String, Vec<String>) {
    let images = data.composer.draft_attachments(key).iter().map(|a| a.blob.clone()).collect();
    (data.composer.draft(key).to_owned(), images)
}

/// `linked`, with a draft of text and `a.png` under `folder` on This Mac as a fresh launch loads it.
fn relaunched_draft(folder: &str) -> Data {
    let mut data = linked();
    let set = ComposerCommand::SetDraft { key: folder.to_owned(), text: "parked".into(), attachments: vec![named("a.png")] };
    data.absorb(Event::Composer { rev: 1, doc: ComposerDoc::default().edited(set, 0) });
    data.take_writes();
    data
}

#[test]
fn a_draft_reaches_another_machine_whole_once_its_image_is_read() {
    let (folder, key) = (folder_key("/home/z/p"), session_key(&sid("linux")));
    let mut data = relaunched_draft(&folder);
    data.compose(ComposerCommand::MoveDraft { from: folder.clone(), to: key.clone() });
    assert_eq!(kinds(&data.take_writes()), [(false, "read")]);
    assert_eq!(drafted(&data, &folder), ("parked".into(), vec!["a.png".into()]), "text and image wait together");
    data.absorb(Event::StashBlobRead { blob: "a.png".into(), read: Ok(shot()) });
    assert_eq!(kinds(&data.take_writes()), [(true, "blob"), (true, "draft"), (false, "draft")], "stored there before it leaves here");
    assert_eq!((drafted(&data, &key), data.composer.has_draft(&folder)), (("parked".into(), vec!["a.png".into()]), false));

    // Left again: it goes behind what was parked meanwhile, its bytes at hand.
    data.compose(ComposerCommand::SetDraft { key: folder.clone(), text: "newer".into(), attachments: vec![named("b.png")] });
    data.take_writes();
    data.park_draft(&key, &folder);
    assert_eq!(kinds(&data.take_writes()), [(false, "blob"), (false, "draft"), (true, "draft")]);
    assert_eq!(drafted(&data, &folder), ("newer\n\nparked".into(), vec!["b.png".into(), "a.png".into()]));
    assert!(!data.composer.has_draft(&key));
}

#[test]
fn a_draft_on_its_way_never_lands_in_a_box_left_or_typed_in() {
    let (folder, key) = (folder_key("/home/z/p"), session_key(&sid("linux")));
    let go = ComposerCommand::MoveDraft { from: folder.clone(), to: key.clone() };
    let mut left = relaunched_draft(&folder);
    left.compose(go.clone());
    left.park_draft(&key, &folder);
    let mut typed = relaunched_draft(&folder);
    typed.compose(go);
    typed.keep_box(&key);
    for mut data in [left, typed] {
        data.take_writes();
        data.absorb(Event::StashBlobRead { blob: "a.png".into(), read: Ok(shot()) });
        assert!(data.take_writes().is_empty());
        assert_eq!(drafted(&data, &folder), ("parked".into(), vec!["a.png".into()]), "it waits where it was");
    }
}

#[test]
fn a_drafts_image_is_sent_once_and_its_bytes_leave_with_the_last_draft_naming_it() {
    let mut data = linked();
    data.take_writes();
    let key = session_key(&sid("linux"));
    let image = shot();
    let images = || [("a.png", &image)];
    data.store_draft(&key, "one".into(), vec![named("a.png")], images());
    data.store_draft(&key, "one two".into(), vec![named("a.png")], images());
    assert_eq!(kinds(&data.take_writes()), [(true, "blob"), (true, "draft"), (true, "draft")], "an edit sends no image again");
    let cached = |data: &Data| data.stash_blobs.get(&omarchy()).is_some_and(|m| m.contains_key("a.png"));
    assert!(cached(&data));
    data.store_draft(&key, String::new(), Vec::new(), []);
    assert!(!cached(&data));
    data.store_draft(&key, String::new(), vec![named("a.png")], images());
    assert_eq!(kinds(&data.take_writes()), [(true, "draft"), (true, "blob"), (true, "draft")], "its file went, so it is written again");
}

#[test]
fn an_older_ccm_keeps_a_drafts_text_and_this_app_its_images_until_a_newer_one_stores_them() {
    let mut data = Data::default();
    status(&mut data, offering(&[PROMPT_STASH]));
    data.absorb(on(&omarchy(), Event::Sessions(vec![row("linux")])));
    data.absorb(on(&omarchy(), Event::Composer { rev: 1, doc: ComposerDoc::default() }));
    let (key, image) = (session_key(&sid("linux")), shot());
    let text_alone = |text: &str| {
        ComposerDoc::default()
            .edited(ComposerCommand::SetDraft { key: session_key(&sid("linux")), text: text.into(), attachments: Vec::new() }, 1)
    };
    data.store_draft(&key, "look".into(), vec![named("a.png")], [("a.png", &image)]);
    assert_eq!(kinds(&data.take_writes()), [(true, "draft")], "it is sent no image it would drop");
    data.absorb(on(&omarchy(), Event::Composer { rev: 2, doc: text_alone("look") }));
    assert_eq!(drafted(&data, &key), ("look".into(), vec!["a.png".into()]));
    data.store_draft(&key, String::new(), vec![named("a.png")], [("a.png", &image)]);
    data.absorb(on(&omarchy(), Event::Composer { rev: 3, doc: ComposerDoc::default() }));
    assert_eq!(drafted(&data, &key), (String::new(), vec!["a.png".into()]), "an image alone too");
    data.take_writes();

    status(&mut data, MachineStatus::Reconnecting { since_ms: 0, attempt: 1 });
    data.absorb(on(&omarchy(), Event::Reattached { epoch_changed: true }));
    status(&mut data, connected());
    data.absorb(on(&omarchy(), Event::Composer { rev: 1, doc: ComposerDoc::default() }));
    assert_eq!(kinds(&data.take_writes()), [(true, "blob"), (true, "draft")], "a newer one is given both");
    assert_eq!(drafted(&data, &key), (String::new(), vec!["a.png".into()]));
    data.store_draft(&key, String::new(), Vec::new(), []);
    data.take_writes();
    data.absorb(on(&omarchy(), Event::Composer { rev: 2, doc: ComposerDoc::default() }));
    data.absorb(on(&omarchy(), Event::Composer { rev: 3, doc: ComposerDoc::default() }));
    assert!(!data.composer.has_draft(&key), "sent, it never comes back");
}

#[test]
fn this_macs_unanswered_stash_writes_go_again_after_it_reattaches() {
    let mut data = Data::default();
    let key = folder_key("/Users/z/p");
    data.write_stash_blob(MachineId::Local, "a.png".into(), shot());
    data.compose(ComposerCommand::PushStash { key: key.clone(), entry: stash("s1", Some("a.png")) });
    assert_eq!(data.take_writes().len(), 2, "both went out");
    data.absorb(Event::Reattached { epoch_changed: false });
    data.absorb(Event::Composer { rev: 1, doc: ComposerDoc::default() });
    let again: Vec<Command> = data.take_writes().into_iter().map(|(_, c)| c).collect();
    assert!(
        matches!(again.as_slice(), [Command::WriteStashBlob { .. }, Command::Composer(ComposerCommand::PushStash { .. })]),
        "This Mac never reads as down, so the reattach itself resends: {again:?}"
    );
    assert_eq!(ids(&data, &key), ["s1"]);
}

#[test]
fn a_machine_whose_ccm_predates_the_stash_takes_none_and_keeps_saying_so_while_away() {
    let mut data = Data::default();
    assert_eq!(data.takes_stashes(&MachineId::Local), Some(true), "an in-process backend never says");
    let local = |capabilities: Vec<String>| {
        let status = MachineStatus::Connected {
            rtt_ms: 1,
            build_id: "b".into(),
            home: "/Users/z".into(),
            os: "macos".into(),
            clock_offset_ms: 0,
            capabilities,
        };
        Event::Machine(MachineSnapshot { id: Some(MachineId::Local), label: "This Mac".into(), status, home: None, last_seen_ms: None })
    };
    data.absorb(local(vec!["attach".into()]));
    assert_eq!(data.takes_stashes(&MachineId::Local), Some(false), "an older local daemon says so like any other");
    assert_eq!(data.claims_hosts(&MachineId::Local), Some(false));
    data.absorb(local(vec![ccm_domain::backend::wire::PROMPT_STASH.into(), ccm_domain::backend::wire::CLAIM_HOSTS.into()]));
    assert_eq!(data.takes_stashes(&MachineId::Local), Some(true));
    assert_eq!(data.claims_hosts(&MachineId::Local), Some(true));
    assert_eq!(data.takes_stashes(&omarchy()), None, "unknown until it first connects");
    assert_eq!(data.claims_hosts(&omarchy()), None);
    let old = MachineStatus::Connected {
        rtt_ms: 24,
        build_id: "b".into(),
        home: "/home/z".into(),
        os: "linux".into(),
        clock_offset_ms: 0,
        capabilities: vec!["attach".into()],
    };
    status(&mut data, old);
    data.absorb(on(&omarchy(), Event::Sessions(vec![row("linux")])));
    assert_eq!(data.takes_stashes(&omarchy()), Some(false));
    status(&mut data, MachineStatus::Offline { last_seen_ms: None, reason: "gone".into() });
    assert_eq!(data.takes_stashes(&omarchy()), Some(false), "what it said last still holds");
    status(
        &mut data,
        MachineStatus::Connected {
            rtt_ms: 24,
            build_id: "b".into(),
            home: "/home/z".into(),
            os: "linux".into(),
            clock_offset_ms: 0,
            capabilities: Vec::new(),
        },
    );
    let (folder, key) = (folder_key("/home/z/p"), session_key(&sid("linux")));
    data.compose(ComposerCommand::PushStash { key: folder.clone(), entry: stash("text", None) });
    data.take_writes();
    data.compose(ComposerCommand::MoveDraft { from: folder.clone(), to: key });
    assert!(data.take_writes().is_empty(), "nothing it cannot decode is sent");
    assert_eq!(ids(&data, &folder), ["text"]);
}

#[test]
fn a_machine_runs_opencode_once_its_ccm_says_so_and_this_mac_meters_only_what_it_runs() {
    use ccm_domain::Provider::{self, Agy, Claude, Codex, OpenCode};
    let mut data = Data::default();
    let runs = |data: &Data, id: &MachineId| Provider::ALL.map(|p| data.runs(id, p));
    assert_eq!(runs(&data, &MachineId::Local), [true; 4], "an in-process backend never says");
    assert_eq!(data.metered(), [Claude, Agy, Codex, OpenCode]);
    let says = |id: MachineId, capabilities: &[&str]| {
        let capabilities = capabilities.iter().map(|c| (*c).to_owned()).collect();
        let status = MachineStatus::Connected {
            rtt_ms: 1,
            build_id: "b".into(),
            home: "/h".into(),
            os: "macos".into(),
            clock_offset_ms: 0,
            capabilities,
        };
        Event::Machine(MachineSnapshot { id: Some(id), label: "a machine".into(), status, home: None, last_seen_ms: None })
    };
    data.absorb(says(MachineId::Local, &["usage"]));
    assert_eq!(runs(&data, &MachineId::Local), [true, true, true, false], "a daemon from before OpenCode");
    assert_eq!(data.metered(), [Claude, Agy, Codex], "which would not know the ask");
    data.absorb(says(MachineId::Local, &["opencode"]));
    assert_eq!((data.runs(&MachineId::Local, OpenCode), data.metered()), (true, Vec::new()));
    assert_eq!(runs(&data, &omarchy()), [true, true, true, false], "unknown until it first connects");
    data.absorb(says(omarchy(), &["opencode"]));
    assert!(data.runs(&omarchy(), OpenCode));
}

#[test]
fn a_kept_worker_is_kept_by_its_own_machines_word_over_another_machines_stale_entry() {
    let mut data = Data::default();
    status(&mut data, connected());
    let doc = |promoted: bool| {
        let mut doc = MetaDoc::default();
        doc.sessions.entry("linux".into()).or_default().promoted = promoted;
        doc
    };
    data.absorb(Event::Meta { rev: 1, doc: doc(false) });
    data.absorb(on(&omarchy(), Event::Meta { rev: 1, doc: doc(true) }));
    data.absorb(on(&omarchy(), Event::Sessions(vec![row("linux")])));
    assert!(data.meta.sessions["linux"].promoted, "once the list says whose session it is");
    data.take_writes();
    data.sending_meta(MetaCommand::SetPromoted { session: sid("linux"), promoted: false });
    assert!(data.meta.sessions.get("linux").is_none_or(|m| !m.promoted), "and an edit shows at once");
    assert!(matches!(&data.take_writes()[..], [(m, Command::Meta(MetaCommand::SetPromoted { .. }))] if *m == omarchy()));
}

/// This Mac and omarchy both list `both`.
fn sharing_an_id() -> Data {
    let mut data = Data::default();
    status(&mut data, connected());
    data.absorb(Event::Sessions(vec![row("both")]));
    let worker = ccm_domain::SessionRow { spawned_by: Some(sid("both")), ..row("worker") };
    data.absorb(on(&omarchy(), Event::Sessions(vec![row("both"), worker])));
    data
}

#[test]
fn a_worker_whose_parent_this_macs_copy_hides_names_no_parent() {
    let mut data = sharing_an_id();
    assert_eq!(data.row(&sid("worker")).map(|r| (r.machine.clone(), r.spawned_by.clone())), Some((omarchy(), None)));
    data.absorb(Event::Sessions(Vec::new()));
    let parent = data.row(&sid("worker")).and_then(|r| r.spawned_by.clone());
    assert_eq!(parent, Some(sid("both")), "its own machine's copy shows again");
}

#[test]
fn a_shared_ids_meta_is_its_shown_machines_alone() {
    let mut data = sharing_an_id();
    let mut theirs = MetaDoc::default();
    let entry = theirs.sessions.entry("both".into()).or_default();
    (entry.promoted, entry.note) = (true, Some("theirs".into()));
    data.absorb(on(&omarchy(), Event::Meta { rev: 1, doc: theirs }));
    data.absorb(Event::Meta { rev: 1, doc: MetaDoc::default() });
    assert_eq!(data.meta.sessions.get("both"), None, "another machine's entry never stands in for a missing one");
    data.take_writes();
    data.sending_meta(MetaCommand::SetPromoted { session: sid("both"), promoted: true });
    let shown = &data.meta.sessions["both"];
    assert_eq!((shown.promoted, shown.note.as_deref()), (true, None));
    assert!(matches!(&data.take_writes()[..], [(MachineId::Local, Command::Meta(MetaCommand::SetPromoted { .. }))]));
    let kept = data.docs_of(&omarchy()).and_then(|d| d.meta.sessions["both"].note.clone());
    assert_eq!(kept.as_deref(), Some("theirs"), "omarchy's own copy keeps its entry");
}

#[test]
fn a_shared_ids_host_on_the_hidden_machine_never_reads_as_the_shown_ones() {
    use ccm_domain::backend::SessionActivity;
    use ccm_domain::backend::chat::{ChatEnvelope, ChatEvent, HostPhase, RunState};
    let host = |id: &str| SessionActivity {
        session: sid(id),
        state: ccm_domain::SessionState::Idle,
        waiting_since_ms: None,
        phase: HostPhase::Live,
        window: None,
    };
    let mut data = sharing_an_id();
    data.absorb(on(&omarchy(), Event::Activity(vec![host("both"), host("worker")])));
    let hosted = |data: &Data| data.activity.iter().map(|a| a.session.to_string()).collect::<Vec<_>>();
    assert_eq!(hosted(&data), ["worker"], "Close idle and the Open tab would act on This Mac's");
    let runs = ChatEnvelope { session: sid("both"), host: 1, seq: 1, event: ChatEvent::Run { run: RunState::Running } };
    data.absorb(on(&omarchy(), Event::Chat(runs.clone())));
    assert!(data.chat_of(&sid("both")).is_none(), "its turn is not This Mac's session's");
    data.absorb(Event::Chat(runs));
    assert_eq!(data.chat_of(&sid("both")).map(|c| c.run), Some(RunState::Running));
    data.absorb(Event::Sessions(Vec::new()));
    assert_eq!(hosted(&data), ["both", "worker"], "once only omarchy lists it, the host is that session's");
}

/// Workspaces are made on This Mac alone, and another Mac's own desktop keeps its start screens under the same keys.
#[test]
fn a_pending_creation_is_this_macs_whatever_a_remote_stores_under_its_key() {
    let mut data = Data::default();
    let stored = |key: &str, id: &str| {
        let command = ComposerCommand::SetCreation { key: key.into(), id: Some(id.into()) };
        Event::Composer { rev: 1, doc: ComposerDoc::default().edited(command, 1) }
    };
    data.absorb(stored("lazy:dev", "ours"));
    data.absorb(on(&omarchy(), stored("lazy:dev", "theirs")));
    assert_eq!(data.composer.creation("lazy:dev"), Some("ours"));
    data.absorb(on(&omarchy(), stored("lazy:other", "theirs")));
    assert_eq!((data.composer.creation("lazy:dev"), data.composer.creation("lazy:other")), (Some("ours"), None));
}
