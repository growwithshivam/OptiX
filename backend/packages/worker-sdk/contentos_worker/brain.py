"""Opti Brain adapter (ADR 0012, slice E4): creator memory for the editor agents.

The Brain is a folder of Markdown (QEVIORA_BRAIN). Agents may read exactly one
part of it: `vault/Creators/<Creator>/README.md` (profile and standing rules)
and `LOG.md` (the append-only edit log). Everything else in the vault, such as
business notes and journals, is never opened here. Writing goes through the
Brain's own `tools/brain.py log`, so the Brain keeps owning its file format.
"""

from __future__ import annotations

import os
import pathlib
import subprocess
import sys

MAX_CHARS = 8_000
EDITOR = "Creator Editor"


def brain_home() -> pathlib.Path | None:
    p = os.environ.get("QEVIORA_BRAIN")
    return pathlib.Path(p) if p else None


def _creator_dir(creator: str) -> pathlib.Path | None:
    home = brain_home()
    if home is None or not creator or any(c in creator for c in '\\/:*?"<>|') or creator.strip(". ") != creator:
        return None
    root = (home / "vault" / "Creators").resolve()
    d = (root / creator).resolve()
    return d if d.parent == root and d.is_dir() else None


def creator_memory(creator: str, log_lines: int = 15) -> str | None:
    """The creator's profile, standing rules and recent log, or None when there is no such workspace."""
    d = _creator_dir(creator)
    if d is None:
        return None
    readme = d / "README.md"
    text = readme.read_text(encoding="utf-8").rstrip() if readme.is_file() else ""
    log = d / "LOG.md"
    rows = [ln for ln in log.read_text(encoding="utf-8").splitlines() if ln.startswith("| 2")] if log.is_file() else []
    recent = "\n".join(rows[-log_lines:]) or "(no events yet)"
    return f"{text}\n\n## Recent log\n\n{recent}"[:MAX_CHARS]


def log_event(creator: str, event: str, summary: str, project: str = "") -> bool:
    """Append one line to the creator's log through the Brain's own tool. Never raises."""
    home = brain_home()
    if _creator_dir(creator) is None or home is None:
        return False
    tool = home / "tools" / "brain.py"
    if not tool.is_file():
        return False
    try:
        r = subprocess.run(  # argument array, never a shell string
            [os.environ.get("EDITOR_PYTHON") or sys.executable, str(tool), "log", "--editor", EDITOR,
             "--event", event, "--summary", summary[:300], "--creator", creator, "--project", project],
            capture_output=True, timeout=30, check=False)
        return r.returncode == 0
    except (OSError, subprocess.SubprocessError):
        return False
