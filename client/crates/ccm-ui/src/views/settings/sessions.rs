//! Settings → Sessions: how the app starts Claude Code (the protected permission prompts), and for Antigravity, Codex
//! and OpenCode the permissions and binary every CLI it starts gets, with the program that binary setting resolves to
//! (or why none would run).

use crate::WindowShell;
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

const SKIP_HINT: &str = "In bypass permissions mode, Claude Code still asks before tool calls it protects, such as a removal it \
                         cannot rule out as dangerous. With this on, the app approves those prompts for it, so runs are never \
                         blocked on them; questions and plan approvals still ask you. Applies to sessions started after the \
                         change.";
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

/// What the checkbox makes OpenCode do. A session's rules are its terminal's too.
fn opencode_hint(auto_approve: bool) -> String {
    let asks = if auto_approve {
        "OpenCode asks only where your own OpenCode settings say so, and the app approves that for you in the turns you start here. \
         What those settings deny stays denied."
    } else {
        "OpenCode asks before it runs a command, edits a file or leaves the session's folder, unless your own OpenCode settings \
         allow or deny it; MCP tools don't ask. While a session is open here, a terminal on it asks too."
    };
    format!("{asks} Applies to sessions started after the change.")
}

/// A checkbox of a CLI's: whether it is on, and what a press does.
type Toggle = (bool, fn(&mut Config));

/// A CLI whose permissions and binary Settings choose, and its terminal sandbox where it has one.
struct Flags {
    provider: Provider,
    /// The program's name, which keys its controls (`setting-<name>-sandbox`) and names its binary.
    name: &'static str,
    auto_approve: Toggle,
    sandbox: Option<Toggle>,
    binary_set: bool,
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
            auto_approve: (agy.auto_approve, |c| c.sessions.agy.auto_approve ^= true),
            sandbox: Some((agy.sandbox, |c| c.sessions.agy.sandbox ^= true)),
            binary_set: !agy.binary_path.is_empty(),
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
            auto_approve: (codex.auto_approve, |c| c.sessions.codex.auto_approve ^= true),
            sandbox: Some((codex.sandbox, |c| c.sessions.codex.sandbox ^= true)),
            binary_set: !codex.binary_path.is_empty(),
            reset_binary: |c| c.sessions.codex.binary_path.clear(),
            binary: TextSetting::CodexBinary,
            says: codex_hint(codex),
        }
    }

    fn opencode(c: &Config) -> Flags {
        let opencode = &c.sessions.opencode;
        Flags {
            provider: Provider::OpenCode,
            name: "opencode",
            auto_approve: (opencode.auto_approve, |c| c.sessions.opencode.auto_approve ^= true),
            sandbox: None,
            binary_set: !opencode.binary_path.is_empty(),
            reset_binary: |c| c.sessions.opencode.binary_path.clear(),
            binary: TextSetting::OpenCodeBinary,
            says: opencode_hint(opencode.auto_approve),
        }
    }

    /// Auto-approve, the terminal sandbox, what they do, the binary, and what it resolves to.
    fn controls(&self, s: &State, t: &Theme) -> Vec<El> {
        let name = self.name;
        let toggle = |key: &str, says: &str, (on, flip): Toggle| checkbox(&format!("setting-{name}-{key}"), says, on, flip, t);
        let binary = field(s, self.binary, &format!("{name} binary"), &format!("{name} on the login PATH"), t.em(ems::BINARY_FIELD), t);
        let approve = toggle("auto-approve", "Auto-approve tool permissions", self.auto_approve);
        let sandbox = self.sandbox.map(|on| toggle("sandbox", "Terminal sandbox", on));
        let hint = hint(&format!("{name}-hint"), &self.says, Tone::Muted, t);
        [Some(approve), sandbox, Some(hint), Some(labelled("Binary", binary, t)), Some(self.resolved(s, t))].into_iter().flatten().collect()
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
            .on_press(move |s: &mut WindowShell| s.session_mut().save_settings(reset))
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
        .child(subheading("Antigravity (agy)", t))
        .child(labelled("Execution mode", mode, t))
        .children(Flags::agy(config).controls(s, t))
        .child(subheading("Codex", t))
        .children(Flags::codex(config).controls(s, t))
        .child(subheading("OpenCode", t))
        .children(Flags::opencode(config).controls(s, t))
}
