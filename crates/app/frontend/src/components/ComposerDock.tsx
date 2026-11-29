import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore, type Dispatch, type KeyboardEvent, type SetStateAction } from "react";
import Composer, { isRunning, type Answering, type ComposerBlocked, type Refusal } from "./Composer";
import Notice, { NoticeDetail } from "./atoms/Notice";
import PermissionCard from "./PermissionCard";
import QuestionCard from "./QuestionCard";
import QueueTray from "./QueueTray";
import ActivityRow from "./ActivityRow";
import ErrorNotice from "./ErrorNotice";
import ModelChip from "./ModelChip";
import ModelMenu from "./ModelMenu";
import { useSlashMenu } from "./SlashMenu";
import { isBehind, type ChatRequest, type ChatState } from "../lib/chat";
import { queueStore } from "../lib/chatStore";
import { useCommandList } from "../lib/commandList";
import { handleMenuKey, menuSession, openKind, useOpenMenu } from "../lib/dockMenu";
import { takeAll } from "../lib/queue";
import { queueKey, type QueueKeyAction } from "../lib/queueKeys";
import { imeKey } from "../lib/chatKeys";
import type { DockInfo } from "../lib/dock";
import { drafts } from "../lib/drafts";
import {
  answering as answeringWords,
  boxEdited,
  earlyDraftLine,
  initialCard,
  sendFailure,
  stepCard,
  type CardInput,
  type CardOutcome,
  type CardState,
} from "../lib/requestCard";
import { requestCards } from "../lib/requestCards";
import { requestKey, type BoxKey } from "../lib/requestKeys";
import { composerHandle, DockContext, type DockContextValue, type SubmitOptions } from "../hooks/useDock";
import type { ChatHandle } from "../hooks/useChat";

/** While an answer is on its way, an Enter in the box waits for it: Claude can drop the request before the call that
 *  sent it returns, and the box still holds the text that was sent. */
export function pendingKey(e: BoxKey, pending: boolean): boolean {
  return pending && e.key === "Enter" && !e.metaKey && !e.altKey && !e.shiftKey;
}

/** One step of `onKeyFirst`: true when it took the key. */
export type KeyStep = (e: BoxKey) => boolean;

/** The dock's one key interception point, for a keydown in the box: the open menu, then the request, then the queue.
 *  A step that takes the key stops it, so the box's own keys never see it. Nothing is taken mid-IME. */
export function onKeyFirst(
  e: BoxKey & { preventDefault: () => void; stopPropagation: () => void },
  steps: readonly KeyStep[],
): boolean {
  if (imeKey(e)) return false;
  for (const step of steps) {
    if (step(e)) {
      e.preventDefault();
      e.stopPropagation();
      return true;
    }
  }
  return false;
}

/** The queue's step of `onKeyFirst`, read at the key: ↑ takes back, ⌃Enter sends now (`lib/queueKeys.ts`). */
export function queueStep(d: { boxText: () => string; state: () => ChatState; running: () => boolean; act: (a: QueueKeyAction) => void }): KeyStep {
  return (e) => {
    const state = d.state();
    const queued = state.prompts.filter((p) => isBehind(p) && p.state === "queued").length;
    const act = queueKey(e, { empty: d.boxText().trim() === "" }, { running: d.running(), queued, request: state.requests.length > 0 });
    if (act === null) return false;
    d.act(act);
    return true;
  };
}

/** What a step of the card does to the world around it. */
export interface CardDeps {
  request: ChatRequest;
  /** The card's state, while its request is up. */
  card: () => CardState | undefined;
  setCard: (s: CardState) => void;
  boxText: () => string;
  setBox: (text: string) => void;
  refuse: (r: Refusal | null) => void;
  answer: (answers: Record<string, string>) => Promise<true | string>;
  dismiss: (reason: string | null) => Promise<true | string>;
  /** An outcome is on its way (true) or has landed (false). */
  pending?: (on: boolean) => void;
}

/** Steps the card with `input` and carries out what the step says: a refusal, the box emptied, an outcome sent. The
 *  box empties after an outcome only once Claude has it, and only if it still holds what was sent. */
