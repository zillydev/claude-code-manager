import { describe, it, expect, vi } from "vitest";
import { createModelStore, modelCommands, type ModelStoreDeps } from "./modelStore";
import type { ChatInfo, ControlError, ControlRequest, Defaults, Effort, InfoReply, ModelInfo, SettingsAnswer } from "./control";
import type { DraftStorage } from "./drafts";

const ALL: Effort[] = ["low", "medium", "high", "xhigh", "max"];

function model(value: string, resolvedModel: string, displayName: string, levels: Effort[] | null = ALL): ModelInfo {
  return {
    value,
    resolvedModel,
    displayName,
    description: "",
    supportsEffort: levels !== null,
    supportedEffortLevels: levels ?? [],
    supportsAdaptiveThinking: true,
    supportsFastMode: false,
    supportsThinkingOff: levels === null,
  };
}

const MODELS = [
  model("default", "claude-opus-5-5", "Default (recommended)"),
  model("opus", "claude-opus-5-5", "Opus 5.5"),
  model("sonnet", "claude-sonnet-5-5", "Sonnet 5.5"),
  model("haiku", "claude-haiku-5-5", "Haiku 5.5"),
  model("claude-opus-4-6", "claude-opus-4-6", "Opus 4.6", ["low", "medium", "high", "max"]),
  model("claude-haiku-4-5-20251001", "claude-haiku-4-5-20251001", "Haiku 4.5", null),
];

function memoryStorage(): DraftStorage & { map: Map<string, string> } {
  const map = new Map<string, string>();
  return {
    map,
    getItem: (k) => map.get(k) ?? null,
    setItem: (k, v) => void map.set(k, v),
    removeItem: (k) => void map.delete(k),
    key: (i) => [...map.keys()][i] ?? null,
    get length() {
      return map.size;
    },
  };
}

function settings(model: string, effort: Effort | null, effective: SettingsAnswer["effective"] = { model: "opus" }): SettingsAnswer {
  return { effective, sources: [], applied: { model, effort, ultracode: false } };
}

const infoOf = (defaults: Defaults | null = null): ChatInfo => ({
  version: "2.1.332",
  models: MODELS,
  outputStyle: "default",
  outputStyles: [],
  plan: null,
  provider: null,
  fastMode: { state: "off", disabledReason: null },
  folder: { commands: [], agents: [], defaults },
});

const flush = () => new Promise((r) => setTimeout(r, 0));

/** A store over a fake Claude: `ask` answers `get_settings` with `now`, which the setters change. */
function harness(over: Partial<ModelStoreDeps> = {}, opts: { refuse?: ControlError; saveFails?: string; defaults?: Defaults } = {}) {
  const storage = memoryStorage();
  let now = settings("claude-opus-5-5", "medium");
  const asked: ControlRequest[] = [];
  const ask = vi.fn(async (_s: string, request: ControlRequest): Promise<never> => {
    asked.push(request);
    if (request.subtype === "get_settings") return now as never;
    if (opts.refuse) throw opts.refuse;
    if (request.subtype === "set_model") {
      const row = MODELS.find((m) => m.value === request.model);
      now = settings(row?.resolvedModel ?? "claude-opus-5-5", now.applied.effort, now.effective);
      return { model: now.applied.model } as never;
    }
    if (request.subtype === "apply_flag_settings") now = settings(now.applied.model, request.settings.effortLevel ?? null, now.effective);
    return null as never;
  });
  const saveDefault = vi.fn(async () => {
    if (opts.saveFails) throw opts.saveFails;
  });
  const reply: InfoReply = { info: infoOf(opts.defaults ?? null), live: false, at: 1, folderFrom: null };
  const deps: ModelStoreDeps = {
    storage,
    now: () => 1_000,
    ask: ask as unknown as ModelStoreDeps["ask"],
    saveDefault,
    info: vi.fn(async () => reply),
    onInfo: () => () => {},
    openMenu: vi.fn(),
    closeMenu: vi.fn(),
    ...over,
  };
  const store = createModelStore(deps);
  return { store, storage, asked, ask, saveDefault, deps, setNow: (s: SettingsAnswer) => void (now = s) };
}

async function ready(h: ReturnType<typeof harness>, host: "live" | "none" = "live") {
  h.store.need("s", "/w");
  await flush();
  if (host === "live") {
    h.store.hostChanged("s", "live");
    await flush();
  }
}

const key = (k: string, over: Record<string, unknown> = {}) =>
  ({ key: k, code: k, metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, isComposing: false, keyCode: 0, repeat: false, ...over }) as KeyboardEvent;

