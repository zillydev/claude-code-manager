//! The catalog takes in every event addressed to no window, each into its own part with its own version, and hands
//! back the ones addressed to a window.

use ccm_domain::backend::meta::SessionMeta;
use ccm_domain::backend::transcript::TurnStats;
use ccm_domain::backend::{Config, FindPage, MessagePreview, MetaCommand, MetaDoc, ProjectsDoc, TitleFailure, Transcript, TranscriptDelta};
use ccm_domain::{Event, LineageRefs, MachineId, Provider, SessionId, SessionRow, SessionState};

use super::{Data, Preview, Retitle};

pub(in crate::state) fn sid(raw: &str) -> SessionId {
    SessionId::new(raw).unwrap_or_else(|e| panic!("{e}"))
}

fn meta(note: &str) -> MetaDoc {
    let mut doc = MetaDoc::default();
    doc.sessions.insert("s".into(), SessionMeta { note: Some(note.into()), ..SessionMeta::default() });
    doc
}

#[test]
fn every_event_for_no_window_lands_in_its_part_and_bumps_its_version() {
    let mut data = Data::default();
    let s = sid("s");
    data.asking(1, MachineId::Local);
    data.asking_title(&s, 9);
    let preview = MessagePreview { message_uuid: "m".into(), role: None, text: "hi".into(), at_ms: None };
    let events = vec![
        Event::Sessions(Vec::new()),
        Event::Activity(Vec::new()),
        Event::Warnings(vec!["unreadable".into()]),
        Event::Tools { tools: vec![("Bash".into(), 3)] },
        Event::Program { provider: Provider::Agy, found: Ok("/usr/local/bin/agy".into()) },
        Event::Meta { rev: 1, doc: meta("a") },
        Event::Settings(Config::default()),
        Event::MessagePreviews { session: s.clone(), previews: vec![preview] },
        Event::Lineage { session: s.clone(), nodes: Vec::new() },
        Event::TitleRegenerated { session: s.clone(), ask: 9, title: Err(TitleFailure::TimedOut) },
        Event::Deleted { sessions: vec![s.clone()], refused: Vec::new(), warnings: Vec::new() },
        Event::SessionCreated { session: s.clone(), cwd: "/w".into(), branch: None, ask: 1 },
        Event::Forked { from: s.clone(), ask: 1, made: Ok(sid("f")) },
        Event::SessionRekeyed { from: s.clone(), to: sid("t") },
        Event::Failed { what: "delete".into(), error: "gone".into() },
    ];
    for event in events {
        let before = data.versions;
        let shown = format!("{event:?}");
        assert_eq!(data.absorb(event), None, "{shown} is the catalog's");
        assert_ne!(data.versions, before, "{shown} bumps a version");
    }
    assert!(matches!(data.preview(&s, "m"), Some(Preview::Ready(p)) if p.text == "hi"));
    assert_eq!(data.rekeyed.get(&s), Some(&sid("t")));
    assert_eq!(data.failure.as_ref().map(ToString::to_string).as_deref(), Some("delete: gone"));
    data.absorb(Event::Sessions(Vec::new()));
    assert_eq!(data.failure, None, "a fresh list clears the failure");
}

#[test]
fn window_events_come_back_for_routing() {
    let mut data = Data::default();
    let s = sid("s");
    let transcript = Transcript {
        machine: Default::default(),
        session: s.clone(),
        provider: Some(Provider::Claude),
        title: String::new(),
        latest_prompt: None,
        turns: Vec::new(),
        branch: None,
        stats: TurnStats::default(),
    };
    for event in [
        Event::OpenSession { window: None, session: s.clone() },
        Event::LinkRefused { url: "x".into(), reason: "y".into() },
        Event::Transcript { view: 1, transcript },
        Event::TranscriptDelta { view: 1, delta: TranscriptDelta::default() },
        Event::FindResults(FindPage::default()),
        Event::FindRefused { errors: vec!["bad date".into()] },
    ] {
        assert_eq!(data.absorb(event.clone()), Some(event));
    }
    assert_eq!(data.versions, super::Versions::default());
}

#[test]
fn the_newest_meta_rev_wins() {
    let mut data = Data::default();
    data.absorb(Event::Meta { rev: 3, doc: meta("new") });
    data.absorb(Event::Meta { rev: 2, doc: meta("stale") });
    assert_eq!((data.meta_rev(), data.meta.sessions["s"].note.as_deref()), (Some(3), Some("new")));
    data.absorb(Event::Meta { rev: 3, doc: meta("same rev, rewritten") });
    assert_eq!(data.meta.sessions["s"].note.as_deref(), Some("same rev, rewritten"));
}

