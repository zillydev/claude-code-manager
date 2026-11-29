import { describe, it, expect } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import CommandOutput, { outputDraws } from "./CommandOutput";
import { DEFAULT_MODE } from "../lib/appearance";

const draw = (command: string, text: string) =>
  renderToStaticMarkup(<CommandOutput command={command} text={text} segId="3:-:command-output" mode={DEFAULT_MODE} modeSeq={0} />);

describe("CommandOutput", () => {
  it("draws Claude's markdown after a ⎿, in Claude's column, as a find segment", () => {
    const html = draw("/context", "## Context Usage\n\n| Category | Tokens |\n|---|---|\n| Messages | 9.0k |");
    expect(html).toContain("data-chat-output");
    expect(html).toContain("⎿");
    expect(html).toContain('data-seg-id="3:-:command-output"');
    expect(html).toContain("<table>");
    expect(html).toContain("chat-output-prose");
  });

  it("draws the TUI's coloured text as terminal text, not markup", () => {
    const html = draw("/context", " \x1b[1mContext usage\x1b[22m\n⛁ ⛁");
    expect(html).toContain("<pre");
    expect(html).toContain("Context usage");
    expect(html).not.toContain("\x1b");
  });

  it("draws nothing for /clear's empty output or /compact's Compacted, which the divider says", () => {
    expect(draw("/clear", "")).toBe("");
    expect(draw("/compact", "Compacted")).toBe("");
    expect(draw("/compact keep the tests", "Compacted")).toBe("");
    expect(outputDraws("/context", "Compacted")).toBe(true);
    expect(outputDraws("/model sonnet", "Set model to `Sonnet 5.5`")).toBe(true);
  });
});
