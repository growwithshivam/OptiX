"""Versioned prompt library loader (backend/prompts/<id>/v<N>.prompt).

File format:
    key: value header lines (id, version, model, schema, temperature)
    ---system
    ...system template...
    ---user
    ...user template...
Templates use string.Template ($name). Rendering fails on missing variables.
"""

from __future__ import annotations

import hashlib
import os
import pathlib
import re
from dataclasses import dataclass
from string import Template


def prompts_dir() -> pathlib.Path:
    env = os.environ.get("PROMPTS_DIR")
    if env:
        return pathlib.Path(env)
    # Repo layout fallback: backend/packages/worker-sdk/contentos_worker -> backend/prompts
    return pathlib.Path(__file__).resolve().parents[3] / "prompts"


@dataclass(frozen=True)
class Prompt:
    id: str
    version: int
    model: str
    schema: str
    temperature: float
    system: str
    user: str
    sha256: str

    def render(self, **variables: str) -> list[dict[str, str]]:
        return [
            {"role": "system", "content": Template(self.system).substitute(variables)},
            {"role": "user", "content": Template(self.user).substitute(variables)},
        ]

    @property
    def ref(self) -> dict[str, object]:
        return {"prompt_id": self.id, "prompt_version": self.version, "prompt_sha256": self.sha256,
                "schema": self.schema}


def parse_prompt(text: str) -> Prompt:
    head, _, rest = text.partition("\n---system\n")
    system, sep, user = rest.partition("\n---user\n")
    if not rest or not sep:
        raise ValueError("prompt must contain ---system and ---user sections")
    meta: dict[str, str] = {}
    for line in head.strip().splitlines():
        k, _, v = line.partition(":")
        meta[k.strip()] = v.strip()
    for required in ("id", "version", "model", "schema"):
        if not meta.get(required):
            raise ValueError(f"prompt header missing '{required}'")
    return Prompt(
        id=meta["id"], version=int(meta["version"]), model=meta["model"], schema=meta["schema"],
        temperature=float(meta.get("temperature", "0")), system=system.strip(), user=user.strip(),
        sha256=hashlib.sha256(text.encode()).hexdigest(),
    )


def load_prompt(prompt_id: str, version: int) -> Prompt:
    path = prompts_dir() / prompt_id / f"v{version}.prompt"
    p = parse_prompt(path.read_text(encoding="utf-8"))
    if p.id != prompt_id or p.version != version:
        raise ValueError(f"{path}: header id/version does not match file location")
    return p


def fence_untrusted(doc_id: str, text: str, limit: int = 4000) -> str:
    """Wrap untrusted text in delimiters it cannot close."""
    cleaned = "".join(ch for ch in text if ch == "\n" or ch == "\t" or ord(ch) >= 32)
    # Any spelling of an evidence tag (case, spaces, slash) is neutralised so the fence can't be closed.
    cleaned = re.sub(r"(?i)<(\s*/?\s*evidence)", r"&lt;\1", cleaned)
    return f'<evidence source_id="{doc_id}">\n{cleaned[:limit]}\n</evidence>'
