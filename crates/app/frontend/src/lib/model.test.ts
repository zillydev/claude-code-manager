import { describe, expect, it } from "vitest";
import modelSettings from "../../../src/chat/testdata/model-settings.jsonl?raw";
import type { ControlError, Defaults, Effort, ModelInfo } from "./control";
import {
  GLYPH,
  changes,
  chipText,
  choiceOf,
  currentRow,
  effortOn,
  effortShown,
  fromTranscript,
  initialMenu,
  menuKey,
  menuRows,
  modelCommand,
  outcomeName,
  outcomeNotice,
  pickOf,
  reduceMenu,
  saveOf,
  setTo,
  shown,
  startOf,
  stepEffort,
  visibleCount,
  type Applied,
  type Choice,
  type MenuKeyLike,
  type MenuRow,
  type MenuState,
  type ModelCommand,
  type Pick,
  type ShownCtx,
} from "./model";

const ALL: Effort[] = ["low", "medium", "high", "xhigh", "max"];

function model(value: string, resolvedModel: string, displayName: string, levels: Effort[] | null = ALL): ModelInfo {
  return {
    value,
    resolvedModel,
    displayName,
    description: `${displayName} description`,
    supportsEffort: levels !== null,
    supportedEffortLevels: levels ?? [],
    supportsAdaptiveThinking: true,
    supportsFastMode: false,
    supportsThinkingOff: levels === null,
  };
}

// The stand-in's list: five shown, then "More models (1)" holding Haiku 4.5.
const DEFAULT = model("default", "claude-opus-5-5", "Default (recommended)");
const OPUS = model("opus", "claude-opus-5-5", "Opus 5.5");
const SONNET = model("sonnet", "claude-sonnet-5-5", "Sonnet 5.5");
const HAIKU = model("haiku", "claude-haiku-5-5", "Haiku 5.5");
const OPUS46 = model("claude-opus-4-6", "claude-opus-4-6", "Opus 4.6", ["low", "medium", "high", "max"]);
const HAIKU45 = model("claude-haiku-4-5-20251001", "claude-haiku-4-5-20251001", "Haiku 4.5", null);
const MODELS = [DEFAULT, OPUS, SONNET, HAIKU, OPUS46, HAIKU45];

function applied(over: Partial<Applied> = {}): Applied {
  return { model: "claude-opus-5-5", effort: "medium", ultracode: false, configured: "opus", efforts: {}, ...over };
}

function defaults(over: Partial<Defaults> = {}): Defaults {
  return { model: "claude-opus-5-5", effort: "medium", thinkingSummaries: false, configured: "opus", efforts: {}, readAt: 1, ...over };
}

function cmd(at: number, command: string, output: string | null): ModelCommand {
  return { at, command, output };
}

function key(k: string, over: Partial<MenuKeyLike> = {}): MenuKeyLike {
  return { key: k, metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, isComposing: false, keyCode: 0, ...over };
}

function menu(over: Partial<MenuState> = {}): MenuState {
  return { sessionId: "s", rows: MODELS, active: 1, opened: 1, more: false, part: "model", stepped: null, sessionButton: false, ...over };
}

// The real list `initialize` reported in model-settings.jsonl (claude 2.1.332): Haiku 5.5 is `haiku`, resolving to
// `claude-haiku-5-5`, fifth of fourteen.
const RECORDED: ModelInfo[] = (() => {
  for (const line of modelSettings.split("\n")) {
    if (!line.includes("resolvedModel")) continue;
    const out = (JSON.parse(line) as { stdout?: string }).stdout;
    const models = out ? (JSON.parse(out) as { response?: { response?: { models?: ModelInfo[] } } }).response?.response?.models : undefined;
    if (models) return models;
  }
  throw new Error("model-settings.jsonl holds no initialize list");
})();

const ctrlErr = (kind: ControlError["kind"], message: string): ControlError => ({ kind, message, code: null });

