"""FFmpeg render template: vertical 1080x1920, 30 fps, H.264 (yuv420p) + AAC,
captions burned into the lower safe area, loudness-normalized audio, SRT
sidecar and a JPEG thumbnail. All FFmpeg calls use argument arrays."""

from __future__ import annotations

import pathlib

from .media import run

W, H, FPS = 1080, 1920, 30
# libass scales SRT styles against PlayResY=288: FontSize 10 ~ 67 px, MarginV 66 ~ 440 px.
CAPTION_STYLE = ("FontName=DejaVu Sans,FontSize=10,Bold=1,PrimaryColour=&H00FFFFFF,OutlineColour=&H00000000,"
                 "BorderStyle=1,Outline=2,Shadow=0,Alignment=2,MarginV=66")
RENDER_THREADS = "2"
RENDER_TIME_LIMIT = 600.0


def _check_safe_path(p: pathlib.Path) -> str:
    s = str(p)
    # Paths go inside an FFmpeg filtergraph; allow only characters with no filter meaning.
    if not all(c.isalnum() or c in "/_-." for c in s):
        raise ValueError(f"unsafe path for filtergraph: {s!r}")
    return s


def build_render_args(scenes: list[dict], srt: pathlib.Path, out: pathlib.Path) -> list[str]:
    """scenes: [{image: Path, audio: Path, duration: float}] in order."""
    args = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", "-nostdin"]
    for sc in scenes:
        args += ["-loop", "1", "-framerate", str(FPS), "-t", f"{sc['duration']:.3f}", "-i", str(sc["image"])]
        args += ["-i", str(sc["audio"])]
    parts, concat_in = [], []
    for i in range(len(scenes)):
        v, a = 2 * i, 2 * i + 1
        parts.append(f"[{v}:v]scale={W}:{H}:force_original_aspect_ratio=decrease,"
                     f"pad={W}:{H}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps={FPS},format=yuv420p[v{i}]")
        parts.append(f"[{a}:a]aresample=44100,aformat=sample_fmts=fltp:channel_layouts=stereo[a{i}]")
        concat_in.append(f"[v{i}][a{i}]")
    parts.append(f"{''.join(concat_in)}concat=n={len(scenes)}:v=1:a=1[vc][ac]")
    # Bare file name (FFmpeg runs in srt.parent): Windows paths contain ':' and '\', which the filtergraph rejects.
    parts.append(f"[vc]subtitles=filename={_check_safe_path(pathlib.Path(srt.name))}:force_style='{CAPTION_STYLE}'[vout]")
    parts.append("[ac]loudnorm=I=-16:TP=-1.5:LRA=11,aresample=44100[aout]")
    args += ["-filter_complex", ";".join(parts), "-map", "[vout]", "-map", "[aout]",
             "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p", "-r", str(FPS),
             "-c:a", "aac", "-b:a", "128k", "-ar", "44100", "-ac", "2",
             "-movflags", "+faststart", "-threads", RENDER_THREADS, str(out)]
    return args


async def render_video(scenes: list[dict], srt: pathlib.Path, out: pathlib.Path) -> None:
    await run(build_render_args(scenes, srt, out), time_limit=RENDER_TIME_LIMIT, cwd=srt.parent)


async def make_thumbnail(video: pathlib.Path, out: pathlib.Path, at: float = 0.5) -> None:
    await run(["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", "-nostdin", "-ss", f"{at:.2f}", "-i", str(video),
               "-frames:v", "1", "-q:v", "3", str(out)], time_limit=60)
