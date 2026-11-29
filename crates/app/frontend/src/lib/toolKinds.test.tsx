// @vitest-environment jsdom
import { describe, it, expect } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import ToolCall, { INPUT_BODIES, RESULT_BODIES } from "../components/ToolCall";
import {
  INPUT_KINDS,
  RESULT_KINDS,
  inputView,
  resultView,
  toolFieldTexts,
  type InputViews,
  type ResultViews,
  type ToolBlock,
} from "./toolKinds";
import { MODEL_FIELDS, modelMatches, parseSegId } from "./findMatches";
import { compileMatcher } from "./findMatcher";
import { makeSegId } from "./segments";
import { DEFAULT_MODE } from "./appearance";
import type { RenderedTurn } from "../types";

const call = (name: string, input: Record<string, unknown>, result: ToolBlock["result"], summary = "summary"): ToolBlock => ({
  type: "tool_call",
  id: name,
  name,
  input_summary: summary,
  input_full: input,
  result,
});
const ok = (text: string): ToolBlock["result"] => ({ text, is_error: false });

// One fixture per registry entry; a kind added to the registry without one fails to typecheck.
const INPUTS: Record<keyof InputViews, ToolBlock> = {
  prose: call("Agent", { description: "Build headerword", prompt: "Read **proseword** first:\n- `a.rs`" }, null, "Build headerword"),
  diff: call("Edit", { file_path: "/r/a.ts", old_string: "const a = 1;", new_string: "const diffword = 2;" }, null),
  bash: call("Bash", { command: "echo bashword\nls", description: "say it" }, null),
  ask: call("AskUserQuestion", { questions: [{ question: "Pick askword?", header: "Q", options: [{ label: "Yes", description: "go" }] }] }, null),
  json: call("Grep", { pattern: "jsonword" }, null),
};

const RESULTS: Record<keyof ResultViews, ToolBlock> = {
  line: call("Agent", { prompt: "go" }, ok("Async agent launched successfully.\nagentId: lineword (internal)\nThe agent is working.")),
  prose: call("Agent", { prompt: "check" }, ok("## Found\nAll **reportword**.")),
  terminal: call("Bash", { command: "npm test" }, {
    text: "\u001b[32mterminalword\u001b[0m passed",
    is_error: false,
    file_changes: {
      files: [{ path: "/r/f.txt", created: false, hunks: [{ old_start: 1, old_lines: 1, new_start: 3, new_lines: 1, lines: ["-a", "+changesword"] }] }],
      more: 0,
    },
  }),
};

const FIXTURES: [string, ToolBlock][] = [
  ...Object.entries(INPUTS).map(([k, b]): [string, ToolBlock] => [`input ${k}`, b]),
  ...Object.entries(RESULTS).map(([k, b]): [string, ToolBlock] => [`result ${k}`, b]),
];

// Shapes whose drawn text is easy to get wrong: entities, markdown tables and code, escapes, rewritten records.
const TRICKY: [string, ToolBlock][] = [
  ["mcp json", call("mcp__db__q", { sql: "select '<1>'" }, ok('{"rows":[{"n":"<a&b>"}]}'))],
  ["agent report", call("Agent", { prompt: "Check `x` <b>." }, ok("| a | b |\n|---|---|\n| 1 | 2 |\n\n```ts\nconst x = 1;\n```"))],
  ["task output", call("TaskOutput", { task_id: "b2" }, ok("<retrieval_status>success</retrieval_status>\n<task_id>b2</task_id>\n<task_type>local_bash</task_type>\n<status>completed</status>\n<exit_code>0</exit_code>\n<output>\nline one\n</output>"))],
  ["shell daemon", call("run_command", { CommandLine: "cat <<EOF\nx & y\nEOF", Cwd: "/r", IsDaemon: true }, ok("\u001b[1mbold\u001b[0m <tag> &amp;"))],
  ["multi-select", call("ask_question", { questions: [{ question: "Q?", is_multi_select: true, options: ["a, b", "c"] }] }, ok('User answered: "Q?"="a, b, c"'))],
  ["error", call("Bash", { command: "false", timeout: 300000 }, { text: "boom <x>", is_error: true })],
];

const inputArgs = (b: ToolBlock) => [b.name, b.input_full, b.result?.text ?? null] as const;

/** Every kind but the last, which reads any call. */
const formatted = <T extends object>(kinds: T) => (Object.keys(kinds) as (keyof T)[]).slice(0, -1);

