// The model chip and menu's pure rules.
import { imeKey, type KeyLike } from "./chatKeys";
import type { ControlError, ControlRequest, Defaults, Effort, ModelInfo, SaveError, Start } from "./control";
import { shortModel } from "./modelLabel";

export type { Defaults, SaveError, Start };

export interface Pick { model?: string; effort?: Effort; at: number }
export interface Applied { model: string; effort: Effort | null; ultracode: boolean; configured: string | null; efforts: Record<string, Effort> }
export interface ModelCommand { at: number; command: string; output: string | null }
export interface Choice { row: ModelInfo; stepped: Effort | null; shown: Effort | null; modelPart: boolean }
export interface Outcome { name: string; effortOnly: boolean; switched: "ok" | "none" | ControlError; saved: "ok" | "none" | SaveError }
export interface SetTo { value: string | null; inUse: string | null }
export interface Shown { model: string; effort: Effort | null; ultracode?: boolean }
export interface ShownCtx { pick: Pick | null; applied: Applied | null; defaults: Defaults | null }
export type MenuRow = ModelInfo & { custom?: boolean };

export interface MenuState {
  sessionId: string; rows: MenuRow[]; active: number | null; opened: number | null; more: boolean;
  part: "model" | "effort"; stepped: Effort | null; sessionButton: boolean;
}
export type MenuAction =
  | { highlight: number } | { step: -1 | 1 } | { more: true } | { sessionButton: boolean }
  | { pick: number; scope: "default" | "session" } | { close: true; handled: boolean } | { none: true };

export type MenuKeyLike = KeyLike & { repeat?: boolean };

export const LEVELS: readonly Effort[] = ["low", "medium", "high", "xhigh", "max"];
export const GLYPH: Record<Effort, string> = { low: "○", medium: "◐", high: "●", xhigh: "◉", max: "◈" };
const LABEL: Record<Effort, string> = { low: "Low", medium: "Medium", high: "High", xhigh: "xHigh", max: "Max" };
const SHOWN_ROWS = 5;
const DEFAULT_VALUE = "default";

function isEffort(s: string | undefined | null): s is Effort {
  return !!s && (LEVELS as readonly string[]).includes(s);
}

function resolvedOf(row: ModelInfo): string {
  return row.resolvedModel ?? row.value;
}

function levelsOf(row: ModelInfo): Effort[] {
  return row.supportsEffort ? row.supportedEffortLevels.filter(isEffort) : [];
}

function rowFor(models: ModelInfo[], name: string): ModelInfo | undefined {
  return (
    models.find((r) => r.displayName === name) ??
    models.find((r) => r.value !== DEFAULT_VALUE && r.resolvedModel === name) ??
    models.find((r) => r.value === name)
  );
}

/** The pick's model for a name in a `/model` answer, or null when it names nothing known. */
function modelNamed(models: ModelInfo[], name: string): string | null {
  const alias = /^(.+) \((claude-[^)]+)\)$/.exec(name);
  for (const n of alias ? [name, alias[1], alias[2]] : [name]) {
    const row = rowFor(models, n);
    if (row) return row.value;
  }
  if (name.startsWith("claude-")) return name;
  return alias ? alias[2] : null;
}

function argOf(command: string): string {
  return command.trim().split(/\s+/).slice(1).join(" ");
}

