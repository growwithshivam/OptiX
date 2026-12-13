"""Radar analysis (ADR 0015): the worker side of `analysis_runs`.

Rust builds every input and evidence pack and validates every result (shape
and cited IDs). This module renders the versioned prompt, runs it through
generate_structured, checks originality for ideas, and reports back. It never
computes a score and never writes state.
"""

from __future__ import annotations

import asyncio
import json
import logging
import os
from typing import Any, Literal

import httpx
from pydantic import BaseModel, ConfigDict, Field, ValidationError

from contentos_worker import spend
from contentos_worker.errors import LeaseLost, PermanentError, TransientError
from contentos_worker.prompts import fence_untrusted, load_prompt
from contentos_worker.providers import TextProvider
from contentos_worker.schemas import ORIGINALITY_MAX_RUN, ContentIssues, longest_shared_run
from contentos_worker.structured import generate_structured

log = logging.getLogger("contentos.radar")
TASKS = ["topic_label", "content_analysis", "opportunity_brief", "idea_generate", "idea_edit"]
# Honest-claims rule (plan §10), mirrored in Rust so a bad output gets one repair before Rust refuses it.
BANNED_PHRASES = ("will go viral", "sure to go viral", "guaranteed to go viral", "guaranteed views",
                  "went viral because", "guaranteed results")


def model_for(task: str) -> str | None:
    """Per-task model from AI_ROUTES (JSON, e.g. {"topic_label": "<model id>"}); None = the prompt default."""
    try:
        routes = json.loads(os.environ.get("AI_ROUTES") or "{}")
    except json.JSONDecodeError:
        log.warning(json.dumps({"event": "ai_routes_invalid"}))
        return None
    m = routes.get(task) if isinstance(routes, dict) else None
    return m if isinstance(m, str) and m else None


def _strings(v: Any) -> list[str]:
    if isinstance(v, str):
        return [v]
    if isinstance(v, dict):
        v = list(v.values())
    return [s for x in v for s in _strings(x)] if isinstance(v, list) else []


def banned_issues(texts: list[str]) -> list[str]:
    return [f'claims must stay factual: "{p}" is not allowed' for t in texts for p in BANNED_PHRASES if p in t.lower()]


class _Strict(BaseModel):
    model_config = ConfigDict(extra="forbid")


class LabelItem(_Strict):
    id: str
    labels: list[str] = Field(min_length=1, max_length=3)
    relevance: float = Field(ge=0, le=10)


class TopicLabelBatch(_Strict):
    items: list[LabelItem]


class Angle(_Strict):
    angle: str = Field(min_length=1, max_length=300)
    why_original: str = Field(min_length=1, max_length=400)


class Hypothesis(_Strict):
    hypothesis: str = Field(min_length=1, max_length=400)
    confidence: float = Field(ge=0, le=1)
    evidence_ids: list[str] = Field(min_length=1)


class OpportunityBrief(_Strict):
    summary: str = Field(min_length=1, max_length=1200)
    audience_promise: str = Field(min_length=1, max_length=400)
    format: str = Field(min_length=1, max_length=80)
    hook_patterns: list[str] = Field(min_length=1, max_length=6)
    angles: list[Angle] = Field(min_length=1, max_length=5)
    hypotheses: list[Hypothesis] = Field(max_length=6)
    limitations: list[str] = Field(max_length=8)


class WhyPoint(_Strict):
    point: str = Field(min_length=1, max_length=300)
    evidence_ids: list[str] = Field(min_length=1)


class ContentAnalysis(_Strict):
    hook: str = Field(min_length=1, max_length=300)
    promise: str = Field(min_length=1, max_length=300)
    structure: list[str] = Field(min_length=1, max_length=8)
    format: Literal["talking_head", "screen_recording", "voiceover_broll", "text_on_screen", "tutorial",
                    "listicle", "story", "other"]
    why_it_may_work: list[WhyPoint] = Field(min_length=1, max_length=6)
    confidence: float = Field(ge=0, le=1)
    limitations: list[str] = Field(max_length=8)
    evidence_ids: list[str] = Field(min_length=1)


class IdeaGeneration(_Strict):
    title: str = Field(min_length=1, max_length=200)
    angle: str = Field(min_length=1, max_length=400)
    hooks: list[str] = Field(min_length=1, max_length=6)
    outline: list[str] = Field(min_length=1, max_length=12)
    script: str = Field(min_length=1, max_length=8000)
    evidence_ids: list[str] = Field(min_length=1)