export function runCard(d: CardDeps, input: CardInput): boolean {
  const before = d.card() ?? initialCard(d.request, d.boxText(), Infinity);
  const step = stepCard(d.request, before, input);
  d.setCard(step.state);
  if (step.refusal) d.refuse({ text: step.refusal });
  const kept = before.typed[before.part];
  const ownRow = d.request.kind === "question" ? d.request.questions[before.part]?.options.length : undefined;
  const took = input.kind === "click" ? input.row : input.kind === "key" && input.key === "Enter" ? before.hi : undefined;
  // The part's own-answer row taken while the box still holds the words the card put back: they went into the card.
  const cleared = step.clearBox || (kept !== undefined && took === ownRow && step.state.part !== before.part && d.boxText().trim() === kept.trim());
  if (cleared) d.setBox("");
  // A part answered in words, come back to with an empty box, puts its words back there.
  const back = step.state.typed[step.state.part];
  if (step.state.part !== before.part && back !== undefined && !cleared && d.boxText().trim() === "") d.setBox(back);
  if (step.outcome) void send(d, step.outcome, input.kind === "box" ? input.text : null);
  return step.handled;
}

async function send(d: CardDeps, outcome: CardOutcome, sent: string | null): Promise<void> {
  d.pending?.(true);
  const r =
    outcome.kind === "deny" ? await d.dismiss(outcome.reason) : await d.answer(outcome.kind === "answer" ? outcome.answers : {});
  d.pending?.(false);
  if (r === true) {
    if (sent !== null && d.boxText() === sent) d.setBox("");
    return;
  }
  // A request gone meanwhile has no card to put back.
  const card = d.card();
  if (card) d.setCard(stepCard(d.request, card, { kind: "failed" }).state);
  d.refuse(sendFailure(r));
}

const noSubscribe = () => () => {};
const noop = () => {};

/** Everything under the transcript, top to bottom: notices, the request card, tasks, the queue, the activity row and
 *  the composer card. Each later piece mounts its component in its slot here. */