describe("tool kind registry", () => {
  it("recognises each input kind for its own fixture and no other", () => {
    for (const [kind, block] of Object.entries(INPUTS) as [keyof InputViews, ToolBlock][]) {
      expect(inputView(...inputArgs(block)).kind, kind).toBe(kind);
      for (const other of formatted(INPUT_KINDS)) {
        if (other !== kind) expect(INPUT_KINDS[other].read(...inputArgs(block)), `${other} on ${kind}`).toBeNull();
      }
    }
  });

  it("recognises each result kind for its own fixture and no other", () => {
    for (const [kind, block] of Object.entries(RESULTS) as [keyof ResultViews, ToolBlock][]) {
      expect(resultView(block.name, block.result!).kind, kind).toBe(kind);
      for (const other of formatted(RESULT_KINDS)) {
        if (other !== kind) expect(RESULT_KINDS[other].read(block.name, block.result!), `${other} on ${kind}`).toBeNull();
      }
    }
  });

  it("an empty formatted read falls through to the raw body", () => {
    expect(resultView("Agent", { text: "", is_error: false }).kind).toBe("terminal");
    expect(resultView("SendMessage", { text: '{"message":""}', is_error: false }).kind).toBe("terminal");
    expect(resultView("TaskStop", { text: '{"message":""}', is_error: false }).kind).toBe("terminal");
    expect(resultView("Bash", { text: "", is_error: false })).toEqual({ kind: "terminal", value: "" });
  });

  it("ToolCall draws exactly the registry's kinds", () => {
    expect(Object.keys(INPUT_BODIES)).toEqual(Object.keys(INPUT_KINDS));
    expect(Object.keys(RESULT_BODIES)).toEqual(Object.keys(RESULT_KINDS));
  });

  it("find matches a word of every field's text at that field's segment", () => {
    const find = (q: string) => {
      const m = compileMatcher(q, { caseSensitive: false, wholeWord: false, regex: false });
      if (!m.ok) throw new Error(q);
      return m.find;
    };
    for (const [label, block] of FIXTURES) {
      const turns: RenderedTurn[] = [
        {
          type: "assistant", timestamp: null, model: null, effort: null, uuid: "a",
          edit_index: 0, fork_index: 0, edit_uuid: "a", fork_uuid: "a", uuids: ["a"], editable: true,
          blocks: [{ type: "text", text: "lead" }, block],
        },
      ];
      for (const [field, text] of toolFieldTexts(block)) {
        const word = text.match(/[a-z]+word/)?.[0] ?? text.match(/[A-Za-z]{4,}/)?.[0] ?? text;
        const hits = modelMatches(turns, find(word)).filter((m) => m.segId === makeSegId(0, 1, field));
        expect(hits.length, `${label} ${field} "${word}"`).toBeGreaterThan(0);
        for (const m of hits) expect(text.slice(m.start, m.end).toLowerCase()).toBe(word.toLowerCase());
      }
    }
  });

  it("each field's text is what the opened card draws in that segment, and no segment is drawn without it", () => {
    for (const [label, block] of [...FIXTURES, ...TRICKY]) {
      const host = document.createElement("div");
      host.innerHTML = renderToStaticMarkup(
        <ToolCall block={block} turnIndex={0} blockIndex={1} mode={DEFAULT_MODE} modeSeq={0} forceExpand />,
      );
      const fields = new Map(toolFieldTexts(block));
      for (const [field, text] of fields) {
        const el = host.querySelector(`[data-seg-id="${makeSegId(0, 1, field)}"]`);
        expect(el?.textContent, `${label} ${field}`).toBe(text);
      }
      const drawn = [...host.querySelectorAll<HTMLElement>("[data-seg-id]")]
        .map((el) => parseSegId(el.dataset.segId!).field)
        .filter((f) => MODEL_FIELDS.has(f));
      expect(drawn.sort(), label).toEqual([...fields.keys()].sort());
    }
  });

  it("the fixtures reach the parts each registry entry reads", () => {
    const text = (b: ToolBlock, f: string) => new Map<string, string>(toolFieldTexts(b)).get(f);
    expect(text(INPUTS.prose, "tool-summary")).toBe("Build headerword");
    expect(text(INPUTS.prose, "tool-input")).toContain("proseword");
    expect(text(INPUTS.diff, "tool-input")).toContain("+ const diffword = 2;");
    expect(text(INPUTS.bash, "tool-input")).toBe("# say it\necho bashword\nls");
    expect(text(INPUTS.ask, "tool-input")).toContain("Q · Pick askword?");
    expect(text(INPUTS.json, "tool-input")).toContain('"pattern": "jsonword"');
    expect(text(RESULTS.line, "tool-result")).toBe("launched in background · agent lineword");
    expect(text(RESULTS.prose, "tool-result")).toContain("reportword");
    expect(text(RESULTS.terminal, "tool-result")).toBe("terminalword passed");
    expect(text(RESULTS.terminal, "tool-changes")).toContain("+ changesword");
  });
});
