import { describe, it, expect } from "vitest";
import { fileLinkLabel } from "./fileLink";

describe("fileLinkLabel", () => {
  it("shows the path from the cwd with its lines", () => {
    expect(fileLinkLabel("file:///repo/skills/SKILL.md#L67-L88", "/repo")).toBe("skills/SKILL.md:67-88");
    expect(fileLinkLabel("file:///repo/src/lib.rs#L269", "/repo/")).toBe("src/lib.rs:269");
    expect(fileLinkLabel("file:///repo/src/lib.rs", "/repo")).toBe("src/lib.rs");
  });
  it("keeps a path outside the cwd whole, home shortened", () => {
    expect(fileLinkLabel("file:///repo2/a.rs", "/repo")).toBe("/repo2/a.rs");
    expect(fileLinkLabel("file:///Users/x/.agents/AGENTS.md", "/repo")).toBe("~/.agents/AGENTS.md");
    expect(fileLinkLabel("file:///repo/a.rs", null)).toBe("/repo/a.rs");
  });
  it("percent-decodes and ignores an anchor that is not a line", () => {
    expect(fileLinkLabel("file:///repo/my%20dir/a.md#intro", "/repo")).toBe("my dir/a.md");
  });
  it("is null for other URLs", () => {
    expect(fileLinkLabel("https://x.com", "/repo")).toBeNull();
    expect(fileLinkLabel(undefined, "/repo")).toBeNull();
  });
});
