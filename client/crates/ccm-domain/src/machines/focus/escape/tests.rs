use proptest::prelude::*;

use super::*;

fn modal(id: u64) -> Overlay {
    Overlay { kind: OverlayKind::Modal, id }
}

fn menu(id: u64) -> Overlay {
    Overlay { kind: OverlayKind::Menu, id }
}

fn running() -> EscSnapshot {
    EscSnapshot { turn: TurnActivity::Running, ..EscSnapshot::default() }
}

#[test]
fn the_newest_overlay_closes_first() {
    let mut s = running();
    s.overlays = vec![menu(1), modal(2)];
    assert_eq!(resolve_escape(&s), EscAction::CloseModal(2));
    s.overlays = vec![modal(2), menu(3)];
    assert_eq!(resolve_escape(&s), EscAction::CloseMenu(3), "a dropdown inside a modal closes before the modal");
}

#[test]
fn a_sidebar_selection_clears_before_a_running_turn_stops() {
    let mut s = EscSnapshot { overlays: vec![Overlay { kind: OverlayKind::Selection, id: 4 }], focus: KeyFocus::Composer, ..running() };
    assert_eq!((escape_layer(&s), resolve_escape(&s)), (Some(EscLayer::Selection), EscAction::ClearSelection(4)));
    s.overlays.push(menu(5));
    assert_eq!(resolve_escape(&s), EscAction::CloseMenu(5), "a menu opened over the selection closes first");
}

#[test]
fn an_overlay_wins_over_everything_below_it() {
    let s = EscSnapshot {
        overlays: vec![menu(7)],
        find_open: true,
        card_shown: true,
        focus: KeyFocus::FindField,
        turn: TurnActivity::AwaitingInput,
        ..EscSnapshot::default()
    };
    assert_eq!((escape_layer(&s), resolve_escape(&s)), (Some(EscLayer::Menu), EscAction::CloseMenu(7)));
}

#[test]
fn the_find_bar_takes_esc_only_from_its_field() {
    let mut s = EscSnapshot { find_open: true, focus: KeyFocus::FindField, ..running() };
    assert_eq!(resolve_escape(&s), EscAction::CloseFind);
    s.focus = KeyFocus::Composer;
    assert_eq!(resolve_escape(&s), EscAction::Stop, "Esc in the composer stops the reply with the bar open");
    s.find_open = false;
    s.focus = KeyFocus::FindField;
    assert_eq!(resolve_escape(&s), EscAction::Stop, "a closed bar's stale focus takes nothing");
}

#[test]
fn a_card_inside_a_turn_is_stopped_and_an_idle_one_falls_through() {
    let mut s = EscSnapshot { card_shown: true, focus: KeyFocus::Dock, turn: TurnActivity::AwaitingInput, ..EscSnapshot::default() };
    assert_eq!((escape_layer(&s), resolve_escape(&s)), (Some(EscLayer::RequestCard), EscAction::Stop));
    s.turn = TurnActivity::Idle;
    assert_eq!((escape_layer(&s), resolve_escape(&s)), (None, EscAction::Nothing));
    s.focus = KeyFocus::Composer;
    assert_eq!(resolve_escape(&s), EscAction::BlurComposer);
}

#[test]
fn esc_in_a_field_outside_the_chat_never_stops_the_turn_a_card_waits_in() {
    let s = EscSnapshot { card_shown: true, focus: KeyFocus::Other, turn: TurnActivity::AwaitingInput, ..EscSnapshot::default() };
    assert_eq!((escape_layer(&s), resolve_escape(&s)), (None, EscAction::Nothing));
}

#[test]
fn the_composer_stops_a_turn_or_blurs_keeping_its_text() {
    for turn in [TurnActivity::Starting, TurnActivity::Running, TurnActivity::AwaitingInput] {
        let s = EscSnapshot { focus: KeyFocus::Composer, composer_has_text: true, turn, ..EscSnapshot::default() };
        assert_eq!(resolve_escape(&s), EscAction::Stop, "{turn:?}");
    }
    let s = EscSnapshot { focus: KeyFocus::Composer, composer_has_text: true, ..EscSnapshot::default() };
    assert_eq!(resolve_escape(&s), EscAction::BlurComposer);
}

