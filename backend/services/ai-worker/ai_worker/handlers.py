"""AI stage handlers.

research / script / storyboard go through the versioned prompt library, a text
provider (mock by default) and schema + evidence validation with one bounded
repair attempt. Scene assets are produced by the media worker.
"""

from __future__ import annotations

import json

from contentos_worker import PermanentError, StageResult, TaskEnvelope, Usage, brain, skills, vidiq
from contentos_worker.evidence import mock_evidence
from contentos_worker.mock import MOCK_LABEL, prelude
from contentos_worker.prompts import fence_untrusted, load_prompt
from contentos_worker.providers import TextProvider, text_provider_from_env
from contentos_worker.runner import prompt_version
from contentos_worker.schemas import (
    DEFAULT_BANNED,
    TEXT_DENSITY_MAX_CHARS,
    Claim,
    EvidenceDoc,
    ReferencePattern,
    ResearchOutput,
    ScriptOutput,
    StoryboardOutput,
    check_pattern,
    check_research,
    check_script,
    check_storyboard,
)
from contentos_worker.structured import Generation, generate_structured

PROMPT_VERSIONS = {"research": 1, "script": 4, "storyboard": 2, "reference_breakdown": 1}
_provider: TextProvider | None = None


def provider() -> TextProvider:
    global _provider
    if _provider is None:
        _provider = text_provider_from_env()
    return _provider


def set_provider(p: TextProvider | None) -> None:
    """Test hook."""
    global _provider
    _provider = p


def _require(env: TaskEnvelope, stage: str) -> dict:
    out = env.input.upstream.get(stage)
    if not out:
        raise PermanentError("missing_upstream", f"{env.stage} requires {stage} output")
    return out


def _usage(gen: Generation) -> Usage:
    return Usage(provider=gen.provenance["provider"], units=gen.usage.input_tokens + gen.usage.output_tokens,
                 cost_minor=gen.usage.cost_minor, currency=gen.usage.currency)


def _result(env: TaskEnvelope, gen: Generation, output: dict, extra: list[Generation] = ()) -> StageResult:
    """`extra`: further LLM calls made by this stage; each is a separate ledger record."""
    output = {**output, "stage": env.stage, "provenance": gen.provenance, "warnings": gen.warnings}
    if gen.provenance.get("mock"):
        output.update(MOCK_LABEL)
    usage = [_usage(g) for g in (gen, *extra)] if extra else _usage(gen)
    return StageResult(output=output, usage=usage)


def _reference_text(ref) -> str:
    """Everything the operator pasted from the reel; remixes may not copy any of it."""
    return "\n".join([ref.transcript, ref.caption or ""])


async def research(env: TaskEnvelope) -> StageResult:
    await prelude(env)
    p = provider()
    v = vidiq.from_env()
    if v is None and not p.is_mock:
        # Without a vidIQ key there is no real evidence source (RSS/permitted URLs are not wired yet).
        raise PermanentError("not_implemented", "real research sources are not configured")
    ref = env.input.reference
    breakdown = None
    if ref is not None:
        # Swipe-file remix: extract the reference's structure (never its words). Runs first so a
        # rejected breakdown fails the stage before the research call is paid for.
        breakdown = await generate_structured(
            p,
            load_prompt("reference_breakdown",
                        prompt_version(env, "reference_breakdown", PROMPT_VERSIONS["reference_breakdown"])),
            {"reference": fence_untrusted("reference", "\n".join([ref.title, ref.transcript, ref.caption or ""]),
                                          7500)},
            ReferencePattern,
            check=lambda o: check_pattern(o, _reference_text(ref)),
            mock_context={"transcript": ref.transcript},
        )
    evidence = (await vidiq.evidence(v, env.input.topic, env.input.platforms, env.input.brand.audience) if v
                else mock_evidence(env.input.topic))
    prompt = load_prompt("research", prompt_version(env, "research", PROMPT_VERSIONS["research"]))
    gen = await generate_structured(
        p, prompt,
        {"topic": env.input.topic, "audience": env.input.brand.audience,
         "evidence": "\n\n".join(fence_untrusted(d.source_id, f"{d.title}\n{d.excerpt}") for d in evidence)},
        ResearchOutput,
        check=lambda out: check_research(out, evidence),
        mock_context={"evidence": [d.model_dump() for d in evidence]},
    )
    out: ResearchOutput = gen.value
    result = {"topic": env.input.topic, "sources": [d.model_dump() for d in evidence], **out.model_dump()}
    if breakdown is not None:
        result |= {"pattern": breakdown.value.model_dump(), "reference_id": str(ref.id),
                   "pattern_provenance": breakdown.provenance}
    res = _result(env, gen, result, [breakdown] if breakdown else [])
    if v:  # vidIQ credits are a separate ledger record
        res.usage = [*(res.usage if isinstance(res.usage, list) else [res.usage]), v.usage()]
    return res


