//! Lightbox zoom and pan state: fit sizing, cursor-anchored zoom, clamped panning, discrete zoom stops, and keyboard
//! and gesture handlers over Rune's native magnify, smart-magnify, wheel, double-press and drag events.

use rune::{Drag, Key, KeyEvent, MagnifyEvent, Phase, Tx, WheelEvent};

use super::{State, Surface};
use crate::tokens::WINDOW;
use crate::tokens::transcript::{
    LIGHTBOX_BOTTOM_CLEAR, LIGHTBOX_FIT_MIN_H_FRAC, LIGHTBOX_MAX, LIGHTBOX_MAX_ZOOM, LIGHTBOX_MIN_ZOOM, LIGHTBOX_NEAREST_ZOOM,
    LIGHTBOX_PAN_FAST, LIGHTBOX_PAN_STEP, LIGHTBOX_WHEEL_DIVISOR, LIGHTBOX_WHEEL_MAX_DY, LIGHTBOX_WHEEL_MAX_TICKS, LIGHTBOX_WHEEL_STEP,
    LIGHTBOX_ZOOM_STOPS, natural,
};

/// Tolerance for matching a floating-point zoom factor to Fit or `1:1`.
const ZOOM_EPS: f32 = 0.005;
/// Exact-match tolerance for snapping a stepped zoom back to Fit; `ZOOM_EPS` would swallow a stop just above Fit.
const FIT_SNAP_EPS: f32 = 1e-4;
/// Threshold below `1.0` where Fit-to-toggle targets `1:1` (`100%`) instead of `200%`.
const TOGGLE_ACTUAL_MAX: f32 = 0.95;
/// Target zoom when double-clicking or smart-zooming a small image that already opens at `100%`.
const TOGGLE_SMALL_ZOOM: f32 = 2.0;
/// Sub-point slop before treating an image as overflowing the viewport (pannable).
const OVERFLOW_SLOP: f32 = 0.5;
/// Step margin when picking the next discrete stop above or below the current zoom.
const STEP_MARGIN: f32 = 0.01;

/// Resolved lightbox geometry for one frame, in logical window points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightboxLayout {
    pub fit_zoom: f32,
    pub min_zoom: f32,
    pub max_zoom: f32,
    pub zoom: f32,
    pub draw: [f32; 2],
    pub pos: [f32; 2],
    pub pan: [f32; 2],
    pub pannable: bool,
    pub is_fit: bool,
    pub is_actual: bool,
    pub nearest: bool,
    pub can_zoom_in: bool,
    pub can_zoom_out: bool,
}

impl LightboxLayout {
    /// Whole-percent label for the floating zoom pill (`68%`, `100%`, `200%`).
    pub fn percent(&self) -> u32 {
        (self.zoom * 100.0).round().max(1.0) as u32
    }
}

/// Per-window zoom and pan state for the image preview lightbox.
#[derive(Clone, Debug)]
pub struct Lightbox {
    /// `None` stays locked to Fit across window resizes; `Some(z)` holds an explicit zoom factor (`1.0` = `100%`).
    zoom: Option<f32>,
    /// Offset in logical points from the viewport's centre; `[0, 0]` is centred.
    pan: [f32; 2],
    /// Whether a pointer drag-to-pan gesture is currently active.
    dragging: bool,
    /// Clamped pan saved at `Phase::Down` so `dx`/`dy` apply cleanly and Escape/cancel restores it.
    drag_origin: [f32; 2],
    /// Most recent viewport `(w, h)` reported by layout, for handlers outside `view`.
    viewport: [f32; 2],
}

impl Default for Lightbox {
    fn default() -> Self {
        Self { zoom: None, pan: [0.0, 0.0], dragging: false, drag_origin: [0.0, 0.0], viewport: [WINDOW.0, WINDOW.1] }
    }
}

impl Lightbox {
    pub fn reset(&mut self) {
        self.zoom = None;
        self.pan = [0.0, 0.0];
        self.dragging = false;
        self.drag_origin = [0.0, 0.0];
    }

    pub fn dragging(&self) -> bool {
        self.dragging
    }

    pub fn viewport_at(&mut self, w: f32, h: f32) {
        if w > 0.0 && h > 0.0 {
            self.viewport = [w, h];
        }
    }

