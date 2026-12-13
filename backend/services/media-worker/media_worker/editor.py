"""Tony's hands (ADR 0012, slices E2 and E4): runs the Creator Editor.

The Editor is the owner's Python and FFmpeg pipeline. It stays where it is
(`EDITOR_HOME`), with its footage, fonts and outputs outside git; this module
only calls its scripts, each as a subprocess argument array, never a shell
string. Core-api has already validated the params and run Editor Guard's check
before a run reaches here.

`scan` is read-only: it lists creators, projects, versions, QC results and the
creator memory from Opti Brain, which is what the dashboard's Editor page shows.
"""

from __future__ import annotations

import asyncio
import json
import os
import pathlib
from typing import Any

from contentos_worker import PermanentError, brain
from contentos_worker.skills import SkillEnvelope

LOG_TAIL = 4_000
# What each operation needs from the agent's tool grant (ADR 0002).
OP_TOOLS = {
    "scan": ["storage.read"], "tracker": ["storage.read", "storage.write"],
    "transcribe": ["storage.read", "storage.write"], "audit": ["storage.read", "ffmpeg.probe"],
    "qc": ["storage.read", "ffmpeg.probe"],
    "render": ["storage.read", "ffmpeg.render", "storage.write"],
    "thumbnails": ["storage.read", "ffmpeg.render", "storage.write"],
    "promote": ["storage.read", "storage.write"],
}


def editor_home() -> pathlib.Path:
    p = os.environ.get("EDITOR_HOME")
    if not p or not (pathlib.Path(p) / "edit_reel.py").is_file():
        raise PermanentError("editor_not_configured", "EDITOR_HOME does not point at the Creator Editor folder")
    return pathlib.Path(p)


def _json(path: pathlib.Path) -> Any:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def _project_dir(home: pathlib.Path, creator: str, project: str) -> pathlib.Path:
    root = (home / "creators").resolve()
    d = (root / creator / project).resolve()
    # Core-api only lets plain names through; this is the second lock on the same door.
    if d.parent.parent != root or not d.is_dir():
        raise PermanentError("project_not_found", f"no project '{project}' for creator '{creator}'")
    return d


def _version(vdir: pathlib.Path, published: dict) -> dict[str, Any]:
    qc = _json(vdir / "qc.json") or {}
    meta = _json(vdir / "version.json") or {}
    videos = [{"file": name, "passed": bool(r.get("pass")),
               "failed_checks": sorted(k for k, c in (r.get("checks") or {}).items() if not c.get("pass"))}
              for name, r in qc.items() if isinstance(r, dict)]
    return {"version": vdir.name, "styles": sorted((meta.get("outputs") or {}).keys()), "videos": videos,
            "qc": "none" if not videos else ("passed" if all(v["passed"] for v in videos) else "failed"),
            "published": vdir.name in published}


def _project(pdir: pathlib.Path) -> dict[str, Any]:
    meta = _json(pdir / "project.json") or {}
    edited = pdir / "edited"
    published = _json(edited / "versions" / "published.json") or {}
    versions = sorted((d for d in (edited / "versions").glob("*/") if d.name != "__pycache__"),
                      key=lambda d: d.stat().st_mtime, reverse=True) if (edited / "versions").is_dir() else []
    changelog = _json(edited / "versions" / "changelog.json") or []
    raw = pdir / "raw"
    return {
        "name": pdir.name, "title": meta.get("title") or pdir.name, "brand": meta.get("brand") or "",
        "has_brief": (pdir / "BRIEF.md").is_file(),
        "raw_clips": sum(1 for f in raw.iterdir() if f.is_file()) if raw.is_dir() else 0,
        "parts": sorted(f.stem for f in (pdir / "parts").glob("part*.py")) if (pdir / "parts").is_dir() else [],
        "in_review": sorted(f.name for f in (edited / "review").glob("*.mp4")) if (edited / "review").is_dir() else [],
        "folders": sorted(d.name for d in edited.glob("Part *") if d.is_dir()) if edited.is_dir() else [],
        "versions": [_version(v, published) for v in versions],
        "changes": [{k: str(c.get(k, ""))[:300] for k in ("version", "date", "change", "reason", "source")}
                    for c in changelog[-5:] if isinstance(c, dict)][::-1],
    }


