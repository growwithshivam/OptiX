"""Technical + editorial QC on the actual rendered files.

Independent of the producing stages: it re-reads the video with ffprobe,
re-measures audio, re-parses the SRT and re-validates the script against the
research evidence. Any failure yields an actionable list.
"""

from __future__ import annotations

import pathlib
import re

from contentos_worker.schemas import Claim, ContentIssues, ScriptOutput, check_script

from .captions import check_cues, parse_srt
from .media import probe, run_capture

HARD_MIN, HARD_MAX = 5.0, 180.0


async def audio_levels(video: pathlib.Path) -> dict:
    _, err = await run_capture(["ffmpeg", "-hide_banner", "-nostdin", "-i", str(video), "-vn", "-af", "volumedetect",
                                "-f", "null", "-"], time_limit=120)
    text = err.decode(errors="replace")
    mean = re.search(r"mean_volume:\s*(-?[\d.]+|-inf) dB", text)
    peak = re.search(r"max_volume:\s*(-?[\d.]+|-inf) dB", text)

    def val(m):
        return float("-inf") if not m or m.group(1) == "-inf" else float(m.group(1))

    return {"mean_db": val(mean), "max_db": val(peak)}


async def technical_checks(video: pathlib.Path, srt_text: str, narration: str, expected_duration: float,
                           target_seconds: int) -> tuple[dict, list[str]]:
    info = await probe(video)
    v = next((s for s in info["streams"] if s.get("codec_type") == "video"), None)
    a = next((s for s in info["streams"] if s.get("codec_type") == "audio"), None)
    dur = float(info["format"].get("duration") or 0)
    levels = await audio_levels(video) if a else {"mean_db": float("-inf"), "max_db": float("-inf")}
    issues = []
    if not v:
        issues.append("no video stream")
    else:
        if (v.get("width"), v.get("height")) != (1080, 1920):
            issues.append(f"resolution {v.get('width')}x{v.get('height')} != 1080x1920")
        if v.get("codec_name") != "h264":
            issues.append(f"video codec {v.get('codec_name')} != h264")
        if v.get("pix_fmt") != "yuv420p":
            issues.append(f"pixel format {v.get('pix_fmt')} != yuv420p")
    if not a:
        issues.append("no audio stream")
    elif a.get("codec_name") != "aac":
        issues.append(f"audio codec {a.get('codec_name')} != aac")
    if not HARD_MIN <= dur <= HARD_MAX:
        issues.append(f"duration {dur:.1f}s outside {HARD_MIN:.0f}–{HARD_MAX:.0f}s")
    if abs(dur - expected_duration) > 0.5:
        issues.append(f"duration {dur:.2f}s differs from narration {expected_duration:.2f}s (missing/extra media)")
    if dur > target_seconds * 1.4:
        issues.append(f"duration {dur:.1f}s exceeds 1.4x target {target_seconds}s")
    if levels["max_db"] > -0.1:
        issues.append(f"audio clipping: peak {levels['max_db']} dB")
    if levels["mean_db"] < -40:
        issues.append(f"audio near-silent: mean {levels['mean_db']} dB")
    try:
        cues = parse_srt(srt_text)
        issues += check_cues(cues, dur, narration)
    except ValueError as e:
        cues = []
        issues.append(f"captions unparseable: {e}")
    report = {
        "duration_seconds": round(dur, 3), "width": v and v.get("width"), "height": v and v.get("height"),
        "video_codec": v and v.get("codec_name"), "pix_fmt": v and v.get("pix_fmt"),
        "audio_codec": a and a.get("codec_name"), "audio_mean_db": levels["mean_db"],
        "audio_max_db": levels["max_db"], "caption_cues": len(cues),
    }
    return report, issues


def editorial_checks(script: dict, research: dict, target_seconds: int, banned: list[str] | None) -> list[str]:
    issues = []
    s = ScriptOutput.model_validate({k: script[k] for k in ("hook", "body", "example", "cta")})
    claims = [Claim.model_validate(c) for c in research.get("claims", [])]
    try:
        check_script(s, claims, target_seconds, banned)
    except ContentIssues as e:
        issues += [f"editorial: {i}" for i in e.issues]
    norm = [" ".join(line.lower().split()) for line in s.lines()]
    dupes = {line for line in norm if norm.count(line) > 1}
    issues += [f"editorial: repeated line '{d[:40]}'" for d in sorted(dupes)]
    sources = {src["source_id"]: src for src in research.get("sources", [])}
    for c in claims:
        src = sources.get(c.source_id)
        if not src or " ".join(c.quote.split()).lower() not in " ".join(src["excerpt"].split()).lower():
            issues.append(f"editorial: claim {c.claim_id} quote not found in source {c.source_id}")
    return issues
