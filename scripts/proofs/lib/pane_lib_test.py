"""Tests for the pure parts of scripts/pane and scripts/proofs/lib/chat-checks.sh: python3 -m unittest discover."""

import os
import sys
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from PIL import Image, ImageDraw  # noqa: E402

import pane_lib as pl  # noqa: E402


def row(kind, key, x=0, y=0, w=100, h=20):
    return {"kind": kind, "key": key, "box": [x, y, w, h]}


def doc(rows=(), composer=None, cards=(), floats=()):
    return {"rows": list(rows), "composer": composer, "cards": list(cards), "floats": list(floats)}


class RowsDiff(unittest.TestCase):
    def test_same_rows_say_nothing(self):
        a = doc([row("user-text", "hi"), row("assistant-text", "Echo: hi", y=30)])
        self.assertEqual(pl.rows_diff(a, a), [])

    def test_a_pixel_of_jitter_is_not_a_move(self):
        a = doc([row("user-text", "hi", y=10)])
        b = doc([row("user-text", "hi", y=11, h=21)])
        self.assertEqual(pl.rows_diff(a, b), [])

    def test_added_and_removed(self):
        a = doc([row("user-text", "hi"), row("live-block", "Echo: w", y=30)])
        b = doc([row("user-text", "hi"), row("assistant-text", "Thinking…", y=30), row("tool-name", "Bash", y=60)])
        out = pl.rows_diff(a, b)
        self.assertTrue(any(l.startswith('removed row live-block "Echo: w"') for l in out), out)
        self.assertTrue(any(l.startswith('added row tool-name "Bash"') for l in out), out)

    def test_text_changed_in_place(self):
        a = doc([row("assistant-text", "Echo: one")])
        b = doc([row("assistant-text", "Echo: two")])
        self.assertEqual(pl.rows_diff(a, b), ['text of row assistant-text "Echo: one" became "Echo: two"'])

    def test_moved_and_resized_in_one_line(self):
        a = doc([row("user-text", "hi", y=10)])
        b = doc([row("user-text", "hi", y=22, h=40)])
        self.assertEqual(pl.rows_diff(a, b), ['row user-text "hi" moved by +0,+12; resized 100x20 -> 100x40'])

    def test_a_run_of_rows_moved_alike_is_one_line(self):
        a = doc([row("user-text", "top", h=20)] + [row("assistant-text", f"r{i}", y=30 + 30 * i) for i in range(4)])
        b = doc([row("user-text", "top", h=32)] + [row("assistant-text", f"r{i}", y=42 + 30 * i) for i in range(4)])
        self.assertEqual(pl.rows_diff(a, b), [
            'row user-text "top" resized 100x20 -> 100x32',
            '4 rows moved by +0,+12, from assistant-text "r0" to assistant-text "r3"',
        ])

    def test_composer_cards_and_floats(self):
        a = doc(composer={"kind": "composer", "key": "", "box": [0, 500, 700, 60]},
                floats=[{"kind": "float", "key": 'button[title="Scroll to top"]', "box": [600, 400, 24, 24]}])
        b = doc(composer={"kind": "composer", "key": "", "box": [0, 440, 700, 120]},
                cards=[{"kind": "question", "key": "Which option should I take?", "box": [0, 300, 700, 140]}])
        out = pl.rows_diff(a, b)
        self.assertIn('composer composer "" moved by +0,-60; resized 700x60 -> 700x120', out)
        self.assertIn('added card question "Which option should I take?" at 0,300 700x140', out)
        self.assertIn('removed float float "button[title=\\"Scroll to top\\"]"', out)

    def test_long_keys_are_cut(self):
        out = pl.rows_diff(doc(), doc([row("assistant-text", "x" * 80)]))
        self.assertEqual(out, [f'added row assistant-text "{"x" * 40}…" at 0,0 100x20'])


class Reached(unittest.TestCase):
    def test_only_a_scenario_not_built_is_not_built(self):
        self.assertEqual(pl.reach_status(0, ""), "ok")
        self.assertEqual(pl.reach_status(2, "state: input-bash needs scenario tool bash\n"), "not-built")
        self.assertEqual(pl.reach_status(2, "state: closing needs app: the Terminal tab takes … (piece lifecycle)\n"), "not-built")

    def test_any_other_exit_is_a_failure(self):
        for rc, err in ((2, "ui: nothing matches '[data-chat-composer] textarea'"), (2, "hold: the stand-in exited"),
                        (2, "state: x: no session 1234 in the copy"), (1, "ui: timed out"), (2, "")):
            self.assertEqual(pl.reach_status(rc, err), "failed", err)


