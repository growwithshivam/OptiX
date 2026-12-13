"""Creator Studios (ADR 0019): prepares uploads, writes captions, makes voice-overs (ADR 0029) and renders exports.

core-api decides what runs and checks who may ask; this module does the work. Each run reports
its progress every few seconds. When someone cancels, the report is refused (LeaseLost), the
task is cancelled and FFmpeg is stopped.
"""

from __future__ import annotations

import asyncio
import contextlib
import itertools
import os
import pathlib
import shutil
import tempfile
import wave
from collections.abc import Awaitable, Callable
from typing import Any

from contentos_worker import PermanentError, TransientError
from contentos_worker.client import CoreClient
from contentos_worker.skills import SkillEnvelope

from .media import UPLOADED, probe, run, run_capture
from .providers.gemini import MAYBE_BILLED, GeminiTTS
from .providers.speech import LocalEspeakTTS

REPORT_EVERY = 5.0
MAX_SECONDS = 60 * 60
MAX_PIXELS = 7680 * 4320  # 8K
PLAYABLE = {"h264", "vp8", "vp9", "av1"}  # what Chrome, Edge and Firefox play without extra codecs
EXT = {"mov,mp4,m4a,3gp,3g2,mj2": "mp4", "matroska,webm": "webm"}
Report = Callable[[float], None]


class Bucket:
    """The private media bucket. Keys are limited to the run's own workspace."""

    def __init__(self, workspace: str):
        try:
            endpoint, self.name = os.environ["STUDIO_S3_ENDPOINT"], os.environ["STUDIO_S3_BUCKET"]
            key, secret = os.environ["STUDIO_S3_ACCESS_KEY"], os.environ["STUDIO_S3_SECRET_KEY"]
        except KeyError as e:
            raise PermanentError("storage_not_configured", f"{e.args[0]} is not set") from e
        import boto3
        from botocore.config import Config

        self._allowed = (f"studio/{workspace}/", f"incoming/{workspace}/")
        self._s3 = boto3.client(
            "s3", endpoint_url=endpoint, aws_access_key_id=key, aws_secret_access_key=secret,
            region_name=os.environ.get("STUDIO_S3_REGION") or "us-east-1",
            config=Config(signature_version="s3v4", s3={"addressing_style": "path"},
                          retries={"max_attempts": 5, "mode": "standard"}, connect_timeout=10, read_timeout=120))

    def _check(self, key: str) -> str:
        if not key.startswith(self._allowed) or ".." in key:
            raise PermanentError("bad_key", "that file belongs to another workspace")
        return key

    async def _do(self, fn: Callable[[], Any]) -> Any:
        from botocore.exceptions import BotoCoreError, ClientError

        try:
            return await asyncio.to_thread(fn)
        except ClientError as e:
            status = e.response.get("ResponseMetadata", {}).get("HTTPStatusCode", 0)
            if status == 404:
                raise PermanentError("file_missing", "the uploaded file was not found; upload it again") from e
            raise TransientError("storage_error", f"storage answered {status}") from e
        except BotoCoreError as e:
            raise TransientError("storage_error", type(e).__name__) from e

    async def size(self, key: str) -> int:
        return (await self._do(lambda: self._s3.head_object(Bucket=self.name, Key=self._check(key))))["ContentLength"]

    async def has(self, key: str) -> bool:
        try:
            await self.size(key)
        except PermanentError as e:
            if e.code != "file_missing":
                raise
            return False
        return True

    async def get(self, key: str, dest: pathlib.Path) -> pathlib.Path:
        await self._do(lambda: self._s3.download_file(self.name, self._check(key), str(dest)))
        return dest

    async def put(self, key: str, path: pathlib.Path, mime: str) -> str:
        await self._do(lambda: self._s3.upload_file(str(path), self.name, self._check(key),
                                                    ExtraArgs={"ContentType": mime}))
        return key

    async def delete(self, key: str) -> None:
        """One object, or everything under a key that ends with '/'."""
        self._check(key)

        def go() -> None:
            if not key.endswith("/"):
                self._s3.delete_object(Bucket=self.name, Key=key)
                return
            for page in self._s3.get_paginator("list_objects_v2").paginate(Bucket=self.name, Prefix=key):
                if objects := [{"Key": o["Key"]} for o in page.get("Contents", [])]:
                    self._s3.delete_objects(Bucket=self.name, Delete={"Objects": objects, "Quiet": True})

        await self._do(go)


