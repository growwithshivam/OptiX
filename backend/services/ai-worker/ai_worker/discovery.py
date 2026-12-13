"""Slice 13 (ADR 0006): topic discovery. Rust leases due brands; this worker
gathers candidates (deterministic mock sources until real RSS/YouTube sources
are approved), scores them in one structured LLM call, and submits them. Rust
validates, weights, de-duplicates and plans; nothing here writes state."""

from __future__ import annotations

import asyncio
import hashlib
import json
import logging
import os
from datetime import UTC, date, datetime, time
from typing import Any

from pydantic import BaseModel, ConfigDict, Field

from contentos_worker import vidiq
from contentos_worker.client import CoreClient
from contentos_worker.errors import LeaseLost
from contentos_worker.prompts import fence_untrusted, load_prompt
from contentos_worker.providers import TextProvider
from contentos_worker.schemas import ContentIssues
from contentos_worker.structured import Generation, generate_structured

log = logging.getLogger("contentos.discovery")
PROMPT_VERSION = 1

# Theme pool for mock discovery; each day draws a different, deterministic slice.
_THEMES = [
    "Automate competitor price tracking",
    "Turn one webinar into ten short videos",
    "WhatsApp flows that recover abandoned carts",
    "A weekly marketing report that writes itself",
    "Spot ad creative fatigue before ROAS drops",
    "Using AI agents to triage customer support",
    "Cohort retention for D2C brands, explained",
    "Pricing experiments small brands can run safely",
    "Building a content calendar from search demand",
    "First-party data after third-party cookies",
    "Attribution when every channel claims the sale",
    "Automating influencer outreach without spam",
]


class NotConfigured(RuntimeError):
    """Real discovery sources are not configured or approved yet."""