class RowsInView(unittest.TestCase):
    def vrow(self, kind, key, y, inview=True, top=None, h=20):
        return {"kind": kind, "key": key, "box": [0, y, 100, h], "inview": inview, "content": [0, y if top is None else top, 100, h]}

    def test_a_row_that_left_the_view_is_named_so(self):
        a = doc([self.vrow("user-text", "hi", 10), self.vrow("assistant-text", "Echo", 40)])
        b = doc([self.vrow("user-text", "hi", -30, inview=False), self.vrow("assistant-text", "Echo", 0)])
        self.assertEqual(pl.rows_diff(a, b), ['row user-text "hi" scrolled out of view', 'row assistant-text "Echo" moved by +0,-40'])

    def test_rows_out_of_view_on_both_sides_do_not_move(self):
        a = doc([self.vrow("user-text", "old", -500, inview=False)])
        b = doc([self.vrow("user-text", "old", -900, inview=False)])
        self.assertEqual(pl.rows_diff(a, b), [])

    def test_a_row_added_out_of_view_says_so(self):
        b = doc([self.vrow("user-text", "far", 2000, inview=False)])
        self.assertEqual(pl.rows_diff(doc(), b), ['added row user-text "far" out of view'])

    def test_in_the_content_every_row_counts_where_it_sits_in_the_transcript(self):
        a = doc([self.vrow("user-text", "hi", -30, inview=False, top=100), self.vrow("assistant-text", "Echo", 10, top=140)])
        b = doc([self.vrow("user-text", "hi", 300, top=100), self.vrow("assistant-text", "Echo", 330, top=170)])
        self.assertEqual(pl.rows_diff(a, b, content=True), ['row assistant-text "Echo" moved by +0,+30'])


class CacheKey(unittest.TestCase):
    def test_a_clean_tree_names_its_crates_and_scripts(self):
        self.assertEqual(pl.cache_key("a" * 40, "b" * 64, dirty=False, stamp="T"), "aaaaaaaaaaaa-bbbbbbbb")
        self.assertTrue(pl.cacheable("aaaaaaaaaaaa-bbbbbbbb"))

    def test_a_dirty_tree_is_never_reused(self):
        k1 = pl.cache_key("a" * 40, "b" * 64, dirty=True, stamp="20261125T100000Z")
        k2 = pl.cache_key("a" * 40, "b" * 64, dirty=True, stamp="20261125T100001Z")
        self.assertNotEqual(k1, k2)
        self.assertFalse(pl.cacheable(k1))

    def test_the_tree_is_the_crates_and_the_cargo_files(self):
        base = pl.build_tree(["c" * 40, "t" * 40, "l" * 40])
        self.assertEqual(base, pl.build_tree(["c" * 40, "t" * 40, "l" * 40]))
        self.assertNotEqual(base, pl.build_tree(["c" * 40, "t" * 40, "m" * 40]), "a Cargo.lock change is another tree")
        self.assertEqual(len(base), 40)

    def test_a_walk_of_other_states_sizes_or_modes_has_its_own_directory(self):
        sel = pl.selection_digest(["history", "queued-one"], ["700x600"], [""])
        self.assertEqual(sel, pl.selection_digest(["history", "queued-one"], ["700x600"], [""]))
        for other in ((["history"], ["700x600"], [""]), (["history", "queued-one"], ["1000x520"], [""]),
                      (["history", "queued-one"], ["700x600"], ["", "compact"])):
            self.assertNotEqual(sel, pl.selection_digest(*other))
        self.assertEqual(pl.walk_dir("aaaa-bbbb", sel), f"aaaa-bbbb.{sel[:6]}")

    def test_old_dirty_walks_and_their_comparisons_are_pruned(self):
        names = [f"t-d-dirty-2026112{n}T000000Z.s" for n in range(1, 6)] + ["t-d.s", "t-d.s..t-d-dirty-20261121T000000Z.s",
                                                                             "t-d.s..t-d-dirty-20261125T000000Z.s"]
        self.assertEqual(sorted(pl.prune_dirty(names, keep=3)), [
            "t-d-dirty-20261121T000000Z.s", "t-d-dirty-20261122T000000Z.s", "t-d.s..t-d-dirty-20261121T000000Z.s"])

    def test_the_scripts_digest_follows_content_and_paths(self):
        base = [("ui", b"x"), ("pane", b"y")]
        self.assertEqual(pl.scripts_digest(base), pl.scripts_digest(list(reversed(base))))
        self.assertNotEqual(pl.scripts_digest(base), pl.scripts_digest([("ui", b"x"), ("pane", b"z")]))
        self.assertNotEqual(pl.scripts_digest(base), pl.scripts_digest([("ui2", b"x"), ("pane", b"y")]))
        self.assertNotEqual(pl.scripts_digest([("a", b"bc")]), pl.scripts_digest([("ab", b"c")]))

    def test_tests_do_not_drive_the_walk(self):
        self.assertTrue(pl.drives_walk("chat-states.sh"))
        self.assertTrue(pl.drives_walk("ui-page/frames.mjs"))
        self.assertTrue(pl.drives_walk("proofs/lib/chat-checks.sh"))
        for p in ("tests/fake_claude_test.sh", "ui-page/checks.test.mjs", "proofs/lib/pane_lib_test.py",
                  "proofs/lib/__pycache__/pane_lib.cpython-315.pyc", "proofs/chat.sh"):
            self.assertFalse(pl.drives_walk(p), p)