export default function ComposerDock({
  chat,
  sessionId,
  draftKey = sessionId,
  info,
  history,
  blocked,
  cwd = null,
  active = true,
  onCardShown,
  onShowTerminal = noop,
  refusal,
  onRefused,
}: {
  chat: ChatHandle;
  sessionId: string;
  draftKey?: string;
  info: DockInfo;
  history: readonly string[];
  blocked: ComposerBlocked | null;
  /** The session's folder, which a permission's file path is shown relative to. */
  cwd?: string | null;
  /** The window shows this session's Manager view. */
  active?: boolean;
  /** A card was shown (it arrived, its session was opened or shown, the page reloaded): the box may take the keyboard. */
  onCardShown?: (box: HTMLTextAreaElement | null) => void;
  /** Shows the Terminal tab. */
  onShowTerminal?: () => void;
  /** The notice slot's one refusal entry, kept per session by the pane (`useChatDock`); held here when not given. */
  refusal?: Refusal | null;
  onRefused?: Dispatch<SetStateAction<Refusal | null>>;
}) {
  const taRef = useRef<HTMLTextAreaElement | null>(null);
  const [ownRefusal, setOwnRefusal] = useState<Refusal | null>(null);
  const refused = onRefused ? (refusal ?? null) : ownRefusal;
  const setRefused = onRefused ?? setOwnRefusal;
  const [floor, setFloor] = useState(0);
  const [queueFloor, setQueueFloor] = useState(0);
  const pending = useRef(false);
  const shownSession = useRef(sessionId);
  shownSession.current = sessionId;
  // A line about a request goes with it.
  const requestLine = useRef<Refusal | null>(null);
  const refuseForRequest = useCallback((r: Refusal | null) => {
    requestLine.current = r;
    setRefused(r);
  }, [setRefused]);
  const submitRef = useRef<((opts?: SubmitOptions) => void) | null>(null);
  const composer = useMemo(() => composerHandle(() => taRef.current, () => submitRef.current), []);
  // Texts Claude gives back go into this box while it shows the session.
  useEffect(() => (blocked ? undefined : queueStore.showBox(sessionId, composer)), [sessionId, composer, blocked]);
  const ctx = useMemo<DockContextValue>(
    () => ({ sessionId, chat, info, composer, showTerminal: onShowTerminal }),
    [sessionId, chat, info, composer, onShowTerminal],
  );
  const commands = useCommandList(sessionId, cwd);
  // A menu belongs to the session it was opened in.
  useEffect(() => {
    menuSession(sessionId);
    return () => menuSession(null);
  }, [sessionId]);

  // Hosted elsewhere, the request belongs to the host that asked.
  const request = blocked ? undefined : chat.state.requests[0];
  const requestId = request?.requestId;
  const error = chat.state.error;

  const readText = () => drafts.text(draftKey);
  const text = useSyncExternalStore((l) => drafts.subscribe(draftKey, l), readText, readText);
  const readCard = () => (requestId ? requestCards.get(requestId) : undefined);
  const stored = useSyncExternalStore(requestId ? (l) => requestCards.subscribe(requestId, l) : noSubscribe, readCard, readCard);
  // Until the dock marks it shown, a card takes no input that sends.
  const fresh = useMemo(() => (request ? initialCard(request, drafts.text(draftKey), Infinity) : undefined), [request, draftKey]);
  const card = stored ?? fresh;

  // Shown: it arrived, its session was opened or shown, or the page reloaded. The same moment focus may move to the box.
  useEffect(() => {
    if (!request || !active) return;
    const s = requestCards.get(request.requestId) ?? initialCard(request, drafts.text(draftKey), 0);
    requestCards.set(sessionId, { ...s, shownAt: performance.now() });
    onCardShown?.(taRef.current);
  }, [requestId, sessionId, active]);

  useEffect(() => {
    const line = requestLine.current;
    requestLine.current = null;
    if (line) setRefused((r) => (r === line ? null : r));
  }, [requestId, setRefused]);

  // Every edit of the box: emptying it ends an early draft.
  useEffect(() => {
    if (!requestId) return;
    return drafts.subscribe(draftKey, () => {
      const s = requestCards.get(requestId);
      if (s) requestCards.set(sessionId, boxEdited(s, drafts.text(draftKey)));
    });
  }, [requestId, draftKey, sessionId]);

  const deps = useMemo<CardDeps | null>(
    () =>
      request
        ? {
            request,
            card: () => requestCards.get(request.requestId),
            setCard: (s) => requestCards.set(sessionId, s),
            boxText: () => drafts.text(draftKey),
            setBox: (t) => drafts.set(draftKey, t),
            // A late answer's line belongs under the box of the session that sent it.
            refuse: (r) => {
              if (shownSession.current === sessionId) refuseForRequest(r);
            },
            answer: chat.answer,
            dismiss: chat.dismiss,
            pending: (on) => void (pending.current = on),
          }
        : null,
    [request, sessionId, draftKey, chat.answer, chat.dismiss, refuseForRequest],
  );
  const step = useCallback((input: CardInput) => (deps ? runCard(deps, input) : false), [deps]);

  const confirming = !!request && refused?.text === earlyDraftLine(request);
  const steps = useMemo<KeyStep[]>(
    () => [
      handleMenuKey,
      (e) => {
        if (pendingKey(e, pending.current)) return true;
        if (!deps) return false;
        // Read at the key: a menu closed by an earlier step of this event reads as closed.
        const r = requestKey(e, { text: drafts.text(draftKey), menuOpen: openKind() !== null, confirming }, deps.request);
        if (r === null) return false;
        if (r === "swallow") return true;
        if ("refusal" in r) {
          refuseForRequest({ text: r.refusal });
          return true;
        }
        return runCard(deps, r);
      },
      queueStep({
        boxText: () => drafts.text(draftKey),
        state: () => chat.state,
        running: () => isRunning(chat),
        act: (a) => {
          if (a === "take-back") void queueStore.takeBack(sessionId, takeAll(chat.state.prompts, queueStore.get(sessionId)), { toBox: true });
          else if (a === "send-now") void queueStore.sendNow(sessionId);
          else if (a === "submit-send-now") composer.submit({ sendNow: true });
          else if (a === "submit") composer.submit();
        },
      }),
    ],
    [deps, draftKey, confirming, refuseForRequest, chat, sessionId, composer],
  );

  const onKeyDownCapture = (e: KeyboardEvent<HTMLDivElement>) => {
    if (!(e.target instanceof HTMLTextAreaElement) || e.target !== taRef.current) return;
    onKeyFirst(
      {
        key: e.key,
        code: e.code,
        metaKey: e.metaKey,
        ctrlKey: e.ctrlKey,
        altKey: e.altKey,
        shiftKey: e.shiftKey,
        isComposing: e.nativeEvent.isComposing,
        keyCode: e.keyCode,
        timeStamp: e.timeStamp,
        repeat: e.repeat,
        preventDefault: () => e.preventDefault(),
        stopPropagation: () => e.stopPropagation(),
      },
      steps,
    );
  };

  const slash = useSlashMenu({
    draftKey,
    taRef,
    commands,
    composer,
    text,
    answering: !!request,
    running: () => isRunning(chat),
  });

  const refusalActions = (r: Refusal) =>
    (r.actions ?? []).map((a) =>
      a === "send-anyway"
        ? { label: "Send anyway", onClick: () => composer.submit({ anyway: true }), data: { "data-chat-refusal-action": a } }
        : { label: "Go to Terminal", onClick: onShowTerminal, data: { "data-chat-refusal-action": a } },
    );

  const menuKind = useOpenMenu();
  const focusBox = useCallback(() => taRef.current?.focus({ preventScroll: true }), []);
  const answering = useMemo<Answering | null>(() => {
    if (!request || !card) return null;
    return { ...answeringWords(request, card, text), submit: (t, at) => void step({ kind: "box", text: t, confirming, at }) };
  }, [request, card, text, step, confirming]);

  return (
    <DockContext.Provider value={ctx}>
      <div data-chat-dock onKeyDownCapture={onKeyDownCapture} className="chat-dock chat-col chat-dock-col flex shrink-0 flex-col gap-1 px-4 pb-2 pt-1">
        <div data-chat-slot="notice" className="flex shrink-0 flex-col gap-1">
          {!blocked && <ErrorNotice />}
          {refused && (
            <Notice tone="warning" title={refused.title} actions={refusalActions(refused)} data-chat-refusal>
              {refused.text}
            </Notice>
          )}
          {error && (
            <Notice tone="error" data-chat-error>
              {error.text}
              {error.detail && <NoticeDetail text={error.detail} data-chat-error-detail />}
            </Notice>
          )}
        </div>
        <div data-chat-slot="request" className="flex max-h-[50cqh] shrink-[1000] flex-col" style={{ minHeight: request ? floor : undefined }}>
          {request?.kind === "question" && card && (
            <QuestionCard key={request.requestId} request={request} state={card} boxText={text} onStep={step} onFloor={setFloor} />
          )}
          {request?.kind === "permission" && card && (
            <PermissionCard key={request.requestId} request={request} state={card} boxText={text} onStep={step} onFloor={setFloor} cwd={cwd} />
          )}
        </div>
        <div data-chat-slot="tasks" className="min-h-0 shrink-[100] overflow-y-auto" />
        <div data-chat-slot="queue" className="min-h-0 shrink-[10] overflow-y-auto" style={{ minHeight: request ? queueFloor : undefined }}>
          {!blocked && <QueueTray onFloor={setQueueFloor} />}
        </div>
        <div data-chat-slot="activity" className="flex h-6 shrink-0 items-center gap-2 px-1 text-xs text-[var(--color-text-dim)]">
          {!blocked && <ActivityRow />}
        </div>
        <Composer
          chat={chat}
          sessionId={sessionId}
          draftKey={draftKey}
          info={info}
          history={history}
          blocked={blocked}
          taRef={taRef}
          onRefused={setRefused}
          answering={answering}
          menu={menuKind === "model" ? <ModelMenu sessionId={sessionId} running={isRunning(chat)} taRef={taRef} /> : slash.menu}
          chip={<ModelChip sessionId={sessionId} cwd={cwd} onOpen={focusBox} />}
          ghost={slash.ghost}
          commands={commands}
          onEdit={slash.onEdit}
          submitRef={submitRef}
        />
      </div>
    </DockContext.Provider>
  );
}
