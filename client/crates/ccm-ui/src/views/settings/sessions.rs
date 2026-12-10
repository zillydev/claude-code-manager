//! Settings → Sessions: how the app starts Claude Code (the protected permission prompts, keeping what chat sessions
//! send and receive), and for Antigravity and Codex the flags and binary every CLI it starts gets, with the program
//! that binary setting resolves to (or why none would run).

use ccm_domain::Provider;
use ccm_domain::backend::settings::{CodexConfig, Config};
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

/// What the two checkboxes make Codex do, as it starts with them.
fn codex_hint(codex: &CodexConfig) -> String {
    let policy = CodexConfig::approval_policy(codex.auto_approve);
    let sandbox = CodexConfig::sandbox_mode(codex.sandbox);
    let asks = if codex.auto_approve {
        format!("runs commands without asking (approvalPolicy {policy})")
    } else {
        format!("asks before commands that need approval (approvalPolicy {policy})")
    };
    let access = match (codex.sandbox, codex.auto_approve) {
        (true, _) => format!("writes only inside the session's folder (sandbox {sandbox})"),
        (false, true) => format!("with full disk and network access (sandbox {sandbox})"),
        (false, false) => format!("runs them with full disk and network access (sandbox {sandbox})"),
    };
    format!("Codex {asks} and {access}. Applies to sessions started after the change.")
}

/// A CLI whose permissions, terminal sandbox and binary Settings choose: Antigravity's and Codex's controls.
struct Flags {
    provider: Provider,
    /// The program's name, which keys its controls (`setting-<name>-sandbox`) and names its binary.
    name: &'static str,
    auto_approve: bool,
    sandbox: bool,
    binary_set: bool,
    flip_auto_approve: fn(&mut Config),
    flip_sandbox: fn(&mut Config),
    reset_binary: fn(&mut Config),
    binary: TextSetting,
    says: String,
}

impl Flags {
    fn agy(c: &Config) -> Flags {
        let agy = &c.sessions.agy;
        Flags {
            provider: Provider::Agy,
            name: "agy",
            auto_approve: agy.auto_approve,
            sandbox: agy.sandbox,
            binary_set: !agy.binary_path.is_empty(),
            flip_auto_approve: |c| c.sessions.agy.auto_approve ^= true,
            flip_sandbox: |c| c.sessions.agy.sandbox ^= true,
            reset_binary: |c| c.sessions.agy.binary_path.clear(),
            binary: TextSetting::AgyBinary,
            says: AGY_HINT.to_owned(),
        }
    }

    fn codex(c: &Config) -> Flags {
        let codex = &c.sessions.codex;
        Flags {
            provider: Provider::Codex,
            name: "codex",
            auto_approve: codex.auto_approve,
            sandbox: codex.sandbox,
            binary_set: !codex.binary_path.is_empty(),
            flip_auto_approve: |c| c.sessions.codex.auto_approve ^= true,
            flip_sandbox: |c| c.sessions.codex.sandbox ^= true,
            reset_binary: |c| c.sessions.codex.binary_path.clear(),
            binary: TextSetting::CodexBinary,
            says: codex_hint(codex),
        }
    }

    /// Auto-approve, the terminal sandbox, what they send, the binary, and what it resolves to.
    fn controls(&self, s: &State, t: &Theme) -> [El; 5] {
        let name = self.name;
        let auto = format!("setting-{name}-auto-approve");
        let binary = field(s, self.binary, &format!("{name} binary"), &format!("{name} on the login PATH"), t.em(ems::BINARY_FIELD), t);
        [
            checkbox(&auto, "Auto-approve tool permissions", self.auto_approve, self.flip_auto_approve, t),
            checkbox(&format!("setting-{name}-sandbox"), "Terminal sandbox", self.sandbox, self.flip_sandbox, t),
            hint(&format!("{name}-hint"), &self.says, Tone::Muted, t),
            labelled("Binary", binary, t),
            self.resolved(s, t),
        ]
    }

    /// Which program the binary setting runs, or why none would, with Reset at the right while a path is set.
    fn resolved(&self, s: &State, t: &Theme) -> El {
        let name = self.name;
        let home = s.shared().home();
        let (says, tone) = match s.data().programs.get(&self.provider) {
            Some(Ok(program)) => (format!("Runs {}", abbreviate(program, home)), Tone::Muted),
            Some(Err(why)) => (why.clone(), Tone::Danger),
            None => (format!("Looking for {name}…"), Tone::Muted),
        };
        // A path has nowhere to wrap, so it truncates before Reset; a reason wraps.
        let says = text(says).key(format!("{name}-resolved")).grow(size::FILL).min_w(size::ZERO);
        let says = if tone == Tone::Danger { says.wrap() } else { says.truncate() };
        let says = says.font(t.font.hint).color(t.p.tone(tone));
        let line = row().w_full().gap(t.space.sm).child(says);
        if !self.binary_set {
            return line;
        }
        let reset = self.reset_binary;
        let label = format!("Find {name} on the login PATH");
        let reset = button(row().key(format!("{name}-binary-reset")).label(label).px(t.space.xxs).radius(radii::CONTROL))
            .hover_fill(t.p.hover)
            .on_press(move |s: &mut State| s.save_settings(reset))
            .child(text("Reset").font(t.font.hint).color(t.p.muted));
        line.child(reset)
    }
}

pub(super) fn section(s: &State, t: &Theme) -> El {
    let config = s.config();
    let sessions = &config.sessions;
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
    let mode = choice(
        "agy-mode",
        "Execution mode",
        AGY_MODES,
        &sessions.agy.execution_mode,
        |c, v| v.clone_into(&mut c.sessions.agy.execution_mode),
        t,
    );
    titled("settings-sessions", "Sessions", t)
        .child(subheading("Claude Code", t))
        .child(skip)
        .child(hint("skip-permissions-hint", SKIP_HINT, Tone::Muted, t))
        .child(capture)
        .child(hint("capture-chats-hint", CAPTURE_HINT, Tone::Muted, t))
        .child(subheading("Antigravity (agy)", t))
        .child(labelled("Execution mode", mode, t))
        .children(Flags::agy(config).controls(s, t))
        .child(subheading("Codex", t))
        .children(Flags::codex(config).controls(s, t))
}