class Regions(unittest.TestCase):
    def mask(self, boxes, size=(400, 300)):
        im = Image.new("L", size, 0)
        d = ImageDraw.Draw(im)
        for b in boxes:
            d.rectangle(b, fill=255)
        return im

    def test_changes_far_apart_are_regions_of_their_own(self):
        self.assertEqual(pl.regions(self.mask([(10, 10, 29, 19), (300, 200, 339, 219)]), cell=8, gap=1),
                         [(8, 8, 32, 24), (296, 200, 344, 224)])

    def test_changes_close_together_are_one_region(self):
        self.assertEqual(pl.regions(self.mask([(10, 10, 29, 19), (40, 10, 59, 19)]), cell=8, gap=1), [(8, 8, 64, 24)])

    def test_no_change_no_region(self):
        self.assertEqual(pl.regions(self.mask([])), [])

    def test_row_changes_are_placed_in_the_region_they_touch(self):
        changes = [("row moved", [[10, 10, 10, 5]]), ("float gone", [[150, 100, 10, 10]]), ("added out of view", [])]
        # Regions are in screen pixels (2x), boxes in CSS px.
        self.assertEqual(pl.lines_in((0, 0, 60, 60), changes), ["row moved"])
        self.assertEqual(pl.lines_in((280, 180, 340, 240), changes), ["float gone"])
        self.assertEqual(pl.lines_in((500, 500, 600, 600), changes), [])


class Crop(unittest.TestCase):
    def test_padded_and_clamped(self):
        self.assertEqual(pl.crop_region((100, 100, 140, 120), (1000, 800), pad=20, min_w=0, min_h=0), (80, 80, 160, 140))
        self.assertEqual(pl.crop_region((0, 0, 10, 10), (1000, 800), pad=20, min_w=0, min_h=0), (0, 0, 30, 30))

    def test_grown_to_a_readable_size_inside_the_image(self):
        l, t, r, b = pl.crop_region((990, 790, 1000, 800), (1000, 800), pad=0, min_w=400, min_h=300)
        self.assertEqual((r - l, b - t), (400, 300))
        self.assertEqual((r, b), (1000, 800))

    def test_never_larger_than_the_image(self):
        self.assertEqual(pl.crop_region((10, 10, 20, 20), (200, 100), pad=0, min_w=400, min_h=300), (0, 0, 200, 100))


