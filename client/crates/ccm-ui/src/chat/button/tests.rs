//! The composer buttons' roles, glyphs and placeholder for each turn, box and waiting card, the Interrupt and Queue
//! pills beside Steer, and the toolbar's context figure.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{HostPhase, RunState};

use super::*;
use crate::chat::card::Answering;

fn answering(ready: bool, label: &str) -> Answering {
    Answering { label: label.into(), placeholder: "Type your own answer…".into(), ready, parked: true }
}

#[test]
fn the_role_follows_the_turn_the_box_and_a_waiting_card() {
    assert_eq!(role(false, false, true, None), Role::Send);
    assert_eq!(role(false, true, true, None), Role::Send);
    assert_eq!(role(true, false, true, None), Role::Stop);
    assert_eq!(role(true, true, true, None), Role::Steer, "Enter steers where the CLI supports it");
    assert_eq!(role(true, true, false, None), Role::Queue, "an Agy before 1.5 falls back to Queue");
    assert_eq!(role(true, true, true, Some(&answering(true, "Deny"))), Role::Answer);
    assert_eq!(role(true, false, true, Some(&answering(false, "Answer"))), Role::Stop, "not ready: Stop");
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
    let steer = button(Role::Steer, true, None);
    assert_eq!(
        (steer.label.as_deref(), steer.glyph, steer.tooltip.as_str()),
        (Some("Steer"), Glyph::CornerDownLeft, "Steer the running reply (Enter)")
    );
    assert_eq!(steer.look, Look::Primary);
    let queue = button(Role::Queue, true, None);
    assert_eq!((queue.label.as_deref(), queue.glyph, queue.tooltip.as_str()), (Some("Queue"), Glyph::CornerDownLeft, "Queue (Enter)"));
    assert_eq!(queue.look, Look::Primary);
    let deny = answering(true, "Deny");
    let answer = button(Role::Answer, true, Some(&deny));
    assert_eq!((answer.label.as_deref(), answer.tooltip.as_str()), (Some("Deny"), "Deny (Enter)"));
}

#[test]
fn interrupt_and_queue_sit_beside_steer_labelled_wide_and_as_glyphs_narrow() {
    let roles = |b: &[Button]| b.iter().map(|b| b.role).collect::<Vec<_>>();
    let wide = beside(Role::Steer, false);
    assert_eq!(roles(&wide), [Role::Interrupt, Role::Queue]);
    fn shown(b: &Button) -> (Option<&str>, Option<&'static str>, Look) {
        (b.label.as_deref(), b.keys, b.look)
    }
    assert_eq!(shown(&wide[0]), (Some("Interrupt"), Some("⌃↵"), Look::Danger));
    assert_eq!(shown(&wide[1]), (Some("Queue"), Some("⌘↵"), Look::Ghost));
    let narrow = beside(Role::Steer, true);
    assert_eq!(narrow.iter().map(|b| (b.label.is_none(), b.glyph)).collect::<Vec<_>>(), [(true, Glyph::Zap), (true, Glyph::ListPlus)]);
    assert_eq!(narrow[0].tooltip, "Interrupt and send now (⌃Enter)", "the tooltip names what the glyph hides");
    assert_eq!(narrow[1].tooltip, "Queue behind the running reply (⌘Enter)");
    assert_eq!(roles(&beside(Role::Queue, false)), [Role::Interrupt], "an Agy before 1.5 cannot steer");
    for primary in [Role::Send, Role::Stop, Role::Answer] {
        assert!(beside(primary, false).is_empty(), "{primary:?} stands alone");
    }
}

#[test]
fn each_send_role_names_its_mode() {
    use ccm_domain::backend::chat::SendMode;
    assert_eq!(Role::Send.mode(), Some(SendMode::Steer));
    assert_eq!(Role::Steer.mode(), Some(SendMode::Steer));
    assert_eq!(Role::Queue.mode(), Some(SendMode::Queue));
    assert_eq!(Role::Interrupt.mode(), Some(SendMode::Interrupt));
    assert_eq!((Role::Stop.mode(), Role::Answer.mode()), (None, None));
}

#[test]
fn a_press_acts_on_the_role_it_began_on() {
    assert_eq!(pressed(Some(Role::Stop), Role::Steer), Role::Stop);
    assert_eq!(pressed(None, Role::Steer), Role::Steer);
}

#[test]
fn placeholders_name_who_answers_or_what_the_card_asks() {
    assert_eq!(placeholder(Provider::Claude, None), "Message Claude…");
    assert_eq!(placeholder(Provider::Agy, None), "Message Antigravity…");
    assert_eq!(placeholder(Provider::Codex, None), "Message Codex…");
    assert_eq!(placeholder(Provider::Claude, Some(&answering(false, "Answer"))), "Type your own answer…");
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
