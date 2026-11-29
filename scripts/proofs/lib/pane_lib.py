"""What scripts/pane and scripts/proofs/lib/chat-checks.sh share (docs/notes/chat-pane.md):
the rows diff, the pixel change, the cache key, crops, sheets, the known-faults reader and the page code the checks run.

As a command, for the shell checks:
  pane_lib.py page CALL                    run CALL in the copy's page with the pane's page code; print its JSON
  pane_lib.py expect FILE STATE[+MODE][@WxH] CHECK  a check's fault lines (stdin) against FILE: 0 when each line is
                                           a listed fault and each listed fault shows (a kept one need not), else 1
                                           naming what is new or gone
  pane_lib.py raw-json                     the live tool blocks drawn as raw JSON: exit 0, 1 with a line each, 2 on none
  pane_lib.py same A.json B.json A.png B.png   two captures of one transcript, its rows placed in its content, then
                                           its pixels: exit 0, or 1 with a line per change
"""

import difflib
import hashlib
import json
import math
import os
import re
import subprocess
import sys
from collections import namedtuple

from PIL import Image, ImageChops, ImageDraw, ImageFont

LIB = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(LIB)))
KNOWN_FAULTS = os.path.join(LIB, "known-faults")
CHECKS = {"covered", "still", "pinned", "chat_check_reload", "chat_check_no_raw_json"}
TOL = 1


def quote(key):
    return json.dumps(key if len(key) <= 40 else key[:40] + "…", ensure_ascii=False)


# --- Rows ---

def _box(item, content=False):
    return [round(v) for v in (item.get("content") or item["box"] if content else item["box"])]


def _shown(item, content):
    return content or item.get("inview", True)


def _items(doc, what):
    if what == "composer":
        return [doc["composer"]] if doc.get("composer") else []
    return list(doc.get({"row": "rows", "card": "cards", "float": "floats"}[what]) or [])


def _diff_items(what, a, b, content):
    """One change per item, in order: ("line", text, boxes) or ("move", item, dx, dy, boxes) for an item that only
    moved; boxes are the page boxes it had in view, before and after, so a change can be placed on the screen."""
    out = []
    sm = difflib.SequenceMatcher(None, [(i["kind"], i["key"]) for i in a], [(i["kind"], i["key"]) for i in b], autojunk=False)
    seen = lambda *items: [_box(i) for i in items if i and _shown(i, False)]

    def added(i):
        if _shown(i, content):
            x, y, w, h = _box(i, content)
            out.append(("line", f"added {what} {i['kind']} {quote(i['key'])} at {x},{y} {w}x{h}", seen(i)))
        else:
            out.append(("line", f"added {what} {i['kind']} {quote(i['key'])} out of view", []))

    def removed(i):
        out.append(("line", f"removed {what} {i['kind']} {quote(i['key'])}", seen(i)))

    def geometry(i0, i1):
        x0, y0, w0, h0 = _box(i0, content)
        x1, y1, w1, h1 = _box(i1, content)
        moved = abs(x1 - x0) > TOL or abs(y1 - y0) > TOL
        resized = abs(w1 - w0) > TOL or abs(h1 - h0) > TOL
        parts = []
        if moved:
            parts.append(f"moved by {x1 - x0:+d},{y1 - y0:+d}")
        if resized:
            parts.append(f"resized {w0}x{h0} -> {w1}x{h1}")
        return moved, resized, parts, (x1 - x0, y1 - y0)

    def pair(i0, i1):
        v0, v1 = _shown(i0, content), _shown(i1, content)
        if v0 != v1:
            out.append(("line", f"{what} {i1['kind']} {quote(i1['key'])} scrolled {'out of' if v0 else 'into'} view", seen(i0, i1)))
            return
        if not v0:
            return
        moved, resized, parts, (dx, dy) = geometry(i0, i1)
        if moved and not resized:
            out.append(("move", i1, dx, dy, seen(i0, i1)))
        elif parts:
            out.append(("line", f"{what} {i1['kind']} {quote(i1['key'])} {'; '.join(parts)}", seen(i0, i1)))

    for op, i1, i2, j1, j2 in sm.get_opcodes():
        if op == "equal":
            for i0, i1_ in zip(a[i1:i2], b[j1:j2]):
                pair(i0, i1_)
            continue
        olds, news = a[i1:i2], b[j1:j2]
        for n in range(max(len(olds), len(news))):
            o = olds[n] if n < len(olds) else None
            w = news[n] if n < len(news) else None
            if o and w and o["kind"] == w["kind"]:
                parts = geometry(o, w)[2] if _shown(o, content) and _shown(w, content) else []
                line = f"text of {what} {o['kind']} {quote(o['key'])} became {quote(w['key'])}"
                out.append(("line", "; ".join([line] + parts), seen(o, w)))
                continue
            if o:
                removed(o)
            if w:
                added(w)
    return out


