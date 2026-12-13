"""Skill agents (ADR 0012, slices E1–E4): the worker side of `skill_runs`.

A text skill renders its versioned prompt (backend/prompts/skill-<slug>/), goes through
generate_structured (schema check plus one repair), and every piece of text
meant for publishing then passes the humanizer. `loop` is the claim, run and
report cycle; a worker passes the handler for its capability.
"""

from __future__ import annotations

import asyncio
import json
import logging
from collections.abc import Awaitable, Callable
from datetime import datetime
from typing import Any
from uuid import UUID

import httpx
from pydantic import BaseModel, ConfigDict, Field, ValidationError

from . import spend
from .errors import LeaseLost, PermanentError, TransientError
from .prompts import fence_untrusted, load_prompt
from .providers.base import TextProvider
from .structured import generate_structured
from .vendor.ig_human import humanize as _h

log = logging.getLogger("contentos.worker")
DEFAULT_PROMPT_VERSION = 1
_LEXICON = _h.load_lexicon()


class SkillAgent(BaseModel):
    """The agent version Rust pinned to this run. Never carries secrets."""
    slug: str
    version: int
    allowed_tools: list[str]
    prompt_versions: dict[str, int] = {}
    timeout_seconds: int


class SkillInput(BaseModel):
    model_config = ConfigDict(extra="forbid")
    request: str
    source: str | None = None
    brand: dict[str, str] | None = None
    job_id: UUID | None = None
    params: dict[str, Any] | None = None  # editor runs (Tony)
    creator: str | None = None  # whose Opti Brain memory to read
    memory: str | None = None  # creator memory from Opti Brain, added by the worker


class SkillEnvelope(BaseModel):
    run_id: UUID
    workspace_id: UUID
    skill: str
    capability: str
    input: SkillInput
    attempt: int
    lease_token: UUID
    lease_until: datetime
    agent: SkillAgent


class Section(BaseModel):
    model_config = ConfigDict(extra="forbid")
    heading: str = Field(min_length=1, max_length=200)
    body: str = Field(min_length=1, max_length=20_000)


class Deliverable(BaseModel):
    model_config = ConfigDict(extra="forbid")
    label: str = Field(min_length=1, max_length=200)
    text: str = Field(min_length=1, max_length=20_000)


class SkillOutput(BaseModel):
    model_config = ConfigDict(extra="forbid")
    title: str = Field(min_length=1, max_length=200)
    summary: str = Field(min_length=1, max_length=2000)
    sections: list[Section] = Field(default_factory=list, max_length=40)
    deliverables: list[Deliverable] = Field(default_factory=list, max_length=40)
    next_steps: list[str] = Field(default_factory=list, max_length=20)


def humanize(text: str) -> tuple[str, dict[str, int]]:
    """The Instagram pack's humanizer: strips invisible characters, machine
    typography and stock AI words. Sentence shape is reported, never rewritten."""
    clean, report = _h.humanize(text, _LEXICON)
    return clean.strip(), {k: len(v) for k, v in report.items()}


def _brand_line(b: dict[str, str] | None) -> str:
    if not b:
        return "none given"
    line = (f"{b.get('name', '')}. Audience: {b.get('audience') or 'not set'}. "
            f"Voice: {b.get('voice') or 'not set'}. Style: {b.get('style') or 'not set'}.")
    # The creator's written guidelines (slice U2), with the version they came from.
    return f"{line}\n{b['guidelines']}" if b.get("guidelines") else line


async def run_text_skill(env: SkillEnvelope, provider: TextProvider) -> tuple[dict[str, Any], int, str]:
    """Run an LLM skill. Returns (output, cost_minor, provider name)."""
    if "llm.text" not in env.agent.allowed_tools:
        raise PermanentError("tool_not_permitted", f"agent {env.agent.slug} v{env.agent.version} lacks llm.text")
    prompt_id = f"skill-{env.skill}"
    prompt = load_prompt(prompt_id, env.agent.prompt_versions.get(prompt_id, DEFAULT_PROMPT_VERSION))
    i = env.input
    gen = await generate_structured(
        provider, prompt,
        {"brand": _brand_line(i.brand), "request": i.request,
         # Pasted text, transcripts and memory are data, fenced so they cannot pose as instructions.
         "source": fence_untrusted("source", i.source, limit=20_000) if i.source else "none",
         "memory": fence_untrusted("memory", i.memory, limit=8_000) if i.memory else "none"},
        SkillOutput,
        mock_context={"skill": env.skill, "request": i.request, "source": i.source or "",
                      "brand": (i.brand or {}).get("name", "")},
    )
    out: SkillOutput = gen.value
    changes = {"invisible": 0, "typographic": 0, "lexical": 0, "structures": 0}
    for d in out.deliverables:
        d.text, report = humanize(d.text)
        for k in changes:
            changes[k] += report.get(k, 0)
    return ({**out.model_dump(), "humanizer": changes, "provenance": gen.provenance, "mock": gen.provenance["mock"]},
            gen.usage.cost_minor, gen.provenance["provider"])


Handler = Callable[[SkillEnvelope], Awaitable[tuple[dict[str, Any], int, str]]]


async def run_once(client, capability: str, handler: Handler, worker_id: str) -> bool:
    """Claim and run one skill run. Returns False when there was nothing to do."""
    raw = await client.claim_skill(worker_id, [capability])
    if raw is None:
        return False
    run_id, token = raw["run_id"], raw["lease_token"]
    spend.start()
    try:
        env = SkillEnvelope.model_validate(raw)
        output, cost, provider = await asyncio.wait_for(handler(env), timeout=env.agent.timeout_seconds)
        await client.complete_skill(run_id, token, output, cost, provider)
        return True
    except LeaseLost:
        log.info(json.dumps({"event": "skill_lease_lost", "run_id": run_id}))
        return True
    except TransientError as e:
        failure = (e.code, str(e), True)
    except PermanentError as e:
        failure = (e.code, str(e), False)
    except ValidationError as e:
        failure = ("invalid_input", str(e)[:500], False)
    except TimeoutError:
        failure = ("timeout", "the skill ran past its time limit", True)
    except httpx.HTTPError:
        raise  # core API trouble: the lease expires and the run is offered again
    except Exception as e:  # noqa: BLE001 - unknown errors are retried, up to the run's attempt limit
        log.exception("skill handler crashed")
        failure = ("internal_error", repr(e)[:500], True)
    try:
        await client.fail_skill(run_id, token, *failure, *spend.one())
    except LeaseLost:
        log.info(json.dumps({"event": "skill_lease_lost", "run_id": run_id}))
    return True


async def loop(client, stop: asyncio.Event, capability: str, handler: Handler, worker_id: str,
               interval: float = 2.0) -> None:
    """Background loop. Errors are logged; an unreported run is re-offered when its lease expires."""
    while not stop.is_set():
        try:
            if await run_once(client, capability, handler, worker_id):
                continue
        except Exception as e:  # noqa: BLE001 - keep the worker alive
            log.warning(json.dumps({"event": "skill_loop_error", "error": repr(e)}))
        try:
            await asyncio.wait_for(stop.wait(), timeout=interval)
        except TimeoutError:
            pass