describe("picks", () => {
  it("round-trip through storage, and a start screen's pick moves to its session and back", () => {
    const h = harness();
    h.store.picks.set("new:/w", { model: "sonnet", at: 5 });
    expect(JSON.parse(h.storage.map.get("cm.model.new:/w")!)).toEqual({ model: "sonnet", at: 5 });
    const again = createModelStore({ ...h.deps });
    expect(again.picks.get("new:/w")).toEqual({ model: "sonnet", at: 5 });
    expect(again.picks.move("new:/w", "s")).toBe(true);
    expect(again.picks.get("s")).toEqual({ model: "sonnet", at: 5 });
    expect(h.storage.map.has("cm.model.new:/w")).toBe(false);
    again.picks.set("new:/w", { effort: "low", at: 6 });
    expect(again.picks.move("s", "new:/w")).toBe(false);
  });

  it("drops a pick untouched for 30 days, and works in memory when storage throws", () => {
    const h = harness();
    h.storage.map.set("cm.model.old", JSON.stringify({ model: "sonnet", at: 1_000 - 31 * 24 * 3600 * 1000 }));
    expect(h.store.picks.get("old")).toBeNull();
    const throwing: DraftStorage = {
      getItem: () => {
        throw new Error("denied");
      },
      setItem: () => {
        throw new Error("denied");
      },
      removeItem: () => {},
      key: () => null,
      length: 0,
    };
    const s = createModelStore({ ...h.deps, storage: throwing });
    s.picks.set("s", { model: "haiku", at: 2 });
    expect(s.picks.get("s")).toEqual({ model: "haiku", at: 2 });
  });
});

describe("applied", () => {
  it("a host turning live asks get_settings and nothing else", async () => {
    const h = harness();
    h.store.picks.set("s", { model: "sonnet", effort: "high", at: 1 });
    await ready(h);
    expect(h.asked.map((r) => r.subtype)).toEqual(["get_settings"]);
    expect(h.store.appliedOf("s")).toEqual({ model: "claude-opus-5-5", effort: "medium", ultracode: false, configured: "opus", efforts: {} });
    h.store.hostChanged("s", "exited");
    expect(h.store.appliedOf("s")).toBeNull();
  });

  it("reads the start flags' result, sends the pick nowhere, and refreshes after each setter's answer", async () => {
    const h = harness();
    await ready(h);
    h.store.openModelMenu("s", "model");
    h.store.modelMenuKey(key("ArrowDown"));
    h.store.modelMenuKey(key("Tab"));
    h.store.modelMenuKey(key("Enter"));
    await flush();
    await flush();
    expect(h.asked.map((r) => r.subtype)).toEqual(["get_settings", "set_model", "get_settings"]);
  });
});

describe("the folder's info", () => {
  const fresh: Defaults = { model: "claude-sonnet-5-5", effort: "high", thinkingSummaries: false, configured: "sonnet", efforts: {}, readAt: 1 };

  it("is asked again each time a hostless session is shown, so defaults a newer settings file dropped go, and new ones come", async () => {
    let defaults: Defaults | null = null;
    const info = vi.fn(async (): Promise<InfoReply> => ({ info: infoOf(defaults), live: false, at: 1, folderFrom: null }));
    const h = harness({ info });
    h.store.need("s", "/w");
    await flush();
    expect(h.store.view("s").defaults).toBeNull();
    defaults = fresh;
    h.store.need("s", "/w");
    await flush();
    expect(h.store.view("s").defaults).toEqual(fresh);
    defaults = null;
    h.store.need("s", "/w");
    await flush();
    expect(h.store.view("s").defaults).toBeNull();
    expect(info).toHaveBeenCalledTimes(3);
  });

  it("is asked again when the host goes down; an answer the host's own chat-info came after is dropped", async () => {
    let defaults: Defaults | null = fresh;
    let answer: (r: InfoReply) => void = () => {};
    let emit: (sessionId: string, info: ChatInfo) => void = () => {};
    const info = vi.fn(() => new Promise<InfoReply>((r) => (answer = r)));
    const h = harness({ info, onInfo: (l) => ((emit = l), () => {}) });
    h.store.need("s", "/w");
    h.store.hostChanged("s", "starting");
    emit("s", infoOf(null));
    answer({ info: infoOf(defaults), live: false, at: 1, folderFrom: null });
    await flush();
    expect(h.store.view("s").defaults).toBeNull();
    h.store.hostChanged("s", "live");
    defaults = null;
    h.store.hostChanged("s", "exited");
    expect(info).toHaveBeenCalledTimes(2);
    answer({ info: infoOf(defaults), live: false, at: 1, folderFrom: null });
    await flush();
    expect(h.store.view("s").defaults).toBeNull();
  });

  it("a page reloaded under a running host takes the list from chat_info, the host's chat-info long gone", async () => {
    const h = harness({}, { defaults: fresh });
    h.store.hostChanged("s", "live");
    h.store.need("s", "/w");
    await flush();
    expect(h.store.view("s").models).toEqual(MODELS);
  });
});