def _collapse(what, changes):
    """A run of items that moved alike reads as one change, as when a row above them grew: (text, boxes)."""
    lines, run = [], []

    def flush():
        if len(run) == 1:
            _, i, dx, dy, boxes = run[0]
            lines.append((f"{what} {i['kind']} {quote(i['key'])} moved by {dx:+d},{dy:+d}", boxes))
        elif run:
            _, first, dx, dy, _ = run[0]
            last = run[-1][1]
            lines.append((f"{len(run)} {what}s moved by {dx:+d},{dy:+d}, from {first['kind']} {quote(first['key'])}"
                          f" to {last['kind']} {quote(last['key'])}", [b for c in run for b in c[4]]))
        run.clear()

    for c in changes:
        if c[0] == "move" and (not run or run[-1][2:4] == c[2:4]):
            run.append(c)
            continue
        flush()
        if c[0] == "move":
            run.append(c)
        else:
            lines.append((c[1], c[2]))
    flush()
    return lines


def rows_changes(before, after, content=False):
    """What changed between two rows documents (the contract's "Rows"): (line, page boxes in view) per change. With
    `content`, rows are placed where they sit in the transcript's content, in view or not; the rest stay on the page."""
    out = []
    for what in ("row", "card", "float", "composer"):
        out += _collapse(what, _diff_items(what, _items(before, what), _items(after, what), content and what == "row"))
    return out


def rows_diff(before, after, content=False):
    return [line for line, _ in rows_changes(before, after, content)]


def reach_status(rc, stderr):
    """A registry reach: "ok", "not-built" (exit 2 naming a scenario not built yet, or the app fault that blocks the
    state) or "failed", which every other exit is, the registry's own exit 2s on a copy that cannot get there among them."""
    if rc == 0:
        return "ok"
    return "not-built" if rc == 2 and ("needs scenario" in stderr or "needs app" in stderr) else "failed"


# --- Pixels and crops ---

def change_mask(a, b, tol=24):
    """255 where two same-sized images differ by more than `tol` in a channel."""
    diff = ImageChops.difference(a.convert("RGB"), b.convert("RGB"))
    mask = None
    for band in diff.split():
        m = band.point(lambda v: 255 if v > tol else 0)
        mask = m if mask is None else ImageChops.lighter(mask, m)
    return mask


def pixel_change(a, b, tol=24, min_px=16):
    """(changed, bbox of the pixels differing by more than `tol` in a channel, their count); -1 for another size."""
    if a.size != b.size:
        return True, (0, 0, max(a.size[0], b.size[0]), max(a.size[1], b.size[1])), -1
    mask = change_mask(a, b, tol)
    count = mask.histogram()[255]
    return count >= min_px, mask.getbbox() if count else None, count


def regions(mask, cell=16, gap=2):
    """The changed areas of a difference mask: cells of `cell` px holding a changed pixel, clustered when at most
    `gap` empty cells apart, as pixel bboxes, top to bottom."""
    W, H = mask.size
    small = mask.reduce(cell) if cell > 1 else mask
    gw, gh = small.size
    px = small.load()
    on = {(x, y) for y in range(gh) for x in range(gw) if px[x, y]}
    out = []
    while on:
        stack = [on.pop()]
        cluster = list(stack)
        while stack:
            cx, cy = stack.pop()
            reach = range(-gap - 1, gap + 2)
            near = [(cx + dx, cy + dy) for dx in reach for dy in reach if (cx + dx, cy + dy) in on]
            for c in near:
                on.discard(c)
            stack += near
            cluster += near
        xs, ys = [c[0] for c in cluster], [c[1] for c in cluster]
        out.append((min(xs) * cell, min(ys) * cell, min(W, (max(xs) + 1) * cell), min(H, (max(ys) + 1) * cell)))
    return sorted(out, key=lambda b: (b[1], b[0]))


