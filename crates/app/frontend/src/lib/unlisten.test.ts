import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { subscribe } from "./unlisten";

const tauri = vi.hoisted(() => ({ invoke: vi.fn(), transformCallback: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => tauri);
vi.mock("@tauri-apps/api/webviewWindow", () => ({ getCurrentWebviewWindow: () => ({ label: "win-1" }) }));

/** A page-and-backend pair: the page's callback table, and the backend's listeners that emit() reaches. */
function fakeTauri() {
  const calls: string[] = [];
  const callbacks = new Map<number, (e: unknown) => void>();
  const backend = new Map<number, number>();
  let nextId = 1;
  let release: () => void = () => {};
  const listening = new Promise<void>((r) => (release = r));
  tauri.transformCallback.mockImplementation((cb: (e: unknown) => void) => {
    const id = nextId++;
    callbacks.set(id, cb);
    return id;
  });
  tauri.invoke.mockImplementation(async (cmd: string, args: { handler?: number; eventId?: number }) => {
    calls.push(cmd);
    if (cmd === "plugin:event|listen") {
      await listening;
      const eventId = 100 + args.handler!;
      backend.set(eventId, args.handler!);
      return eventId;
    }
    if (cmd === "plugin:event|unlisten") backend.delete(args.eventId!);
  });
  vi.stubGlobal("window", {
    __TAURI_INTERNALS__: {
      unregisterCallback: (id: number) => {
        calls.push("unregisterCallback");
        callbacks.delete(id);
      },
    },
  });
  // Like Tauri's runCallback: an event for a dropped callback is the "Couldn't find callback id" warning.
  const missed: number[] = [];
  const emit = (payload: unknown) =>
    backend.forEach((handlerId) => (callbacks.get(handlerId) ?? (() => missed.push(handlerId)))({ payload }));
  return { calls, release, emit, missed, backend };
}

describe("subscribe", () => {
  beforeEach(() => {
    tauri.invoke.mockReset();
    tauri.transformCallback.mockReset();
  });
  afterEach(() => vi.unstubAllGlobals());

  it("stops the backend before dropping the page callback, so no event reaches a missing callback", async () => {
    const t = fakeTauri();
    t.release();
    const handler = vi.fn();
    const sub = subscribe("activity-updated", handler);
    await sub.ready;
    t.emit(1);
    sub.off();
    t.emit(2);
    await vi.waitFor(() => expect(t.calls).toContain("unregisterCallback"));
    t.emit(3);
    expect(t.calls).toEqual(["plugin:event|listen", "plugin:event|unlisten", "unregisterCallback"]);
    expect(handler).toHaveBeenCalledTimes(1);
    expect(t.missed).toEqual([]);
    expect(t.backend.size).toBe(0);
  });

  it("off() before listen has resolved still unlistens once it does", async () => {
    const t = fakeTauri();
    const sub = subscribe("sessions-changed", vi.fn());
    sub.off();
    sub.off();
    t.release();
    await vi.waitFor(() => expect(t.calls).toContain("unregisterCallback"));
    expect(t.calls).toEqual(["plugin:event|listen", "plugin:event|unlisten", "unregisterCallback"]);
    expect(t.backend.size).toBe(0);
  });

  it("targets this window for window scope and any listener otherwise", () => {
    fakeTauri();
    subscribe("session-updated", vi.fn(), "window");
    subscribe("sessions-changed", vi.fn());
    expect(tauri.invoke.mock.calls.map(([, a]) => a.target)).toEqual([{ kind: "WebviewWindow", label: "win-1" }, { kind: "Any" }]);
  });
});