class Pixels(unittest.TestCase):
    def img(self, marks=()):
        im = Image.new("RGB", (200, 100), "white")
        d = ImageDraw.Draw(im)
        for box in marks:
            d.rectangle(box, fill="black")
        return im

    def test_the_same_image_is_unchanged(self):
        self.assertEqual(pl.pixel_change(self.img(), self.img()), (False, None, 0))

    def test_a_faint_difference_is_below_tolerance(self):
        a, b = self.img(), self.img()
        b.putpixel((5, 5), (250, 250, 250))
        self.assertFalse(pl.pixel_change(a, b)[0])

    def test_a_changed_block_is_found_and_boxed(self):
        changed, bbox, n = pl.pixel_change(self.img(), self.img([(50, 20, 59, 29)]))
        self.assertTrue(changed)
        self.assertEqual(bbox, (50, 20, 60, 30))
        self.assertEqual(n, 100)

    def test_a_few_stray_pixels_are_not_a_change(self):
        self.assertFalse(pl.pixel_change(self.img(), self.img([(5, 5, 6, 6)]))[0])

    def test_another_size_is_changed_all_over(self):
        self.assertEqual(pl.pixel_change(self.img(), Image.new("RGB", (100, 100), "white")), (True, (0, 0, 200, 100), -1))


