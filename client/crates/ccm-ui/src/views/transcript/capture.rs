//! Copy as image's picture (`lib/messageImage.ts`): the turn rebuilt by the same row builders in a headless runtime of
//! its own, on the transcript's background with `CAPTURE_PAD` round it and none of its hover chrome, its diffs drawn
//! from states of its own over the same hunks. The card's laid-out height (not the runtime's content height) sizes
//! the picture, drawn at `transcript::capture_scale` and encoded as a PNG for the clipboard. Everything it reads is a
//! `Job` sent from the window, so it runs on a worker thread: the app hands `render` to `Shared` as its `Draw`.

use std::collections::HashMap;
use std::rc::Rc;

use ccm_domain::backend::transcript::Turn;
use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
use rune::{ClipboardImage, Cx, El, Env, Runtime, col};
use rune_kit::diff::{DiffState, parse};

use super::ctx::RowCtx;
use super::embed::{Embed, diff_view};
use super::row;
use crate::state::capture::Job;
use crate::state::transcript::{Row, open_diffs};
use crate::tokens::size;
use crate::tokens::transcript::{CAPTURE_FRAME, CAPTURE_MAX_PX, CAPTURE_MEASURE_SCALE, CAPTURE_PAD, CAPTURE_SETTLE_FRAMES};
use crate::transcript::capture_scale;

/// The copy's own state: the row, how to draw it, and the diffs its open cards hold.
struct Shot {
    row: Row,
    turn: Turn,
    cx: RowCtx,
    diffs: HashMap<String, (u64, DiffState)>,
    none: DiffState,
}

impl Shot {
    fn diff(&self, key: &str) -> &DiffState {
        self.diffs.get(key).map_or(&self.none, |(_, d)| d)
    }

    fn diff_mut(&mut self, key: &str) -> &mut DiffState {
        &mut self.diffs.entry(key.to_owned()).or_default().1
    }
}

/// The element the turn is drawn in, whose rect is the picture.
const CARD: &str = "capture";

impl Embed for Shot {
    fn diff(&self, key: &str, head: El, cx: &RowCtx) -> El {
        let (get, put) = (key.to_owned(), key.to_owned());
        let id = self.diffs.get(key).map_or(0, |(id, _)| *id);
        diff_view(self, key, id, head, move |s: &Shot| s.diff(&get), move |s: &mut Shot| s.diff_mut(&put), cx)
    }

    fn actions(&self, _: &Row, _: &RowCtx) -> Option<El> {
        None
    }
}

fn view(s: &Shot, _: &mut Cx<Shot>) -> El {
    let p = s.cx.t.p;
    let card = col().key(CARD).w_full().padding(CAPTURE_PAD).fill(p.bg).child(row::build(&s.row, &s.turn, &s.cx, s));
    col().w_full().h_full().fill(p.bg).child(card)
}

/// The turn `job` holds as a PNG for the clipboard, or why it could not be drawn.
pub fn render(job: Job) -> Result<ClipboardImage, String> {
    render_within(job, CAPTURE_MAX_PX)
}

/// `render` with a picture at most `max_px` device pixels down: a turn that would need less than half scale to fit
/// is too tall to capture.
pub fn render_within(job: Job, max_px: f32) -> Result<ClipboardImage, String> {
    let cx = RowCtx::new(&job.theme, job.mode, Some(job.text_w), Rc::default());
    let diffs =
        open_diffs(&job.row).into_iter().zip(1..).map(|((key, hunks), id)| (key, (id, DiffState::new(parse(&hunks.patch))))).collect();
    let width = job.text_w + CAPTURE_PAD + CAPTURE_PAD;
    let dark = job.theme.p.dark;
    let shot = Shot { row: job.row, turn: job.turn, cx, diffs, none: DiffState::default() };
    let mut rt = Runtime::new(shot, view, (width, max_px), Env::new(dark, CAPTURE_MEASURE_SCALE));
    rt.frame(CAPTURE_FRAME);
    let height = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(CARD)).map_or(size::ZERO, |e| e.rect[3]);
    let scale = capture_scale(height, max_px).ok_or_else(|| "Message too tall to capture".to_owned())?;
    rt.set_viewport((width, height), scale);
    rt.settle_all();
    for _ in 0..CAPTURE_SETTLE_FRAMES {
        if !rt.frame(CAPTURE_FRAME) {
            break;
        }
    }
    let (w, h) = ((width * scale).ceil() as u32, (height * scale).ceil() as u32);
    let gpu = Gpu::try_new(Gpu::instance(), None)?;
    let target = Offscreen::new(&gpu.device, w, h);
    Renderer::new(&gpu.device, OFFSCREEN_FORMAT).render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
    ClipboardImage::from_rgba(w, h, &target.read(&gpu.device)).ok_or_else(|| "The picture is too large for the clipboard".to_owned())
}