def lines_in(region, changes, scale=2):
    """The row changes (rows_changes) whose boxes, in CSS px, touch a region of the screen, in its pixels."""
    l, t, r, b = region
    hit = lambda x, y, w, h: x * scale < r and (x + w) * scale > l and y * scale < b and (y + h) * scale > t
    return [line for line, boxes in changes if any(hit(*box) for box in boxes)]


def crop_region(bbox, size, pad=24, min_w=900, min_h=360):
    """The bbox padded and clamped to the image, then grown about its centre to at least min_w x min_h."""
    W, H = size
    l, t, r, b = bbox
    l, t, r, b = max(0, l - pad), max(0, t - pad), min(W, r + pad), min(H, b + pad)

    def grow(lo, hi, want, limit):
        want = min(max(hi - lo, want), limit)
        lo -= (want - (hi - lo)) // 2
        lo = min(max(0, lo), limit - want)
        return lo, lo + want

    l, r = grow(l, r, min_w, W)
    t, b = grow(t, b, min_h, H)
    return l, t, r, b


# --- Cache key ---

def drives_walk(rel):
    """Whether a file under scripts/ can change what the walk draws: tests and the proofs' own walks cannot."""
    parts = rel.split("/")
    if "tests" in parts or "__pycache__" in parts or rel.endswith((".pyc", "_test.py", ".test.mjs")):
        return False
    return not (parts[0] == "proofs" and len(parts) == 2)


def scripts_digest(files):
    h = hashlib.sha256()
    for path, data in sorted(files):
        h.update(f"{path}\0{len(data)}\0".encode())
        h.update(data)
    return h.hexdigest()


def build_tree(ids):
    """One id for what the copy is built from: the git ids of crates/, Cargo.toml and Cargo.lock."""
    return hashlib.sha1("\n".join(ids).encode()).hexdigest()


def selection_digest(names, sizes, modes):
    return hashlib.sha256(json.dumps([names, sizes, modes]).encode()).hexdigest()


def walk_dir(key, sel):
    """A walk's directory: its key, and which states, sizes and modes it walked, so a subset keeps its own."""
    return f"{key}.{sel[:6]}"


DIRTY = re.compile(r"-dirty-(\d{8}T\d{6}Z)")


def prune_dirty(names, keep=3):
    """Of the walk and comparison directories `names`, the walks of a dirty tree older than the newest `keep`, and
    the comparisons of those."""
    walks = sorted((n for n in names if ".." not in n and DIRTY.search(n)), key=lambda n: DIRTY.search(n)[1], reverse=True)
    old = set(walks[keep:])
    return sorted(old) + [n for n in names if ".." in n and set(n.split("..")) & old]


def cache_key(crates_tree, digest, dirty, stamp):
    key = f"{crates_tree[:12]}-{digest[:8]}"
    return f"{key}-dirty-{stamp}" if dirty else key


def cacheable(key):
    return "-dirty-" not in key


def digest_of(scripts_dir):
    files = []
    for base, dirs, names in os.walk(scripts_dir):
        dirs[:] = sorted(d for d in dirs if d != "__pycache__")
        for n in names:
            p = os.path.join(base, n)
            rel = os.path.relpath(p, scripts_dir).replace(os.sep, "/")
            if drives_walk(rel):
                with open(p, "rb") as f:
                    files.append((rel, f.read()))
    return scripts_digest(files)


# --- Known faults ---

Fault = namedtuple("Fault", "state check piece needle what kept")
KNOWN_LINE = re.compile(r"^(\S+)\s+(\S+)\s+(\S+)\s+(?:(kept)\s+)?`([^`]+)`\s*(.*)$")
# The walk's modes (scripts/pane --modes), "" the default one.
MODES = {"default": [""], "all": ["", "compact", "wide"]}


def fault_key(key):
    """STATE[+MODE][@WxH] as (state, mode, size), "" for a part it leaves out."""
    rest, _, size = key.partition("@")
    state, _, mode = rest.partition("+")
    return state, mode, size