describe("fromTranscript", () => {
  it("takes a typed /model's answer by display name, and the TUI picker's effort", () => {
    expect(fromTranscript(null, [cmd(10, "/model sonnet", "Set model to `Sonnet 5.5` for this session only")], MODELS)).toEqual({ model: "sonnet", at: 10 });
    const tui = cmd(20, "/model", "Set model to `Haiku 5.5` for this session only with `high` effort");
    expect(fromTranscript(null, [tui], MODELS)).toEqual({ model: "haiku", effort: "high", at: 20 });
  });

  it("matches a full id by resolved model, never through the Default row, and keeps an unlisted claude- id", () => {
    expect(fromTranscript(null, [cmd(1, "/model x", "Set model to `claude-opus-5-5`")], MODELS)?.model).toBe("opus");
    expect(fromTranscript(null, [cmd(1, "/model x", "Set model to `claude-haiku-4-5-20251001`")], MODELS)?.model).toBe("claude-haiku-4-5-20251001");
    expect(fromTranscript(null, [cmd(1, "/model x", "Set model to `claude-sonnet-4-6`")], MODELS)?.model).toBe("claude-sonnet-4-6");
  });

  it("reads set_model's own alias-with-id answer", () => {
    expect(fromTranscript(null, [cmd(1, "/model haiku", "Set model to `haiku (claude-haiku-5-5)`")], MODELS)?.model).toBe("haiku");
  });

  it("falls back to the argument when the command has no answer", () => {
    expect(fromTranscript(null, [cmd(1, "/model opusplan", null)], MODELS)).toEqual({ model: "opusplan", at: 1 });
    expect(fromTranscript(null, [cmd(1, "/effort low", "")], MODELS)).toEqual({ effort: "low", at: 1 });
    expect(fromTranscript(null, [cmd(1, "/model", null)], MODELS)).toBeNull();
  });

  it("takes /effort's answer, and a word outside the levels drops the effort part", () => {
    const pick: Pick = { model: "sonnet", effort: "high", at: 0 };
    expect(fromTranscript(pick, [cmd(5, "/effort low", "Set effort level to low (this session only): Quick")], MODELS)).toEqual({ model: "sonnet", effort: "low", at: 5 });
    expect(fromTranscript(pick, [cmd(5, "/effort", "Set effort level to high (saved as your default for new sessions): Comprehensive")], MODELS)?.effort).toBe("high");
    expect(fromTranscript(pick, [cmd(6, "/effort auto", null)], MODELS)).toEqual({ model: "sonnet", at: 6 });
  });

  it("keeps an /effort answered on a model without effort", () => {
    const pick: Pick = { model: "claude-haiku-4-5-20251001", at: 0 };
    expect(fromTranscript(pick, [cmd(3, "/effort low", "Set effort level to low (this session only): Quick")], MODELS)?.effort).toBe("low");
  });

  it("ignores commands at or before the pick, errors, usage lines and the TUI's Kept", () => {
    const pick: Pick = { model: "opus", at: 100 };
    expect(fromTranscript(pick, [cmd(100, "/model sonnet", "Set model to `Sonnet 5.5` for this session only")], MODELS)).toBe(pick);
    expect(fromTranscript(pick, [cmd(90, "/model sonnet", "Set model to `Sonnet 5.5` for this session only")], MODELS)).toBe(pick);
    const noise = [
      cmd(101, "/model nope", "Model 'nope' not found"),
      cmd(102, "/model", "Current model: `Haiku 5.5` (effort: low)\nUsage: /model <name>."),
      cmd(103, "/model", "Kept model as Opus 5.5"),
      cmd(104, "/effort", "Usage: /effort <low|medium|high|xhigh|max|auto|ultracode [on|off]>"),
      cmd(105, "/compact", "Compacted"),
    ];
    expect(fromTranscript(pick, noise, MODELS)).toBe(pick);
  });

  it("applies commands oldest first, each moving at", () => {
    const later = cmd(30, "/model haiku", "Set model to `Haiku 5.5` for this session only");
    const earlier = cmd(20, "/model sonnet", "Set model to `Sonnet 5.5` for this session only");
    expect(fromTranscript(null, [later, earlier], MODELS)).toEqual({ model: "haiku", at: 30 });
  });
});

describe("startOf", () => {
  it("carries the pick's parts, null with neither", () => {
    expect(startOf(null)).toBeNull();
    expect(startOf({ at: 1 })).toBeNull();
    expect(startOf({ model: "sonnet", effort: "high", at: 1 })).toEqual({ model: "sonnet", effort: "high" });
    expect(startOf({ effort: "low", at: 1 })).toEqual({ effort: "low" });
  });
});

describe("shown and chipText", () => {
  it("is applied with a host", () => {
    expect(shown(applied({ model: "claude-sonnet-5-5", effort: "high" }), { model: "haiku", at: 1 }, defaults(), MODELS)).toEqual({ model: "sonnet-5-5", effort: "high", ultracode: false });
  });

  it("is the pick over the defaults with no host", () => {
    expect(shown(null, null, defaults(), MODELS)).toEqual({ model: "opus-5-5", effort: "medium" });
    expect(shown(null, { effort: "high", at: 1 }, defaults(), MODELS)).toEqual({ model: "opus-5-5", effort: "high" });
    expect(shown(null, { model: "opus", at: 1 }, defaults(), MODELS)).toEqual({ model: "opus-5-5", effort: "medium" });
  });

  it("names another model with no effort unless the defaults saved one for it", () => {
    expect(shown(null, { model: "sonnet", at: 1 }, defaults(), MODELS)).toEqual({ model: "sonnet-5-5", effort: null });
    expect(shown(null, { model: "sonnet", at: 1 }, defaults({ efforts: { "claude-sonnet-5-5": "xhigh" } }), MODELS)).toEqual({ model: "sonnet-5-5", effort: "xhigh" });
    expect(shown(null, { model: "claude-haiku-4-5-20251001", effort: "high", at: 1 }, defaults(), MODELS)).toEqual({ model: "haiku-4-5", effort: null });
  });

  it("is null with nothing known", () => {
    expect(shown(null, null, null, MODELS)).toBeNull();
    expect(shown(null, { effort: "low", at: 1 }, null, MODELS)).toBeNull();
  });

  it("reads as the chip", () => {
    expect(chipText({ model: "opus-5-5", effort: "high" }, false)).toBe("opus-5-5 · high");
    expect(chipText({ model: "opus-5-5", effort: "high", ultracode: true }, false)).toBe("opus-5-5 · high · ultracode");
    expect(chipText({ model: "sonnet-5-5", effort: null }, false)).toBe("sonnet-5-5");
    expect(chipText({ model: "opus-5-5", effort: "high" }, true)).toBe("opus-5-5");
    expect(chipText(null, false)).toBe("Default model");
  });
});

