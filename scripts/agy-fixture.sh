#!/usr/bin/env bash
# Writes an Antigravity CLI root as agy 1.5.15 leaves one, and one conversation as 1.5.18 leaves a resumed one, for
# testing Agy sessions without the real root.
# Usage: scripts/agy-fixture.sh AGY_ROOT [CWD]   (prints "LABEL id" per conversation; no arguments lists them)
set -euo pipefail
CONVERSATIONS='  A        15 steps: a pasted image, an edit, a command cancelled with Esc (in the db only, so the transcript
           skips an index), a question, a background command the transcript leaves RUNNING, a subagent and its report
  B        prompt, one read_file, reply; no summary row and no title annotation
  F        fork of A at its edit result (step 2), then a prompt of its own
  Z        no steps yet
  R        resumed by agy 1.5.18: an empty metadata blob, a second trajectory, a summary row naming no workspace
  SUB      A'"'"'s subagent conversation, which is never a session of its own
  DESKTOP  a Desktop App summary row with no conversation db, likewise'
[[ $# -ge 1 ]] || { printf 'usage: %s AGY_ROOT [CWD]\n%s\n' "$0" "$CONVERSATIONS" >&2; exit 1; }

python3 -I -B - "$(cd "$(dirname "$0")" && pwd)" "$1" "${2:-/tmp/agy-fixture}" <<'PY'
import copy, json, os, sqlite3, struct, sys, uuid, zlib
from datetime import datetime, timedelta, timezone

sys.path.insert(0, sys.argv[1])
from agy_pb import file_uri, msg, packed

root, cwd = os.path.abspath(sys.argv[2]), sys.argv[3]
NS = uuid.UUID("a6f1c0de-7b1d-4c5e-9d2a-0a0a0a0a0a0a")
T0 = datetime(2026, 11, 20, 9, 0, tzinfo=timezone.utc)
IST = timezone(timedelta(hours=5, minutes=30))
PROJECT = "default-cli-project"
IDLE = "CASCADE_RUN_STATUS_IDLE"
ZERO_TIME = "0001-01-01 00:00:00+00:00"
# Stands in for the fields agy writes that nothing here reads; not UTF-8, as the real ones are not.
OPAQUE = bytes(range(0x80, 0x98))
URI = file_uri(cwd)
WORKSPACE = msg((1, URI), (2, URI), (3, msg((1, "fixture/agy-fixture"), (2, "git@github.com:fixture/agy-fixture.git"))), (4, "main"))
PREAMBLE = (
    "The following is a <SYSTEM_MESSAGE> not actually sent by the user. It is provided by the system as important "
    "information to pay attention to.\n\n<SYSTEM_MESSAGE>\n{}\n</SYSTEM_MESSAGE>"
)

CONVERSATION_SCHEMA = [
    'CREATE TABLE `trajectory_meta` (`trajectory_id` text,`cascade_id` text,`trajectory_type` integer,`source` integer,PRIMARY KEY (`trajectory_id`))',
    'CREATE TABLE `steps` (`idx` integer,`step_type` integer NOT NULL DEFAULT 0,`status` integer NOT NULL DEFAULT 0,`has_subtrajectory` numeric NOT NULL DEFAULT false,`metadata` blob,`error_details` blob,`permissions` blob,`task_details` blob,`render_info` blob,`step_payload` blob,`step_format` integer NOT NULL DEFAULT 0,PRIMARY KEY (`idx`))',
    'CREATE INDEX `idx_steps_status` ON `steps`(`status`)',
    'CREATE INDEX `idx_steps_step_type` ON `steps`(`step_type`)',
    'CREATE TABLE `gen_metadata` (`idx` integer,`data` blob,`size` integer NOT NULL DEFAULT 0,PRIMARY KEY (`idx`))',
    'CREATE TABLE `executor_metadata` (`idx` integer,`data` blob,PRIMARY KEY (`idx`))',
    'CREATE TABLE `parent_references` (`idx` integer,`data` blob,PRIMARY KEY (`idx`))',
    'CREATE TABLE `trajectory_metadata_blob` (`id` text DEFAULT "main",`data` blob,PRIMARY KEY (`id`))',
    'CREATE TABLE `battle_mode_infos` (`idx` integer,`data` blob,PRIMARY KEY (`idx`))',
]
SUMMARIES_SCHEMA = [
    'CREATE TABLE `conversation_summaries` (`conversation_id` text,`title` text NOT NULL DEFAULT "",`preview` text NOT NULL DEFAULT "",`step_count` integer NOT NULL DEFAULT 0,`last_modified_time` datetime NOT NULL,`workspace_uris` text NOT NULL,`status` text NOT NULL DEFAULT "",`source` text NOT NULL DEFAULT "",`project_id` text NOT NULL DEFAULT "",`agent_name` text NOT NULL DEFAULT "",`parent_conversation_id` text NOT NULL DEFAULT "",`nesting_depth` integer NOT NULL DEFAULT 0,`battle_id` text NOT NULL DEFAULT "",`winning_conversation_id` text NOT NULL DEFAULT "",`not_fully_idle` numeric NOT NULL DEFAULT false,`killed` numeric NOT NULL DEFAULT false,`last_user_input_time` datetime NOT NULL,`last_user_input_step_index` integer NOT NULL DEFAULT -1,`app_data_dir` text NOT NULL DEFAULT "",`raw_summary` blob,`group_id` text NOT NULL DEFAULT "",PRIMARY KEY (`conversation_id`))',
    'CREATE INDEX `idx_conversation_summaries_last_user_input_time` ON `conversation_summaries`(`last_user_input_time`)',
    'CREATE INDEX `idx_conversation_summaries_last_modified_time` ON `conversation_summaries`(`last_modified_time`)',
    'CREATE TABLE search_schema_version (\n\t\t\tversion INTEGER PRIMARY KEY\n\t\t)',
]
FTS_SCHEMA = (
    "CREATE VIRTUAL TABLE conversations_fts USING fts5(\n\t\t\tconversation_id UNINDEXED,\n\t\t\tchunk_index UNINDEXED,\n"
    "\t\t\tchunk_first_step UNINDEXED,\n\t\t\tchunk_last_step UNINDEXED,\n\t\t\tlast_modified_time UNINDEXED,\n"
    "\t\t\tstep_count UNINDEXED,\n\t\t\tlast_step_created_at UNINDEXED,\n\t\t\tarchived UNINDEXED,\n"
    "\t\t\tuser_step_byte_offsets UNINDEXED,\n\t\t\tagent_step_byte_offsets UNINDEXED,\n\t\t\ttitle,\n\t\t\tworkspace,\n"
    "\t\t\tproject,\n\t\t\tuser_body,\n\t\t\tagent_body,\n\t\t\ttokenize = 'unicode61 remove_diacritics 2',\n\t\t\tprefix = '1 2 3'\n\t\t)"
)
PARENTS_SCHEMA = "CREATE TABLE conversation_parents (conversation_id TEXT PRIMARY KEY, parent_id TEXT NOT NULL) WITHOUT ROWID"


def uid(key):
    return str(uuid.uuid5(NS, key))


sid = {label: uid("session-" + label) for label in ("A", "B", "F", "Z", "R", "SUB", "DESKTOP")}


def at(minutes, seconds=0):
    return T0 + timedelta(minutes=minutes, seconds=seconds, microseconds=250000)


def iso(t):
    return t.strftime("%Y-%m-%dT%H:%M:%SZ")


def local(t):
    return t.astimezone(IST).strftime("%Y-%m-%dT%H:%M:%S+05:30")


def stamp(t):
    return msg((1, int(t.timestamp())), (2, t.microsecond * 1000 or None))


def sql_time(t):
    # As Go prints them: a space for the T, and no trailing zeros in the fraction.
    fraction = f"{t.microsecond:06d}".rstrip("0")
    return t.strftime("%Y-%m-%d %H:%M:%S") + ("." + fraction if fraction else "") + "+00:00"


def compact(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"))


def by_key(value):
    """agy writes a call's arguments with their keys sorted, at every depth."""
    if isinstance(value, dict):
        return {k: by_key(value[k]) for k in sorted(value)}
    if isinstance(value, list):
        return [by_key(v) for v in value]
    return value


def headed(t, done, text, times=1):
    return f"Created At: {local(t)}\nCompleted At: {local(done)}\n" * times + text


def write(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data if isinstance(data, bytes) else data.encode())


def write_db(path, page_size, version, schema, fill):
    for suffix in ("", "-wal", "-shm"):
        if os.path.exists(path + suffix):
            os.remove(path + suffix)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    con = sqlite3.connect(path)
    con.execute(f"PRAGMA page_size = {page_size}")
    con.execute("PRAGMA journal_mode = WAL")
    for statement in schema:
        con.execute(statement)
    fill(con)
    con.execute(f"PRAGMA user_version = {version}")
    con.commit()
    con.close()
    # agy leaves an empty -wal and a 32 KiB -shm beside every db it has opened.
    write(path + "-wal", b"")
    write(path + "-shm", bytes(32768))


def png():
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    pixel = zlib.compress(b"\x00\xd9\x77\x57")
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0)) + chunk(b"IDAT", pixel) + chunk(b"IEND", b"")


class Conversation:
    def __init__(self, label, created):
        self.label, self.id, self.created = label, sid[label], created
        self.trajectory, self.meta, self.executor = uid("trajectory-" + label), uid("meta-" + label), uid("executor-" + label)
        self.rows, self.lines, self.gens, self.parents, self.notes = [], [], [], [], []
        # Resumed by agy 1.5.18, which names the workspace only in each executor's config.
        self.resumed = False
        # Calls the newest planner step still waits on, oldest first.
        self.open = []
        self.last = created

    def brain(self, *parts):
        return os.path.join(root, "brain", self.id, *parts)

    def call_id(self, planner, k):
        return "call_" + str(uuid.uuid5(NS, f"call-{self.label}-{planner}-{k}").int % 10**20).zfill(20)

    def add(self, step_type, status, t, source, field, body, kind, rest, *, shown="DONE", done=None, call=None, usage=None, has_sub=0):
        """One step. `status` is the db's, `shown` the transcript's; a step with no `shown` has no transcript line."""
        idx = len(self.rows)
        done = done or t + timedelta(seconds=1)
        model = source == "MODEL"
        metadata = msg(
            (1, stamp(t)),
            (3, {"MODEL": 2, "USER_EXPLICIT": 4, "SYSTEM": 5}[source]),
            (4, msg((1, call[0]), (2, call[1]), (3, compact(call[2]))) if call else None),
            (6, stamp(t) if model else None),
            (7, stamp(done) if model else None),
            (8, stamp(done) if source != "USER_EXPLICIT" else None),
            (9, usage),
            (11, 1532 if model else None),
            (12, self.executor),
            (20, msg((1, self.trajectory), (2, idx or None), (4, self.id))),
            (26, msg((1, msg((1, status), (2, stamp(done)))))),
            (32, stamp(done) if source != "USER_EXPLICIT" else None),
            (35, uuid.uuid5(NS, f"step-{self.label}-{idx}").hex),
        )
        payload = msg((1, step_type), (4, status), (5, metadata), (field, body))
        self.rows.append((idx, step_type, status, has_sub, metadata, payload))
        if shown:
            self.lines.append({"step_index": idx, "source": source, "type": kind, "status": shown, "created_at": iso(t), **rest})
        self.last = max(self.last, t)
        return idx

    def user(self, t, text, settings=None, media=()):
        content = f"<USER_REQUEST>\n{text}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: {local(t)}.\n</ADDITIONAL_METADATA>"
        if settings:
            content += f"\n<USER_SETTINGS_CHANGE>\n{settings}\n</USER_SETTINGS_CHANGE>"
        rest = {"content": content}
        if media:
            rest["media"] = list(media)
        return self.add(14, 3, t, "USER_EXPLICIT", 19, msg((2, text), (3, msg((1, text))), (4, "")), "USER_INPUT", rest)

    def planner(self, t, tokens, *, thinking=None, content=None, calls=(), model="gemini-4-neon-high"):
        idx = len(self.rows)
        used, cached, out = tokens
        calls = [(name, by_key(args)) for name, args in calls]
        ids = [self.call_id(idx, k) for k in range(len(calls))]
        response = uuid.uuid5(NS, f"response-{self.label}-{idx}").hex[:23]
        usage = msg((1, 1532), (2, used), (3, out), (5, cached or None), (6, 24), (7, response))
        body = msg(
            (1, content),
            (3, thinking),
            (6, response),
            *[(7, msg((1, i), (2, name), (3, compact(args)))) for i, (name, args) in zip(ids, calls)],
            (8, content),
            (15, response),
        )
        rest = {"model": model, "input_tokens": used, "cache_read_tokens": cached, "output_tokens": out}
        if content is not None:
            rest["content"] = content
        if thinking is not None:
            rest["thinking"] = thinking
        if calls:
            rest["tool_calls"] = [{"name": name, "args": args} for name, args in calls]
        self.add(15, 3, t, "MODEL", 20, body, "PLANNER_RESPONSE", rest, usage=usage)
        self.gens.append([idx])
        self.open = list(zip(ids, calls))
        return idx

    def result(self, t, content, *, stored=None, done=None, shown="DONE", status=3, step_type=132, kind="GENERIC", has_sub=0):
        """The next open call's result: `content` is what the transcript shows, `stored` what the db keeps when that differs."""
        call, (name, args) = self.open.pop(0)
        arguments = [(1, msg((1, k), (2, v if isinstance(v, str) else compact(v)))) for k, v in args.items()]
        body = msg(*arguments, (2, msg((1, content if stored is None else stored))))
        idx = self.add(step_type, status, t, "MODEL", 140, body, kind, {"content": content}, shown=shown, done=done, call=(call, name, args), has_sub=has_sub)
        self.gens[-1].append(idx)
        return idx

    def system(self, t, body, kind=None):
        return self.add(101, 3, t, "SYSTEM", 114, msg((1, body), (3, kind)), "SYSTEM_MESSAGE", {"content": PREAMBLE.format(body)})

    def message(self, t, sender, text):
        self.notes.append({
            "id": uid(f"message-{self.label}-{len(self.notes)}"), "recipient": self.id, "sender": sender,
            "priority": "MESSAGE_PRIORITY_HIGH", "timestamp": t.strftime("%Y-%m-%dT%H:%M:%S.%fZ"), "hideFromUser": False,
            "content": text,
        })
        return self.system(t, f"[Message] timestamp={iso(t)} sender={sender} priority=MESSAGE_PRIORITY_HIGH content={text}")

    def metadata_blob(self):
        if self.resumed:
            return b""
        return msg((1, WORKSPACE), (2, stamp(self.created)), (3, self.meta), (6, self.id), (7, URI), (15, OPAQUE), (18, PROJECT))

    def summary_blob(self, title, modified, last_input):
        steps, workspace = len(self.rows), None if self.resumed else WORKSPACE
        return msg(
            (1, title or None), (2, steps or None), (3, stamp(modified) if steps else None), (4, self.trajectory), (5, 1),
            (7, stamp(self.created)), (9, workspace), (10, stamp(last_input) if last_input else None),
            (15, msg((1, title)) if title else b""), (16, 0 if steps else None),
            (17, None if self.resumed else msg((1, WORKSPACE), (2, stamp(self.created)), (3, self.meta), (6, self.id), (7, URI), (18, PROJECT))),
            (22, 4), (28, 4 if steps else None),
        )

    def write(self):
        db = os.path.join(root, "conversations", self.id + ".db")

        def fill(con):
            con.execute("INSERT INTO trajectory_meta VALUES (?, ?, 4, 17)", (self.trajectory, self.id))
            if self.resumed:
                con.execute("INSERT INTO trajectory_meta VALUES (?, ?, 0, 0)", (uid("resumed-" + self.label), self.id))
            con.executemany("INSERT INTO steps (idx, step_type, status, has_subtrajectory, metadata, step_payload) VALUES (?, ?, ?, ?, ?, ?)", self.rows)
            for i, steps in enumerate(self.gens):
                data = msg((2, packed(steps)), (4, self.executor), (8, OPAQUE), (1, msg((1, 1532))))
                con.execute("INSERT INTO gen_metadata (idx, data) VALUES (?, ?)", (i, data))
            if self.rows:
                data = msg((1, 4), (2, len(self.gens)), (3, len(self.rows) - 1), (9, self.executor), (10, msg((1, msg((1, 1532))), (12, URI))), (11, OPAQUE))
                con.execute("INSERT INTO executor_metadata VALUES (0, ?)", (data,))
            con.executemany("INSERT INTO parent_references VALUES (?, ?)", list(enumerate(self.parents)))
            con.execute("INSERT INTO trajectory_metadata_blob VALUES ('main', ?)", (self.metadata_blob(),))

        write_db(db, 32768, 1, CONVERSATION_SCHEMA, fill)
        dated = [db, db + "-wal"]
        for folder in (".user_uploaded", "scratch"):
            os.makedirs(self.brain(folder), exist_ok=True)
        if self.lines:
            # transcript.jsonl is the short form: each argument as its JSON text.
            short = copy.deepcopy(self.lines)
            for line in short:
                for call in line.get("tool_calls", ()):
                    call["args"] = {k: compact(v) for k, v in call["args"].items()}
            logs = self.brain(".system_generated", "logs")
            for name, lines in (("transcript_full", self.lines), ("transcript", short)):
                text = "".join(compact(line) + "\n" for line in lines)
                for path in (os.path.join(logs, name + ".jsonl"), os.path.join(logs, "chunks", name, "00000000.jsonl")):
                    write(path, text)
                    dated.append(path)
        for note in self.notes:
            write(self.brain(".system_generated", "messages", note["id"] + ".json"), compact(note))
        if self.notes:
            write(self.brain(".system_generated", "messages", "read.json"), compact({note["id"]: True for note in self.notes}))
        # The sidebar orders by these, so they follow the conversation's last step, not the fixture's run.
        for path in dated:
            os.utime(path, (self.last.timestamp(), self.last.timestamp()))


# ---- B: the plainest session ----
b = Conversation("B", at(0))
b_prompt = "List the files in src and tell me what the parser module does in one line"
b.user(at(0, 5), b_prompt)
b.planner(at(0, 7), (9000, 0, 60), thinking="A directory listing first, then the module itself.", calls=[("read_file", {"Path": f"{cwd}/src/parser.rs"})])
b.result(at(0, 9), headed(at(0, 9), at(0, 10), "Showing lines 1-3 of 3\n1: pub fn parse(input: &str) -> Result<(), Error> {\n2:     loop {}\n3: }", times=2))
b.planner(at(0, 12), (300, 9100, 40), content="`src/parser.rs` holds the only module: `parse` loops over its input and never returns.")

# ---- Z: opened, nothing typed ----
z = Conversation("Z", at(60))

# ---- A: every shape a transcript has to carry ----
a = Conversation("A", at(120))
image = a.brain(".user_uploaded", "pasted_image_0.png")
a_prompt = "Fix the parser so empty input no longer hangs"
a.user(
    at(120),
    a_prompt,
    settings="The user changed setting `Model Selection` from None to Gemini 4 Neon (High). No need to comment on this change if the user doesn't ask about it.",
    media=[image],
)
a.planner(
    at(120, 1),
    (12000, 0, 310),
    thinking="The loop never checks for an empty input.\n\n\nReturn early before entering it, then run the parser tests.",
    calls=[
        ("edit_file", {"Path": f"{cwd}/src/parser.rs", "Target": "    loop {}", "Replacement": "    if input.is_empty() {\n        return Ok(());\n    }\n    loop {}"}),
        ("run_command", {"CommandLine": "cargo test parser", "toolSummary": "Run the parser tests"}),
    ],
)
FORK_AT = a.result(at(120, 4), headed(at(120, 4), at(120, 5), f"The file {cwd}/src/parser.rs was edited: 1 line replaced by 4.", times=2))
# Esc while the tests ran: agy records the cancelled step in the db and writes no transcript line for it.
a.result(at(120, 6), "", stored=f"Created At: {local(at(120, 6))}\n", shown=None, status=6)
a.user(at(130), "Skip the tests for now. Which fix should we keep?")
options = ["Return early on empty input", "Switch to a streaming parser"]
a.planner(
    at(130, 1),
    (900, 12300, 120),
    thinking="Two candidate fixes: the user should choose.",
    calls=[("ask_question", {"questions": [{"question": "Which fix should we keep?", "options": options, "is_multi_select": False}]})],
)
a.result(at(130, 20), headed(at(130, 20), at(130, 20), f"A1: {options[0]}"))
a.planner(
    at(130, 21),
    (700, 13300, 150),
    thinking="Keep the early return and make sure the release build still passes.",
    calls=[("run_command", {"CommandLine": "cargo build --release", "WaitMsBeforeAsync": 500, "toolSummary": "Build in the background"})],
)
TASK = len(a.rows)
output = a.brain(".system_generated", "steps", str(TASK), "output.txt")
finished = headed(at(130, 22), at(132), f"Command exited with code 0.\n\nCommand output:\n   Compiling parser v0.1.0 ({cwd})\n    Finished `release` profile [optimized] target(s) in 1m 36s\n")
# The transcript keeps the line as written when the command went to the background; the db and output.txt get the end.
a.result(
    at(130, 22),
    f"Created At: {local(at(130, 22))}\nThe command is still running in the background as task-{TASK}. Its output is saved to {output}",
    stored=f"{finished}\nThe full output is saved to {output}",
    done=at(132),
    shown="RUNNING",
)
a.message(at(132), f"{a.id}/task-{TASK}", "Command finished with exit code 0.")
a.planner(
    at(132, 1),
    (600, 14200, 200),
    thinking="The build passed. A second opinion on the streaming option is still worth having.",
    calls=[("invoke_subagent", {"TypeName": "research", "Role": "Researcher", "Prompt": "Survey streaming parser crates and report the trade-offs.", "Description": "Research streaming parsers"})],
)
SPAWN = a.result(
    at(132, 2),
    headed(at(132, 2), at(132, 3), f"Started subagent Researcher. Conversation ID: {sid['SUB']}"),
    step_type=127,
    kind="INVOKE_SUBAGENT",
    has_sub=1,
)
report = "## Streaming parser survey\n\n- **nom**: mature, zero-copy, steeper to read\n- **winnow**: nom's successor, clearer errors\n\nRecommendation: keep the early return; a streaming parser is not needed for this input size."
a.message(at(137, 30), sid["SUB"], report)
a.system(at(137, 31), "Reminder: work efficiently. In this turn, issue in parallel every independent search, read and edit or write you need next.", kind="work_efficiently_reminder")
a.planner(at(140), (4200, 20000, 260), content=f"The early return is in place in [parser.rs]({URI}/src/parser.rs#L2-L4) and the release build passed. The Researcher's survey agrees: no streaming parser is needed here.")

# ---- F: A forked at its edit result, as agy's own /fork records one ----
f = Conversation("F", at(125))
f.rows = [row for row in a.rows if row[0] <= FORK_AT]
f.lines = copy.deepcopy([line for line in a.lines if line["step_index"] <= FORK_AT])
f.gens = [[i for i in a.gens[0] if i <= FORK_AT]]
f.parents = [msg((1, a.trajectory), (2, FORK_AT), (3, 4), (4, 132), (5, 2), (6, a.id))]
f_prompt = "Try a streaming parser instead of the early return"
f.user(at(125, 10), f_prompt)
f.planner(at(125, 12), (500, 12400, 90), content="A streaming parser would read tokens as they arrive, so an empty input ends the stream instead of hanging.")

# ---- SUB: what A's invoke_subagent started ----
sub = Conversation("SUB", at(132, 2))
sub.parents = [msg((1, a.trajectory), (2, SPAWN), (3, 4), (4, 127), (5, 1), (6, a.id))]
sub.user(at(132, 3), "Survey streaming parser crates and report the trade-offs.")
sub.planner(at(137, 29), (3000, 0, 400), content=report, model="gemini-4-neon-low")

# ---- R: started by 1.5.17, then resumed by 1.5.18 ----
r = Conversation("R", at(180))
r.resumed = True
r_prompt = "Plan the lexer rewrite before we touch the parser again"
r.user(at(180, 5), r_prompt)
r.planner(at(180, 9), (6000, 0, 80), content="Split tokenising out of `parse` first, so the parser only ever sees whole tokens.")

for conversation in (a, b, f, z, r, sub):
    conversation.write()

write(image, png())
write(output, finished)
manifest = {"conversationId": sub.id, "subagentDescriptor": {"role": "Researcher", "typeName": "research"}, "spawnStepIndex": SPAWN}
write(a.brain(".system_generated", "subagents", sub.id + ".json"), compact(manifest))
write(os.path.join(root, "annotations", a.id + ".pbtxt"), 'title:"Fix Parser Hang On Empty Input"')
for conversation in (a, b, f, z, r):
    write(os.path.join(root, "presence", conversation.id + ".lock"), b"")

# ---- What agy keeps about every conversation at once ----
# (conversation, title, last modified, last prompt, parent, depth, agent name). B has no row: agy has not summarised it.
listed = [
    (a, "Fix Parser Hang On Empty Input", a.last + timedelta(seconds=5), at(130), "", 0, ""),
    (f, "Try A Streaming Parser", f.last + timedelta(seconds=5), at(125, 10), "", 0, ""),
    (z, "", None, None, "", 0, ""),
    (r, "Plan The Lexer Rewrite", r.last + timedelta(seconds=5), at(180, 5), "", 0, ""),
    (sub, "Survey Streaming Parser Crates", sub.last + timedelta(seconds=1), at(132, 3), a.id, 1, "Researcher"),
]
prompts = {a.id: a_prompt, f.id: f_prompt, r.id: r_prompt, sub.id: "Survey streaming parser crates and report the trade-offs."}


def fill_summaries(con):
    con.execute("INSERT INTO search_schema_version VALUES (3)")
    try:
        con.execute(FTS_SCHEMA)
        fts = True
    except sqlite3.OperationalError:
        fts = False
    con.execute(PARENTS_SCHEMA)
    insert = "INSERT INTO conversation_summaries VALUES (?, ?, ?, ?, ?, ?, ?, '', ?, ?, ?, ?, '', '', 0, 0, ?, -1, ?, ?, '')"
    uris = json.dumps([URI])
    for c, title, modified, prompted, parent, depth, agent in listed:
        steps = len(c.rows)
        times = (sql_time(modified) if modified else ZERO_TIME, sql_time(prompted) if prompted else ZERO_TIME)
        raw = c.summary_blob(title, modified, prompted)
        # 1.5.18 overwrites a resumed conversation's row without its workspace or project.
        where, project = ("", "") if c.resumed else (uris, PROJECT)
        con.execute(insert, (c.id, title, title, steps, times[0], where, IDLE, project, agent, parent, depth, times[1], "antigravity-cli", raw))
        if parent:
            con.execute("INSERT INTO conversation_parents VALUES (?, ?)", (c.id, parent))
        if fts and steps:
            nanos = int(modified.timestamp()) * 10**9
            head = (c.id, -1, 0, 0, nanos, steps, nanos, 0, "", "", title, os.path.basename(cwd), "CLI Project", "", "")
            body = (c.id, 0, 0, steps - 1, 0, 0, 0, 0, "[[0,0]]", "[[1,0]]", "", "", "", prompts[c.id], title)
            con.executemany("INSERT INTO conversations_fts VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)", [head, body])
    # The Desktop App's summaries are imported beside the CLI's own: a row, and never a conversation db.
    desktop = (sid["DESKTOP"], "Sketch The Onboarding Flow", "sketch the onboarding flow for new accounts", 12, sql_time(at(-30)), uris, "", uid("project-desktop"), "", "", 0, ZERO_TIME, "antigravity", None)
    con.execute(insert, desktop)


write_db(os.path.join(root, "conversation_summaries.db"), 4096, 3, SUMMARIES_SCHEMA, fill_summaries)
write(os.path.join(root, "jetbox_summaries_proto.pb"), msg(*[(1, msg((1, c.id), (2, c.summary_blob(t, m, p)))) for c, t, m, p, *_ in listed]))

cached = {}
for c, title, modified, prompted, *_ in listed:
    updated = (modified or c.created).strftime("%Y-%m-%dT%H:%M:%S.%fZ")
    cached[c.id] = {
        "summary": {
            "ID": c.id, "Title": title, "Preview": prompts.get(c.id, ""), "NumSteps": len(c.rows), "Loaded": True, "UpdatedAt": updated,
            "WorkspaceURIs": [URI], "AppDataDir": "antigravity-cli", "ProjectID": PROJECT, "AgentName": "", "GroupID": "",
            "Internal": False, "Cloud": False, "CloudProject": {"ID": "", "Name": ""}, "PermissionPreset": 0, "AgentMode": 0,
        },
        "is_internal": False,
        "last_modified_time": local(modified or c.created),
    }
write(os.path.join(root, "cache", "conversation_metadata.json"), json.dumps({"conversations": cached}, indent=2))
write(os.path.join(root, "cache", "last_conversations.json"), json.dumps({cwd: a.id}))
typed = [(at(0, 5), b_prompt), (at(120), a_prompt), (at(125, 10), f_prompt), (at(130), "Skip the tests for now. Which fix should we keep?")]
write(os.path.join(root, "history.jsonl"), "".join(compact({"display": text, "timestamp": int(t.timestamp() * 1000), "workspace": cwd}) + "\n" for t, text in typed))

for label in ("A", "B", "F", "Z", "R", "SUB", "DESKTOP"):
    print(label, sid[label])
PY
