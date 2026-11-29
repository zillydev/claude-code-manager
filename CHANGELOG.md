# Changelog

What changed in each release, written for people using the app. Build-time detail (specs, plans, CI, refactors) is deliberately left out — the commit history has it.

> **Maintenance:** add entries under **Unreleased** on the feature branch, alongside the `FEATURES.md` update. At release time that heading becomes the version.

## Unreleased

**Removed**

- **The `session-surgery` and `session-harvest` skills, and the `surgery extract` / `surgery rewrite` commands, are gone.** Reading a session is now done with `session-read` and `ccm session`. A replacement for summarizing or pruning a stretch of a session will come separately.

**Added**

- **Messages from teammates, subagents and other sessions read as replies, not as your prompts.** In an agent team, a subagent run or a conversation between two sessions, each message another Claude session sends is a one-line `← sender` row, the counterpart of the `→ recipient` chip on SendMessage: the teammate's name in its team colour, or the subagent by what it was launched for, then what it said. A message too long for one line is cut off until you click it open to its full markdown, and ⌘F finds text inside it. The raw XML, JSON and trust boilerplate are gone, and the sidebar and session header no longer show such a message as your latest prompt or use it as the session's name. Global find matches what the row shows rather than the boilerplate.

- **Sessions are named by their generated title, with your latest prompt beneath.** A Claude Code session in the sidebar now shows the title Claude Code generated for it instead of whatever you typed last, so a session that ended with "merge" or "approved" is still recognisable. Your latest prompt sits dimmed underneath it, for both Claude Code and `agy` sessions, and the session header shows the same two lines and updates as you work. A `/rename` or a local alias still takes over the name. The sidebar's filter box also finds a session by its latest prompt.

- **Ask Claude what your sessions show across conversations.** New `ccm sessions` commands answer questions over every Claude Code session at once: which tool calls fail most and why, where you stopped the agent and what you said next, what you type again and again, what the agent asks you, which skills earn their place, where the tokens go, and how something was handled before. Counting questions run as saved reports or as SQL over a small set of views; `find` searches every session the way `ccm session find` searches one; `prompts` lists everything you typed with the end of the reply it answered. History that a fork or resume copied from another session is counted once. The `session-read` skill now covers these questions, and for the ones that need reading rather than counting it packs the sessions into reader-sized files and checks every quote a reader brings back against the turn it cites. Antigravity CLI sessions are included: every answer covers both CLIs, `--provider agy` or `--provider claude` narrows to one, and `--op shell` finds the shell commands of both whatever each calls its tool.

- **Antigravity CLI sessions show up beside your Claude Code ones.** Sessions from `agy` (`~/.gemini/antigravity-cli`) are listed in the sidebar and open as transcripts, with their titles, projects, token counts, fork links and status dots. A small glyph before the project name tells the two apart everywhere a session is listed, a provider filter beside the clock narrows the sidebar to one of them, and `provider:claude` / `provider:agy` does the same in global find. Their tool calls read like Claude Code's: edits as diffs, commands as shell snippets, a question as your answer, a subagent as its prompt and report. Global find, in-session find, bookmarks, tags, notes and the lineage tree work on them, and `ccm session` and the `session-read` skill read them by id. An open one updates as `agy` writes to it. Forking and deleting work on Claude Code sessions only.

- **Fork and delete Antigravity CLI sessions.** "Fork from here" works on an `agy` session's turns as it does on Claude Code's: the fork is a new `agy` conversation up to that turn, linked to its parent in the sidebar and the lineage tree, and `agy --conversation` resumes it. Any turn forks, even after a subagent was started, which `agy`'s own `/fork` refuses: the fork keeps the subagent's work as history, and can't send messages to the original's subagent. Deleting an `agy` session is permanent, because `agy` has no trash: the menu asks you to confirm a permanent delete, a mixed selection counts how many go for good, and the session also drops out of `agy`'s own `/resume` list. A session open in an `agy` process elsewhere is neither forked nor deleted, and the app tells you to close it first.