def read_known_faults(text):
    """known-faults: STATE[+MODE][@WxH] CHECK PIECE [kept] `NEEDLE` WHAT per line; a fault line holding NEEDLE is
    that fault."""
    faults = []
    for n, line in enumerate(text.splitlines(), 1):
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        m = KNOWN_LINE.match(line)
        if not m:
            raise ValueError(f"known-faults line {n}: needs STATE CHECK PIECE [kept] `NEEDLE` [what]: {line}")
        state, check, piece, kept, needle, what = m.groups()
        if check not in CHECKS:
            raise ValueError(f"known-faults line {n}: no check {check} (one of {', '.join(sorted(CHECKS))})")
        _, mode, size = fault_key(state)
        if mode and mode not in MODES["all"]:
            raise ValueError(f"known-faults line {n}: no mode {mode} (one of {', '.join(m for m in MODES['all'] if m)})")
        if "@" in state and not re.fullmatch(r"\d+x\d+", size):
            raise ValueError(f"known-faults line {n}: a size is WxH: {state}")
        faults.append(Fault(state, check, piece, needle, what, bool(kept)))
    return faults


def load_known_faults(path=KNOWN_FAULTS):
    with open(path, encoding="utf-8") as f:
        return read_known_faults(f.read())


def listed(faults, state, check, size=None, mode=""):
    """The faults listed for a state and check; a line naming a size (`state@WxH`) holds at that size only, and one
    naming a mode (`state+wide`) in that mode only."""
    out = []
    for f in faults:
        base, fmode, at = fault_key(f.state)
        if base == state and f.check == check and (not at or at == size) and (not fmode or fmode == mode):
            out.append(f)
    return out


def judge(faults, lines):
    """A check's fault lines against the faults listed for its run: (listed faults seen, lines no needle matches,
    listed faults no line shows). A kept fault, one the user chose, is never gone."""
    new = [l for l in lines if not any(f.needle in l for f in faults)]
    seen = [f for f in faults if any(f.needle in l for l in lines)]
    return seen, new, [f for f in faults if f not in seen and not f.kept]


# --- Raw JSON ---

def raw_json_faults(blocks):
    """Live tool blocks (`label` is the tool's "Name:") whose input is drawn as a JSON object or array."""
    faults = []
    for b in blocks:
        label = b.get("label")
        if not label:
            continue
        text = b["text"].strip()
        rest = text[len(label):].strip() if text.startswith(label) else text
        if rest[:1] in ("{", "["):
            faults.append(f"live tool block {quote(label)} draws raw JSON: {quote(rest)}")
    return faults


# --- The page ---

def page_code(root=ROOT):
    """The driver's page code (scripts/ui-page, as scripts/ui injects it) and the pane's collectors after it."""
    parts = []
    for path in (os.path.join(root, "scripts", "ui-page", "frames.mjs"), os.path.join(root, "scripts", "ui-page", "checks.mjs"),
                 os.path.join(LIB, "pane-page.mjs")):
        with open(path, encoding="utf-8") as f:
            text = f.read()
        text = re.sub(r"^import .*?;\s*$", "", text, flags=re.M)
        parts.append(re.sub(r"^export \{[^}]*\};?\s*$", "", text, flags=re.M))
    return "\n".join(parts)


def page(call, root=ROOT, window=None):
    """CALL's value in the copy's page; raises CalledProcessError when scripts/ui fails."""
    args = [os.path.join(root, "scripts", "ui")] + (["-w", window] if window else [])
    out = subprocess.run(args + ["js", "--body", page_code(root) + f"\nreturn JSON.stringify(await ({call}));"],
                         capture_output=True, text=True, check=True).stdout
    return json.loads(out)


# --- Sheets ---

def font(size):
    return ImageFont.load_default(size=size)


RED, AMBER, GREY, INK = (210, 40, 40), (200, 120, 0), (120, 120, 120), (20, 20, 20)


def _wrap(text, width_chars):
    lines = []
    for para in text.splitlines() or [""]:
        while len(para) > width_chars:
            cut = para.rfind(" ", 0, width_chars)
            cut = cut if cut > 0 else width_chars
            lines.append(para[:cut])
            para = para[cut:].lstrip()
        lines.append(para)
    return lines


