// @vitest-environment jsdom
import { describe, it, expect, vi, afterEach } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import ComposerDock from "./ComposerDock";
import { initialChat } from "../lib/chat";
import { drafts } from "../lib/drafts";
import { closeMenu, openKind } from "../lib/dockMenu";
import { modelStore } from "../lib/modelStore";
import type { ChatInfo, Effort, InfoReply, ModelInfo } from "../lib/control";
import type { ChatHandle } from "../hooks/useChat";

const ALL: Effort[] = ["low", "medium", "high", "xhigh", "max"];
const model = (value: string, resolvedModel: string, displayName: string, levels: Effort[] | null = ALL): ModelInfo => ({
  value,
  resolvedModel,
  displayName,
  description: `${displayName} description`,
  supportsEffort: levels !== null,
  supportedEffortLevels: levels ?? [],
  supportsAdaptiveThinking: true,
  supportsFastMode: false,
  supportsThinkingOff: levels === null,
});
const MODELS = [
  model("default", "claude-opus-5-5", "Default (recommended)"),
  model("opus", "claude-opus-5-5", "Opus 5.5"),
  model("sonnet", "claude-sonnet-5-5", "Sonnet 5.5"),
  model("haiku", "claude-haiku-5-5", "Haiku 5.5"),
  model("claude-opus-4-6", "claude-opus-4-6", "Opus 4.6", ["low", "medium", "high", "max"]),
  model("claude-haiku-4-5-20251001", "claude-haiku-4-5-20251001", "Haiku 4.5", null),
];
const info: ChatInfo = {
  version: "2.1.332",
  models: MODELS,
  outputStyle: "default",
  outputStyles: [],
  plan: null,
  provider: null,
  fastMode: { state: "off", disabledReason: null },
  folder: {
    commands: [],
    agents: [],
    defaults: { model: "claude-opus-5-5", effort: "medium", thinkingSummaries: false, configured: "opus", efforts: { "claude-sonnet-5-5": "xhigh" }, readAt: 1 },
  },
};
const reply: InfoReply = { info, live: false, at: 1, folderFrom: null };
const saved = vi.fn(async (..._a: unknown[]) => {});
const asked = vi.fn(async (..._a: unknown[]) => ({}));

vi.mock("../lib/control", async (orig) => ({
  ...(await orig<typeof import("../lib/control")>()),
  control: {
    info: async () => reply,
    onInfo: () => () => {},
    ask: (...a: unknown[]) => asked(...a),
    saveDefault: (...a: unknown[]) => saved(...a),
  },
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
document.execCommand = () => false;
Element.prototype.scrollIntoView = () => {};
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
};

let root: Root | null = null;
let n = 0;
afterEach(() => {
  act(() => root?.unmount());
  root = null;
  closeMenu();
  modelStore.closeModelMenu();
  document.body.innerHTML = "";
  saved.mockClear();
  asked.mockClear();
});

const setValue = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;

async function dock() {
  const sessionId = `m${++n}`;
  const chat: ChatHandle = {
    state: { ...initialChat },
    send: vi.fn(),
    interrupt: vi.fn(),
    answer: vi.fn(async () => true as const),
    dismiss: vi.fn(async () => true as const),
    settle: vi.fn(),
  };
  const host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  await act(async () => root!.render(<ComposerDock chat={chat} sessionId={sessionId} cwd="/work" info={{ contextTokens: 0 }} history={[]} blocked={null} />));
  await act(async () => {});
  const ta = host.querySelector<HTMLTextAreaElement>("textarea")!;
  ta.focus();
  const q = <T extends Element = HTMLElement>(sel: string) => host.querySelector<T>(sel);
  const key = (k: string, m: KeyboardEventInit = {}) => {
    const e = new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...m });
    act(() => void ta.dispatchEvent(e));
    return e;
  };
  return {
    sessionId,
    chat,
    ta,
    q,
    key,
    menu: () => q("[data-chat-menu=model]"),
    active: () => q("[data-model-row][data-active]")?.getAttribute("data-model-row") ?? null,
    shown: () => q("[data-effort-level][data-shown]")?.getAttribute("data-effort-level") ?? null,
    open: () => act(() => modelStore.openModelMenu(sessionId, "model")),
    type: (text: string) =>
      act(() => {
        setValue.call(ta, text);
        ta.setSelectionRange(text.length, text.length);
        ta.dispatchEvent(new Event("input", { bubbles: true }));
      }),
    move: (sel: string, x: number, y: number) => act(() => void q(sel)!.dispatchEvent(new MouseEvent("mousemove", { clientX: x, clientY: y, bubbles: true }))),
    click: (sel: string) => {
      const el = q(sel)!;
      const down = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
      act(() => {
        el.dispatchEvent(down);
        el.dispatchEvent(new MouseEvent("click", { bubbles: true }));
      });
      return down.defaultPrevented;
    },
    box: () => drafts.text(sessionId),
  };
}

const settle = () => act(async () => {});