- **Run Antigravity CLI in the terminal tab.** `+ New` is now a split button: its menu starts a Claude Code or an `agy` session, and the button remembers the last one picked. A new `agy` tab becomes its conversation the moment you send the first prompt: the sidebar row, the transcript and its tags follow without restarting anything. An `agy` session opens in the terminal with `agy --conversation`, and its transcript updates live as it runs, including a backgrounded command's final output. Settings → Sessions → Antigravity (agy) chooses the execution mode, auto-approving tool permissions, the terminal sandbox and which `agy` to run. A session an `agy` outside the app has open asks before opening a second one on it, and a new tab that resumes a conversation another tab already runs says so and offers to close or switch. Closing a tab, a window or the app lets `agy` exit cleanly before stopping it.

- **Ask Claude about any past session.** A new `session-read` skill and `ccm session` commands let Claude answer questions about a session from its id, or about a stretch of one from two message ids, without loading the transcript. It sizes the session first, then reads only the turns, tool calls or search hits it needs. A session too long to read in one go is split into chunks, read by parallel readers and merged into one answer that names the turns it rests on. The command-line tool is also installed under the short name `ccm`.

- **Open the project you're filtering on in Zed.** When the sidebar's project filter is set to a project, a Zed logo beside it opens that project's folder in a new Zed window. When two projects share a name, it opens whichever folder you picked in the filter.

- **Sessions can skip even the protected permission prompts.** Settings → Sessions → "Skip even protected permission prompts" starts sessions in the app's terminal with `CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS=1`. In bypass permissions mode, Claude Code then stops asking about commands it can't rule out as dangerous, such as an `rm` of a path it can't check, so an overnight run doesn't stall on one. Setting the variable in your shell profile wasn't enough, because an app opened from the Dock or Finder never reads it.

- **Skill and task calls are readable.** A skill shows its arguments as text and its launch as one word. Every task call names its task by its subject, with a coloured status label where it has one; checking on or stopping a background task names the command or agent instead of an id, and its output reads as a one-line status over the output itself.

- **Workflow calls are readable.** A workflow's row names it by what it runs, opened it shows its script and arguments with syntax highlighting instead of one escaped line, and its launch notice is a single line with its run id.

- **Messages to agents and their finished reports are readable.** A message to a background agent shows which agent it went to, by the task you gave it, and reads as formatted text, with the reply notice cut to one line. When an agent finishes, its report reads as formatted text under a coloured status label, and characters like `&&` and `<` no longer show as `&amp;&amp;` and `&lt;`.

- **Subagent calls are readable.** A collapsed agent call shows its type, model and whether it runs in the background. Opened, its instructions read as formatted text instead of one long escaped string, and a background launch is a single line instead of a paragraph of notes meant for Claude.

- **Your answers to Claude's questions sit on your side of the transcript.** When Claude asks you a question with options, the whole question now shows on the right like your own messages, instead of inside a collapsed tool call: the question, every option, and the ones you picked or what you typed highlighted. It stays in Conversation mode, so scrolling a session shows every choice you made.

**Fixed**

