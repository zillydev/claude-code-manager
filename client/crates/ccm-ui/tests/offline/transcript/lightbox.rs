//! Image preview lightbox zoom and pan: opens at Fit with dimensions badge and floating zoom pill, zooms via trackpad
//! pinch, smart magnify, mouse wheel, ⌘+scroll, double-click, keyboard shortcuts and pill buttons, pans via drag,
//! two-finger trackpad scroll and arrow keys without leaking scroll or closing on drag release over the scrim, and
//! closes via Escape, scrim click or top-right ×.

use ccm_ui::WindowShell;
use ccm_ui::state::Tab;
use ccm_ui::tokens::opacity;
use rune::{Cursor, GesturePhase, Key, MagnifyEvent, Mods, Runtime, WheelEvent};

use super::open;
use crate::support::{Seed, TestApp, click, cmd, cursor_over, escape, press, press_labelled, rect, settle};
use crate::test_app::screenshots::{NAME, with_screenshots};

fn open_lightbox(label: &str) -> TestApp {
    let mut app = with_screenshots(Seed::new()).start();
    open(&mut app, NAME);
    app.rt.update(|s, _| s.session_mut().set_mode("everything"));
    app.rt.state.session().transcript_view().images.wait();
    settle(&mut app.rt);
    press_labelled(&mut app.rt, label);
    settle(&mut app.rt);
    app
}

/// Wheels the transcript up until the element labelled `label` is drawn whole, as a user scrolls to it before a press.
fn wheel_to_labelled(rt: &mut Runtime<WindowShell>, label: &str) {
    for _ in 0..32 {
        let whole = rt.elements().into_iter().any(|e| !e.exiting && e.label.as_deref() == Some(label) && e.visible[3] >= e.rect[3] - 0.5);
        if whole {
            return;
        }
        let [x, y, w, h] = rect(rt, "transcript-scroll");
        rt.pointer_move(x + w / 2.0, y + h / 2.0);
        rt.wheel(x + w / 2.0, y + h / 2.0, h * 0.25);
        settle(rt);
    }
    panic!("{label:?} never scrolled into view");
}

fn live(rt: &Runtime<WindowShell>, key: &str) -> bool {
    rt.elements().into_iter().any(|e| !e.exiting && e.key.as_deref() == Some(key))
}

fn pct_text(rt: &Runtime<WindowShell>) -> String {
    super::texts_under(rt, "lightbox-zoom-pct").join("")
}

fn double_click_at(rt: &mut Runtime<WindowShell>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.05);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

#[test]
fn opens_at_fit_with_chrome_and_hides_dims_when_zoomed() {
    // Image 1 is 2000×405; in a 1280×800 window Fit is 1152/2000 = 58%.
    let mut app = open_lightbox("Image 1, click to view");
    let rt = &mut app.rt;
    assert!(live(rt, "lightbox-scrim"));
    assert!(live(rt, "lightbox-image"));
    assert!(live(rt, "lightbox-controls"));
    assert!(live(rt, "lightbox-close"));
    assert!(live(rt, "lightbox-dims"));
    assert_eq!(super::texts_under(rt, "lightbox-dims"), vec!["2000 × 405"]);
    assert_eq!(pct_text(rt), "58%");
    assert_eq!(cursor_over(rt, "lightbox-image"), Cursor::Default);

    // Clicking the image once never closes or zooms.
    click(rt, "lightbox-image");
    assert!(live(rt, "lightbox-scrim"));
    assert_eq!(pct_text(rt), "58%");

    // Clicking zoom-in steps past Fit and hides the dimensions badge.
    click(rt, "lightbox-zoom-in");
    assert!(!live(rt, "lightbox-dims"));
    assert_eq!(pct_text(rt), "67%");
}

#[test]
fn pinch_zoom_anchors_at_cursor_and_smart_magnify_toggles() {
    let mut app = open_lightbox("Image 1, click to view");
    let rt = &mut app.rt;
    let before = rect(rt, "lightbox-image");
    let anchor = (before[0] + before[2] * 0.75, before[1] + before[3] * 0.5);
    let u_before = (anchor.0 - before[0]) / before[2];

    rt.magnify_event(MagnifyEvent::new(0.0).at(anchor.0, anchor.1).phase(GesturePhase::Began));
    rt.magnify_event(MagnifyEvent::new(1.0).at(anchor.0, anchor.1).phase(GesturePhase::Moved));
    rt.magnify_event(MagnifyEvent::new(0.0).at(anchor.0, anchor.1).phase(GesturePhase::Ended));
    settle(rt);

    let after = rect(rt, "lightbox-image");
    assert!(after[2] > before[2] * 1.9, "pinch doubled image width: {before:?} -> {after:?}");
    let u_after = (anchor.0 - after[0]) / after[2];
    assert!((u_before - u_after).abs() < 0.02, "anchor drifted: {u_before} vs {u_after}");

    // Two-finger double-tap resets from zoomed back to Fit, then toggles to 1:1.
    rt.smart_magnify(anchor.0, anchor.1);
    settle(rt);
    assert_eq!(pct_text(rt), "58%");

    rt.smart_magnify(anchor.0, anchor.1);
    settle(rt);
    assert_eq!(pct_text(rt), "100%");
}

