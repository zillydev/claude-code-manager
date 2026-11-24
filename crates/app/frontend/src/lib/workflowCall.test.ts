import { describe, it, expect } from "vitest";
import { isWorkflowTool, workflowLaunchLine, workflowMarkdown } from "./workflowCall";
import { toolInputText, toolResultText } from "./findMatches";

const LAUNCHED = [
  "Workflow launched in background. Task ID: wtq4ko2go",
  "Summary: Answer a question about a long session",
  "Script file: /u/.claude/skills/session-read/session-digest.js",
  "(Edit this file with Write/Edit and re-invoke Workflow …)",
  "Run ID: wf_32b5841a-2b3",
  "To resume after editing the script, with the same args if this run had any: …",
  "You will be notified when it completes. Use /workflows to watch live progress.",
].join("\n");

describe("workflowCall", () => {
  it("reads the run id and summary out of the launch notice, and nothing out of an error", () => {
    expect(workflowLaunchLine(LAUNCHED)).toBe(
      "launched in background · run wf_32b5841a-2b3 · Answer a question about a long session",
    );
    expect(workflowLaunchLine("Invalid workflow script: Script parse error")).toBeNull();
    expect(toolResultText({ text: LAUNCHED, is_error: false }, "Workflow")).toBe(
      "launched in background · run wf_32b5841a-2b3 · Answer a question about a long session",
    );
    expect(toolResultText({ text: "hook error", is_error: true }, "Workflow")).toBe("hook error");
  });

  it("composes a script file, a resumed run and args as markdown", () => {
    expect(workflowMarkdown({ scriptPath: "/a/digest.js", resumeFromRunId: "wf_1", args: { n: 2 } })).toBe(
      'Script `/a/digest.js`\n\nResumes run `wf_1`\n\n```json\n{\n  "n": 2\n}\n```',
    );
    expect(workflowMarkdown({ name: "nightly" })).toBe("Saved workflow `nightly`");
    expect(workflowMarkdown({ args: {} })).toBeNull();
  });

  it("fences an inline script so a fence inside it can't close the block", () => {
    const script = "const s = `\n```\ninner\n```\n`";
    const md = workflowMarkdown({ script })!;
    expect(md).toBe("````js\n" + script + "\n````");
    expect(toolInputText("Workflow", { script })).toBe(script + "\n");
  });
});

describe("Antigravity's run_workflow", () => {
  it("is a workflow tool whose inline script reads as Python under its description", () => {
    expect(isWorkflowTool("run_workflow")).toBe(true);
    expect(isWorkflowTool("Workflow")).toBe(true);
    expect(workflowMarkdown({ Description: "Review the diff", Script: "r = agent('go')" })).toBe(
      "Review the diff\n\n```python\nr = agent('go')\n```",
    );
    expect(workflowMarkdown({ ScriptPath: "/w/flows/review.py" })).toBe("Script `/w/flows/review.py`");
  });
});
