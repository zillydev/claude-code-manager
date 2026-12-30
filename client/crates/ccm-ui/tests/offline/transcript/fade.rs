//! The transcript's bottom scroll fade: off while pinned at the bottom, active as soon as the reader scrolls up past
//! `BOTTOM_FADE_FULL_AT`, rendering cleanly under the sharp ↑/↓ jump buttons without intercepting clicks or text
//! selection inside the faded band.

use ccm_ui::tokens::transcript::BOTTOM_FADE_H;
use ccm_ui::tokens::{WINDOW, palette};
use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
use rune::{Color, Runtime};

use super::{FRAME, at_bottom, long_in, viewport, wheel};
use crate::support::{SCALE, Seed, elements, gpu_slot, rect, settle};

/// Holds a single offscreen renderer for a runtime so its glyph atlas stays in sync across renders.
struct Screen {
    renderer: Renderer,
    gpu: Gpu,
}

impl Screen {
    fn new() -> Self {
        let _slot = gpu_slot::take();
        let gpu = Gpu::test_headless().unwrap_or_else(|| panic!("fade pixel test needs a GPU adapter"));
        let renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
        Self { renderer, gpu }
    }

    fn capture(&mut self, rt: &mut Runtime<ccm_ui::WindowShell>, (w, h): (f32, f32)) -> (u32, u32, Vec<u8>) {
        let _slot = gpu_slot::take();
        let (pw, ph) = ((w * SCALE) as u32, (h * SCALE) as u32);
        let target = Offscreen::new(&self.gpu.device, pw, ph);
        self.renderer.render_runtime_to_offscreen(&self.gpu.device, &self.gpu.queue, &target, rt);
        (pw, ph, target.read(&self.gpu.device))
    }
}

fn srgb_u8(linear: f32) -> u8 {
    let v = if linear <= 0.003_130_8 { 12.92 * linear } else { 1.055 * linear.powf(1.0 / 2.4) - 0.055 };
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn color_rgb(c: Color) -> [u8; 3] {
    [srgb_u8(c.r), srgb_u8(c.g), srgb_u8(c.b)]
}

/// Largest per-channel byte delta from `bg` inside logical rectangle `r` (clamped to the buffer).
fn peak_delta(rgba: &[u8], pw: u32, ph: u32, r: [f32; 4], bg: [u8; 3]) -> u8 {
    let x0 = ((r[0] * SCALE).floor().max(0.0) as u32).min(pw);
    let y0 = ((r[1] * SCALE).floor().max(0.0) as u32).min(ph);
    let x1 = (((r[0] + r[2]) * SCALE).ceil().max(0.0) as u32).min(pw);
    let y1 = (((r[1] + r[3]) * SCALE).ceil().max(0.0) as u32).min(ph);
    let mut best = 0u8;
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = ((y * pw + x) * 4) as usize;
            let d = rgba[idx].abs_diff(bg[0]).max(rgba[idx + 1].abs_diff(bg[1])).max(rgba[idx + 2].abs_diff(bg[2]));
            best = best.max(d);
        }
    }
    best
}

/// Wheels `rt` upward in small steps until a drawn element matching `pred` lands with its vertical centre inside
/// `[vp_bottom - top_margin, vp_bottom - bottom_margin]`, returning its rect.
fn scroll_element_into_bottom_band(
    rt: &mut Runtime<ccm_ui::WindowShell>,
    top_margin: f32,
    bottom_margin: f32,
    pred: impl Fn(&rune::ElementInfo) -> bool,
) -> [f32; 4] {
    let [_, vy, _, vh] = viewport(rt);
    let vp_bottom = vy + vh;
    let lo = vp_bottom - top_margin;
    let hi = vp_bottom - bottom_margin;
    for _ in 0..80 {
        let hit = rt.elements().into_iter().find(|e| {
            !e.exiting && e.visible[3] > 2.0 && pred(e) && {
                let cy = e.rect[1] + e.rect[3] / 2.0;
                cy >= lo && cy <= hi
            }
        });
        if let Some(el) = hit {
            return el.rect;
        }
        wheel(rt, 18.0);
    }
    panic!("no matching element landed in [{lo}..{hi}]");
}

