import { describe, it, expect } from "vitest";
import { dockInfo } from "./dock";
import type { SessionStats } from "../types";

const stats = (context_tokens: number): SessionStats => ({
  cwd: "/w",
  git_branch: null,
  duration_secs: null,
  models: [],
  tokens: { input: 0, output: 0, cache_read: 0, cache_creation: 0 },
  context_tokens,
});

describe("dockInfo", () => {
  it("knows no context before a reply's usage is read: none, not 0", () => {
    expect(dockInfo(null).contextTokens).toBeNull();
    expect(dockInfo(stats(0)).contextTokens).toBeNull();
    expect(dockInfo(stats(24_300)).contextTokens).toBe(24_300);
  });
});