# ---------- FFmpeg ----------

async def ffmpeg(args: list[str], total_ms: int, report: Report, *, cwd: pathlib.Path | None = None) -> None:
    """Run FFmpeg and report 0-100 as it moves through `total_ms` of output."""
    try:
        proc = await asyncio.create_subprocess_exec(
            "ffmpeg", "-v", "error", "-nostdin", "-y", "-progress", "pipe:1", *args, cwd=cwd,
            stdin=asyncio.subprocess.DEVNULL, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE)
    except FileNotFoundError as e:
        raise PermanentError("missing_binary", "ffmpeg is not installed") from e
    errors = asyncio.create_task(proc.stderr.read())
    try:
        async for line in proc.stdout:
            if line.startswith(b"out_time_us=") and line[12:].strip().isdigit():
                report(min(100.0, int(line[12:]) / 10 / max(total_ms, 1)))
        await proc.wait()
        err = (await errors).decode("utf-8", "replace")
    except asyncio.CancelledError:
        proc.kill()  # cancelled by the user, or out of time
        await proc.wait()
        errors.cancel()
        raise
    if proc.returncode != 0:
        raise PermanentError("render_failed", f"ffmpeg exited {proc.returncode}: {err[-400:]}")


def describe(info: dict[str, Any]) -> dict[str, Any]:
    """Size as shown (phone videos are stored sideways), length, frame rate and codecs."""
    video = next((s for s in info.get("streams", []) if s.get("codec_type") == "video"
                  and not s.get("disposition", {}).get("attached_pic")), None)
    if video is None:
        raise PermanentError("not_a_video", "this file has no video in it")
    seconds = float(info.get("format", {}).get("duration") or video.get("duration") or 0)
    if seconds < 0.5:
        raise PermanentError("too_short", "this video is empty or shorter than half a second")
    if seconds > MAX_SECONDS:
        raise PermanentError("too_long", "this video is longer than 60 minutes")
    turn = next((abs(int(d["rotation"])) for d in video.get("side_data_list", []) if "rotation" in d), 0)
    w, h = int(video["width"]), int(video["height"])
    if not 0 < w * h <= MAX_PIXELS:
        raise PermanentError("too_large", "this video is larger than 8K; export it smaller and upload it again")
    n, _, d = (video.get("avg_frame_rate") or "0/1").partition("/")
    fps = round(int(n) / int(d), 2) if int(d or 0) else 0.0
    audio = next((s for s in info["streams"] if s.get("codec_type") == "audio"), None)
    return {"duration_ms": int(seconds * 1000), "width": h if turn in (90, 270) else w,
            "height": w if turn in (90, 270) else h, "fps": fps, "has_audio": audio is not None,
            "codec": video.get("codec_name"), "pix_fmt": video.get("pix_fmt"),
            "container": info.get("format", {}).get("format_name", "")}


def peaks(pcm: bytes, steps: int) -> list[int]:
    """Loudest point of each of `steps` equal parts of 16-bit mono sound, 0-100."""
    import numpy as np

    y = np.abs(np.frombuffer(pcm, np.int16).astype(np.int32))
    if not len(y):
        return []
    return [int(p.max() * 100 / 32768) if len(p) else 0 for p in np.array_split(y, steps)]


# The length a file reports may be false, so no more than the limit is ever read from it.
READ = ("-t", str(MAX_SECONDS))