/** Rule 2: the `/model` and `/effort` answers stamped after the pick become it. */
export function fromTranscript(pick: Pick | null, commands: ModelCommand[], models: ModelInfo[]): Pick | null {
  let out = pick;
  const after = commands.filter((c) => pick === null || c.at > pick.at).sort((a, b) => a.at - b.at);
  for (const c of after) {
    const name = c.command.trim().split(/\s+/)[0];
    const answer = c.output?.trim() ?? "";
    const arg = argOf(c.command);
    let model: string | undefined;
    let effort: Effort | "drop" | undefined;
    if (name === "/model") {
      if (answer) {
        const m = /^Set model to `([^`]+)`/.exec(answer);
        if (!m) continue;
        const named = modelNamed(models, m[1]);
        if (named === null) continue;
        model = named;
        const e = /with `([^`]+)` effort/.exec(answer)?.[1];
        if (isEffort(e)) effort = e;
      } else if (arg) {
        model = arg;
      } else continue;
    } else if (name === "/effort") {
      let word: string;
      if (answer) {
        const m = /^Set effort level to (\S+?)[\s:.,]/.exec(`${answer} `);
        if (!m) continue;
        word = m[1];
      } else if (arg) {
        word = arg.split(/\s+/)[0];
      } else continue;
      effort = isEffort(word) ? word : "drop";
    } else continue;
    const next: Pick = { ...(out ?? {}), at: c.at };
    if (model !== undefined) next.model = model;
    if (effort === "drop") delete next.effort;
    else if (effort !== undefined) next.effort = effort;
    out = next;
  }
  return out;
}

export function startOf(pick: Pick | null): Start | null {
  if (!pick || (pick.model === undefined && pick.effort === undefined)) return null;
  const start: Start = {};
  if (pick.model !== undefined) start.model = pick.model;
  if (pick.effort !== undefined) start.effort = pick.effort;
  return start;
}

export function shown(applied: Applied | null, pick: Pick | null, defaults: Defaults | null, models: ModelInfo[]): Shown | null {
  if (applied) return { model: shortModel(applied.model), effort: applied.effort, ultracode: applied.ultracode };
  const named = pick?.model ?? defaults?.model;
  if (named === undefined) return null;
  const row = models.find((r) => r.value === named) ?? models.find((r) => r.resolvedModel === named);
  const resolved = row ? resolvedOf(row) : named;
  let effort: Effort | null = pick?.effort ?? null;
  if (effort === null && defaults) effort = resolved === defaults.model ? defaults.effort : (defaults.efforts[resolved] ?? null);
  if (row && !row.supportsEffort) effort = null;
  return { model: shortModel(resolved), effort };
}

export function chipText(s: Shown | null, narrow: boolean): string {
  if (!s) return "Default model";
  if (narrow) return s.model;
  return [s.model, s.effort, s.ultracode ? "ultracode" : null].filter(Boolean).join(" · ");
}

export function setTo(applied: Applied | null, pick: Pick | null, defaults: Defaults | null): SetTo | null {
  if (!applied && !defaults && pick?.model === undefined) return null;
  const configured = applied ? applied.configured : (defaults?.configured ?? null);
  const value = pick?.model !== undefined ? (pick.model === DEFAULT_VALUE ? null : pick.model) : configured;
  let inUse: string | null = null;
  if (applied) inUse = applied.model;
  else if (defaults && value === defaults.configured) inUse = defaults.model;
  else if (value?.startsWith("claude-")) inUse = value;
  return { value, inUse };
}

/** A model name without a trailing context suffix (`[1m]`) or release date (`-20251001`). */
function baseOf(name: string): string {
  return name.replace(/\[[^\]]*\]$/, "").replace(/-\d{8}$/, "");
}

/** The first row `name` names: by its value, then the id it resolves to, then either with a suffix and date dropped. */
function namedRow<R extends ModelInfo>(rows: R[], name: string, where: (r: R) => boolean = () => true): number {
  const base = baseOf(name);
  const tests = [
    (r: R) => r.value === name,
    (r: R) => r.resolvedModel === name,
    (r: R) => baseOf(r.value) === base || (r.resolvedModel != null && baseOf(r.resolvedModel) === base),
  ];
  for (const test of tests) {
    const i = rows.findIndex((r) => where(r) && test(r));
    if (i >= 0) return i;
  }
  return -1;
}

const listedModel = (r: MenuRow) => !r.custom && r.value !== DEFAULT_VALUE;