#[test]
fn bottom_fade_is_off_at_bottom_and_fades_scrolled_content_under_sharp_jump_button() {
    for dark in [true, false] {
        let mut screen = Screen::new();
        let seed = if dark { Seed::new() } else { Seed::new().light() };
        let mut app = long_in(seed);
        let rt = &mut app.rt;
        let p = palette(dark);
        let bg = color_rgb(p.bg);
        let label = if dark { "dark" } else { "light" };

        // 1. At the bottom: last reply's footer draws at the same full contrast as the one above it (no fade).
        assert!(at_bottom(rt), "{label}: opens at bottom");
        let footers: Vec<[f32; 4]> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting && e.key.as_deref() == Some("context-tokens") && e.visible[3] > 0.0)
            .map(|e| e.rect)
            .collect();
        assert!(footers.len() >= 2, "{label}: at least two context footers visible");
        let (pw, ph, rgba_bottom) = screen.capture(rt, WINDOW);
        let upper_contrast = peak_delta(&rgba_bottom, pw, ph, footers[0], bg);
        let lower_contrast = peak_delta(&rgba_bottom, pw, ph, *footers.last().unwrap_or(&footers[0]), bg);
        assert!(
            lower_contrast.abs_diff(upper_contrast) <= 4,
            "{label}: bottom footer dimmed at rest ({lower_contrast} vs {upper_contrast})"
        );

        // 2. Even a small upward scroll (>= 6 pt) leaves the bottom and mounts ↓ immediately.
        wheel(rt, 12.0);
        assert!(!at_bottom(rt), "{label}: small scroll detaches from bottom");
        assert!(elements(rt).has("jump-latest"), "{label}: ↓ mounts after small scroll");

        // 3. Scroll a prose line right down into the bottom 12 pt of the fade band and verify it fades smoothly
        //    toward `bg` while mid-viewport prose stays crisp and `jump-latest` stays sharp above the fade.
        let faded_rect = scroll_element_into_bottom_band(rt, 12.0, 2.0, |e| {
            e.path.contains("/blocks/") && e.text.as_deref().is_some_and(|t| t.contains("I renamed"))
        });
        let [_, vy, _, vh] = viewport(rt);
        let vp_bottom = vy + vh;
        let crisp_rect = rt
            .elements()
            .into_iter()
            .find(|e| {
                !e.exiting
                    && e.path.contains("/blocks/")
                    && e.text.as_deref().is_some_and(|t| t.contains("I renamed"))
                    && e.rect[1] > vy + 40.0
                    && e.rect[1] + e.rect[3] < vp_bottom - BOTTOM_FADE_H - 20.0
            })
            .map(|e| e.rect)
            .unwrap_or_else(|| panic!("{label}: expected a crisp prose line above the fade"));

        let jump_rect = rect(rt, "jump-latest");
        assert!(jump_rect[1] + jump_rect[3] > vp_bottom - BOTTOM_FADE_H, "{label}: jump-latest overlaps the bottom fade band");

        let (pw, ph, rgba_scrolled) = screen.capture(rt, WINDOW);
        let crisp_delta = peak_delta(&rgba_scrolled, pw, ph, crisp_rect, bg);
        let edge_strip = [faded_rect[0], (vp_bottom - 10.0).max(faded_rect[1]), faded_rect[2], 9.0];
        let faded_delta = peak_delta(&rgba_scrolled, pw, ph, edge_strip, bg);
        assert!(crisp_delta >= 120, "{label}: crisp prose contrast too low ({crisp_delta})");
        assert!(faded_delta < crisp_delta / 2, "{label}: bottom edge prose did not fade ({faded_delta} vs crisp {crisp_delta})");

        // `jump-latest` sits over the fade band and must keep full crisp border/arrow contrast.
        let jump_delta = peak_delta(&rgba_scrolled, pw, ph, jump_rect, bg);
        let expected_arrow = color_rgb(p.muted);
        let expected_arrow_delta =
            expected_arrow[0].abs_diff(bg[0]).max(expected_arrow[1].abs_diff(bg[1])).max(expected_arrow[2].abs_diff(bg[2]));
        assert!(
            jump_delta >= expected_arrow_delta.saturating_sub(25),
            "{label}: jump-latest was dimmed by the fade ({jump_delta} vs expected ~{expected_arrow_delta})"
        );
        assert_eq!(rt.paint_keep_mismatches(), 0, "{label}: paint keep clean");
    }
}