#[test]
fn the_pane_stops_only_inside_a_turn() {
    let s = EscSnapshot { focus: KeyFocus::Transcript, ..running() };
    assert_eq!((escape_layer(&s), resolve_escape(&s)), (Some(EscLayer::Pane), EscAction::Stop));
    let idle = EscSnapshot { focus: KeyFocus::Transcript, ..EscSnapshot::default() };
    assert_eq!(resolve_escape(&idle), EscAction::Nothing);
}

#[test]
fn esc_in_another_control_never_stops_the_turn() {
    let s = EscSnapshot { focus: KeyFocus::Other, ..running() };
    assert_eq!((escape_layer(&s), resolve_escape(&s)), (None, EscAction::Nothing));
    let s = EscSnapshot { focus: KeyFocus::Body, ..running() };
    assert_eq!(resolve_escape(&s), EscAction::Stop, "with nothing focused the pane still stops it");
}

#[test]
fn ime_and_esc_local_fields_keep_their_esc() {
    let s = EscSnapshot { overlays: vec![modal(1)], ime_composing: true, focus: KeyFocus::Composer, ..running() };
    assert_eq!(resolve_escape(&s), EscAction::Nothing);
    let s = EscSnapshot { overlays: vec![modal(1)], focus: KeyFocus::EscLocal, ..running() };
    assert_eq!(resolve_escape(&s), EscAction::Nothing, "the field reverts itself and the modal stays open");
}

#[test]
fn cmd_period_stops_window_wide_and_ctrl_c_only_from_the_chat() {
    for focus in [KeyFocus::Composer, KeyFocus::Transcript, KeyFocus::Dock, KeyFocus::Body, KeyFocus::Other, KeyFocus::FindField] {
        let s = EscSnapshot { focus, ..running() };
        assert_eq!(stop_chord(StopChord::CmdPeriod, &s), EscAction::Stop, "{focus:?}");
        let chat = matches!(focus, KeyFocus::Composer | KeyFocus::Transcript | KeyFocus::Dock);
        let want = if chat { EscAction::Stop } else { EscAction::Nothing };
        assert_eq!(stop_chord(StopChord::CtrlC, &s), want, "{focus:?}");
        let idle = EscSnapshot { focus, ..EscSnapshot::default() };
        assert_eq!(stop_chord(StopChord::CmdPeriod, &idle), EscAction::Nothing);
        assert_eq!(stop_chord(StopChord::CtrlC, &idle), EscAction::Nothing);
    }
    let composing = EscSnapshot { focus: KeyFocus::Composer, ime_composing: true, ..running() };
    assert_eq!(stop_chord(StopChord::CtrlC, &composing), EscAction::Nothing);
}

fn focus() -> impl Strategy<Value = KeyFocus> {
    prop_oneof![
        Just(KeyFocus::Composer),
        Just(KeyFocus::Transcript),
        Just(KeyFocus::Dock),
        Just(KeyFocus::FindField),
        Just(KeyFocus::EscLocal),
        Just(KeyFocus::Body),
        Just(KeyFocus::Other),
    ]
}

fn turn() -> impl Strategy<Value = TurnActivity> {
    prop_oneof![Just(TurnActivity::Idle), Just(TurnActivity::Starting), Just(TurnActivity::Running), Just(TurnActivity::AwaitingInput)]
}

/// One change the view can make to the window between key presses.
#[derive(Clone, Debug)]
enum Op {
    OpenOverlay(OverlayKind),
    /// Close the n-th open overlay (modulo), so overlays close out of order too.
    CloseOverlay(usize),
    Find(bool),
    Card(bool),
    Focus(KeyFocus),
    Text(bool),
    Ime(bool),
    Turn(TurnActivity),
}

