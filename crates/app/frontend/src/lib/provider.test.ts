import { describe, expect, it } from "vitest";
import { parseProvider, providerOf, resumeCommand, workingHeading } from "./provider";

describe("provider wording", () => {
  it("treats a session with no recorded provider as Claude Code's", () => {
    expect(providerOf({})).toBe("claude");
    expect(providerOf({ provider: "agy" })).toBe("agy");
  });

  it("resumes each session in its own CLI", () => {
    expect(resumeCommand("claude", "abc")).toBe("claude --resume abc");
    expect(resumeCommand("agy", "abc")).toBe("agy --conversation abc");
  });

  it("names whoever is working, both when the sessions are mixed", () => {
    expect(workingHeading([{ provider: "claude" }])).toBe("Claude is still working in 1 session");
    expect(workingHeading([{ provider: "agy" }, { provider: "agy" }])).toBe("Agy is still working in 2 sessions");
    expect(workingHeading([{ provider: "agy" }, { provider: "claude" }])).toBe(
      "Claude and Agy are still working in 2 sessions",
    );
  });

  it("reads a provider: value, and rejects one naming neither tool", () => {
    expect(parseProvider("Claude")).toBe("claude");
    expect(parseProvider("agy")).toBe("agy");
    expect(parseProvider("antigravity")).toBe("agy");
    expect(parseProvider("gemini")).toBeNull();
  });
});