function customRow(value: string, resolved: string, displayName: string, models: ModelInfo[]): MenuRow {
  const plan = value === "opusplan";
  const like = models[namedRow(models, resolved, listedModel)];
  const full = resolved.startsWith("claude-");
  return {
    value,
    resolvedModel: resolved,
    displayName: plan ? "Opus Plan Mode" : displayName,
    description: plan ? "Use Opus in plan mode, Sonnet otherwise" : "Custom model",
    supportsEffort: like ? like.supportsEffort : full,
    supportedEffortLevels: like ? like.supportedEffortLevels : full ? [...LEVELS] : [],
    supportsAdaptiveThinking: like?.supportsAdaptiveThinking ?? false,
    supportsFastMode: like?.supportsFastMode ?? false,
    supportsThinkingOff: like?.supportsThinkingOff ?? false,
    custom: true,
  };
}

export function menuRows(models: ModelInfo[], set: SetTo | null): MenuRow[] {
  const rows: MenuRow[] = [...models];
  let custom: MenuRow | null = null;
  if (set && set.value !== null && namedRow(models, set.value, listedModel) < 0) {
    custom = customRow(set.value, set.inUse ?? set.value, set.value, models);
  } else if (set?.inUse && namedRow(models, set.inUse) < 0) {
    custom = customRow(set.inUse, set.inUse, shortModel(set.inUse), models);
  }
  if (custom) rows.splice(Math.min(SHOWN_ROWS, rows.length), 0, custom);
  return rows;
}

export function currentRow(rows: MenuRow[], set: SetTo | null): number | null {
  if (!set) return null;
  const runs = (r: MenuRow) => set.inUse === null || namedRow([r], set.inUse) === 0;
  const defaultRow = (r: MenuRow) => !r.custom && r.value === DEFAULT_VALUE;
  const custom = rows.findIndex((r) => r.custom);
  const named =
    set.value === null
      ? rows.findIndex(defaultRow)
      : (() => {
          const i = namedRow(rows, set.value, listedModel);
          return i >= 0 ? i : rows.findIndex((r) => r.custom && r.value === set.value);
        })();
  if (named >= 0 && (set.value === null || rows[named].custom || runs(rows[named]))) return named;
  if (set.inUse !== null) {
    const other = namedRow(rows, set.inUse, listedModel);
    if (other >= 0) return other;
    const dflt = namedRow(rows, set.inUse, defaultRow);
    if (dflt >= 0) return dflt;
  }
  return custom >= 0 ? custom : null;
}

/** The effort row's level for a row, before `effortOn` fits it. */
export function effortShown(row: ModelInfo, current: boolean, stepped: Effort | null, pick: Pick | null, applied: Applied | null, defaults: Defaults | null): Effort | null {
  if (stepped) return stepped;
  if (pick?.effort) return pick.effort;
  const resolved = resolvedOf(row);
  if (current) {
    const inUse = applied ? applied.effort : defaults ? (resolved === defaults.model ? defaults.effort : null) : null;
    if (inUse) return inUse;
  }
  return (applied ? applied.efforts : defaults?.efforts)?.[resolved] ?? null;
}

export function effortOn(row: ModelInfo, level: Effort | null): Effort | null {
  if (level === null) return null;
  const levels = levelsOf(row);
  for (let i = LEVELS.indexOf(level); i >= 0; i--) if (levels.includes(LEVELS[i])) return LEVELS[i];
  return null;
}

export function stepEffort(levels: Effort[], current: Effort | null, dir: -1 | 1): Effort | null {
  if (levels.length === 0) return current;
  if (current === null) return levels.includes("medium") ? "medium" : levels[0];
  const i = levels.indexOf(current);
  if (i >= 0) return levels[Math.max(0, Math.min(levels.length - 1, i + dir))];
  const below = levels.filter((l) => LEVELS.indexOf(l) < LEVELS.indexOf(current));
  const above = levels.filter((l) => LEVELS.indexOf(l) > LEVELS.indexOf(current));
  return dir === 1 ? (above[0] ?? current) : (below[below.length - 1] ?? current);
}

export function pickOf(pick: Pick | null, choice: Choice, now: number): Pick {
  const next: Pick = { at: now };
  const model = choice.modelPart ? choice.row.value : pick?.model;
  if (model !== undefined) next.model = model;
  const effort = (choice.stepped ? effortOn(choice.row, choice.stepped) : null) ?? pick?.effort;
  if (effort !== undefined) next.effort = effort;
  return next;
}

