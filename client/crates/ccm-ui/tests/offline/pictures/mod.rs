//! The picture matrix: each case (`cases.rs` and the files beside it) a `TestApp` on the captured sessions at its window
//! sizes (a sidebar case once more with the sidebar at its narrowest; `chat::SHORT` at the smallest window and the
//! narrow one; `chat::NARROW_PANE` and `tasks::NARROW_PANE` at the smallest window in large type; `chat_menus::EVERY_SIZE`
//! and `vendors::EVERY_SIZE` at all three), brought to its state through Rune's real input and the hosts `ccm-replay` plays, settled, checked for
//! the keys it must show and for every layout invariant (`invariants.rs`). Every runtime runs with `support::strict`'s
//! `set_paint_keep_strict(true)`, the in-process equal of `RUNE_PAINT_KEEP_STRICT=1`. Plain runs verify dark mode
//! across every case (reusing one `TestApp` across window sizes via `set_viewport` unless the setup depends on initial
//! geometry) plus a light-mode and offscreen Metal smoke draw; `CCM_WRITE_SNAPS=1` draws every case in both dark and
//! light and writes each picture as `<case>[-min-sidebar]-<dark|light>-<W>x<H>.png` under `target/tmp/snaps/`
//! (`support::snap_path`) for the visual pass; `CCM_SNAPS_ONLY=<prefix>,…` runs only the cases whose names start so.

mod archive;
mod automations;
mod cards;
mod cases;
mod chat;
mod chat_cards;
mod chat_menus;
mod codex;
mod dialogs;
mod find;
mod invariants;
mod marks;
mod negative;
mod negative_transcript;
mod notices;
mod opencode;
mod projects;
mod remote;
mod retitle;
mod select;
mod sidebar_states;
mod tasks;
mod todos;
mod transcript;
mod update;
mod usage;
mod vendors;
mod workers;

use std::collections::BTreeMap;
use std::sync::OnceLock;

use ccm_ui::WindowShell;
use rune::Runtime;
use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer, write_png};

use ccm_ui::tokens::layout::SIDEBAR_MIN;

use crate::support::{NARROW, SCALE, Seed, TestApp, gpu_slot, snap_path};
use invariants::{Node, violations};

/// What the dark pictures of each mode's card stops show of each card, by mode and size.
type Coverage = BTreeMap<String, cards::Seen>;

/// The window's opening size and the narrow one.
const SIZES: [(f32, f32); 2] = [ccm_ui::tokens::WINDOW, NARROW];
/// `chat::SHORT`'s sizes: the smallest window, which squeezes the header and the box, and the narrow one.
const SHORT_SIZES: [(f32, f32); 2] = [ccm_ui::tokens::MIN_WINDOW, NARROW];
/// `chat::NARROW_PANE`'s one size: the smallest window, whose main pane its large type makes narrow.
const NARROW_PANE_SIZES: [(f32, f32); 1] = [ccm_ui::tokens::MIN_WINDOW];
/// `chat_menus::EVERY_SIZE`'s: the opening window, the narrow one and the smallest.
const EVERY_SIZES: [(f32, f32); 3] = [ccm_ui::tokens::WINDOW, NARROW, ccm_ui::tokens::MIN_WINDOW];

/// A slice of cases and the window sizes they run at.
struct Spec {
    cases: &'static [Case],
    sizes: &'static [(f32, f32)],
    fresh_per_size: bool,
}

const fn spec(cases: &'static [Case], sizes: &'static [(f32, f32)]) -> Spec {
    Spec { cases, sizes, fresh_per_size: false }
}

const fn fresh_spec(cases: &'static [Case], sizes: &'static [(f32, f32)]) -> Spec {
    Spec { cases, sizes, fresh_per_size: true }
}