- **A right-to-left session name keeps its first words in view in the sidebar and the session header.** An Arabic or Hebrew title or latest prompt too long for its sidebar row or the header was cut at its beginning, hiding what you typed first. It is now cut at its end, as the language reads.
- **A long tag can be taken off a session in its Tags… editor.** A tag name wider than the editor pushed its × out of the chip, where it could not be seen or clicked, and its suggestion chip ran past the editor's edge. A long name now ends in "…" (hover a chip for the whole name) and the × stays beside it, in the editor and on sidebar rows.
- **A new bookmark shows its snippet and time in the ⚑ tab straight away.** Bookmarking a second message in a session the ⚑ tab had already listed showed "(message not found)" until the app was reloaded.
- **A find result clicked while its session shows the Terminal tab lands on its message once you switch to Manager.** The transcript stayed where it was, or scrolled to the end, instead of showing the message.
- **A find result the transcript can't show says why when it opens its session.** Clicking a result on a branch the session rewound away from, or one hidden by the window's mode, opened another session without the notice saying so or its "Show this branch" / "Show in Default mode" button. The notice showed only for a result in the session already open.
- **A short session opened from a find result shows no "Scroll to latest" button.** Opening a session that fits the window from global find, or from any other jump to one of its messages, left the ↓ button showing with nothing to scroll to, including when the message was on a branch the session rewound away from.
- **A prompt that starts with `<` names the session.** A Claude Code session whose prompt began with a tag, like `<div> why is this misaligned?`, was listed as "(untitled)", or under an older prompt, in the sidebar and the session header. Such a prompt is now the session's name and latest prompt like any other; only Claude Code's own markup (local-command output, `!` shell output, task notifications, messages from other sessions) is still skipped, and a slash command still reads as `/name args`.
- **Global find rejects an impossible date instead of searching a different one.** `before:2026-13-45`, `after:2026-02-30` or `before:2026-11-01T25:99` show the inline date error, as `after:foo` does, rather than rolling over into a later date and searching on it.
- **A wide sidebar no longer crushes the session in a small window.** The sidebar gives way so the session keeps about 400 px, and grows back to the width you set when the window does. Dragging the sidebar wider stops at that limit too, and keeps the wider width you set for bigger windows.
- **Long tags no longer hide a session's name in global find.** A session with long tags showed only its tag chips in its `#` header, the last one cut off, and the results pane scrolled sideways. The tags now wrap onto their own lines under the session's name, as in the sidebar.
- **An `agy` session forks while `agy` is still running it.** Forking a session open in a Terminal tab (or anywhere else) used to stop with "currently open in an external Antigravity CLI process". The fork now copies the session as of its last saved state while `agy` keeps working. Delete still asks you to close the session first.
- **A forked Antigravity CLI session is named after its family, not its latest prompt.** `agy` never titles a fork made in the app, so a fork used to show whatever was typed in it, and the "from …" pill on its own fork showed that prompt too. A fork now takes its nearest titled ancestor's name, as a Claude Code fork already does, with its own latest prompt beneath. A "from …" pill, the lineage banner and the lineage tree also name the linked session by your alias when it has one.
- **An `agy` session resumed by Antigravity CLI 1.5.18 keeps its project, and forks cleanly.** 1.5.18 clears a resumed session's stored workspace, so the sidebar showed it under "(unknown)". It now reads the workspace from elsewhere in the session. A fork of such a session no longer carries a leftover id that still names the original session.
- **A session's header fits a narrow window.** With the sidebar open in a narrow window, the header's buttons ran off its right edge and over the project's name. They now move to a row under the session's name when there isn't room beside it.
- **Interrupting a prompt before Claude replied no longer shows a "context compacted" divider.** If you press Esc before any reply and send a prompt again, Claude Code starts the conversation over in the same file. The transcript drew that as a compaction. Only a real compaction draws the divider now, and the divider's count includes the messages from every tree since the last one.
- **Switching sessions could show the previous session's newest turn in the one you opened.** If the session you left was still being written, its last few lines could land at the bottom of the next session's transcript, and its model, token counts, duration and title could replace the next session's in the header. A window now shows updates only from the session it has open.

- **A Terminal tab could stick on "Starting claude…" while its claude was running.** When the tab came back to a claude that was already running, the tab waited for claude to draw, but claude had nothing new to draw. The tab now asks it to redraw, so its screen shows again.

- **Opening a second session's Terminal tab showed nothing.** After you had looked at one session, the Terminal tab of the next one you opened stayed blank instead of starting its CLI. It starts now.

- **The token totals above a transcript were about 2.7 times too high for output.** Claude Code writes one line per piece of a reply and repeats the whole reply's token usage on each, and every line was being added up. Each reply is now counted once.

- **Four sessions could not be opened.** A session that ran a workflow whose script had a multi-byte character at one exact position crashed the transcript and every `ccm session` command. It opens now.

- **Very long sessions open faster.** Working out which conversation each message belongs to took time that grew with the square of the session's length: on a 49 MB session it was most of three seconds, and is now a small fraction of one.

