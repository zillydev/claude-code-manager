import { describe, it, expect } from "vitest";
import {
  agentChips,
  agentDescription,
  agentPrompt,
  asyncLaunchId,
  defineSubagentBody,
  isAgentTool,
  isSendMessageTool,
  proseTask,
  sendMessageBody,
  sendMessageTo,
  sendReceipt,
  summaryIsOwn,
} from "./agentCall";
import { taskResultText } from "./findMatches";
import { toolInputText, toolResultText } from "./toolKinds";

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

  it("an agent's or workflow's task report renders as markdown; a shell or MCP task's stays raw", () => {
    expect(proseTask('Agent "x" finished')).toBe(true);
    expect(proseTask('Dynamic workflow "y" completed')).toBe(true);
    expect(proseTask("MCP task k (db/q) completed.")).toBe(false);
    expect(taskResultText('Agent "x" finished', "**What I built**\n- a")).toBe("What I built\n\na\n");
    expect(taskResultText("MCP task k completed.", '{"rows":1}')).toBe('{"rows":1}');
  });
});

describe("Antigravity's subagent and message calls", () => {
  const STARTED = "Started subagent Researcher. Conversation ID: 3f2a9c1e-0b7d-4e55-9a10-2c4d6e8f0a12";
  const one = { TypeName: "research", Role: "Researcher", Prompt: "Survey the crates.", Description: "Research parsers" };

  it("reads an invoke_subagent like an Agent call: prompt, chips, and the conversation it started", () => {
    expect(isAgentTool("invoke_subagent")).toBe(true);
    expect(agentPrompt(one)).toBe("Survey the crates.");
    expect(asyncLaunchId(STARTED)).toBe("3f2a9c1e-0b7d-4e55-9a10-2c4d6e8f0a12");
    expect(agentChips({ ...one, Workspace: "branch" }, STARTED, "low")).toEqual(["research", "low", "branch", "background"]);
    expect(toolResultText({ text: STARTED, is_error: false }, "invoke_subagent")).toBe(
      "launched in background · agent 3f2a9c1e-0b7d-4e55-9a10-2c4d6e8f0a12",
    );
    expect(summaryIsOwn("invoke_subagent", one)).toBe(true);
  });

  it("gives each of several subagents started together its own section", () => {
    const many = { Subagents: [{ Role: "Researcher", Prompt: "Survey." }, { TypeName: "review", Prompt: "Review." }] };
    expect(agentPrompt(many)).toBe("**Researcher**\n\nSurvey.\n\n**review**\n\nReview.");
    expect(agentDescription(many)).toBe("Researcher");
  });

  it("reads a send_message by its PascalCase fields and its plain one-line receipt", () => {
    const input = { Recipient: "3f2a", Message: "Keep going." };
    expect(isSendMessageTool("send_message")).toBe(true);
    expect(sendMessageBody(input)).toBe("Keep going.");
    expect(sendMessageTo(input)).toBe("3f2a");
    expect(toolResultText({ text: "Message sent to 3f2a\n", is_error: false }, "send_message")).toBe("Message sent to 3f2a");
  });

  it("writes a define_subagent as its name, purpose, grants and system prompt", () => {
    const input = { name: "reviewer", description: "Reviews diffs", system_prompt: "You review code.", enable_write_tools: true };
    expect(defineSubagentBody(input)).toBe("Defines subagent `reviewer`\n\n*Reviews diffs*\n\n**Allowed** write tools\n\nYou review code.");
    expect(defineSubagentBody({})).toBeNull();
  });

  it("reads a finished workflow's report as prose", () => {
    expect(proseTask("Workflow review finished")).toBe(true);
    expect(proseTask("Background task #8 completed")).toBe(false);
  });
});
