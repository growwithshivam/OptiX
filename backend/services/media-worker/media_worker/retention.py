"""Pre-approval retention estimate (slice R2), heuristic-v1.

Deterministic and uncalibrated: it encodes common short-form pacing rules, not
measured viewer data. Row 15 analytics will calibrate it; until then the result
is a warning for the reviewer, never a QC failure.

`curve` is the estimated % still watching at each second (natural drop-off
included). `score` is pacing quality: the curve's mean relative to the same
video with no pacing penalties, so a well-paced reel scores ~100 at any length.
"""

from __future__ import annotations

import math

MODEL = "heuristic-v1"
HOOK_MAX_SECONDS = 3.0
WPS_MIN, WPS_MAX = 1.8, 3.4
LONG_SCENE_SECONDS = 6.0
BASE_KEEP = 0.985
SCORE_WARN_BELOW = 60


def _curve(keep: list[float]) -> list[float]:
    out = [100.0]
    for k in keep:
        out.append(out[-1] * k)
    return out


def estimate_retention(timeline: list[dict], scenes: list[dict]) -> dict:
    if not timeline:
        raise ValueError("retention estimate needs a non-empty timeline")
    segs = sorted(timeline, key=lambda s: float(s["start"]))
    duration = max(float(s["end"]) for s in segs)
    if duration <= 0:
        raise ValueError("retention estimate needs a positive duration")
    by_id = {s["scene_id"]: s for s in scenes}
    seconds = math.ceil(duration)
    penalty = [1.0] * seconds
    fixes: list[dict] = []

    # Each second belongs to the segment containing its midpoint (last partial second included).
    owner: list[int | None] = []
    j = 0
    for i in range(seconds):
        mid = min(i + 0.5, duration)
        while j < len(segs) - 1 and mid >= float(segs[j]["end"]):
            j += 1
        s = segs[j]
        owner.append(j if float(s["start"]) <= mid <= float(s["end"]) else None)
    seconds_of: dict[int, list[int]] = {}
    for i, o in enumerate(owner):
        if o is not None:
            seconds_of.setdefault(o, []).append(i)

    hook_end = float(segs[0]["end"])
    if hook_end > HOOK_MAX_SECONDS:
        fixes.append({"at_seconds": 0, "issue": f"Hook lands at {hook_end:.1f}s, after {HOOK_MAX_SECONDS:.0f}s",
                      "fix": "Shorten the first line so the hook lands within 3 seconds"})
        for i in range(seconds):
            if i >= HOOK_MAX_SECONDS and i + 0.5 < hook_end:
                penalty[i] *= 0.93

    for n, seg in enumerate(segs):
        sc = by_id.get(seg["scene_id"])
        start, end = float(seg["start"]), float(seg["end"])
        dur = end - start
        if sc is None or dur <= 0:
            continue
        idx = seconds_of.get(n, [])
        wps = len((sc.get("narration") or "").split()) / dur
        if wps < WPS_MIN:
            fixes.append({"at_seconds": start, "issue": f"Slow narration ({wps:.1f} words/s)",
                          "fix": "Cut pauses or filler, or shorten this scene"})
            for i in idx:
                penalty[i] *= 0.97
        elif wps > WPS_MAX:
            fixes.append({"at_seconds": start, "issue": f"Rushed narration ({wps:.1f} words/s)",
                          "fix": "Split this line or remove words"})
            for i in idx:
                penalty[i] *= 0.98
        if dur > LONG_SCENE_SECONDS:
            cut = round(start + LONG_SCENE_SECONDS, 3)
            fixes.append({"at_seconds": cut, "issue": f"Long scene ({dur:.1f}s) without a visual change",
                          "fix": "Add a cut or a new visual here"})
            for i in idx:
                if i + 0.5 > cut:
                    penalty[i] *= 0.96
        if not (sc.get("on_screen_text") or "").strip():
            fixes.append({"at_seconds": start, "issue": "No on-screen text",
                          "fix": "Add a short on-screen line for viewers watching muted"})
            for i in idx:
                penalty[i] *= 0.99

    curve = _curve([BASE_KEEP * p for p in penalty])
    baseline = _curve([BASE_KEEP] * seconds)
    mean = sum(curve) / len(curve)
    score = round(100 * mean / (sum(baseline) / len(baseline)))
    return {
        "model": MODEL,
        "calibrated": False,
        "score": score,
        "avg_watch_seconds": round(mean / 100 * duration, 1),
        "duration_seconds": round(duration, 3),
        "curve": [round(c, 1) for c in curve],
        "fixes": sorted(fixes, key=lambda f: f["at_seconds"]),
        "warn_below": SCORE_WARN_BELOW,
        "below_threshold": score < SCORE_WARN_BELOW,
    }