const GROUP_CASES: &[Spec] = &[spec(&cases::CASES, &SIZES)];
const GROUP_SIDEBAR_STATES: &[Spec] = &[spec(&sidebar_states::CASES, &SIZES)];
// Split the 36-case transcript suite into three balanced slices so libtest runs them in parallel.
const TRANSCRIPT_SPLIT: (&[Case], &[Case], &[Case]) = {
    let (a, rest) = transcript::CASES.split_at(7);
    let (b, c) = rest.split_at(13);
    (a, b, c)
};
const GROUP_TRANSCRIPT_A: &[Spec] = &[spec(TRANSCRIPT_SPLIT.0, &SIZES)];
const GROUP_TRANSCRIPT_B: &[Spec] = &[spec(TRANSCRIPT_SPLIT.1, &SIZES)];
const GROUP_TRANSCRIPT_C: &[Spec] = &[spec(TRANSCRIPT_SPLIT.2, &SIZES)];
const GROUP_CARDS_CLAUDE: &[Spec] = &[fresh_spec(&cards::EVERYTHING_CLAUDE, &SIZES)];
const GROUP_CARDS_AGY: &[Spec] = &[fresh_spec(&cards::EVERYTHING_AGY, &SIZES)];
const GROUP_CARDS_DEFAULT: &[Spec] = &[fresh_spec(&cards::DEFAULT, &SIZES), fresh_spec(&cards::CASES, &SIZES)];
const GROUP_CHAT: &[Spec] = &[
    spec(&chat::CASES, &SIZES),
    spec(&chat::SHORT, &SHORT_SIZES),
    spec(&chat::NARROW_PANE, &NARROW_PANE_SIZES),
    spec(&chat_cards::CASES, &SIZES),
];
const GROUP_CHAT_MENUS: &[Spec] = &[spec(&chat_menus::CASES, &SIZES), fresh_spec(&chat_menus::EVERY_SIZE, &EVERY_SIZES)];
const GROUP_VENDORS: &[Spec] =
    &[fresh_spec(&vendors::EVERY_SIZE, &EVERY_SIZES), spec(&vendors::CASES, &SIZES), spec(&vendors::NARROW_PANE, &NARROW_PANE_SIZES)];
const GROUP_CODEX: &[Spec] = &[spec(&codex::CASES, &SIZES)];
const GROUP_OPENCODE: &[Spec] = &[spec(&opencode::CASES, &SIZES), fresh_spec(&opencode::CARDS, &SIZES)];
const GROUP_DIALOGS: &[Spec] = &[spec(&dialogs::CASES, &SIZES)];
const GROUP_FIND_NOTICES: &[Spec] = &[spec(&find::CASES, &SIZES), spec(&notices::CASES, &SIZES)];
const GROUP_MARKS_SELECT: &[Spec] = &[spec(&marks::CASES, &SIZES), spec(&select::CASES, &SIZES)];
const GROUP_TASKS_REMOTE: &[Spec] =
    &[spec(&tasks::CASES, &SIZES), spec(&tasks::NARROW_PANE, &NARROW_PANE_SIZES), spec(&remote::CASES, &SIZES)];
const GROUP_SIDEBAR_EXTRAS: &[Spec] = &[spec(&retitle::CASES, &SIZES), spec(&update::CASES, &SIZES), spec(&usage::CASES, &SIZES)];
const GROUP_WORKERS: &[Spec] = &[spec(&workers::CASES, &SIZES)];
const GROUP_ARCHIVE: &[Spec] = &[spec(&archive::CASES, &SIZES)];
// Two halves, which libtest runs side by side.
const AUTOMATIONS_SPLIT: (&[Case], &[Case]) = automations::CASES.split_at(10);
const GROUP_AUTOMATIONS_OVERVIEW: &[Spec] = &[spec(AUTOMATIONS_SPLIT.0, &SIZES)];
const GROUP_AUTOMATIONS_RUN: &[Spec] = &[spec(AUTOMATIONS_SPLIT.1, &SIZES)];
// Two balanced halves, which libtest runs side by side.
const PROJECTS_SPLIT: (&[Case], &[Case]) = projects::CASES.split_at(14);
const GROUP_PROJECTS_EDITS: &[Spec] = &[fresh_spec(PROJECTS_SPLIT.0, &SIZES)];
const GROUP_PROJECTS_NEW: &[Spec] = &[fresh_spec(PROJECTS_SPLIT.1, &SIZES)];

const GROUP_TODOS: &[Spec] = &[spec(&todos::WINDOWS, &EVERY_SIZES), spec(&todos::SESSIONS, &SIZES)];
// Two halves, which libtest runs side by side.
const SURFACES_SPLIT: (&[Case], &[Case]) = todos::SURFACES.split_at(6);
const GROUP_TODOS_SURFACES: &[Spec] = &[spec(SURFACES_SPLIT.0, &EVERY_SIZES)];
const GROUP_TODOS_EDITS: &[Spec] = &[spec(SURFACES_SPLIT.1, &EVERY_SIZES)];