describe("setTo", () => {
  it("maps a pick of default and no model key to the Default row, a file's own default to the string", () => {
    expect(setTo(null, { model: "default", at: 1 }, defaults())).toEqual({ value: null, inUse: null });
    expect(setTo(applied({ configured: null }), null, null)).toEqual({ value: null, inUse: "claude-opus-5-5" });
    expect(setTo(applied({ configured: "default", model: "default" }), null, null)).toEqual({ value: "default", inUse: "default" });
  });

  it("takes inUse from the defaults when the session is set to their configured value, else a full id", () => {
    expect(setTo(null, null, defaults())).toEqual({ value: "opus", inUse: "claude-opus-5-5" });
    expect(setTo(null, { model: "sonnet", at: 1 }, defaults())).toEqual({ value: "sonnet", inUse: null });
    expect(setTo(null, { model: "claude-sonnet-5-5", at: 1 }, null)).toEqual({ value: "claude-sonnet-5-5", inUse: "claude-sonnet-5-5" });
  });

  it("is null with no host, no pick and no defaults", () => {
    expect(setTo(null, null, null)).toBeNull();
    expect(setTo(null, { effort: "high", at: 1 }, null)).toBeNull();
  });
});

describe("menuRows", () => {
  it("adds no row for a listed value or no key", () => {
    expect(menuRows(MODELS, { value: "opus", inUse: "claude-opus-5-5" })).toEqual(MODELS);
    expect(menuRows(MODELS, { value: null, inUse: "claude-opus-5-5" })).toEqual(MODELS);
  });

  it("adds Opus Plan Mode after the fifth, with Sonnet's levels", () => {
    const rows = menuRows(MODELS, { value: "opusplan", inUse: "claude-sonnet-5-5" });
    expect(rows).toHaveLength(7);
    expect(rows[5]).toMatchObject({ value: "opusplan", displayName: "Opus Plan Mode", description: "Use Opus in plan mode, Sonnet otherwise", resolvedModel: "claude-sonnet-5-5", custom: true, supportsEffort: true, supportedEffortLevels: ALL });
    expect(rows[6]).toBe(HAIKU45);
  });

  it("adds no row for a full id a listed row resolves to or names, with or without a suffix or a date", () => {
    expect(RECORDED[4]).toMatchObject({ value: "haiku", resolvedModel: "claude-haiku-5-5", displayName: "Haiku 5.5" });
    for (const value of ["claude-haiku-5-5", "claude-haiku-5-5[1m]", "haiku[1m]", "claude-haiku-5-5-20261101"]) {
      expect(menuRows(RECORDED, { value, inUse: "claude-haiku-5-5" }), value).toEqual(RECORDED);
    }
    expect(menuRows(RECORDED, { value: "claude-haiku-4-5", inUse: "claude-haiku-4-5-20251001" })).toEqual(RECORDED);
    expect(menuRows(RECORDED, { value: "claude-opus-5-5", inUse: "claude-opus-5-5" })).toEqual(RECORDED);
    expect(menuRows(RECORDED, { value: null, inUse: "claude-haiku-5-5[1m]" })).toEqual(RECORDED);
  });

  it("adds a row for a pinned id the list lacks", () => {
    const rows = menuRows(MODELS, { value: "claude-sonnet-4-5", inUse: "claude-sonnet-4-5" });
    expect(rows[5]).toMatchObject({ value: "claude-sonnet-4-5", displayName: "claude-sonnet-4-5", description: "Custom model", custom: true, supportsEffort: true });
  });

  it("adds a row with no levels for a file's own default though a Default row is listed", () => {
    const rows = menuRows(MODELS, { value: "default", inUse: "default" });
    expect(rows[5]).toMatchObject({ value: "default", displayName: "default", resolvedModel: "default", custom: true, supportsEffort: false, supportedEffortLevels: [] });
  });

  it("adds a row for an applied id no row resolves to", () => {
    const rows = menuRows(MODELS, { value: null, inUse: "claude-fable-9" });
    expect(rows[5]).toMatchObject({ value: "claude-fable-9", displayName: "fable-9", description: "Custom model", custom: true, supportedEffortLevels: ALL });
  });

  it("appends after a short list", () => {
    expect(menuRows([DEFAULT, OPUS], { value: "opusplan", inUse: null }).map((r) => r.value)).toEqual(["default", "opus", "opusplan"]);
  });
});

