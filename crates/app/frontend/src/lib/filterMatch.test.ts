import { describe, it, expect } from "vitest";
import {
  matches,
  matchProjectGroups,
  menuGroups,
  projectExists,
  projectGroups,
  type ProjectGroup,
} from "./filterMatch";
import type { SessionSummary } from "../types";

const groups: ProjectGroup[] = [
  { name: "mono", cwds: ["/Users/z/Dev/Emergent/mono", "/Users/z/work/mono"] },
  { name: "claude-manager", cwds: ["/Users/z/Dev/Personal/claude-manager"] },
  { name: "deployer", cwds: ["/Users/z/Dev/Emergent/mono/deployer"] },
];

describe("matches", () => {
  it("is case-insensitive and trims the query", () => {
    expect(matches("Emergent", "  emer ")).toBe(true);
    expect(matches("Emergent", "gent")).toBe(true);
    expect(matches("Emergent", "xyz")).toBe(false);
  });

  it("an empty query matches everything", () => {
    expect(matches("anything", "")).toBe(true);
    expect(matches("anything", "   ")).toBe(true);
  });
});

describe("matchProjectGroups", () => {
  it("returns every group for an empty query", () => {
    expect(matchProjectGroups(groups, "")).toHaveLength(3);
  });

  it("matches a plain word on the project name only, keeping all of its directories", () => {
    const out = matchProjectGroups(groups, "mono");
    // "deployer" lives under mono/ but its name doesn't match
    expect(out.map((g) => g.name)).toEqual(["mono"]);
    expect(out[0].cwds).toHaveLength(2);
  });

  it("does not match a plain word against directories", () => {
    expect(matchProjectGroups(groups, "Emergent")).toEqual([]);
    expect(matchProjectGroups(groups, "work")).toEqual([]);
  });

  it("treats a query with a slash as a path search, narrowing to matching cwds", () => {
    const out = matchProjectGroups(groups, "work/mono");
    expect(out).toHaveLength(1);
    expect(out[0].name).toBe("mono");
    expect(out[0].cwds).toEqual(["/Users/z/work/mono"]);
    expect(matchProjectGroups(groups, "Emergent/").map((g) => g.name)).toEqual(["mono", "deployer"]);
  });

  it("drops groups that match neither name nor directory", () => {
    expect(matchProjectGroups(groups, "zzz")).toEqual([]);
  });
});

describe("projectGroups", () => {
  const session = (label: string, cwd: string | null): SessionSummary =>
    ({ project_label: label, cwd }) as SessionSummary;

  it("groups by name, sorts, and de-duplicates directories", () => {
    const out = projectGroups([
      session("mono", "/b"),
      session("alpha", "/a"),
      session("mono", "/b"),
      session("mono", "/c"),
    ]);
    expect(out.map((g) => g.name)).toEqual(["alpha", "mono"]);
    expect(out[1].cwds).toEqual(["/b", "/c"]);
  });

  it("keeps a project whose sessions have no cwd", () => {
    const out = projectGroups([session("ghost", null)]);
    expect(out).toEqual([{ name: "ghost", cwds: [] }]);
  });
});

describe("projectExists", () => {
  it('"" (all projects) always resolves', () => {
    expect(projectExists("", [])).toBe(true);
  });

  it("resolves names and directories that are present", () => {
    expect(projectExists("name:mono", groups)).toBe(true);
    expect(projectExists("dir:/Users/z/work/mono", groups)).toBe(true);
  });

  it("rejects values whose project is gone, and malformed ones", () => {
    expect(projectExists("name:vanished", groups)).toBe(false);
    expect(projectExists("dir:/nowhere", groups)).toBe(false);
    expect(projectExists("garbage", groups)).toBe(false);
  });
});

describe("menuGroups", () => {
  const narrowed: ProjectGroup[] = [{ name: "deployer", cwds: ["/Users/z/Dev/Emergent/mono/deployer"] }];

  it("offers only the narrowed provider's projects when nothing outside them is picked", () => {
    expect(menuGroups(groups, narrowed, "")).toBe(narrowed);
    expect(menuGroups(groups, narrowed, "name:deployer")).toBe(narrowed);
  });

  it("keeps the picked project in the menu when the narrowed provider has no session there", () => {
    expect(menuGroups(groups, narrowed, "name:claude-manager").map((g) => g.name)).toEqual(["claude-manager", "deployer"]);
    expect(menuGroups(groups, narrowed, "dir:/Users/z/work/mono")).toEqual([
      narrowed[0],
      { name: "mono", cwds: ["/Users/z/work/mono"] },
    ]);
  });
});