- **Reports that arrived while Claude was working no longer go missing.** When a background agent, workflow or command finished in the middle of Claude's turn, its notice was left out of the transcript, so the report looked as if it had never come back. About three in ten such notices were affected. They now show in place, like the ones that arrive between turns.

- **Typing in the find bar no longer freezes a big session.** The bar waits until you pause before it searches, so it looks for the phrase you meant instead of every match for its first letter or two. Press Enter to search straight away.

- **A session's or message's ⋯ menu stays open when you move the pointer off its row.** It used to vanish as soon as the pointer left the row and come back when you returned, so you had to keep the pointer on the row to reach an item.

- **`CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS` takes effect.** Claude Code ignores this variable once any plugin handles permission prompts, which the app's status plugin did, so a bypass-mode session started with it still stopped on dangerous `rm` commands. With the plugin gone (see Changed), the variable works.

- **Claude Code's `∴` thinking summaries show in the transcript.** The dim `∴` lines Claude Code 2.1.326 and later shows while it thinks were missing from transcripts. They now show as dim `∴` lines, as in the terminal, collapsed to one line like a tool call until you click one, and the other summaries' suffix reads `· summary`, as it does there.
- **Closing a session's terminal stops its "running" dot.** Closing the terminal tab or the window while Claude was working kept the session's dot pulsing, and `session-status.json` saying `running`, for up to three minutes after Claude had been stopped.
- **The sidebar's dots agree with the published session status.** A session you had never opened in the app could show an unread dot in the sidebar once its terminal reported that Claude was waiting, while `session-status.json` correctly left it alone. Two rarer cases also disagreed. The sidebar now follows the same rules.

**Changed**

- **`ccm --print` is gone.** `ccm sessions list` lists sessions in its place.

- **The app no longer adds a status plugin to Claude Code.** Sessions in the app's terminal report their own state through Claude Code 2.1.295 and later, which is exact, so the `ccm-status` plugin had nothing left to add there. If you installed it, remove it with `claude plugin uninstall ccm-status@claude-code-manager` and `claude plugin marketplace remove claude-code-manager`; sessions already running keep working until they restart. Sessions you run in another terminal or in Zed now read from their session file alone, so a question or permission prompt there shows as running until you answer it. The "Precise status via Claude Code hooks" switch is gone from Settings → Integrations, and Apple's command line tools are no longer needed.

## v0.1.5 — 2026-11-11

**Added**

- **Appearance modes.** A dropdown in a session's header, where Compact used to be, picks how much of the transcript the window shows: **Default** (tool calls collapsed, as before), **Conversation** (prose only, no tool calls), **Inputs** (tool inputs open, outputs collapsed), **Truncated** (everything open but cut to a few lines, with "show all") and **Everything** (all open, in full). ⌘⇧D steps through them. Each window keeps its own mode, and Settings picks the one new windows start in. Find still reaches into cut-off output and opens it. If you had Compact switched on, new windows start in Conversation.
- **Copy a message as an image.** "Copy as image" in a message's ⋯ menu, or on right-click, puts a picture of that message on the clipboard as it looks on screen, ready to paste into a chat or a note.
- **The effort each reply ran at.** Every reply now shows its reasoning effort next to the model, and the Details panel counts replies per effort. Sessions from Claude Code 2.1.226 on.
- **Previews for images Claude links by path.** When Claude writes a local image's path, as a markdown image or in backticks, the transcript shows the picture with its path and a copy button beside it, instead of a broken-image icon. Click it to enlarge. A file that has since been deleted says "image not found".
- **Claude reports its own status in the app's terminal.** With Claude Code 2.1.295 or later, a session running in the app's terminal tells the app directly when it is working, waiting on you, or done. A long silent tool call stays "running", a permission prompt reads as your turn the moment it appears, and Esc ends the turn at once.

**Fixed**