/// Every picture group, used to validate `CCM_SNAPS_ONLY` prefixes globally across the split test functions.
const ALL_GROUPS: &[&[Spec]] = &[
    GROUP_CASES,
    GROUP_SIDEBAR_STATES,
    GROUP_TRANSCRIPT_A,
    GROUP_TRANSCRIPT_B,
    GROUP_TRANSCRIPT_C,
    GROUP_CARDS_CLAUDE,
    GROUP_CARDS_AGY,
    GROUP_CARDS_DEFAULT,
    GROUP_CHAT,
    GROUP_CHAT_MENUS,
    GROUP_VENDORS,
    GROUP_CODEX,
    GROUP_OPENCODE,
    GROUP_DIALOGS,
    GROUP_FIND_NOTICES,
    GROUP_MARKS_SELECT,
    GROUP_TASKS_REMOTE,
    GROUP_SIDEBAR_EXTRAS,
    GROUP_WORKERS,
    GROUP_ARCHIVE,
    GROUP_AUTOMATIONS_OVERVIEW,
    GROUP_AUTOMATIONS_RUN,
    GROUP_PROJECTS_EDITS,
    GROUP_PROJECTS_NEW,
    GROUP_TODOS,
    GROUP_TODOS_SURFACES,
    GROUP_TODOS_EDITS,
];

/// The cases whose picture is of what the pointer hovers. Every other case's pointer leaves the window before its
/// picture, so no hover left from its clicks and wheels shows.
const HOVERS: [&str; 10] = [
    "turn-actions",
    "turn-actions-prompt",
    "transcript-commands-hover",
    "transcript-commands-long-hover",
    "row-origin-hover",
    "usage-popover",
    "usage-states",
    "projects-hover",
    "projects-hover-more",
    "projects-hover-fold",
];

/// Cases whose `setup` depends on initial viewport geometry (scroll offset, pointer coordinates, drag clamp, or
/// setup-time layout assertions) and therefore start fresh at each window size instead of resizing via `set_viewport`.
const FRESH_PER_SIZE: [&str; 43] = [
    "archive-open",
    "row-menu-bottom",
    "sidebar-max",
    "menu-new-folder",
    "transcript-torture-rtl",
    "transcript-torture-emoji",
    "transcript-torture-table",
    "transcript-torture-nesting",
    "transcript-torture-long",
    "transcript-torture-code",
    "transcript-torture-empty",
    "transcript-cards-claude-mid",
    "transcript-cards-agy-mid",
    "transcript-images",
    "transcript-images-result",
    "lightbox-zoomed",
    "transcript-image-links",
    "transcript-relative-images",
    "transcript-archived-images",
    "transcript-image-only",
    "transcript-image-focused",
    "transcript-image-worded",
    "transcript-commands-menu",
    "find-long",
    "find-card",
    "find-diff",
    "lane-fork-origin",
    "miss-hidden",
    "turn-menu",
    "select-across",
    "settings-sessions",
    "settings-behavior",
    "settings-about",
    "menu-default-project",
    "menu-default-provider",
    "menu-default-mode",
    "menu-font",
    "codex-fork",
    "opencode-fork",
    "chat-opencode-stopped",
    "row-menu-regenerate",
    "row-retitle-asking",
    "usage-pace",
];

/// Layout bugs the captured sessions show, each tracked by its `proj todo`: the todo and what its failures say. Each
/// must still fail in a full run, so a fix fails here until its line goes.
const KNOWN: [(&str, &str); 0] = [];
/// At most this much virtual time settles a case.
const SETTLE_S: f64 = 1.0;
const FRAME: f64 = 1.0 / 60.0;

/// A case: what its app starts on, the input that brings it to its state, the keys its picture must show, and whether
/// what it shows is in the sidebar (so it renders at the narrowest too).
pub struct Case {
    pub name: &'static str,
    pub seed: fn() -> Seed,
    pub setup: fn(&mut TestApp, (f32, f32)),
    pub shows: &'static [&'static str],
    pub sidebar: bool,
}

/// The captured sessions with nothing seeded.
pub fn plain() -> Seed {
    Seed::new()
}

