//! The settings document (`<config>/config.json`, camelCase, the Tauri app's format): every field defaults, unknown
//! keys are dropped on save, values out of range are clamped on load. Both apps share the file, so every key the Tauri
//! app still reads is kept here, used or not.

use serde::{Deserialize, Serialize};

use crate::session::Provider;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub version: u32,
    /// `github-dark`, `light` or `system`.
    pub theme: String,
    pub typography: Typography,
    pub ui: UiConfig,
    pub appearance: AppearanceConfig,
    pub integrations: Integrations,
    pub sessions: SessionsConfig,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            version: 1,
            theme: "github-dark".to_owned(),
            typography: Typography::default(),
            ui: UiConfig::default(),
            appearance: AppearanceConfig::default(),
            integrations: Integrations::default(),
            sessions: SessionsConfig::default(),
        }
    }
}

pub const FONT_SIZE_RANGE: (u32, u32) = (12, 18);
pub const SIDEBAR_WIDTH_RANGE: (u32, u32) = (200, 600);

impl Config {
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
    /// The Tauri app's launch tab, `manager` or `terminal`; this app has no terminal tab and only carries it.
    pub default_tab: String,
    /// `""`, `name:<label>` or `dir:<cwd>`.
    pub default_project: String,
    pub default_new_provider: Provider,
}

impl Default for UiConfig {
    fn default() -> UiConfig {
        UiConfig {
            reading_column: "centred".to_owned(),
            sidebar_width: 320,
            sidebar_collapsed: false,
            default_tab: "manager".to_owned(),
            default_project: String::new(),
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
pub struct SessionsConfig {
    pub even_more_dangerously_skip_permissions: bool,
    pub capture_chats: bool,
    pub chat_pane_enabled: bool,
    pub agy: AgyConfig,
    pub codex: CodexConfig,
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
