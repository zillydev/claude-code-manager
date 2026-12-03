//! Settings → Sessions: how the app starts Claude Code (the protected permission prompts, keeping what chat sessions
//! send and receive), and the flags and binary every `agy` it starts gets, with the `agy` that binary setting resolves
//! to (or why none would run).

use rune::{El, row, text};

use super::super::parts::button;
use super::controls::{Options, checkbox, choice, field, hint, labelled};
use super::{subheading, titled};
use crate::list::paths::abbreviate;
use crate::state::{State, TextSetting};
use crate::tokens::{Theme, Tone, ems, radii, size};

/// `sessions.agy.executionMode`: Saved leaves agy its own `/config` choice.
const AGY_MODES: &Options = &[("default", "Saved"), ("auto", "Auto"), ("accept-edits", "Accept edits"), ("plan", "Plan")];

const SKIP_HINT: &str = "Starts Claude Code with CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS=1, so in bypass permissions mode \
                         it no longer stops to ask about commands it cannot rule out as dangerous, such as some rm commands. \
                         Applies to sessions started after the change.";
const CAPTURE_HINT: &str = "Keeps everything chat sessions send and receive (prompts, replies, tool input and output) in the config \
                            folder's captures, from each session's next start.";
const AGY_HINT: &str = "--mode, --dangerously-skip-permissions and --sandbox. Saved leaves the mode to the one chosen in agy's own \
                        /config. Plan mode still waits for you to review its plan. Applies to sessions started after the change.";

pub(super) fn section(s: &State, t: &Theme) -> El {
    let sessions = &s.config().sessions;
    let skip = checkbox(
        "setting-skip-permissions",
        "Skip even protected permission prompts",
        sessions.even_more_dangerously_skip_permissions,
        |c| c.sessions.even_more_dangerously_skip_permissions ^= true,
        t,
    );
    let capture = checkbox(
        "setting-capture-chats",
        "Keep what chat sessions send and receive",
        sessions.capture_chats,
        |c| c.sessions.capture_chats ^= true,
        t,
    );
    let agy = &sessions.agy;
    let mode =
        choice("agy-mode", "Execution mode", AGY_MODES, &agy.execution_mode, |c, v| v.clone_into(&mut c.sessions.agy.execution_mode), t);
    let binary = field(s, TextSetting::AgyBinary, "agy binary", "agy on the login PATH", t.em(ems::BINARY_FIELD), t);
    titled("settings-sessions", "Sessions", t)
        .child(subheading("Claude Code", t))
        .child(skip)
        .child(hint("skip-permissions-hint", SKIP_HINT, Tone::Muted, t))
        .child(capture)
        .child(hint("capture-chats-hint", CAPTURE_HINT, Tone::Muted, t))
        .child(subheading("Antigravity (agy)", t))
        .child(labelled("Execution mode", mode, t))
        .child(checkbox(
            "setting-agy-auto-approve",
            "Auto-approve tool permissions",
            agy.auto_approve,
            |c| c.sessions.agy.auto_approve ^= true,
            t,
        ))
        .child(checkbox("setting-agy-sandbox", "Terminal sandbox", agy.sandbox, |c| c.sessions.agy.sandbox ^= true, t))
        .child(hint("agy-hint", AGY_HINT, Tone::Muted, t))
        .child(labelled("Binary", binary, t))
        .child(resolved(s, t))
}

/// Which `agy` the binary setting runs, or why none would, with Reset at the right while a path is set.
fn resolved(s: &State, t: &Theme) -> El {
    let home = s.shared().home();
    let (says, tone) = match &s.data().agy {
        Some(Ok(program)) => (format!("Runs {}", abbreviate(program, home)), Tone::Muted),
        Some(Err(why)) => (why.clone(), Tone::Danger),
        None => ("Looking for agy…".to_owned(), Tone::Muted),
    };
    let says = text(says).key("agy-resolved").wrap().grow(size::FILL).min_w(size::ZERO).font(t.font.hint).color(t.p.tone(tone));
    let line = row().w_full().gap(t.space.sm).child(says);
    if s.config().sessions.agy.binary_path.is_empty() {
        return line;
    }
    let reset = button(row().key("agy-binary-reset").label("Find agy on the login PATH").px(t.space.xxs).radius(radii::CONTROL))
        .hover_fill(t.p.hover)
        .on_press(|s: &mut State| s.save_settings(|c| c.sessions.agy.binary_path.clear()))
        .child(text("Reset").font(t.font.hint).color(t.p.muted));
    line.child(reset)
}