describe("choose", () => {
  async function chooseRow(h: ReturnType<typeof harness>, keys: KeyboardEvent[]) {
    h.store.openModelMenu("s", "model");
    for (const k of keys) h.store.modelMenuKey(k);
    await flush();
    await flush();
  }

  it("saves with saveOf's arguments once on a default pick, never on a session pick", async () => {
    const h = harness();
    await ready(h);
    h.setNow(settings("claude-opus-5-5", "medium", { model: "opus", modelSettings: { "claude-sonnet-5-5": { effortLevel: "xhigh" } } }));
    await h.store.refresh("s");
    await chooseRow(h, [key("3", { code: "Digit3" })]);
    expect(h.saveDefault).toHaveBeenCalledTimes(1);
    expect(h.saveDefault).toHaveBeenCalledWith("sonnet", "claude-sonnet-5-5", "xhigh");
    expect(h.store.picks.get("s")).toEqual({ model: "sonnet", at: 1_000 });
    expect(h.deps.closeMenu).toHaveBeenCalledWith({ heldCode: "Digit3" });
    await chooseRow(h, [key("ArrowDown"), key("Tab"), key("Enter")]);
    expect(h.saveDefault).toHaveBeenCalledTimes(1);
  });

  it("a digit's row carries its own effort shown, though another row is highlighted", async () => {
    const h = harness();
    await ready(h);
    h.setNow(settings("claude-opus-5-5", "medium", { model: "opus", modelSettings: { "claude-haiku-5-5": { effortLevel: "low" } } }));
    await h.store.refresh("s");
    await chooseRow(h, [key("ArrowDown"), key("4", { code: "Digit4" })]);
    expect(h.saveDefault).toHaveBeenCalledWith("haiku", "claude-haiku-5-5", "low");
  });

  it("a number picks its row with nothing highlighted, saving the effort it shows: none, with nothing known", async () => {
    const h = harness();
    h.store.need("s", "/w");
    await flush();
    h.store.openModelMenu("s", "effort");
    expect(h.store.menu()?.active).toBeNull();
    h.store.modelMenuKey(key("2", { code: "Digit2" }));
    await flush();
    expect(h.saveDefault).toHaveBeenCalledWith("opus", "claude-opus-5-5", null);
  });

  it("writes the configured custom value back as model, for opusplan and a pinned id the list lacks; a listed model's full id saves its row", async () => {
    for (const [configured, model, saved] of [
      ["opusplan", "claude-sonnet-5-5", "opusplan"],
      ["claude-sonnet-4-5", "claude-sonnet-4-5", "claude-sonnet-4-5"],
      ["claude-sonnet-5-5", "claude-sonnet-5-5", "sonnet"],
    ]) {
      const h = harness();
      await ready(h);
      h.setNow(settings(model, "high", { model: configured }));
      await h.store.refresh("s");
      await chooseRow(h, [key("ArrowRight"), key("Enter")]);
      expect(h.saveDefault).toHaveBeenCalledWith(saved, model, "xhigh");
    }
  });

  it("an effort-only choice keeps a /model the transcript answered after the pick, and the next host starts on both", async () => {
    const h = harness();
    await ready(h);
    h.store.picks.set("s", { model: "sonnet", at: 500 });
    h.store.follow("s", () => [{ at: 800, command: "/model haiku", output: "Set model to `Haiku 5.5` for this session only" }]);
    h.setNow(settings("claude-haiku-5-5", "medium"));
    await h.store.refresh("s");
    // Opened on the effort part, Enter on the current row is an effort-only choice: the model must come from the transcript.
    h.store.openModelMenu("s", "effort");
    h.store.modelMenuKey(key("ArrowRight"));
    h.store.modelMenuKey(key("Enter"));
    await flush();
    await flush();
    expect(h.store.picks.get("s")).toEqual({ model: "haiku", effort: "high", at: 1_000 });
    expect(h.store.startFor("s")).toEqual({ model: "haiku", effort: "high" });
  });

  it("a choice made while the host starts, before it is in the pool, is sent once its first get_settings is answered", async () => {
    let pooled = false;
    const h = harness();
    const ask = h.deps.ask as unknown as (s: string, r: ControlRequest) => Promise<unknown>;
    const store = createModelStore({
      ...h.deps,
      ask: (async (s: string, r: ControlRequest) => {
        if (!pooled) throw { kind: "no_host", message: "No chat host is running for this session.", code: null } satisfies ControlError;
        return ask(s, r);
      }) as unknown as ModelStoreDeps["ask"],
    });
    store.need("s", "/w");
    await flush();
    store.hostChanged("s", "starting");
    const outcome = store.choose("s", { row: MODELS[2], stepped: null, shown: null, modelPart: true }, "session");
    await flush();
    pooled = true;
    store.hostChanged("s", "live");
    expect(await outcome).toMatchObject({ switched: "ok", saved: "none" });
    expect(h.asked.map((r) => r.subtype)).toEqual(["get_settings", "set_model", "get_settings"]);
    expect(store.appliedOf("s")?.model).toBe("claude-sonnet-5-5");
  });

  it("← / → send nothing", async () => {
    const h = harness();
    await ready(h);
    h.store.openModelMenu("s", "model");
    h.store.modelMenuKey(key("ArrowRight"));
    h.store.modelMenuKey(key("ArrowLeft"));
    await flush();
    expect(h.asked.map((r) => r.subtype)).toEqual(["get_settings"]);
    expect(h.saveDefault).not.toHaveBeenCalled();
    expect(h.store.menu()?.stepped).toBe("medium");
  });

  const refused: ControlError = { kind: "refused", message: "Model 'sonnet' not available", code: null };
  const sonnetEnter = [key("ArrowDown"), key("Enter")];

  it("resolves one outcome after both settle, for each combination", async () => {
    const cases: [Parameters<typeof harness>[1], "live" | "none", object][] = [
      [{ refuse: refused }, "live", { switched: refused, saved: "ok" }],
      [{ refuse: refused, saveFails: "readonly" }, "live", { switched: refused, saved: "readonly" }],
      [{ saveFails: "invalid" }, "live", { switched: "ok", saved: "invalid" }],
      [{ saveFails: "io" }, "none", { switched: "none", saved: "io" }],
      [{}, "live", { switched: "ok", saved: "ok" }],
    ];
    for (const [opts, host, want] of cases) {
      const h = harness({}, opts);
      await ready(h, host);
      const notices: string[] = [];
      h.store.onNotice((_s, t) => notices.push(t));
      const before = h.store.picks.get("s");
      h.store.openModelMenu("s", "model");
      const choice = { row: MODELS[2], stepped: null, shown: "medium" as Effort, modelPart: true };
      const outcome = await h.store.choose("s", choice, "default");
      expect(outcome).toMatchObject({ name: "Sonnet 5.5 at medium effort", effortOnly: false, ...want });
      expect(h.store.picks.get("s")).toEqual(outcome.switched === refused ? before : { model: "sonnet", at: 1_000 });
      for (const k of sonnetEnter) h.store.modelMenuKey(k);
      await flush();
      await flush();
      expect(notices.length).toBe(outcome.switched === "ok" && outcome.saved === "ok" ? 0 : 1);
    }
  });
});

