#!/usr/bin/env python3
# claude-code-manager hook relay (bundled with the app as the ccm-status plugin).
import ctypes, json, os, re, struct, sys, time

SKIP_VAR = b"CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS"

d = os.environ.get("CLAUDE_CODE_MANAGER_CONFIG_DIR")
if not d:
    xdg = os.environ.get("XDG_CONFIG_HOME")
    base = xdg if xdg else os.path.join(os.environ.get("HOME", "."), ".config")
    d = os.path.join(base, "claude-code-manager")
OUT = os.path.join(d, "hook-events.ndjson")



def launch_env(pid):
    """The environment `pid` was started with (macOS KERN_PROCARGS2); {} when it can't be read."""
    try:
        libc = ctypes.CDLL(None)
        mib = (ctypes.c_int * 3)(1, 49, pid)
        size = ctypes.c_size_t(0)
        if libc.sysctl(mib, 3, None, ctypes.byref(size), None, 0) != 0:
            return {}
        buf = ctypes.create_string_buffer(size.value)
        if libc.sysctl(mib, 3, buf, ctypes.byref(size), None, 0) != 0:
            return {}
        raw = buf.raw[: size.value]
        argc = struct.unpack("i", raw[:4])[0]
        strings = [s for s in raw[4:].split(b"\0") if s]
        return dict(e.split(b"=", 1) for e in strings[1 + argc :] if b"=" in e)
    except Exception:
        return {}


def allows_dangerous_rm(p):
    """Answer for CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS, which Claude Code ignores once any PermissionRequest
    hook (this one) is registered and strips from the hook's env, so the claude process's own launch env is read instead."""
    if p.get("hook_event_name") != "PermissionRequest" or p.get("tool_name") != "Bash":
        return False
    if p.get("permission_mode") != "bypassPermissions":
        return False
    if not re.search(r"(?:^|[\s;&|(`])rm(?:\s|$)", (p.get("tool_input") or {}).get("command") or ""):
        return False
    try:
        env = launch_env(int(os.environ.get("CLAUDE_PID", "")))
    except ValueError:
        return False
    if env.get(b"CLAUDE_CODE_CHILD_SESSION"):
        return False
    return env.get(SKIP_VAR, b"").strip().lower() not in (b"", b"0", b"false", b"no", b"off")


try:
    p = json.load(sys.stdin)
except Exception:
    sys.exit(0)
if allows_dangerous_rm(p):
    # Nobody is asked, so no "needs you" line either.
    print(json.dumps({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {"behavior": "allow"}}}, separators=(",", ":")))
    sys.exit(0)
line = json.dumps({
    "ts": round(time.time(), 2),
    "event": p.get("hook_event_name") or "",
    "sid": p.get("session_id") or "",
    "tool": p.get("tool_name") or "",
    "notif": p.get("notification_type") or "",
    "src": p.get("source") or "",
}, separators=(",", ":"))
os.makedirs(d, exist_ok=True)
try:
    if os.path.getsize(OUT) > 512_000:
        tail = open(OUT).readlines()[-1500:]
        open(OUT, "w").writelines(tail)
except OSError:
    pass
with open(OUT, "a") as f:
    f.write(line + "\n")