fn ops() -> impl Strategy<Value = Vec<Op>> {
    let op = prop_oneof![
        prop_oneof![Just(OverlayKind::Modal), Just(OverlayKind::Menu), Just(OverlayKind::Selection)].prop_map(Op::OpenOverlay),
        any::<usize>().prop_map(Op::CloseOverlay),
        any::<bool>().prop_map(Op::Find),
        any::<bool>().prop_map(Op::Card),
        focus().prop_map(Op::Focus),
        any::<bool>().prop_map(Op::Text),
        any::<bool>().prop_map(Op::Ime),
        turn().prop_map(Op::Turn),
    ];
    prop::collection::vec(op, 0..48)
}

/// The topmost layer present, written as the layer list the resolver must honour.
fn expected_layer(s: &EscSnapshot) -> Option<EscLayer> {
    if s.ime_composing || s.focus == KeyFocus::EscLocal {
        return None;
    }
    let running = s.turn != TurnActivity::Idle;
    let layers = [
        (s.overlays.last().is_some_and(|o| o.kind == OverlayKind::Modal), EscLayer::Modal),
        (s.overlays.last().is_some_and(|o| o.kind == OverlayKind::Menu), EscLayer::Menu),
        (s.overlays.last().is_some_and(|o| o.kind == OverlayKind::Selection), EscLayer::Selection),
        (s.find_open && s.focus == KeyFocus::FindField, EscLayer::FindBar),
        (s.card_shown && running && s.focus != KeyFocus::Other, EscLayer::RequestCard),
        (s.focus == KeyFocus::Composer, EscLayer::Composer),
        (running && s.focus != KeyFocus::Other, EscLayer::Pane),
    ];
    layers.into_iter().find(|(present, _)| *present).map(|(_, layer)| layer)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn every_key_goes_to_the_topmost_layer_and_never_to_a_draft(ops in ops()) {
        let mut s = EscSnapshot::default();
        let mut next_id = 0;
        for op in ops {
            match op {
                Op::OpenOverlay(kind) => {
                    next_id += 1;
                    s.overlays.push(Overlay { kind, id: next_id });
                }
                Op::CloseOverlay(n) if !s.overlays.is_empty() => {
                    let at = n % s.overlays.len();
                    s.overlays.remove(at);
                }
                Op::CloseOverlay(_) => {}
                Op::Find(open) => s.find_open = open,
                Op::Card(shown) => s.card_shown = shown,
                Op::Focus(f) => s.focus = f,
                Op::Text(t) => s.composer_has_text = t,
                Op::Ime(c) => s.ime_composing = c,
                Op::Turn(t) => s.turn = t,
            }
            let action = resolve_escape(&s);
            let layer = escape_layer(&s);
            prop_assert_eq!(layer, expected_layer(&s));
            let want = match layer {
                None => EscAction::Nothing,
                Some(EscLayer::Modal) => EscAction::CloseModal(s.overlays.last().map_or(0, |o| o.id)),
                Some(EscLayer::Menu) => EscAction::CloseMenu(s.overlays.last().map_or(0, |o| o.id)),
                Some(EscLayer::Selection) => EscAction::ClearSelection(s.overlays.last().map_or(0, |o| o.id)),
                Some(EscLayer::FindBar) => EscAction::CloseFind,
                Some(EscLayer::Composer) if !s.turn.can_stop() => EscAction::BlurComposer,
                Some(_) => EscAction::Stop,
            };
            prop_assert_eq!(action, want);
            let stops = [action, stop_chord(StopChord::CmdPeriod, &s), stop_chord(StopChord::CtrlC, &s)];
            if !s.turn.can_stop() {
                prop_assert!(!stops.contains(&EscAction::Stop), "a stop with no turn running: {s:?}");
            }
            let flipped = EscSnapshot { composer_has_text: !s.composer_has_text, ..s.clone() };
            prop_assert_eq!(resolve_escape(&flipped), action, "the composer's text changed what Esc does");
            prop_assert_eq!(stop_chord(StopChord::CtrlC, &flipped), stops[2]);
        }
    }
}
