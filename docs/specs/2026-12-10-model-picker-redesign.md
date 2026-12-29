# Model picker redesign: live panel, `+ New`, provider chosen at send

Todos `4c8a` (picker, `+ New`, deferred provider) and `3187` (chip shows the bare alias `opus`). Design pinned in session `5aa02ba6` with the user, 2026-12-09. Evidence: `claude` 2.1.340 `initialize` (`models[].resolvedModel`), `agy` 1.5.27 `agy models` and ACP `session/new` (`configOptions` `model` + `thought_level`).

Out of scope: Claude's permission mode, background tasks (`916b`).

## 1. The panel

```
┌──────────────────────────────────────────────────────────────────┐
│ [ ✳ Claude ]    ◆ Antigravity                               Tab  │  ← start screen only
├──────────────────────────────────────────────────────────────────┤
│ ✓ 1  Opus 5.5     Complex work and everyday tasks                │
│   2  Fable 5.2    Your toughest challenges                       │
│   3  Sonnet 5.5   Fast everyday coding                           │
│      More models (4)                                             │
├──────────────────────────────────────────────────────────────────┤
│ Effort      low   medium  [ high ]  xhigh   max             ← →  │
│ Ultracode   ○ off   Dynamic workflows on every task          U   │  ← Claude tab only
├──────────────────────────────────────────────────────────────────┤
│ New sessions: ✳ Opus 5.5 · medium            Save as default ⌘↵  │
└──────────────────────────────────────────────────────────────────┘
  [ ✳ Opus 5.5 · high ▾ ]  📎
```

| Key | Does |
|---|---|
| ↑ ↓ | highlight a row (and More) |
| Enter, 1–9, a click on a row | the session uses that model; the panel closes |
| ← →, a click on a level | the session's effort, applied at once (the ticked model's levels) |
| U, a click on the toggle | the session's ultracode flips at once (Claude, where its CLI offers it) |
| Tab | the other provider's tab (start screen only) |
| ⌘↵ | saves this session's provider, model, effort and ultracode as the default for new sessions; closes |
| Esc, ⌥P | close |

