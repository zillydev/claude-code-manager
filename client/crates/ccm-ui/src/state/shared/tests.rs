//! Global find's answers go back to the window that asked: a page by its query and number, a refusal (which names no
//! query) to the oldest find in flight. Settings saves build on each other before the backend answers.

use std::sync::Arc;

use ccm_core::{Backend, Command, FakeBackend};

use super::{Shared, Versions, WindowEvent};

#[test]
fn each_find_answer_reaches_the_window_that_asked() {
    let shared = Shared::new(Arc::new(FakeBackend::scenario("inbox").unwrap_or_else(|| panic!("inbox"))), no_draw);
    let (a, b) = (shared.open_window("main", None), shared.open_window("window", None));
    shared.global_find(&a, "before:someday".into(), 0);
    shared.global_find(&b, "cookie".into(), 0);
    shared.global_find(&a, "cookie".into(), 0);
    shared.absorb();
    let (to_a, to_b) = (shared.take_inbox(&a), shared.take_inbox(&b));
    assert!(
        matches!(&to_a[..], [WindowEvent::FindRefused(errors), WindowEvent::FindResults(page)]
        if errors.len() == 1 && page.query == "cookie"),
        "{to_a:?}"
    );
    assert!(matches!(&to_b[..], [WindowEvent::FindResults(page)] if page.hits.len() == 1), "{to_b:?}");
    shared.absorb();
    assert!(shared.take_inbox(&a).is_empty(), "every find was answered once");
}

#[test]
fn a_second_save_before_the_first_is_answered_keeps_both_edits() {
    let backend = Arc::new(FakeBackend::new());
    let shared = Shared::new(Arc::clone(&backend) as Arc<dyn Backend>, no_draw);
    shared.save_settings(|c| c.sessions.agy.sandbox = true);
    assert!(backend.sent().is_empty(), "nothing is saved before the settings load");
    shared.load_once();
    shared.absorb();
    shared.save_settings(|c| c.sessions.agy.binary_path = "/opt/agy".into());
    shared.save_settings(|c| c.sessions.agy.sandbox = true);
    let saves: Vec<_> = backend.sent().into_iter().filter_map(|c| if let Command::SaveSettings(c) = c { Some(c) } else { None }).collect();
    let [_, second] = &saves[..] else { panic!("two saves: {saves:?}") };
    assert_eq!((second.sessions.agy.binary_path.as_str(), second.sessions.agy.sandbox), ("/opt/agy", true));
    shared.absorb();
    let Some(data) = shared.data_since(Versions::default()) else { panic!("the catalog changed") };
    assert_eq!(data.settings.as_deref(), Some(second), "both answers in, the last one stands");
}

#[test]
fn a_session_shown_in_one_window_wakes_the_others_to_read_it_as_read() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let shared = Shared::new(Arc::new(FakeBackend::new()), no_draw);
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
