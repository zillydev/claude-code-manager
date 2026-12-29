//! Global find's answers go back to the window that asked: a page by its query and number, a refusal (which names no
//! query) to the oldest find in flight. Settings saves build on each other before the backend answers. Each runs on a
//! `RealBackend` over the fixture root's two demo sessions, polled until its worker has answered.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ccm_core::persist::{ConfigDir, RecordingOpener};
use ccm_core::real::{AGY_HOME_REFUSAL, LoginEnv, RealBackend, RealConfig, agy_store};
use ccm_core::timing::poll_until;

use super::{Shared, Versions, WindowEvent};

const NEVER: Duration = Duration::from_secs(20);

fn real_with_clock(dir: &Path, clock: ccm_core::hosts::Clock) -> Arc<RealBackend> {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ccm-core/tests/fixtures");
    let config = RealConfig {
        claude_root: fixtures.join("claude"),
        claude_config_dir: Some(fixtures.join("claude")),
        agy_root: agy_store(&dir.join("agy-home")),
        codex_root: dir.join("codex"),
        opencode: Some(ccm_core::testkit::opencode::home(&dir.join("opencode"))),
        agy_home: Err(AGY_HOME_REFUSAL.to_owned()),
        config_dir: ConfigDir::new(dir.join("config")),
        cache_dir: None,
        open_cache: None,
        claude_binary: Some("/usr/bin/false".into()),
        home: Some(dir.to_path_buf()),
        login_env: Arc::new(LoginEnv::with_path(None)),
        opener: Arc::new(RecordingOpener::new()),
        dev_build: false,
        local_offset: Arc::new(|_| 0),
        clock,
        poll_interval: None,
        shims: None,
        live: None,
    };
    Arc::new(RealBackend::new(config).unwrap_or_else(|e| panic!("backend: {e}")))
}

/// A `RealBackend` reading the fixture root's `claude/projects` (one session says "flaky"), its config in `dir`, with no
/// timers and no CLI.
fn real(dir: &Path) -> Arc<RealBackend> {
    real_with_clock(dir, Arc::new(|| 0))
}

fn shared_on(dir: &Path) -> Arc<Shared> {
    Shared::new(real(dir), no_draw)
}

fn temp() -> tempfile::TempDir {
    tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"))
}

#[test]
fn each_find_answer_reaches_the_window_that_asked() {
    let dir = temp();
    let shared = shared_on(dir.path());
    let (a, b) = (shared.open_window("main", None), shared.open_window("window", None));
    shared.global_find(&a, "before:someday".into(), 0);
    shared.global_find(&b, "flaky".into(), 0);
    shared.global_find(&a, "flaky".into(), 0);
    let (mut to_a, mut to_b) = (Vec::new(), Vec::new());
    let answered = poll_until(NEVER, || {
        shared.absorb();
        to_a.extend(shared.take_inbox(&a));
        to_b.extend(shared.take_inbox(&b));
        to_a.len() >= 2 && !to_b.is_empty()
    });
    assert!(answered, "every find answered: {to_a:?} {to_b:?}");
    assert!(
        matches!(&to_a[..], [WindowEvent::FindRefused(errors), WindowEvent::FindResults(page)]
        if errors.len() == 1 && page.query == "flaky"),
        "{to_a:?}"
    );
    assert!(matches!(&to_b[..], [WindowEvent::FindResults(page)] if page.hits.len() == 1), "{to_b:?}");
    shared.absorb();
    assert!(shared.take_inbox(&a).is_empty() && shared.take_inbox(&b).is_empty(), "every find was answered once");
}