    /// Computes clamped size, device-pixel-snapped position and control states for `vp`, `px` and `scale`.
    pub fn layout(&self, vp: [f32; 2], px: [u32; 2], scale: f32) -> LightboxLayout {
        let (nat_w, nat_h) = natural(px);
        let fit_zoom = fit_zoom(vp, (nat_w, nat_h));
        let min_zoom = fit_zoom.min(LIGHTBOX_MIN_ZOOM);
        let max_zoom = LIGHTBOX_MAX_ZOOM;
        let zoom = self.zoom.unwrap_or(fit_zoom).clamp(min_zoom, max_zoom);
        let draw = [nat_w * zoom, nat_h * zoom];
        let pan = clamp_pan(self.pan, draw, vp);
        let raw_x = (vp[0] - draw[0]) * 0.5 + pan[0];
        let raw_y = (vp[1] - draw[1]) * 0.5 + pan[1];
        let pos = [snap_device(raw_x, scale), snap_device(raw_y, scale)];
        let pannable = draw[0] > vp[0] + OVERFLOW_SLOP || draw[1] > vp[1] + OVERFLOW_SLOP;
        let is_fit = self.zoom.is_none() || (zoom - fit_zoom).abs() < ZOOM_EPS;
        let is_actual = (zoom - 1.0).abs() < ZOOM_EPS && (self.zoom.is_some() || !is_fit);
        LightboxLayout {
            fit_zoom,
            min_zoom,
            max_zoom,
            zoom,
            draw,
            pos,
            pan,
            pannable,
            is_fit,
            is_actual,
            nearest: zoom >= LIGHTBOX_NEAREST_ZOOM - ZOOM_EPS,
            can_zoom_in: zoom < max_zoom - ZOOM_EPS,
            can_zoom_out: zoom > min_zoom + ZOOM_EPS,
        }
    }

    /// Resets to Fit, centred.
    pub fn set_fit(&mut self) {
        self.zoom = None;
        self.pan = [0.0, 0.0];
        self.dragging = false;
    }

    /// Zooms to `target` keeping viewport point `anchor` fixed over the same image texel.
    pub fn zoom_to_at(&mut self, target: f32, anchor: [f32; 2], vp: [f32; 2], px: [u32; 2], snap_fit: bool) {
        // Ends any active drag: its `drag_origin` belongs to the old zoom and would snap pan back on the next move.
        self.dragging = false;
        let cur = self.layout(vp, px, 1.0);
        let next = target.clamp(cur.min_zoom, cur.max_zoom);
        if snap_fit && (next - cur.fit_zoom).abs() < FIT_SNAP_EPS {
            self.set_fit();
            return;
        }
        let ratio = if cur.zoom > 0.0 { next / cur.zoom } else { 1.0 };
        let half = [vp[0] * 0.5, vp[1] * 0.5];
        let next_pan =
            [(anchor[0] - half[0]) * (1.0 - ratio) + cur.pan[0] * ratio, (anchor[1] - half[1]) * (1.0 - ratio) + cur.pan[1] * ratio];
        let (nat_w, nat_h) = natural(px);
        let next_draw = [nat_w * next, nat_h * next];
        self.zoom = Some(next);
        self.pan = clamp_pan(next_pan, next_draw, vp);
    }

