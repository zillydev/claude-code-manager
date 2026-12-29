use super::super::{guard::Client, Registry};
use serde_json::{json, Value};

const OUTAGE: &str = "ccm guard unavailable. From a terminal, restore ccm on PATH, run ccm space doctor and ccm space sync, then restart the session.";

pub(super) fn guard(client: Client) -> String {
    let name = client.name();
    format!(
        r#"#!/bin/sh
rc=0
out=$(/usr/bin/timeout -k 1 3 ccm hook pre-tool-use {name} --json 2>/dev/null) || rc=$?
if [ "$rc" = 0 ]; then
    if [ -n "$out" ]; then printf '%s\n' "$out"; fi
    exit 0
fi
d=${{CLAUDE_CODE_MANAGER_CONFIG_DIR:-${{XDG_CONFIG_HOME:-$HOME/.config}}/claude-code-manager}}
# Exit 1 already carries a diagnosis in the guard log.
if [ "$rc" != 1 ] && [ -d "$d" ] && [ ! -L "$d/hooks.jsonl" ]; then
    (umask 077; printf '{{"at":"%s","client":"{name}","rule":"guard-error","reason":"ccm unavailable (status %s)"}}\n' "$(/bin/date -u +%Y-%m-%dT%H:%M:%SZ)" "$rc" >> "$d/hooks.jsonl") 2>/dev/null || :
fi
exit "$rc"
"#
    )
}

#[derive(Clone, Copy)]
pub(super) enum Extractor {
    Plutil,
    Python,
}

pub(super) const EXTRACTOR: Extractor = if cfg!(target_os = "macos") {
    Extractor::Plutil
} else {
    Extractor::Python
};

impl Extractor {
    pub(super) fn command(self, key: &str) -> String {
        match self {
            Self::Plutil => format!("/usr/bin/plutil -extract {key} raw -o - -"),
            // Isolated mode keeps checkout modules and PYTHONPATH out of the guard.
            Self::Python => format!(
                r#"python3 -I -S -c 'import json, sys; doc = json.load(sys.stdin); value = doc.get(sys.argv[1]) if isinstance(doc, dict) else None; print(value) if isinstance(value, str) and value else sys.exit(1)' {key}"#
            ),
        }
    }
}

pub(super) fn roots(client: Client, reg: &Registry) -> String {
    roots_with(client, reg, EXTRACTOR)
}

fn roots_with(client: Client, reg: &Registry, extractor: Extractor) -> String {
    let mut script = String::from("#!/bin/sh\n");
    let event = format!("scope=$({}) || exit 1", extractor.command("cwd"));
    match client {
        Client::Claude => script.push_str(&format!(
            "scope=$CLAUDE_PROJECT_DIR\nif [ -z \"$scope\" ]; then {event}; fi"
        )),
        Client::Agy => script.push_str(&event),
        Client::Codex | Client::OpenCode => script.push_str(r#"scope=$(pwd -P) || exit 1"#),
    }
    script.push_str("\ncase \"$scope\" in /*) ;; *) exit 1 ;; esac\ncd -P \"$scope\" || exit 1\n");
    if !reg.spaces.is_empty() {
        let patterns = reg
            .spaces
            .values()
            .map(|space| {
                let path = space.root.to_string_lossy().replace('\'', "'\\''");
                format!("'{}/'*", path.trim_end_matches('/'))
            })
            .collect::<Vec<_>>()
            .join("|");
        let deny = client.response(Some(OUTAGE));
        script.push_str(&format!(
            "case \"$PWD/\" in {patterns}) printf '%s\\n' '{deny}'; exit 0 ;; esac\n"
        ));
    }
    if matches!(client, Client::Agy) {
        script.push_str("printf '%s\\n' '{\"decision\":\"allow\"}'\n");
    }
    script.push_str("exit 0\n");
    script
}

pub(super) fn hook(client: Client) -> Value {
    hook_with(client, EXTRACTOR)
}

fn hook_with(client: Client, extractor: Extractor) -> Value {
    let directory = match client {
        Client::Claude => r#"${CLAUDE_CONFIG_DIR:-$HOME/.claude}"#,
        Client::Agy => r#"${CCM_AGY_HOME:-$HOME}/.gemini/config"#,
        Client::Codex => return super::codex::guard(),
        Client::OpenCode => return json!({}),
    };
    let deny = client.response(Some(OUTAGE));
    // Agy fails open on an empty or invalid reply, including a broken fallback.
    let valid = if matches!(client, Client::Agy) {
        format!(
            r#"decision=$(printf '%s' "$out" | {}) || continue; case "$decision" in allow|deny) ;; *) continue ;; esac; "#,
            extractor.command("decision")
        )
    } else {
        String::new()
    };
    let command = format!(
        r#"{{ d="{directory}"; if event=$(/bin/cat); then for f in ccm-guard.sh ccm-roots.sh; do out=$(printf '%s' "$event" | /bin/sh "$d/$f") || continue; {valid}if [ -n "$out" ]; then printf '%s\n' "$out"; fi; exit 0; done; fi; printf '%s\n' '{deny}'; }} 2>/dev/null"#
    );
    json!({"type":"command","command":command,"timeout":6})
}

#[cfg(test)]
mod tests;