describe("the model menu in the dock", () => {
  it("opens on the current row, the folder's configured opus, with its effort shown", async () => {
    const d = await dock();
    d.open();
    expect(d.menu()).not.toBeNull();
    expect(d.active()).toBe("opus");
    expect(d.q("[data-model-row=opus][data-current]")).not.toBeNull();
    expect(d.shown()).toBe("medium");
    expect(d.q("[data-model-more]")!.textContent).toBe("More models (1)");
    d.key("ArrowDown");
    expect(d.active()).toBe("sonnet");
    expect(d.shown()).toBe("xhigh");
  });

  it("a digit picks its row once, closes, is prevented, and leaves the box's text and caret; its repeats are swallowed", async () => {
    const d = await dock();
    d.type("keep me");
    d.ta.setSelectionRange(2, 2);
    d.open();
    const e = d.key("3", { code: "Digit3" });
    await settle();
    expect(e.defaultPrevented).toBe(true);
    expect(d.menu()).toBeNull();
    expect(saved).toHaveBeenCalledTimes(1);
    expect(saved).toHaveBeenCalledWith("sonnet", "claude-sonnet-5-5", "xhigh");
    expect(d.box()).toBe("keep me");
    expect([d.ta.selectionStart, d.ta.selectionEnd]).toEqual([2, 2]);
    for (let i = 0; i < 3; i++) expect(d.key("3", { code: "Digit3", repeat: true }).defaultPrevented).toBe(true);
    expect(saved).toHaveBeenCalledTimes(1);
    expect(d.box()).toBe("keep me");
    expect(d.key("3", { code: "Digit3" }).defaultPrevented, "a fresh keydown types").toBe(false);
  });

  it("with the menu closed, a digit is text: nothing is saved or asked", async () => {
    const d = await dock();
    expect(d.key("2", { code: "Digit2" }).defaultPrevented).toBe(false);
    expect(saved).not.toHaveBeenCalled();
    expect(asked).not.toHaveBeenCalled();
  });

  it("a held Enter's repeat writes nothing and leaves it open; /model sent by Enter opens it and its repeats pick nothing", async () => {
    const d = await dock();
    d.open();
    expect(d.key("Enter", { code: "Enter", repeat: true }).defaultPrevented).toBe(true);
    expect(d.menu()).not.toBeNull();
    act(() => modelStore.closeModelMenu());
    d.type("/model");
    d.key("Enter", { code: "Enter" });
    expect(d.menu()).not.toBeNull();
    expect(d.box()).toBe("");
    for (let i = 0; i < 3; i++) d.key("Enter", { code: "Enter", repeat: true });
    await settle();
    expect(d.menu()).not.toBeNull();
    expect(saved).not.toHaveBeenCalled();
    expect(asked).not.toHaveBeenCalled();
    expect(d.chat.send).not.toHaveBeenCalled();
  });

  it("⌥P closes it, its repeats leave it closed, and ⌥'s own keydown before it leaves it open", async () => {
    const d = await dock();
    d.open();
    expect(d.key("Alt", { code: "AltLeft", altKey: true }).defaultPrevented).toBe(false);
    expect(d.menu()).not.toBeNull();
    expect(d.key("π", { code: "KeyP", altKey: true }).defaultPrevented).toBe(true);
    expect(d.menu()).toBeNull();
    expect(d.key("π", { code: "KeyP", altKey: true, repeat: true }).defaultPrevented).toBe(true);
    expect(openKind()).toBeNull();
  });

  it("any other key closes it and goes on, not handled", async () => {
    const d = await dock();
    d.open();
    expect(d.key("a", { code: "KeyA" }).defaultPrevented).toBe(false);
    expect(d.menu()).toBeNull();
  });

  it("⌃'s own keydown, then ⌃Enter, picks the highlighted model and sends nothing", async () => {
    const d = await dock();
    d.open();
    d.key("ArrowDown");
    d.key("Control", { code: "ControlLeft", ctrlKey: true });
    expect(d.menu()).not.toBeNull();
    d.key("Enter", { code: "Enter", ctrlKey: true });
    await settle();
    expect(d.menu()).toBeNull();
    expect(saved).toHaveBeenCalledWith("sonnet", "claude-sonnet-5-5", "xhigh");
    expect(d.chat.send).not.toHaveBeenCalled();
  });

  it("draws This session only on the highlighted row only, following a real pointer move; its click picks for the session alone", async () => {
    const d = await dock();
    d.open();
    expect(d.q("[data-model-row=opus] [data-model-session]")).not.toBeNull();
    expect(document.querySelectorAll("[data-model-session]").length).toBe(1);
    d.move("[data-model-row=haiku]", 10, 10);
    expect(d.active(), "the first move only records where the pointer rests").toBe("opus");
    d.move("[data-model-row=haiku]", 10, 30);
    expect(d.active()).toBe("haiku");
    expect(d.q("[data-model-row=haiku] [data-model-session]")).not.toBeNull();
    expect(d.click("[data-model-session]")).toBe(true);
    await settle();
    expect(document.activeElement).toBe(d.ta);
    expect(d.menu()).toBeNull();
    expect(saved).not.toHaveBeenCalled();
    expect(modelStore.picks.get(d.sessionId)?.model).toBe("haiku");
  });

  it("a key's highlight survives a move at the pointer's resting position; Enter then picks the key's row", async () => {
    const d = await dock();
    d.open();
    d.move("[data-model-row=haiku]", 5, 5);
    d.key("ArrowDown");
    d.move("[data-model-row=haiku]", 5, 5);
    d.q("[data-model-row=haiku]")!.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
    expect(d.active()).toBe("sonnet");
    d.key("Enter", { code: "Enter" });
    await settle();
    expect(saved).toHaveBeenCalledWith("sonnet", "claude-sonnet-5-5", "xhigh");
  });

  it("a move at the last move's position, on another row as if it slid under the pointer, moves nothing", async () => {
    const d = await dock();
    d.open();
    d.move("[data-model-row=sonnet]", 10, 10);
    d.move("[data-model-row=sonnet]", 10, 30);
    expect(d.active()).toBe("sonnet");
    d.move("[data-model-row=haiku]", 10, 30);
    expect(d.active()).toBe("sonnet");
    d.move("[data-model-more]", 10, 30);
    expect(d.active()).toBe("sonnet");
  });

  it("draws the effort row, one line, whichever row is highlighted: a model with effort, one without, More models", async () => {
    const d = await dock();
    d.open();
    const strip = () => {
      const all = d.menu()!.querySelectorAll("[data-model-effort]");
      expect(all.length, `one effort row with ${d.active() ?? "More models"} highlighted`).toBe(1);
      expect(all[0].className).toContain("whitespace-nowrap");
      return all[0].textContent;
    };
    const seen: string[] = [];
    for (let i = 0; i < 4; i++) {
      seen.push(strip()!);
      d.key("ArrowDown");
    }
    expect(d.q("[data-model-more][data-active]")).not.toBeNull();
    seen.push(strip()!);
    d.key("Enter", { code: "Enter" });
    expect(d.active()).toBe("claude-haiku-4-5-20251001");
    seen.push(strip()!);
    expect(seen[0]).toContain("medium");
    expect(seen[4]).toBe("Effort: highlight a model to see its levels");
    expect(seen[5]).toBe("Haiku 4.5 has no effort setting");
  });

  it("keeps the max line's place on a row without max while another row shows max", async () => {
    const d = await dock();
    d.open();
    for (let i = 0; i < 4; i++) d.key("ArrowRight");
    expect(d.shown()).toBe("max");
    expect(d.q("[data-model-max]")).not.toBeNull();
    for (let i = 0; i < 4; i++) d.key("ArrowDown");
    d.key("Enter", { code: "Enter" });
    expect(d.active()).toBe("claude-haiku-4-5-20251001");
    expect(d.q("[data-model-max]")).toBeNull();
    expect(d.q("[data-model-max-room]")!.className).toContain("invisible");
  });

  it("a click on a row is a default pick; a level's click changes only the effort shown, and Enter saves it", async () => {
    const d = await dock();
    d.open();
    d.click("[data-model-row=haiku]");
    await settle();
    expect(saved).toHaveBeenLastCalledWith("haiku", "claude-haiku-5-5", null);
    d.open();
    expect(d.click("[data-effort-level=high]")).toBe(true);
    expect(d.shown()).toBe("high");
    expect(d.menu()).not.toBeNull();
    expect(document.activeElement).toBe(d.ta);
    d.key("Enter", { code: "Enter" });
    await settle();
    expect(saved).toHaveBeenLastCalledWith("haiku", "claude-haiku-5-5", "high");
  });

  it("More models opens in place with the box keeping focus", async () => {
    const d = await dock();
    d.open();
    expect(d.q("[data-model-row=claude-haiku-4-5-20251001]")).toBeNull();
    d.click("[data-model-more]");
    expect(d.q("[data-model-row=claude-haiku-4-5-20251001]")).not.toBeNull();
    expect(document.activeElement).toBe(d.ta);
  });

  it("an Esc mid-composition leaves it open and is not prevented", async () => {
    const d = await dock();
    d.open();
    expect(d.key("Escape", { isComposing: true }).defaultPrevented).toBe(false);
    expect(d.menu()).not.toBeNull();
    d.key("Escape");
    expect(d.menu()).toBeNull();
  });

  it("Tab focuses This session only with its keys line, and Enter then picks for the session alone", async () => {
    const d = await dock();
    d.open();
    d.key("ArrowDown");
    d.key("Tab", { code: "Tab" });
    expect(d.q("[data-model-session][data-focused]")).not.toBeNull();
    expect(d.q("[data-model-keys]")!.textContent).toContain("A number or Enter switches this session only");
    expect(d.ta.getAttribute("aria-activedescendant")).toBe("chat-model-session");
    d.key("Enter", { code: "Enter" });
    await settle();
    expect(saved).not.toHaveBeenCalled();
    expect(modelStore.picks.get(d.sessionId)?.model).toBe("sonnet");
  });
});
