//! The settings document (`<config>/config.json`, camelCase): every field defaults, unknown and retired keys
//! (`sessions.captureChats`, `ui.defaultTab`, …) are dropped on save, values out of range are clamped on load.

use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer, Serialize};

use crate::session::Provider;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DevicePreferences {
    pub version: u32,
    /// `github-dark`, `light` or `system`.
    pub theme: String,
    pub typography: Typography,
    pub ui: UiConfig,
    pub appearance: AppearanceConfig,
    pub integrations: Integrations,
    pub machines: Vec<super::MachineConfig>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(flatten)]
    pub device: DevicePreferences,
    pub sessions: SessionSettings,
}

impl std::ops::Deref for Config {
    type Target = DevicePreferences;
    fn deref(&self) -> &Self::Target {
        &self.device
    }
}
impl std::ops::DerefMut for Config {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.device
    }
}

impl Default for DevicePreferences {
    fn default() -> Self {
        Self {
            version: 1,
            theme: "github-dark".to_owned(),
            typography: Typography::default(),
            ui: UiConfig::default(),
            appearance: AppearanceConfig::default(),
            integrations: Integrations::default(),
            machines: Vec::new(),
        }
    }
}

pub const FONT_SIZE_RANGE: (u32, u32) = (12, 18);
pub const SIDEBAR_WIDTH_RANGE: (u32, u32) = (200, 600);

impl Config {
    pub fn pin_conflict(&self, target: &str, id: &str) -> Option<String> {
        self.machines
            .iter()
            .find(|m| m.ssh_target != target && m.id.as_deref().is_some_and(|pin| pin.eq_ignore_ascii_case(id)))
            .map(|m| format!("Machine identity {id} is already pinned to {} ({})", m.label, m.ssh_target))
    }

    /// Brings out-of-range numbers back in range, as load does.
    pub fn clamped(mut self) -> Config {
        self.typography.font_size = self.typography.font_size.clamp(FONT_SIZE_RANGE.0, FONT_SIZE_RANGE.1);
        self.ui.sidebar_width = self.ui.sidebar_width.clamp(SIDEBAR_WIDTH_RANGE.0, SIDEBAR_WIDTH_RANGE.1);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Typography {
    pub font_size: u32,
    /// `comfortable` or `compact`.
    pub density: String,
    pub ui_font: String,
    pub mono_font: String,
}

impl Default for Typography {
    fn default() -> Typography {
        Typography { font_size: 14, density: "comfortable".to_owned(), ui_font: "system".to_owned(), mono_font: "system".to_owned() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UiConfig {
    /// `centred` or `wide`.
    pub reading_column: String,
    pub sidebar_width: u32,
    pub sidebar_collapsed: bool,
    /// `""` or a `ProjectPick::setting`.
    pub default_project: String,
    #[serde(deserialize_with = "known_or_none")]
    pub default_provider: Option<Provider>,
    #[serde(deserialize_with = "known_or_default")]
    pub default_new_provider: Provider,
}

/// An optional provider this build does not know (a newer build's) reads as `None`, so it costs only its own field.
fn known_or_none<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Provider>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Named {
        Known(Provider),
        Unknown(IgnoredAny),
    }
    Ok(match Named::deserialize(d)? {
        Named::Known(provider) => Some(provider),
        Named::Unknown(_) => None,
    })
}

/// A provider this build does not know (a newer build's) reads as the default, so it costs only its own field.
fn known_or_default<'de, D: Deserializer<'de>>(d: D) -> Result<Provider, D::Error> {
    known_or_none(d).map(Option::unwrap_or_default)
}

impl Default for UiConfig {
    fn default() -> UiConfig {
        UiConfig {
            reading_column: "centred".to_owned(),
            sidebar_width: 320,
            sidebar_collapsed: false,
            default_project: String::new(),
            default_provider: None,
            default_new_provider: Provider::Claude,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppearanceConfig {
    /// An `appearance::Mode` id; an unknown id reads as the default mode.
    pub default_mode: String,
}

impl Default for AppearanceConfig {
    fn default() -> AppearanceConfig {
        AppearanceConfig { default_mode: "default".to_owned() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Integrations {
    /// Write `session-status.json` for other tools.
    pub publish_status: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionSettings {
    pub claude_binary_path: String,
    pub even_more_dangerously_skip_permissions: bool,
    pub agy: AgyConfig,
    pub codex: CodexConfig,
    /// Left out at its default, which is all a desktop without `wire::OPENCODE` is ever sent.
    #[serde(skip_serializing_if = "OpenCodeConfig::is_default")]
    pub opencode: OpenCodeConfig,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AgyConfig {
    /// `default`, `auto`, `accept-edits` or `plan`.
    pub execution_mode: String,
    pub auto_approve: bool,
    pub sandbox: bool,
    /// An explicit `agy` binary; empty finds it on the login PATH.
    pub binary_path: String,
}

impl Default for AgyConfig {
    fn default() -> AgyConfig {
        AgyConfig { execution_mode: "default".to_owned(), auto_approve: true, sandbox: false, binary_path: String::new() }
    }
}

/// Settings → Sessions → Codex: sent on `thread/start` and `thread/resume`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CodexConfig {
    /// `approvalPolicy` `never`, else `on-request`.
    pub auto_approve: bool,
    /// `sandbox` `workspace-write`, else `danger-full-access`.
    pub sandbox: bool,
    /// An explicit `codex` binary; empty finds it on the login PATH.
    pub binary_path: String,
}

impl CodexConfig {
    /// The `approvalPolicy` sessions start with: `never` with auto-approve, else `on-request`, which asks.
    pub fn approval_policy(auto_approve: bool) -> &'static str {
        if auto_approve { "never" } else { "on-request" }
    }

    /// The `sandbox` sessions start with: `workspace-write` with the terminal sandbox, else `danger-full-access`.
    pub fn sandbox_mode(sandbox: bool) -> &'static str {
        if sandbox { "workspace-write" } else { "danger-full-access" }
    }
}

impl Default for CodexConfig {
    fn default() -> CodexConfig {
        CodexConfig { auto_approve: true, sandbox: false, binary_path: String::new() }
    }
}

/// Settings → Sessions → OpenCode, which has no terminal sandbox.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OpenCodeConfig {
    /// ccm answers the permission requests of its own turns; off, the session's rules make its tools ask.
    pub auto_approve: bool,
    /// An explicit `opencode` binary; empty looks one up, in OpenCode's desktop app last.
    pub binary_path: String,
}

impl OpenCodeConfig {
    fn is_default(&self) -> bool {
        *self == OpenCodeConfig::default()
    }
}

impl Default for OpenCodeConfig {
    fn default() -> OpenCodeConfig {
        OpenCodeConfig { auto_approve: true, binary_path: String::new() }
    }
}
