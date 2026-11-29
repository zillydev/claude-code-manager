import { useEffect, useSyncExternalStore } from "react";
import {
  control,
  isControlError,
  type ChatInfo,
  type ControlAnswers,
  type ControlError,
  type ControlRequest,
  type Defaults,
  type Effort,
  type InfoReply,
  type ModelInfo,
  type SaveError,
  type SettingsAnswer,
} from "./control";
import { closeMenu, openMenu, type MenuKey, type MenuKeyEvent } from "./dockMenu";
import type { DraftStorage } from "./drafts";
import {
  changes,
  choiceOf,
  currentRow,
  effortOn,
  fromTranscript,
  initialMenu,
  menuKey,
  menuRows,
  outcomeName,
  outcomeNotice,
  pickOf,
  reduceMenu,
  saveOf,
  setTo,
  startOf,
  type Applied,
  type Choice,
  type MenuAction,
  type MenuState,
  type ModelCommand,
  type Outcome,
  type Pick,
  type ShownCtx,
  type Start,
} from "./model";

// Each session's pick, what Claude applies, the folder's defaults and the open model menu, read with
// `useSyncExternalStore`.

const PREFIX = "cm.model.";
const MAX_AGE_MS = 30 * 24 * 60 * 60 * 1000;
const LEVELS: readonly string[] = ["low", "medium", "high", "xhigh", "max"];

export type HostState = "none" | "starting" | "live" | "exited";

/** What the chip and the menu read for one session. */
export interface ModelView {
  pick: Pick | null;
  applied: Applied | null;
  /** A setter waits for Claude's answer. */
  pending: boolean;
  models: ModelInfo[];
  /** No host has ever reported a list on this Claude root. */
  listed: boolean;
  defaults: Defaults | null;
  host: HostState;
}

export interface ModelStoreDeps {
  storage: DraftStorage | null;
  now: () => number;
  ask: <S extends ControlRequest["subtype"]>(sessionId: string, request: Extract<ControlRequest, { subtype: S }>) => Promise<ControlAnswers[S]>;
  saveDefault: (model: string | null, resolved: string, effort: Effort | null) => Promise<void>;
  info: (sessionId: string, cwd: string) => Promise<InfoReply | null>;
  onInfo: (listener: (sessionId: string, info: ChatInfo) => void) => () => void;
  openMenu: (opts: { onKey: MenuKey }) => void;
  closeMenu: (opts?: { heldCode?: string }) => void;
}

/** `get_settings`' answer as the chip reads it. */
export function appliedFrom(answer: SettingsAnswer): Applied {
  const efforts: Record<string, Effort> = {};
  for (const [id, s] of Object.entries(answer.effective.modelSettings ?? {})) {
    if (s && typeof s.effortLevel === "string" && LEVELS.includes(s.effortLevel)) efforts[id] = s.effortLevel as Effort;
  }
  return {
    model: answer.applied.model,
    effort: answer.applied.effort ?? null,
    ultracode: answer.applied.ultracode === true,
    configured: typeof answer.effective.model === "string" ? answer.effective.model : null,
    efforts,
  };
}

/** The `/model` and `/effort` command turns of a transcript, oldest first. */
export function modelCommands(turns: readonly { type: string; timestamp?: string | null; command?: string | null; output?: string }[]): ModelCommand[] {
  const out: ModelCommand[] = [];
  for (const t of turns) {
    if (t.type !== "command" || !t.command || !/^\/(model|effort)(\s|$)/.test(t.command)) continue;
    const at = t.timestamp ? Date.parse(t.timestamp) : NaN;
    if (Number.isNaN(at)) continue;
    out.push({ at, command: t.command, output: t.output ?? null });
  }
  return out;
}