class KnownFaults(unittest.TestCase):
    TEXT = """# state  check  piece  `needle`  what
after-result  chat_check_reload  turn  `added row narration`  a turn of several messages draws as several turns streamed

question-several@700x600 covered foundations `button[title="Scroll to top"]` the jump-to-top button over the prompt
question-several@700x600 covered foundations `button[title="Scroll to latest"]` the scroll-to-latest button too
"""

    def test_reads_lines_and_skips_comments(self):
        faults = pl.read_known_faults(self.TEXT)
        self.assertEqual([(f.state, f.check, f.piece, f.needle) for f in faults], [
            ("after-result", "chat_check_reload", "turn", "added row narration"),
            ("question-several@700x600", "covered", "foundations", 'button[title="Scroll to top"]'),
            ("question-several@700x600", "covered", "foundations", 'button[title="Scroll to latest"]'),
        ])
        self.assertEqual(faults[0].what, "a turn of several messages draws as several turns streamed")

    def test_listed_by_state_and_size(self):
        faults = pl.read_known_faults(self.TEXT)
        self.assertEqual(len(pl.listed(faults, "after-result", "chat_check_reload")), 1)
        self.assertEqual(len(pl.listed(faults, "after-result", "chat_check_reload", "700x600")), 1)
        self.assertEqual(pl.listed(faults, "after-result", "covered"), [])
        self.assertEqual(len(pl.listed(faults, "question-several", "covered", "700x600")), 2)
        self.assertEqual(pl.listed(faults, "question-several", "covered", "1400x900"), [])
        self.assertEqual(pl.listed(faults, "question-several", "covered"), [])

    def test_a_fault_line_no_needle_matches_is_new(self):
        listed = pl.listed(pl.read_known_faults(self.TEXT), "question-several", "covered", "700x600")
        known, new, gone = pl.judge(listed, [
            'button[title="Scroll to top"] covers "ask me" at 655,474 16x5px',
            'button[title="Copy"] covers "ask me" at 600,474 16x5px',
        ])
        self.assertEqual([f.needle for f in known], ['button[title="Scroll to top"]'])
        self.assertEqual(new, ['button[title="Copy"] covers "ask me" at 600,474 16x5px'])
        self.assertEqual([f.needle for f in gone], ['button[title="Scroll to latest"]'])

    def test_every_line_known_and_every_fault_seen(self):
        listed = pl.listed(pl.read_known_faults(self.TEXT), "question-several", "covered", "700x600")
        known, new, gone = pl.judge(listed, ['button[title="Scroll to top"] covers "a"', 'button[title="Scroll to latest"] covers "b"'])
        self.assertEqual((len(known), new, gone), (2, [], []))

    def test_a_line_without_a_needle_is_an_error_naming_it(self):
        with self.assertRaisesRegex(ValueError, "line 2"):
            pl.read_known_faults("# c\nafter-result chat_check_reload turn no needle here\n")

    def test_an_unknown_check_is_an_error(self):
        with self.assertRaisesRegex(ValueError, "no check chat_check_relaod"):
            pl.read_known_faults("after-result chat_check_relaod turn `x` y\n")

    MODED = """long-streaming-scrolled covered foundations `button[title="Copy"]` every mode, every size
long-streaming-scrolled@700x600 covered foundations kept `button[title="Scroll to top"]` chosen, every mode
long-streaming-scrolled+wide@1400x900 covered foundations kept `button[title="Scroll to latest"]` chosen, Wide only
long-streaming-scrolled+compact covered foundations `button[title="Stop"]` Compact, every size
"""

    def test_a_key_is_state_mode_and_size(self):
        self.assertEqual(pl.fault_key("long-streaming-scrolled+wide@1400x900"), ("long-streaming-scrolled", "wide", "1400x900"))
        self.assertEqual(pl.fault_key("crashed+compact"), ("crashed", "compact", ""))
        self.assertEqual(pl.fault_key("crashed@700x600"), ("crashed", "", "700x600"))
        self.assertEqual(pl.fault_key("crashed"), ("crashed", "", ""))

    def test_kept_is_read_after_the_piece(self):
        faults = pl.read_known_faults(self.MODED)
        self.assertEqual([f.kept for f in faults], [False, True, True, False])
        self.assertEqual(faults[1].needle, 'button[title="Scroll to top"]')
        self.assertEqual(faults[1].what, "chosen, every mode")

    def test_a_line_without_a_mode_holds_in_every_mode(self):
        faults = pl.read_known_faults(self.MODED)
        needles = lambda *a, **k: [f.needle for f in pl.listed(faults, *a, **k)]
        self.assertEqual(needles("long-streaming-scrolled", "covered", "700x600"),
                         ['button[title="Copy"]', 'button[title="Scroll to top"]'])
        self.assertEqual(needles("long-streaming-scrolled", "covered", "700x600", mode="wide"),
                         ['button[title="Copy"]', 'button[title="Scroll to top"]'])
        self.assertEqual(needles("long-streaming-scrolled", "covered", "1400x900", mode="wide"),
                         ['button[title="Copy"]', 'button[title="Scroll to latest"]'])
        self.assertEqual(needles("long-streaming-scrolled", "covered", "1400x900"), ['button[title="Copy"]'])
        self.assertEqual(needles("long-streaming-scrolled", "covered", "1400x900", mode="compact"),
                         ['button[title="Copy"]', 'button[title="Stop"]'])

    def test_a_kept_fault_passes_shown_and_gone(self):
        faults = pl.listed(pl.read_known_faults(self.MODED), "long-streaming-scrolled", "covered", "1400x900", mode="wide")
        line = 'button[title="Scroll to latest"] covers "text" at 1300,400 32x32px'
        known, new, gone = pl.judge(faults, ['button[title="Copy"] covers "a"', line])
        self.assertEqual(([f.needle for f in known], new, gone),
                         (['button[title="Copy"]', 'button[title="Scroll to latest"]'], [], []))
        known, new, gone = pl.judge(faults, [])
        self.assertEqual(([f.needle for f in known], new, [f.needle for f in gone]), ([], [], ['button[title="Copy"]']))

    def test_an_unknown_mode_or_a_bad_size_is_an_error(self):
        with self.assertRaisesRegex(ValueError, "line 1: no mode wdie"):
            pl.read_known_faults("crashed+wdie covered foundations `x` y\n")
        with self.assertRaisesRegex(ValueError, "line 1: .*WxH"):
            pl.read_known_faults("crashed@700 covered foundations `x` y\n")

    def test_the_checked_in_file_reads(self):
        self.assertTrue(pl.load_known_faults())


class RawJson(unittest.TestCase):
    def test_a_tool_block_whose_input_is_json(self):
        blocks = [{"label": "Bash:", "text": 'Bash: {"command": "ls'}, {"label": "Read:", "text": "Read: [1, 2"}]
        self.assertEqual(pl.raw_json_faults(blocks), [
            'live tool block "Bash:" draws raw JSON: "{\\"command\\": \\"ls"',
            'live tool block "Read:" draws raw JSON: "[1, 2"',
        ])

    def test_readable_input_and_unlabelled_blocks_pass(self):
        blocks = [{"label": "Bash:", "text": "Bash: ls scripts"}, {"label": None, "text": "Echo: {x}"}]
        self.assertEqual(pl.raw_json_faults(blocks), [])


if __name__ == "__main__":
    unittest.main()