- **No more stray "context compacted" markers.** While a session was open and Claude ran several tools at once, dividers reading "context compacted · 0 messages above" appeared between ordinary replies and vanished when the session was reopened. Only a real compaction draws one now.
- **Every parallel tool call keeps its result.** When Claude ran several tools at once, reopening the session showed "(no result)" on all but the last of them.
- **Tool output keeps its terminal colours.** Output from commands that colour their text, such as test runners, showed raw codes like `[32m` and empty boxes. It now shows in colour, and find matches words the codes used to split.
- **Restart works on a session started in the app.** After closing such a session's terminal, for instance with Close idle, Restart failed with "Session ID … is already in use". It now resumes the conversation.
- **A new session appears in the Open tab straight away.** A session whose terminal was open but had not been sent a message was missing from the Open tab and its count. It is now listed as "New session".
- **Compact and Details no longer follow you between windows.** Toggling either in one window changed every window.
- **A long session title no longer squeezes the project name** onto two lines in the header; the title is cut short instead.
- **Switching sessions quickly no longer leaves work behind.** Leaving a session before its terminal had finished setting up left an event listener running for it.

**Changed**

- **The Open tab lists this window's sessions first**, under "This window" and "Other windows" headings when both have sessions.
- **Message headers are quieter.** A reply is headed by its model, effort and time; the words "user" and "assistant" are gone, since the layout already says which is which.

## v0.1.4 — 2026-09-21

**Added**

- **Delete several sessions at once.** ⌘-click sessions in the sidebar to pick them along with the one that's open, or ⇧-click to pick a run of them from it, then Delete from the bar that appears at the bottom — or right-click one of them. A plain click still just opens a session. Once they're gone the list scrolls back to where you started picking, instead of leaving you where the last click was. Sessions with Claude running in a terminal have it closed first, and if Claude is in the middle of a reply you're asked before anything stops. This applies to deleting a single session too.
- **Take a session's terminal from another window.** A session whose terminal runs in another window used to offer only "Switch to it". It now also offers **Open here instead**, which stops it there and starts it in this window. While Claude is working in it, the same dialog as ⌘W asks first; the other window is left showing `[process exited]` with Restart.

**Fixed**

- **Row menus open upward when there's no room below.** The ⋯ menu on a session near the bottom of the sidebar was cut off by the list's edge, so reaching Delete meant scrolling first. Menus now open on whichever side has room, and one too tall for either scrolls instead of being clipped.
- **An open session's token counts and duration keep up with it.** The context size, lifetime tokens, duration and event count above a transcript were worked out once, when you opened the session, and never again — so a session opened seconds after it started read "0 tokens" for as long as you watched it, while the sidebar showed the real number. They now grow as Claude writes, and start over after an auto-compaction, as they do when you reopen the session.
- **The project filter's group heading sits over its own projects.** Picking one of several projects sharing a name moved its heading to the top of the menu, where it sat over "All projects" and everything alphabetically before the group. The heading now stays with the directories it names, and a rule closes the group where it ends, so the projects after it read as their own.
- **A question you chatted about instead of answering says so.** Picking "Chat about this" on one of Claude's questions left its card looking unanswered, since Claude Code records it as a declined question rather than an answer; the card now ends with "Chat about this". A question dismissed with Esc reads "Dismissed without an answer".
- **Messages no longer appear twice.** Clicking another session while a large one was still loading left the window listening to the live tail twice, so from then on every new message showed up twice — in whichever session it displayed — until the app was restarted. And a message Claude wrote at the very moment a session opened could arrive twice too, or, if it was half-written, not at all. Now only the most recent open listens, and a session picks up exactly where its first read stopped.

**Changed**

- **Uses less memory.** Keeping the sessions list current while Claude is working no longer copies every session's cached details each time a session file changes, and a window no longer keeps a terminal alive for every session you've looked at, only for the one you're on and those where Claude is still running.
- **The Open tab's icon shows how many sessions are open.** A small count on its icon says how many sessions have Claude running in a terminal, turning green while Claude is working in any of them, so you can see it without switching tabs. The tooltip spells out both numbers.
- **Precise session status is on by default, as a Claude Code plugin.** Claude reports each session's state itself — a question or permission prompt shows as needing you the moment it appears — through a small `ccm-status` plugin the app adds to Claude Code, and a note in the sidebar says so. Turn it off in Settings or with `/plugin`, and it stays off. If you had switched it on before, its hooks move out of `~/.claude/settings.json` into the plugin. It needs Apple's command line tools, and uninstalling the app leaves nothing behind that errors.

