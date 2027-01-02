//! Settings (⌘,): the dialog, its pickers' menus, and its text fields' drafts (a custom UI or Mono font, each CLI's
//! binary), each saved on Return or blur and put back by Escape without closing the dialog. Every change saves the
//! whole document at once through `Shared::save_settings`, which every window restyles from.

use ccm_domain::SessionRow;
use ccm_domain::appearance::{self, MODES};
use ccm_domain::backend::settings::Config;
use ccm_domain::machines::focus::escape::KeyFocus;
use rune::{Key, KeyEvent, TextEdit, Tx};

use super::State;
use super::menus::{Menu, MenuItem, Pick, provider_items};
use super::overlays::Surface;
use crate::list::ProjectPick;
use crate::tokens::typography::{FontPreset, MONO_FONTS, UI_FONTS, font_preset};

/// A Settings text field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextSetting {
    UiFont,
    MonoFont,
    AgyBinary,
    CodexBinary,
    OpenCodeBinary,
}

impl TextSetting {
    const ALL: [TextSetting; 5] =
        [TextSetting::UiFont, TextSetting::MonoFont, TextSetting::AgyBinary, TextSetting::CodexBinary, TextSetting::OpenCodeBinary];

    pub fn key(self) -> &'static str {
        match self {
            TextSetting::UiFont => "ui-font-custom",
            TextSetting::MonoFont => "mono-font-custom",
            TextSetting::AgyBinary => "agy-binary",
            TextSetting::CodexBinary => "codex-binary",
            TextSetting::OpenCodeBinary => "opencode-binary",
        }
    }

    /// What the field edits, as stored.
    pub fn stored(self, c: &Config) -> &str {
        match self {
            TextSetting::UiFont => &c.typography.ui_font,
            TextSetting::MonoFont => &c.typography.mono_font,
            TextSetting::AgyBinary => &c.sessions.agy.binary_path,
            TextSetting::CodexBinary => &c.sessions.codex.binary_path,
            TextSetting::OpenCodeBinary => &c.sessions.opencode.binary_path,
        }
    }

    fn write(self, c: &mut Config, value: String) {
        match self {
            TextSetting::UiFont => c.typography.ui_font = value,
            TextSetting::MonoFont => c.typography.mono_font = value,
            TextSetting::AgyBinary => c.sessions.agy.binary_path = value,
            TextSetting::CodexBinary => c.sessions.codex.binary_path = value,
            TextSetting::OpenCodeBinary => c.sessions.opencode.binary_path = value,
        }
    }
}

/// Which font a font picker sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontKind {
    Ui,
    Mono,
}

impl FontKind {
    pub fn presets(self) -> &'static [FontPreset] {
        match self {
            FontKind::Ui => &UI_FONTS,
            FontKind::Mono => &MONO_FONTS,
        }
    }

    /// The field a custom family is typed into.
    pub fn field(self) -> TextSetting {
        match self {
            FontKind::Ui => TextSetting::UiFont,
            FontKind::Mono => TextSetting::MonoFont,
        }
    }
}

/// One field's text, and whether it was typed in since it last matched what is stored.
#[derive(Clone, Debug, Default)]
struct Draft {
    edit: TextEdit,
    typed: bool,
}

/// The Settings dialog's text fields, by `TextSetting`.
#[derive(Clone, Debug, Default)]
pub struct SettingsDrafts([Draft; TextSetting::ALL.len()]);

impl SettingsDrafts {
    pub fn edit(&self, field: TextSetting) -> &TextEdit {
        &self.0[field as usize].edit
    }

    pub fn edit_mut(&mut self, field: TextSetting) -> &mut TextEdit {
        &mut self.0[field as usize].edit
    }

    fn draft(&mut self, field: TextSetting) -> &mut Draft {
        &mut self.0[field as usize]
    }
}

impl State {
    pub fn settings_open(&self) -> bool {
        self.overlays.is_open(&Surface::Settings)
    }

    /// ⌘,: opens Settings, or closes it when it is open.
    pub fn toggle_settings(&mut self) {
        if self.settings_open() { self.close_settings() } else { self.open_settings() }
    }

    pub fn open_settings(&mut self) {
        self.close_menu();
        self.settings_drafts = SettingsDrafts::default();
        self.sync_drafts();
        self.overlays.open(Surface::Settings);
    }

    /// Closes the dialog and any picker open over it.
    pub fn close_settings(&mut self) {
        self.close_menu();
        self.overlays.close_surface(&Surface::Settings);
    }

    /// Saves the settings with `edit` applied; this window restyles at once, the others on their next frame.
    pub fn save_settings(&mut self, edit: impl FnOnce(&mut Config)) {
        self.shared.save_settings(edit);
        self.refresh();
    }