describe("currentRow", () => {
  const at = (set: Parameters<typeof currentRow>[1]) => {
    const rows = menuRows(MODELS, set);
    const i = currentRow(rows, set);
    return i === null ? null : rows[i].value + (rows[i].custom ? "*" : "");
  };

  it("ticks the named row, never Default for a name", () => {
    expect(at({ value: "opus", inUse: "claude-opus-5-5" })).toBe("opus");
    expect(at({ value: null, inUse: "claude-opus-5-5" })).toBe("default");
    expect(at(setTo(null, { model: "default", at: 1 }, null))).toBe("default");
  });

  it("ticks the custom row for opusplan, a pinned id the list lacks and a file's own default", () => {
    expect(at({ value: "opusplan", inUse: "claude-sonnet-5-5" })).toBe("opusplan*");
    expect(at({ value: "claude-sonnet-4-5", inUse: "claude-sonnet-4-5" })).toBe("claude-sonnet-4-5*");
    expect(at({ value: "default", inUse: "default" })).toBe("default*");
  });

  it("ticks the listed row a full id names, never Default and never a custom row", () => {
    const real = (set: Parameters<typeof currentRow>[1]) => {
      const rows = menuRows(RECORDED, set);
      const i = currentRow(rows, set);
      return i === null ? null : rows[i].value + (rows[i].custom ? "*" : "");
    };
    // The guided walk's session: its pick holds the full id, and Claude applies it.
    const set = setTo(applied({ model: "claude-haiku-5-5", configured: "sonnet" }), { model: "claude-haiku-5-5", at: 1 }, null);
    expect(set).toEqual({ value: "claude-haiku-5-5", inUse: "claude-haiku-5-5" });
    expect(real(set)).toBe("haiku");
    expect(real(setTo(null, { model: "claude-haiku-5-5", at: 1 }, null))).toBe("haiku");
    expect(real({ value: "claude-haiku-5-5[1m]", inUse: "claude-haiku-5-5" })).toBe("haiku");
    expect(real({ value: "claude-opus-5-5", inUse: "claude-opus-5-5" })).toBe("opus");
    expect(real({ value: "claude-haiku-4-5", inUse: "claude-haiku-4-5-20251001" })).toBe("claude-haiku-4-5-20251001");
    expect(real({ value: "sonnet", inUse: "claude-haiku-5-5[1m]" })).toBe("haiku");
  });

  it("gives way to the model in use when the named row does not run it", () => {
    expect(at({ value: "sonnet", inUse: "claude-opus-5-5" })).toBe("opus");
    expect(at({ value: "sonnet", inUse: null })).toBe("sonnet");
    expect(at({ value: "sonnet", inUse: "claude-fable-9" })).toBe("claude-fable-9*");
  });

  it("is none with nothing known", () => {
    expect(currentRow(MODELS, null)).toBeNull();
  });
});

describe("effortShown", () => {
  const saved = applied({ efforts: { "claude-sonnet-5-5": "xhigh", "claude-haiku-5-5": "low" } });

  it("shows a row's saved effort as the highlight reaches it", () => {
    expect(effortShown(SONNET, false, null, null, saved, null)).toBe("xhigh");
    expect(effortShown(HAIKU, false, null, null, saved, null)).toBe("low");
    expect(effortShown(OPUS46, false, null, null, saved, null)).toBeNull();
  });

  it("shows the pick's effort, then a stepped one, on every row", () => {
    const pick: Pick = { model: "opus", effort: "high", at: 1 };
    expect(effortShown(SONNET, false, null, pick, saved, null)).toBe("high");
    expect(effortShown(SONNET, false, "low", pick, saved, null)).toBe("low");
  });

  it("shows the effort in use on the current row, with and without a host", () => {
    expect(effortShown(OPUS, true, null, null, applied({ effort: "xhigh" }), null)).toBe("xhigh");
    expect(effortShown(OPUS, true, null, null, null, defaults())).toBe("medium");
    const d = defaults();
    const chip = shown(null, null, d, MODELS);
    expect(effortShown(OPUS, true, null, null, null, d)).toBe(chip?.effort);
    expect(effortShown(SONNET, false, null, null, null, defaults({ efforts: { "claude-sonnet-5-5": "xhigh" } }))).toBe("xhigh");
  });
});

describe("effortOn and stepEffort", () => {
  it("fits a level to the row", () => {
    expect(effortOn(OPUS46, "xhigh")).toBe("high");
    expect(effortOn(OPUS46, "max")).toBe("max");
    expect(effortOn(HAIKU45, "high")).toBeNull();
    expect(effortOn(OPUS, null)).toBeNull();
    expect(effortOn(model("x", "claude-x", "X", ["high"]), "low")).toBeNull();
  });

  it("steps within the levels and stops at the ends", () => {
    expect(stepEffort(ALL, "high", 1)).toBe("xhigh");
    expect(stepEffort(ALL, "high", -1)).toBe("medium");
    expect(stepEffort(ALL, "max", 1)).toBe("max");
    expect(stepEffort(ALL, "low", -1)).toBe("low");
    expect(stepEffort(["low", "medium", "high", "max"], "high", 1)).toBe("max");
    expect(stepEffort(["low", "medium", "high", "max"], "xhigh", 1)).toBe("max");
    expect(stepEffort(["low", "medium", "high", "max"], "xhigh", -1)).toBe("high");
  });

  it("gives medium on the first step from none", () => {
    expect(stepEffort(ALL, null, 1)).toBe("medium");
    expect(stepEffort(ALL, null, -1)).toBe("medium");
    expect(stepEffort([], null, 1)).toBeNull();
  });
});