## v0.1.3 — 2026-09-17

**Added**

- **Diffs for files a shell command changed.** When Claude edits files with a command — `sed`, a script, a heredoc — rather than its Edit tool, Claude Code now records what changed, and the transcript shows it: each file's diff appears after the command's output, highlighted like an Edit, and the collapsed call shows how many files and lines changed (`2 files +3 −1`). In-session find searches these diffs too. In these diffs and in Edit diffs, a changed line now also highlights the exact words that changed, so a one-word edit in a long paragraph stands out. Sessions from Claude Code 2.1.270 on.
- **A notice when a new version is out.** The app checks GitHub for a newer release now and then, and when there is one, the foot of the sidebar says so, with the command that upgrades it — `brew upgrade --cask claude-code-manager` — and a button to copy it. Click the version to read its release notes. Dismiss it with ✕ and it stays hidden until the next release; Settings → About keeps showing it.
- **An Open tab for running terminals.** A new sidebar tab (⌘4) lists every session with Claude running in a terminal, across all your windows, and which window each is in. Close one with ✕ — it asks first if Claude is mid-turn — or close all the idle ones at once.
- **Session links.** "Copy link" in a session's menu copies a `claude-code-manager://session/…` link; clicking it — say, in an Obsidian note — opens the app on that session, launching it if it isn't running and bringing forward the window that already has it. Links open the installed app, not a development build.
- **A warning before closing on running work.** Closing a window or quitting with Claude still working in one of its terminals now asks first, listing those sessions; closing it would stop them mid-turn. Idle terminals close as before, since their sessions resume from where they were. (Quitting from the Dock or logging out doesn't ask.)
- **A clear button in global find.** A ✕ in the search field clears the query and its results at once and leaves the cursor in the field, with the search options showing again.
- **Precise status via Claude Code hooks.** Opt-in, in Settings → Integrations: Claude itself now reports each session's state, so the sidebar and the published status file can say **needs you** the instant a question, permission prompt, or plan appears, and **your turn** within seconds of a reply finishing — no more waiting out the quiet-terminal hold. It installs a small relay into `~/.claude/settings.json` (your existing hooks are untouched; a one-time backup is kept, and switching off removes exactly what was added). Sessions started before toggling keep the inferred status.
- **An About section in Settings.** It shows the running build's version, and opens the repository, that version's release notes, and the issue tracker.

**Fixed**

- **Selecting text no longer closes a dialog.** Dragging to select text in the note editor — or in Settings, the tag editor or any other dialog — and letting go outside it closed the dialog, because the release counted as a click on the dimmed background. A dialog now closes only when the click both starts and ends on the background.
- **A fork opens as soon as you create it.** Forking stayed on the original session, and the new one — which keeps the forked message's timestamps — sorted among old sessions, far below where you were looking. Forking now opens the fork, and the sidebar scrolls to its row wherever it sorts.
- **A session's title is its latest prompt, not an out-of-date one.** The sidebar and title bar took the title from a record Claude Code writes only now and then, so it lagged a turn behind while Claude worked, and stuck on an older prompt for good when a session stopped before the next write — 45 of 300 recent sessions showed a stale one. The title now comes from the conversation itself, including prompts with images, `/commands`, `!` commands and messages queued while Claude works, and a finished background task can no longer become the title. The title bar also updates as you go, rather than only when the session is reopened.
- **A slow search can't overwrite a newer one.** Running a second search before the first finished could leave the first one's results on screen once it caught up; only the latest search's results are shown now.
- **Question cards show every answer.** A chosen option whose label contains a comma is highlighted again (Claude Code quotes such labels inside the answer sentence, and the card's parser stopped at the first quote), and an answer you typed instead of picking — including a notes-only answer — now appears as its own accented row under the question, rather than the card looking unanswered.
- **Pressing Esc before Claude's first token no longer leaves the session "running".** Claude Code writes no interrupt marker when there was nothing to interrupt, and no hook fires on Esc — so ccm now treats the Esc / Ctrl-C you press in its own terminal as the end of the turn.
- **Interrupting Claude while nothing was streaming no longer leaves the session "running".** Esc during a queued prompt or a task notification writes the interrupt marker without the message id the previous detection relied on — a third of all interrupts. The marker text itself now ends the turn.
- **A global-find result takes you to the message.** Clicking one often did nothing, for several unrelated reasons. Results included lines Claude Code writes as user messages but the transcript never shows — skill bodies, slash-command caveats, and a slash command's own stdout (`Set model to …`), which alone was 104 of 355 unreachable results on a real corpus — so there was nothing to scroll to; search now asks the same question the renderer does, and stops offering them. Slash-command, `!` shell and task-notification turns *are* shown but carried no anchor to scroll to (one subagent-heavy session had 180 unreachable task notifications); they do now. And a message on a branch the session rewound away from is in the file but on no screen: the transcript now says so and offers **Show this branch**, which re-renders the session along that path and scrolls to the message, with a banner back to the current branch. A message Compact mode is filtering still offers Show all.
- **A session waiting on a question shows as unread, not running.** Claude Code writes nothing to its session file while a question is on screen, and a live terminal only proves the process exists — so for a session ccm is running, the terminal itself now answers, by attribution: output that follows your own keystroke or a resize is the TUI answering *you* (browsing a question's options, typing, scrolling), while a real burst Claude wasn't asked for — a spinner tick, streamed text — is work. That moment of falling silent is also what dates the wait, since the file still ends on your own prompt: the session goes unread, the way a finished turn does, and clears when you look at it — including the session you have open, if its window is behind another or on a Space you're not on. A long build keeps its running indicator throughout.

**Changed**

- **⌘↵ saves a note, and reopening one puts the cursor at the end.** In a session's note editor, ⌘↵ saves and closes, like clicking Save, and the Save button shows the shortcut. Opening an existing note places the cursor after its last character, scrolled into view, ready to add to it.
- **A session reopens where you were reading.** Scroll up in a session, switch away — or quit — and it now comes back to the same message instead of jumping to the latest. A session you left at the bottom still opens at the latest, new turns included, and opening one from a search result, bookmark or fork still goes to that message. Positions hold across compact mode and window resizes, and the last 300 sessions are remembered.
- **A session reopens on the tab you left it on.** Switching away from a session you were using in its Terminal and coming back used to land in Manager; it now returns to the Terminal as long as claude is still running there. A session you left on Manager comes back to Manager, and one whose terminal has stopped opens in Manager rather than starting claude again. Remembered per window, until you quit.
- **Search options follow what you type, and `tool:` lists your tools.** The options list in global find used to vanish the moment you typed a letter; it now narrows to the operators that word could become (`to` → `tool:`, `link` → `has:link`) and picking one replaces the word. After `tool:` it lists every tool your sessions have called, most used first, matching anywhere in the name — so `run` finds `mcp__tabularis__run_query` without remembering the prefix.
- **Tool results show what the call did.** A search like `tool:Bash` or `tool:AskUserQuestion` returned a wall of identical "(tool: Bash)" cards. Each card now shows the call itself: the command it ran, the question it asked, the file it edited, the pattern it searched for. Bookmarked tool calls read the same way, and a collapsed tool call in the transcript names what it did instead of showing raw JSON. Long file paths keep their file name.
- **The find match you're on stands out.** It was the same amber as every other match, just darker, so it was hard to pick out; it is now a solid orange with its own text colour, and its mark in the scrollbar is orange too.
- **A global-find result shows you the text you searched for.** Opening a result used to land on the right message but leave you to find the words in it yourself — hard in a long reply. It now opens the find bar with your search, starting on the match inside that message, so the text is highlighted, scrolled into view, and every other match in the session is a ⌘G away. Your find-bar toggles are left as you set them.
- **`!` shell commands render as a terminal block.** Running `!cmd` in Claude Code wrote two messages showing raw `<bash-input>` / `<bash-stdout>` tags with HTML-escaped text (`&amp;` everywhere). They now merge into one block: the command on a `$` line with its output beneath, unescaped, stderr in red.
- **A long unbroken string no longer breaks the layout.** A message containing a long URL (or any token with nowhere to wrap) stretched its bubble past the pane instead of wrapping; find results could do the same in the sidebar.
- **Bash commands render as shell scripts.** Half of them are multi-line, and as JSON every newline arrived as a literal `\n` in one long string. The script now reads as lines, syntax-highlighted, with the description and timeout as `#` comments above it.
- **Questions render as question cards.** An `AskUserQuestion` call showed its raw JSON; it now reads as the question with its options listed, and the option you chose is highlighted.
- **File edits render as diffs.** `Edit`, `Write` and `MultiEdit` used to show their raw JSON input, with the before/after text collapsed onto one `\n`-escaped line; they now show `-`/`+` lines like the terminal does, syntax-highlighted, with the changed lines tinted. Other tools keep the JSON view.

## v0.1.2 — 2026-08-22

**Added**

- **Right-click context menus** on sessions and messages, so the actions behind the `⋯` menus are reachable where you're already pointing.

**Fixed**

- **Sessions no longer stick on "running."** Stopping a turn, cancelling one mid-flight, or waiting through a long tool call each left the green dot burning indefinitely; a session that went quiet without finishing also could never be marked read.
- **API errors render** in the transcript instead of leaving a blank gap where the reply should be.
- **The terminal finds `claude`** when your `PATH` is set in `.zshrc` rather than `.zprofile`.

## v0.1.1 — 2026-08-21

**Added**

- **Session status publishing** (opt-in, Settings → Integrations) — writes `session-status.json` to the config directory for other tools to read: which sessions are running, which want your attention, and which macOS window each one is running in. Built for status bars; the README documents the format.
- **Default project on launch** (Settings → Behavior) — the sidebar starts filtered to a project you pick, instead of showing everything.

**Changed**

- **The sidebar's project / tag / time filters are one consistent set of menus.** Project and tags gained type-to-filter over a scrolling list with arrow-key navigation, and the selected entry pins to the top; time moved behind a clock icon; a single ✕ clears everything. The old native dropdowns ignored the app's theme entirely.
- **The font pickers** in Settings use the same menus, and preview each font in its own face.
- **The selected session** in the sidebar is clearly marked — an accent tint and rail, rather than the same grey as hovering.
- **The tags button is always available**, instead of appearing only once a tag exists — which had hidden the one place tags can be created.

**Fixed**

- **A session's branch** now shows the branch it was last working on. It used to show the branch it *started* on, which for a long-lived session could be days out of date.
- **A reply that lands while you're on another Space** is treated as unread. Having the session open in a window you can't see counted as reading it.

**Install**

- **Homebrew** — `brew tap zillydev/tap && brew trust zillydev/tap && brew install --cask claude-code-manager`. Releases update the cask automatically.

## v0.1.0 — 2026-08-20

First release. A desktop app over the session files Claude Code writes:

- **Browse** every session across all projects, with live status dots for what's running or waiting on you, a rendered transcript (markdown, syntax highlighting, expandable tool calls, inline images), and a compact mode that collapses tool churn.
- **Search** — an in-session find bar (⌘F) with regex and match highlighting, and a Discord-style search across all sessions (⌘⇧F) with operators like `in:`, `from:`, `before:`, `tag:` and `is:bookmarked`.
- **Branch** — fork any message into a new resumable session, copied verbatim so nothing is lost, plus `session-surgery` for summarizing or pruning a range to reclaim context.
- **Organize** — tags, per-session aliases and notes, and message bookmarks, all stored separately from Claude's own files.
- **Continue** — a built-in terminal tab running the real `claude --resume`, one per session app-wide so two processes can't corrupt the same file.
- **Lineage** — fork and copy relationships detected and shown as an explorable tree.
