import { describe, expect, it } from "vitest";

import { sessionRowMarks } from "./sessionRow";

describe("sessionRowMarks", () => {
  it("names the row's session, and marks the open one as current", () => {
    expect(sessionRowMarks("a", "a")).toEqual({ "data-session-id": "a", "aria-current": "true" });
  });

  it("leaves other rows unmarked", () => {
    expect(sessionRowMarks("a", "b")).toEqual({ "data-session-id": "a", "aria-current": undefined });
    expect(sessionRowMarks("a", null)["aria-current"]).toBeUndefined();
  });
});