fn check_state(
    case: &Case,
    rt: &mut Runtime<WindowShell>,
    size: (f32, f32),
    dark: bool,
    min_sidebar: bool,
    draw: Option<(&Gpu, &mut Option<Renderer>)>,
    seen: Option<&mut Coverage>,
) -> Vec<String> {
    let variant = if min_sidebar { "-min-sidebar" } else { "" };
    let name = format!("{}{variant}-{}-{}x{}", case.name, if dark { "dark" } else { "light" }, size.0, size.1);
    if let Some((mode, seen)) = cards::coverage(case).filter(|_| dark).zip(seen) {
        cards::gather(rt, seen.entry(format!("{mode} at {size:?}")).or_default());
    }
    let nodes: Vec<Node> = rt.elements().into_iter().map(Node::from_info).collect();
    let ids: Vec<String> = rt.state.open_window_keys().iter().map(ToString::to_string).collect();
    let mut failures: Vec<String> = violations(&nodes, size, &ids).into_iter().map(|v| format!("{name}: {v}")).collect();
    for key in case.shows {
        if !nodes.iter().any(|n| n.live && n.key.as_deref() == Some(key)) {
            failures.push(format!("{name}: shows no {key:?}"));
        }
    }
    if !HOVERS.contains(&case.name) {
        let drawn = |n: &&Node| n.live && n.visible[2] > 0.0 && n.visible[3] > 0.0;
        let left = nodes.iter().filter(drawn).filter(|n| n.key.as_deref() == Some("actions"));
        failures.extend(left.map(|n| format!("{name}: a turn's hover actions show at {:?}, left by the pointer", n.rect)));
    }
    if let Some((gpu, renderer)) = draw {
        picture(rt, gpu, renderer, size, &name);
    }
    failures
}

/// `case` brought to its state at `size` in its appearance, settled.
fn staged(case: &Case, size: (f32, f32), dark: bool, min_sidebar: bool) -> TestApp {
    let mut seed = (case.seed)().size(size);
    if !dark {
        seed = seed.light();
    }
    if min_sidebar {
        seed = seed.settings(|c| c.ui.sidebar_width = SIDEBAR_MIN);
    }
    let mut app = seed.start();
    (case.setup)(&mut app, size);
    if !HOVERS.contains(&case.name) {
        app.rt.pointer_leave();
    }
    rest(&mut app.rt);
    app
}

/// Frames until two in a row move nothing (the second lands what a layout handler changed in the first), or `SETTLE_S`
/// of them.
fn rest(rt: &mut Runtime<WindowShell>) {
    let (mut t, mut quiet) = (0.0, 0);
    while t < SETTLE_S && quiet < 2 {
        quiet = if rt.frame(FRAME) { 0 } else { quiet + 1 };
        t += FRAME;
    }
}

/// Draws the runtime offscreen with the runtime's own renderer (its glyph atlas uploads only what changed since its
/// last render), writing the PNG only under `CCM_WRITE_SNAPS=1`.
fn picture(rt: &mut Runtime<WindowShell>, gpu: &Gpu, renderer: &mut Option<Renderer>, (w, h): (f32, f32), name: &str) {
    let _slot = gpu_slot::take();
    let renderer = renderer.get_or_insert_with(|| Renderer::new(&gpu.device, OFFSCREEN_FORMAT));
    let (pw, ph) = ((w * SCALE) as u32, (h * SCALE) as u32);
    let target = Offscreen::new(&gpu.device, pw, ph);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, rt);
    let Some(path) = snap_path(name) else { return };
    let rgba = target.read(&gpu.device);
    write_png(&path, pw, ph, &rgba).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
}

/// Shared headless GPU device across picture tests, created on a slot once per process.
fn make_device() -> Gpu {
    let _slot = gpu_slot::take();
    Gpu::test_headless().unwrap_or_else(|| panic!("the pictures need a GPU adapter"))
}

fn device() -> &'static Gpu {
    static GPU: OnceLock<Gpu> = OnceLock::new();
    GPU.get_or_init(make_device)
}

fn matches_only(name: &str, only: &str) -> bool {
    only.split(',').any(|prefix| name.starts_with(prefix))
}

fn validated_only() -> Option<String> {
    let names = std::env::var("CCM_SNAPS_ONLY").ok()?;
    let prefixes: Vec<&str> = names.split(',').collect();
    assert!(prefixes.iter().all(|p| !p.is_empty()), "CCM_SNAPS_ONLY={names:?} contains an empty prefix");
    let unmatched: Vec<&str> = prefixes
        .into_iter()
        .filter(|prefix| !ALL_GROUPS.iter().flat_map(|g| g.iter()).flat_map(|s| s.cases).any(|c| c.name.starts_with(prefix)))
        .collect();
    assert!(unmatched.is_empty(), "CCM_SNAPS_ONLY={names} names no case for prefix(es): {}", unmatched.join(", "));
    Some(names)
}