export function createModelStore(deps: ModelStoreDeps) {
  const picks = new Map<string, Pick | null>();
  const applied = new Map<string, Applied>();
  const pending = new Map<string, number>();
  const infos = new Map<string, { models: ModelInfo[]; listed: boolean; defaults: Defaults | null }>();
  const hosts = new Map<string, HostState>();
  const cwds = new Map<string, string>();
  /** Bumped by each `chat_info` asked and each host's `chat-info`: only the latest answer lands. */
  const infoGen = new Map<string, number>();
  const infoAsking = new Set<string>();
  /** A host on its way up, settled once its first `get_settings` is answered or it went down. */
  const boots = new Map<string, { done: Promise<void>; settle: () => void }>();
  /** Each shown session's transcript `/model` and `/effort` turns, read when rule 2 is applied. */
  const transcripts = new Map<string, () => ModelCommand[]>();
  const views = new Map<string, ModelView>();
  const listeners = new Set<() => void>();
  const noticeSinks = new Set<(sessionId: string, text: string) => void>();
  let menu: MenuState | null = null;
  let offInfo: (() => void) | null = null;

  const changed = (sessionId?: string) => {
    if (sessionId === undefined) views.clear();
    else views.delete(sessionId);
    for (const l of listeners) l();
  };

  const readPick = (key: string): Pick | null => {
    if (picks.has(key)) return picks.get(key) ?? null;
    let pick: Pick | null = null;
    try {
      const raw = deps.storage?.getItem(PREFIX + key);
      const p = raw ? (JSON.parse(raw) as Pick) : null;
      if (p && typeof p.at === "number" && deps.now() - p.at <= MAX_AGE_MS) pick = p;
      else if (raw) deps.storage?.removeItem(PREFIX + key);
    } catch {
      pick = null;
    }
    picks.set(key, pick);
    return pick;
  };

  // A pick with neither part still holds `at`: the transcript's commands before it are not taken again.
  const writePick = (key: string, pick: Pick | null) => {
    picks.set(key, pick);
    try {
      if (!pick) deps.storage?.removeItem(PREFIX + key);
      else deps.storage?.setItem(PREFIX + key, JSON.stringify(pick));
    } catch {
      // A page without storage keeps the pick in memory for this window's lifetime.
    }
    changed(key);
  };

  // Rule 2: before the pick is read for a send, a menu or a choice, the transcript's newer answers become it, so a
  // choice stamped later never hides a `/model` it did not take in.
  const take = (sessionId: string): Pick | null => {
    const before = readPick(sessionId);
    const next = fromTranscript(before, transcripts.get(sessionId)?.() ?? [], view(sessionId).models);
    if (next !== before) writePick(sessionId, next);
    return next;
  };

  const listen = () => {
    offInfo ??= deps.onInfo((sessionId, info) => {
      infoGen.set(sessionId, (infoGen.get(sessionId) ?? 0) + 1);
      const was = infos.get(sessionId);
      // A host with start flags reports no defaults: the folder's stay as they were.
      infos.set(sessionId, { models: info.models, listed: true, defaults: info.folder.defaults ?? was?.defaults ?? null });
      changed(sessionId);
    });
  };

  const view = (sessionId: string): ModelView => {
    const hit = views.get(sessionId);
    if (hit) return hit;
    const info = infos.get(sessionId);
    const v: ModelView = {
      pick: readPick(sessionId),
      applied: applied.get(sessionId) ?? null,
      pending: (pending.get(sessionId) ?? 0) > 0,
      models: info?.models ?? [],
      listed: info?.listed ?? false,
      defaults: info?.defaults ?? null,
      host: hosts.get(sessionId) ?? "none",
    };
    views.set(sessionId, v);
    return v;
  };

  const ctxOf = (sessionId: string): ShownCtx => {
    const v = view(sessionId);
    return { pick: v.pick, applied: v.applied, defaults: v.defaults };
  };

  const hostUp = (sessionId: string) => {
    const h = hosts.get(sessionId);
    return h === "live" || h === "starting";
  };

  // Asked each time the session is shown: `chat_info` drops defaults a newer settings file outdated, and is a page
  // reloaded under a running host's only report of it.
  const askInfo = (sessionId: string) => {
    const cwd = cwds.get(sessionId);
    if (!cwd || infoAsking.has(sessionId)) return;
    const gen = (infoGen.get(sessionId) ?? 0) + 1;
    infoGen.set(sessionId, gen);
    infoAsking.add(sessionId);
    deps.info(sessionId, cwd)
      .then((reply) => {
        if (!reply || infoGen.get(sessionId) !== gen) return;
        infos.set(sessionId, { models: reply.info.models, listed: true, defaults: reply.info.folder.defaults ?? null });
        changed(sessionId);
      })
      .catch(() => {})
      .finally(() => infoAsking.delete(sessionId));
  };

  const refresh = async (sessionId: string): Promise<void> => {
    try {
      const answer = await deps.ask(sessionId, { subtype: "get_settings" });
      if (!hostUp(sessionId)) return;
      applied.set(sessionId, appliedFrom(answer));
      changed(sessionId);
    } catch {
      // No host, or it ended: the chip goes back to the pick over the defaults when the exit lands.
    }
  };

  const withPending = async <T>(sessionId: string, run: () => Promise<T>): Promise<T> => {
    pending.set(sessionId, (pending.get(sessionId) ?? 0) + 1);
    changed(sessionId);
    try {
      return await run();
    } finally {
      pending.set(sessionId, (pending.get(sessionId) ?? 1) - 1);
      changed(sessionId);
    }
  };

  const notice = (sessionId: string, text: string) => {
    for (const sink of noticeSinks) sink(sessionId, text);
  };

  const switchTo = async (sessionId: string, choice: Choice, before: Pick | null, next: Pick): Promise<Outcome["switched"]> => {
    if (!hostUp(sessionId)) return "none";
    return withPending(sessionId, async () => {
      // A starting host is not in the pool until it has spawned: the choice waits for its first answer.
      if (!applied.get(sessionId)) await (boots.get(sessionId)?.done ?? refresh(sessionId));
      const now = applied.get(sessionId);
      if (!now) return "none";
      try {
        const ask = deps.ask as (id: string, request: ControlRequest) => Promise<unknown>;
        for (const request of changes(choice, next, now)) await ask(sessionId, request);
      } catch (e) {
        if (readPick(sessionId) === next) writePick(sessionId, before);
        return isControlError(e) ? e : ({ kind: "failed", message: String(e), code: null } satisfies ControlError);
      }
      await refresh(sessionId);
      return "ok";
    });
  };

  const save = async (choice: Choice, scope: "default" | "session"): Promise<Outcome["saved"]> => {
    const what = scope === "default" ? saveOf(choice) : null;
    if (!what) return "none";
    try {
      await deps.saveDefault(what.model, what.resolved, what.effort);
    } catch (e) {
      return (typeof e === "string" ? e : "io") as SaveError;
    }
    // chat_info drops a folder's defaults once a settings file is newer than they are; so does every session here.
    for (const [id, info] of infos) infos.set(id, { ...info, defaults: null });
    changed();
    return "ok";
  };

  const choose = async (sessionId: string, choice: Choice, scope: "default" | "session"): Promise<Outcome> => {
    const before = take(sessionId);
    const next = pickOf(before, choice, deps.now());
    writePick(sessionId, next);
    const [switched, saved] = await Promise.all([switchTo(sessionId, choice, before, next), save(choice, scope)]);
    return { name: outcomeName(choice, scope), effortOnly: !choice.modelPart, switched, saved };
  };

  const setMenu = (next: MenuState | null) => {
    if (menu === next) return;
    menu = next;
    for (const l of listeners) l();
  };

  /** Carries out a pick of the menu's row `index`, closing the menu (holding `heldCode`'s repeats). */
  const pickRow = (index: number, scope: "default" | "session", heldCode?: string) => {
    const m = menu;
    if (!m) return;
    const choice = choiceOf(m, index, ctxOf(m.sessionId));
    setMenu(null);
    deps.closeMenu(heldCode === undefined ? undefined : { heldCode });
    void choose(m.sessionId, choice, scope).then((outcome) => {
      const text = outcomeNotice(outcome);
      if (text) notice(m.sessionId, text);
    });
  };

  const act = (action: MenuAction, heldCode: string) => {
    const m = menu;
    if (!m) return;
    if ("pick" in action) return pickRow(action.pick, action.scope, heldCode);
    if ("close" in action) {
      setMenu(null);
      deps.closeMenu(action.handled ? { heldCode } : undefined);
      return;
    }
    if ("none" in action) return;
    setMenu(reduceMenu(m, action, ctxOf(m.sessionId)));
  };

  const modelMenuKey: MenuKey = (e: MenuKeyEvent) => {
    const m = menu;
    if (!m) return false;
    const action = menuKey(e, m);
    if (action === null) return false;
    act(action, e.code ?? e.key);
    return !("close" in action) || action.handled;
  };

  return {
    /** The session is shown: asks what `chat_info` has for its folder, the list and the defaults. */
    need(sessionId: string, cwd: string | null): void {
      listen();
      if (!cwd) return;
      cwds.set(sessionId, cwd);
      askInfo(sessionId);
    },
    view,
    subscribe(listener: () => void): () => void {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    appliedOf: (sessionId: string): Applied | null => applied.get(sessionId) ?? null,
    picks: {
      get: readPick,
      set: writePick,
      /** Moves a start screen's pick to its session, or back: a key that has a pick keeps its own. */
      move(from: string, to: string): boolean {
        const p = readPick(from);
        if (!p || from === to || readPick(to)) return false;
        writePick(to, p);
        writePick(from, null);
        return true;
      },
    },
    /** The session's transcript, as its `/model` and `/effort` turns: rule 2 takes them into the pick. */
    follow(sessionId: string, read: () => ModelCommand[]): () => void {
      transcripts.set(sessionId, read);
      return () => {
        if (transcripts.get(sessionId) === read) transcripts.delete(sessionId);
      };
    },
    take,
    /** The start flags for a send: the pick, with the transcript taken in. */
    startFor: (sessionId: string): Start | null => startOf(take(sessionId)),
    /** The chat store's host state for the session. */
    hostChanged(sessionId: string, host: HostState): void {
      const was = hosts.get(sessionId) ?? "none";
      if (was === host) return;
      hosts.set(sessionId, host);
      const down = host === "none" || host === "exited";
      if (down) applied.delete(sessionId);
      if (host === "starting" && !boots.has(sessionId)) {
        let settle = () => {};
        const done = new Promise<void>((r) => (settle = r));
        boots.set(sessionId, { done, settle });
      }
      const boot = boots.get(sessionId);
      const endBoot = () => {
        if (boots.get(sessionId) !== boot) return;
        boots.delete(sessionId);
        boot?.settle();
      };
      changed(sessionId);
      if (down) {
        endBoot();
        askInfo(sessionId);
      }
      if (host === "live" && was !== "live") void refresh(sessionId).then(endBoot);
    },
    /** A turn's result came. */
    turnEnded(sessionId: string): void {
      void refresh(sessionId);
    },
    refresh,
    choose,
    /** Claude no longer has the pick's model: the next host starts on the default, and a live one moves there. */
    async dropModel(sessionId: string): Promise<void> {
      const pick = take(sessionId);
      if (pick?.model === undefined) return;
      const { model: _gone, ...rest } = pick;
      if (hosts.get(sessionId) !== "live") {
        writePick(sessionId, { ...rest, at: deps.now() });
        return;
      }
      writePick(sessionId, { ...rest, at: pick.at });
      // The failure can come before the host's first get_settings is answered: the value the settings name is asked first.
      if (!applied.get(sessionId)) await refresh(sessionId);
      const now = applied.get(sessionId);
      const value = now?.configured ?? infos.get(sessionId)?.defaults?.configured ?? "default";
      try {
        await withPending(sessionId, () => deps.ask(sessionId, { subtype: "set_model", model: value }));
        await refresh(sessionId);
      } catch {
        // The host stays on what it had; the dropped part still starts the next host on the default.
      }
      // After the answer: the `/model` turn the switch writes is older than the pick, so rule 2 never takes it back.
      const after = readPick(sessionId);
      if (after) writePick(sessionId, { ...after, at: deps.now() });
    },
    openModelMenu(sessionId: string, part: "model" | "effort"): void {
      take(sessionId);
      const v = view(sessionId);
      const set = setTo(v.applied, v.pick, v.defaults);
      const rows = menuRows(v.models, set);
      setMenu(initialMenu(sessionId, rows, currentRow(rows, set), part));
      deps.openMenu({ onKey: modelMenuKey });
    },
    closeModelMenu(): void {
      setMenu(null);
      deps.closeMenu();
    },
    menu: (): MenuState | null => menu,
    modelMenuKey,
    /** The pointer's actions: a highlight, a level made the stepped effort, "More models", a click on a row. */
    highlight(index: number): void {
      act({ highlight: index }, "");
    },
    stepTo(level: Effort): void {
      const m = menu;
      if (!m || m.active === null) return;
      const row = m.rows[m.active];
      const fitted = row ? effortOn(row, level) : null;
      if (fitted) setMenu({ ...m, stepped: fitted });
    },
    more(): void {
      act({ more: true }, "");
    },
    clickRow(index: number, scope: "default" | "session"): void {
      pickRow(index, scope);
    },
    onNotice(sink: (sessionId: string, text: string) => void): () => void {
      noticeSinks.add(sink);
      return () => noticeSinks.delete(sink);
    },
    stop(): void {
      offInfo?.();
      offInfo = null;
    },
  };
}

export type ModelStore = ReturnType<typeof createModelStore>;

export const modelStore: ModelStore = createModelStore({
  storage: typeof localStorage === "undefined" ? null : localStorage,
  now: () => Date.now(),
  ask: (sessionId, request) => control.ask(sessionId, request),
  saveDefault: (model, resolved, effort) => control.saveDefault(model, resolved, effort),
  info: control.info,
  onInfo: control.onInfo,
  openMenu: ({ onKey }) => openMenu("model", { onKey }),
  closeMenu: (opts) => closeMenu("model", opts),
});

export const { picks, appliedOf, openModelMenu, modelMenuKey } = modelStore;

const none = () => () => {};

/** The session's pick, applied, list and defaults; asks `chat_info` once the folder is known. */
export function useModel(sessionId: string | null, cwd: string | null): ModelView | null {
  useEffect(() => {
    if (sessionId) modelStore.need(sessionId, cwd);
  }, [sessionId, cwd]);
  const read = () => (sessionId ? modelStore.view(sessionId) : null);
  return useSyncExternalStore(sessionId ? modelStore.subscribe : none, read, read);
}

export function useModelMenu(): MenuState | null {
  return useSyncExternalStore(modelStore.subscribe, modelStore.menu, modelStore.menu);
}