describe("changes", () => {
  const choice = (row: ModelInfo, over: Partial<Choice> = {}): Choice => ({ row, stepped: null, shown: null, modelPart: true, ...over });

  it("sends nothing for an unchanged part", () => {
    expect(changes(choice(OPUS), { model: "opus", at: 1 }, applied())).toEqual([]);
    expect(changes(choice(OPUS, { stepped: "medium" }), { model: "opus", effort: "medium", at: 1 }, applied())).toEqual([]);
  });

  it("sends no flag for a model change with no stepped or picked effort", () => {
    expect(changes(choice(SONNET), { model: "sonnet", at: 1 }, applied())).toEqual([{ subtype: "set_model", model: "sonnet" }]);
  });

  it("sends the pick's effort again after a model change", () => {
    expect(changes(choice(SONNET), { model: "sonnet", effort: "high", at: 1 }, applied({ effort: "high" }))).toEqual([
      { subtype: "set_model", model: "sonnet" },
      { subtype: "apply_flag_settings", settings: { effortLevel: "high" } },
    ]);
  });

  it("sends a stepped effort alone, fitted, and no set_model for an effort-only choice", () => {
    expect(changes(choice(OPUS, { stepped: "high", modelPart: false }), { model: "opus", effort: "high", at: 1 }, applied())).toEqual([
      { subtype: "apply_flag_settings", settings: { effortLevel: "high" } },
    ]);
    expect(changes(choice(SONNET, { stepped: "high", modelPart: false }), { effort: "high", at: 1 }, applied())).toEqual([
      { subtype: "apply_flag_settings", settings: { effortLevel: "high" } },
    ]);
  });

  it("sends no effort to a model without effort", () => {
    expect(changes(choice(HAIKU45, { stepped: "high" }), { model: HAIKU45.value, effort: "high", at: 1 }, applied())).toEqual([
      { subtype: "set_model", model: HAIKU45.value },
    ]);
  });
});

describe("pickOf", () => {
  it("keeps the pick's effort when nothing was stepped", () => {
    expect(pickOf({ effort: "high", at: 1 }, { row: SONNET, stepped: null, shown: "high", modelPart: true }, 9)).toEqual({ model: "sonnet", effort: "high", at: 9 });
    expect(pickOf(null, { row: SONNET, stepped: null, shown: "xhigh", modelPart: true }, 9)).toEqual({ model: "sonnet", at: 9 });
  });

  it("takes a stepped effort, fitted, and keeps the model for an effort-only choice", () => {
    expect(pickOf({ model: "haiku", at: 1 }, { row: HAIKU, stepped: "low", shown: "low", modelPart: false }, 9)).toEqual({ model: "haiku", effort: "low", at: 9 });
    expect(pickOf(null, { row: OPUS46, stepped: "xhigh", shown: "high", modelPart: true }, 9)).toEqual({ model: OPUS46.value, effort: "high", at: 9 });
  });
});

describe("saveOf", () => {
  it("writes the effort the row shows, stepped or not", () => {
    expect(saveOf({ row: SONNET, stepped: null, shown: "high", modelPart: true })).toEqual({ model: "sonnet", resolved: "claude-sonnet-5-5", effort: "high" });
    expect(saveOf({ row: SONNET, stepped: null, shown: "xhigh", modelPart: true })).toEqual({ model: "sonnet", resolved: "claude-sonnet-5-5", effort: "xhigh" });
    expect(saveOf({ row: OPUS, stepped: "high", shown: "high", modelPart: true })?.effort).toBe("high");
  });

  it("writes no effort when the row shows none or max", () => {
    expect(saveOf({ row: OPUS46, stepped: null, shown: null, modelPart: true })).toEqual({ model: OPUS46.value, resolved: OPUS46.value, effort: null });
    expect(saveOf({ row: OPUS, stepped: "max", shown: "max", modelPart: true })).toEqual({ model: "opus", resolved: "claude-opus-5-5", effort: null });
  });

  it("writes an effort-only choice without model, and nothing when it shows none or max", () => {
    expect(saveOf({ row: HAIKU, stepped: "low", shown: "low", modelPart: false })).toEqual({ model: null, resolved: "claude-haiku-5-5", effort: "low" });
    expect(saveOf({ row: HAIKU, stepped: null, shown: null, modelPart: false })).toBeNull();
    expect(saveOf({ row: HAIKU, stepped: "max", shown: "max", modelPart: false })).toBeNull();
  });

  it("writes a custom row's value, and leaves a file's own default alone", () => {
    const plan = menuRows(MODELS, { value: "opusplan", inUse: "claude-sonnet-5-5" })[5];
    expect(saveOf({ row: plan, stepped: "xhigh", shown: "xhigh", modelPart: true })).toEqual({ model: "opusplan", resolved: "claude-sonnet-5-5", effort: "xhigh" });
    const pin = menuRows(MODELS, { value: "claude-sonnet-4-5", inUse: "claude-sonnet-4-5" })[5];
    expect(saveOf({ row: pin, stepped: null, shown: "high", modelPart: true })?.model).toBe("claude-sonnet-4-5");
    const own = menuRows(MODELS, { value: "default", inUse: "default" })[5];
    expect(saveOf({ row: own, stepped: null, shown: null, modelPart: true })).toBeNull();
    expect(saveOf({ row: DEFAULT, stepped: null, shown: "medium", modelPart: true })?.model).toBe("default");
  });

  it("matches what the real-claude test saves for Enter on Haiku at this session's high", () => {
    const pick: Pick = { effort: "high", at: 1 };
    const a = applied({ model: "claude-haiku-5-5", effort: "high", configured: "haiku", efforts: { "claude-haiku-5-5": "low" } });
    const shownLevel = effortOn(HAIKU, effortShown(HAIKU, true, null, pick, a, null));
    expect(saveOf({ row: HAIKU, stepped: null, shown: shownLevel, modelPart: true })).toEqual({ model: "haiku", resolved: "claude-haiku-5-5", effort: "high" });
  });
});

