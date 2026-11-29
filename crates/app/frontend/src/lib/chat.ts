// A chat-hosted session as the window knows it: the events the backend sends (`chat-event`), and the state
// they fold into. Design: `docs/notes/chat-pane.md`.
import type { ActivityEvent } from "./activity";
import { foldFailure, type Failure, type TurnFailureWire } from "./chatErrors";
import { firstWord } from "./slash";

export type RunState = "idle" | "running" | "requires_action";
export type QueueState = "queued" | "started" | "completed" | "cancelled";

export type BlockKind = { kind: "text" } | { kind: "thinking" } | { kind: "tool_use"; id: string; name: string };

export interface QuestionOption {
  label: string;
  description: string;
  /** Shown while the option is highlighted: markdown. */
  preview?: string;
}

export interface Question {
  question: string;
  header: string;
  options: QuestionOption[];
  multiSelect: boolean;
}

/** Mirrors `ChatEvent` in crates/app/src/chat/mod.rs. */
export type ChatEvent =
  | { type: "state"; state: RunState }
  | { type: "queue"; uuid: string; state: QueueState }
  /** `prompts`: the prompts this message answers, on a prompt's turn's first message only (`user_message_uuids`). */
  | { type: "stream_start"; message_id: string; model?: string; prompts?: string[] }
  /** `effort`: what Claude applied when the block started, as the host last heard it. */
  | { type: "block_start"; index: number; block: BlockKind; effort?: string | null }
  | { type: "text_delta"; index: number; text: string }
  | { type: "thinking_delta"; index: number; text: string }
  | { type: "tool_input_delta"; index: number; partial_json: string }
  | { type: "block_stop"; index: number }
  | { type: "message"; uuid: string; message_id: string }
  | { type: "question"; request_id: string; tool_use_id: string; questions: Question[] }
  | {
      type: "permission";
      request_id: string;
      tool_use_id: string;
      tool_name: string;
      input: unknown;
      reason: string | null;
      display_name?: string | null;
      title?: string | null;
      description?: string | null;
      default_to_no?: boolean;
      requires_user_interaction?: boolean;
      agent_id?: string | null;
    }
  | { type: "request_cancelled"; request_id: string }
  | { type: "result"; ok: boolean; subtype: string; text: string | null; local: boolean; interrupted?: boolean }
  /** Claude's synthetic error message: the turn failed. */
  | ({ type: "api_error" } & TurnFailureWire)
  /** What a local command printed; `uuid` is its line in the session file. */
  | { type: "command_output"; uuid: string; text: string }
  /** `closed`: ccm took the host out of the pool before it died (a close, a take-over); otherwise it ended by itself. */
  | { type: "exit"; code: number | null; stderr: string; closed: boolean };

export interface ChatEventEnvelope {
  sessionId: string;
  /** The host that sent it (its pool key, fresh per spawn), and its place among that host's events from 1. */
  host: string;
  seq: number;
  event: ChatEvent | ActivityEvent;
}

/** A prompt the user sent that the session file doesn't show yet. */
export interface PendingPrompt {
  uuid: string;
  text: string;
  /** done: its turn ended; it stays drawn until the transcript shows it, so a fast turn leaves no gap. */
  state: "sending" | "queued" | "started" | "done";
  /** When Claude took it: its send when it is the next prompt Claude answers, else its `started`. A put-back clears it. */
  takenAt?: number;
  /** Taken into a running reply (at a tool's end): the file writes it as a line of its own, never merged with another. */
  midTurn?: boolean;
}

/** A prompt as a reloaded page's snapshot gives it back (`host.rs`' `PromptText`). */
export interface RestoredPrompt {
  uuid: string;
  text: string;
  started: boolean;
  at?: number;
  mid_turn?: boolean;
}

/** A prompt waiting behind the running turn: not yet taken, so not in the transcript (`queue`'s rows draw it). */
export const isBehind = (p: PendingPrompt): boolean => (p.state === "sending" || p.state === "queued") && p.takenAt === undefined;

/** One block of the reply as it streams. `uuid` is set once it has reached the session file. */
export interface StreamBlock {
  messageId: string;
  index: number;
  kind: "text" | "thinking" | "tool_use";
  text: string;
  toolName?: string;
  toolId?: string;
  /** A tool call's input as streamed so far: partial JSON. */
  inputJson?: string;
  done: boolean;
  uuid?: string;
  /** Its message's model, from `stream_start`. */
  model?: string;
  /** When it started (the store's stamp on its `block_start`), and the effort the host stamped it with. */
  at: number;
  effort: string | null;
}