    /// The fields nobody typed in follow what is stored (a save from this window or another).
    pub(super) fn sync_drafts(&mut self) {
        let config = self.config().clone();
        for field in TextSetting::ALL {
            let draft = self.settings_drafts.draft(field);
            let stored = field.stored(&config);
            if !draft.typed && draft.edit.text != stored {
                draft.edit.replace_text(stored);
            }
        }
    }

    /// A field's text changed under the user's hands.
    pub fn setting_typed(&mut self, field: TextSetting) {
        self.settings_drafts.draft(field).typed = true;
    }

    /// Return, or focus leaving the field: saves what it holds, trimmed, when it was typed in.
    pub fn commit_setting(&mut self, field: TextSetting) {
        let draft = self.settings_drafts.draft(field);
        if !std::mem::take(&mut draft.typed) {
            return;
        }
        let value = draft.edit.text.trim().to_owned();
        self.save_settings(|c| field.write(c, value));
    }

    /// Escape in the field: back to what is stored.
    pub fn revert_setting(&mut self, field: TextSetting) {
        let stored = field.stored(self.config()).to_owned();
        let draft = self.settings_drafts.draft(field);
        draft.typed = false;
        draft.edit.replace_text(&stored);
    }

    /// A field's `on_focus_change`: it handles Escape itself while focused, and saves when focus leaves.
    pub fn setting_focus(&mut self, field: TextSetting, focused: bool) {
        self.focus_moved(KeyFocus::EscLocal, focused);
        if !focused {
            self.commit_setting(field);
        }
    }

    /// A font picker's pick: a preset, or a custom family, whose field takes focus.
    fn pick_font(&mut self, kind: FontKind, preset: Option<&'static str>) {
        let field = kind.field();
        match preset {
            Some(key) => self.save_settings(|c| field.write(c, key.to_owned())),
            None => {
                if font_preset(kind.presets(), field.stored(self.config())).is_some() {
                    self.save_settings(|c| field.write(c, String::new()));
                }
                self.settings_drafts.edit_mut(field).focused = true;
            }
        }
    }

    /// What a Settings picker lists, or `None` for a menu of the Sessions tab.
    pub(super) fn settings_menu_items(&self, menu: Menu, query: &str) -> Option<Vec<MenuItem>> {
        let c = self.config();
        Some(match menu {
            Menu::DefaultProject => {
                let selected = ProjectPick::parse(&c.ui.default_project, &self.data.places());
                if self.has_registry() {
                    return Some(self.default_project_items(selected.as_ref(), query));
                }
                let rows: Vec<SessionRow> = self.top_level().map(|(_, r)| r.clone()).collect();
                self.project_items(&rows, selected.as_ref(), query, "None", Pick::DefaultProject)
            }
            Menu::DefaultProvider => provider_items(c.ui.default_provider, Pick::DefaultProvider),
            Menu::DefaultMode => {
                let current = appearance::by_id(&c.appearance.default_mode).id;
                let item = |m: &appearance::Mode| MenuItem::new(Pick::DefaultMode(m.id), m.name, m.id == current);
                MODES.iter().map(|m| item(m).detail(Some(m.description.to_owned()))).collect()
            }
            Menu::Font(kind) => {
                let stored = kind.field().stored(c);
                let presets = kind.presets().iter().map(|p| MenuItem::new(Pick::Font(kind, Some(p.key)), p.label, p.key == stored));
                let custom = font_preset(kind.presets(), stored).is_none();
                presets.chain([MenuItem::new(Pick::Font(kind, None), "Custom…", custom)]).collect()
            }
            _ => return None,
        })
    }

    /// Takes a Settings picker's `pick`; false when it is not one.
    pub(super) fn pick_setting(&mut self, pick: &Pick) -> bool {
        match pick {
            Pick::DefaultProject(project) => {
                let places = self.data.places();
                let setting = project.as_ref().map(|p| p.setting(&places)).unwrap_or_default();
                self.save_settings(|c| c.ui.default_project = setting);
            }
            Pick::DefaultProvider(provider) => self.save_settings(|c| c.ui.default_provider = *provider),
            Pick::DefaultMode(id) => self.save_settings(|c| (*id).clone_into(&mut c.appearance.default_mode)),
            Pick::Font(kind, preset) => self.pick_font(*kind, *preset),
            _ => return false,
        }
        true
    }
}

/// A Settings field's keys: Escape puts back what is stored and leaves the field, keeping the dialog open (the
/// resolver passes Escape on while focus is `EscLocal`).
pub fn on_setting_key(s: &mut State, field: TextSetting, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let bare = !(ev.mods.cmd || ev.mods.alt || ev.mods.ctrl || ev.mods.shift);
    if !matches!(ev.key, Key::Escape) || !bare || s.settings_drafts.edit(field).is_composing() {
        return false;
    }
    s.revert_setting(field);
    tx.blur();
    true
}
