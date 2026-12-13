"""Slice 13: discovery candidates, batch scoring, and the claim → submit loop."""

import json
from datetime import date

import httpx
import pytest

from ai_worker import discovery
from contentos_worker.client import CoreClient
from contentos_worker.providers import MockTextProvider

BRAND = {"name": "Test brand", "language": "en", "audience": "D2C operators and growth marketers",
         "voice": "direct", "style": "faceless explainer"}
BRAND_ID = "00000000-0000-4000-8000-0000000000b1"
LEASE = "00000000-0000-4000-8000-0000000000b2"


def test_mock_candidates_are_deterministic_dated_and_include_a_near_duplicate():
    a = discovery.mock_candidates(BRAND, date(2026, 12, 4))
    b = discovery.mock_candidates(BRAND, date(2026, 12, 4))
    assert a == b
    assert a != discovery.mock_candidates(BRAND, date(2026, 12, 5)), "a new day brings new ideas"
    assert 5 <= len(a) <= 12
    assert all(c.sources and c.sources[0].url.startswith("https://") for c in a)
    assert all(c.sources[0].published_at for c in a), "candidates are dated"
    keys = [" ".join("".join(ch for ch in c.title.lower() if ch.isalnum() or ch.isspace()).split()) for c in a]
    assert len(set(keys)) < len(keys), "a near-duplicate exercises de-duplication downstream"


async def test_candidates_are_scored_in_one_validated_batch():
    provider = MockTextProvider()
    cands = discovery.mock_candidates(BRAND, date(2026, 12, 4))
    scored, gen = await discovery.score(provider, BRAND, cands)
    assert len(scored) == len(cands)
    for s in scored:
        for dim in ("relevance", "business", "momentum", "originality", "feasibility", "monetization"):
            assert 0 <= s["scores"][dim] <= 10
        assert s["rationale"]
        assert s["synthetic"] is True
    assert len(provider.calls) == 1, "one model call scores the whole batch"
    assert gen.provenance["mock"] is True


class FakeCore:
    def __init__(self, items):
        self.items = items
        self.calls = []

    def handler(self, request: httpx.Request) -> httpx.Response:
        body = json.loads(request.content or b"{}")
        self.calls.append((request.url.path, body))
        if request.url.path.endswith("/discovery/claim"):
            items, self.items = self.items, []
            return httpx.Response(200, json={"items": items})
        if request.url.path.endswith("/results"):
            return httpx.Response(200, json={"inserted": len(body["topics"]), "merged": 0})
        return httpx.Response(404)


async def test_one_pass_claims_due_brands_and_submits_with_the_lease():
    fake = FakeCore([{"brand_id": BRAND_ID, "workspace_id": "w", "lease_token": LEASE, "brand": BRAND}])
    client = CoreClient("http://core", "secret", transport=httpx.MockTransport(fake.handler))
    n = await discovery.run_once(client, MockTextProvider(), today=date(2026, 12, 4))
    assert n == 1
    path, body = fake.calls[-1]
    assert path == f"/internal/discovery/{BRAND_ID}/results"
    assert body["lease_token"] == LEASE
    assert body["topics"] and set(body["topics"][0]) == {"title", "sources", "scores", "rationale", "synthetic"}
    # Nothing due: nothing submitted.
    assert await discovery.run_once(client, MockTextProvider(), today=date(2026, 12, 4)) == 0
    assert sum(1 for p, _ in fake.calls if p.endswith("/results")) == 1


async def test_real_sources_are_refused_until_configured():
    class Real(MockTextProvider):
        is_mock = False

    with pytest.raises(discovery.NotConfigured):
        await discovery.candidates_for(Real(), BRAND, date(2026, 12, 4))


async def test_a_batch_that_skips_a_candidate_is_repaired_once_then_refused():
    class Skipper(MockTextProvider):
        @staticmethod
        def _build_topic_score(ctx):
            out = MockTextProvider._build_topic_score(ctx)
            out["items"] = out["items"][1:]  # drops candidate 0 every time
            return out

    provider = Skipper()
    with pytest.raises(Exception, match="exactly once"):
        await discovery.score(provider, BRAND, discovery.mock_candidates(BRAND, date(2026, 12, 4)))
    assert len(provider.calls) == 2, "one original call plus one bounded repair"


async def test_vidiq_supplies_linked_candidates_when_a_key_is_set(monkeypatch):
    from fake_vidiq import client

    calls = []
    monkeypatch.setattr(discovery.vidiq, "from_env", lambda: client(calls))
    monkeypatch.delenv("VIDIQ_DISCOVERY", raising=False)
    mock = await discovery.candidates_for(MockTextProvider(), BRAND, date(2026, 12, 4))
    assert calls == [] and mock[0].sources[0].source_name == "mock-feed", "daily discovery spend is opt-in"
    monkeypatch.setenv("VIDIQ_DISCOVERY", "true")
    cands = await discovery.candidates_for(MockTextProvider(), BRAND, date(2026, 12, 4))
    assert calls == ["vidiq_trending_videos", "vidiq_instagram_tiktok_outlier_search"]
    assert [c.title for c in cands] == ["I automated my reports", "@maker: One team stopped copying."]
    short, reel = (c.sources[0] for c in cands)
    assert (short.source_name, short.url) == ("vidiq:youtube", "https://www.youtube.com/watch?v=abc123")
    assert short.title == "I automated my reports · viewCount: 1200000."
    assert short.published_at == "2026-11-20T10:00:00Z"
    assert (reel.source_name, reel.url) == ("vidiq:instagram", "https://www.instagram.com/reel/R1")