export type ChatRequest =
  | { kind: "question"; requestId: string; toolUseId: string; questions: Question[] }
  | {
      kind: "permission";
      requestId: string;
      toolUseId: string;
      toolName: string;
      input: unknown;
      /** Claude Code's reason for asking. */
      reason: string | null;
      /** Carried, not drawn: the card names the tool as the transcript does. */
      displayName?: string;
      title?: string;
      description?: string;
      /** Claude marks the call as not to be approved by a stray key: the card starts on Deny. */
      defaultToNo?: boolean;
      requiresUserInteraction?: boolean;
      /** Set when a subagent asks. */
      agentId?: string;
    };

export interface ChatState {
  /** none: no process. starting: spawned, nothing heard yet. live: talking. exited: it ended. */
  host: "none" | "starting" | "live" | "exited";
  run: RunState;
  prompts: PendingPrompt[];
  stream: StreamBlock[];
  /** Requests Claude is waiting on, oldest first: parallel tool calls can each ask. */
  requests: ChatRequest[];
  /** What running command prompts printed, each under its `prompt` until the transcript shows it. */
  outputs: CommandOutput[];
  /** Why the last send went nowhere, and the backend's own words for it. */
  error: { text: string; detail: string | null } | null;
  /** What this window's host reported failing, or what ended it (`lib/chatErrors.ts`). */
  failure: Failure | null;
}

/** A local command's output, its line's `uuid`, and the uuid of the prompt that ran it. */
export interface CommandOutput {
  uuid: string;
  prompt: string;
  text: string;
}

export type ChatAction =
  /** `at` is the store's stamp, read by a `block_start`. */
  | { type: "event"; event: ChatEvent; at?: number }
  | { type: "send"; uuid: string; text: string; at: number }
  | { type: "send_failed"; uuid: string; error: string; detail: string | null }
  /** The backend could not spawn or initialize the host: the prompt went back to the box. */
  | { type: "start_failed"; uuid: string; detail: string | null }
  /** A reloaded page's failure: the live host's own (`snapshot`), or how the last one ended (`last_exit`). */
  | { type: "restore_failure"; from: "snapshot" | "last_exit"; failure: Failure }
  /** A host in this window answered a turn: the app's login works. */
  | { type: "signed_in" }
  | { type: "answered"; requestId: string }
  /** A reloaded page's prompts, from the host's snapshot, unless the state has them: one with `at` is Claude's since
   *  then (`started` once Claude started on it), one without waits behind. */
  | { type: "restore_prompts"; prompts: RestoredPrompt[] }
  /** A reloaded page's host that has said nothing yet. */
  | { type: "restore_starting" }
  /** The transcript now shows `shown`: retire what `liveView` would no longer draw. */
  | { type: "handed_over"; shown: ReadonlySet<string> };

export const initialChat: ChatState = {
  host: "none",
  run: "idle",
  prompts: [],
  stream: [],
  requests: [],
  outputs: [],
  error: null,
  failure: null,
};

/** The prompt last started, and whether its turn has streamed a block or ended since. */
interface Started {
  uuid: string;
  streamed: boolean;
  ended: boolean;
}

/** The message whose blocks `block_start` and the deltas index into, and its model; the prompt last started. Not part
 *  of `ChatState`: only the reducer reads them. */
type Folded = ChatState & { streaming?: string; streamingModel?: string; started?: Started };

/** A local command streams no block: an output after one, or after its turn ended, is a menu switch's replay (`model`),
 *  which the file's `/model` turn draws. */
function addOutput(s: Folded, uuid: string, text: string): Folded {
  const at = s.started;
  if (!at || at.streamed || at.ended || s.outputs.some((o) => o.uuid === uuid)) return s;
  const prompt = s.prompts.find((p) => p.uuid === at.uuid);
  if (!prompt || firstWord(prompt.text.trimStart()) === null) return s;
  return { ...s, outputs: [...s.outputs, { uuid, prompt: prompt.uuid, text }] };
}

const mapBlock = (state: Folded, index: number, f: (b: StreamBlock) => StreamBlock): Folded => {
  const at = state.stream.findIndex((b) => b.messageId === state.streaming && b.index === index);
  if (at < 0) return state;
  const stream = state.stream.slice();
  stream[at] = f(stream[at]);
  return { ...state, stream };
};