def contact_sheets(entries, prefix, title, per_page=9, thumb_w=700):
    """Labelled pages of `per_page` screens, three across, `<prefix>-<n>.png`, with the entries that have no screen
    listed on the last: entries are (label, png path or None, [(note, colour)…]). Returns the pages' paths."""
    f_title, f_label, f_note = font(30), font(26), font(20)
    per_line = thumb_w // 10
    shown, missing = [], []
    for label, path, notes in entries:
        if path and os.path.exists(path):
            shown.append((label, path, [(line, c) for note, c in notes for line in _wrap(note, per_line)]))
        else:
            missing.append((label, notes))
    pages = [shown[i:i + per_page] for i in range(0, len(shown), per_page)] or [[]]
    paths = []
    for p, page in enumerate(pages, 1):
        thumbs = []
        for label, path, notes in page:
            im = Image.open(path).convert("RGB")
            thumbs.append((label, im.resize((thumb_w, max(1, round(im.height * thumb_w / im.width))), Image.LANCZOS), notes))
        thumb_h = max([im.height for _, im, _ in thumbs] or [0])
        note_lines = max([len(n) for _, _, n in thumbs] or [0])
        cell_w, cell_h = thumb_w + 24, 34 + thumb_h + 24 * note_lines + 20
        cols = min(3, max(1, len(thumbs)))
        rows = (len(thumbs) + cols - 1) // cols
        head = f"{title}, page {p} of {len(pages)}"
        width = max(cols * cell_w + 24, 1200, round(f_title.getlength(head)) + 32)
        last = p == len(pages) and missing
        listed = [f"{label}: {'; '.join(n for n, _ in notes) or 'no screen'}" for label, notes in missing] if last else []
        list_lines = [l for item in listed for l in _wrap(item, width // 11)]
        sheet = Image.new("RGB", (width, 60 + rows * cell_h + (40 + 26 * len(list_lines) if last else 0)), "white")
        d = ImageDraw.Draw(sheet)
        d.text((16, 14), head, fill=INK, font=f_title)
        for n, (label, im, notes) in enumerate(thumbs):
            x, y = 16 + (n % cols) * cell_w, 60 + (n // cols) * cell_h
            d.text((x, y), label, fill=INK, font=f_label)
            sheet.paste(im, (x, y + 32))
            d.rectangle((x - 1, y + 31, x + im.width, y + 32 + im.height), outline=(200, 200, 200))
            for k, (note, colour) in enumerate(notes):
                d.text((x, y + 36 + thumb_h + 24 * k), note, fill=colour, font=f_note)
        if last:
            y = 60 + rows * cell_h
            d.text((16, y), f"Not on these pages ({len(missing)}):", fill=INK, font=f_label)
            for k, line in enumerate(list_lines):
                d.text((16, y + 36 + 26 * k), line, fill=GREY, font=f_note)
        paths.append(f"{prefix}-{p}.png")
        sheet.save(paths[-1])
    return paths


def pair_crops(before, after, bbox, scale=0.5):
    """The changed region of both screens, outlined, at `scale` (screens are 2x, so 0.5 is CSS pixels)."""
    a, b = Image.open(before).convert("RGB"), Image.open(after).convert("RGB")
    size = (max(a.width, b.width), max(a.height, b.height))
    region = crop_region(bbox, size)
    crops = []
    for im in (a, b):
        c = Image.new("RGB", (region[2] - region[0], region[3] - region[1]), "white")
        c.paste(im.crop((region[0], region[1], min(region[2], im.width), min(region[3], im.height))), (0, 0))
        d = ImageDraw.Draw(c)
        l, t, r, bt = bbox
        d.rectangle((l - region[0] - 3, t - region[1] - 3, r - region[0] + 2, bt - region[1] + 2), outline=RED, width=4)
        crops.append(c.resize((max(1, round(c.width * scale)), max(1, round(c.height * scale))), Image.LANCZOS))
    return crops


def comparison_sheet(items, out, title, max_w=900):
    """Only the changes: per item (label, before png, after png, region, [row change lines in it]) a before and after
    pair side by side, cropped to the region and outlined, with the row changes written under it."""
    f_title, f_label, f_note = font(30), font(22), font(18)
    blocks = []
    for label, before, after, bbox, lines in items:
        ca, cb = pair_crops(before, after, bbox)
        if ca.width > max_w:
            ca, cb = (c.resize((max_w, max(1, round(c.height * max_w / c.width))), Image.LANCZOS) for c in (ca, cb))
        text = []
        for line in lines or ["no row changed here: outside the transcript, or a change of colour only"]:
            text += _wrap(line, max(40, (2 * ca.width + 24) // 10))
        blocks.append((label, ca, cb, text))
    width = max([2 * ca.width + 72 for _, ca, _, _ in blocks] or [800])
    height = 72 + sum(50 + ca.height + 8 + 22 * len(text) + 28 for _, ca, _, text in blocks)
    sheet = Image.new("RGB", (max(width, 900, round(f_title.getlength(title)) + 32), height), "white")
    d = ImageDraw.Draw(sheet)
    d.text((16, 14), title, fill=INK, font=f_title)
    y = 60
    for label, ca, cb, text in blocks:
        d.text((16, y), label, fill=INK, font=f_label)
        d.text((16, y + 26), "before", fill=GREY, font=f_note)
        d.text((40 + ca.width, y + 26), "after", fill=GREY, font=f_note)
        y += 50
        sheet.paste(ca, (16, y))
        sheet.paste(cb, (40 + ca.width, y))
        for x0, c in ((16, ca), (40 + ca.width, cb)):
            d.rectangle((x0 - 1, y - 1, x0 + c.width, y + c.height), outline=(200, 200, 200))
        y += ca.height + 8
        for line in text:
            d.text((16, y), line, fill=INK, font=f_note)
            y += 22
        y += 28
    sheet = sheet.crop((0, 0, sheet.width, y + 12))
    sheet.save(out)
    return out


# --- Commands ---

def _same(a_json, b_json, a_png, b_png):
    with open(a_json) as f:
        a = json.load(f)
    with open(b_json) as f:
        b = json.load(f)
    lines = rows_diff(a, b, content=True)
    changed, bbox, count = pixel_change(Image.open(a_png), Image.open(b_png))
    # The pixels say only what the rows cannot: a change of colour, or a box the rows do not hold.
    if changed and not lines:
        where = "the whole capture (another size)" if count < 0 else f"{count} px in {bbox[0] // 2},{bbox[1] // 2} " \
            f"{(bbox[2] - bbox[0]) // 2}x{(bbox[3] - bbox[1]) // 2} (CSS px of the capture)"
        lines.append(f"pixels differ: {where}")
    return lines


def main(argv):
    cmd = argv[0] if argv else ""
    if cmd == "page" and len(argv) == 2:
        print(json.dumps(page(argv[1])))
    elif cmd == "expect" and len(argv) == 4:
        # Fault lines on stdin against FILE's faults for STATE[+MODE][@WxH] and CHECK.
        try:
            faults = load_known_faults(argv[1])
        except (OSError, ValueError) as e:
            print(f"known-faults: {e}", file=sys.stderr)
            return 2
        state, mode, size = fault_key(argv[2])
        mine = listed(faults, state, argv[3], size or None, mode)
        seen, new, gone = judge(mine, [l for l in sys.stdin.read().splitlines() if l.strip()])
        for f in seen:
            print(f"{'kept' if f.kept else 'known'} fault, {f.state} {f.check}, piece {f.piece}: {f.what}")
        for l in new:
            print(f"NEW fault, {argv[2]} {argv[3]}: {l}")
        for f in gone:
            print(f"{f.state} {f.check} no longer shows `{f.needle}` (piece {f.piece}): remove its line")
        return 1 if new or gone else 0
    elif cmd == "raw-json" and len(argv) == 1:
        blocks = page("paneToolBlocks()")
        if not blocks:
            print("chat_check_no_raw_json: no live tool block in the pane to judge", file=sys.stderr)
            return 2
        faults = raw_json_faults(blocks)
        print("\n".join(faults)) if faults else None
        return 1 if faults else 0
    elif cmd == "same" and len(argv) == 5:
        lines = _same(*argv[1:])
        print("\n".join(lines)) if lines else None
        return 1 if lines else 0
    else:
        print(__doc__, file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except subprocess.CalledProcessError as e:
        # The copy could not be read: a check that could not run, never a fault.
        sys.stderr.write(e.stderr or f"{e.cmd[0]} exited {e.returncode}\n")
        sys.exit(2)
