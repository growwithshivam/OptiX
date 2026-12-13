"""Media stage handlers.

assets (Week 4): per scene -> narration audio (TTS) with ffprobe-measured
duration + a 1080x1920 visual; both uploaded to private object storage with
sha256 checksums and provenance. Reported to core-api as `output.assets`.
render (Week 5): FFmpeg vertical template + burned captions + SRT + thumbnail.
qc (Week 5): ffprobe/volumedetect/caption/evidence checks on the actual files.
"""

from __future__ import annotations

import asyncio
import pathlib
import shutil
import tempfile

from contentos_worker import PermanentError, StageResult, TaskEnvelope, Usage
from contentos_worker.mock import prelude

from .captions import build_cues, to_srt
from .media import duration_seconds, probe
from .providers.speech import SpeechProvider, speech_provider_from_env
from .providers.visuals import render_visual
from .qc import editorial_checks, technical_checks
from .render import make_thumbnail, render_video
from .retention import estimate_retention
from .storage import ObjectStore, S3Store

MAX_PARALLEL_SCENES = 3
_store: ObjectStore | None = None
_speech: SpeechProvider | None = None


def store() -> ObjectStore:
    global _store
    if _store is None:
        s = S3Store.from_env()
        s.ensure_bucket()
        _store = s
    return _store


def speech() -> SpeechProvider:
    global _speech
    if _speech is None:
        _speech = speech_provider_from_env()
    return _speech


def configure(store_: ObjectStore | None = None, speech_: SpeechProvider | None = None) -> None:
    """Test hook."""
    global _store, _speech
    _store, _speech = store_, speech_


def _merge_usage(items: list[Usage]) -> list[Usage]:
    merged: dict[str, Usage] = {}
    for u in items:
        m = merged.setdefault(u.provider, Usage(provider=u.provider, currency=u.currency))
        m.units += u.units
        m.cost_minor += u.cost_minor
    return list(merged.values())


async def assets(env: TaskEnvelope) -> StageResult:
    await prelude(env)
    sb = env.input.upstream.get("storyboard")
    if not sb or not sb.get("scenes"):
        raise PermanentError("missing_upstream", "assets requires storyboard scenes")
    scenes = sb["scenes"]
    prefix = f"jobs/{env.job_id}/assets"
    tmp = pathlib.Path(await asyncio.to_thread(tempfile.mkdtemp, prefix=f"assets-{env.task_id}-"))
    sem = asyncio.Semaphore(MAX_PARALLEL_SCENES)
    usage: list[Usage] = []

    async def one(i: int, sc: dict) -> dict:
        async with sem:
            sid = sc["scene_id"]
            sp = await speech().synthesize(sc["narration"], tmp, f"{sid}-voice", env.input.language)
            dur = await duration_seconds(sp.path)
            theme = env.input.style.theme if env.input.style else None  # style kit (slice R3)
            vis = await render_visual(sc, tmp / f"{sid}-visual.png", i, None, theme)
            ext = sp.path.suffix
            a_obj = await store().put_file(f"{prefix}/{sid}/voice{ext}", sp.path, sp.mime)
            v_obj = await store().put_file(f"{prefix}/{sid}/visual.png", vis.path, vis.mime)
            usage.extend([sp.usage, vis.usage])
            return {
                "scene_id": sid,
                "audio": {"scene_id": sid, "kind": "audio", "object_key": a_obj.key, "checksum": a_obj.checksum,
                          "mime": sp.mime, "bytes": a_obj.bytes, "duration_seconds": dur,
                          "provenance": sp.provenance},
                "image": {"scene_id": sid, "kind": "image", "object_key": v_obj.key, "checksum": v_obj.checksum,
                          "mime": vis.mime, "bytes": v_obj.bytes, "width": vis.width, "height": vis.height,
                          "provenance": vis.provenance},
            }

    try:
        results = await asyncio.gather(*(one(i, sc) for i, sc in enumerate(scenes)))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)

    timeline, t = [], 0.0
    for r in results:
        d = r["audio"]["duration_seconds"]
        timeline.append({"scene_id": r["scene_id"], "start": round(t, 3), "end": round(t + d, 3),
                         "audio_key": r["audio"]["object_key"], "image_key": r["image"]["object_key"]})
        t += d
    asset_list = [a for r in results for a in (r["audio"], r["image"])]
    synthetic = any(a["provenance"].get("synthetic") for a in asset_list)
    output = {
        "stage": env.stage,
        "assets": asset_list,
        "timeline": timeline,
        "voice": {"duration_seconds": round(t, 3), "provider": speech().name},
        "scene_assets": [{"scene_id": r["scene_id"]} for r in results],
        "synthetic": synthetic,
        "mock": synthetic,
    }
    return StageResult(output=output, usage=_merge_usage(usage))


def _upstream(env: TaskEnvelope, stage: str) -> dict:
    out = env.input.upstream.get(stage)
    if not out:
        raise PermanentError("missing_upstream", f"{env.stage} requires {stage} output")
    return out


async def _fetch_verified(key: str, expected: str, dest: pathlib.Path) -> pathlib.Path:
    try:
        got = await store().get_file(key, dest)
    except FileNotFoundError as e:
        raise PermanentError("missing_asset", f"object not found: {key}") from e
    if got != expected:
        raise PermanentError("asset_corrupt", f"checksum mismatch for {key}")
    return dest


def _asset_record(kind: str, obj, mime: str, provenance: dict, **extra) -> dict:
    return {"kind": kind, "object_key": obj.key, "checksum": obj.checksum, "mime": mime, "bytes": obj.bytes,
            "provenance": provenance, **extra}