#[test]
fn each_new_session_is_kept_by_id_through_its_rekey_until_a_list_holds_it_or_it_is_deleted() {
    let mut data = Data::default();
    let made = |id: &str, ask| Event::SessionCreated { session: sid(id), cwd: "/w".into(), branch: None, ask };
    let asks = |data: &Data| data.created.iter().map(|(id, c)| (id.as_str().to_owned(), c.ask)).collect::<Vec<_>>();
    data.asking(1, MachineId::Local);
    data.asking(2, MachineId::Local);
    data.absorb(made("a", 1));
    data.absorb(made("b", 2));
    data.absorb(made("elsewhere", 3));
    assert_eq!(asks(&data), [("a".into(), 1), ("b".into(), 2)], "a second window's new session leaves the first's");
    assert_eq!(data.provider_of(&sid("b")), None, "no CLI until its first send chooses one");
    data.first_send(&sid("a"), "/w", Provider::Agy);
    data.first_send(&sid("b"), "/w", Provider::Claude);
    assert_eq!(data.provider_of(&sid("b")), Some(Provider::Claude), "each runs on the CLI its first send chose");
    data.absorb(made("again", 1));
    assert_eq!(data.created.len(), 2, "an ask is answered once");
    data.absorb(Event::SessionRekeyed { from: sid("a"), to: sid("agys") });
    assert_eq!(asks(&data), [("agys".into(), 1), ("b".into(), 2)], "the rekey moves it to agy's id, ask and all");
    assert_eq!(data.provider_of(&sid("agys")), Some(Provider::Agy));
    data.absorb(Event::Sessions(vec![row("agys")]));
    assert_eq!(asks(&data), [("b".into(), 2)], "a listed session is the list's");
    data.absorb(Event::Deleted { sessions: vec![sid("b")], refused: Vec::new(), warnings: Vec::new() });
    assert!(data.created.is_empty());
}

#[test]
fn a_new_session_left_unsent_goes_but_one_a_prompt_went_to_stays_until_listed() {
    let mut data = Data::default();
    for (id, ask) in [("unsent", 1), ("sent", 2)] {
        data.asking(ask, MachineId::Local);
        data.absorb(Event::SessionCreated { session: sid(id), cwd: "/w".into(), branch: None, ask });
    }
    data.sent_to(&sid("sent"));
    assert!(data.forget_unsent(&sid("unsent")));
    assert!(!data.forget_unsent(&sid("sent")), "the user can still open it again before discovery lists it");
    data.absorb(Event::SessionRekeyed { from: sid("sent"), to: sid("agys") });
    assert!(!data.forget_unsent(&sid("agys")), "sent, under its new id too");
    assert_eq!(data.created.keys().map(SessionId::as_str).collect::<Vec<_>>(), ["agys"]);
}

#[test]
fn only_this_macs_registry_is_kept() {
    let doc = |name: &str| ProjectsDoc { error: Some(name.into()), ..ProjectsDoc::default() };
    let mut data = Data::default();
    data.absorb(Event::Projects(doc("mac")));
    let payload = Box::new(ccm_domain::backend::wire::WireEvent(Event::Projects(doc("linux"))));
    data.absorb(Event::MachineEvent { machine: MachineId::Remote("linux".into()), operation: None, payload });
    assert_eq!((data.projects.error.as_deref(), data.versions.projects), (Some("mac"), 1));
}

pub(in crate::state) fn row(id: &str) -> SessionRow {
    SessionRow {
        id: sid(id),
        machine: Default::default(),
        title: id.to_owned(),
        has_generated_title: false,
        project: "p".into(),
        state: SessionState::Idle,
        provider: Provider::Claude,
        cwd: None,
        git_branch: None,
        file_path: format!("/f/{id}"),
        mtime_ms: 0,
        last_event_ms: None,
        latest_prompt: None,
        awaiting_input: false,
        open_asks: Vec::new(),
        total_tokens: 0,
        model: None,
        effort: None,
        spawned_by: None,
        automation: None,
        lineage: LineageRefs::default(),
    }
}

fn marked(marks: &[(&str, &[&str])]) -> MetaDoc {
    let mut doc = MetaDoc::default();
    for (session, bookmarks) in marks {
        let bookmarks = bookmarks.iter().map(|m| (*m).to_owned()).collect();
        doc.sessions.insert((*session).to_owned(), SessionMeta { bookmarks, ..SessionMeta::default() });
    }
    doc
}

