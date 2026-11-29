import { describe, it, expect } from "vitest";
import type { CommandInfo, InfoReply } from "./control";
import { TERMINAL_ONLY, firstHighlight, firstWord, ghost, list, listed, menuQuery, menuRows, rank, verdict, withCommand, type CommandList, type CommandRow } from "./slash";
import slashCommands from "../../../src/chat/testdata/slash-commands.jsonl?raw";
import slashTerminalOnly from "../../../src/chat/testdata/slash-terminal-only.jsonl?raw";
import localCommands from "../../../src/chat/testdata/local-commands.jsonl?raw";

type Line = Record<string, unknown>;

function stdout(recording: string): Line[] {
  return recording
    .split("\n")
    .filter((l) => l.trim() !== "")
    .map((l) => JSON.parse(l) as { stdout?: string })
    .filter((l) => typeof l.stdout === "string")
    .map((l) => JSON.parse(l.stdout as string) as Line);
}

/** The initialize answer's commands as `chat_info` gives them, its defaults filled in (`info.rs`'s `CommandInfo`). */
function recordedCommands(recording: string): CommandInfo[] {
  for (const v of stdout(recording)) {
    const answer = (v.response as { response?: { commands?: Partial<CommandInfo>[] } } | undefined)?.response;
    if (v.type === "control_response" && answer?.commands) {
      return answer.commands.map((c) => ({ name: "", description: "", argumentHint: "", aliases: [], builtin: false, ...c }));
    }
  }
  throw new Error("no initialize answer");
}

/** The names Claude answered `unavailable_headless` for, read from its own words "/x isn't available in this environment." */
function unavailableHeadless(recording: string): string[] {
  return stdout(recording)
    .filter((v) => (v.local_command_outcome as { kind?: string } | undefined)?.kind === "unavailable_headless")
    .map((v) => {
      const text = ((v.message as { content: { text: string }[] }).content[0]).text;
      const name = /^\/(\S+) isn't available in this environment\.$/.exec(text)?.[1];
      if (!name) throw new Error(`unexpected words: ${text}`);
      return name;
    });
}

const reply = (commands: CommandInfo[], folderFrom: string | null = null): InfoReply => ({
  info: {
    version: "2.1.332",
    models: [],
    outputStyle: "default",
    outputStyles: [],
    plan: null,
    provider: null,
    fastMode: { state: "off", disabledReason: null },
    folder: { commands, agents: [] },
  },
  live: false,
  at: 0,
  folderFrom,
});

const recorded = recordedCommands(slashCommands);
const own = list(reply(recorded)) as CommandList;
const other = list(reply(recorded, "/elsewhere")) as CommandList;

const row = (name: string, over: Partial<CommandRow> = {}): CommandRow => ({
  name,
  description: "",
  argumentHint: "",
  aliases: [],
  builtin: true,
  source: null,
  ...over,
});
const ownOf = (...rows: CommandRow[]): CommandList => ({ rows, own: true });

describe("list", () => {
  it("is null while nothing has reported", () => {
    expect(list(null)).toBeNull();
  });

  it("keeps the folder's own list whole, Claude's suffixes stripped into the source", () => {
    expect(recorded).toHaveLength(72);
    expect(own.own).toBe(true);
    expect(own.rows).toHaveLength(72);
    const by = (name: string) => own.rows.find((r) => r.name === name);
    expect(by("slash-cmd")).toEqual({
      name: "slash-cmd",
      description: "A project command for the slash recording",
      argumentHint: "<word>",
      aliases: [],
      builtin: false,
      source: "project",
    });
    expect(by("slash-skill")?.source).toBe("project");
    const chrome = by("chrome-browser");
    expect(chrome?.source).toBe("synced");
    expect(chrome?.aliases).toEqual(["anthropic-skills:chrome-browser"]);
    expect(chrome?.description.endsWith("(claude.ai sync)")).toBe(false);
    expect(by("code-review")).toMatchObject({ source: null, builtin: true, aliases: ["review"] });
    expect(own.rows.filter((r) => r.source === "synced").length).toBeGreaterThanOrEqual(10);
    expect(own.rows.some((r) => / \((project|claude\.ai sync)\)$/.test(r.description))).toBe(false);
  });

  it("keeps only another folder's built-in and synced rows", () => {
    expect(other.own).toBe(false);
    expect(other.rows.length).toBeGreaterThan(0);
    expect(other.rows.every((r) => r.builtin || r.source === "synced")).toBe(true);
    const names = other.rows.map((r) => r.name);
    expect(names).toContain("context");
    expect(names).toContain("chrome-browser");
    expect(names).not.toContain("slash-cmd");
    expect(names).not.toContain("slash-skill");
    expect(other.rows.length).toBeLessThan(own.rows.length);
  });
});

