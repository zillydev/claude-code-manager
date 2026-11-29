import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { Check } from "lucide-react";
import Button from "./atoms/Button";
import { FOUR_ROWS, roomAbove } from "./SlashMenu";
import { menuItemClass } from "./Dropdown";
import { useEscape } from "../lib/escStack";
import { effortOn, effortShown, GLYPH, LEVELS, visibleCount } from "../lib/model";
import { modelStore, useModel, useModelMenu } from "../lib/modelStore";
import type { Effort } from "../lib/control";

// The model menu in the dock's `menu` slot: numbered models, the effort under them, a keys line. It is driven from the
// box, which keeps the page's focus.

const LABEL: Record<Effort, string> = { low: "low", medium: "medium", high: "high", xhigh: "xhigh", max: "max" };
export const SESSION_BUTTON_ID = "chat-model-session";

const keep = (e: React.MouseEvent) => e.preventDefault();

export default function ModelMenu({
  sessionId,
  running,
  taRef,
}: {
  sessionId: string;
  /** Claude is working: a change applies from its next step. */
  running: boolean;
  taRef: RefObject<HTMLTextAreaElement | null>;
}) {
  const menu = useModelMenu();
  const view = useModel(sessionId, null);
  const ref = useRef<HTMLDivElement | null>(null);
  const [room, setRoom] = useState<number | undefined>(undefined);
  // The pointer takes the highlight only once it has really moved: the first move after the menu opens or after a key
  // only records where it rests.
  const lastPos = useRef<string | null>(null);
  const open = menu !== null && menu.sessionId === sessionId;

  useEscape(() => modelStore.closeModelMenu(), open);

  useLayoutEffect(() => {
    const measure = () => ref.current && setRoom(Math.max(FOUR_ROWS, roomAbove(ref.current)));
    measure();
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, []);

  useEffect(() => {
    const onKey = () => void (lastPos.current = null);
    const onDown = (e: MouseEvent) => {
      const t = e.target instanceof Element ? e.target : null;
      if (t && (ref.current?.contains(t) || t.closest("[data-chat-model]"))) return;
      modelStore.closeModelMenu();
    };
    document.addEventListener("keydown", onKey, true);
    document.addEventListener("mousedown", onDown, true);
    return () => {
      document.removeEventListener("keydown", onKey, true);
      document.removeEventListener("mousedown", onDown, true);
    };
  }, []);

  const buttonFocused = open && menu.sessionButton;
  useEffect(() => {
    const ta = taRef.current;
    if (!ta) return;
    if (buttonFocused) ta.setAttribute("aria-activedescendant", SESSION_BUTTON_ID);
    else ta.removeAttribute("aria-activedescendant");
    return () => ta.removeAttribute("aria-activedescendant");
  }, [buttonFocused, taRef]);

  if (!open || !view) return null;
  const ctx = { pick: view.pick, applied: view.applied, defaults: view.defaults };
  const visible = visibleCount(menu.rows, menu.more);
  const hidden = menu.rows.length - visible;
  const onMore = hidden > 0 && menu.active === visible;
  const active = menu.active !== null && menu.active < visible ? menu.rows[menu.active] : null;
  const shownOf = (i: number) => effortOn(menu.rows[i], effortShown(menu.rows[i], i === menu.opened, menu.stepped, ctx.pick, ctx.applied, ctx.defaults));
  const shownLevel = active && menu.active !== null ? shownOf(menu.active) : null;
  const levels = active?.supportsEffort ? LEVELS.filter((l) => active.supportedEffortLevels.includes(l)) : [];
  // The max line keeps its place while any visible row shows max, so the menu's height never follows the highlight.
  const maxAnywhere = menu.rows.slice(0, visible).some((_, i) => shownOf(i) === "max");

  const pointer = (i: number) => (e: React.MouseEvent) => {
    const at = `${e.clientX},${e.clientY}`;
    if (lastPos.current === null || lastPos.current === at) {
      lastPos.current = at;
      return;
    }
    lastPos.current = at;
    if (menu.active !== i) modelStore.highlight(i);
  };

  const foot = "px-3 py-1.5 text-[11px] text-[var(--color-text-dim)]";
  const keysLines = [
    { on: !menu.sessionButton, text: "A number or Enter saves as your default for new sessions · Tab for this session only · ← / → effort · Esc to cancel" },
    { on: menu.sessionButton, text: "A number or Enter switches this session only · Tab to go back · Esc to cancel" },
  ];

  return (
    <div
      ref={ref}
      data-chat-menu="model"
      data-stepped={menu.stepped ?? undefined}
      onMouseDown={keep}
      className="flex flex-col overflow-hidden rounded-lg border border-[var(--color-border)] bg-[var(--color-surface)] shadow-lg"
      style={room === undefined ? undefined : { maxHeight: room }}
    >
      {view.models.length === 0 ? (
        <div className={foot}>Claude hasn't reported its models yet. Send a message, then try again.</div>
      ) : (
        <>
          <div className="min-h-0 overflow-y-auto">
            {menu.rows.slice(0, visible).map((row, i) => {
              const isActive = menu.active === i;
              return (
                <div
                  key={`${row.value}-${i}`}
                  role="menuitem"
                  tabIndex={-1}
                  data-model-row={row.value}
                  data-digit={i < 9 ? i + 1 : undefined}
                  data-custom={row.custom || undefined}
                  data-current={i === menu.opened || undefined}
                  data-active={isActive || undefined}
                  onMouseDown={keep}
                  onMouseMove={pointer(i)}
                  onClick={() => modelStore.clickRow(i, "default")}
                  className={`${menuItemClass} flex h-7 cursor-pointer items-center gap-2 ${isActive ? "bg-[var(--color-surface-hover)]" : ""}`}
                >
                  <span className="w-3 shrink-0 text-right font-mono text-[var(--color-text-dim)]">{i < 9 ? i + 1 : ""}</span>
                  <span className="shrink-0 text-[var(--color-text)]">{row.displayName}</span>
                  <span className="min-w-0 flex-1 truncate text-[var(--color-text-dim)]">{row.description}</span>
                  {isActive && (
                    <Button
                      id={SESSION_BUTTON_ID}
                      kind="secondary"
                      keyHint="Tab"
                      tabIndex={-1}
                      data-model-session=""
                      data-focused={menu.sessionButton || undefined}
                      title="Use for this session only, without changing your default"
                      onMouseDown={keep}
                      onClick={(e) => {
                        e.stopPropagation();
                        modelStore.clickRow(i, "session");
                      }}
                      className={`h-5 ${menu.sessionButton ? "ring-2 ring-[var(--color-accent)] text-[var(--color-text)]" : ""}`}
                    >
                      This session only
                    </Button>
                  )}
                  <span className="w-3 shrink-0 text-[var(--color-accent)]">{i === menu.opened && <Check size={12} />}</span>
                </div>
              );
            })}
            {hidden > 0 && (
              <div
                role="menuitem"
                tabIndex={-1}
                data-model-more=""
                data-active={onMore || undefined}
                onMouseDown={keep}
                onMouseMove={pointer(visible)}
                onClick={() => modelStore.more()}
                className={`${menuItemClass} h-7 cursor-pointer pl-8 text-[var(--color-text-dim)] ${onMore ? "bg-[var(--color-surface-hover)]" : ""}`}
              >
                More models ({hidden})
              </div>
            )}
          </div>
          <div className="border-t border-[var(--color-border)] text-[11px] text-[var(--color-text-dim)]">
            <div data-model-effort className="flex h-7 items-center gap-x-3 overflow-hidden whitespace-nowrap px-3">
              {!active ? (
                "Effort: highlight a model to see its levels"
              ) : levels.length === 0 ? (
                <span className="truncate">{active.displayName} has no effort setting</span>
              ) : (
                <>
                  <span>Effort</span>
                  {levels.map((l) => (
                    <span
                      key={l}
                      tabIndex={-1}
                      data-effort-level={l}
                      data-shown={l === shownLevel || undefined}
                      onMouseDown={keep}
                      onClick={() => modelStore.stepTo(l)}
                      className={`cursor-pointer ${l === shownLevel ? "text-[var(--color-text)]" : ""}`}
                    >
                      {GLYPH[l]} {LABEL[l]}
                    </span>
                  ))}
                  {shownLevel === null && <span className="min-w-0 truncate" title="Its default">Its default</span>}
                </>
              )}
            </div>
            {maxAnywhere && (
              <div
                {...(shownLevel === "max" ? { "data-model-max": "" } : { "data-model-max-room": "", "aria-hidden": true })}
                className={`px-3 pb-1.5 ${shownLevel === "max" ? "" : "invisible"}`}
              >
                Max can use far more tokens and time. It is never saved as a default, so it applies to this session only.
              </div>
            )}
          </div>
        </>
      )}
      {view.models.length > 0 && (
        <>
          {running && <div className={`border-t border-[var(--color-border)] ${foot}`}>Claude is working: a change applies from its next step.</div>}
          {/* Both lines share one cell, so the line is as tall as the longer whichever shows. */}
          <div className="grid border-t border-[var(--color-border)] px-3 py-1.5 text-xs text-[var(--color-text-dim)]">
            {keysLines.map(({ on, text }) => (
              <span key={text} className={`[grid-area:1/1] ${on ? "" : "invisible"}`} {...(on ? { "data-model-keys": "" } : { "aria-hidden": true })}>
                {text}
              </span>
            ))}
          </div>
        </>
      )}
    </div>
  );
}
