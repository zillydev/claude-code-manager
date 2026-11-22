import { describe, it, expect } from "vitest";
import { proseInput } from "./toolBodies";
import { toolInputText } from "./findMatches";
import { summaryIsOwn } from "./agentCall";

// Shown as a chip in the row rather than in the body, or protocol noise no one searches for.
const NOT_IN_BODY: Record<string, string[]> = {
  Agent: ["subagent_type", "model", "effort", "isolation"],
  SendMessage: ["to", "recipient", "recipient_kind", "type", "content"],
};

const SAMPLES: [string, Record<string, unknown>][] = [
  ["Agent", { description: "Build state", subagent_type: "general-purpose", model: "opus", prompt: "You own the reducer" }],
  ["SendMessage", { to: "a1", summary: "State fixes", message: "Follow up on the reducer", type: "message", recipient: "a1", recipient_kind: "agent", content: "Follow…" }],
  ["Workflow", { scriptPath: "/a/session-digest.js", resumeFromRunId: "wf_1", args: { plan: { note: "chunk one" } } }],
  ["Workflow", { script: "export const meta = { name: 'review' }\nawait agent('find bugs')" }],
  ["Skill", { skill: "kb", args: "how are prompts deployed" }],
  ["Skill", { skill: "superpowers:brainstorming" }],
  ["TaskCreate", { subject: "Port pkg/semrush to deployer", description: "Lift the client", activeForm: "Porting pkg/semrush" }],
  ["TaskUpdate", { taskId: "3", status: "in_progress", addBlockedBy: ["1", "2"], description: "Waiting on fixtures" }],
  ["TaskGet", { taskId: "3" }],
  ["TaskStop", { task_id: "b28f2owu2" }],
  ["TaskOutput", { task_id: "b28f2owu2", block: true, timeout: 30000 }],
];

function leaves(v: unknown, out: string[] = []): string[] {
  if (typeof v === "string") out.push(v);
  else if (Array.isArray(v)) v.forEach((x) => leaves(x, out));
  else if (v && typeof v === "object") Object.values(v).forEach((x) => leaves(x, out));
  return out;
}

describe("toolBodies", () => {
  it("a body may reformat a call's input but never drop it from what find searches", () => {
    for (const [name, input] of SAMPLES) {
      expect(proseInput(name, input), name).not.toBeNull();
      const skip = new Set(NOT_IN_BODY[name] ?? []);
      const kept = Object.fromEntries(Object.entries(input).filter(([k]) => !skip.has(k)));
      const header = summaryIsOwn(name, input) ? String(input.description ?? input.summary ?? "") : "";
      const searched = `${header}\n${toolInputText(name, input)}`;
      for (const leaf of leaves(kept)) expect(searched, `${name}: ${leaf}`).toContain(leaf);
    }
  });
});