/// Samples the single pixel at logical `(x, y)` from a `SCALE`× RGBA buffer.
fn sample_rgb(rgba: &[u8], pw: u32, ph: u32, x: f32, y: f32) -> [u8; 3] {
    let px = ((x * SCALE).round().max(0.0) as u32).min(pw.saturating_sub(1));
    let py = ((y * SCALE).round().max(0.0) as u32).min(ph.saturating_sub(1));
    let idx = ((py * pw + px) * 4) as usize;
    [rgba[idx], rgba[idx + 1], rgba[idx + 2]]
}

fn max_rgb_diff(a: [u8; 3], b: [u8; 3]) -> u8 {
    a[0].abs_diff(b[0]).max(a[1].abs_diff(b[1])).max(a[2].abs_diff(b[2]))
}

#[test]
fn dock_shelf_raises_on_scroll_up_without_shifting_layout_and_resets_at_bottom() {
    for dark in [true, false] {
        let mut screen = Screen::new();
        let seed = if dark { Seed::new() } else { Seed::new().light() };
        let mut app = long_in(seed);
        let rt = &mut app.rt;
        let p = palette(dark);
        let (bg, surface, dim, inset) = (color_rgb(p.bg), color_rgb(p.surface), color_rgb(p.dim), color_rgb(p.inset));
        let label = if dark { "dark" } else { "light" };

        let dock_at_bottom = rect(rt, "dock-row");
        let box_at_bottom = rect(rt, "composer-box");
        let shelf_sample = (dock_at_bottom[0] + 6.0, dock_at_bottom[1] + 10.0);
        let box_sample = (box_at_bottom[0] + box_at_bottom[2] - 8.0, box_at_bottom[1] + 8.0);
        let top_edge_strip = [dock_at_bottom[0] + 6.0, dock_at_bottom[1], dock_at_bottom[2] - 12.0, 2.0];

        // 1. At bottom: flat canvas, no raised dock shelf or top edge rule.
        let (pw, ph, rgba_bottom) = screen.capture(rt, WINDOW);
        assert!(
            max_rgb_diff(sample_rgb(&rgba_bottom, pw, ph, shelf_sample.0, shelf_sample.1), bg) <= 2,
            "{label}: dock-row should match bg at bottom"
        );
        assert!(peak_delta(&rgba_bottom, pw, ph, top_edge_strip, bg) <= 2, "{label}: dock-row should have no top edge rule at bottom");
        assert!(
            max_rgb_diff(sample_rgb(&rgba_bottom, pw, ph, box_sample.0, box_sample.1), surface) <= 3,
            "{label}: composer-box should use surface fill at bottom"
        );

        // 2. Scrolled up: raised dock shelf lifts cleanly with zero layout shift.
        wheel(rt, 24.0);
        assert!(!at_bottom(rt), "{label}: scrolled up detaches from bottom");
        assert_eq!(rect(rt, "dock-row"), dock_at_bottom, "{label}: raising shelf must not shift dock-row");
        assert_eq!(rect(rt, "composer-box"), box_at_bottom, "{label}: raising shelf must not shift composer-box");

        let (pw, ph, rgba_scrolled) = screen.capture(rt, WINDOW);
        let shelf_px = sample_rgb(&rgba_scrolled, pw, ph, shelf_sample.0, shelf_sample.1);
        assert!(max_rgb_diff(shelf_px, surface) <= 3, "{label}: raised dock-row fill should match surface ({shelf_px:?} vs {surface:?})");
        let edge_delta = peak_delta(&rgba_scrolled, pw, ph, top_edge_strip, bg);
        let expected_dim_delta = max_rgb_diff(dim, bg);
        assert!(
            edge_delta >= expected_dim_delta.saturating_sub(25),
            "{label}: raised dock-row top rule too faint ({edge_delta} vs expected ~{expected_dim_delta})"
        );
        let box_px = sample_rgb(&rgba_scrolled, pw, ph, box_sample.0, box_sample.1);
        assert!(
            max_rgb_diff(box_px, inset) <= 3,
            "{label}: composer-box inside raised shelf should use inset fill ({box_px:?} vs {inset:?})"
        );

        // 3. Returning to bottom drops the raised shelf cleanly back to flat canvas.
        let [jx, jy, jw, jh] = rect(rt, "jump-latest");
        rt.pointer_move(jx + jw / 2.0, jy + jh / 2.0);
        rt.pointer_down(jx + jw / 2.0, jy + jh / 2.0);
        rt.frame(FRAME);
        rt.pointer_up(jx + jw / 2.0, jy + jh / 2.0);
        settle(rt);
        assert!(at_bottom(rt), "{label}: jump-latest returns to bottom");
        let (pw, ph, rgba_back) = screen.capture(rt, WINDOW);
        assert!(
            max_rgb_diff(sample_rgb(&rgba_back, pw, ph, shelf_sample.0, shelf_sample.1), bg) <= 2,
            "{label}: dock-row should return to bg at bottom"
        );
        assert_eq!(rt.paint_keep_mismatches(), 0, "{label}: paint keep clean");
    }
}

