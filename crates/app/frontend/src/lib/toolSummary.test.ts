import { describe, it, expect } from "vitest";
import { toolSummary } from "./toolSummary";
import cases from "../../../../core/src/session/testdata/tool-summaries.json";

describe("toolSummary", () => {
  it("gives Rust's summary for every case in the shared table", () => {
    expect(cases.length).toBeGreaterThan(50);
    for (const c of cases) expect([c.name, toolSummary(c.name, c.input as Record<string, unknown>)]).toEqual([c.name, c.summary]);
  });
});
