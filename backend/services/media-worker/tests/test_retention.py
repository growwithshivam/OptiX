"""Slice R2: deterministic retention estimate (heuristic-v1, uncalibrated)."""

import math

import pytest

from media_worker.retention import estimate_retention


def tl(*durations):
    out, t = [], 0.0
    for i, d in enumerate(durations, start=1):
        out.append({"scene_id": f"s{i}", "start": round(t, 3), "end": round(t + d, 3)})
        t += d
    return out


def scenes(*specs):
    """spec = (word_count, on_screen_text)"""
    return [{"scene_id": f"s{i}", "narration": " ".join(["word"] * n), "on_screen_text": txt}
            for i, (n, txt) in enumerate(specs, start=1)]


GOOD = (tl(2.4, 4.0, 4.0, 3.6), scenes((6, "Hook"), (10, "Point"), (10, "Proof"), (9, "Comment below")))


def test_good_pacing_scores_high_without_fixes():
    r = estimate_retention(*GOOD)
    assert r["fixes"] == []
    assert r["model"] == "heuristic-v1" and r["calibrated"] is False
    assert r["score"] >= 85 and r["below_threshold"] is False
    assert r["duration_seconds"] == 14.0


def test_slow_hook_is_pinned_to_zero_and_lowers_score():
    slow = estimate_retention(tl(5.5, 4.0, 4.0), scenes((14, "Hook"), (10, "a"), (10, "b")))
    assert slow["fixes"][0]["at_seconds"] == 0 and "hook" in slow["fixes"][0]["issue"].lower()
    assert slow["score"] < estimate_retention(*GOOD)["score"]


def test_long_scene_fix_at_six_seconds_in():
    r = estimate_retention(tl(2.4, 9.0), scenes((6, "Hook"), (24, "Long")))
    long_fix = [f for f in r["fixes"] if "long" in f["issue"].lower()]
    assert long_fix and long_fix[0]["at_seconds"] == 8.4


def test_slow_narration_and_missing_text_get_fixes():
    r = estimate_retention(tl(2.4, 5.0), scenes((6, "Hook"), (5, "")))
    issues = " ".join(f["issue"].lower() for f in r["fixes"])
    assert "slow" in issues and "on-screen text" in issues
    assert all(f["at_seconds"] == 2.4 for f in r["fixes"])


def test_curve_monotonic_and_bounded():
    r = estimate_retention(tl(5.5, 9.0, 2.0), scenes((4, ""), (40, ""), (2, "")))
    c = r["curve"]
    assert c[0] == 100.0
    assert all(0 <= x <= 100 for x in c)
    assert all(b <= a for a, b in zip(c, c[1:], strict=False))


def test_curve_covers_whole_duration():
    r = estimate_retention(tl(2.4, 4.3), scenes((6, "a"), (11, "b")))
    assert len(r["curve"]) == math.ceil(6.7) + 1
    assert r["avg_watch_seconds"] <= 6.7


def test_rejects_empty_timeline():
    with pytest.raises(ValueError):
        estimate_retention([], [])
    with pytest.raises(ValueError):
        estimate_retention([{"scene_id": "s1", "start": 0, "end": 0}], scenes((3, "x")))


def test_unknown_scene_is_ignored():
    r = estimate_retention(tl(2.4, 4.0), scenes((6, "Hook")))
    assert r["duration_seconds"] == 6.4 and isinstance(r["score"], int)


def test_deterministic():
    assert estimate_retention(*GOOD) == estimate_retention(*GOOD)


# ---------------- review fixes ----------------

def test_well_paced_long_reel_is_not_flagged():
    n = 30  # 90s of 3s scenes at ~2.7 words/s, all with text
    r = estimate_retention(tl(*([3.0] * n)), scenes(*([(8, "Text")] * n)))
    assert r["fixes"] == [] and r["below_threshold"] is False and r["score"] >= 90


def test_out_of_order_timeline_uses_max_end():
    t = [{"scene_id": "s2", "start": 2.4, "end": 6.0}, {"scene_id": "s1", "start": 0.0, "end": 2.4}]
    assert estimate_retention(t, scenes((6, "a"), (9, "b")))["duration_seconds"] == 6.0


def test_none_on_screen_text_counts_as_missing():
    r = estimate_retention(tl(2.4), [{"scene_id": "s1", "narration": "one two three four five six",
                                      "on_screen_text": None}])
    assert any("on-screen text" in f["issue"].lower() for f in r["fixes"])


def test_many_scenes_stay_fast():
    import time
    t0 = time.perf_counter()
    estimate_retention(tl(*([1.0] * 600)), scenes(*([(3, "x")] * 600)))
    assert time.perf_counter() - t0 < 2.0