    /// Multiplies the current zoom by `factor` anchored at viewport point `anchor`.
    pub fn zoom_by_at(&mut self, factor: f32, anchor: [f32; 2], vp: [f32; 2], px: [u32; 2]) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let cur = self.layout(vp, px, 1.0);
        self.zoom_to_at(cur.zoom * factor, anchor, vp, px, false);
    }

    /// Steps to the next discrete zoom stop in (`zoom_in`) or out, anchored at `anchor` (viewport centre if `None`).
    pub fn step(&mut self, zoom_in: bool, anchor: Option<[f32; 2]>, vp: [f32; 2], px: [u32; 2]) {
        let cur = self.layout(vp, px, 1.0);
        let next = next_stop(cur.zoom, cur.fit_zoom, cur.min_zoom, cur.max_zoom, zoom_in);
        let at = anchor.unwrap_or([vp[0] * 0.5, vp[1] * 0.5]);
        self.zoom_to_at(next, at, vp, px, true);
    }

    /// Jumps to `1:1` (`100%`) anchored at viewport centre.
    pub fn set_actual(&mut self, vp: [f32; 2], px: [u32; 2]) {
        self.zoom_to_at(1.0, [vp[0] * 0.5, vp[1] * 0.5], vp, px, false);
    }

    /// Toggles Fit ↔ `1:1` (or `200%` when Fit is already `100%`), anchored at viewport point `anchor`.
    pub fn toggle_at(&mut self, anchor: [f32; 2], vp: [f32; 2], px: [u32; 2]) {
        let cur = self.layout(vp, px, 1.0);
        if cur.is_fit {
            let target = if cur.fit_zoom < TOGGLE_ACTUAL_MAX { 1.0 } else { TOGGLE_SMALL_ZOOM };
            self.zoom_to_at(target, anchor, vp, px, false);
        } else {
            self.set_fit();
        }
    }

    /// Translates the panned image by `(dx, dy)` logical points, clamped to viewport bounds.
    pub fn pan_by(&mut self, dx: f32, dy: f32, vp: [f32; 2], px: [u32; 2]) {
        let cur = self.layout(vp, px, 1.0);
        if !cur.pannable {
            return;
        }
        self.pan = clamp_pan([cur.pan[0] + dx, cur.pan[1] + dy], cur.draw, vp);
    }

    /// Handles pointer drag-to-pan on the image.
    pub fn drag(&mut self, d: &Drag, vp: [f32; 2], px: [u32; 2]) {
        self.drag_phase(d.phase, [d.dx, d.dy], d.cancelled(), vp, px);
    }

    fn drag_phase(&mut self, phase: Phase, delta: [f32; 2], cancelled: bool, vp: [f32; 2], px: [u32; 2]) {
        let cur = self.layout(vp, px, 1.0);
        match phase {
            Phase::Down => {
                self.dragging = cur.pannable;
                self.drag_origin = cur.pan;
            }
            Phase::Move => {
                if self.dragging && cur.pannable {
                    self.pan = clamp_pan([self.drag_origin[0] + delta[0], self.drag_origin[1] + delta[1]], cur.draw, vp);
                }
            }
            Phase::Up => {
                if self.dragging {
                    if cancelled {
                        self.pan = clamp_pan(self.drag_origin, cur.draw, vp);
                    } else if cur.pannable {
                        self.pan = clamp_pan([self.drag_origin[0] + delta[0], self.drag_origin[1] + delta[1]], cur.draw, vp);
                    }
                }
                self.dragging = false;
            }
        }
    }
}

fn fit_zoom(vp: [f32; 2], (nat_w, nat_h): (f32, f32)) -> f32 {
    if nat_w <= 0.0 || nat_h <= 0.0 {
        return 1.0;
    }
    let avail_w = (vp[0] * LIGHTBOX_MAX).max(1.0);
    let avail_h = (vp[1] - 2.0 * LIGHTBOX_BOTTOM_CLEAR).max(vp[1] * LIGHTBOX_FIT_MIN_H_FRAC).max(1.0);
    (avail_w / nat_w).min(avail_h / nat_h).min(1.0)
}

fn clamp_pan(pan: [f32; 2], draw: [f32; 2], vp: [f32; 2]) -> [f32; 2] {
    let max_x = ((draw[0] - vp[0]) * 0.5).max(0.0);
    let max_y = ((draw[1] - vp[1]) * 0.5).max(0.0);
    [pan[0].clamp(-max_x, max_x), pan[1].clamp(-max_y, max_y)]
}

fn snap_device(v: f32, scale: f32) -> f32 {
    let s = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    (v * s).round() / s
}

fn next_stop(current: f32, fit_zoom: f32, min_zoom: f32, max_zoom: f32, zoom_in: bool) -> f32 {
    let mut stops = Vec::with_capacity(LIGHTBOX_ZOOM_STOPS.len() + 2);
    stops.push(fit_zoom.clamp(min_zoom, max_zoom));
    stops.push(min_zoom);
    stops.extend(LIGHTBOX_ZOOM_STOPS.iter().copied().filter(|&s| s >= min_zoom && s <= max_zoom));
    stops.sort_by(f32::total_cmp);
    if zoom_in {
        stops.into_iter().find(|&s| s > current * (1.0 + STEP_MARGIN)).unwrap_or(max_zoom)
    } else {
        stops.into_iter().rev().find(|&s| s < current * (1.0 - STEP_MARGIN)).unwrap_or(min_zoom)
    }
}

/// Clamps per-event ticks and pixel deltas so macOS scroll acceleration cannot explode the exponential zoom factor.
fn wheel_zoom_factor(ev: &WheelEvent) -> Option<f32> {
    match ev.ticks {
        Some(t) if t.is_finite() && t != 0.0 => {
            Some(LIGHTBOX_WHEEL_STEP.powf(t.clamp(-LIGHTBOX_WHEEL_MAX_TICKS, LIGHTBOX_WHEEL_MAX_TICKS)))
        }
        Some(_) => None,
        None => {
            let dy = ev.unrouted_dy.unwrap_or(ev.dy);
            if !dy.is_finite() || dy == 0.0 {
                return None;
            }
            Some((dy.clamp(-LIGHTBOX_WHEEL_MAX_DY, LIGHTBOX_WHEEL_MAX_DY) / LIGHTBOX_WHEEL_DIVISOR).exp())
        }
    }
}