describe("menuRows", () => {
  it("leaves out Claude's internal names and every name the verdict refuses", () => {
    const names = menuRows(own).map((r) => r.name);
    for (const gone of ["__remote-workflow", "clear", "mcp"]) expect(names).not.toContain(gone);
    for (const kept of ["compact", "context", "config", "doctor", "model", "effort", "slash-cmd", "chrome-browser", "code-review"]) {
      expect(names).toContain(kept);
    }
    for (const r of menuRows(own)) expect(verdict(`/${r.name}`, own)).toEqual({ kind: "send" });
  });
});

describe("firstWord", () => {
  it("is the command a text starts with", () => {
    expect(firstWord("/context")).toBe("/context");
    expect(firstWord("/model opus")).toBe("/model");
    expect(firstWord("/slash-cmd\nmore lines")).toBe("/slash-cmd");
    expect(firstWord("/anthropic-skills:docs x")).toBe("/anthropic-skills:docs");
  });

  it("is null for a path, a bare slash, or a text not starting with one", () => {
    for (const t of ["/usr/bin is that a folder?", "/a/b", "/", "/ x", "hello /context", " /context", ""]) {
      expect(firstWord(t)).toBeNull();
    }
  });
});

describe("menuQuery", () => {
  it("is the first word after its slash while the caret is in it", () => {
    expect(menuQuery("/", 1)).toBe("");
    expect(menuQuery("/co", 3)).toBe("co");
    expect(menuQuery("/co", 1)).toBe("co");
    expect(menuQuery("/slash-cdm hello", 10)).toBe("slash-cdm");
    expect(menuQuery("/slash-cdm hello", 5)).toBe("slash-cdm");
    expect(menuQuery("/a\nb", 2)).toBe("a");
  });

  it("is null with the caret outside the first word, or no command there", () => {
    expect(menuQuery("/co", 0)).toBeNull();
    expect(menuQuery("/co hello", 4)).toBeNull();
    expect(menuQuery("/co hello", 9)).toBeNull();
    expect(menuQuery("/a\nb", 4)).toBeNull();
    expect(menuQuery("/usr/bin", 4)).toBeNull();
    expect(menuQuery("hi", 2)).toBeNull();
    expect(menuQuery("", 0)).toBeNull();
  });
});

describe("rank", () => {
  const rows = [
    row("zeta", { description: "mentions co here" }),
    row("cost-report"),
    row("usage", { aliases: ["cost", "stats"] }),
    row("deco"),
    row("alpha", { aliases: ["rococo"] }),
    row("co"),
    row("cobalt"),
    row("beta", { aliases: ["copilot"] }),
    row("nothing", { description: "unrelated" }),
  ];

  it("is alphabetical for an empty query, every row tier 0", () => {
    const r = rank(rows, "");
    expect(r.map((x) => x.row.name)).toEqual(["alpha", "beta", "co", "cobalt", "cost-report", "deco", "nothing", "usage", "zeta"]);
    expect(r.every((x) => x.tier === 0 && x.alias === null)).toBe(true);
  });

  it("orders equal, name prefix, alias prefix, name contains, alias contains, description; ties alphabetical", () => {
    const r = rank(rows, "co");
    expect(r.map((x) => [x.row.name, x.tier, x.alias])).toEqual([
      ["co", 0, null],
      ["cobalt", 1, null],
      ["cost-report", 1, null],
      ["beta", 2, "copilot"],
      ["usage", 2, "cost"],
      ["deco", 3, null],
      ["alpha", 4, "rococo"],
      ["zeta", 5, null],
    ]);
  });

  it("puts an equal alias first and names it", () => {
    expect(rank(rows, "cost")[0]).toEqual({ row: rows[2], tier: 0, alias: "cost" });
  });

  it("ignores case", () => {
    expect(rank(rows, "CO").map((x) => x.row.name)).toEqual(rank(rows, "co").map((x) => x.row.name));
    expect(rank([row("Beta")], "beta")[0].tier).toBe(0);
  });

  it("drops what does not match", () => {
    expect(rank(rows, "qqq")).toEqual([]);
  });
});

