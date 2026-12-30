//! A prompt typed in a second window reaches the host another window started, and that window becomes the host's home
//! (the window `session-status.json` badges it on); only showing the session there never moves it.

use ccm_domain::SessionId;
use ccm_domain::SessionState::Running;
use ccm_ui::WindowShell;
use rune::Runtime;

use super::{HOSTED, PROMPT, enter, on_wire, sent};
use crate::support::{Replay, Seed, click, type_text};

/// The home window `session`'s host has, as the backend last told `rt`.
fn home(rt: &Runtime<WindowShell>, session: &SessionId) -> Option<String> {
    rt.state.session().activity(session).and_then(|a| a.window.clone())
}

#[test]
fn a_prompt_from_a_second_window_reaches_the_running_host_and_moves_its_home_there() {
    let mut app = sent(Seed::new(), Replay::new("claude-wire/queue-withdraw"), "Count to three hundred.", Running);
    let (s, main) = (app.sid(HOSTED), app.rt.state.key().to_string());
    assert_eq!(home(&app.rt, &s), Some(main.clone()), "the window that sent first is home");
    let (key, mut other) = app.second_window(Some(app.sid(HOSTED)));
    app.pump_with(&mut [&mut other], "the second window's box", |_, o| o[0].find("composer").is_some());
    assert_eq!(home(&other, &s), Some(main), "showing it in the second window leaves its home");

    click(&mut other, "composer");
    type_text(&mut other, "Then the docs.");
    enter(&mut other);
    let there = key.to_string();
    app.pump_with(&mut [&mut other], "the host's home moved", |rt, _| home(rt, &s).as_deref() == Some(there.as_str()));
    assert_eq!(on_wire(&mut app, HOSTED, PROMPT), 2, "both windows' prompts reached the one CLI: {}", app.wire(HOSTED));
    assert!(other.state.session().chat.draft.text.is_empty(), "nothing came back to the second window's box");
}