class SourceRef(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    url: str
    title: str
    source_name: str
    published_at: str


class Candidate(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    title: str
    sources: tuple[SourceRef, ...]


class TopicScore(BaseModel):
    model_config = ConfigDict(extra="forbid")
    index: int = Field(ge=0)
    relevance: int = Field(ge=0, le=10)
    business: int = Field(ge=0, le=10)
    momentum: int = Field(ge=0, le=10)
    originality: int = Field(ge=0, le=10)
    feasibility: int = Field(ge=0, le=10)
    monetization: int = Field(ge=0, le=10)
    rationale: str = Field(min_length=3, max_length=300)


class TopicScoreBatch(BaseModel):
    model_config = ConfigDict(extra="forbid")
    items: list[TopicScore] = Field(max_length=50)


def mock_candidates(brand: dict[str, Any], day: date) -> list[Candidate]:
    """Deterministic, dated synthetic candidates for one brand and day. One
    near-duplicate is included on purpose so de-duplication is exercised."""
    seed = int(hashlib.sha256(f"{brand['name']}|{day.isoformat()}".encode()).hexdigest(), 16)
    start = seed % len(_THEMES)
    picks = [_THEMES[(start + i) % len(_THEMES)] for i in range(6)]
    published = datetime.combine(day, time(6, 0), tzinfo=UTC).isoformat()
    out = []
    for i, title in enumerate(picks + [picks[0].upper() + "!"]):
        slug = hashlib.sha256(f"{title}|{day}".encode()).hexdigest()[:10]
        out.append(Candidate(title=title, sources=(SourceRef(
            url=f"https://example.invalid/mock-feed/{day.isoformat()}/{slug}", title=f"Mock item {i + 1}: {title}",
            source_name="mock-feed", published_at=published),)))
    return out


async def vidiq_candidates(v: vidiq.Vidiq, brand: dict[str, Any]) -> list[Candidate]:
    """Trending Shorts and breakout Reels for the brand's niche; only rows with a link can be a source."""
    query = brand.get("niche") or brand.get("audience") or brand["name"]
    now = datetime.now(UTC).isoformat()
    seen: dict[str, Candidate] = {}
    items = await v.call("trending_videos", {"videoFormat": "short", "titleQuery": query, "limit": 8})
    items += await v.call("instagram_tiktok_outlier_search",
                          vidiq.instagram_args(query, brand.get("audience") or query))
    for it in items:
        if it["url"].startswith("https://"):
            seen.setdefault(it["url"], Candidate(title=it["title"][:200], sources=(SourceRef(
                url=it["url"][:500], title=" · ".join(filter(None, [it["title"], vidiq.metrics_text(it)]))[:300],
                source_name=f"vidiq:{it['kind']}", published_at=it["published_at"] or now),)))
    return list(seen.values())


async def candidates_for(provider: TextProvider, brand: dict[str, Any], day: date) -> list[Candidate]:
    # Opt-in: discovery runs daily for every brand, about 10 vidIQ credits each time.
    v = vidiq.from_env() if os.environ.get("VIDIQ_DISCOVERY", "").lower() == "true" else None
    if v:
        return await vidiq_candidates(v, brand)
    if not provider.is_mock:
        # Without a vidIQ key there is no real discovery source (RSS feeds are not wired yet).
        raise NotConfigured("real discovery sources are not configured")
    return mock_candidates(brand, day)


async def score(provider: TextProvider, brand: dict[str, Any],
                cands: list[Candidate]) -> tuple[list[dict[str, Any]], Generation]:
    """Score all candidates in one structured call; returns submission-ready topics."""
    listing = "\n\n".join(fence_untrusted(f"c{i}", f"[{i}] {c.title}\n{c.sources[0].source_name}, "
                                                    f"{c.sources[0].published_at}", 600)
                          for i, c in enumerate(cands))

    def check(out: TopicScoreBatch) -> None:
        # ContentIssues triggers the one bounded repair attempt in generate_structured.
        if sorted(s.index for s in out.items) != list(range(len(cands))):
            raise ContentIssues(["scores must cover every candidate index exactly once"])

    gen = await generate_structured(
        provider, load_prompt("topic_score", PROMPT_VERSION),
        {"audience": brand.get("audience") or "operators", "voice": brand.get("voice") or "direct",
         "candidates": listing},
        TopicScoreBatch, check=check, mock_context={"titles": [c.title for c in cands]},
    )
    batch: TopicScoreBatch = gen.value
    by_index = {s.index: s for s in batch.items}
    synthetic = bool(gen.provenance.get("mock"))
    topics = []
    for i, c in enumerate(cands):
        s = by_index[i]
        topics.append({
            "title": c.title,
            "sources": [src.model_dump() for src in c.sources],
            "scores": {k: getattr(s, k) for k in ("relevance", "business", "momentum", "originality",
                                                   "feasibility", "monetization")},
            "rationale": s.rationale,
            "synthetic": synthetic,
        })
    return topics, gen


async def run_once(client: CoreClient, provider: TextProvider, *, today: date | None = None) -> int:
    """One pass: claim due brands, discover and score, submit. Returns brands submitted."""
    done = 0
    for due in await client.claim_discovery():
        try:
            cands = await candidates_for(provider, due["brand"], today or datetime.now(UTC).date())
            topics, _ = await score(provider, due["brand"], cands)
            await client.submit_discovery(due["brand_id"], due["lease_token"], topics)
            done += 1
        except LeaseLost:
            log.info(json.dumps({"event": "discovery_lease_lost", "brand_id": due["brand_id"]}))
        except NotConfigured as e:
            # The lease expires and the brand is offered again later; nothing is written.
            log.warning(json.dumps({"event": "discovery_not_configured", "error": str(e)}))
    return done


async def loop(client: CoreClient, provider_factory, stop: asyncio.Event, interval: float = 60.0) -> None:
    """Background loop for the AI worker. Errors are logged and retried next interval."""
    while not stop.is_set():
        try:
            n = await run_once(client, provider_factory())
            if n:
                log.info(json.dumps({"event": "discovery_submitted", "brands": n}))
        except Exception as e:  # noqa: BLE001 - keep the worker alive; Rust re-offers unfinished leases
            log.warning(json.dumps({"event": "discovery_error", "error": repr(e)}))
        try:
            await asyncio.wait_for(stop.wait(), timeout=interval)
        except TimeoutError:
            pass
