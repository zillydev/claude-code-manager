//! The composer buttons' roles, glyphs and placeholder for each turn, box and waiting card, the Interrupt and Steer
//! pills beside Queue, and the toolbar's context figure.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{HostPhase, RunState};

use super::*;
use crate::chat::card::Answering;

fn answering(ready: bool, label: &str) -> Answering {
    Answering { label: label.into(), placeholder: "Type your own answer…".into(), ready }
}

#[test]
fn the_role_follows_the_turn_the_box_and_a_waiting_card() {
    assert_eq!(role(false, false, None), Role::Send);
    assert_eq!(role(false, true, None), Role::Send);
    assert_eq!(role(true, false, None), Role::Stop);
    assert_eq!(role(true, true, None), Role::Queue, "Enter queues on every CLI");
    assert_eq!(role(true, true, Some(&answering(true, "Deny"))), Role::Answer);
    assert_eq!(role(true, false, Some(&answering(false, "Answer"))), Role::Stop, "not ready: Stop");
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
    assert_eq!(queue.look, Look::Primary);
    assert_eq!(button(Role::Steer, true, None).tooltip, "Steer the running reply (⌘Enter)");
    let deny = answering(true, "Deny");
    let answer = button(Role::Answer, true, Some(&deny));
    assert_eq!((answer.label.as_deref(), answer.tooltip.as_str()), (Some("Deny"), "Deny (Enter)"));
}

#[test]
fn interrupt_and_steer_sit_beside_queue_labelled_wide_and_as_glyphs_narrow() {
    let roles = |b: &[Button]| b.iter().map(|b| b.role).collect::<Vec<_>>();
    let wide = beside(Role::Queue, true, false);
    assert_eq!(roles(&wide), [Role::Interrupt, Role::Steer]);
    fn shown(b: &Button) -> (Option<&str>, Option<&'static str>, Look) {
        (b.label.as_deref(), b.keys, b.look)
    }
    assert_eq!(shown(&wide[0]), (Some("Interrupt"), Some("⌃↵"), Look::Danger));
    assert_eq!(shown(&wide[1]), (Some("Steer"), Some("⌘↵"), Look::Ghost));
    let narrow = beside(Role::Queue, true, true);
    assert_eq!(narrow.iter().map(|b| (b.label.is_none(), b.glyph)).collect::<Vec<_>>(), [(true, Glyph::Zap), (true, Glyph::TurnRight)]);
    assert_eq!(narrow[0].tooltip, "Interrupt and send now (⌃Enter)", "the tooltip names what the glyph hides");
    assert_eq!(roles(&beside(Role::Queue, false, false)), [Role::Interrupt], "an Agy before 1.5 cannot steer");
    for primary in [Role::Send, Role::Stop, Role::Answer] {
        assert!(beside(primary, true, false).is_empty(), "{primary:?} stands alone");
    }
}

#[test]
fn each_send_role_names_its_mode() {
    use ccm_domain::backend::chat::SendMode;
    assert_eq!(Role::Send.mode(), Some(SendMode::Queue));
    assert_eq!(Role::Queue.mode(), Some(SendMode::Queue));
    assert_eq!(Role::Steer.mode(), Some(SendMode::Steer));
    assert_eq!(Role::Interrupt.mode(), Some(SendMode::Interrupt));
    assert_eq!((Role::Stop.mode(), Role::Answer.mode()), (None, None));
}

#[test]
fn a_press_acts_on_the_role_it_began_on() {
    assert_eq!(pressed(Some(Role::Stop), Role::Queue), Role::Stop);
    assert_eq!(pressed(None, Role::Queue), Role::Queue);
}

#[test]
fn placeholders_name_who_answers_and_what_a_send_does() {
    assert_eq!(placeholder(Provider::Claude, false, None), "Message Claude…");
    assert_eq!(placeholder(Provider::Claude, true, None), "Message Claude — Enter queues…");
    assert_eq!(placeholder(Provider::Agy, false, None), "Message Antigravity…");
    assert_eq!(placeholder(Provider::Codex, true, None), "Message Codex — Enter queues…", "the same on every CLI");
    assert_eq!(placeholder(Provider::Claude, true, Some(&answering(false, "Answer"))), "Type your own answer…");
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