export function changes(choice: Choice, pick: Pick, applied: Applied): ControlRequest[] {
  const out: ControlRequest[] = [];
  const { row } = choice;
  const modelChanged = choice.modelPart && resolvedOf(row) !== applied.model;
  if (modelChanged) out.push({ subtype: "set_model", model: row.value });
  const effort = effortOn(row, pick.effort ?? null);
  const steppedChange = choice.stepped !== null && effort !== null && effort !== applied.effort;
  if (row.supportsEffort && effort !== null && (steppedChange || modelChanged)) {
    out.push({ subtype: "apply_flag_settings", settings: { effortLevel: effort } });
  }
  return out;
}

export function saveOf(choice: Choice): { model: string | null; resolved: string; effort: Effort | null } | null {
  const { row } = choice;
  const fileDefault = (row as MenuRow).custom && row.value === DEFAULT_VALUE;
  const model = choice.modelPart && !fileDefault ? row.value : null;
  const effort = choice.shown === "max" ? null : effortOn(row, choice.shown);
  if (model === null && effort === null) return null;
  return { model, resolved: resolvedOf(row), effort };
}

export function outcomeName(choice: Choice, scope: "default" | "session"): string {
  const saved = scope === "default" ? (saveOf(choice)?.effort ?? null) : null;
  const level = saved ?? (choice.stepped ? effortOn(choice.row, choice.stepped) : null);
  if (!choice.modelPart) return level ? `${LABEL[level]} effort` : "the effort";
  return level ? `${choice.row.displayName} at ${level} effort` : choice.row.displayName;
}

const SAVE_REASON: Record<SaveError, string> = {
  invalid: "Your Claude settings file couldn't be read as settings, so it was left as it is.",
  readonly: "Your Claude settings file is read-only, so it was left as it is.",
  io: "Your Claude settings file couldn't be written.",
};

function switchReason(e: ControlError): string {
  if (e.kind !== "refused") return e.message;
  const m = e.message.trim();
  return /[.!?]$/.test(m) ? m : `${m}.`;
}

export function outcomeNotice(o: Outcome): string | null {
  const refused = typeof o.switched === "object" ? o.switched : null;
  const saveFailed = o.saved !== "ok" && o.saved !== "none" ? o.saved : null;
  const switchTo = o.effortOnly ? "set the effort" : `switch to ${o.name}`;
  let lead: string;
  if (refused && saveFailed) lead = `Couldn't ${switchTo} or save it as your default.`;
  else if (refused && o.saved === "ok") lead = `Saved ${o.name} as your default, but couldn't switch this session.`;
  else if (refused) lead = `Couldn't ${switchTo}.`;
  else if (saveFailed && o.switched === "none") lead = `${o.name} will answer this session's next message, but couldn't save it as your default.`;
  else if (saveFailed) lead = `Switched this session, but couldn't save ${o.name} as your default.`;
  else return null;
  return [lead, refused ? switchReason(refused) : null, saveFailed ? SAVE_REASON[saveFailed] : null].filter(Boolean).join(" ");
}

export function modelCommand(text: string): { open: "model" | "effort" } | null {
  const t = text.trim();
  if (t === "/model") return { open: "model" };
  if (t === "/effort") return { open: "effort" };
  return null;
}

/** How many rows the menu draws; with rows hidden, index `visibleCount` is "More models". */
export function visibleCount(rows: MenuRow[], more: boolean): number {
  if (more) return rows.length;
  const custom = rows.findIndex((r) => r.custom);
  return Math.min(rows.length, SHOWN_ROWS + (custom >= 0 && custom <= SHOWN_ROWS ? 1 : 0));
}

function hasMore(menu: MenuState): boolean {
  return !menu.more && menu.rows.length > visibleCount(menu.rows, false);
}

export function initialMenu(sessionId: string, rows: MenuRow[], current: number | null, part: "model" | "effort"): MenuState {
  const more = current !== null && current >= visibleCount(rows, false);
  return { sessionId, rows, active: current, opened: current, more, part, stepped: null, sessionButton: false };
}