/// Gestures and keys on the picture on top, `px` its size in pixels.
impl Lightbox {
    pub fn set_actual_here(&mut self, px: [u32; 2]) {
        self.set_actual(self.viewport, px);
    }

    pub fn step_here(&mut self, zoom_in: bool, px: [u32; 2]) {
        self.step(zoom_in, None, self.viewport, px);
    }

    pub fn magnify(&mut self, ev: MagnifyEvent, px: [u32; 2]) {
        if !ev.cancelled && ev.delta != 0.0 {
            self.zoom_by_at(1.0 + ev.delta, [ev.x, ev.y], self.viewport, px);
        }
    }

    pub fn wheel(&mut self, ev: WheelEvent, px: [u32; 2]) {
        if ev.cancelled {
            return;
        }
        if ev.mods.cmd || !ev.precise {
            if !ev.momentum
                && let Some(factor) = wheel_zoom_factor(&ev)
            {
                self.zoom_by_at(factor, [ev.x, ev.y], self.viewport, px);
            }
        } else if ev.dx != 0.0 || ev.dy != 0.0 {
            self.pan_by(ev.dx, ev.dy, self.viewport, px);
        }
    }

    /// False for a key the lightbox leaves to the window.
    pub fn key(&mut self, ev: &KeyEvent, px: [u32; 2]) -> bool {
        if ev.mods.alt || ev.mods.ctrl {
            return false;
        }
        let vp = self.viewport;
        let step = if ev.mods.shift { LIGHTBOX_PAN_FAST } else { LIGHTBOX_PAN_STEP };
        match &ev.key {
            Key::Command('+' | '=') => self.step(true, None, vp, px),
            Key::Command('-' | '_') => self.step(false, None, vp, px),
            Key::Command('0') => self.set_fit(),
            Key::Command('1') => self.set_actual(vp, px),
            Key::Text(t) if !ev.mods.cmd && matches!(t.as_str(), "+" | "=") => self.step(true, None, vp, px),
            Key::Text(t) if !ev.mods.cmd && matches!(t.as_str(), "-" | "_") => self.step(false, None, vp, px),
            Key::Text(t) if !ev.mods.cmd && t == "0" => self.set_fit(),
            Key::Text(t) if !ev.mods.cmd && t == "1" => self.set_actual(vp, px),
            Key::Left if !ev.mods.cmd => self.pan_by(step, 0.0, vp, px),
            Key::Right if !ev.mods.cmd => self.pan_by(-step, 0.0, vp, px),
            Key::Up if !ev.mods.cmd => self.pan_by(0.0, step, vp, px),
            Key::Down if !ev.mods.cmd => self.pan_by(0.0, -step, vp, px),
            _ => return false,
        }
        true
    }
}

/// The lightbox's handlers, on whichever window shows one.
impl crate::WindowShell {
    pub fn close_image(&mut self) {
        self.body.controller_mut().close_image();
    }

    /// Keeps the lightbox open when a press lands on the floating pill's non-button padding.
    pub fn keep_lightbox(&mut self) {}

    /// Whether an image is up for `act` to move.
    fn on_lightbox(&mut self, act: impl FnOnce(&mut Lightbox, [u32; 2])) -> bool {
        let shown = self.body.controller_mut().lightbox();
        shown.map(|(lightbox, px)| act(lightbox, px)).is_some()
    }

    /// Layout callback on the lightbox scrim: keeps the cached viewport size in sync without re-running the view.
    pub fn lightbox_at(&mut self, w: f32, h: f32, tx: &mut Tx) {
        let mut moved = false;
        self.on_lightbox(|l, _| {
            moved = l.viewport != [w, h];
            l.viewport_at(w, h);
        });
        if !moved {
            tx.live_only();
        }
    }

    pub fn lightbox_fit(&mut self) {
        self.on_lightbox(|l, _| l.set_fit());
    }

    pub fn lightbox_actual(&mut self) {
        self.on_lightbox(Lightbox::set_actual_here);
    }