def scan(home: pathlib.Path) -> dict[str, Any]:
    creators = []
    root = home / "creators"
    for cdir in sorted(d for d in root.iterdir() if d.is_dir()) if root.is_dir() else []:
        meta = _json(cdir / "creator.json") or {}
        creators.append({
            "name": cdir.name, "person": meta.get("person") or "",
            "memory": brain.creator_memory(meta.get("brain_workspace") or cdir.name),
            "projects": [_project(p) for p in sorted(d for d in cdir.iterdir() if d.is_dir())],
        })
    return {"op": "scan", "creators": creators, "brain_connected": brain.brain_home() is not None}


def _commands(home: pathlib.Path, p: dict[str, Any]) -> list[list[str]]:
    """The script calls for one operation, as argument arrays."""
    ws = ["--creator", p["creator"], "--project", p["project"]]
    version, part, style = p.get("version"), str(p.get("part") or 1), p.get("style")
    match p["op"]:
        case "transcribe":
            return [["transcribe_raw.py", *ws]]
        case "tracker":
            return [["make_tracker.py", *ws]]
        case "render":
            note = f"{p.get('note', '')} (source: {p.get('feedback_source', 'unknown')})"
            return [["edit_reel.py", *ws, "--part", part, "--style", style or "all", "--version", version,
                     "--note", note]]
        case "audit":
            return [["audit_cuts.py", *ws, "--version", version, "--style", style or "clean"]]
        case "thumbnails":
            return [["make_thumbnails.py", *ws, "--version", version, "--part", part, "--style", style or "all"]]
        case "promote":
            return [["promote.py", *ws, version, *(["--published"] if p.get("published") else [])]]
        case "qc":
            review = _project_dir(home, p["creator"], p["project"]) / "edited" / "review"
            videos = sorted(review.glob(f"*_{version}.mp4"))
            if not videos:
                raise PermanentError("nothing_to_check", f"no {version} videos in the review folder")
            return [["qc_reel.py", *ws, str(v), "--version", version] for v in videos]
    raise PermanentError("unsupported_op", f"unknown editor operation {p['op']!r}")


async def _run(home: pathlib.Path, args: list[str]) -> tuple[int, str]:
    env = {**os.environ, "PYTHONIOENCODING": "utf-8", "PYTHONUNBUFFERED": "1"}
    proc = await asyncio.create_subprocess_exec(
        os.environ.get("EDITOR_PYTHON") or "python", *args, cwd=home, env=env,
        stdin=asyncio.subprocess.DEVNULL, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.STDOUT)
    try:
        out, _ = await proc.communicate()
    except asyncio.CancelledError:
        proc.kill()  # timed out or the worker is stopping: don't leave a render running
        raise
    return proc.returncode or 0, out.decode("utf-8", "replace")[-LOG_TAIL:]


async def run_editor(env: SkillEnvelope) -> tuple[dict[str, Any], int, str]:
    p = env.input.params or {}
    op = p.get("op")
    missing = [t for t in OP_TOOLS.get(op, []) if t not in env.agent.allowed_tools]
    if op not in OP_TOOLS or missing:
        raise PermanentError("tool_not_permitted" if missing else "unsupported_op",
                             f"agent {env.agent.slug} v{env.agent.version} cannot run {op!r}"
                             + (f": lacks {', '.join(missing)}" if missing else ""))
    home = editor_home()
    if op == "scan":
        return await asyncio.to_thread(scan, home), 0, "editor"
    _project_dir(home, p["creator"], p["project"])
    steps, passed = [], True
    for args in _commands(home, p):
        code, tail = await _run(home, args)
        steps.append({"script": args[0], "exit_code": code, "log": tail})
        passed = passed and code == 0
        # QC reports a failed check with exit 1: that is a result, not a crash.
        if code != 0 and op != "qc":
            raise PermanentError("editor_failed", f"{args[0]} exited {code}: {tail[-600:]}")
    return {"op": op, "creator": p["creator"], "project": p["project"], "version": p.get("version"),
            "passed": passed, "steps": steps}, 0, "editor"
