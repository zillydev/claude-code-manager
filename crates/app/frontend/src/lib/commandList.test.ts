import { describe, it, expect } from "vitest";
import { createCommandLists } from "./commandList";
import type { ChatInfo, CommandInfo, InfoReply } from "./control";

const cmd = (name: string, over: Partial<CommandInfo> = {}): CommandInfo => ({ name, description: "", argumentHint: "", aliases: [], builtin: true, ...over });
const info = (commands: CommandInfo[]): ChatInfo => ({
  version: "2.1.332",
  models: [],
  outputStyle: "default",
  outputStyles: [],
  plan: null,
  provider: null,
  fastMode: { state: "off", disabledReason: null },
  folder: { commands, agents: [] },
});

function setup(reply: Promise<InfoReply | null>) {
  let emit: (sessionId: string, i: ChatInfo) => void = () => {};
  let asks = 0;
  const lists = createCommandLists({
    info: () => {
      asks++;
      return reply;
    },
    onInfo: (l) => {
      emit = l;
      return () => {};
    },
  });
  return { lists, emit: (s: string, i: ChatInfo) => emit(s, i), asks: () => asks };
}

describe("command lists", () => {
  it("asks once per session for its folder's list, and reads another folder's as not its own", async () => {
    const reply = { info: info([cmd("context"), cmd("deploy", { builtin: false, description: "Deploy (project)" })]), live: false, at: 1, folderFrom: "/other" };
    const { lists, asks } = setup(Promise.resolve(reply));
    let heard = 0;
    lists.subscribe("s", () => heard++);
    lists.need("s", "/work");
    lists.need("s", "/work");
    await Promise.resolve();
    expect(asks()).toBe(1);
    expect(heard).toBe(1);
    expect(lists.get("s")).toMatchObject({ own: false, rows: [{ name: "context" }] });
  });

  it("waits for the folder before asking, and is null while nothing has reported", async () => {
    const { lists, asks } = setup(Promise.resolve(null));
    lists.need("s", null);
    expect(asks()).toBe(0);
    lists.need("s", "/work");
    await Promise.resolve();
    expect(lists.get("s")).toBeNull();
  });

  it("takes each chat-info event as the session's own live list, which a late cached answer does not replace", async () => {
    let answer: (r: InfoReply | null) => void = () => {};
    const { lists, emit } = setup(new Promise((r) => (answer = r)));
    lists.need("s", "/work");
    emit("s", info([cmd("context"), cmd("slash-cmd", { builtin: false })]));
    expect(lists.get("s")).toMatchObject({ own: true, rows: [{ name: "context" }, { name: "slash-cmd" }] });
    answer({ info: info([cmd("context")]), live: false, at: 1, folderFrom: null });
    await Promise.resolve();
    expect(lists.get("s")?.rows).toHaveLength(2);
    expect(lists.get("other")).toBeNull();
  });
});
