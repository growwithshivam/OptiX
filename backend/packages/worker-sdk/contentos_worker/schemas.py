"""Stage output schemas (v1) and context-dependent content checks.

Pydantic validates shape; the check_* functions validate content against the
evidence chain (claims -> quotes -> sources) and brand rules. Both feed the
structured-generation repair loop.
"""

from __future__ import annotations

import re
import unicodedata
from typing import Annotated, Literal

from pydantic import BaseModel, ConfigDict, Field

WORDS_PER_SECOND = 2.5
DEFAULT_BANNED = [
    "great question", "in this video", "smash that like", "game-changer", "game changer",
    "in today's fast-paced world", "unlock your potential", "you won't believe", "guaranteed",
]


class ContentIssues(Exception):
    def __init__(self, issues: list[str]):
        super().__init__("; ".join(issues))
        self.issues = issues


class _Strict(BaseModel):
    model_config = ConfigDict(extra="forbid")


# ---------- research ----------

class EvidenceDoc(_Strict):
    source_id: str
    url: str
    title: str
    retrieved_at: str
    license: str
    excerpt: str
    synthetic: bool = False


class Claim(_Strict):
    claim_id: str = Field(pattern=r"^c\d+$")
    text: str = Field(min_length=5, max_length=400)
    quote: str = Field(min_length=5, max_length=600)
    source_id: str


class ResearchOutput(_Strict):
    claims: list[Claim] = Field(min_length=1, max_length=20)
    unsupported: list[str] = []


def check_research(out: ResearchOutput, evidence: list[EvidenceDoc]) -> None:
    by_id = {d.source_id: d for d in evidence}
    issues = []
    seen = set()
    for c in out.claims:
        if c.claim_id in seen:
            issues.append(f"duplicate claim_id {c.claim_id}")
        seen.add(c.claim_id)
        doc = by_id.get(c.source_id)
        if doc is None:
            issues.append(f"{c.claim_id}: unknown source_id {c.source_id}")
        elif _norm(c.quote) not in _norm(doc.excerpt):
            issues.append(f"{c.claim_id}: quote is not verbatim in {c.source_id}")
    if issues:
        raise ContentIssues(issues)


# ---------- script ----------

class ScriptLine(_Strict):
    text: str = Field(min_length=3, max_length=300)
    claim_ids: list[str] = Field(min_length=1)


class ScriptOutput(_Strict):
    hook: str = Field(min_length=5, max_length=160)
    body: list[ScriptLine] = Field(min_length=1, max_length=12)
    example: str = Field(min_length=5, max_length=300)
    cta: str = Field(min_length=3, max_length=160)

    def lines(self) -> list[str]:
        return [self.hook, *[b.text for b in self.body], self.example, self.cta]

    def estimated_seconds(self) -> float:
        return round(sum(word_count(t) for t in self.lines()) / WORDS_PER_SECOND, 2)


def check_script(out: ScriptOutput, claims: list[Claim], target_seconds: int,
                 banned: list[str] | None = None, *, reference_transcript: str | None = None) -> list[str]:
    """Raise ContentIssues on hard failures; return soft warnings."""
    by_id = {c.claim_id: c for c in claims}
    all_quotes = " ".join(c.quote for c in claims)
    issues: list[str] = []
    for i, line in enumerate(out.body):
        unknown = [cid for cid in line.claim_ids if cid not in by_id]
        if unknown:
            issues.append(f"body[{i}] cites unknown claim_ids {unknown}")
            continue
        cited = " ".join(by_id[cid].quote for cid in line.claim_ids)
        for n in numbers(line.text):
            if n not in numbers(cited):
                issues.append(f"body[{i}] uses number '{n}' not present in its cited quotes")
    for name, text in (("hook", out.hook), ("example", out.example), ("cta", out.cta)):
        for n in numbers(text):
            if n not in numbers(all_quotes):
                issues.append(f"{name} uses number '{n}' not present in any claim quote")
    lowered = " ".join(out.lines()).lower()
    for phrase in banned if banned is not None else DEFAULT_BANNED:
        if phrase.lower() in lowered:
            issues.append(f"banned phrase '{phrase}'")
    if reference_transcript:
        issues += _originality_issues(out.lines(), reference_transcript)
    est = out.estimated_seconds()
    if est > target_seconds * 1.4:
        issues.append(f"too long: ~{est}s for a {target_seconds}s target")
    if issues:
        raise ContentIssues(issues)
    warnings = []
    if est < target_seconds * 0.6:
        warnings.append(f"short: ~{est}s for a {target_seconds}s target (limited evidence)")
    return warnings


