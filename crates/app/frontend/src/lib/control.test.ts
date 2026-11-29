import { describe, it, expect, vi } from "vitest";
import { createControl, isControlError, type ChatInfo, type ChatInfoEnvelope } from "./control";

function harness(reply: (cmd: string, args: Record<string, unknown>) => unknown) {
  const handlers = new Map<string, (e: { payload: ChatInfoEnvelope }) => void>();
  const subscribe = vi.fn((event: string, h: (e: { payload: ChatInfoEnvelope }) => void, _scope: "window") => {
    handlers.set(event, h);
    return { ready: Promise.resolve(), off: vi.fn() };
  });
  const invoke = vi.fn(async (cmd: string, args: Record<string, unknown> = {}) => reply(cmd, args) as never);
  return { control: createControl({ invoke, subscribe }), invoke, subscribe, handlers };
}

const info = { version: "2.1.332", models: [], outputStyle: "default", outputStyles: [], plan: null, provider: null,
  fastMode: { state: "off", disabledReason: null }, folder: { commands: [], agents: [] } } satisfies ChatInfo;

describe("control", () => {
  it("passes the request to chat_control as given and resolves with the answer", async () => {
    const { control, invoke } = harness(() => ({ model: "claude-sonnet-5-5" }));
    const answer = await control.ask("s1", { subtype: "set_model", model: "sonnet" });
    expect(answer.model).toBe("claude-sonnet-5-5");
    expect(invoke).toHaveBeenCalledWith("chat_control", { sessionId: "s1", request: { subtype: "set_model", model: "sonnet" } });
  });

  it("rejects with the ControlError the backend sent", async () => {
    const error = { kind: "refused", message: "Model 'x' not found", code: "not_found" };
    const { control } = harness(() => Promise.reject(error));
    const got = await control.ask("s1", { subtype: "set_model", model: "x" }).catch((e: unknown) => e);
    expect(isControlError(got)).toBe(true);
    expect(got).toEqual(error);
    for (const other of [new Error("boom"), "a string", null, { kind: "refused" }, { kind: "nope", message: "m", code: null }]) {
      expect(isControlError(other)).toBe(false);
    }
  });

  it("reads info for a session and its folder", async () => {
    const reply = { info, live: false, at: 5, folderFrom: "/other" };
    const { control, invoke } = harness(() => reply);
    expect(await control.info("s1", "/repo")).toEqual(reply);
    expect(invoke).toHaveBeenCalledWith("chat_info", { sessionId: "s1", cwd: "/repo" });
  });

  it("hears chat-info and nothing else, in this window", () => {
    const { control, subscribe, handlers } = harness(() => null);
    const heard = vi.fn();
    const off = control.onInfo(heard);
    expect(subscribe).toHaveBeenCalledTimes(1);
    expect(subscribe.mock.calls[0][0]).toBe("chat-info");
    expect(subscribe.mock.calls[0][2]).toBe("window");
    handlers.get("chat-info")?.({ payload: { sessionId: "s1", info } });
    expect(heard).toHaveBeenCalledWith("s1", info);
    off();
    expect(subscribe.mock.results[0].value.off).toHaveBeenCalled();
  });

  it("saves a default through chat_save_default and rejects with its kind", async () => {
    const { control, invoke } = harness(() => undefined);
    await control.saveDefault("sonnet", "claude-sonnet-5-5", "high");
    expect(invoke).toHaveBeenCalledWith("chat_save_default", { model: "sonnet", resolved: "claude-sonnet-5-5", effort: "high" });
    for (const [thrown, kind] of [["readonly", "readonly"], ["invalid", "invalid"], [new Error("ipc"), "io"], ["other", "io"]] as const) {
      const { control: c } = harness(() => Promise.reject(thrown));
      expect(await c.saveDefault(null, "claude-haiku-5-5", "low").catch((e: unknown) => e)).toBe(kind);
    }
  });
});