async def sound_peaks(src: pathlib.Path, *limits: str) -> tuple[list[int], int]:
    """The waveform to draw, and the length of the sound in milliseconds."""
    pcm, _ = await run_capture(["ffmpeg", "-v", "error", "-nostdin", *limits, "-i", str(src), "-map", "0:a:0",
                                *READ, "-ac", "1", "-ar", "4000", "-f", "s16le", "pipe:1"], time_limit=300)
    ms = len(pcm) // 8  # 4,000 samples a second, 2 bytes each
    return peaks(pcm, min(2000, max(50, ms // 50))), ms


async def ingest(p: dict[str, Any], ws: str, b: Bucket, tmp: pathlib.Path, report: Report) -> dict[str, Any]:
    home = f"studio/{ws}/{p['asset_id']}"
    key = p["key"]
    if not await b.has(key):  # a run that stopped right after filing it away starts again from the filed copy
        for e in EXT.values():
            if await b.has(f"{home}/original.{e}"):
                key = f"{home}/original.{e}"
    if await b.size(key) != p["bytes"]:
        raise PermanentError("upload_incomplete", "the upload did not finish; upload the file again")
    src = await b.get(key, tmp / "source")
    report(20)
    try:
        m = describe(await probe(src, *UPLOADED))
    except PermanentError as e:
        if e.code != "subprocess_failed":
            raise
        raise PermanentError("unsupported_file", "this file is not an MP4, MOV, M4V, MKV or WebM video") from e
    ext = EXT.get(m["container"])
    if ext is None:
        raise PermanentError("unsupported_file", "this file is not an MP4, MOV, M4V, MKV or WebM video")
    total = m["duration_ms"]

    await run(["ffmpeg", "-v", "error", "-nostdin", "-y", "-ss", f"{min(total / 2000, 1.0):.2f}", *UPLOADED,
               "-i", str(src),
               "-frames:v", "1", "-vf", "scale=480:480:force_original_aspect_ratio=decrease", "-q:v", "4",
               str(tmp / "thumb.jpg")])
    loudness: list[int] = []
    if m["has_audio"]:
        loudness, _ = await sound_peaks(src, *UPLOADED)
    report(30)
    out: dict[str, Any] = {k: m[k] for k in ("duration_ms", "width", "height", "fps", "has_audio")}
    out |= {"peaks": loudness, "play_key": None}
    if m["codec"] not in PLAYABLE or m["pix_fmt"] not in ("yuv420p", "yuvj420p"):
        # iPhone HEVC and 10-bit video: browsers get a lighter H.264 copy, exports still use the original.
        await ffmpeg([*UPLOADED, "-i", str(src), *READ, "-map", "0:v:0", "-map", "0:a:0?", "-vf",
                      "scale=1280:1280:force_original_aspect_ratio=decrease:force_divisible_by=2,format=yuv420p",
                      "-c:v", "libx264", "-preset", "veryfast", "-crf", "24", "-g", "30", "-c:a", "aac",
                      "-movflags", "+faststart", str(tmp / "play.mp4")], total, lambda x: report(30 + x * 0.5))
        out["play_key"] = await b.put(f"{home}/play.mp4", tmp / "play.mp4", "video/mp4")
    out["thumb_key"] = await b.put(f"{home}/thumb.jpg", tmp / "thumb.jpg", "image/jpeg")
    report(90)
    # The file that was checked, not the one in the bucket now: the upload link still works for a while.
    # The upload goes last, so a retry after a crash still finds it.
    out["key"] = await b.put(f"{home}/original.{ext}", src, "video/webm" if ext == "webm" else "video/mp4")
    await b.delete(p["key"])
    return out


# ---------- voice-over ----------

async def speak(p: dict[str, Any], ws: str, b: Bucket, tmp: pathlib.Path, report: Report) -> dict[str, Any]:
    """Say a typed script. Safe to run again: a voice is paid for once, however often the worker restarts."""
    key, sent, wav = p["key"], f"studio/{ws}/{p['asset_id']}/sent", tmp / "voice.wav"
    if await b.has(key):
        await b.get(key, wav)
    else:
        if p["provider"] == "practice":
            made = await LocalEspeakTTS().synthesize(p["text"], tmp, "voice", "hi" if p["hindi"] else "en")
            wav = made.path
        elif p["provider"] == "gemini":
            google = GeminiTTS.from_env()
            if await b.has(sent):
                raise PermanentError(MAYBE_BILLED, "the server stopped while Google was making this voice")
            (tmp / "sent").write_bytes(b"1")
            await b.put(sent, tmp / "sent", "text/plain")
            report(10)
            try:
                await google.synthesize(p["text"], p["voice"], p["style"], wav)
            except (PermanentError, TransientError) as e:
                if e.code != MAYBE_BILLED:
                    await b.delete(sent)
                raise
        else:
            raise PermanentError("unsupported_voice", f"unknown voice provider {p['provider']!r}")
        await b.put(key, wav, "audio/wav")
    report(80)
    loudness, ms = await sound_peaks(wav)
    if not ms:
        raise PermanentError(MAYBE_BILLED, "the voice came back empty")
    price = 0 if p["provider"] == "practice" else int(p["paise_per_minute"])
    return {"key": key, "bytes": wav.stat().st_size, "duration_ms": ms, "has_audio": True, "peaks": loudness,
            "cost_minor": -(-ms * price // 60_000)}


# ---------- captions ----------

_model: Any = None
_model_lock = asyncio.Lock()
# Shows the model how mixed Hindi and English should look in Latin letters, with the fillers kept.
HINGLISH = "Toh aaj hum baat karenge video editing ke baare mein. Umm, matlab, yeh bahut easy hai, samjhe?"
FILLERS = "Umm, uh, so, hmm, like, I mean, uh... I went to the, uh, the booth. Hmm."


def _transcribe(path: str, language: str, report: Report) -> dict[str, Any]:
    import numpy as np
    from faster_whisper import WhisperModel

    with wave.open(path) as f:
        sound = np.frombuffer(f.readframes(f.getnframes()), np.int16).astype(np.float32) / 32768
    global _model
    if _model is None:
        # shortcut: "small" fits this PC and is weakest on Hinglish; set STUDIO_WHISPER_MODEL to a
        # larger one on a machine with more memory.
        _model = WhisperModel(os.environ.get("STUDIO_WHISPER_MODEL") or "small", device="cpu", compute_type="int8")
    found, info = _model.transcribe(
        sound, word_timestamps=True, vad_filter=True,
        # Asking for English output of Hindi speech keeps the words and writes them in Latin letters.
        language={"auto": None, "hinglish": "en"}.get(language, language),
        initial_prompt={"hinglish": HINGLISH, "hi": None}.get(language, FILLERS))
    segments = []
    for s in found:
        words = [[int(w.start * 1000), int(w.end * 1000), w.word.strip()] for w in s.words or [] if w.word.strip()]
        if words:
            segments.append({"start": words[0][0], "end": words[-1][1], "words": words})
        report(10 + min(89.0, s.end / max(info.duration, 0.1) * 89))
    return {"language": info.language if language == "auto" else language, "segments": segments}


async def transcribe(p: dict[str, Any], ws: str, b: Bucket, tmp: pathlib.Path, report: Report) -> dict[str, Any]:
    src = await b.get(p["key"], tmp / "source")
    wav = tmp / "speech.wav"
    await run(["ffmpeg", "-v", "error", "-nostdin", "-y", "-i", str(src), "-map", "0:a:0", *READ, "-ac", "1",
               "-ar", "16000", str(wav)], time_limit=300)
    src.unlink()
    report(10)
    loop = asyncio.get_running_loop()
    stop = False

    def step(x: float) -> None:
        if stop:
            raise InterruptedError  # ends the model's loop; a thread cannot be killed from outside
        loop.call_soon_threadsafe(report, x)

    async with _model_lock:  # one model in memory, one caption run at a time
        try:
            return {"transcript": await asyncio.to_thread(_transcribe, str(wav), p["language"], step)}
        except asyncio.CancelledError:
            stop = True
            raise


# ---------- export ----------

# Room on disk for the cut clips, and for the finished file. Clips are kept almost without loss until they are joined.
WORK_BYTES, OUT_BYTES = 20 * 1024**3, 2 * 1024**3


def cut_frames(clips: list[dict[str, Any]], fps: int) -> list[int]:
    """Frames per clip. Rounded on the running total, so many short clips do not drift from the captions."""
    edges, at = [0], 0
    for c in clips:
        at += c["out"] - c["in"]
        edges.append(round(at * fps / 1000))
    return [b - a for a, b in itertools.pairwise(edges)]


def clip_args(c: dict[str, Any], p: dict[str, Any], src: str, frames: int, out: str) -> list[str]:
    """Cut one clip at the output's size, frame rate and sound format."""
    w, h, fps = int(p["width"]), int(p["height"]), int(p["fps"])
    fill = p["fit"] == "fill"
    size = f"scale={w}:{h}:force_original_aspect_ratio={'increase' if fill else 'decrease'}:force_divisible_by=2"
    place = f"crop={w}:{h}" if fill else f"pad={w}:{h}:-1:-1:black"
    # A clip without sound gets silence, so the next clip's sound stays in place.
    sound = "[0:a:0]aresample=48000,aformat=channel_layouts=stereo,apad" if c.get("audio") \
        else "anullsrc=r=48000:cl=stereo"
    return ["-ss", f"{c['in'] / 1000:.3f}", "-t", f"{frames / fps + 1:.3f}", *UPLOADED, "-i", src,
            "-filter_complex",
            f"[0:v:0]fps={fps},{size},{place},setsar=1,format=yuv420p,tpad=stop_mode=clone:stop_duration=2[v];"
            f"{sound},atrim=end_sample={frames * 48000 // fps}[a]",
            "-map", "[v]", "-map", "[a]", "-frames:v", str(frames), "-c:v", "libx264", "-preset", "ultrafast",
            "-crf", "12", "-c:a", "pcm_s16le", out]


def join_args(voice: str | None, keep: int) -> list[str]:
    """Join the clips, draw the captions and level the sound, with a voice-over file on top when there is one."""
    mix = "anull"
    if voice:
        # The video keeps its length: silence fills the end of a short voice, and a long one is cut.
        mix = (f"volume={keep / 100:.2f}[clips];[1:a:0]aresample=48000,aformat=channel_layouts=stereo,apad[voice];"
               "[clips][voice]amix=inputs=2:duration=first:normalize=0")
    # -14 LUFS is what the short-video platforms level to; the limit keeps peaks from clipping.
    return ["-f", "concat", "-safe", "0", "-i", "clips.txt", *(["-i", voice] if voice else []),
            "-filter_complex", f"[0:a:0]{mix},loudnorm=I=-14:TP=-1.5:LRA=11,aresample=48000[a]",
            "-map", "0:v:0", "-map", "[a]", "-vf", "ass=captions.ass:fontsdir=fonts", "-c:v", "libx264",
            "-preset", "medium", "-crf", "20", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k",
            "-movflags", "+faststart", "-fs", str(OUT_BYTES), "out.mp4"]


def fonts_dir() -> pathlib.Path:
    """The caption fonts the preview uses too, so both draw the same letters."""
    if d := os.environ.get("STUDIO_FONTS_DIR"):
        return pathlib.Path(d)
    return pathlib.Path(__file__).resolve().parents[4] / "frontend/public/studio-fonts"


async def export(p: dict[str, Any], ws: str, run_id: str, b: Bucket, tmp: pathlib.Path,
                 report: Report) -> dict[str, Any]:
    fonts = fonts_dir()
    if not fonts.is_dir():
        raise PermanentError("fonts_missing", "the caption fonts are not installed on this server")
    # The filter's options cannot carry a Windows path, so FFmpeg runs inside the folder with short names.
    await asyncio.to_thread(shutil.copytree, fonts, tmp / "fonts")
    (tmp / "captions.ass").write_text(p["ass"], encoding="utf-8")
    keys = sorted({c["key"] for c in p["clips"]})
    files = {}
    for i, key in enumerate(keys):
        files[key] = (await b.get(key, tmp / f"src{i}")).name
        report(20 * (i + 1) / len(keys))
    total = sum(c["out"] - c["in"] for c in p["clips"])
    # Clip by clip, then joined: memory stays flat however many cuts there are.
    done, names, used = 0, [], 0
    for i, (c, frames) in enumerate(zip(p["clips"], cut_frames(p["clips"], p["fps"]), strict=True)):
        if frames:
            names.append(f"clip{i}.mov")
            args = clip_args(c, p, files[c["key"]], frames, names[-1])
            await ffmpeg([*args[:-1], "-fs", str(WORK_BYTES - used), args[-1]], 1, lambda _: None, cwd=tmp)
            used += (tmp / names[-1]).stat().st_size
            if used > WORK_BYTES * 0.99:
                raise PermanentError("export_too_large", "this edit is too large to export; shorten it or use 720p")
        done += c["out"] - c["in"]
        report(20 + 35 * done / total)
    (tmp / "clips.txt").write_text("".join(f"file {n}\n" for n in names), encoding="utf-8")
    voice = p.get("voice")
    if voice:
        await b.get(voice["key"], tmp / "voice.wav")
    args = join_args("voice.wav", int(voice["keep"])) if voice else join_args(None, 100)
    await ffmpeg(args, total, lambda x: report(55 + x * 0.35), cwd=tmp)
    out = tmp / "out.mp4"
    made = describe(await probe(out))
    if abs(made["duration_ms"] - total) > 250 or (made["width"], made["height"]) != (p["width"], p["height"]):
        raise PermanentError("bad_export", "the finished video does not match the timeline")
    size = out.stat().st_size
    key = await b.put(f"studio/{ws}/exports/{run_id}.mp4", out, "video/mp4")
    return {"key": key, "bytes": size, "duration_ms": made["duration_ms"]}


# ---------- one run ----------

async def run_studio(env: SkillEnvelope, client: CoreClient) -> tuple[dict[str, Any], int, str]:
    p, ws = env.input.params or {}, str(env.workspace_id)
    needs = {"ffmpeg.render", "storage.read", "storage.write"}
    if missing := needs - set(env.agent.allowed_tools):
        raise PermanentError("tool_not_permitted", f"the studio agent lacks {', '.join(sorted(missing))}")
    at = 0.0

    def report(x: float) -> None:
        nonlocal at
        at = max(at, x)

    async def work() -> dict[str, Any]:
        b = Bucket(ws)
        with tempfile.TemporaryDirectory(prefix="studio-", ignore_cleanup_errors=True) as d:
            tmp = pathlib.Path(d)
            match p.get("op"):
                case "ingest":
                    return await ingest(p, ws, b, tmp, report)
                case "transcribe":
                    return await transcribe(p, ws, b, tmp, report)
                case "speak":
                    return await speak(p, ws, b, tmp, report)
                case "export":
                    return await export(p, ws, str(env.run_id), b, tmp, report)
                case "cleanup":
                    for key in p["keys"]:
                        await b.delete(key)
                    return {"deleted": len(p["keys"])}
        raise PermanentError("unsupported_op", f"unknown studio operation {p.get('op')!r}")

    out = await _with_reports(work(), lambda: client.progress_skill(str(env.run_id), str(env.lease_token), int(at)))
    return out, out.pop("cost_minor", 0), "studio"


async def _with_reports(work: Awaitable[dict[str, Any]], send: Callable[[], Awaitable[Any]]) -> dict[str, Any]:
    """Run `work`, sending a report every few seconds. A refused report stops the work."""
    import httpx

    task = asyncio.ensure_future(work)
    try:
        while not (await asyncio.wait({task}, timeout=REPORT_EVERY))[0]:
            # A missed report is fine: the lease outlives several of them. LeaseLost is not caught here.
            with contextlib.suppress(httpx.HTTPError):
                await send()
        return task.result()
    finally:
        if not task.done():
            task.cancel()
            with contextlib.suppress(asyncio.CancelledError, Exception):
                await task