async def render(env: TaskEnvelope) -> StageResult:
    await prelude(env)
    a = _upstream(env, "assets")
    sb = _upstream(env, "storyboard")
    by_key = {x["object_key"]: x for x in a.get("assets", [])}
    narrations = {sc["scene_id"]: sc["narration"] for sc in sb["scenes"]}
    tmp = pathlib.Path(await asyncio.to_thread(tempfile.mkdtemp, prefix=f"render-{env.task_id}-"))
    try:
        scenes = []
        for seg in a["timeline"]:
            sid = seg["scene_id"]
            audio = by_key.get(seg["audio_key"])
            image = by_key.get(seg["image_key"])
            if not audio or not image:
                raise PermanentError("missing_asset", f"scene {sid} lacks audio or image record")
            ap = await _fetch_verified(audio["object_key"], audio["checksum"],
                                       tmp / f"{sid}-a{pathlib.Path(audio['object_key']).suffix}")
            ip = await _fetch_verified(image["object_key"], image["checksum"], tmp / f"{sid}-i.png")
            scenes.append({"image": ip, "audio": ap, "duration": seg["end"] - seg["start"]})
        cues = build_cues(a["timeline"], narrations)
        srt = tmp / "captions.srt"
        await asyncio.to_thread(srt.write_text, to_srt(cues), "utf-8")
        mp4, thumb = tmp / "video.mp4", tmp / "thumbnail.jpg"
        await render_video(scenes, srt, mp4)
        await make_thumbnail(mp4, thumb)
        info = await probe(mp4)
        dur = round(float(info["format"]["duration"]), 3)
        prefix = f"jobs/{env.job_id}/render"
        v_obj = await store().put_file(f"{prefix}/video.mp4", mp4, "video/mp4")
        c_obj = await store().put_file(f"{prefix}/captions.srt", srt, "application/x-subrip")
        t_obj = await store().put_file(f"{prefix}/thumbnail.jpg", thumb, "image/jpeg")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    synthetic = bool(a.get("synthetic"))
    prov = {"provider": "ffmpeg-template", "template": "vertical-v1", "synthetic_inputs": synthetic}
    output = {
        "stage": env.stage,
        "video": {"object_key": v_obj.key, "checksum": v_obj.checksum, "mime": "video/mp4", "width": 1080,
                  "height": 1920, "codec": "h264", "audio_codec": "aac", "duration_seconds": dur},
        "captions": {"object_key": c_obj.key, "checksum": c_obj.checksum, "cues": len(cues)},
        "thumbnail": {"object_key": t_obj.key, "checksum": t_obj.checksum},
        "assets": [
            _asset_record("video", v_obj, "video/mp4", prov, duration_seconds=dur, width=1080, height=1920),
            _asset_record("captions", c_obj, "application/x-subrip", prov),
            _asset_record("thumbnail", t_obj, "image/jpeg", prov, width=1080, height=1920),
        ],
        "scene_count": len(scenes),
        "synthetic": synthetic,
        "mock": synthetic,
    }
    return StageResult(output=output, usage=Usage(provider="ffmpeg-template", units=dur, cost_minor=0))


async def qc(env: TaskEnvelope) -> StageResult:
    await prelude(env)
    r = _upstream(env, "render")
    a = _upstream(env, "assets")
    sb = _upstream(env, "storyboard")
    script = _upstream(env, "script")
    research = _upstream(env, "research")
    issues: list[str] = []
    for x in a.get("assets", []):
        head = await store().head(x["object_key"])
        if head is None:
            issues.append(f"missing scene asset {x['object_key']}")
    tmp = pathlib.Path(await asyncio.to_thread(tempfile.mkdtemp, prefix=f"qc-{env.task_id}-"))
    try:
        mp4 = await _fetch_verified(r["video"]["object_key"], r["video"]["checksum"], tmp / "video.mp4")
        srt = await _fetch_verified(r["captions"]["object_key"], r["captions"]["checksum"], tmp / "c.srt")
        srt_text = await asyncio.to_thread(srt.read_text, "utf-8")
        narration = " ".join(sc["narration"] for sc in sb["scenes"])
        report, tech = await technical_checks(mp4, srt_text, narration, a["voice"]["duration_seconds"],
                                              env.input.target_seconds)
        issues += tech
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    issues += editorial_checks(script, research, env.input.target_seconds,
                               env.input.brand.policy.get("banned_phrases"))
    if issues:
        raise PermanentError("qc_failed", "QC failed: " + "; ".join(issues[:20]))
    # Advisory only: an uncalibrated estimate warns the reviewer, it never fails QC.
    warnings = []
    try:
        retention = estimate_retention(a["timeline"], sb["scenes"])
    except Exception as e:  # advisory step must never fail QC
        retention = None
        warnings.append(f"retention estimate unavailable: {e}")
    if retention and retention["below_threshold"]:
        warnings.append(f"retention estimate {retention['score']}/100 is below {retention['warn_below']} "
                        f"(uncalibrated); see retention.fixes")
    return StageResult(output={
        "stage": env.stage, "passed": True, "report": report, "retention": retention, "warnings": warnings,
        "checks": ["resolution", "codecs", "pix_fmt", "duration", "audio_levels", "captions", "scene_assets",
                   "evidence", "brand_rules", "repetition", "retention"],
        "synthetic": bool(r.get("synthetic")), "mock": bool(r.get("synthetic")),
    }, usage=Usage(provider="qc", units=1, cost_minor=0))


HANDLERS = {"assets": assets, "render": render, "qc": qc}
