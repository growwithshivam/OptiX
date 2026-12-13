"""Ingest worker: the mock niche, and claim → collect → submit / fail flows."""

import asyncio
import json
from datetime import UTC, datetime, timedelta
from statistics import median

import httpx

from contentos_worker.client import CoreClient
from contentos_worker.errors import PermanentError, TransientError
from ingest_worker import runner
from ingest_worker.connectors import Batch, MockConnector, build_connectors
from ingest_worker.connectors.mock import THEMES

NOW = datetime(2026, 12, 9, 12, 0, tzinfo=UTC)
SOURCE = {"run_id": "r1", "lease_token": "L1", "connector": "mock", "source_type": "search",
          "source_key": "home fitness", "configuration": {}, "brand": {"niche": "home fitness"}}


async def test_mock_collect_is_deterministic_and_plants_a_rising_theme():
    a = await MockConnector(NOW).collect(SOURCE)
    b = await MockConnector(NOW).collect(SOURCE)
    assert a.items == b.items
    assert len(a.creators) == 4
    assert 40 <= len(a.items) <= 60
    def final(it):  # the planted lifetime views, encoded in the mock id
        return int(it["external_id"].split("-")[-1])

    week_ago = NOW - timedelta(days=7)
    recent = [it for it in a.items if datetime.fromisoformat(it["published_at"]) > week_ago]
    creators_by_theme: dict[int, set[str]] = {}
    for it in recent:
        creators_by_theme.setdefault(it["raw_fields"]["theme"], set()).add(it["creator_external_id"])
    rising = [t for t, cs in creators_by_theme.items() if len(cs) >= 3]
    assert len(rising) == 1, "exactly one theme is rising across three creators"
    for it in recent:
        if it["raw_fields"]["theme"] != rising[0]:
            continue
        older = [final(i) for i in a.items
                 if i["creator_external_id"] == it["creator_external_id"] and i not in recent]
        assert final(it) > 4 * median(older), "rising uploads beat their creator's typical video"


async def test_observations_are_monotonic_dated_and_never_invent_unknown_metrics():
    batch = await MockConnector(NOW).collect(SOURCE)
    for it in batch.items:
        obs = it["observations"]
        assert obs, it
        times = [o["captured_at"] for o in obs]
        assert times == sorted(times)
        views = [o["views"] for o in obs]
        assert views == sorted(views)
        assert all("shares" not in o and "saves" not in o for o in obs), "unknown metrics are absent, not zero"
        assert it["published_at"] <= times[0]


async def test_snapshot_continues_the_same_curve():
    conn = MockConnector(NOW)
    batch = await conn.collect(SOURCE)
    it = batch.items[0]
    later = MockConnector(NOW + timedelta(hours=6))
    out = await later.snapshot([{"item_id": "i1", "external_id": it["external_id"]},
                                {"item_id": "i2", "external_id": "bogus"}])
    assert out.results[0]["observation"]["views"] >= it["observations"][-1]["views"]
    assert out.results[1] == {"item_id": "i2", "missing": True}


def test_live_connectors_are_opt_in():
    assert set(build_connectors({})) == {"mock"}
    try:
        build_connectors({"INGEST_LIVE_CONNECTORS": "scraper9000"})
    except RuntimeError as e:
        assert "unknown" in str(e)
    else:
        raise AssertionError("unknown live connector accepted")


class FakeCore:
    def __init__(self, sources):
        self.sources = sources
        self.calls: list[tuple[str, dict]] = []

    def handler(self, req: httpx.Request) -> httpx.Response:
        body = json.loads(req.content or b"{}")
        self.calls.append((req.url.path, body))
        if req.url.path == "/internal/ingestion/claim":
            return httpx.Response(200, json={"items": self.sources})
        if req.url.path.endswith("/results") and "/ingestion/" in req.url.path:
            return httpx.Response(200, json={"saved": len(body["items"]), "deduplicated": 0, "rejected": 0,
                                             "snapshots": 0})
        if req.url.path.endswith("/fail"):
            return httpx.Response(200, json={"disabled": False, "backoff_until": "2026-12-09T13:00:00Z"})
        if req.url.path == "/internal/snapshots/claim":
            return httpx.Response(200, json={"lease_token": "S", "connector": body["connector"], "items": []})
        return httpx.Response(404)


def client(core: FakeCore) -> CoreClient:
    return CoreClient("http://core", "t", transport=httpx.MockTransport(core.handler))


class Failing:
    is_mock = True

    def __init__(self, exc, name="mock"):
        self.exc, self.name = exc, name

    async def collect(self, source):
        raise self.exc

    async def snapshot(self, items):
        raise self.exc


async def test_collect_submits_results_with_the_lease():
    core = FakeCore([SOURCE])
    n = await runner.collect_once(client(core), {"mock": MockConnector(NOW)})
    assert n == 1
    path, body = core.calls[-1]
    assert path == "/internal/ingestion/runs/r1/results"
    assert body["lease_token"] == "L1" and body["items"] and body["creators"]


async def test_errors_are_reported_with_their_retry_class():
    cases = [
        (TransientError("rate_limited", "429", retry_after_seconds=120), True, "rate_limited", 120),
        (PermanentError("quota_exhausted", "daily quota"), False, "quota_exhausted", None),
        (ValueError("bug"), True, "connector_error", None),
        (TransientError("fetch_upstream", "429", retry_after_seconds=float("9" * 400)), True, "fetch_upstream", 86_400),
    ]
    for exc, retryable, code, after in cases:
        core = FakeCore([SOURCE])
        assert await runner.collect_once(client(core), {"mock": Failing(exc)}) == 0
        path, body = core.calls[-1]
        assert path == "/internal/ingestion/runs/r1/fail"
        assert (body["retryable"], body["code"], body.get("retry_after_seconds")) == (retryable, code, after)


def test_batch_body_carries_the_lease():
    assert Batch(items=[{"x": 1}]).body("L")["lease_token"] == "L"
    assert len(THEMES) >= 6


def test_youtube_needs_both_the_opt_in_and_a_key():
    assert "youtube_data" not in build_connectors({"YOUTUBE_API_KEY": "k"}), "a key alone does not turn it on"
    try:
        build_connectors({"INGEST_LIVE_CONNECTORS": "youtube_data"})
    except RuntimeError as e:
        assert "YOUTUBE_API_KEY" in str(e)
    else:
        raise AssertionError("opt-in without a key accepted")
    assert "youtube_data" in build_connectors({"INGEST_LIVE_CONNECTORS": "youtube_data", "YOUTUBE_API_KEY": "k"})


async def test_a_stuck_source_does_not_hold_up_the_next(monkeypatch):
    class Stuck(Failing):
        async def collect(self, source):
            await asyncio.sleep(60)

    monkeypatch.setattr(runner, "SOURCE_SECONDS", 0.05)
    core = FakeCore([{**SOURCE, "connector": "stuck"}, {**SOURCE, "run_id": "r2"}])
    assert await runner.collect_once(client(core), {"stuck": Stuck(None, "stuck"), "mock": MockConnector(NOW)}) == 1
    assert core.calls[1][1]["code"] == "source_timeout" and core.calls[1][1]["retryable"]
    assert core.calls[2][0] == "/internal/ingestion/runs/r2/results"