    pub fn lightbox_step(&mut self, zoom_in: bool) {
        self.on_lightbox(|l, px| l.step_here(zoom_in, px));
    }

    pub fn lightbox_magnify(&mut self, ev: MagnifyEvent, _tx: &mut Tx) -> bool {
        self.on_lightbox(|l, px| l.magnify(ev, px))
    }

    pub fn lightbox_smart_magnify(&mut self, x: f32, y: f32, _tx: &mut Tx) -> bool {
        self.on_lightbox(|l, px| l.toggle_at([x, y], l.viewport, px))
    }

    pub fn lightbox_wheel(&mut self, ev: WheelEvent, _tx: &mut Tx) -> bool {
        self.on_lightbox(|l, px| l.wheel(ev, px))
    }

    pub fn lightbox_double_press(&mut self, tx: &mut Tx) {
        let at = tx.press_point().map(|p| [p.window_x, p.window_y]);
        self.on_lightbox(|l, px| l.toggle_at(at.unwrap_or(l.viewport.map(|v| v * 0.5)), l.viewport, px));
    }

    pub fn lightbox_drag(&mut self, d: &mut Drag, _tx: &mut Tx) {
        self.on_lightbox(|l, px| l.drag(d, l.viewport, px));
    }
}

impl State {
    /// The image id of the topmost lightbox overlay, if one is active.
    pub fn lightbox_id(&self) -> Option<u64> {
        match &self.overlays.layers().last()?.surface {
            Surface::Lightbox(id, _) => Some(*id),
            _ => None,
        }
    }