describe("firstHighlight", () => {
  const rows = menuRows(own);
  const hl = (q: string) => firstHighlight(rank(rows, q), q);

  it("highlights the first row whose name or alias starts with the query", () => {
    expect(hl("")).toBe(rank(rows, "")[0].row.name);
    expect(hl("slash-c")).toBe("slash-cmd");
    expect(hl("conte")).toBe("context");
    expect(hl("review")).toBe("code-review");
    expect(hl("cost")).toBe("usage");
  });

  it("highlights nothing for a row matched only inside a name or a description", () => {
    expect(rank(rows, "help").length).toBeGreaterThan(0);
    expect(hl("help")).toBeNull();
    expect(hl("ompact")).toBeNull();
  });

  it("highlights nothing for a name the verdict refuses, whatever starts with it", () => {
    expect(rank(rows, "chrome")[0].row.name).toBe("chrome-browser");
    expect(hl("chrome")).toBeNull();
    expect(hl("Chrome")).toBeNull();
    expect(hl("plan")).toBeNull();
    expect(hl("clear")).toBeNull();
  });

  it("highlights nothing with no rows", () => {
    expect(hl("qqqq")).toBeNull();
  });

  it("never highlights another row for a Terminal-only name typed whole, and the verdict sends it to the Terminal tab", () => {
    for (const name of TERMINAL_ONLY) {
      expect(hl(name), name).toBeNull();
      const v = verdict(`/${name}`, own);
      expect(v, name).toEqual({ kind: "refuse", text: `/${name} works only in the Terminal tab.`, actions: ["terminal"] });
    }
  });
});

describe("TERMINAL_ONLY", () => {
  it("is, less mcp, what the recordings answer unavailable_headless for", () => {
    const recordedNames = new Set([...unavailableHeadless(slashTerminalOnly), ...unavailableHeadless(localCommands)]);
    expect(recordedNames.size).toBe(60);
    expect(new Set([...TERMINAL_ONLY].filter((n) => n !== "mcp"))).toEqual(recordedNames);
    expect(TERMINAL_ONLY.has("mcp")).toBe(true);
    expect(TERMINAL_ONLY.has("config")).toBe(false);
    expect(TERMINAL_ONLY.has("doctor")).toBe(false);
  });
});

describe("withCommand", () => {
  it("replaces the first word and keeps the rest", () => {
    expect(withCommand("/co", "compact")).toBe("/compact");
    expect(withCommand("/slash-cdm hello", "slash-cmd")).toBe("/slash-cmd hello");
    expect(withCommand("/conte\nline two\n\nline four", "context")).toBe("/context\nline two\n\nline four");
    expect(withCommand("/", "advisor")).toBe("/advisor");
  });
});

describe("ghost", () => {
  const rows = own.rows;

  it("is the argument hint for exactly /name and a space, the caret at the end", () => {
    expect(ghost("/slash-cmd ", 11, rows)).toBe("<word>");
    expect(ghost("/slash-skill ", 13, rows)).toBe("[topic]");
  });

  it("is gone otherwise", () => {
    expect(ghost("/slash-cmd ", 10, rows)).toBeNull();
    expect(ghost("/slash-cmd", 10, rows)).toBeNull();
    expect(ghost("/slash-cmd x", 12, rows)).toBeNull();
    expect(ghost("/slash-cmd  ", 12, rows)).toBeNull();
    expect(ghost("/context ", 9, rows)).toBeNull();
    expect(ghost("/nope ", 6, rows)).toBeNull();
    expect(ghost("/review ", 8, rows)).toBeNull();
  });
});

