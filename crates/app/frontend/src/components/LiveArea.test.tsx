import { describe, it, expect } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { LiveTurns } from "./LiveArea";
import type { StreamBlock } from "../lib/chat";

const block = (b: Partial<StreamBlock> & Pick<StreamBlock, "kind">): StreamBlock => ({
  messageId: "m",
  index: 0,
  text: "",
  done: false,
  at: 0,
  effort: null,
  ...b,
});

describe("LiveTurns", () => {
  it("draws the stream as the transcript's turns: the prompt, then the reply under one header", () => {
    const html = renderToStaticMarkup(
      <LiveTurns
        live={{
          prompts: [{ uuid: "p", text: "hello", state: "started", takenAt: 0 }],
          blocks: [
            block({ kind: "thinking", index: 0 }),
            block({ kind: "text", index: 1, text: "**bold** reply" }),
            block({ kind: "tool_use", index: 2, toolName: "Bash", toolId: "t", inputJson: '{"command": "ls -la\\npwd' }),
          ],
        }}
      />,
    );
    expect(html.match(/data-turn-head/g)).toHaveLength(2);
    expect(html.match(/data-chat-block="(text|tool)"/g)).toEqual(['data-chat-block="text"', 'data-chat-block="tool"']);
    expect(html).toContain("<strong>bold</strong>");
    expect(html).toContain("ls -la pwd");
    expect(html).toContain("2 lines…");
    expect(html).not.toContain("{&quot;command");
  });

  it("draws no header over a reply that has nothing to draw yet", () => {
    const html = renderToStaticMarkup(
      <LiveTurns live={{ prompts: [{ uuid: "p", text: "hi", state: "started", takenAt: 0 }], blocks: [block({ kind: "thinking" })] }} />,
    );
    expect(html.match(/data-turn-head/g)).toHaveLength(1);
  });

  it("draws a question as nothing only while the dock's card waits on it", () => {
    const live = {
      prompts: [{ uuid: "p", text: "ask", state: "started" as const, takenAt: 0 }],
      blocks: [block({ kind: "tool_use", toolName: "AskUserQuestion", toolId: "q", inputJson: '{"questions": []}', done: true, at: 1 })],
    };
    const asked = renderToStaticMarkup(<LiveTurns live={live} waiting={new Set(["q"])} />);
    expect(asked).not.toContain("AskUserQuestion");
    expect(asked.match(/data-turn-head/g)).toHaveLength(1);
    const left = renderToStaticMarkup(<LiveTurns live={live} />);
    expect(left).toContain("AskUserQuestion");
    expect(left.match(/data-turn-head/g)).toHaveLength(2);
  });
});