#[test]
fn double_click_toggles_large_image_to_100_and_small_image_to_200() {
    let mut app = open_lightbox("Image 1, click to view");
    let rt = &mut app.rt;
    let [x, y, w, h] = rect(rt, "lightbox-image");
    double_click_at(rt, x + w * 0.3, y + h * 0.5);
    assert_eq!(pct_text(rt), "100%");
    double_click_at(rt, x + w * 0.3, y + h * 0.5);
    assert_eq!(pct_text(rt), "58%");

    // Image 4 is 512×512: opens at 100% Fit and toggles to 200%.
    escape(rt);
    settle(rt);
    wheel_to_labelled(rt, "Image 4, click to view");
    press_labelled(rt, "Image 4, click to view");
    settle(rt);
    assert_eq!(pct_text(rt), "100%");
    let [sx, sy, sw, sh] = rect(rt, "lightbox-image");
    double_click_at(rt, sx + sw * 0.5, sy + sh * 0.5);
    assert_eq!(pct_text(rt), "200%");
    double_click_at(rt, sx + sw * 0.5, sy + sh * 0.5);
    assert_eq!(pct_text(rt), "100%");
}

#[test]
fn mouse_wheel_and_cmd_wheel_zoom_while_trackpad_scroll_pans_and_never_scrolls_transcript() {
    let mut app = open_lightbox("Image 1, click to view");
    let rt = &mut app.rt;
    let scroll_before = rt.scroll_offset_f64("transcript-scroll");

    // Trackpad 2-finger scroll at Fit is swallowed and does not scroll the transcript beneath.
    rt.wheel_event(WheelEvent::new(0.0, 120.0).at(640.0, 400.0).precise(true));
    settle(rt);
    assert_eq!(rt.scroll_offset_f64("transcript-scroll"), scroll_before);
    assert_eq!(pct_text(rt), "58%");

    // Notched mouse wheel zooms in modestly even when macOS reports accelerated multi-line ticks.
    let fit_w = rect(rt, "lightbox-image")[2];
    rt.wheel_event(WheelEvent::new(0.0, 320.0).at(640.0, 400.0).ticks(Some(8.0)).precise(false));
    settle(rt);
    let one_tick = rect(rt, "lightbox-image")[2];
    assert!(one_tick > fit_w * 1.05 && one_tick < fit_w * 1.12, "accelerated mouse wheel stayed bounded: {fit_w} -> {one_tick}");

    // Additional discrete wheel ticks zoom smoothly past viewport width.
    for _ in 0..3 {
        rt.wheel_event(WheelEvent::new(0.0, 40.0).at(640.0, 400.0).ticks(Some(1.0)).precise(false));
    }
    settle(rt);
    let zoomed = rect(rt, "lightbox-image");
    assert!(zoomed[2] > 1400.0, "mouse wheel zoomed past viewport width: {zoomed:?}");

    // Momentum on a zoom wheel is ignored.
    let cmd_mods = Mods { cmd: true, ..Mods::default() };
    let before_momentum = pct_text(rt);
    rt.wheel_event(WheelEvent::new(0.0, 200.0).at(640.0, 400.0).precise(true).mods(cmd_mods).momentum(true));
    settle(rt);
    assert_eq!(pct_text(rt), before_momentum);

    // Non-momentum ⌘+scroll zooms further.
    rt.wheel_event(WheelEvent::new(0.0, 140.0).at(640.0, 400.0).precise(true).mods(cmd_mods));
    settle(rt);
    assert_ne!(pct_text(rt), before_momentum);

    // Trackpad 2-finger scroll pans the overflowing image horizontally.
    let x_before = rect(rt, "lightbox-image")[0];
    rt.wheel_event(WheelEvent::new(-120.0, 0.0).at(640.0, 400.0).precise(true));
    settle(rt);
    let x_after = rect(rt, "lightbox-image")[0];
    assert!(x_after < x_before - 50.0, "trackpad scroll panned left: {x_before} -> {x_after}");
}

#[test]
fn drag_to_pan_clamps_updates_cursor_and_releasing_over_scrim_does_not_close() {
    let mut app = open_lightbox("Image 1, click to view");
    let rt = &mut app.rt;
    // Jump to 1:1 (2000×405 in 1280×800): overflows X by 720 pt (max_pan_x = 360), fits Y (top ~197, bottom ~602).
    click(rt, "lightbox-actual");
    assert_eq!(pct_text(rt), "100%");
    assert_eq!(cursor_over(rt, "lightbox-image"), Cursor::Grab);

    let start_x = rect(rt, "lightbox-image")[0];
    rt.pointer_move(640.0, 400.0);
    rt.pointer_down(640.0, 400.0);
    rt.frame(0.0);
    assert_eq!(cursor_over(rt, "lightbox-image"), Cursor::Grabbing);

    // Drag right past the clamp AND move vertically onto the dark scrim above the image before releasing.
    rt.pointer_move(1100.0, 40.0);
    rt.frame(0.0);
    let dragged_x = rect(rt, "lightbox-image")[0];
    assert!(dragged_x > start_x, "drag moved image right: {start_x} -> {dragged_x}");
    assert!(dragged_x <= 0.5, "left edge clamped at viewport left: {dragged_x}");

    rt.pointer_up(1100.0, 40.0);
    settle(rt);
    assert!(live(rt, "lightbox-scrim"), "releasing a pan drag over the dark scrim must keep the lightbox open");
    assert_eq!(cursor_over(rt, "lightbox-image"), Cursor::Grab);
}