describe("outcomeName and outcomeNotice", () => {
  it("names the row with a saved effort, a stepped one with none saved, and none at a max save", () => {
    expect(outcomeName({ row: SONNET, stepped: null, shown: "high", modelPart: true }, "default")).toBe("Sonnet 5.5 at high effort");
    expect(outcomeName({ row: SONNET, stepped: "low", shown: "low", modelPart: true }, "session")).toBe("Sonnet 5.5 at low effort");
    expect(outcomeName({ row: SONNET, stepped: null, shown: "high", modelPart: true }, "session")).toBe("Sonnet 5.5");
    expect(outcomeName({ row: OPUS, stepped: null, shown: "max", modelPart: true }, "default")).toBe("Opus 5.5");
    expect(outcomeName({ row: HAIKU, stepped: "low", shown: "low", modelPart: false }, "default")).toBe("Low effort");
    expect(outcomeName({ row: HAIKU, stepped: null, shown: null, modelPart: false }, "default")).toBe("the effort");
    expect(outcomeName({ row: OPUS, stepped: null, shown: "xhigh", modelPart: false }, "default")).toBe("xHigh effort");
  });

  const refused = ctrlErr("refused", "Model 'x' not found");
  const name = "Sonnet 5.5";

  it("is null when nothing failed", () => {
    expect(outcomeNotice({ name, effortOnly: false, switched: "ok", saved: "ok" })).toBeNull();
    expect(outcomeNotice({ name, effortOnly: false, switched: "ok", saved: "none" })).toBeNull();
    expect(outcomeNotice({ name, effortOnly: false, switched: "none", saved: "ok" })).toBeNull();
  });

  it("says each failing combination with its reasons, the switch's first", () => {
    expect(outcomeNotice({ name, effortOnly: false, switched: refused, saved: "none" })).toBe("Couldn't switch to Sonnet 5.5. Model 'x' not found.");
    expect(outcomeNotice({ name, effortOnly: false, switched: refused, saved: "ok" })).toBe("Saved Sonnet 5.5 as your default, but couldn't switch this session. Model 'x' not found.");
    expect(outcomeNotice({ name, effortOnly: false, switched: refused, saved: "readonly" })).toBe(
      "Couldn't switch to Sonnet 5.5 or save it as your default. Model 'x' not found. Your Claude settings file is read-only, so it was left as it is.",
    );
    expect(outcomeNotice({ name, effortOnly: false, switched: "ok", saved: "invalid" })).toBe(
      "Switched this session, but couldn't save Sonnet 5.5 as your default. Your Claude settings file couldn't be read as settings, so it was left as it is.",
    );
    expect(outcomeNotice({ name, effortOnly: false, switched: "none", saved: "io" })).toBe(
      "Sonnet 5.5 will answer this session's next message, but couldn't save it as your default. Your Claude settings file couldn't be written.",
    );
  });

  it("words an effort-only choice", () => {
    expect(outcomeNotice({ name: "the effort", effortOnly: true, switched: ctrlErr("exited", "Claude stopped before answering."), saved: "none" })).toBe(
      "Couldn't set the effort. Claude stopped before answering.",
    );
    expect(outcomeNotice({ name: "High effort", effortOnly: true, switched: ctrlErr("timeout", "Claude didn't answer in 10 seconds."), saved: "io" })).toBe(
      "Couldn't set the effort or save it as your default. Claude didn't answer in 10 seconds. Your Claude settings file couldn't be written.",
    );
    expect(outcomeNotice({ name: "High effort", effortOnly: true, switched: "ok", saved: "io" })).toBe(
      "Switched this session, but couldn't save High effort as your default. Your Claude settings file couldn't be written.",
    );
  });

  it("carries each control error's message as a sentence, never after a colon", () => {
    const kinds: ControlError[] = [
      ctrlErr("no_host", "Claude isn't running for this session."),
      ctrlErr("timeout", "Claude didn't answer in 10 seconds."),
      ctrlErr("exited", "Claude stopped before answering."),
      ctrlErr("failed", "Couldn't reach Claude: broken pipe."),
      ctrlErr("elsewhere", "This session is open in another window."),
      ctrlErr("refused", "nope."),
    ];
    for (const e of kinds) {
      const text = outcomeNotice({ name, effortOnly: false, switched: e, saved: "none" })!;
      expect(text).toBe(`Couldn't switch to Sonnet 5.5. ${e.message}`);
      expect(text.slice(0, text.indexOf(e.message))).not.toContain(":");
    }
  });
});

describe("modelCommand", () => {
  it("opens for /model and /effort sent bare", () => {
    expect(modelCommand("/model")).toEqual({ open: "model" });
    expect(modelCommand("  /effort \n")).toEqual({ open: "effort" });
    expect(modelCommand("/model sonnet")).toBeNull();
    expect(modelCommand("/effort low")).toBeNull();
    expect(modelCommand("/fast")).toBeNull();
    expect(modelCommand("/models")).toBeNull();
  });
});

