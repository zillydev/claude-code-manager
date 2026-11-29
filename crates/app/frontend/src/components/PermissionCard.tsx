import type { ChatRequest } from "../lib/chat";
import { isBashTool } from "../lib/bashBody";
import { keysLine } from "../lib/requestCard";
import { prettyToolName } from "../lib/toolDisplay";
import { OptionRow, RequestFrame, type RequestCardProps } from "./QuestionCard";
import { ToolInput } from "./ToolCall";

type PermissionRequest = Extract<ChatRequest, { kind: "permission" }>;

const asRecord = (v: unknown): Record<string, unknown> => (v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : {});

/** A file tool's path, relative to the session's folder when under it. */
export function shownPath(input: Record<string, unknown>, cwd: string | null): string | null {
  const raw = [input.file_path, input.notebook_path].find((p): p is string => typeof p === "string" && p !== "");
  if (!raw) return null;
  const base = cwd?.replace(/\/+$/, "");
  return base && raw.startsWith(`${base}/`) ? raw.slice(base.length + 1) : raw;
}

/** The request's description, unless the body already shows it: Bash draws its own as a comment, a file tool its path. */
export function shownDescription(request: PermissionRequest, path: string | null): string | null {
  const d = request.description?.trim();
  if (!d) return null;
  const input = asRecord(request.input);
  if (isBashTool(request.toolName) && input.description === d) return null;
  if (path && (path === d || path.endsWith(`/${d}`) || String(input.file_path ?? "").endsWith(d))) return null;
  return d;
}

/** A waiting permission: the call it asks about, drawn as the transcript draws it, and Allow or Deny. */
export default function PermissionCard({
  request,
  state,
  boxText,
  onStep,
  onFloor,
  cwd = null,
}: RequestCardProps<PermissionRequest> & { cwd?: string | null }) {
  const input = asRecord(request.input);
  const path = shownPath(input, cwd);
  const description = shownDescription(request, path);
  const strict = !!(request.defaultToNo || request.requiresUserInteraction);
  const hi = state.hi;

  const head = (
    <>
      <div className="flex flex-wrap items-baseline gap-x-2 text-[var(--color-text)] wrap-anywhere">
        <span className="font-medium">
          {request.title ?? (
            <>
              Allow <span className="text-[var(--color-tool)]">{prettyToolName(request.toolName)}</span>?
            </>
          )}
        </span>
        {request.agentId && <span className="text-xs text-[var(--color-text-dim)]">Asked by a subagent</span>}
      </div>
      {request.reason && <div className="mt-0.5 text-xs text-[var(--color-text-dim)] wrap-anywhere">{request.reason}</div>}
      {description && <div className="mt-0.5 text-xs text-[var(--color-text-dim)] wrap-anywhere">{description}</div>}
    </>
  );

  return (
    <RequestFrame
      state={state}
      activeKey={String(hi)}
      onStep={onStep}
      onFloor={onFloor}
      head={head}
      keys={(focused) => keysLine(request, state, boxText, focused)}
      data-chat-permission
      data-default-to-no={strict ? "" : undefined}
    >
      <div className="mt-2">
        {path && <div className="mb-1 text-xs text-[var(--color-text-dim)] wrap-anywhere">{path}</div>}
        <ToolInput name={request.toolName} input={input} />
      </div>
      <div className="flex flex-col gap-1">
        <OptionRow
          active={hi === 0}
          title={strict ? "Allow (↑ then Enter)" : "Allow (Enter)"}
          onPick={(at) => onStep({ kind: "click", row: 0, at })}
          data-chat-option="allow"
        >
          <span className="w-4 shrink-0 text-right text-xs text-[var(--color-text-dim)] tabular-nums">1</span>
          <span className="text-[var(--color-text)]">Allow</span>
        </OptionRow>
        <OptionRow
          active={hi === 1}
          title={strict ? "Deny (Enter)" : "Deny (↓ then Enter)"}
          onPick={(at) => onStep({ kind: "click", row: 1, at })}
          data-chat-option="deny"
        >
          <span className="w-4 shrink-0 text-right text-xs text-[var(--color-text-dim)] tabular-nums">2</span>
          <span className="min-w-0 wrap-anywhere">
            <span className="text-[var(--color-text)]">Deny</span>
            <span className="text-[var(--color-text-dim)]"> — or type below to say what to do instead</span>
          </span>
        </OptionRow>
      </div>
    </RequestFrame>
  );
}
