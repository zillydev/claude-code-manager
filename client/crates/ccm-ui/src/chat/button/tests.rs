//! The composer button's role, glyph and placeholder for each turn, box and waiting card, with Agy's Steer, and the
//! toolbar's context figure.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{HostPhase, RunState};

use super::*;
use crate::chat::card::Answering;

fn answering(ready: bool, label: &str) -> Answering {
    Answering { label: label.into(), placeholder: "Type your own answer…".into(), ready }
}

#[test]
fn the_role_follows_the_turn_the_box_and_a_waiting_card() {
    assert_eq!(role(false, false, None, false), Role::Send);
    assert_eq!(role(false, true, None, false), Role::Send);
    assert_eq!(role(true, false, None, false), Role::Stop);
    assert_eq!(role(true, true, None, false), Role::Queue);
    assert_eq!(role(true, true, None, true), Role::Steer, "Agy from 1.5 steers");
    assert_eq!(role(true, false, None, true), Role::Stop);
    assert_eq!(role(true, true, Some(&answering(true, "Deny")), false), Role::Answer);
    assert_eq!(role(true, false, Some(&answering(false, "Answer")), false), Role::Stop, "not ready: Stop");
    assert!(running(HostPhase::Starting, RunState::Idle), "a starting host runs");
    assert!(running(HostPhase::Live, RunState::RequiresAction));
    assert!(!running(HostPhase::Live, RunState::Idle));
}

#[test]
fn each_role_draws_its_glyph_label_and_tooltip() {
    let send = button(Role::Send, false, None);
    assert_eq!((send.label.as_deref(), send.glyph, send.tooltip.as_str(), send.enabled), (None, Glyph::ArrowUp, "Send (Enter)", false));
    assert!(button(Role::Send, true, None).enabled);
    let stop = button(Role::Stop, false, None);
    assert_eq!((stop.glyph, stop.tooltip.as_str(), stop.enabled), (Glyph::Square, "Stop (Esc)", true));
    let queue = button(Role::Queue, true, None);
    assert_eq!((queue.label.as_deref(), queue.glyph, queue.tooltip.as_str()), (Some("Queue"), Glyph::CornerDownLeft, "Queue (Enter)"));
    assert_eq!(button(Role::Steer, true, None).tooltip, "Steer (Enter)");
    let deny = answering(true, "Deny");
    let answer = button(Role::Answer, true, Some(&deny));
    assert_eq!((answer.label.as_deref(), answer.tooltip.as_str()), (Some("Deny"), "Deny (Enter)"));
}

#[test]
fn a_press_acts_on_the_role_it_began_on() {
    assert_eq!(pressed(Some(Role::Stop), Role::Queue), Role::Stop);
    assert_eq!(pressed(None, Role::Queue), Role::Queue);
}

#[test]
fn placeholders_name_who_answers_and_what_a_send_does() {
    assert_eq!(placeholder(Provider::Claude, false, false, None), "Message Claude…");
    assert_eq!(placeholder(Provider::Claude, true, false, None), "Message Claude — it will be queued…");
    assert_eq!(placeholder(Provider::Agy, false, true, None), "Message Antigravity…");
    assert_eq!(placeholder(Provider::Agy, true, true, None), "Message Antigravity — it will steer the reply…");
    assert_eq!(placeholder(Provider::Agy, true, false, None), "Message Antigravity — it will be queued…", "an older Agy holds it");
    assert_eq!(placeholder(Provider::Claude, true, false, Some(&answering(false, "Answer"))), "Type your own answer…");
}

#[test]
fn the_context_figure_is_compact_and_never_a_share() {
    assert_eq!(context_label(347_000, false), "347k context");
    assert_eq!(context_label(24_300, true), "24k", "a narrow pane keeps the figure");
    for n in [950, 1_000, 1_234, 9_999, 177_977, 999_999, 1_500_000, 2_000_000, u64::MAX] {
        let figure = ccm_domain::details::compact_tokens(n);
        assert_eq!(context_label(n, true), figure);
        assert_eq!(context_label(n, false), format!("{figure} context"));
    }
}
