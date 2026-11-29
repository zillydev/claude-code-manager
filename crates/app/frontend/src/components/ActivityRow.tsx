import { useCallback, useRef, useSyncExternalStore } from "react";
import Spinner from "./Spinner";
import { rowLine, type RowLine } from "../lib/activity";
import { activityStore } from "../lib/activityStore";
import { everySecond, nowMs } from "../lib/time";
import { useDock } from "../hooks/useDock";

const noSubscribe = () => () => {};

function Icon({ icon }: { icon: RowLine["icon"] }) {
  if (icon === "spinner") return <Spinner size="sm" className="shrink-0" />;
  const box = "inline-flex h-3.5 w-3.5 shrink-0 items-center justify-center";
  if (icon === "still") {
    return (
      <span className={box} aria-hidden>
        <span data-activity-still className="h-1.5 w-1.5 rounded-full bg-[var(--color-system)]" />
      </span>
    );
  }
  return (
    <span className={box} aria-hidden>
      {icon === "done" ? "✓" : null}
    </span>
  );
}

/** The phrase, with a retry's countdown drawn as a clock where it sits in the words. */
function Phrase({ line }: { line: RowLine }) {
  const at = line.countdown === null ? -1 : line.phrase.indexOf(line.countdown);
  if (at < 0) return <>{line.phrase}</>;
  return (
    <>
      {line.phrase.slice(0, at)}
      <span data-activity-countdown data-clock className="tabular-nums">
        {line.countdown}
      </span>
      {line.phrase.slice(at + (line.countdown ?? "").length)}
    </>
  );
}

/** The activity slot's line: what Claude is doing and for how long, or how the last turn ended. */
export default function ActivityRow() {
  const { sessionId, chat } = useDock();
  const read = useCallback(() => activityStore.get(sessionId), [sessionId]);
  const subscribe = useCallback((l: () => void) => activityStore.subscribe(sessionId, l), [sessionId]);
  const activity = useSyncExternalStore(subscribe, read, read);
  const line = rowLine(activity, chat.state.host, chat.state.run, nowMs());
  const ticks = line !== null && (line.stepTime !== null || line.turnTime !== null || line.countdown !== null);
  const beats = useRef(0);
  const onBeat = useCallback(
    (listener: () => void) =>
      everySecond(() => {
        beats.current++;
        listener();
      }),
    [],
  );
  useSyncExternalStore(ticks ? onBeat : noSubscribe, () => beats.current, () => beats.current);
  if (!line) return null;

  const figure = (text: string | null, attr: string, fit: string) =>
    text === null ? null : (
      <span {...{ [attr]: "" }} className={`whitespace-pre ${fit}`}>
        {" · "}
        {text}
      </span>
    );
  const ended = line.step === "done" || line.step === "stopped" || line.step === "failed";
  const words = [line.phrase, line.tokens, line.cause, line.stepTime, line.background].filter((w) => w !== null).join(" · ");
  return (
    <div
      data-activity
      data-activity-step={line.step}
      data-activity-icon={line.icon}
      data-activity-turn-since={activity?.turnSince ?? undefined}
      data-activity-step-since={activity?.stepSince ?? undefined}
      title={line.turnTime ? `${words} · ${line.turnTime}` : words}
      className="flex min-w-0 flex-1 items-center gap-2"
    >
      <Icon icon={line.icon} />
      <span className="flex min-w-0 items-center">
        <span className={`truncate ${ended ? "" : "text-[var(--color-text)]"}`}>
          <Phrase line={line} />
        </span>
        {figure(line.tokens, "data-activity-tokens", "shrink-0 @max-[30rem]:hidden")}
        {figure(line.cause, "data-activity-cause", "shrink-0 @max-[30rem]:hidden")}
        {line.stepTime !== null && (
          <span data-clock className="shrink-0 whitespace-pre">
            {" · "}
            <span data-activity-step-time data-clock className="tabular-nums">
              {line.stepTime}
            </span>
          </span>
        )}
        {figure(line.background, "data-activity-background", "min-w-0 truncate")}
      </span>
      {line.turnTime !== null && (
        <span data-activity-turn-time data-clock className="ml-auto shrink-0 tabular-nums">
          {line.turnTime}
        </span>
      )}
    </div>
  );
}