class IdeaEdit(_Strict):
    texts: list[str] = Field(min_length=1, max_length=2)


def edit_issues(out: IdeaEdit, target: str) -> list[str]:
    """One replacement for a script passage, or two short hooks. Mirrored in Rust."""
    want, limit = (1, 8000) if target == "script" else (2, 300)
    if len(out.texts) != want or any(not 1 <= len(t.strip()) <= limit for t in out.texts):
        return [f"{target} needs exactly {want} text(s) of 1 to {limit} characters"]
    return []


def _evidence_block(pack: list[dict[str, Any]]) -> str:
    # Only measured fields and text go to the model; text is fenced as untrusted data.
    keep = ("title", "platform", "creator", "published_at", "views", "ratio", "matched_age_h", "outlier",
            "excerpt", "kind", "score", "confidence_label", "lifecycle", "components", "synthetic")
    return "\n".join(fence_untrusted(e["id"], json.dumps({k: e[k] for k in keep if k in e}, default=str),
                                     limit=2000) for e in pack)


def _cited_in_pack(ids: list[str], pack: set[str]) -> list[str]:
    return [f"cites {i}, which is not in the evidence" for i in ids if i not in pack]


def originality(out: IdeaGeneration, evidence: list[dict[str, Any]], style: str = "") -> tuple[int, list[str]]:
    """The R1 guard: (longest shared run, issues where any part shares more than 5 consecutive words).
    The creator's own notes are theirs to repeat; the style sample is not."""
    reference = " ".join([f"{e.get('title') or ''}. {e.get('excerpt') or ''}" for e in evidence
                          if e.get("kind") != "note"] + [style])
    longest, issues = 0, []
    for i, text in enumerate([out.title, *out.hooks, *out.outline, out.script]):
        n = longest_shared_run(text, reference)
        longest = max(longest, n)
        if n > ORIGINALITY_MAX_RUN:
            issues.append(f"originality: part {i} shares {n} consecutive words with the evidence or style sample")
    return longest, issues


def idea_issues(out: IdeaGeneration, evidence: list[dict[str, Any]], pack: set[str]) -> list[str]:
    """Cited IDs plus originality (used by tests and the first attempt)."""
    return _cited_in_pack(out.evidence_ids, pack) + originality(out, evidence)[1]


def _raise_if(issues: list[str]) -> None:
    if issues:
        raise ContentIssues(issues)