#[test]
fn pointer_selection_and_clicks_pass_through_the_bottom_fade_band() {
    let mut app = long_in(Seed::new());
    let rt = &mut app.rt;
    // Scroll well off the bottom first so fade is at full strength.
    wheel(rt, 600.0);
    assert!(!at_bottom(rt));

    // 1. Text selection drag inside the bottom 40 pt fade strip succeeds.
    let [x, y, w, h] = scroll_element_into_bottom_band(rt, BOTTOM_FADE_H - 4.0, 8.0, |e| {
        e.path.contains("/blocks/") && e.text.as_deref().is_some_and(|t| t.contains("I renamed"))
    });
    let cy = y + h / 2.0;
    rt.pointer_move(x + 2.0, cy);
    rt.pointer_down(x + 2.0, cy);
    rt.frame(FRAME);
    rt.pointer_move(x + w - 2.0, cy);
    rt.frame(FRAME);
    rt.pointer_up(x + w - 2.0, cy);
    rt.frame(FRAME);
    let selected = rt.selected_text().unwrap_or_default();
    assert!(selected.contains("renamed"), "drag inside bottom fade band selects text: {selected:?}");

    // 2. Clicking a collapsed tool disclosure row inside the bottom 40 pt fade strip opens it.
    let tool_rect = scroll_element_into_bottom_band(rt, BOTTOM_FADE_H - 4.0, 8.0, |e| {
        e.path.contains("/blocks/") && e.text.as_deref().is_some_and(|t| t.contains("Read"))
    });
    let open_before = rt.elements().iter().filter(|e| !e.exiting && e.text.as_deref() == Some("▾")).count();
    let (tx, ty) = (tool_rect[0] + tool_rect[2] / 2.0, tool_rect[1] + tool_rect[3] / 2.0);
    rt.pointer_move(tx, ty);
    rt.pointer_down(tx, ty);
    rt.frame(FRAME);
    rt.pointer_up(tx, ty);
    settle(rt);
    let open_after = rt.elements().iter().filter(|e| !e.exiting && e.text.as_deref() == Some("▾")).count();
    assert!(open_after > open_before, "click inside bottom fade band expands collapsed tool card ({open_before} -> {open_after})");
}
