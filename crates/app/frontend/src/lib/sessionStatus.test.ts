import { describe, it, expect } from "vitest";
import { showsUnread } from "./sessionStatus";

describe("showsUnread", () => {
  it("stays quiet on the session you are looking at", () => {
    expect(showsUnread("unread", true, true)).toBe(false);
  });
  it("still nags when its window is behind another or on another Space", () => {
    expect(showsUnread("unread", true, false)).toBe(true);
  });
  it("leaves other sessions alone either way", () => {
    expect(showsUnread("unread", false, true)).toBe(true);
    expect(showsUnread("running", false, false)).toBe(false);
  });
});
