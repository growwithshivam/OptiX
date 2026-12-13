"""vidIQ discovery connector against a fake MCP transport. No live call."""

import json
from datetime import UTC, datetime

import httpx
import pytest

from contentos_worker import vidiq
from contentos_worker.errors import PermanentError
from ingest_worker.connectors import build_connectors
from ingest_worker.connectors.vidiq import VidiqConnector
from ingest_worker.runner import collect_once

NOW = datetime(2026, 12, 9, 12, 0, tzinfo=UTC)
VIDEOS = {"videos": [{"videoId": "abc123", "videoTitle": "I automated my reports", "viewCount": 1200000,
                      "videoPublishedAt": "2026-11-20T10:00:00Z"},
                     {"videoId": "def456", "videoTitle": "Hidden views", "videoPublishedAt": "2026-11-21T10:00:00Z"}],
          "_credits": {"used": 5}}
REEL = "https://www.instagram.com/reel/R1"
REELS = {"instagram": {"items": [{"url": REEL, "creatorHandle": "maker", "description": "One team stopped copying.",
                                  "views": 90000, "datePosted": "2026-11-21T10:00:00Z"}]}}


def make(calls: list, error: str | None = None):
    def handler(request: httpx.Request) -> httpx.Response:
        msg = json.loads(request.content)
        if "id" not in msg:
            return httpx.Response(202)
        result: dict = {}
        if msg["method"] == "tools/call":
            name = msg["params"]["name"]
            calls.append(name)
            if error:
                result = {"isError": True, "content": [{"type": "text", "text": error}]}
            elif name == "vidiq_instagram_tiktok_outlier_search":
                result = {"content": [{"type": "text", "text": f"**@maker** x\n   {REEL}"}],
                          "_meta": {"widgetData": REELS}}
            else:
                result = {"content": [], "structuredContent": VIDEOS}
        return httpx.Response(200, json={"jsonrpc": "2.0", "id": msg["id"], "result": result})

    return lambda: vidiq.Vidiq("k", "https://mcp.test/mcp", transport=httpx.MockTransport(handler))


SOURCE = {"source_type": "search", "source_key": "report automation",
          "configuration": {"platforms": ["youtube", "instagram"]}}


async def test_collect_maps_rows_counts_credits_and_cost():
    calls: list = []
    conn = VidiqConnector(make(calls), inr_per_credit=2.5, now=NOW)
    batch = await conn.collect(SOURCE)
    assert calls == ["vidiq_outliers", "vidiq_instagram_tiktok_outlier_search"]
    assert batch.quota_units == 10 and batch.cost_minor == 2500
    by = {i["external_id"]: i for i in batch.items}
    assert by["abc123"]["platform"] == "youtube" and by["abc123"]["observations"][0]["views"] == 1200000
    assert by["def456"]["observations"][0]["views"] is None  # unknown, never zero
    assert by["R1"]["platform"] == "instagram" and by["R1"]["observations"][0]["views"] == 90000
    assert batch.body("L")["cost_minor"] == 2500
    # A second run starts a fresh client: the per-run call cap does not accumulate.
    assert (await conn.collect(SOURCE)).quota_units == 10
    assert (await conn.snapshot([{"item_id": "x", "external_id": "abc123"}])).results == []


async def test_failed_paid_call_still_reports_its_spend():
    calls: list = []
    conn = VidiqConnector(make(calls, error="Not enough credits"), inr_per_credit=1.0, now=NOW)
    with pytest.raises(PermanentError) as e:
        await conn.collect(SOURCE)
    assert e.value.code == "budget_exhausted" and conn.spent_minor == 500

    class Core:
        failed: list = []

        async def claim_ingestion(self, connectors, limit):
            return [{"run_id": "r1", "lease_token": "L", "connector": "vidiq", **SOURCE}]

        async def fail_ingestion(self, run, body):
            self.failed.append(body)
            return {}

    core = Core()
    assert await collect_once(core, {"vidiq": conn}) == 0
    assert (core.failed[0]["cost_minor"], core.failed[0]["quota_units"]) == (500, 5)
    assert core.failed[0]["retryable"] is False


async def test_other_source_types_are_refused():
    with pytest.raises(PermanentError):
        await VidiqConnector(make([]), now=NOW).collect({"source_type": "page", "source_key": "x"})


def test_registry_needs_a_key(monkeypatch):
    monkeypatch.delenv("VIDIQ_API_KEY", raising=False)
    with pytest.raises(RuntimeError, match="VIDIQ_API_KEY"):
        build_connectors({"INGEST_LIVE_CONNECTORS": "vidiq"})
    monkeypatch.setenv("VIDIQ_API_KEY", "k")
    assert build_connectors({"INGEST_LIVE_CONNECTORS": "vidiq"})["vidiq"].name == "vidiq"
