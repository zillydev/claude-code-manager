/** The CLI that wrote a session: Claude Code, or the Antigravity CLI (`agy`). */
export type Provider = "claude" | "agy";

export interface SessionSummary {
  id: string;
  provider: Provider;
  file_path: string;
  project_label: string;
  cwd: string | null;
  git_branch: string | null;
  /// What the session is called: its rename, else its CLI's generated title, else its latest prompt.
  title: string;
  latest_prompt: string | null;
  mtime: { secs_since_epoch: number; nanos_since_epoch: number };
  /// Timestamp of the last real conversation turn; null if the session has no
  /// turns yet. Drives the sidebar running/unread indicators.
  last_event_at: { secs_since_epoch: number; nanos_since_epoch: number } | null;
  /// Whether the last turn is a completed assistant turn (claude is done). False
  /// while mid-turn (working/thinking). Separates "running" from "unread".
  awaiting_input: boolean;
  total_tokens: number;
  /// The source session this one was forked from (null if not derived).
  forked_from: string | null;
  /// Ancestor session this one's history was copied from (shared-uuid lineage).
  copied_from: string | null;
  /// Number of messages shared with `copied_from`.
  copied_overlap: number | null;
  /// The parent message uuid this session forked at (explicit fork branch point).
  forked_from_message: string | null;
  /// The parent message uuid a detected copy branched at (its shared-root head).
  copied_from_message: string | null;
  /// This file's own uuid for the last message copied from the parent; set only on a fork.
  fork_boundary: string | null;
  /// The fork's latest rename after the boundary, else its first typed prompt; set only on a fork.
  fork_label: string | null;
}

/// A child session that branched from a given message of the open session.
export interface ForkRef {
  session: SessionSummary;
  kind: "forked" | "copied";
}

export type SortField = "updated" | "project" | "title" | "tokens";
export type SortDir = "asc" | "desc";
export type DateRange = "all" | "today" | "week" | "month";

export interface RenderedSession {
  provider: Provider;
  project_label: string;
  id: string;
  source_path: string;
  title: string;
  latest_prompt: string | null;
  event_count: number;
  stats: SessionStats;
  turns: RenderedTurn[];
}

/** The open session's header lines, as the live tail sends them (`session-heading`). */
export type Heading = Pick<RenderedSession, "title" | "latest_prompt">;

export interface SessionStats {
  cwd: string | null;
  git_branch: string | null;
  duration_secs: number | null;
  models: ModelUsage[];
  tokens: TokenBreakdown;
  context_tokens: number;
}

/** The open session's header figures, as the live tail keeps them current (`session-stats`). */
export interface LiveStats {
  stats: SessionStats;
  event_count: number;
}

export interface ModelUsage {
  model: string;
  turn_count: number;
  /** Most used first; lines without a recorded effort are not counted. */
  efforts: EffortUsage[];
}

export interface EffortUsage {
  effort: string;
  turn_count: number;
}

export interface TokenBreakdown {
  input: number;
  output: number;
  cache_creation: number;
  cache_read: number;
}