#[test]
fn a_second_save_before_the_first_is_answered_keeps_both_edits() {
    let dir = temp();
    let shared = shared_on(dir.path());
    let saved = dir.path().join("config/config.json");
    shared.save_settings(|c| c.sessions.agy.sandbox = true);
    assert!(!saved.exists(), "nothing is saved before the settings load");
    shared.load_once();
    let loaded = poll_until(NEVER, || {
        shared.absorb();
        shared.data_since(Versions::default()).is_some_and(|d| d.settings.is_some())
    });
    assert!(loaded, "the settings load");
    shared.save_settings(|c| c.sessions.agy.binary_path = "/opt/agy".into());
    shared.save_settings(|c| c.sessions.agy.sandbox = true);
    let both =
        |c: &ccm_domain::backend::settings::Config| (c.sessions.agy.binary_path.as_str(), c.sessions.agy.sandbox) == ("/opt/agy", true);
    let stands = poll_until(NEVER, || {
        shared.absorb();
        shared.data_since(Versions::default()).and_then(|d| d.settings.clone()).is_some_and(|c| both(&c))
    });
    assert!(stands, "both answers in, the last one stands");
    let on_disk = || -> Option<ccm_domain::backend::settings::Config> { serde_json::from_str(&std::fs::read_to_string(&saved).ok()?).ok() };
    let written = poll_until(NEVER, || on_disk().is_some_and(|c| both(&c)));
    assert!(written, "the second save carried the first's edit: {:?}", on_disk());
}

#[test]
fn a_session_shown_in_one_window_wakes_the_others_to_read_it_as_read() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = temp();
    let shared = shared_on(dir.path());
    let (a, b) = (shared.open_window("main", None), shared.open_window("window", None));
    let woken = |key| {
        let count = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&count);
        shared.set_waker(
            key,
            Arc::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
            }),
        );
        count
    };
    let (wakes_a, wakes_b) = (woken(&a), woken(&b));
    let session = ccm_domain::SessionId::new("s").unwrap_or_else(|e| panic!("{e}"));
    shared.viewed(&a, &session, 10);
    assert_eq!((wakes_a.load(Ordering::SeqCst), wakes_b.load(Ordering::SeqCst)), (0, 1), "the other window redraws");
    shared.viewed(&b, &session, 10);
    assert_eq!(wakes_a.load(Ordering::SeqCst), 0, "seen that far already: nothing to redraw");
}

fn no_draw(_: crate::state::capture::Job) -> Result<rune::ClipboardImage, String> {
    Err("no pictures here".to_owned())
}

fn sid(raw: &str) -> ccm_domain::SessionId {
    ccm_domain::SessionId::new(raw).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn a_window_still_showing_a_renamed_session_keeps_its_handed_back_texts_from_the_draft() {
    use crate::state::catalog::Handed;
    let dir = temp();
    let shared = shared_on(dir.path());
    let a = shared.open_window("main", None);
    let (from, to) = (sid("minted"), sid("renamed"));
    shared.showing(&a, Some(from.clone()));
    {
        let mut catalog = super::lock(&shared.catalog);
        Arc::make_mut(&mut catalog.rekeyed).insert(from, to.clone());
        catalog.chat_mut(&to).unclaimed.push(Handed { text: "held".into(), images: Vec::new(), to: Some(a) });
    }
    shared.chat_absorbed();
    let catalog = super::lock(&shared.catalog);
    assert_eq!(catalog.chat_of(&to).map(|c| c.unclaimed_texts()), Some(vec!["held".to_owned()]), "the window takes it once it follows");
    assert_eq!(catalog.composer.draft(to.as_str()), "", "never merged into a draft the window's box then overwrites");
}

#[test]
fn a_session_no_window_shows_lets_go_of_its_ended_turns() {
    use ccm_domain::backend::chat::{ChatEvent, PromptId, PromptStage};
    let dir = temp();
    let shared = shared_on(dir.path());
    let a = shared.open_window("main", None);
    let (shown, background) = (sid("shown"), sid("background"));
    shared.showing(&a, Some(shown.clone()));
    {
        let mut catalog = super::lock(&shared.catalog);
        for id in [&shown, &background] {
            let live = &mut catalog.chat_mut(id).live;
            live.sent(PromptId("p".into()), "go".into(), Vec::new(), false);
            live.apply(&ChatEvent::Prompt { prompt: PromptId("p".into()), stage: PromptStage::Started });
            live.apply(&ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None });
        }
    }
    shared.chat_absorbed();
    let catalog = super::lock(&shared.catalog);
    let held = |id| catalog.chat_of(id).map(|c| c.live.prompts().len());
    assert_eq!((held(&shown), held(&background)), (Some(1), Some(0)), "the shown one hands over through its transcript");
}