describe("menuKey", () => {
  it("leaves keys alone mid-IME and for a bare modifier's own keydown", () => {
    expect(menuKey(key("1", { isComposing: true }), menu())).toBeNull();
    expect(menuKey(key("Enter", { keyCode: 229 }), menu())).toBeNull();
    for (const k of ["Shift", "Control", "Alt", "Meta"]) expect(menuKey(key(k), menu())).toBeNull();
  });

  it("closes, not handled, for any other key", () => {
    const close = { close: true, handled: false };
    expect(menuKey(key("a"), menu())).toEqual(close);
    expect(menuKey(key(" "), menu())).toEqual(close);
    expect(menuKey(key("Tab", { shiftKey: true }), menu())).toEqual(close);
    expect(menuKey(key("1", { metaKey: true }), menu())).toEqual(close);
    expect(menuKey(key("1", { ctrlKey: true }), menu())).toEqual(close);
    expect(menuKey(key("Backspace"), menu())).toEqual(close);
  });

  it("with no rows takes no key but ⌥P: a digit, Enter and an arrow close it, not handled, and a repeat does nothing", () => {
    const empty = menu({ rows: [], active: null, opened: null });
    const close = { close: true, handled: false };
    for (const k of [key("2"), key("Enter"), key("ArrowDown"), key("ArrowRight"), key("Tab")]) expect(menuKey(k, empty)).toEqual(close);
    expect(menuKey(key("p", { code: "KeyP", altKey: true }), empty)).toEqual({ close: true, handled: true });
    expect(menuKey(key("Enter", { repeat: true }), empty)).toEqual({ none: true });
  });

  it("picks the visible row a digit numbers, whichever row is highlighted", () => {
    expect(menuKey(key("4"), menu())).toEqual({ pick: 3, scope: "default" });
    expect(menuKey(key("4"), menu({ active: null, opened: null }))).toEqual({ pick: 3, scope: "default" });
    expect(menuKey(key("4"), menu({ sessionButton: true }))).toEqual({ pick: 3, scope: "session" });
  });

  it("does nothing, handled, for 0, a digit past the visible rows, and a repeat", () => {
    const none = { none: true };
    expect(menuKey(key("0"), menu())).toEqual(none);
    expect(menuKey(key("6"), menu())).toEqual(none);
    expect(menuKey(key("6"), menu({ more: true }))).toEqual({ pick: 5, scope: "default" });
    expect(menuKey(key("7"), menu({ more: true }))).toEqual(none);
    for (const k of [key("2"), key("Enter"), key("Enter", { ctrlKey: true }), key("Tab"), key("p", { code: "KeyP", altKey: true })]) {
      expect(menuKey({ ...k, repeat: true }, menu())).toEqual(none);
    }
    expect(menuKey(key("Tab", { shiftKey: true, repeat: true }), menu({ sessionButton: true }))).toEqual(none);
    expect(menuKey(key(" ", { repeat: true }), menu({ sessionButton: true }))).toEqual(none);
  });

  it("acts on the arrows' repeats", () => {
    expect(menuKey(key("ArrowDown", { repeat: true }), menu())).toEqual({ highlight: 2 });
    expect(menuKey(key("ArrowRight", { repeat: true }), menu())).toEqual({ step: 1 });
  });

  it("moves the highlight, wrapping over the rows and More models", () => {
    expect(menuKey(key("ArrowDown"), menu({ active: null }))).toEqual({ highlight: 0 });
    expect(menuKey(key("ArrowUp"), menu({ active: null }))).toEqual({ highlight: 5 });
    expect(menuKey(key("ArrowDown"), menu({ active: 5 }))).toEqual({ highlight: 0 });
    expect(menuKey(key("ArrowUp"), menu({ active: 0 }))).toEqual({ highlight: 5 });
    expect(menuKey(key("ArrowUp"), menu({ active: 0, more: true }))).toEqual({ highlight: 5 });
  });

  it("steps the effort, nothing with no row or on More models", () => {
    expect(menuKey(key("ArrowLeft"), menu())).toEqual({ step: -1 });
    expect(menuKey(key("ArrowLeft"), menu({ active: null }))).toEqual({ none: true });
    expect(menuKey(key("ArrowRight"), menu({ active: 5 }))).toEqual({ none: true });
  });

  it("picks on Enter and ⌃Enter, the session's scope with the button on, More models on its row", () => {
    expect(menuKey(key("Enter"), menu())).toEqual({ pick: 1, scope: "default" });
    expect(menuKey(key("Enter", { ctrlKey: true }), menu())).toEqual({ pick: 1, scope: "default" });
    expect(menuKey(key("Enter"), menu({ sessionButton: true }))).toEqual({ pick: 1, scope: "session" });
    expect(menuKey(key("Enter"), menu({ active: 5 }))).toEqual({ more: true });
    expect(menuKey(key("Enter"), menu({ active: null }))).toEqual({ none: true });
  });

  it("toggles the button on Tab, nothing on More models or with no row", () => {
    expect(menuKey(key("Tab"), menu())).toEqual({ sessionButton: true });
    expect(menuKey(key("Tab"), menu({ sessionButton: true }))).toEqual({ sessionButton: false });
    expect(menuKey(key("Tab"), menu({ active: 5 }))).toEqual({ none: true });
    expect(menuKey(key("Tab"), menu({ active: null }))).toEqual({ none: true });
  });

  it("takes Space and Shift+Tab while the button is focused", () => {
    expect(menuKey(key(" "), menu({ sessionButton: true }))).toEqual({ pick: 1, scope: "session" });
    expect(menuKey(key("Tab", { shiftKey: true }), menu({ sessionButton: true }))).toEqual({ sessionButton: false });
  });

  it("closes on ⌥P by code, handled", () => {
    expect(menuKey(key("π", { code: "KeyP", altKey: true }), menu())).toEqual({ close: true, handled: true });
    expect(menuKey(key("p", { code: "KeyP", altKey: true, metaKey: true }), menu())).toEqual({ close: true, handled: false });
  });

  it("keeps the button's focus off More models: Enter there opens it, Space there closes", () => {
    const ctx: ShownCtx = { pick: null, applied: applied(), defaults: null };
    const down = menuKey(key("ArrowDown"), menu({ active: 4, sessionButton: true }))!;
    expect(down).toEqual({ highlight: 5 });
    const onMore = reduceMenu(menu({ active: 4, sessionButton: true }), down, ctx);
    expect(onMore.sessionButton).toBe(false);
    expect(menuKey(key("Enter"), onMore)).toEqual({ more: true });
    expect(menuKey(key(" "), onMore)).toEqual({ close: true, handled: false });
    const kept = reduceMenu(menu({ active: 1, sessionButton: true }), { highlight: 2 }, ctx);
    expect(kept.sessionButton).toBe(true);
  });
});