async def run_analysis(env: dict[str, Any], provider: TextProvider) -> tuple[dict[str, Any], dict[str, Any]]:
    """Run one claimed analysis run. Returns (result, provenance with cost)."""
    task, inp = env["task"], env["input"]
    pack = set(env["evidence_ids"])
    prompt = load_prompt(env["prompt"]["id"], env["prompt"]["version"])
    brand = inp.get("brand") or {}
    if task == "topic_label":
        items = inp["items"]
        gen = await generate_structured(
            provider, prompt,
            {"niche": brand.get("niche") or "not set", "audience": brand.get("audience") or "not set",
             "items": "\n".join(fence_untrusted(i["id"], f"{i['title']}\n{i['description']}", limit=700)
                                for i in items)},
            TopicLabelBatch,
            check=lambda o: _raise_if([f"unknown id {x.id}" for x in o.items if x.id not in pack]),
            mock_context={"items": items, "niche": brand.get("niche") or ""},
            model=model_for(task),
        )
    elif task == "content_analysis":
        item = inp["item"]
        gen = await generate_structured(
            provider, prompt,
            {"niche": brand.get("niche") or "not set", "item": _evidence_block([item])},
            ContentAnalysis,
            check=lambda o: _raise_if(
                _cited_in_pack(o.evidence_ids + [i for w in o.why_it_may_work for i in w.evidence_ids], pack)
                + banned_issues([o.hook, o.promise, *o.structure, *(w.point for w in o.why_it_may_work)])),
            mock_context={"item": item},
            model=model_for(task),
        )
    elif task == "opportunity_brief":
        topic = inp["topic"]
        gen = await generate_structured(
            provider, prompt,
            {"brand": json.dumps(brand), "topic": json.dumps(topic), "evidence": _evidence_block(inp["evidence"])},
            OpportunityBrief,
            check=lambda o: _raise_if(
                [m for h in o.hypotheses for m in _cited_in_pack(h.evidence_ids, pack)]
                + banned_issues(_strings(o.model_dump()))),
            mock_context={"topic": topic["title"], "evidence": inp["evidence"]},
            model=model_for(task),
        )
    elif task == "idea_generate":
        idea, style = inp["idea"], inp.get("style") or ""
        tries = {"n": 0}

        def idea_check(o: IdeaGeneration) -> list[str]:
            # Cited IDs must always be right. Copied wording gets one repair, then ships as a warning (plan §10).
            tries["n"] += 1
            _raise_if(_cited_in_pack(o.evidence_ids, pack))
            issues = originality(o, inp["evidence"], style)[1]
            if issues and tries["n"] == 1:
                raise ContentIssues(issues)
            return issues

        gen = await generate_structured(
            provider, prompt,
            {"brand": json.dumps(brand), "idea": json.dumps(idea), "evidence": _evidence_block(inp["evidence"]),
             "style": fence_untrusted("style", style, limit=5000) if style else "none"},
            IdeaGeneration,
            check=idea_check,
            mock_context={"title": idea["title"], "angle": idea.get("angle") or "", "evidence": inp["evidence"]},
            model=model_for(task),
        )
        longest = originality(gen.value, inp["evidence"], style)[0]
        out = gen.value.model_dump()
        out["originality"] = {"max_shared_run": longest, "limit": ORIGINALITY_MAX_RUN, "warnings": gen.warnings}
        return out, {**gen.provenance, "cost_minor": gen.usage.cost_minor}
    elif task == "idea_edit":
        gen = await generate_structured(
            provider, prompt,
            {"brand": json.dumps(brand), "idea": json.dumps(inp["idea"]), "target": inp["target"],
             "instruction": inp["instruction"],
             "selection": fence_untrusted("passage", inp["selection"], limit=8000) if inp["selection"] else "none"},
            IdeaEdit,
            check=lambda o: _raise_if(edit_issues(o, inp["target"])),
            mock_context={"title": inp["idea"]["title"], "target": inp["target"], "selection": inp["selection"]},
            model=model_for(task),
        )
    else:
        raise PermanentError("unknown_task", task)
    return gen.value.model_dump(), {**gen.provenance, "cost_minor": gen.usage.cost_minor}


async def run_once(client, provider: TextProvider) -> bool:
    env = await client.claim_analysis(TASKS)
    if env is None:
        return False
    run_id, token = env["run_id"], env["lease_token"]
    spend.start()
    try:
        result, prov = await run_analysis(env, provider)
        await client.complete_analysis(run_id, {
            "lease_token": token, "result": result, "provider": prov["provider"], "model": prov["model"],
            "synthetic": bool(prov["mock"]), "cost_minor": prov["cost_minor"]})
        return True
    except LeaseLost:
        log.info(json.dumps({"event": "analysis_lease_lost", "run_id": run_id}))
        return True
    except httpx.HTTPStatusError as e:
        if e.response.status_code == 422:  # Rust refused the result and failed the run itself
            log.warning(json.dumps({"event": "analysis_result_refused", "run_id": run_id,
                                    "detail": e.response.text[:300]}))
            return True
        raise
    except TransientError as e:
        failure = (e.code, str(e), True)
    except PermanentError as e:
        failure = (e.code, str(e), False)
    except (ValidationError, KeyError) as e:
        failure = ("invalid_input", repr(e)[:500], False)
    except httpx.HTTPError:
        raise  # core API trouble: the lease expires and the run is offered again
    except Exception as e:  # noqa: BLE001 - unknown errors are retried up to the run's attempt limit
        log.exception("analysis run crashed")
        failure = ("internal_error", repr(e)[:500], True)
    try:
        await client.fail_analysis(run_id, token, *failure, *spend.one())
    except LeaseLost:
        pass
    return True


async def loop(client, provider_fn, stop: asyncio.Event, interval: float = 3.0) -> None:
    while not stop.is_set():
        try:
            if await run_once(client, provider_fn()):
                continue
        except Exception as e:  # noqa: BLE001 - keep the worker alive
            log.warning(json.dumps({"event": "analysis_loop_error", "error": repr(e)}))
        try:
            await asyncio.wait_for(stop.wait(), timeout=interval)
        except TimeoutError:
            pass
