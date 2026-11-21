import { describe, it, expect } from "vitest";
import { parsePartialJson, taskReportMarkdown } from "./taskReport";
import { taskResultText } from "./findMatches";

const CUT = "\n... (truncated 118018 chars, full result in /tmp/tasks/wsj6l0ewo.output)";

describe("taskReport", () => {
  it("reads JSON cut off mid-string or mid-object as far as it got", () => {
    expect(parsePartialJson('{"answer":"one\\ntwo","more":"thr')).toEqual({ answer: "one\ntwo", more: "thr" });
    expect(parsePartialJson('[{"a":1},{"b":tr')).toEqual([{ a: 1 }, {}]);
    expect(parsePartialJson('"caf\\u00e9')).toBe("café");
    expect(() => parsePartialJson("{oops}")).toThrow();
  });

  it("a workflow's single answer reads as the markdown it holds, with a note where it was cut", () => {
    const result = '{"answer":"You reported **14 bugs**.\\n\\n## Chunk 1\\n- fixed' + CUT;
    expect(taskReportMarkdown(result)).toBe(
      "You reported **14 bugs**.\n\n## Chunk 1\n- fixed\n\n*… 118018 more characters in `/tmp/tasks/wsj6l0ewo.output`*",
    );
  });

  it("labels each field of a richer return value by its path", () => {
    const result = JSON.stringify({ build: { summary: "Built.", ok: true }, notes: ["a", "b"], runs: [{ pr: "#1" }] });
    expect(taskReportMarkdown(result)).toBe(
      "**build › summary**\n\nBuilt.\n\n**build › ok**: true\n\n**notes**\n- a\n- b\n\n**runs 1 › pr**\n\n#1",
    );
  });

  it("an agent's prose report stays as written, and find sees the rendered text", () => {
    expect(taskReportMarkdown("## Done\n**ok**")).toBe("## Done\n**ok**");
    expect(taskReportMarkdown("{not json")).toBe("{not json");
    expect(taskResultText('Dynamic workflow "x" completed', '{"answer":"**hi**"}')).toBe("hi");
  });
});