def banned_for(policy: dict) -> list[str] | None:
    """A creator's never-say list adds to the built-in list. None means built-in only."""
    own = policy.get("banned_phrases")
    return [*DEFAULT_BANNED, *own] if own else None


async def script(env: TaskEnvelope) -> StageResult:
    await prelude(env)
    research_out = _require(env, "research")
    claims = [Claim.model_validate(c) for c in research_out["claims"]]
    banned = banned_for(env.input.brand.policy)
    ref = env.input.reference
    prompt = load_prompt("script", prompt_version(env, "script", PROMPT_VERSIONS["script"]))
    b = env.input.brand
    gen = await generate_structured(
        provider(), prompt,
        {"topic": env.input.topic, "voice": b.voice or "direct, concrete", "style": b.style or "faceless explainer",
         "audience": b.audience or "operators", "guidelines": b.policy.get("guidelines") or "none",
         "target_seconds": str(env.input.target_seconds),
         "language": env.input.language,
         "claims": json.dumps([c.model_dump() for c in claims], ensure_ascii=False, indent=1),
         # Model output derived from untrusted text: fenced like any other untrusted data.
         "pattern": fence_untrusted("pattern", json.dumps(research_out["pattern"], ensure_ascii=False, indent=1))
         if research_out.get("pattern") else "none",
         "draft": fence_untrusted("draft", env.input.draft, 9000) if env.input.draft else "none"},
        ScriptOutput,
        check=lambda out: check_script(out, claims, env.input.target_seconds, banned,
                                       reference_transcript=_reference_text(ref) if ref else None),
        mock_context={"topic": env.input.topic, "target_seconds": env.input.target_seconds,
                      "claims": [c.model_dump() for c in claims]},
    )
    s: ScriptOutput = gen.value
    used = sorted({cid for line in s.body for cid in line.claim_ids})
    by_id = {c.claim_id: c for c in claims}
    return _result(env, gen, {
        **s.model_dump(), "language": env.input.language, "target_seconds": env.input.target_seconds,
        "estimated_seconds": s.estimated_seconds(), "claim_ids": used,
        "citations": sorted({by_id[c].source_id for c in used}),
    })


async def storyboard(env: TaskEnvelope) -> StageResult:
    await prelude(env)
    raw = _require(env, "script")
    s = ScriptOutput.model_validate({k: raw[k] for k in ("hook", "body", "example", "cta")})
    prompt = load_prompt("storyboard", prompt_version(env, "storyboard", PROMPT_VERSIONS["storyboard"]))
    style = env.input.style  # style kit (slice R3); None keeps the defaults
    density = style.text_density if style else None
    max_text = TEXT_DENSITY_MAX_CHARS[density] if density else 42
    notes = (f"Pace {style.pace}/100 (higher means shorter scenes). Text density: {density}"
             + (" (every scene needs on-screen text)" if density == "max" else "")
             + f". Visual elements to favour: {', '.join(style.elements) or 'any'}.") if style else "No style kit."
    gen = await generate_structured(
        provider(), prompt,
        {"lines": json.dumps(s.lines(), ensure_ascii=False, indent=1), "max_text_chars": str(max_text),
         "style_notes": notes},
        StoryboardOutput,
        check=lambda out: check_storyboard(out, s, density),
        mock_context={"lines": s.lines(), "max_text": max_text},
    )
    sb: StoryboardOutput = gen.value
    out = {**sb.model_dump(), "total_estimated_seconds": sb.total_seconds()}
    if style:
        out["style"] = style.model_dump()  # travels downstream (theme) and into the record
    return _result(env, gen, out)


async def run_skill(env: skills.SkillEnvelope):
    """A text skill agent (ADR 0012). With a creator named, it reads that creator's
    Opti Brain memory first and logs what it made afterwards."""
    creator = env.input.creator
    if creator:
        env.input.memory = brain.creator_memory(creator)
    result = await skills.run_text_skill(env, provider())
    if creator and not result[0]["mock"]:
        # Mock output is not real work, so it never goes into the creator's log.
        brain.log_event(creator, env.skill, result[0]["title"])
    return result


HANDLERS = {"research": research, "script": script, "storyboard": storyboard}
__all__ = ["HANDLERS", "EvidenceDoc", "run_skill", "set_provider"]
