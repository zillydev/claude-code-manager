import { describe, it, expect } from "vitest";
import { agentChips, agentNames, agentPrompt, asyncLaunchId, proseTask, sendMessageBody, sendReceipt } from "./agentCall";
import { taskResultText, toolInputText, toolResultText } from "./findMatches";
import type { RenderedTurn } from "../types";

const LAUNCHED =
  "Async agent launched successfully. (This tool result is internal metadata — never quote it.)\n" +
  "agentId: ad468b47ac7267773 (internal ID - do not mention to user.)\nThe agent is working in the background.";

describe("agentCall", () => {
  it("reads the agent id out of the async-launch notice, and nothing out of a report", () => {
    expect(asyncLaunchId(LAUNCHED)).toBe("ad468b47ac7267773");
    expect(asyncLaunchId("## Done\nagentId: nope")).toBeNull();
    expect(asyncLaunchId(null)).toBeNull();
  });

  it("chips name the type, model, effort and isolation, and mark a launch as background", () => {
    const input = { subagent_type: "general-purpose", model: "opus", isolation: "worktree", prompt: "p" };
    expect(agentChips(input, null)).toEqual(["general-purpose", "opus", "worktree"]);
    expect(agentChips(input, LAUNCHED)).toEqual(["general-purpose", "opus", "worktree", "background"]);
    expect(agentChips({ prompt: "p", run_in_background: true }, null)).toEqual(["background"]);
    expect(agentChips({ model: "opus", effort: "high", prompt: "p" }, null, "medium")).toEqual(["opus", "medium"]);
    expect(agentChips({ model: "opus", effort: "high", prompt: "p" }, null)).toEqual(["opus", "high"]);
  });

  it("an input without a prompt falls back to JSON", () => {
    expect(agentPrompt({ description: "x" })).toBeNull();
    expect(toolInputText("Agent", { description: "x" })).toBe('{\n  "description": "x"\n}');
  });

  it("find sees the rendered prose: markers dropped, escapes resolved, lines kept", () => {
    const prompt = 'You own **exactly** `a.rs` & "b".\n\n- one\n- two\n\nNext\nline <tag>';
    expect(toolInputText("Agent", { prompt })).toBe('You own exactly a.rs & "b".\n\none\ntwo\n\nNext\nline <tag>');
  });

  it("a launch reads as one line; a report as prose; an error stays raw", () => {
    expect(toolResultText({ text: LAUNCHED, is_error: false }, "Agent")).toBe(
      "launched in background · agent ad468b47ac7267773",
    );
    expect(toolResultText({ text: "## Done\n**ok**", is_error: false }, "Task")).toBe("Done\nok");
    expect(toolResultText({ text: "**boom**", is_error: true }, "Agent")).toBe("**boom**");
  });

  it("a message reads as its markdown body, older calls' truncated copy as a fallback", () => {
    expect(sendMessageBody({ to: "a1", message: "full", content: "ful…" })).toBe("full");
    expect(sendMessageBody({ to: "a1", content: "only" })).toBe("only");
    expect(toolInputText("SendMessage", { to: "a1", message: "Fix **this**:\n1. one" })).toBe("Fix this:\n\none\n");
  });

  it("a message's receipt reads as its one line; anything else stays as it was", () => {
    const receipt = JSON.stringify({ success: true, message: "Resuming agent a72d002", resumedAgentId: "a72d0021aebee3d72" });
    expect(sendReceipt(receipt)).toBe("Resuming agent a72d002");
    expect(toolResultText({ text: receipt, is_error: false }, "SendMessage")).toBe("Resuming agent a72d002");
    expect(sendReceipt("not json")).toBeNull();
    expect(toolResultText({ text: "No agent named x", is_error: true }, "SendMessage")).toBe("No agent named x");
  });

  it("names a background agent by the description of the call that launched it", () => {
    const turns = [
      {
        type: "assistant",
        blocks: [
          { type: "tool_call", id: "t1", name: "Agent", input_summary: "", input_full: { description: "Build state", prompt: "p" }, result: { text: LAUNCHED, is_error: false } },
          { type: "tool_call", id: "t2", name: "Agent", input_summary: "", input_full: { description: "Foreground", prompt: "p" }, result: { text: "done", is_error: false } },
        ],
      },
    ] as unknown as RenderedTurn[];
    expect([...agentNames(turns)]).toEqual([["ad468b47ac7267773", "Build state"]]);
  });

  it("an agent's or workflow's task report renders as markdown; a shell or MCP task's stays raw", () => {
    expect(proseTask('Agent "x" finished')).toBe(true);
    expect(proseTask('Dynamic workflow "y" completed')).toBe(true);
    expect(proseTask("MCP task k (db/q) completed.")).toBe(false);
    expect(taskResultText('Agent "x" finished', "**What I built**\n- a")).toBe("What I built\n\na\n");
    expect(taskResultText("MCP task k completed.", '{"rows":1}')).toBe('{"rows":1}');
  });
});
