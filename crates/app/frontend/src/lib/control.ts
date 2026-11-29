import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { subscribe as tauriSubscribe, type Subscription } from "./unlisten";

// Mirrors crates/app/src/chat/control.rs and info.rs.

export type Effort = "low" | "medium" | "high" | "xhigh" | "max";
export type ThinkingDisplay = "summarized" | "omitted";

export type ControlRequest =
  | { subtype: "get_usage" }
  | { subtype: "get_context_usage" }
  | { subtype: "get_session_cost" }
  | { subtype: "get_settings" }
  | { subtype: "list_models" }
  | { subtype: "mcp_status" }
  | { subtype: "file_suggestions"; query: string }
  | { subtype: "set_model"; model: string | null }
  | { subtype: "apply_flag_settings"; settings: { effortLevel?: Effort; fastMode?: boolean } }
  | { subtype: "set_max_thinking_tokens"; max_thinking_tokens: number | null; thinking_display?: ThinkingDisplay }
  | { subtype: "cancel_async_message"; message_uuid: string }
  | { subtype: "stop_task"; task_id: string };

/** `get_settings`' answer, as model-settings.jsonl records it: what the settings name, and what Claude applies. */
export interface SettingsAnswer {
  effective: { model?: string; modelSettings?: Record<string, { effortLevel?: string }>; showThinkingSummaries?: boolean } & Record<string, unknown>;
  sources: unknown[];
  served_settings_state?: string;
  applied: { model: string; effort: Effort | null; ultracode?: boolean } & Record<string, unknown>;
}

/** Typed where recorded; a piece types the rest when it reads them. */
export interface ControlAnswers {
  get_settings: SettingsAnswer;
  set_model: { model: string };
  list_models: { models: ModelInfo[] };
  cancel_async_message: { cancelled: boolean; message_uuid: string };
  file_suggestions: { suggestions: unknown[]; cwd: string };
  [other: string]: unknown;
}

export type ErrorKind = "not_allowed" | "no_host" | "elsewhere" | "refused" | "timeout" | "exited" | "failed";
const KINDS: readonly string[] = ["not_allowed", "no_host", "elsewhere", "refused", "timeout", "exited", "failed"];

export interface ControlError {
  kind: ErrorKind;
  message: string;
  /** Claude's `error_code`, when it gave one. */
  code: string | null;
}

/** Start flags for the host a send spawns (`chat_send`'s `start`, commands.rs' `Start`). */
export interface Start { model?: string; effort?: Effort }

/** What a host started with no pick applies, cached with the folder's info (info.rs' `Defaults`). */
export interface Defaults {
  model: string;
  effort: Effort | null;
  thinkingSummaries: boolean;
  configured: string | null;
  efforts: Record<string, Effort>;
  readAt: number;
}

/** Why `chat_save_default` left the settings file as it was (settings.rs' `SaveError`). */
export type SaveError = "invalid" | "readonly" | "io";
const SAVE_ERRORS: readonly string[] = ["invalid", "readonly", "io"];

export interface ModelInfo {
  value: string;
  resolvedModel: string | null;
  displayName: string;
  description: string;
  supportsEffort: boolean;
  supportedEffortLevels: string[];
  supportsAdaptiveThinking: boolean;
  supportsFastMode: boolean;
  supportsThinkingOff: boolean;
}
export interface CommandInfo { name: string; description: string; argumentHint: string; aliases: string[]; builtin: boolean }
export interface AgentInfo { name: string; description: string }

export interface ChatInfo {
  version: string;
  models: ModelInfo[];
  outputStyle: string;
  outputStyles: string[];
  plan: string | null;
  provider: string | null;
  fastMode: { state: string; disabledReason: string | null };
  /** The folder's project skills, agents and plugins, and its defaults while they are fresh. */
  folder: { commands: CommandInfo[]; agents: AgentInfo[]; defaults?: Defaults | null };
}

export interface InfoReply {
  info: ChatInfo;
  /** From this window's running host rather than the last report on disk. */
  live: boolean;
  /** Epoch seconds the info last changed (live) or was written (cached). */
  at: number;
  /** The folder a cached report's commands and agents came from, when not the session's own. */
  folderFrom: string | null;
}

export interface ChatInfoEnvelope { sessionId: string; info: ChatInfo }

export interface ControlDeps {
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
  subscribe: (event: string, handler: (e: { payload: ChatInfoEnvelope }) => void, scope: "window") => Subscription;
}

export function isControlError(e: unknown): e is ControlError {
  if (typeof e !== "object" || e === null) return false;
  const r = e as Record<string, unknown>;
  return typeof r.kind === "string" && KINDS.includes(r.kind) && typeof r.message === "string" && (r.code === null || typeof r.code === "string");
}

export function createControl(deps: ControlDeps) {
  return {
    /** Rejects with a {@link ControlError}. */
    ask<S extends ControlRequest["subtype"]>(sessionId: string, request: Extract<ControlRequest, { subtype: S }>): Promise<ControlAnswers[S]> {
      return deps.invoke<ControlAnswers[S]>("chat_control", { sessionId, request });
    },
    info(sessionId: string, cwd: string): Promise<InfoReply | null> {
      return deps.invoke<InfoReply | null>("chat_info", { sessionId, cwd });
    },
    /** Saves the default for new sessions in Claude's settings; `model` null saves the effort alone. Rejects with a
     *  {@link SaveError}. */
    saveDefault(model: string | null, resolved: string, effort: Effort | null): Promise<void> {
      return deps.invoke<void>("chat_save_default", { model, resolved, effort }).catch((e: unknown) => {
        throw typeof e === "string" && SAVE_ERRORS.includes(e) ? (e as SaveError) : ("io" satisfies SaveError);
      });
    },
    /** Each `chat-info` event this window hears: a host's info changed. Returns the unsubscribe. */
    onInfo(listener: (sessionId: string, info: ChatInfo) => void): () => void {
      const sub = deps.subscribe("chat-info", (e) => listener(e.payload.sessionId, e.payload.info), "window");
      return sub.off;
    },
  };
}

export const control = createControl({
  invoke: (cmd, args) => tauriInvoke(cmd, args),
  subscribe: (event, handler, scope) => tauriSubscribe<ChatInfoEnvelope>(event, handler, scope),
});