fn matches_case(says: &str, name: &str) -> bool {
    says.strip_prefix(name)
        .is_some_and(|rest| rest.starts_with("-dark-") || rest.starts_with("-light-") || rest.starts_with("-min-sidebar-"))
}

#[derive(Clone, Copy)]
struct Variant {
    dark: bool,
    min_sidebar: bool,
    draw_all: bool,
    smoke_first: bool,
}

fn run_variant(case: &Case, spec: &Spec, variant: Variant, mut seen: Option<&mut Coverage>) -> Vec<String> {
    let mut failures = Vec::new();
    let fresh = variant.draw_all
        || spec.fresh_per_size
        || spec.sizes.len() <= 1
        || FRESH_PER_SIZE.contains(&case.name)
        || HOVERS.contains(&case.name);
    if fresh {
        for (idx, &size) in spec.sizes.iter().enumerate() {
            let mut app = staged(case, size, variant.dark, variant.min_sidebar);
            let draw = variant.draw_all || (variant.smoke_first && idx == 0);
            let mut renderer = None;
            let target = draw.then(|| (device(), &mut renderer));
            failures.extend(check_state(case, &mut app.rt, size, variant.dark, variant.min_sidebar, target, seen.as_deref_mut()));
        }
    } else {
        let mut app = staged(case, spec.sizes[0], variant.dark, variant.min_sidebar);
        // Keep one Renderer per runtime so its glyph atlas stays in sync across resized frames.
        let mut renderer = None;
        for (idx, &size) in spec.sizes.iter().enumerate() {
            if idx > 0 {
                app.rt.set_viewport(size, SCALE);
                rest(&mut app.rt);
            }
            let draw = variant.draw_all || (variant.smoke_first && idx == 0);
            let target = draw.then(|| (device(), &mut renderer));
            failures.extend(check_state(case, &mut app.rt, size, variant.dark, variant.min_sidebar, target, seen.as_deref_mut()));
        }
    }
    failures
}

fn run_group(specs: &[Spec], light_smoke: bool, mut seen: Option<&mut Coverage>) {
    let only = validated_only();
    let write_snaps = std::env::var("CCM_WRITE_SNAPS").as_deref() == Ok("1");
    let appearances: &[bool] = if write_snaps { &[true, false] } else { &[true] };
    let mut failures = Vec::new();
    let mut smoked = false;
    for spec in specs {
        for case in spec.cases {
            if only.as_ref().is_some_and(|names| !matches_only(case.name, names)) {
                continue;
            }
            let sidebar_modes: &[bool] = if case.sidebar { &[false, true] } else { &[false] };
            for &min_sidebar in sidebar_modes {
                for &dark in appearances {
                    let smoke_first = !write_snaps && light_smoke && !smoked;
                    smoked |= smoke_first;
                    let variant = Variant { dark, min_sidebar, draw_all: write_snaps, smoke_first };
                    failures.extend(run_variant(case, spec, variant, seen.as_deref_mut()));
                }
            }
        }
    }
    if light_smoke
        && !write_snaps
        && only.is_none()
        && let Some(first_spec) = specs.first()
        && let Some(first_case) = first_spec.cases.first()
    {
        let variant = Variant { dark: false, min_sidebar: false, draw_all: false, smoke_first: true };
        failures.extend(run_variant(first_case, first_spec, variant, None));
    }
    let known = |f: &String| KNOWN.iter().any(|(_, says)| f.contains(says));
    let (tracked, failures): (Vec<String>, Vec<String>) = failures.into_iter().partition(known);
    assert!(failures.is_empty(), "{} layout failures:\n{}", failures.len(), failures.join("\n"));
    if only.is_none() {
        let unresolved: Vec<(&str, &str)> = KNOWN
            .iter()
            .copied()
            .filter(|(_, says)| !ALL_GROUPS.iter().flat_map(|g| g.iter()).flat_map(|s| s.cases).any(|c| matches_case(says, c.name)))
            .collect();
        assert!(unresolved.is_empty(), "KNOWN entries match no picture case: {unresolved:?}");
        let group_known = KNOWN.iter().filter(|(_, says)| specs.iter().flat_map(|s| s.cases).any(|c| matches_case(says, c.name)));
        let fixed: Vec<&str> = group_known.filter(|(_, says)| !tracked.iter().any(|f| f.contains(says))).map(|(todo, _)| *todo).collect();
        assert!(fixed.is_empty(), "known layout bugs no picture shows any more, so take them out of KNOWN: {fixed:?}");
    }
}

