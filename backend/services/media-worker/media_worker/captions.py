"""SRT captions aligned to measured per-scene audio durations.

Alignment: each scene's narration is split into short cues (<= 2 lines of
<= 42 chars); cue time inside the scene is allocated by word share. Word-level
timestamps (provider or Whisper) replace this later (spec §9.2).
"""

from __future__ import annotations

import re
import textwrap
from dataclasses import dataclass

MAX_LINE = 42
MAX_LINES = 2
MAX_WORDS_PER_CUE = 9


@dataclass(frozen=True)
class Cue:
    index: int
    start: float
    end: float
    text: str


def _chunks(text: str) -> list[str]:
    words = text.split()
    out, cur = [], []
    for w in words:
        trial = " ".join([*cur, w])
        lines = textwrap.wrap(trial, MAX_LINE)
        if cur and (len(lines) > MAX_LINES or len(cur) >= MAX_WORDS_PER_CUE):
            out.append(" ".join(cur))
            cur = [w]
        else:
            cur.append(w)
    if cur:
        out.append(" ".join(cur))
    return out


def build_cues(timeline: list[dict], narrations: dict[str, str]) -> list[Cue]:
    cues: list[Cue] = []
    for seg in timeline:
        text = narrations[seg["scene_id"]]
        parts = _chunks(text)
        total_words = sum(len(p.split()) for p in parts) or 1
        t, span = seg["start"], seg["end"] - seg["start"]
        for i, p in enumerate(parts):
            d = span * len(p.split()) / total_words
            end = seg["end"] if i == len(parts) - 1 else t + d
            cues.append(Cue(len(cues) + 1, round(t, 3), round(end, 3), "\n".join(textwrap.wrap(p, MAX_LINE))))
            t = end
    return cues


def _ts(sec: float) -> str:
    ms = int(round(sec * 1000))
    h, ms = divmod(ms, 3_600_000)
    m, ms = divmod(ms, 60_000)
    s, ms = divmod(ms, 1000)
    return f"{h:02}:{m:02}:{s:02},{ms:03}"


def to_srt(cues: list[Cue]) -> str:
    return "\n".join(f"{c.index}\n{_ts(c.start)} --> {_ts(c.end)}\n{c.text}\n" for c in cues)


_TS = re.compile(r"(\d{2}):(\d{2}):(\d{2}),(\d{3}) --> (\d{2}):(\d{2}):(\d{2}),(\d{3})")


def parse_srt(text: str) -> list[Cue]:
    cues = []
    for block in re.split(r"\n\s*\n", text.strip()):
        lines = block.strip().splitlines()
        if len(lines) < 3:
            raise ValueError(f"malformed SRT block: {block[:60]!r}")
        m = _TS.fullmatch(lines[1].strip())
        if not m:
            raise ValueError(f"bad SRT timestamp: {lines[1]!r}")
        g = list(map(int, m.groups()))
        start = g[0] * 3600 + g[1] * 60 + g[2] + g[3] / 1000
        end = g[4] * 3600 + g[5] * 60 + g[6] + g[7] / 1000
        cues.append(Cue(int(lines[0]), start, end, "\n".join(lines[2:])))
    return cues


def check_cues(cues: list[Cue], duration: float, narration: str) -> list[str]:
    issues = []
    if not cues:
        return ["no captions"]
    prev_end = 0.0
    for c in cues:
        if c.end <= c.start:
            issues.append(f"cue {c.index}: non-positive duration")
        if c.start + 1e-3 < prev_end:
            issues.append(f"cue {c.index}: overlaps previous cue")
        if c.end > duration + 0.25:
            issues.append(f"cue {c.index}: ends after video ({c.end:.2f}s > {duration:.2f}s)")
        lines = c.text.splitlines()
        if len(lines) > MAX_LINES or any(len(line) > MAX_LINE for line in lines):
            issues.append(f"cue {c.index}: exceeds {MAX_LINES}x{MAX_LINE} caption bounds")
        prev_end = c.end
    spoken = " ".join(narration.split())
    captioned = " ".join(" ".join(c.text.split()) for c in cues)
    if spoken != captioned:
        issues.append("captions do not match narration text")
    return issues
