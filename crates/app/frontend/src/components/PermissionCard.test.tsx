import { describe, it, expect } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import PermissionCard, { shownDescription, shownPath } from "./PermissionCard";
import type { ChatRequest } from "../lib/chat";
import { initialCard } from "../lib/requestCard";

type PermissionRequest = Extract<ChatRequest, { kind: "permission" }>;
const bash = (m: Partial<PermissionRequest> = {}): PermissionRequest => ({
  kind: "permission",
  requestId: "r",
  toolUseId: "t",
  toolName: "Bash",
  input: { command: "rm -rf /Volumes/x", description: "Remove the path" },
  reason: "Dangerous rm operation on mounted drive path: /Volumes/x",
  description: "Remove the path",
  ...m,
});
const draw = (r: PermissionRequest, boxText = "", cwd: string | null = null) =>
  renderToStaticMarkup(<PermissionCard request={r} state={initialCard(r, "", 0)} boxText={boxText} onStep={() => true} cwd={cwd} />);

describe("PermissionCard", () => {
  it("reads as the call it asks about: the tool, the reason, the command, Allow highlighted", () => {
    const html = draw(bash());
    expect(html).toContain("data-chat-permission");
    expect(html).toMatch(/Allow <span[^>]*>Bash<\/span>\?/);
    expect(html).toContain("Dangerous rm operation on mounted drive path");
    expect(html).toContain("-rf /Volumes/x");
    expect(html).not.toContain('"command"');
    expect(html).toMatch(/data-chat-option="allow"[^>]*data-active=""/);
    expect(html).toContain("Deny</span><span");
    expect(html).toContain("or type below to say what to do instead");
    expect(html).toContain("Enter to allow · ↓ then Enter to deny · Shift+Tab to the card for numbers · Esc to stop the reply");
    expect(html).toContain('title="Allow (Enter)"');
    expect(html).toContain('title="Deny (↓ then Enter)"');
    expect(html).not.toContain("⌥");
    expect(html).not.toContain("data-default-to-no");
    expect(html).not.toContain("Asked by a subagent");
  });

  it("starts on Deny when Claude marks it, and says a subagent asked", () => {
    const html = draw(bash({ defaultToNo: true, requiresUserInteraction: true, agentId: "a1", title: "Claude wants to use the folder" }));
    expect(html).toContain("data-default-to-no");
    expect(html).toMatch(/data-chat-option="deny"[^>]*data-active=""/);
    expect(html).toContain("Claude wants to use the folder");
    expect(html).not.toContain("Allow <span");
    expect(html).toContain("Asked by a subagent");
    expect(html).toContain('title="Allow (↑ then Enter)"');
    expect(html).toContain("Enter to deny · ↑ then Enter to allow · Esc to stop the reply");
    expect(html).toContain('title="Deny (Enter)"');
    expect(html).not.toContain("⌥");
  });

  it("says what the box's text does, and a number there leaves the highlight on Allow", () => {
    expect(draw(bash(), "use a temp dir")).toContain("Enter denies with your text");
    const two = draw(bash(), "2");
    expect(two).toContain("Enter denies with your text");
    expect(two).toMatch(/data-chat-option="allow"[^>]*data-active=""/);
    expect(two).not.toMatch(/data-chat-option="deny"[^>]*data-active=""/);
  });

  it("shows a file tool's path under the session's folder, and the description only when the body does not", () => {
    expect(shownPath({ file_path: "/p/proj/src/a.ts" }, "/p/proj")).toBe("src/a.ts");
    expect(shownPath({ file_path: "/elsewhere/a.ts" }, "/p/proj")).toBe("/elsewhere/a.ts");
    expect(shownPath({ command: "ls" }, "/p")).toBeNull();
    expect(shownDescription(bash(), null)).toBeNull();
    expect(shownDescription(bash({ description: "Something else" }), null)).toBe("Something else");
    const edit = bash({ toolName: "Edit", input: { file_path: "/p/notes.txt", old_string: "a", new_string: "b" }, description: "notes.txt" });
    expect(shownDescription(edit, "notes.txt")).toBeNull();
    const html = draw(edit, "", "/p");
    expect(html).toContain("notes.txt");
  });
});
