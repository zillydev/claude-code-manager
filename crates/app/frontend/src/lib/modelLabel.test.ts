import { describe, expect, it } from "vitest";
import { effortSummary, shortModel } from "./modelLabel";

describe("shortModel", () => {
  it("drops the claude- prefix and only a trailing date", () => {
    expect(shortModel("claude-haiku-4-5-20251001")).toBe("haiku-4-5");
    expect(shortModel("claude-opus-5-5")).toBe("opus-5-5");
    expect(shortModel("opusplan")).toBe("opusplan");
    expect(shortModel("claude-x-20251001-preview")).toBe("x-20251001-preview");
    expect(shortModel("claude-x-2025100")).toBe("x-2025100");
  });
});

describe("effortSummary", () => {
  it("names a single effort that covers every turn without a count", () => {
    expect(effortSummary({ model: "m", turn_count: 4, efforts: [{ effort: "medium", turn_count: 4 }] })).toBe("medium");
  });
  it("counts each effort when they are mixed or partial", () => {
    const m = { model: "m", turn_count: 5, efforts: [{ effort: "medium", turn_count: 3 }, { effort: "xhigh", turn_count: 1 }] };
    expect(effortSummary(m)).toBe("medium ×3 · xhigh ×1");
    expect(effortSummary({ model: "m", turn_count: 5, efforts: [{ effort: "high", turn_count: 2 }] })).toBe("high ×2");
  });
  it("is null when no line recorded an effort", () => {
    expect(effortSummary({ model: "m", turn_count: 5, efforts: [] })).toBeNull();
  });
});