const addRequest = (s: Folded, r: ChatRequest): Folded =>
  s.requests.some((q) => q.requestId === r.requestId) ? s : { ...s, requests: [...s.requests, r] };

const removeRequest = (s: Folded, requestId: string): Folded =>
  s.requests.some((q) => q.requestId === requestId) ? { ...s, requests: s.requests.filter((q) => q.requestId !== requestId) } : s;

/** Index of the first block `liveView` still draws: every block before a shown one was handed over. */
const firstLive = (stream: StreamBlock[], shown: ReadonlySet<string>): number => {
  for (let i = stream.length - 1; i >= 0; i--) {
    const u = stream[i].uuid;
    if (u && shown.has(u)) return i + 1;
  }
  return 0;
};

function foldEvent(state: Folded, event: ChatEvent, at: number): Folded {
  if (event.type === "exit") {
    return {
      ...state,
      host: "exited",
      run: "idle",
      requests: [],
      prompts: [],
      stream: state.stream.filter((b) => b.uuid),
      streaming: undefined,
      streamingModel: undefined,
      started: undefined,
      outputs: [],
    };
  }
  // Anything the process says means it is up.
  const s: Folded = state.host === "live" ? state : { ...state, host: "live" };
  switch (event.type) {
    case "state":
      return {
        ...s,
        run: event.state,
        requests: s.run === "requires_action" && event.state !== "requires_action" ? [] : s.requests,
      };
    case "queue": {
      if (!s.prompts.some((p) => p.uuid === event.uuid)) return s;
      const started = event.state === "started" ? { uuid: event.uuid, streamed: false, ended: false } : s.started;
      if (event.state === "cancelled") {
        return { ...s, prompts: s.prompts.filter((p) => p.uuid !== event.uuid) };
      }
      const next = event.state === "completed" ? "done" : event.state;
      const took = (p: PendingPrompt): PendingPrompt => {
        if (next === "started" && p.takenAt !== undefined) return { ...p, state: next };
        if (next === "started") return { ...p, state: next, takenAt: at, ...(s.streaming !== undefined ? { midTurn: true } : {}) };
        // Put back behind the turn: it is not Claude's next prompt any more.
        if (next === "queued" && p.state === "started") return { uuid: p.uuid, text: p.text, state: next };
        return { ...p, state: next };
      };
      return { ...s, started, prompts: s.prompts.map((p) => (p.uuid === event.uuid ? took(p) : p)) };
    }
    case "stream_start":
      return { ...s, streaming: event.message_id, streamingModel: event.model };
    case "block_start": {
      if (s.streaming === undefined) return s;
      const b = event.block;
      const block: StreamBlock = { messageId: s.streaming, index: event.index, kind: b.kind, text: "", done: false, at, effort: event.effort ?? null };
      if (s.streamingModel !== undefined) block.model = s.streamingModel;
      if (b.kind === "tool_use") Object.assign(block, { toolName: b.name, toolId: b.id, inputJson: "" });
      const started = s.started && !s.started.streamed ? { ...s.started, streamed: true } : s.started;
      return { ...s, stream: [...s.stream, block], started };
    }
    case "text_delta":
    case "thinking_delta":
      return mapBlock(s, event.index, (b) => ({ ...b, text: b.text + event.text }));
    case "tool_input_delta":
      return mapBlock(s, event.index, (b) => ({ ...b, inputJson: (b.inputJson ?? "") + event.partial_json }));
    case "block_stop":
      return mapBlock(s, event.index, (b) => ({ ...b, done: true }));
    case "message": {
      const at = s.stream.findIndex((b) => b.messageId === event.message_id && b.done && !b.uuid);
      if (at < 0) return s;
      const stream = s.stream.slice();
      stream[at] = { ...stream[at], uuid: event.uuid };
      return { ...s, stream };
    }
    case "question":
      return addRequest(s, { kind: "question", requestId: event.request_id, toolUseId: event.tool_use_id, questions: event.questions });
    case "permission":
      return addRequest(s, {
        kind: "permission",
        requestId: event.request_id,
        toolUseId: event.tool_use_id,
        toolName: event.tool_name,
        input: event.input,
        reason: event.reason,
        displayName: event.display_name ?? undefined,
        title: event.title ?? undefined,
        description: event.description ?? undefined,
        defaultToNo: event.default_to_no || undefined,
        requiresUserInteraction: event.requires_user_interaction || undefined,
        agentId: event.agent_id ?? undefined,
      });
    case "request_cancelled":
      return removeRequest(s, event.request_id);
    case "api_error":
      return s;
    case "command_output":
      return addOutput(s, event.uuid, event.text);
    case "result":
      return {
        ...s,
        stream: s.stream.filter((b) => b.uuid),
        streaming: undefined,
        streamingModel: undefined,
        started: s.started && { ...s.started, ended: true },
      };
  }
}