export type RenderedTurn =
  | {
      type: "user";
      timestamp: string | null;
      text: string;
      /** Attached/pasted images (absent when none — serde skips empty). */
      images?: RenderedImage[];
      uuid: string;
      edit_index: number;
      fork_index: number;
      edit_uuid: string;
      fork_uuid: string;
      /** Every event uuid this turn covers (one for a user turn). */
      uuids: string[];
      /** The uuid its sender gave the prompt, when the line carries another (a prompt queued mid-turn). */
      sent_as?: string;
      /** The earlier prompts Claude took together with this one (absent when none). */
      merged_uuids?: string[];
      editable: boolean;
      /** Supplied by the chat stream, not the file yet (`lib/liveTurn.ts`). */
      live?: boolean;
    }
  | {
      type: "assistant";
      timestamp: string | null;
      model: string | null;
      effort: string | null;
      blocks: RenderedBlock[];
      uuid: string;
      edit_index: number;
      fork_index: number;
      edit_uuid: string;
      fork_uuid: string;
      /** Every merged assistant event's uuid (head + all merged-in events). */
      uuids: string[];
      /** Each merged line's API message id, in order (absent when none): a message's n-th line is its n-th block. */
      message_ids?: string[];
      editable: boolean;
      /** Supplied by the chat stream, not the file yet (`lib/liveTurn.ts`). */
      live?: boolean;
    }
  | { type: "system"; timestamp: string | null; content: string }
  /** `output`: what a local command printed, its line's uuid in `uuids`. */
  | { type: "command"; timestamp: string | null; command: string; uuids: string[]; output?: string }
  /** An output whose command came in an earlier batch of the tail: `appendTurns` puts it under that command. */
  | { type: "command_output"; timestamp: string | null; parent: string; text: string; uuids: string[] }
  | {
      type: "bash";
      timestamp: string | null;
      /** The `!` command; absent when only its output survived. */
      command: string | null;
      stdout: string;
      stderr: string;
      uuids: string[];
    }
  | { type: "summary"; timestamp: string | null; content: string }
  | {
      /** A message another Claude session sent this one: a teammate, a subagent (`from` is its agent id) or
       *  another local session. */
      type: "peer_message";
      timestamp: string | null;
      uuid: string;
      kind: "teammate" | "subagent" | "session";
      from: string;
      /** A teammate's team colour name (`blue`, `green`, …). */
      color: string | null;
      /** What a structured notice is (`idle`, `shutdown request`). */
      tag: string | null;
      body: string;
    }
  | {
      type: "task_notification";
      timestamp: string | null;
      uuid: string;
      status: string;
      summary: string;
      result: string;
    }
  | {
      type: "api_error";
      timestamp: string | null;
      /** Claude Code's failure text, e.g. "Prompt is too long". */
      text: string;
    }
  /** Claude Code's `[Request interrupted by user]` line: the user stopped the reply before it. */
  | { type: "interrupted"; timestamp: string | null; uuids: string[] }
  | { type: "compaction"; messages_before: number };

/** `live`: supplied by the chat stream, not the file yet (`lib/liveTurn.ts`). */
export type RenderedBlock = (
  | { type: "text"; text: string }
  | { type: "thinking"; thinking: string }
  /** Claude Code's "summarized" line: a short summary of the reasoning. */
  | { type: "narration"; text: string }
  | { type: "thinking_summary"; text: string }
  | {
      type: "tool_call";
      id: string;
      name: string;
      input_summary: string;
      input_full: Record<string, unknown>;
      result: ToolCallResult | null;
      /** A live call whose input is still arriving. */
      streaming?: boolean;
    }
) & { live?: boolean };

export interface ToolCallResult {
  text: string;
  is_error: boolean;
  /** Images the tool returned (absent when none — serde skips empty). */
  images?: RenderedImage[];
  /** Files a shell command changed (absent when none). */
  file_changes?: FileChanges;
}

/** Claude Code's record of the files a shell command changed. */
export interface FileChanges {
  files: FileChange[];
  /** Changed files Claude Code left out of `files`. */
  more: number;
}

export interface FileChange {
  path: string;
  created: boolean;
  hunks: Hunk[];
}

/** One unified-diff hunk; each line keeps its " ", "+" or "-" prefix. */
export interface Hunk {
  old_start: number;
  old_lines: number;
  new_start: number;
  new_lines: number;
  lines: string[];
}

/** A base64 image ready for a data: URI. */
export interface RenderedImage {
  media_type: string;
  data: string;
}

export interface EditableTurn {
  index: number;
  uuid: string;
  role: string;
  text: string;
}

export interface EditableSession {
  source_path: string;
  cwd: string;
  git_branch: string | null;
  turns: EditableTurn[];
}

export interface Violation {
  kind: string;
  detail: string;
}

export interface CommitResult {
  new_session_id: string;
  new_path: string;
  provider?: Provider;
  repairs: Violation[];
}

/** A tool call standing in for a message that has no text to preview. `name` is raw. */
export interface ToolPreview {
  name: string;
  summary: string;
}