fn ready(message: &str) -> MessagePreview {
    MessagePreview { message_uuid: message.into(), role: Some("user".into()), text: format!("text of {message}"), at_ms: None }
}

#[test]
fn previews_are_asked_once_per_session_and_what_the_answer_lacks_is_missing() {
    let mut data = Data::default();
    data.absorb(Event::Sessions(vec![row("a"), row("b"), row("unmarked")]));
    data.absorb(Event::Meta { rev: 1, doc: marked(&[("a", &["a1", "a2"]), ("b", &["b1"]), ("gone", &["g1"])]) });
    let asks = data.ask_previews(false);
    assert_eq!(asks, [(sid("a"), vec!["a1".to_owned(), "a2".to_owned()]), (sid("b"), vec!["b1".to_owned()])], "listed sessions only");
    assert!(data.ask_previews(false).is_empty(), "asked already");
    data.absorb(Event::Meta { rev: 2, doc: marked(&[("a", &["a1", "a2", "a3"]), ("b", &["b1"])]) });
    assert!(data.ask_previews(false).is_empty(), "a session waits for its answer in flight");
    data.absorb(Event::MessagePreviews { session: sid("a"), previews: vec![ready("a1")] });
    assert!(matches!(data.preview(&sid("a"), "a1"), Some(Preview::Ready(_))));
    assert_eq!(data.preview(&sid("a"), "a2"), Some(&Preview::Missing), "asked and not in the answer");
    assert_eq!(data.ask_previews(false), [(sid("a"), vec!["a3".to_owned()])], "the answer lets the next ask go");
    data.absorb(Event::Failed { what: "message previews".into(), error: "no session b is listed".into() });
    assert_eq!(data.preview(&sid("b"), "b1"), Some(&Preview::Failed), "a failed ask stops waiting, and is not called missing");
    assert!(data.ask_previews(false).iter().all(|(s, _)| *s != sid("b")), "a previews answer alone never retries it");
    assert!(data.ask_previews(true).contains(&(sid("b"), vec!["b1".to_owned()])), "the next list or meta change asks again");
}

#[test]
fn a_missing_preview_is_asked_again_once_its_file_changes() {
    let mut data = Data::default();
    data.absorb(Event::Sessions(vec![row("a")]));
    data.absorb(Event::Meta { rev: 1, doc: marked(&[("a", &["a1"])]) });
    data.ask_previews(false);
    data.absorb(Event::MessagePreviews { session: sid("a"), previews: Vec::new() });
    assert_eq!(data.preview(&sid("a"), "a1"), Some(&Preview::Missing));
    data.absorb(Event::Sessions(vec![row("a")]));
    assert_eq!(data.preview(&sid("a"), "a1"), Some(&Preview::Missing), "an unchanged file still lacks it");
    let mut grown = row("a");
    grown.mtime_ms += 1;
    data.absorb(Event::Sessions(vec![grown]));
    assert_eq!(data.ask_previews(false), [(sid("a"), vec!["a1".to_owned()])]);
}

#[test]
fn a_meta_write_shows_at_once_and_only_the_last_answer_replaces_it() {
    use ccm_domain::backend::MetaCommand;
    let mut data = Data::default();
    data.sending_meta(MetaCommand::Load);
    data.absorb(Event::Meta { rev: 1, doc: MetaDoc::default() });
    let tags = |data: &Data| data.meta.sessions.get("s").map(|m| m.tags.clone()).unwrap_or_default();
    data.sending_meta(MetaCommand::SetTags { session: sid("s"), tags: vec!["a".into()] });
    assert_eq!(tags(&data), ["a"], "shown before the backend answers");
    data.sending_meta(MetaCommand::SetTags { session: sid("s"), tags: vec!["a".into(), "b".into()] });
    data.absorb(Event::Meta { rev: 2, doc: marked_tags(&["a"]) });
    assert_eq!(tags(&data), ["a", "b"], "the first answer does not undo the second edit");
    data.absorb(Event::Meta { rev: 3, doc: marked_tags(&["a", "b"]) });
    assert_eq!((tags(&data), data.meta_rev()), (vec!["a".to_owned(), "b".to_owned()], Some(3)));
}

fn marked_tags(tags: &[&str]) -> MetaDoc {
    let mut doc = MetaDoc::default();
    doc.sessions.insert("s".into(), SessionMeta { tags: tags.iter().map(|t| (*t).to_owned()).collect(), ..SessionMeta::default() });
    doc
}