describe("dropModel", () => {
  it("removes the model part and moves a live host to the settings' value, setting at only after the answer", async () => {
    const h = harness();
    await ready(h);
    h.store.picks.set("s", { model: "gone-model-9", effort: "high", at: 5 });
    let atWhenAsked: number | undefined;
    const ask = h.ask.getMockImplementation()!;
    h.ask.mockImplementation(async (sid, request) => {
      if (request.subtype === "set_model") atWhenAsked = h.store.picks.get("s")?.at;
      return ask(sid, request);
    });
    await h.store.dropModel("s");
    expect(h.asked.filter((r) => r.subtype === "set_model")).toEqual([{ subtype: "set_model", model: "opus" }]);
    expect(atWhenAsked).toBe(5);
    expect(h.store.picks.get("s")).toEqual({ effort: "high", at: 1_000 });
    expect(h.asked[h.asked.length - 1]?.subtype).toBe("get_settings");
  });

  it("falls back to the defaults' configured value, then to default", async () => {
    for (const [configured, want] of [["sonnet", "sonnet"], [null, "default"]] as const) {
      const d: Defaults = { model: "claude-opus-5-5", effort: null, thinkingSummaries: false, configured, efforts: {}, readAt: 1 };
      const h = harness({}, { defaults: d });
      await ready(h);
      h.setNow(settings("claude-opus-5-5", "medium", {}));
      await h.store.refresh("s");
      h.store.picks.set("s", { model: "gone", at: 5 });
      await h.store.dropModel("s");
      expect(h.asked.filter((r) => r.subtype === "set_model")).toEqual([{ subtype: "set_model", model: want }]);
    }
  });

  it("asks get_settings first when the failure came before the host's first answer", async () => {
    const h = harness();
    await ready(h, "none");
    h.store.hostChanged("s", "live");
    h.store.hostChanged("s", "exited");
    h.store.hostChanged("s", "live");
    h.asked.length = 0;
    h.store.picks.set("s", { model: "gone", at: 5 });
    h.setNow(settings("gone", null, { model: "sonnet" }));
    const drop = h.store.dropModel("s");
    await drop;
    expect(h.asked.map((r) => r.subtype)).toContain("set_model");
    expect(h.asked.find((r) => r.subtype === "set_model")).toEqual({ subtype: "set_model", model: "sonnet" });
  });

  it("sends nothing with no model part or no live host", async () => {
    const h = harness();
    await ready(h, "none");
    h.store.picks.set("s", { effort: "low", at: 5 });
    await h.store.dropModel("s");
    h.store.picks.set("s", { model: "gone", at: 5 });
    await h.store.dropModel("s");
    expect(h.asked).toEqual([]);
    expect(h.store.picks.get("s")).toEqual({ at: 1_000 });
  });

  it("takes the transcript in before restamping, so an /effort typed after the pick outlives the drop", async () => {
    const h = harness();
    await ready(h, "none");
    h.store.picks.set("s", { model: "gone", effort: "high", at: 5 });
    h.store.follow("s", () => [{ at: 800, command: "/effort low", output: "Set effort level to low (this session only): Quick" }]);
    await h.store.dropModel("s");
    expect(h.store.picks.get("s")).toEqual({ effort: "low", at: 1_000 });
    expect(h.store.startFor("s")).toEqual({ effort: "low" });
  });
});