/// A start screen's ultracode Off (or a ⌘↵ default saved with it off) reaches the host, so it overrides a CLI setting that
/// turns ultracode on; Agy is never told one.
#[test]
fn a_replayed_pick_sends_claudes_ultracode_off_and_never_agys() {
    use ccm_domain::Provider;
    use ccm_domain::backend::chat::ChatCommand;
    use ccm_domain::backend::composer::Pick;

    let off = Pick { model: Some("opus".into()), effort: Some("high".into()), ultracode: Some(false), fast: None, at_ms: 0 };
    let sent = super::chat::replay(&off, Provider::Claude);
    assert_eq!(sent.last(), Some(&ChatCommand::SetUltracode { on: false }), "{sent:?}");
    let unset = super::chat::replay(&Pick { ultracode: None, ..off.clone() }, Provider::Claude);
    assert!(!unset.iter().any(|c| matches!(c, ChatCommand::SetUltracode { .. })), "unchosen: the CLI's own: {unset:?}");
    let agy = super::chat::replay(&off, Provider::Agy);
    assert!(!agy.iter().any(|c| matches!(c, ChatCommand::SetUltracode { .. })), "{agy:?}");
}

#[test]
fn a_title_answered_after_a_delete_is_sent_and_before_it_is_answered_writes_no_alias() {
    use ccm_domain::backend::chat::{ChatEnvelope, ChatEvent};
    use ccm_domain::{Event, SessionId};

    let dir = temp();
    let shared = shared_on(dir.path());
    // Unlisted ids, so the backend refuses the delete and the fixtures stay; only the window's side is under test.
    let (manual, fork) = (SessionId::new("bbbbbbbb-0000-4000-8000-00000000000a"), SessionId::new("bbbbbbbb-0000-4000-8000-00000000000b"));
    let (manual, fork) = (manual.unwrap_or_else(|e| panic!("{e}")), fork.unwrap_or_else(|e| panic!("{e}")));
    shared.fold(vec![Event::Forked { from: manual.clone(), ask: 1, made: Ok(fork.clone()) }]);
    let turn_end = ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None };
    shared.fold(vec![Event::Chat(ChatEnvelope { session: fork.clone(), host: 0, seq: 1, event: turn_end })]);
    assert!(super::lock(&shared.catalog).retitle(&fork).is_none(), "only HostEngine schedules fork titles");
    shared.regenerate_title(manual.clone());
    let asked = match super::lock(&shared.catalog).retitle(&manual) {
        Some(super::super::catalog::Retitle::Asking { ask, .. }) => *ask,
        other => panic!("the manual ask is out: {other:?}"),
    };

    shared.delete(vec![manual.clone(), fork.clone()]);
    shared.fold(vec![Event::TitleRegenerated { session: manual.clone(), ask: asked, title: Ok("Late manual".into()) }]);
    let catalog = super::lock(&shared.catalog);
    for id in [&manual, &fork] {
        assert_eq!(catalog.meta.sessions.get(id.as_str()).and_then(|m| m.alias.clone()), None, "no SetAlias went out for {id}");
        assert_eq!(catalog.retitle(id), None, "{id}'s ask ended with the delete's send");
    }
}

