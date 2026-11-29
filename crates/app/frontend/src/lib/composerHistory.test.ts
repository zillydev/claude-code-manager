import { describe, expect, it } from "vitest";
import { historyEntries, recallStep, sessionPrompts, type Box } from "./composerHistory";
import type { RenderedTurn } from "../types";

const box = (value: string, caret = value.length, end = caret): Box => ({ value, selectionStart: caret, selectionEnd: end });
const entries = ["one", "two\nlines", "three"];

describe("recall", () => {
  it("lists prompts oldest first, a repeat in a row once", () => {
    expect(historyEntries(["a", " a ", "", "b", "a"])).toEqual(["a", "b", "a"]);
  });

  it("walks the session's commands with its prompts, as the TUI's history does, and leaves out interrupt marks", () => {
    const user = (text: string) => ({ type: "user", text }) as RenderedTurn;
    const turns = [
      user("what does this repo do?"),
      { type: "command", timestamp: null, command: "/model sonnet", uuids: [] },
      { type: "interrupted", timestamp: null, uuids: ["i"] },
      { type: "command", timestamp: null, command: "/context", uuids: [] },
    ] as RenderedTurn[];
    expect(sessionPrompts(turns, ["/context", "and now?"])).toEqual(["what does this repo do?", "/model sonnet", "/context", "and now?"]);
  });

  it("places withdrawn texts among the transcript's prompts by when they left the queue, after what is pending", () => {
    const user = (text: string, timestamp: string | null) => ({ type: "user", text, timestamp }) as RenderedTurn;
    const turns = [user("first", "2026-11-26T10:00:00Z"), user("old", null), user("third", "2026-11-26T10:00:10Z")];
    const at = (iso: string) => Date.parse(iso);
    const withdrawn = [
      { text: "late", at: at("2026-11-26T10:00:20Z") },
      { text: "between", at: at("2026-11-26T10:00:05Z") },
    ];
    expect(sessionPrompts(turns, ["pending"], withdrawn)).toEqual(["first", "old", "between", "third", "pending", "late"]);
  });

  it("recalls the newest prompt from an empty box", () => {
    expect(recallStep("up", box(""), entries, null)).toEqual({ text: "three", recall: { index: 2, text: "three" } });
  });

  it("does nothing from an empty box with no history", () => {
    expect(recallStep("up", box(""), [], null)).toBeNull();
  });

  it("never replaces a draft the user typed", () => {
    expect(recallStep("up", box("my draft", 0), entries, null)).toBeNull();
    expect(recallStep("up", box("three!", 0), entries, { index: 2, text: "three" })).toBeNull();
  });

  it("keeps stepping while the recalled prompt is unedited", () => {
    const first = recallStep("up", box(""), entries, null)!;
    const second = recallStep("up", box(first.text), entries, first.recall)!;
    expect(second.text).toBe("two\nlines");
    expect(recallStep("down", box(second.text), entries, second.recall)!.text).toBe("three");
  });

  it("stops at the oldest prompt", () => {
    expect(recallStep("up", box("one", 0), entries, { index: 0, text: "one" })).toBeNull();
  });

  it("empties the box past the newest", () => {
    expect(recallStep("down", box("three"), entries, { index: 2, text: "three" })).toEqual({ text: "", recall: null });
  });

  it("moves within a multi-line prompt before stepping", () => {
    const r = { index: 1, text: "two\nlines" };
    expect(recallStep("up", box("two\nlines"), entries, r)).toBeNull();
    expect(recallStep("up", box("two\nlines", 2), entries, r)!.text).toBe("one");
    expect(recallStep("down", box("two\nlines", 2), entries, r)).toBeNull();
    expect(recallStep("down", box("two\nlines", 7), entries, r)!.text).toBe("three");
  });

  it("leaves a selection to the textarea", () => {
    expect(recallStep("up", box("three", 0, 3), entries, { index: 2, text: "three" })).toBeNull();
  });

  it("does nothing on ↓ without a recall", () => {
    expect(recallStep("down", box(""), entries, null)).toBeNull();
  });
});