describe("modelMenuKey", () => {
  it("is false with the model menu closed, and performs menuKey's action on the state kept here", async () => {
    const h = harness();
    await ready(h);
    expect(h.store.modelMenuKey(key("1"))).toBe(false);
    h.store.openModelMenu("s", "model");
    expect(h.deps.openMenu).toHaveBeenCalledTimes(1);
    expect(h.store.menu()?.active).toBe(1);
    expect(h.store.modelMenuKey(key("ArrowDown"))).toBe(true);
    expect(h.store.menu()?.active).toBe(2);
    expect(h.store.modelMenuKey(key("Tab"))).toBe(true);
    expect(h.store.menu()?.sessionButton).toBe(true);
    expect(h.store.modelMenuKey(key("Shift"))).toBe(false);
    expect(h.store.menu()).not.toBeNull();
    expect(h.store.modelMenuKey(key("a"))).toBe(false);
    expect(h.store.menu()).toBeNull();
    expect(h.deps.closeMenu).toHaveBeenLastCalledWith(undefined);
    h.store.openModelMenu("s", "model");
    expect(h.store.modelMenuKey(key("π", { code: "KeyP", altKey: true }))).toBe(true);
    expect(h.deps.closeMenu).toHaveBeenLastCalledWith({ heldCode: "KeyP" });
  });
});

describe("modelCommands", () => {
  it("takes the /model and /effort command turns with their output and time", () => {
    const turns = [
      { type: "command", timestamp: "2026-11-26T00:00:01.000Z", command: "/model sonnet", output: "Set model to `Sonnet 5.5`" },
      { type: "command", timestamp: "2026-11-26T00:00:02.000Z", command: "/effort" },
      { type: "command", timestamp: "2026-11-26T00:00:03.000Z", command: "/models" },
      { type: "user", timestamp: "2026-11-26T00:00:04.000Z" },
    ];
    expect(modelCommands(turns)).toEqual([
      { at: Date.parse("2026-11-26T00:00:01.000Z"), command: "/model sonnet", output: "Set model to `Sonnet 5.5`" },
      { at: Date.parse("2026-11-26T00:00:02.000Z"), command: "/effort", output: null },
    ]);
  });
});
