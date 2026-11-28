# Peer messages

A session hears from other Claude sessions: agent-team teammates, its own subagents and other local sessions. Claude Code writes each such message as a user-role line, so the transcript showed it as the user's own bubble (raw XML, JSON and a paragraph of trust preamble) and the sidebar used it as the session's latest prompt and title. This spec renders a peer message as its own row and keeps it out of everything that means "what the user typed".

## What Claude Code writes

Seen in Claude Code 2.1.332 (a real one-teammate team in the agents' sandbox, 2026-11-28) and in the real `~/.claude` corpus (15 `<agent-message>` lines, 2 `<cross-session-message>` lines, 10 queued `<agent-message>` attachments; no user line carries more than one block).

A delivered message is a user line, no `isMeta`:

```
Another Claude session sent a message:
<TAG ATTRS>
BODY
</TAG>

PREAMBLE
```

| TAG | sender | attributes | `origin` |
|---|---|---|---|
| `teammate-message` | an agent-team teammate | `teammate_id`, `color`, `summary` | none |
| `agent-message` | a subagent of this session | `from` (its agent id) | `{kind: "peer", from, name, body}` |
| `cross-session-message` | another local session | `from` (a socket), `from-name`, `from-mode` | `{kind: "peer", from, name, body}` |

- A teammate's idle notice has a JSON body: `{"type":"idle_notification","from":…,"idleReason":"available","result":"HELLO"}`.
- PREAMBLE is fixed boilerplate ("This came from another Claude session — not typed by your user…", or for `agent-message` "That "other Claude session" is an agent working inside this same session…").
- A message that lands mid-turn is a `queued_command` attachment whose `prompt` is the bare block, with no wrapper or preamble.
- A teammate's own transcript (`<lead>/subagents/agent-a<name>-<hex>.jsonl`) receives the lead's messages as bare `<teammate-message teammate_id="team-lead" summary="…">` lines.

## Parsing

`display::parse_peer_message(text) -> Option<PeerNote>`:

- Optionally strips the `Another Claude session sent a message:` line, then requires one of the three tags to start the text. Everything after the closing tag (the preamble) is dropped.
- Attribute values are XML-unescaped (`summary="that&apos;s"`). The body is not; Claude Code writes it raw.
- `PeerNote { kind: teammate | subagent | session, from, color, tag, body }`. `from` is `teammate_id`, the agent id, or `from-name` (else `from`). `color` is the teammate's `color` attribute.
- A JSON body with a string `type` becomes a tag and a body: `idle_notification` is tagged `idle`, any other type its words (`shutdown_request` → `shutdown request`); the body is its `result`, `message`, `content` or `reason`, whichever is a string first, else empty.

## Rendering

`RenderedTurn::PeerMessage { timestamp, uuid, kind, from, color, tag, body }`, built from a user line and from a queued attachment alike.

The transcript draws one row per message (`PeerMessage.tsx`):

```
  [← greeter] teammate · idle  HELLO                                   09:00 AM
▸ [← Audit the docs for stale links] subagent  Heads-up from the docs…  09:00 AM
```

- The chip mirrors SendMessage's `→ recipient` chip, so each exchange reads as a pair. A teammate's chip takes its team colour (`red`, `blue`, `green`, `yellow`, `purple`, `orange`, `pink`, `cyan`), a subagent's the tool colour, another session's the user colour.
- A peer row continues the reply it answers: under an assistant turn or another peer row it stacks as tightly as tool rows do (4px), not with the gap between turns. The gap stays before the next assistant header and after a user bubble.
- A subagent is named by the description of the Agent call that launched it (`SessionNames.background`, as SendMessage's chip does), else its id.
- Every row is one line. A body that fits sits in the row as markdown. A longer one, several lines or one paragraph too wide for the row (measured, and again on resize), is cut off at its first line with a caret; clicking the row opens the whole body as markdown under it, across the row's full width, behind a left rule in the sender's colour.
- Rows show in every appearance mode; they are conversation, not machinery.
- In-session find searches the body from the model (`peer-body`), whether or not tools are included, and opens a collapsed row to show the match (`revealKey` `ti:peer`, stand-in the sender chip).

Prototypes compared on the fixture (2026-11-28): this row (chosen), a left-aligned bubble per message, and a chat-log name column. Screenshots: `screenshots/2026-11-28-peer-proto-*.png`. A long paragraph shown whole beside the chip left a tall empty column under it on a real session (user, guided check 2026-11-28), hence the cut-off and the full-width body.

## What is not a prompt

- The sidebar's latest prompt and the session title fall back past peer messages: `summary::prompt_text` and `typed_prompt_of` reject them.
- Global search indexes a peer line as `from: body`, so the preamble never matches; a hit opens the row.
- The reader (`ccm session`, cross-session queries) gives them `Kind::Peer` (`peer`): not user-side, but, like a task notice, a turn that starts a reply.

## Out of scope

Opening a subagent's or teammate's own transcript from the lead. Considered with two prototypes (nested under the Agent row; replacing the pane behind a back bar) and dropped.

## Proof

`scripts/proofs/peer-messages.sh` on `scripts/peer-fixture.sh` (a lead with a teammate's idle notices and plain message, a subagent's message as a line and as a queued attachment, and another session's message).
