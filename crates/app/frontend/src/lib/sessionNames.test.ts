import { describe, it, expect } from "vitest";
import { sessionNames } from "./sessionNames";
import type { RenderedTurn } from "../types";

const call = (name: string, input: Record<string, unknown>, text: string, input_summary = "") => ({
  type: "tool_call",
  id: name,
  name,
  input_summary,
  input_full: input,
  result: { text, is_error: false },
});

describe("sessionNames", () => {
  it("names each background id and task number by the call that minted it", () => {
    const turns = [
      {
        type: "assistant",
        blocks: [
          call("Agent", { description: "Build state", prompt: "p" }, "Async agent launched successfully.\nagentId: a1b2c3 (internal)"),
          call("Agent", { description: "Foreground", prompt: "p" }, "done"),
          call("Bash", { command: "tail -F log\nsecond", run_in_background: true }, "Command running in background with ID: b41uikikk. Output is being written to: /tmp/x"),
          call("Bash", { command: "npm run dev", description: "Start dev server" }, "Command running in background with ID: bdev12345. Output …"),
          call("Bash", { command: "q", description: "Count all builds" }, "Command did not complete within its 120s timeout and was moved to the background (ID: b1rf0986p). Output …"),
          call("Bash", { command: "sleep 99", description: "Wait" }, "Command was manually backgrounded by user with ID: bman12345. Output …"),
          call("Workflow", { script: "…" }, "Workflow launched in background. Task ID: wtq4ko2go\nRun ID: wf_1", "review-changes · Review"),
          call("TaskCreate", { subject: "Explore context" }, "Task #1 created successfully: Explore context for TRD impl"),
        ],
      },
    ] as unknown as RenderedTurn[];
    const names = sessionNames(turns);
    expect([...names.background]).toEqual([
      ["a1b2c3", "Build state"],
      ["b41uikikk", "tail -F log"],
      ["bdev12345", "Start dev server"],
      ["b1rf0986p", "Count all builds"],
      ["bman12345", "Wait"],
      ["wtq4ko2go", "review-changes · Review"],
    ]);
    expect([...names.tasks]).toEqual([["1", "Explore context for TRD impl"]]);
  });
});

describe("sessionNames in an Antigravity session", () => {
  it("names a subagent's conversation by its description and a backgrounded command by its summary", () => {
    const turns = [
      {
        type: "assistant",
        blocks: [
          call(
            "invoke_subagent",
            { TypeName: "research", Role: "Researcher", Prompt: "p", Description: "Research parsers" },
            "Started subagent Researcher. Conversation ID: 3f2a9c1e-0b7d-4e55-9a10-2c4d6e8f0a12",
          ),
          call(
            "run_command",
            { CommandLine: "cargo build --release", toolSummary: "Build in the background" },
            "The command is still running in the background as task-8. Its output is saved to /b/steps/8/output.txt",
          ),
          call("run_command", { CommandLine: "ls" }, "a\nb"),
        ],
      },
    ] as unknown as RenderedTurn[];
    expect([...sessionNames(turns).background]).toEqual([
      ["3f2a9c1e-0b7d-4e55-9a10-2c4d6e8f0a12", "Research parsers"],
      ["task-8", "Build in the background"],
    ]);
  });
});