describe("listed", () => {
  it("holds for a command the list has by name or alias, and only then", () => {
    expect(listed("/context", own)).toBe(true);
    expect(listed("  /slash-cmd hello", own)).toBe(true);
    expect(listed("/anthropic-skills:pdf x", own)).toBe(own.rows.some((r) => r.aliases.includes("anthropic-skills:pdf")));
    expect(listed("/no-such-command-zz", own)).toBe(false);
    expect(listed("/usr/bin is that a folder?", own)).toBe(false);
    expect(listed("explain /context", own)).toBe(false);
    expect(listed("/context", null)).toBe(false);
  });
});

describe("verdict", () => {
  const send = { kind: "send" };
  const terminal = (name: string) => ({ kind: "refuse", text: `/${name} works only in the Terminal tab.`, actions: ["terminal"] });
  const clear = { kind: "refuse", text: "/clear isn't available here: use + Claude to start a new session.", actions: [] };

  it("sends text that is not a command, whatever the list", () => {
    for (const l of [own, other, null]) {
      for (const t of ["hello", "explain /clear", "", "/", "/usr/bin is that a folder?", "  /compact"]) {
        expect(verdict(t, l), t).toEqual(send);
      }
    }
  });

  it("refuses /fast, bare or with words, to the Terminal tab, and the menu never offers it", () => {
    const fast = { kind: "refuse", text: "Fast mode works only in the Terminal tab.", actions: ["terminal"] };
    for (const l of [own, other, null]) {
      for (const t of ["/fast", "/fast on", " /fast off"]) expect(verdict(t, l), t).toEqual(fast);
    }
    const rows = menuRows({ rows: [row("fast"), row("model")], own: true });
    expect(rows.map((r) => r.name)).toEqual(["model"]);
    expect(firstHighlight(rank([row("fast")], "fast"), "fast")).toBeNull();
  });

  it("sends shell escapes to the Terminal tab", () => {
    for (const t of ["!ls", " !git status"]) {
      expect(verdict(t, own)).toEqual({ kind: "refuse", text: "Shell commands run only in the terminal: use the Terminal tab.", actions: ["terminal"] });
    }
  });

  it("refuses /clear and its aliases, pointing at + Claude", () => {
    for (const l of [own, other, null]) {
      for (const t of ["/clear", "/clear foo", "/reset", "/new"]) expect(verdict(t, l), t).toEqual(clear);
    }
  });

  it("refuses a Terminal-only name with any list or none", () => {
    for (const l of [own, other, null]) {
      expect(verdict("/help", l)).toEqual(terminal("help"));
      expect(verdict("/resume abc", l)).toEqual(terminal("resume"));
      expect(verdict("/mcp", l)).toEqual(terminal("mcp"));
    }
  });

  it("sends a listed command or alias, Claude's /config and /doctor among them", () => {
    for (const t of ["/context", "/compact keep the tests", "/model opus", "/config", "/doctor", "/review 12", "/cost", "/slash-cmd hello", "/anthropic-skills:docs"]) {
      expect(verdict(t, own), t).toEqual(send);
    }
  });

  it("refuses a name the folder's own list lacks, with a way to send it anyway", () => {
    expect(verdict("/nope", own)).toEqual({
      kind: "refuse",
      text: "Claude doesn't list /nope here. It may work in the Terminal tab.",
      actions: ["send-anyway", "terminal"],
    });
    expect(verdict("/clearly", ownOf(row("clear"))).kind).toBe("refuse");
  });

  it("refuses nothing as unlisted against another folder's list or none", () => {
    for (const t of ["/nope", "/slash-cmd hello", "/clearly", "/mcpx"]) {
      expect(verdict(t, other), t).toEqual(send);
      expect(verdict(t, null), t).toEqual(send);
    }
  });
});