const BARE_MODIFIERS = ["Shift", "Control", "Alt", "Meta"];
const NONE = { none: true } as const;

export function menuKey(e: MenuKeyLike, menu: MenuState): MenuAction | null {
  if (imeKey(e) || BARE_MODIFIERS.includes(e.key)) return null;
  const visible = visibleCount(menu.rows, menu.more);
  const positions = visible + (hasMore(menu) ? 1 : 0);
  const onMore = hasMore(menu) && menu.active === visible;
  const onRow = menu.active !== null && menu.active < visible;
  const noMods = !e.metaKey && !e.ctrlKey && !e.altKey;
  const scope = menu.sessionButton ? "session" : "default";
  if (e.code === "KeyP" && e.altKey && !e.metaKey && !e.ctrlKey && !e.shiftKey) return e.repeat ? NONE : { close: true, handled: true };
  // No list: nothing in view names a number, so every key goes on to the box (principle 1).
  if (menu.rows.length === 0) return e.repeat ? NONE : { close: true, handled: false };
  if (noMods && /^[0-9]$/.test(e.key)) {
    const n = Number(e.key);
    if (e.repeat || n === 0 || n > Math.min(visible, 9)) return NONE;
    return { pick: n - 1, scope };
  }
  if (noMods && (e.key === "ArrowUp" || e.key === "ArrowDown")) {
    if (positions === 0) return NONE;
    const dir = e.key === "ArrowDown" ? 1 : -1;
    if (menu.active === null) return { highlight: dir === 1 ? 0 : positions - 1 };
    return { highlight: (menu.active + dir + positions) % positions };
  }
  if (noMods && (e.key === "ArrowLeft" || e.key === "ArrowRight")) return onRow ? { step: e.key === "ArrowRight" ? 1 : -1 } : NONE;
  if (e.key === "Enter" && !e.metaKey && !e.altKey && !e.shiftKey) {
    if (e.repeat) return NONE;
    if (onMore) return { more: true };
    return onRow ? { pick: menu.active!, scope } : NONE;
  }
  if (e.key === "Tab" && noMods && !e.shiftKey) {
    if (e.repeat || !onRow) return NONE;
    return { sessionButton: !menu.sessionButton };
  }
  if (menu.sessionButton && onRow && noMods) {
    if (e.key === "Tab" && e.shiftKey) return e.repeat ? NONE : { sessionButton: false };
    if (e.key === " " && !e.shiftKey) return e.repeat ? NONE : { pick: menu.active!, scope: "session" };
  }
  return { close: true, handled: false };
}

function shownOn(menu: MenuState, index: number, ctx: ShownCtx): Effort | null {
  const row = menu.rows[index];
  return effortOn(row, effortShown(row, index === menu.opened, menu.stepped, ctx.pick, ctx.applied, ctx.defaults));
}

/** The menu-only actions: a highlight, a step, "More models", the button's focus. */
export function reduceMenu(menu: MenuState, action: MenuAction, ctx: ShownCtx): MenuState {
  if ("highlight" in action) {
    const onMore = hasMore(menu) && action.highlight === visibleCount(menu.rows, false);
    return { ...menu, active: action.highlight, sessionButton: menu.sessionButton && !onMore };
  }
  if ("step" in action) {
    const i = menu.active;
    if (i === null || i >= visibleCount(menu.rows, menu.more)) return menu;
    const row = menu.rows[i];
    const levels = levelsOf(row);
    if (levels.length === 0) return menu;
    const from = shownOn(menu, i, ctx);
    const to = stepEffort(levels, from, action.step);
    return to === null || to === from ? menu : { ...menu, stepped: to };
  }
  if ("more" in action) return { ...menu, more: true };
  if ("sessionButton" in action) return { ...menu, sessionButton: action.sessionButton };
  return menu;
}

export function choiceOf(menu: MenuState, index: number, ctx: ShownCtx): Choice {
  return {
    row: menu.rows[index],
    stepped: menu.stepped,
    shown: shownOn(menu, index, ctx),
    modelPart: !(menu.part === "effort" && index === menu.opened),
  };
}
