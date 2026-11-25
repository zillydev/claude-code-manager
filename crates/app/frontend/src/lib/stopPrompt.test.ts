import { describe, it, expect } from "vitest";
import { deleteLabels, stopWording } from "./stopPrompt";

describe("stopWording", () => {
  it("names the act that stops the session", () => {
    expect(stopWording("close").action).toBe("Closing this window");
    expect(stopWording("quit").action).toBe("Quitting");
    expect(stopWording("terminal").action).toBe("Closing its terminal");
    expect(stopWording("takeover").action).toBe("Opening it here");
    expect(stopWording("delete").action).toBe("Deleting");
  });

  it("confirms with the act, not a generic close", () => {
    expect(stopWording("quit").confirm).toBe("Quit anyway");
    expect(stopWording("takeover").confirm).toBe("Open here anyway");
    expect(stopWording("close").confirm).toBe("Close anyway");
    expect(stopWording("terminal").confirm).toBe("Close anyway");
    expect(stopWording("delete").confirm).toBe("Delete anyway");
  });

  it("says what becomes of the session afterwards", () => {
    expect(stopWording("close").after).toBe("The session can be resumed, but the work in progress is lost.");
    expect(stopWording("delete").after).toBe("The session moves to the trash, and the work in progress is lost.");
  });

  it("says a deleted Antigravity CLI session is gone for good, whichever of the batch is working", () => {
    const claude = { provider: "claude" as const };
    const agy = { provider: "agy" as const };
    expect(stopWording("delete", [claude, {}]).after).toBe("The sessions move to the trash, and the work in progress is lost.");
    expect(stopWording("delete", [agy]).after).toBe("It is deleted permanently, and the work in progress is lost.");
    expect(stopWording("delete", [claude, agy]).after).toBe(
      "Claude Code sessions move to the trash, Antigravity CLI sessions are deleted permanently, and the work in progress is lost.",
    );
  });
});

describe("deleteLabels", () => {
  const claude = { provider: "claude" as const };
  const agy = { provider: "agy" as const };

  it("keeps a trash delete's labels and names a permanent one", () => {
    expect(deleteLabels([claude])).toEqual({ idle: "Delete", armed: "Confirm delete" });
    expect(deleteLabels([agy])).toMatchObject({ idle: "Delete", armed: "Confirm permanent delete" });
    expect(deleteLabels([agy]).title).toMatch(/cannot be undone/);
  });

  it("counts the permanent ones in a mixed selection", () => {
    expect(deleteLabels([claude, {}])).toEqual({ idle: "Delete 2 sessions", armed: "Confirm delete 2" });
    expect(deleteLabels([agy, agy])).toMatchObject({ idle: "Delete 2 permanently", armed: "Confirm permanent delete (2)" });
    expect(deleteLabels([claude, agy, agy])).toMatchObject({ idle: "Delete 3 (2 permanent)", armed: "Confirm delete 3 (2 permanent)" });
    expect(deleteLabels([claude, agy]).title).toMatch(/trash/);
  });
});