#[test]
fn a_removed_bookmark_drops_its_preview() {
    let mut data = Data::default();
    data.absorb(Event::Sessions(vec![row("a")]));
    data.absorb(Event::Meta { rev: 1, doc: marked(&[("a", &["a1", "a2"])]) });
    data.ask_previews(false);
    data.absorb(Event::MessagePreviews { session: sid("a"), previews: vec![ready("a1"), ready("a2")] });
    let before = data.versions.previews;
    data.absorb(Event::Meta { rev: 2, doc: marked(&[("a", &["a2"])]) });
    assert_eq!(data.preview(&sid("a"), "a1"), None);
    assert!(data.preview(&sid("a"), "a2").is_some());
    assert!(data.versions.previews > before);
    assert_eq!(data.bookmarked().map(|(r, b)| (r.id.as_str(), b.len())).collect::<Vec<_>>(), [("a", 1)]);
}

#[test]
fn a_save_shows_at_once_and_only_the_last_answer_replaces_it() {
    let mut data = Data::default();
    data.absorb(Event::Settings(Config::default()));
    let with = |size: u32| {
        let mut config = Config::default();
        config.typography.font_size = size;
        config
    };
    data.saving(with(15));
    data.saving(with(16));
    let size = |d: &Data| d.settings.as_ref().map(|c| c.typography.font_size);
    assert_eq!(size(&data), Some(16), "the newest save shows before any answer");
    data.absorb(Event::Settings(with(15)));
    assert_eq!(size(&data), Some(16), "the first save's answer is stale by now");
    data.absorb(Event::Settings(with(16)));
    assert_eq!(size(&data), Some(16));
    data.saving(with(17));
    data.absorb(Event::Failed { what: super::SETTINGS_FAILURE.into(), error: "read-only".into() });
    data.absorb(Event::Settings(with(16)));
    assert_eq!(size(&data), Some(16), "after a failed save the stored settings, read again, win");
}

#[test]
fn a_provider_info_reaches_only_folds_standing_in() {
    use ccm_domain::backend::chat::{ChatEnvelope, ChatEvent, ChatInfo, ChatSnapshot};
    let mut data = Data::default();
    data.absorb(Event::Sessions(vec![row("cold"), row("own"), SessionRow { provider: Provider::Agy, ..row("agy") }]));
    let chat = |id: &str, seq: u64, event: ChatEvent| Event::Chat(ChatEnvelope { session: sid(id), host: 0, seq, event });
    let snapshot = || ChatEvent::Snapshot { snapshot: Box::new(ChatSnapshot::default()) };
    let reported = ChatInfo { version: Some("own".into()), ..ChatInfo::default() };
    for event in [chat("cold", 1, snapshot()), chat("agy", 1, snapshot()), chat("own", 1, ChatEvent::Info { info: reported.clone() })] {
        data.absorb(event);
    }
    let probed = ChatInfo { version: Some("probed".into()), ..ChatInfo::default() };
    let before = data.versions.chat;
    assert_eq!(data.absorb(Event::ProviderInfo { info: probed.clone() }), None);
    let info = |id: &str| data.chat_of(&sid(id)).and_then(|c| c.info.clone());
    assert_eq!((info("cold"), info("own"), info("agy")), (Some(probed), Some(reported), None));
    assert!(data.versions.chat > before, "the windows redraw the fold that changed");
}

fn retitled(data: &mut Data, session: &SessionId, ask: u64, title: Result<&str, TitleFailure>) {
    let title = title.map(str::to_owned);
    assert_eq!(data.absorb(Event::TitleRegenerated { session: session.clone(), ask, title }), None);
}

#[test]
fn a_regenerated_title_goes_out_as_the_alias_once_and_a_failure_stays_to_be_read() {
    let (mut data, s) = (Data::default(), sid("s"));
    data.asking_title(&s, 1);
    assert!(data.retitling(&s));
    retitled(&mut data, &s, 1, Ok("Postgres billing tables"));
    assert_eq!(data.take_named(), [(s.clone(), "Postgres billing tables".to_owned())]);
    assert_eq!(data.take_named(), Vec::new(), "named once");
    assert_eq!(data.retitle(&s), None, "and nothing is left out");

    data.asking_title(&s, 2);
    retitled(&mut data, &s, 2, Err(TitleFailure::TimedOut));
    assert_eq!(data.retitle(&s), Some(&Retitle::Failed("timed out".into())));
    assert!(!data.end_title(&sid("other"), true));
    data.asking_title(&s, 3);
    assert_eq!(data.retitle(&s), Some(&Retitle::Asking { ask: 3 }), "a retry replaces the failure");
    assert!(!data.end_title(&s, true), "the menu opening leaves one still out");
    retitled(&mut data, &s, 3, Err(TitleFailure::SignedOut));
    assert!(data.end_title(&s, true), "the menu opening reads the failure away");
    assert_eq!(data.retitle(&s), None);
}

