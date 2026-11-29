import { memo } from "react";
import { joinLive, type LiveTurnInput } from "../lib/liveTurn";
import { turnKeys } from "../lib/jumpTarget";
import { turnDraws } from "../lib/appearance";
import { useWindowView } from "../hooks/useWindowView";
import { Turn } from "./Transcript";

const noop = () => {};
const NONE: ReadonlySet<string> = new Set();

/** The stream as the transcript's turns, for a session the transcript does not show yet (the start screen). */
export const LiveTurns = memo(function LiveTurns({ live, waiting = NONE }: { live: LiveTurnInput; waiting?: ReadonlySet<string> }) {
  const { mode, modeSeq } = useWindowView();
  const { tail } = joinLive([], live);
  const keys = turnKeys(tail);
  return (
    <div className="space-y-4">
      {tail.map((turn, i) => (
        <div key={keys[i]} className={turnDraws(turn, mode, waiting) ? undefined : "hidden"}>
          <Turn
            turn={turn}
            turnIndex={i}
            onFork={noop}
            bookmarked={false}
            onToggleBookmark={noop}
            forkPending={false}
            imageCopy={null}
            onCopyImage={noop}
            revealedKeys={NONE}
            mode={mode}
            modeSeq={modeSeq}
            waiting={waiting}
          />
        </div>
      ))}
    </div>
  );
});