# ---------- swipe-file reference (slice R1) ----------

ORIGINALITY_MAX_RUN = 5  # a line may share at most 5 consecutive words with the reference
HookType = Literal["question", "bold_claim", "number", "enemy", "story", "demo"]
CtaType = Literal["comment", "follow", "save", "link", "none"]


class ReferencePattern(_Strict):
    """The reference reel's structure in abstract terms, never its words."""

    hook_type: HookType
    hook_seconds: float = Field(ge=0, le=10)
    beats: list[Annotated[str, Field(min_length=2, max_length=120)]] = Field(min_length=2, max_length=8)
    why_it_works: list[Annotated[str, Field(min_length=2, max_length=160)]] = Field(min_length=1, max_length=5)
    cta_type: CtaType


def _words(s: str) -> list[str]:
    """Split on whitespace, punctuation and symbols only, so Indic combining marks stay inside words."""
    s = s.lower().replace("’", "'")
    return "".join(" " if unicodedata.category(c)[0] in "PSZC" and c != "'" else c for c in s).split()


def longest_shared_run(a: str, b: str) -> int:
    """Longest run of consecutive words (case/punctuation-insensitive) in both texts."""
    wa, wb = _words(a), _words(b)
    best, prev = 0, [0] * (len(wb) + 1)
    for x in wa:
        cur = [0] * (len(wb) + 1)
        for j, y in enumerate(wb, start=1):
            if x == y:
                cur[j] = prev[j - 1] + 1
                best = max(best, cur[j])
        prev = cur
    return best


def _originality_issues(lines: list[str], reference: str) -> list[str]:
    issues = []
    for i, text in enumerate(lines):
        n = longest_shared_run(text, reference)
        if n > ORIGINALITY_MAX_RUN:
            issues.append(f"originality: line {i} shares {n} consecutive words with the reference")
    return issues


def check_pattern(out: ReferencePattern, transcript: str) -> None:
    issues = _originality_issues([*out.beats, *out.why_it_works], transcript)
    if issues:
        raise ContentIssues(issues)


# ---------- storyboard ----------

VisualType = Literal["text_card", "diagram", "stock_footage", "screen_recording", "generated_image"]


class Scene(_Strict):
    scene_id: str = Field(pattern=r"^s\d+$")
    narration: str
    visual_type: VisualType
    visual_prompt: str = Field(min_length=3, max_length=400)
    on_screen_text: str = Field(max_length=42)
    estimated_seconds: float = Field(gt=0, le=30)


class StoryboardOutput(_Strict):
    scenes: list[Scene] = Field(min_length=1, max_length=20)

    def total_seconds(self) -> float:
        return round(sum(s.estimated_seconds for s in self.scenes), 2)


TEXT_DENSITY_MAX_CHARS = {"minimal": 24, "moderate": 42, "max": 42}  # style kits (slice R3)
TextDensity = Literal["minimal", "moderate", "max"]


def check_storyboard(out: StoryboardOutput, script: ScriptOutput, text_density: TextDensity | None = None) -> None:
    issues = []
    if text_density:
        cap = TEXT_DENSITY_MAX_CHARS[text_density]
        for s in out.scenes:
            if len(s.on_screen_text) > cap:
                issues.append(f"{s.scene_id} on_screen_text is {len(s.on_screen_text)} chars; "
                              f"{text_density} density allows {cap}")
            if text_density == "max" and not s.on_screen_text.strip():
                issues.append(f"{s.scene_id} on_screen_text is empty; max density needs text on every scene")
    lines = script.lines()
    narr = [s.narration for s in out.scenes]
    if [_norm(x) for x in narr] != [_norm(x) for x in lines]:
        issues.append("scene narrations must equal the script lines, in order, one per scene")
    ids = [s.scene_id for s in out.scenes]
    if ids != [f"s{i + 1}" for i in range(len(ids))]:
        issues.append("scene_ids must be s1..sN in order")
    est = script.estimated_seconds()
    if est and abs(out.total_seconds() - est) > max(0.15 * est, 2):
        issues.append(f"scene durations total {out.total_seconds()}s, script is ~{est}s")
    if issues:
        raise ContentIssues(issues)


# ---------- helpers ----------

_NUM = re.compile(r"(?<![\w.])[₹$]?\d[\d,]*(?:\.\d+)?%?")


def numbers(text: str) -> set[str]:
    return {m.group().lstrip("₹$").rstrip("%").replace(",", "") for m in _NUM.finditer(text)}


def word_count(text: str) -> int:
    return len(text.split())


def _norm(s: str) -> str:
    return " ".join(s.split()).strip().lower()