- **Live:** every change is the session's at once: its pick (`session_key`) is written and the change is sent (`SetModel`, `SetEffort`, `SetUltracode`; ultracode is re-sent when on after a model or effort change, since Claude turns it off then), to the running host or, with none, to core, which keeps it for the next start. A change a running host has not answered with `Settings` (`SessionChat::chosen`) is what the panel shows, steps from and ⌘↵ saves until then. A run's first prompt replays the pick (after an app restart core holds none). Nothing is staged: `Menu.stepped`, `Menu.toggled`, `Menu.session_button`, `Scope`, `Part::Effort`, the keys line, the max note and `SESSION_BUTTON` go.
- **Effort strip:** the levels of the session's model (the ticked row), not the highlighted one; a model with no levels shows `<model> has no effort setting`, one its CLI does not list `<CLI> doesn't list <model>, so its levels aren't known`. Picking a model keeps the effort as it fits the new model (`fit`). A panel under 30 em drops the part names' column (Effort, Ultracode) and the key hints, so every level fits on its line.
- **Default:** ⌘↵ writes `default_key(provider)` with the pick as shown (max and ultracode included, since the save is explicit) and Settings `ui.default_new_provider = provider`. The footer reads that provider's glyph, its default pick's model name (else the CLI's default model), effort and, when on, ultracode, in the chip's words. The saved model is the ticked row's id (`opus`), not the versioned id a host reports.
- **Rows:** a provider's rows are its CLI's list, one row per model (§2), named by the resolved name (`Opus 5.5`), with the description minus a leading `<name> · `. Claude rows resolving to the same model collapse into the first non-`default` one; `default` stands alone only when no other row resolves to its model.
- **Gone for both providers:** the mode strip and `Strip`. A pick no longer carries a mode (`Pick.mode` is dropped; stored documents that hold one still load), so a saved Agy mode is never re-sent.
- `/model` and `/effort` open the panel; while a turn runs a change applies from the CLI's next step, with no note.

## 2. Models: resolved names and one Antigravity row per model

- `ModelChoice` gains `resolved: Option<String>` (`#[serde(default)]`), Claude's `resolvedModel`.
- `ccm_domain::details::model_name(id)`: `claude-opus-5-5` → `Opus 5.5`, `claude-fable-5-2[1m]` → `Fable 5.2 (1M)`, `opus-5-5` → `Opus 5.5`; an id it cannot read is returned as is.
- **Chip and footer name** (`3187`): the model id (picked, applied, or the CLI's default) is looked up in `ChatInfo.models` (id, label, or short name); a hit with `resolved` names `model_name(resolved)`, an Agy hit its label, a miss `model_name(id)`. A bare alias (`opus`, `default`) never renders. Before any info, a known alias is not guessed: the chip reads `Default model` only when nothing names a model at all.
- **Agy collapse** (`ccm_domain::backend::chat::collapse_levels`, idempotent): ids `<base>-<level>` with `level` in `low|medium|high|xhigh|max` whose label is `<Name> (<Level>)` become one choice `{id: base, label: Name, efforts: levels in EFFORTS order}`; other ids (`gemini-pro-orchestrator-neon`) pass as they are, with no efforts. Core applies it wherever Agy models enter: ACP `availableModels`, `agy models` (`probe.rs`), and persisted infos on load.
- **Agy settings** report `model = base` (`configOptions` `model.currentValue`) and `effort = thought_level`, none for a model that lists no `thought_level` (Orchestrator). `SetModel { base }` is `session/set_config_option` `model`: agy 1.5.27 keeps the thinking level, fitting it to the model (`xhigh` → `high` on Carbon), and its reply carries every option (proven live, `agy_applies_a_collapsed_model_and_its_effort`). agy checks a `thought_level` against the model in force, so a level asked while a model change is unanswered goes out once agy answers it. A leveled id (`gemini-4-neon-high`, from a pick stored before this) is read as base + effort wherever a model enters core (`split_unlisted`: a listed id is never split) or the chip.

## 3. `+ New` and the provider chosen at send

One `+ New` button (key `new-session`) replaces `+ Claude ▾` / `+ Agy ▾` and `Menu::NewProvider`.

| Project filter | `+ New` |
|---|---|
| a project | the start screen in that project's folder; one whose sessions ran in several folders opens the popover listing those alone, its newest highlighted |
| All projects | the folder popover (`Menu::NewSession`), the Settings default project highlighted on its row under Projects (named, where recent paths cut alike) and scrolled into view, else the newest session's folder; Enter or a click opens the start screen there |

**Wire:**

- `Command::NewSession { cwd, ask }` mints an id with no provider; `Event::SessionCreated { session, cwd, branch, ask }`.
- `ChatCommand::SetProvider { provider }`: the provider an unborn session (minted, its CLI never took a prompt) runs on. Core takes it only while the session is unborn and no host runs it; after that it answers `ChatEvent::Refused`. A `Send` to an unborn session with no provider set is refused (`no provider chosen`) and its prompt returned.
- Core keeps an unborn session's folder (`minted`) until `SetProvider` enters it in the catalog with its provider; a setting sent before that is refused like the send. Showing an unborn session answers each provider's cached models as `ProviderInfo` and probes a CLI with none; its fresh transcript names no provider (`Transcript.provider: None`).

**Client:**

- The start screen's tab is the window's (`State`), opening on the provider whose start pick (below) is newest, else `ui.default_new_provider`. Tab switches it; the draft is the folder's (`folder_key`) and stays as it is.
- An unborn session's choices live under `start_key(cwd, provider)` (`folder_key` + `#claude` / `#agy`), read through `default_key(provider)` while absent (a tab nothing was chosen on follows the saved default); so Tab back shows the earlier choice, and each tab's choice survives leaving the start screen and a restart, like the draft does.
- The first send: `SetProvider { tab }`, then the tab's start pick written to `session_key` over any pick there (with none, any is removed, so the default answers as the tab showed) and replayed (model, effort, ultracode; never a mode), then `Send`. A start screen's draft moves between `folder_key` and `session_key` as it is shown and left; picks never do (a rekey moves a session's). The folder's start picks are spent with it, as its draft is, so the next new session there starts from the saved defaults. `/` commands, the chip, the header's glyph and the panel follow the tab until then.
- A session that has taken a prompt shows only its own provider's rows and no tabs.

## 4. Chip

`<provider glyph> <model name> · <effort>[ · ultracode]`; in a narrow pane the glyph and model name. The glyph is `views::parts::provider_glyph` at the chip's text size. Its tooltip and accessible name: `Model and effort (⌥P)` / `Model and effort`.

## 5. Statechart (an unborn session's provider)

```
NewSession ──▶ Unborn{tab = newest start pick ∨ default provider}
Unborn ──Tab──▶ Unborn{tab = other}              (draft kept; picks per tab kept)
Unborn ──first send──▶ SetProvider(tab) → replay(start pick of tab) → Send ──▶ Born(tab)
Born ──SetProvider──▶ Born   (core: Refused)
```

Invariant: a host never spawns for a session whose provider was not set by discovery or `SetProvider` (property test in `ccm-core`).

## 6. Proof

- **L1:** `collapse_levels` (live `agy models` lines; idempotent), `model_name`, chip name resolution (`opus` → `Opus 5.5`, a leveled Agy id), panel keys and reduce, ⌘↵ save, row collapse.
- **L2 (offline app tests):** a live pick/effort/ultracode sends at once on a hosted session; ⌘↵ writes the default and Settings; `+ New` under a project vs All projects (default project highlighted, newest-folder fallback); Tab keeps the draft and each tab's pick; first send sends `SetProvider` first; core refuses `SetProvider` after birth and a provider-less send.
- **L3 (pictures):** `chat-start` (both tabs), `chat-start-agy-tab`, `chat-model-claude`, `chat-model-agy`, `chat-model-ultracode`, `chat-model-narrow` (every level inside the panel), `chat-model-default-footer`, `chat-model-chip-default`, `menu-new-folder` (default project highlighted, in view), `menu-new-typed`.
- **Live:** `make test-client-live`: a new Agy session through `SetProvider`, a collapsed model + effort applied on agy, and Claude's `opus` and `default` rows carrying `resolvedModel` that `model_name` reads as a versioned name, from both the cold probe and the host (`claude_lists_its_models_before_a_new_sessions_first_send`; claude 2.1.340: `opus` → Opus 5.5, `default` → Sonnet 5.5 in a fresh sandbox).