#[test]
fn a_queued_prompt_is_not_asked_back_of_a_machine_that_is_away() {
    use ccm_domain::backend::chat::{ChatEnvelope, ChatEvent, PromptId, PromptStage};
    use ccm_domain::{Event, MachineId, SessionId, SessionKey, WindowKey};

    let dir = temp();
    let shared = shared_on(dir.path());
    let session = SessionId::new("bbbbbbbb-0000-4000-8000-00000000000c").unwrap_or_else(|e| panic!("{e}"));
    let prompt = PromptId("p1".into());
    let Some(window) = WindowKey::parse("main#1") else { panic!("a key") };
    super::lock(&shared.catalog).locate(&SessionKey { machine: MachineId::Remote("box".into()), id: session.clone() });
    super::lock(&shared.catalog).chat_mut(&session).live.sent(prompt.clone(), "later".into(), Vec::new(), true);
    let queued = [
        ChatEvent::Prompt { prompt: prompt.clone(), stage: PromptStage::Queued },
        ChatEvent::Withdrawable { prompts: vec![prompt.clone()], waiting: 1 },
    ];
    let said = queued.into_iter().zip(1..).map(|(event, seq)| Event::Chat(ChatEnvelope { session: session.clone(), host: 0, seq, event }));
    shared.fold(said.collect());

    assert!(!shared.take_back(&session, &window, &prompt, true));
    let catalog = super::lock(&shared.catalog);
    let chat = catalog.chat_of(&session).unwrap_or_else(|| panic!("folded"));
    assert_eq!(chat.withdrawable(), [prompt], "its row stays live for when the machine is back");
    assert!(chat.line.as_ref().is_some_and(|(_, line)| line.contains("is not connected")), "{:?}", chat.line);
}

#[test]
fn quit_runs_once_after_every_mounted_window_flushes() {
    let dir = temp();
    let shared = shared_on(dir.path());
    let a = shared.open_window("main", None);
    let b = shared.open_window("second", None);
    for key in [&a, &b] {
        shared.set_waker(key, Arc::new(std::thread::yield_now));
    }
    assert!(!shared.last_flush(&a));
    assert!(!shared.last_flush(&a));
    assert!(shared.last_flush(&b));
    shared.close_window(&a);
    shared.close_window(&b);
    assert!(!shared.last_flush(&b));
}

#[test]
fn restored_sibling_focus_is_suppressed_until_placement_and_refocus_settle() {
    use std::sync::atomic::{AtomicI64, Ordering};
    let clock = Arc::new(AtomicI64::new(10_000));
    let ticks = Arc::clone(&clock);
    let dir = temp();
    let shared = Shared::new(real_with_clock(dir.path(), Arc::new(move || ticks.load(Ordering::Relaxed))), no_draw);
    let main = shared.open_window("main", None);
    let sib1 = shared.open_window("window", None);
    let sib2 = shared.open_window("window", None);
    let sib3 = shared.open_window("window", None);
    shared.begin_restoring_focus(&sib1);
    shared.begin_restoring_focus(&sib2);
    shared.begin_restoring_focus(&sib3);

    // While placing, synthetic focus/blur on siblings is ignored, and main focusing does not release placing siblings.
    assert!(!shared.accept_focus(&sib1, true));
    assert!(!shared.accept_focus(&sib1, false));
    assert!(shared.accept_focus(&main, true));
    assert!(!shared.accept_focus(&sib1, true), "main focusing while placing never clears Placing");

    // Placement ends: queued focus within settle window is still suppressed until blur, main focus, or timeout.
    shared.finish_relaunch_placement(&main);
    assert_eq!(shared.focus_asked(), Some(main.clone()));
    assert!(!shared.accept_focus(&sib1, true), "queued focus right after placement is suppressed");
    assert!(!shared.accept_focus(&sib2, true), "sib2 is also still settling");
    assert!(!shared.accept_focus(&sib1, false), "blur clears Settling on sib1");
    assert!(!shared.accept_focus(&sib2, true), "sib1 blurring does not release sib2 yet");

    // main regaining focus after placement clears Settling on remaining siblings immediately.
    assert!(shared.accept_focus(&main, true));
    assert!(shared.accept_focus(&sib1, true), "user focus after blur is accepted");
    assert!(shared.accept_focus(&sib2, true), "sib2 cleared once main regained focus");

    // A sibling that never stole focus (no blur, no main refocus) accepts real focus once the settle window passes.
    shared.begin_restoring_focus(&sib3);
    shared.finish_relaunch_placement(&main);
    assert!(!shared.accept_focus(&sib3, true));
    clock.fetch_add(super::RELAUNCH_FOCUS_SETTLE_MS, Ordering::Relaxed);
    assert!(shared.accept_focus(&sib3, true), "user focus after settle window is accepted");
}
