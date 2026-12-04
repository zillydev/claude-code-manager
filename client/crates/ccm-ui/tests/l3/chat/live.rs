//! The transcript's live tail: a sent prompt draws at once under the key its settled row will have, a reply that
//! continues the file's last turn draws inside that turn's row, a delta moves only that row's revision (the list's
//! version and the settled rows stay), and once the file holds it all the settled rows take over: nothing is drawn
//! twice and nothing remounts.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_core::fake::hooks::{LIVE, SETTLE, STREAM};
use ccm_domain::backend::chat::{ChatCommand, ChatEvent};
use ccm_ui::State;
use ccm_ui::state::transcript::live::LiveRow;
use ccm_ui::state::transcript::{Row, RowKind};
use rune::Runtime;

use super::{chats, enter, hosted, parked, settled, show};
use crate::support::{runtime_on, settle, sid, type_text};
use crate::transcript::first_idle;

fn keys(rows: &[Row]) -> Vec<String> {
    rows.iter().map(|r| r.key.clone()).collect()
}

fn no_key_twice(rt: &Runtime<State>) {
    let tv = rt.state.transcript_view();
    let settled = keys(tv.rows());
    for key in keys(tv.live_rows()) {
        assert!(!settled.contains(&key), "{key} drawn twice");
    }
}

#[test]
fn a_sent_prompt_draws_at_once_under_the_key_its_settled_row_takes() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = sid(first_idle());
    backend.hooks().hold(&id, LIVE);
    show(&mut rt, &id);
    type_text(&mut rt, "What changed?");
    enter(&mut rt);
    let Some(prompt) =
        chats(&backend).into_iter().find_map(|(_, c)| if let ChatCommand::Send { prompt, .. } = c { Some(prompt) } else { None })
    else {
        panic!("sent")
    };
    let key = format!("turn:{}", prompt.0);
    let tv = rt.state.transcript_view();
    let row = tv.live_rows().iter().find(|r| r.key == key);
    assert!(
        matches!(row.map(|r| &r.kind), Some(RowKind::Live(LiveRow::Prompt { text })) if text == "What changed?"),
        "{:?}",
        keys(tv.live_rows())
    );
    assert_eq!(tv.count(), tv.rows().len() + tv.live_rows().len());
    backend.hooks().release(&id, LIVE);
    settled(&backend, &mut rt, &id);
    settle(&mut rt);
    let tv = rt.state.transcript_view();
    assert!(keys(tv.rows()).contains(&key), "the settled prompt keeps the live row's key: {:?}", keys(tv.rows()));
    assert!(tv.live_rows().is_empty(), "{:?}", keys(tv.live_rows()));
}

#[test]
fn a_streamed_reply_grows_inside_the_last_turns_row_and_hands_over_without_a_rebuild() {
    let Some(backend) = FakeBackend::scenario("claude-streaming").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    let tv = rt.state.transcript_view();
    let Some(last) = tv.rows().last().map(|r| r.key.clone()) else { panic!("rows") };
    let Some(before) = tv.extension(&last).cloned() else { panic!("the reply continues {last}") };
    no_key_twice(&rt);
    let (version, rows) = (tv.version(), tv.rows().to_vec());

    backend.hooks().hold(&id, SETTLE);
    backend.hooks().release(&id, &format!("{STREAM}-2"));
    parked(&backend, &mut rt, &id, SETTLE);
    let tv = rt.state.transcript_view();
    let Some(after) = tv.extension(&last) else { panic!("still streaming into {last}") };
    assert!(after.blocks.iter().map(|b| b.text.len()).sum::<usize>() > before.blocks.iter().map(|b| b.text.len()).sum::<usize>());
    assert_ne!(after.rev, before.rev, "the delta moved the extension's revision");
    assert_eq!((tv.version(), tv.rows()), (version, rows.as_slice()), "the list and the settled rows stay as they were");

    backend.hooks().release(&id, SETTLE);
    settled(&backend, &mut rt, &id);
    settle(&mut rt);
    let tv = rt.state.transcript_view();
    assert!(tv.extension(&last).is_none() && tv.live_rows().is_empty(), "the file holds it all");
    no_key_twice(&rt);
}

#[test]
fn another_sessions_stream_runs_no_view_in_a_window_showing_a_quiet_one() {
    let Some(backend) = FakeBackend::scenario("claude-streaming").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let busy = hosted(&rt);
    let Some(quiet) = rt.state.rows().iter().map(|r| r.id.clone()).find(|id| *id != busy) else { panic!("a second session") };
    show(&mut rt, &quiet);
    settle(&mut rt);
    let rev = |rt: &Runtime<State>| rt.state.shared().chat_now(&busy).map_or(0, |c| c.rev);
    let Some(block) = rt.state.shared().chat_now(&busy).and_then(|c| c.live.blocks().iter().rfind(|b| !b.done).cloned()) else {
        panic!("{busy} streams a block")
    };
    let views = rt.state.view_stats.views();
    for n in 0..5 {
        let was = rev(&rt);
        let delta = ChatEvent::Delta { message_id: block.message_id.clone(), index: block.index, text: format!(" more {n}") };
        assert!(backend.hooks().inject_event(&busy, delta), "{busy}'s driver is running");
        // The host folds it on its own thread: frames until it lands, never a sleep.
        for _ in 0..10_000 {
            if rev(&rt) != was {
                break;
            }
            rt.frame(0.0);
        }
        assert_ne!(rev(&rt), was, "delta {n} reached the fold");
        rt.frame(0.0);
    }
    assert_eq!(rt.state.view_stats.views(), views, "the other session's deltas ran this window's view");
}