describe("the menu's state", () => {
  const ctx: ShownCtx = { pick: null, applied: applied({ efforts: { "claude-sonnet-5-5": "xhigh" } }), defaults: null };

  it("counts five rows, the custom row, or all with More models open", () => {
    expect(visibleCount(MODELS, false)).toBe(5);
    expect(visibleCount(MODELS, true)).toBe(6);
    expect(visibleCount(menuRows(MODELS, { value: "opusplan", inUse: "claude-sonnet-5-5" }), false)).toBe(6);
    expect(visibleCount([DEFAULT, OPUS], false)).toBe(2);
  });

  it("opens on the current row, with the rest showing when it is among them", () => {
    expect(initialMenu("s", MODELS, 1, "model")).toEqual(menu());
    expect(initialMenu("s", MODELS, 5, "effort")).toMatchObject({ active: 5, opened: 5, more: true, part: "effort" });
    expect(initialMenu("s", MODELS, null, "model")).toMatchObject({ active: null, opened: null, more: false });
  });

  it("steps from the highlighted row's shown effort and holds it across rows", () => {
    const stepped = reduceMenu(menu({ active: 2 }), { step: -1 }, ctx);
    expect(stepped.stepped).toBe("high");
    const moved = reduceMenu(stepped, { highlight: 3 }, ctx);
    expect(effortShown(HAIKU, false, moved.stepped, null, ctx.applied, null)).toBe("high");
  });

  it("leaves the menu as it was at an end, on a row without effort, or with no row", () => {
    const atMax = menu({ active: 1, stepped: "max" });
    expect(reduceMenu(atMax, { step: 1 }, ctx)).toBe(atMax);
    const maxShown = menu({ active: 1 });
    expect(reduceMenu(maxShown, { step: 1 }, { ...ctx, applied: applied({ effort: "max" }) })).toBe(maxShown);
    const effortless = menu({ active: 5, more: true });
    expect(reduceMenu(effortless, { step: 1 }, ctx)).toBe(effortless);
    const none = menu({ active: null });
    expect(reduceMenu(none, { step: 1 }, ctx)).toBe(none);
  });

  it("steps to medium from a row showing its own default", () => {
    expect(reduceMenu(menu({ active: 4 }), { step: 1 }, ctx).stepped).toBe("medium");
  });

  it("opens More models and focuses the button", () => {
    expect(reduceMenu(menu(), { more: true }, ctx).more).toBe(true);
    expect(reduceMenu(menu(), { sessionButton: true }, ctx).sessionButton).toBe(true);
  });

  it("builds a choice with the picked row's shown effort, for a digit's row that is not highlighted too", () => {
    expect(choiceOf(menu({ active: 1 }), 2, ctx)).toEqual({ row: SONNET, stepped: null, shown: "xhigh", modelPart: true });
    expect(choiceOf(menu({ active: 1 }), 1, ctx)).toEqual({ row: OPUS, stepped: null, shown: "medium", modelPart: true });
    expect(choiceOf(menu({ active: 1, stepped: "xhigh" }), 4, ctx)).toEqual({ row: OPUS46, stepped: "xhigh", shown: "high", modelPart: true });
  });

  it("makes /effort's choice on the row it opened on effort-only, another row a model choice", () => {
    const m = menu({ part: "effort", active: 1, opened: 1, stepped: "high" });
    expect(choiceOf(m, 1, ctx).modelPart).toBe(false);
    expect(choiceOf(m, 2, ctx).modelPart).toBe(true);
  });
});

describe("GLYPH", () => {
  it("draws the TUI's levels", () => {
    expect(ALL.map((e) => GLYPH[e]).join("")).toBe("○◐●◉◈");
  });
});

// A type-level check that menuRows' rows carry the custom mark.
const _rows: MenuRow[] = menuRows(MODELS, null);
void _rows;