fn run_cards_group(specs: &[Spec]) {
    let only = validated_only();
    let mut seen = Coverage::new();
    run_group(specs, false, Some(&mut seen));
    if only.is_some() {
        return;
    }
    assert_eq!(seen.len(), SIZES.len(), "every size covered for this card group: {:?}", seen.keys().collect::<Vec<_>>());
    let unseen: Vec<String> = seen.iter().flat_map(|(what, cards)| cards::unseen(what, cards)).collect();
    assert!(unseen.is_empty(), "{} cards no picture shows whole:\n{}", unseen.len(), unseen.join("\n"));
}

#[test]
fn cases_render_and_keep_their_layout() {
    run_group(GROUP_CASES, true, None);
}

#[test]
fn archived_sessions_render_and_keep_their_layout() {
    run_group(GROUP_ARCHIVE, false, None);
}

#[test]
fn sidebar_states_render_and_keep_their_layout() {
    run_group(GROUP_SIDEBAR_STATES, false, None);
}

#[test]
fn transcript_torture_renders_and_keeps_its_layout() {
    run_group(GROUP_TRANSCRIPT_A, false, None);
}

#[test]
fn transcript_media_renders_and_keeps_its_layout() {
    run_group(GROUP_TRANSCRIPT_B, false, None);
}

#[test]
fn transcript_commands_and_context_render_and_keep_their_layout() {
    run_group(GROUP_TRANSCRIPT_C, false, None);
}

#[test]
fn cards_claude_cover_every_card() {
    run_cards_group(GROUP_CARDS_CLAUDE);
}

#[test]
fn cards_agy_cover_every_card() {
    run_cards_group(GROUP_CARDS_AGY);
}

#[test]
fn cards_default_and_opened_cover_every_card() {
    run_cards_group(GROUP_CARDS_DEFAULT);
}

#[test]
fn chat_renders_and_keeps_its_layout() {
    run_group(GROUP_CHAT, false, None);
}

#[test]
fn chat_menus_render_and_keep_their_layout() {
    run_group(GROUP_CHAT_MENUS, false, None);
}

#[test]
fn the_list_by_vendor_renders_and_keeps_its_layout() {
    run_group(GROUP_VENDORS, false, None);
}

#[test]
fn todos_render_and_keep_their_layout() {
    run_group(GROUP_TODOS, false, None);
}

#[test]
fn todos_surfaces_render_and_keep_their_layout() {
    run_group(GROUP_TODOS_SURFACES, false, None);
}

#[test]
fn todos_edits_render_and_keep_their_layout() {
    run_group(GROUP_TODOS_EDITS, false, None);
}

#[test]
fn codex_renders_and_keeps_its_layout() {
    run_group(GROUP_CODEX, false, None);
}

#[test]
fn opencode_renders_and_keeps_its_layout() {
    run_group(GROUP_OPENCODE, false, None);
}

#[test]
fn dialogs_render_and_keep_their_layout() {
    run_group(GROUP_DIALOGS, false, None);
}

#[test]
fn find_and_notices_render_and_keep_their_layout() {
    run_group(GROUP_FIND_NOTICES, false, None);
}

#[test]
fn marks_and_select_render_and_keep_their_layout() {
    run_group(GROUP_MARKS_SELECT, false, None);
}

#[test]
fn tasks_and_remote_render_and_keep_their_layout() {
    run_group(GROUP_TASKS_REMOTE, false, None);
}

#[test]
fn sidebar_extras_render_and_keep_their_layout() {
    run_group(GROUP_SIDEBAR_EXTRAS, false, None);
}

#[test]
fn workers_render_and_keep_their_layout() {
    run_group(GROUP_WORKERS, false, None);
}

#[test]
fn automations_overview_cases_lay_out_cleanly() {
    run_group(GROUP_AUTOMATIONS_OVERVIEW, false, None);
}

#[test]
fn automations_run_cases_lay_out_cleanly() {
    run_group(GROUP_AUTOMATIONS_RUN, false, None);
}

#[test]
fn the_project_selector_and_its_edits_render_and_keep_their_layout() {
    run_group(GROUP_PROJECTS_EDITS, false, None);
}

#[test]
fn archived_projects_and_new_workspaces_render_and_keep_their_layout() {
    run_group(GROUP_PROJECTS_NEW, false, None);
}
