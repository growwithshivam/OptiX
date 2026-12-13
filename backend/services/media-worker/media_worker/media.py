"""Subprocess helpers. Always argument arrays, never shell strings; every call
has a timeout."""

from __future__ import annotations

import asyncio
import json
import pathlib

from contentos_worker import PermanentError, TransientError


async def run(args: list[str], *, stdin: bytes | None = None, time_limit: float = 120.0,
              cwd: pathlib.Path | None = None) -> bytes:
    out, _ = await run_capture(args, stdin=stdin, time_limit=time_limit, cwd=cwd)
    return out


async def run_capture(args: list[str], *, stdin: bytes | None = None,
                      time_limit: float = 120.0, cwd: pathlib.Path | None = None) -> tuple[bytes, bytes]:
    try:
        proc = await asyncio.create_subprocess_exec(
            *args, stdin=asyncio.subprocess.PIPE if stdin is not None else asyncio.subprocess.DEVNULL,
            stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE, cwd=cwd)
    except FileNotFoundError as e:
        raise PermanentError("missing_binary", f"{args[0]} is not installed") from e
    try:
        out, err = await asyncio.wait_for(proc.communicate(stdin), timeout=time_limit)
    except TimeoutError as e:
        proc.kill()
        await proc.wait()
        raise TransientError("subprocess_timeout", f"{args[0]} exceeded {time_limit}s") from e
    except asyncio.CancelledError:
        proc.kill()
        raise
    if proc.returncode != 0:
        raise PermanentError("subprocess_failed", f"{args[0]} exited {proc.returncode}: {err.decode()[-400:]}")
    return out, err


# A file from outside may be a playlist that points FFmpeg at other files or addresses. Only plain video
# containers on this disk are opened.
UPLOADED = ("-protocol_whitelist", "file", "-format_whitelist", "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm")


async def probe(path: pathlib.Path, *limits: str) -> dict:
    out = await run(["ffprobe", "-v", "error", *limits, "-print_format", "json", "-show_format",
                     "-show_streams", str(path)], time_limit=30)
    return json.loads(out)


async def duration_seconds(path: pathlib.Path) -> float:
    info = await probe(path)
    d = float(info.get("format", {}).get("duration") or 0)
    if d <= 0:
        raise PermanentError("bad_media", f"{path.name} has no measurable duration")
    return round(d, 3)