/** The one transition function. Pure. */
export function chatReducer(state: ChatState, action: ChatAction): ChatState {
  const next = reduce(state as Folded, action);
  const failure = foldFailure(state.failure, state, action);
  return failure === next.failure ? next : { ...next, failure };
}

/** A host asked to start: one with no process becomes `starting`. */
const starting = (host: ChatState["host"]): ChatState["host"] => (host === "none" || host === "exited" ? "starting" : host);

function reduce(s: Folded, action: ChatAction): Folded {
  switch (action.type) {
    case "event":
      return foldEvent(s, action.event, action.at ?? 0);
    case "send": {
      // Claude answers it next when nothing runs and nothing is ahead of it: it is taken as it is sent.
      const next = s.run === "idle" && !s.prompts.some((p) => p.state !== "done");
      const prompt: PendingPrompt = { uuid: action.uuid, text: action.text, state: "sending" };
      if (next) prompt.takenAt = action.at;
      return {
        ...s,
        host: starting(s.host),
        prompts: [...s.prompts.filter((p) => p.state !== "done"), prompt],
        // Mid-turn the stream is the current reply; between turns a block with a uuid waits for the file tail.
        stream: s.run === "idle" ? s.stream.filter((b) => b.uuid) : s.stream,
        error: null,
      };
    }
    case "send_failed":
    case "start_failed":
      return {
        ...s,
        prompts: s.prompts.filter((p) => p.uuid !== action.uuid),
        error: action.type === "send_failed" ? { text: action.error, detail: action.detail } : s.error,
        host: s.host === "starting" ? "none" : s.host,
      };
    case "restore_failure":
    case "signed_in":
      return s;
    case "answered":
      return removeRequest(s, action.requestId);
    case "restore_prompts": {
      const add = action.prompts.filter((q) => !s.prompts.some((p) => p.uuid === q.uuid));
      if (!add.length) return s;
      const restored = add.map((q): PendingPrompt => {
        if (q.at === undefined) return { uuid: q.uuid, text: q.text, state: "queued" };
        const p: PendingPrompt = { uuid: q.uuid, text: q.text, state: q.started ? "started" : "sending", takenAt: q.at };
        if (q.mid_turn) p.midTurn = true;
        return p;
      });
      const last = add.filter((q) => q.started).pop();
      const started = last ? { uuid: last.uuid, streamed: false, ended: false } : s.started;
      return { ...s, started, prompts: [...s.prompts, ...restored] };
    }
    case "restore_starting":
      return s.host === starting(s.host) ? s : { ...s, host: starting(s.host) };
    case "handed_over": {
      const from = firstLive(s.stream, action.shown);
      const prompts = s.prompts.filter((p) => !action.shown.has(p.uuid));
      const outputs = s.outputs.filter((o) => !action.shown.has(o.uuid));
      if (from === 0 && prompts.length === s.prompts.length && outputs.length === s.outputs.length) return s;
      return {
        ...s,
        stream: from === 0 ? s.stream : s.stream.slice(from),
        prompts: prompts.length === s.prompts.length ? s.prompts : prompts,
        outputs: outputs.length === s.outputs.length ? s.outputs : outputs,
      };
    }
  }
}

/** What to draw under the transcript: the prompts, streamed blocks and command outputs the session file doesn't show yet.
 *  `shown` is every event uuid the transcript's turns cover. */
export function liveView(
  state: ChatState,
  shown: ReadonlySet<string>,
): { prompts: PendingPrompt[]; blocks: StreamBlock[]; outputs: CommandOutput[] } {
  const prompts = state.prompts.filter((p) => !shown.has(p.uuid));
  const outputs = state.outputs.filter((o) => !shown.has(o.uuid));
  // The file is append-only: a later block in it means this one was handed over too, drawn or not.
  return { prompts, blocks: state.stream.slice(firstLive(state.stream, shown)), outputs };
}
