import { describe, it, expect } from "vitest";
import { mergeConfig } from "./useConfig";
import { DEFAULT_CONFIG } from "../lib/config";

describe("mergeConfig", () => {
  it("sets the default mode without touching the other sections", () => {
    const next = mergeConfig(DEFAULT_CONFIG, { appearance: { defaultMode: "truncated" } });
    expect(next.appearance).toEqual({ defaultMode: "truncated" });
    expect(next.ui).toEqual(DEFAULT_CONFIG.ui);
  });

  it("keeps the default mode when another section changes", () => {
    const base = { ...DEFAULT_CONFIG, appearance: { defaultMode: "inputs" } };
    expect(mergeConfig(base, { ui: { readingColumn: "wide" } }).appearance.defaultMode).toBe("inputs");
  });

  it("changes one agy flag and keeps its siblings", () => {
    const next = mergeConfig(DEFAULT_CONFIG, { sessions: { agy: { sandbox: true } } });
    expect(next.sessions.agy).toEqual({ ...DEFAULT_CONFIG.sessions.agy, sandbox: true });
    expect(next.sessions.evenMoreDangerouslySkipPermissions).toBe(false);
  });
});