    pub(crate) fn lightbox_shown(&mut self) -> Option<(&mut Lightbox, [u32; 2])> {
        let px = self.transcript.images.get(self.lightbox_id()?)?.size()?;
        Some((&mut self.lightbox, px))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_anchored_zoom_keeps_anchor_texel_fixed() {
        let vp = [1280.0, 800.0];
        let px = [2400, 1500];
        let mut lb = Lightbox::default();
        let before = lb.layout(vp, px, 2.0);
        let anchor = [900.0, 520.0];
        // Anchor's normalised position in image pixels before zoom.
        let img_x_before = (anchor[0] - before.pos[0]) / before.zoom;
        let img_y_before = (anchor[1] - before.pos[1]) / before.zoom;

        lb.zoom_to_at(2.0, anchor, vp, px, false);
        let after = lb.layout(vp, px, 2.0);
        let img_x_after = (anchor[0] - after.pos[0]) / after.zoom;
        let img_y_after = (anchor[1] - after.pos[1]) / after.zoom;
        assert!((img_x_before - img_x_after).abs() < 1.0, "x drifted: {img_x_before} vs {img_x_after}");
        assert!((img_y_before - img_y_after).abs() < 1.0, "y drifted: {img_y_before} vs {img_y_after}");
    }

    #[test]
    fn small_image_opens_at_natural_size_and_toggles_to_200() {
        let vp = [1280.0, 800.0];
        let px = [400, 300];
        let mut lb = Lightbox::default();
        let fit = lb.layout(vp, px, 2.0);
        assert!((fit.zoom - 1.0).abs() < 1e-4);
        assert!(fit.is_fit);
        assert!(!fit.pannable);

        lb.toggle_at([640.0, 400.0], vp, px);
        let zoomed = lb.layout(vp, px, 2.0);
        assert!((zoomed.zoom - 2.0).abs() < 1e-4);

        lb.toggle_at([640.0, 400.0], vp, px);
        assert!(lb.layout(vp, px, 2.0).is_fit);
    }

    #[test]
    fn pan_clamps_to_overflowing_edges_and_snaps_to_device_pixels() {
        let vp = [1000.0, 600.0];
        let px = [2000, 1200];
        let mut lb = Lightbox::default();
        lb.set_actual(vp, px);
        lb.pan_by(9999.0, -9999.0, vp, px);
        let l = lb.layout(vp, px, 2.0);
        assert_eq!(l.pan, [500.0, -300.0]);
        assert_eq!((l.pos[0] * 2.0).fract(), 0.0);
        assert_eq!((l.pos[1] * 2.0).fract(), 0.0);
    }

    #[test]
    fn fit_keeps_whole_tall_image_below_min_zoom_stop() {
        let vp = [1280.0, 800.0];
        let px = [1280, 12000];
        let mut lb = Lightbox::default();
        let fit = lb.layout(vp, px, 2.0);
        assert!(fit.fit_zoom < 0.10, "fixture must fit below 10%: {}", fit.fit_zoom);
        assert_eq!(fit.zoom, fit.fit_zoom);
        assert!(fit.is_fit);
        assert!(!fit.pannable, "Fit must not crop: draw {:?} in {vp:?}", fit.draw);
        assert!(fit.draw[1] <= vp[1] && fit.draw[0] <= vp[0]);
        assert!(!fit.can_zoom_out);

        lb.step(true, None, vp, px);
        assert!((lb.layout(vp, px, 2.0).zoom - LIGHTBOX_MIN_ZOOM).abs() < 1e-4);
        lb.step(false, None, vp, px);
        assert!(lb.layout(vp, px, 2.0).is_fit);
    }

    #[test]
    fn step_in_from_fit_just_below_a_stop_advances_past_fit() {
        let vp = [1280.0, 480.0];
        let px = [600, 1400];
        let mut lb = Lightbox::default();
        let fit = lb.layout(vp, px, 2.0).fit_zoom;
        assert!(fit < LIGHTBOX_MIN_ZOOM && LIGHTBOX_MIN_ZOOM - fit < ZOOM_EPS, "fixture must sit within ZOOM_EPS below 25%: {fit}");

        lb.step(true, None, vp, px);
        let zoom = lb.layout(vp, px, 2.0).zoom;
        assert!((zoom - LIGHTBOX_MIN_ZOOM).abs() < 1e-4, "+ from Fit {fit} should reach 25%, got {zoom}");
        lb.step(true, None, vp, px);
        assert!((lb.layout(vp, px, 2.0).zoom - 0.33).abs() < 1e-4);
    }

    #[test]
    fn zoom_mid_drag_ends_drag_so_pan_does_not_snap_back() {
        let vp = [1000.0, 600.0];
        let px = [2000, 1200];
        let mut lb = Lightbox::default();
        lb.set_actual(vp, px);
        lb.drag_phase(Phase::Down, [0.0, 0.0], false, vp, px);
        lb.drag_phase(Phase::Move, [100.0, 50.0], false, vp, px);
        assert!(lb.dragging());

        lb.zoom_to_at(2.0, [800.0, 150.0], vp, px, false);
        assert!(!lb.dragging());
        let zoomed = lb.layout(vp, px, 1.0).pan;

        lb.drag_phase(Phase::Move, [120.0, 60.0], false, vp, px);
        assert_eq!(lb.layout(vp, px, 1.0).pan, zoomed);
        lb.drag_phase(Phase::Up, [120.0, 60.0], false, vp, px);
        assert_eq!(lb.layout(vp, px, 1.0).pan, zoomed);
    }

    #[test]
    fn wheel_zoom_clamps_accelerated_ticks_and_large_pixel_deltas() {
        let one = wheel_zoom_factor(&WheelEvent::new(0.0, 40.0).ticks(Some(1.0))).unwrap();
        assert!((one - LIGHTBOX_WHEEL_STEP).abs() < 1e-5);

        let half = wheel_zoom_factor(&WheelEvent::new(0.0, 20.0).ticks(Some(0.5))).unwrap();
        assert!((half - LIGHTBOX_WHEEL_STEP.powf(0.5)).abs() < 1e-5);

        let accel_in = wheel_zoom_factor(&WheelEvent::new(0.0, 400.0).ticks(Some(10.0))).unwrap();
        assert!((accel_in - LIGHTBOX_WHEEL_STEP).abs() < 1e-5, "accelerated ticks must clamp: {accel_in}");

        let accel_out = wheel_zoom_factor(&WheelEvent::new(0.0, -400.0).ticks(Some(-10.0))).unwrap();
        assert!((accel_out - LIGHTBOX_WHEEL_STEP.recip()).abs() < 1e-5, "negative accelerated ticks must clamp: {accel_out}");

        let precise_spike = wheel_zoom_factor(&WheelEvent::new(0.0, 400.0).precise(true)).unwrap();
        let max_precise = (LIGHTBOX_WHEEL_MAX_DY / LIGHTBOX_WHEEL_DIVISOR).exp();
        assert!((precise_spike - max_precise).abs() < 1e-5);

        assert_eq!(wheel_zoom_factor(&WheelEvent::new(0.0, 0.0).ticks(Some(0.0))), None);
        assert_eq!(wheel_zoom_factor(&WheelEvent::new(0.0, 0.0).precise(true)), None);
        assert_eq!(wheel_zoom_factor(&WheelEvent::new(0.0, f32::NAN).ticks(Some(f32::NAN))), None);
    }
}