#[test]
fn keyboard_shortcuts_zoom_pan_and_escape_without_switching_sidebar_tab() {
    let mut app = open_lightbox("Image 1, click to view");
    let rt = &mut app.rt;

    // `+` / `⌘+` zoom in; `-` / `⌘-` zoom out.
    press(rt, Key::Text("+".into()), Mods::default());
    settle(rt);
    assert_eq!(pct_text(rt), "67%");
    cmd(rt, '+');
    settle(rt);
    assert_eq!(pct_text(rt), "75%");
    cmd(rt, '-');
    settle(rt);
    assert_eq!(pct_text(rt), "67%");

    // `⌘1` jumps to 1:1 and does not switch the sidebar tab behind the modal.
    rt.state.session_mut().show_tab(Tab::Bookmarks);
    settle(rt);
    cmd(rt, '1');
    settle(rt);
    assert_eq!(pct_text(rt), "100%");
    assert_eq!(rt.state.session().sidebar.tab, Tab::Bookmarks, "⌘1 inside lightbox must not switch sidebar tab");

    // Arrow keys pan when zoomed; Shift+Arrow pans further.
    let x0 = rect(rt, "lightbox-image")[0];
    press(rt, Key::Right, Mods::default());
    settle(rt);
    let x1 = rect(rt, "lightbox-image")[0];
    press(rt, Key::Right, Mods { shift: true, ..Mods::default() });
    settle(rt);
    let x2 = rect(rt, "lightbox-image")[0];
    assert!(x1 < x0 - 40.0 && x2 < x1 - 100.0, "arrows pan left to reveal right: {x0} -> {x1} -> {x2}");

    // `0` resets to Fit; `Esc` closes and resets state for next open.
    press(rt, Key::Text("0".into()), Mods::default());
    settle(rt);
    assert_eq!(pct_text(rt), "58%");

    escape(rt);
    settle(rt);
    assert!(!live(rt, "lightbox-scrim"));
}

#[test]
fn pill_bounds_disable_buttons_and_close_via_scrim_and_close_button() {
    let mut app = open_lightbox("Image 1, click to view");
    let rt = &mut app.rt;

    // Step to max zoom (800%): zoom-in button disables at opacity::DISABLED.
    for _ in 0..16 {
        if pct_text(rt) == "800%" {
            break;
        }
        click(rt, "lightbox-zoom-in");
    }
    assert_eq!(pct_text(rt), "800%");
    let plus = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("lightbox-zoom-in"));
    let Some(plus) = plus else { panic!("no zoom-in button") };
    assert!((plus.opacity - opacity::DISABLED).abs() < 0.05, "zoom-in dims at max bound: {}", plus.opacity);

    // Step to min zoom (25%): zoom-out button disables.
    for _ in 0..16 {
        if pct_text(rt) == "25%" {
            break;
        }
        click(rt, "lightbox-zoom-out");
    }
    assert_eq!(pct_text(rt), "25%");
    let minus = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("lightbox-zoom-out"));
    let Some(minus) = minus else { panic!("no zoom-out button") };
    assert!((minus.opacity - opacity::DISABLED).abs() < 0.05, "zoom-out dims at min bound: {}", minus.opacity);

    // Clicking `%` resets straight to Fit.
    click(rt, "lightbox-zoom-pct");
    assert_eq!(pct_text(rt), "58%");

    // Clicking non-button padding on the pill keeps the lightbox open.
    let [px, py, _, ph] = rect(rt, "lightbox-controls");
    rt.pointer_move(px + 2.0, py + ph * 0.5);
    rt.pointer_down(px + 2.0, py + ph * 0.5);
    rt.pointer_up(px + 2.0, py + ph * 0.5);
    settle(rt);
    assert!(live(rt, "lightbox-scrim"), "clicking pill padding must not dismiss lightbox");

    // Clicking the dark scrim closes the lightbox.
    rt.pointer_move(40.0, 400.0);
    rt.pointer_down(40.0, 400.0);
    rt.pointer_up(40.0, 400.0);
    settle(rt);
    assert!(!live(rt, "lightbox-scrim"), "clicking dark scrim closes lightbox");

    // Reopen, zoom to 400% (covers full viewport) and close via top-right × button.
    press_labelled(rt, "Image 1, click to view");
    settle(rt);
    assert_eq!(pct_text(rt), "58%", "reopening resets zoom to Fit");
    for _ in 0..8 {
        click(rt, "lightbox-zoom-in");
    }
    click(rt, "lightbox-close");
    assert!(!live(rt, "lightbox-scrim"), "top-right × closes even when zoomed past viewport");
}