#[test]
fn an_answer_for_an_ask_a_rename_a_delete_or_a_newer_ask_ended_is_dropped() {
    let (mut data, s) = (Data::default(), sid("s"));
    data.asking_title(&s, 1);
    data.sending_meta(MetaCommand::SetAlias { session: s.clone(), alias: Some("Mine".into()) });
    assert_eq!(data.retitle(&s), None, "the typed alias ends the ask");
    retitled(&mut data, &s, 1, Ok("Late"));
    assert_eq!(data.take_named(), Vec::new(), "its answer is dropped");
    assert_eq!(data.meta.sessions.get("s").and_then(|m| m.alias.as_deref()), Some("Mine"));

    data.asking_title(&s, 2);
    data.asking_title(&s, 3);
    retitled(&mut data, &s, 2, Ok("Older"));
    assert_eq!(data.take_named(), Vec::new(), "the older ask's answer is dropped");
    assert_eq!(data.retitle(&s), Some(&Retitle::Asking { ask: 3 }), "and the newer ask stands");

    data.absorb(Event::Deleted { sessions: vec![s.clone()], refused: Vec::new(), warnings: Vec::new() });
    assert_eq!(data.retitle(&s), None, "a delete clears it");
    retitled(&mut data, &s, 3, Err(TitleFailure::TimedOut));
    assert_eq!(data.retitle(&s), None, "and a late failure finds nothing to mark");

    let other = sid("o");
    data.sending_meta(MetaCommand::SetAlias { session: other.clone(), alias: Some("x".into()) });
    data.asking_title(&s, 4);
    data.absorb(Event::SessionRekeyed { from: s.clone(), to: sid("t") });
    retitled(&mut data, &sid("t"), 4, Ok("Followed"));
    assert_eq!(data.take_named(), [(sid("t"), "Followed".to_owned())], "a rekey carries the ask");
}

#[test]
fn a_title_answered_in_the_batch_that_deletes_its_session_is_never_stored() {
    let (mut data, s, kept) = (Data::default(), sid("s"), sid("k"));
    data.asking_title(&s, 1);
    data.asking_title(&kept, 2);
    retitled(&mut data, &s, 1, Ok("Gone"));
    retitled(&mut data, &kept, 2, Ok("Kept"));
    data.absorb(Event::Deleted { sessions: vec![s.clone()], refused: Vec::new(), warnings: Vec::new() });
    assert_eq!(data.take_named(), [(kept, "Kept".to_owned())], "no alias would recreate the deleted session's meta");

    data.asking_title(&s, 3);
    retitled(&mut data, &s, 3, Ok("Late"));
    data.sending_meta(MetaCommand::SetAlias { session: s.clone(), alias: Some("Mine".into()) });
    assert_eq!(data.take_named(), Vec::new(), "a typed alias in the same frame wins over one answered but not stored");
}

#[test]
fn this_macs_reconnect_ends_every_fetch_it_cut_off_so_a_hover_asks_again() {
    use ccm_domain::usage::UsageUpdate;
    let mut data = Data::default();
    for provider in Provider::ALL {
        data.absorb(Event::Usage { provider, update: UsageUpdate::Refreshing });
    }
    assert!(data.usage.stale(0).is_empty() && data.usage.refreshing(), "fetching: a hover asks nothing");
    let remote = ccm_domain::MachineId::Remote("8f0c6b8e-0000-4000-8000-000000000001".into());
    let payload = Box::new(ccm_domain::backend::wire::WireEvent(Event::Reattached { epoch_changed: false }));
    data.absorb(Event::MachineEvent { machine: remote, operation: None, payload });
    assert!(data.usage.refreshing(), "a remote's reconnect answers no fetch of This Mac's");
    let version = data.versions.usage;
    data.absorb(Event::Reattached { epoch_changed: false });
    assert!(!data.usage.refreshing(), "no provider stays refreshing");
    assert_eq!(data.usage.stale(0), Provider::ALL, "the next hover fetches every one again");
    assert!(data.versions.usage > version, "every window redraws");
}
