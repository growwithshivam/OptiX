"""vidIQ MCP research client (docs/archive/plans/vidiq-mcp-research.md). A fake MCP
server replays response shapes captured from the live server on 2026-11-30;
nothing here makes a live call."""

import json

import httpx
import pytest

from contentos_worker import vidiq
from contentos_worker.errors import PermanentError, TransientError

# Trimmed copies of real responses. Rows live in _meta.widgetData or structuredContent.
OUTLIERS = {
    "content": [{"type": "text", "text": "Found 1 breakout Shorts."}],
    "structuredContent": {"answer": "Found 1 breakout Shorts.", "_credits": {"used": 5}},
    "_meta": {"widgetData": {"keyword": "marketing automation", "contentType": "short", "videos": [
        {"videoId": "XQGUCvHLBEg", "videoTitle": "Cafe Google Marketing", "videoPublishedAt": 1790083131,
         "videoDuration": 52, "channelTitle": "Dhanda AI Marketing", "subscriberCount": 1300, "viewCount": 189581,
         "breakoutScore": 198.31, "engagementRate": 0.004, "vph": 305.81, "score": 1.4099}]}},
}
TRENDING = {
    "content": [{"type": "text", "text": "{}"}],
    "structuredContent": {"_credits": {"used": 5}, "videos": [
        {"videoId": "F1YvsADDnsc", "videoTitle": "Happy Small Business Saturday!",
         "videoPublishedAt": "2026-11-28T16:07:24.000Z", "channelTitle": "Abdul El-Sayed", "subscriberCount": 327000,
         "viewCount": 23914, "likeCount": 2103, "engagementRate": 0.093, "vph": 1018.3392}]},
}
KEYWORDS = {
    "content": [{"type": "text", "text": "## Keyword research\n| keyword | volume |\n|---|---|\n| x | 79 |"}],
    "_meta": {"widgetData": {"mode": "research", "query": None, "seedKeyword": {
        "keyword": "marketing automation", "volume": 78.6959, "competition": 45.4, "estimatedMonthlySearch": 186989,
        "searchDemandGrowthPct": -33.733, "metricsAsOf": "2026-11-29T09:21:06.000Z"}, "relatedKeywords": [
        {"keyword": "marketing automation tools", "volume": 0, "competition": 26.2, "estimatedMonthlySearch": 0,
         "searchDemandGrowthPct": None}]}},
}
REEL_URL = "https://www.instagram.com/reel/DgKuzedMUZZ"
INSTAGRAM = {
    "content": [{"type": "text", "text": (
        '## Instagram\n\n**@martakopec_** - "A stack of folders..."\n   564.3K views\n   ' + REEL_URL +
        "\n   **reel_concept**: A solo creator pitches herself against a big agency."
        '\n\n**@someoneelse** - "Other"\n   https://www.instagram.com/reel/OTHER\n   **reel_concept**: Unrelated.')}],
    "_meta": {"widgetData": {"query": "marketing automation", "instagram": {"items": [
        {"contentId": "DgKuzedMUZZ", "url": REEL_URL, "creatorHandle": "martakopec_",
         "description": "A stack of folders lands on my desk.\nI need a whole team!", "views": 564277, "likes": 5294,
         "followers": 282955, "datePosted": "2026-11-25T14:21:40.000Z", "outlierScore": 2.1387,
         "medianViews": 263840}]}}},
}
RESULTS = {"vidiq_outliers": OUTLIERS, "vidiq_trending_videos": TRENDING, "vidiq_keyword_research": KEYWORDS,
           "vidiq_instagram_tiktok_outlier_search": INSTAGRAM}


class FakeMcp:
    """Minimal streamable-HTTP MCP server: initialize, tools/list, tools/call."""

    def __init__(self, results=None, sse=False, status=200):
        self.results = results or RESULTS
        self.sse, self.status, self.calls, self.headers = sse, status, [], []

    def handler(self, request: httpx.Request) -> httpx.Response:
        self.headers.append(request.headers)
        if self.status != 200:
            return httpx.Response(self.status)
        msg = json.loads(request.content)
        method = msg["method"]
        if method == "notifications/initialized":
            return httpx.Response(202)
        if method == "initialize":
            result = {"protocolVersion": "2025-03-26", "capabilities": {}}
        elif method == "tools/list":
            result = {"tools": [{"name": n} for n in RESULTS]}
        else:
            self.calls.append(msg["params"])
            result = self.results[msg["params"]["name"]]
        body = {"jsonrpc": "2.0", "id": msg["id"], "result": result}
        if self.sse:
            return httpx.Response(200, headers={"content-type": "text/event-stream", "mcp-session-id": "s1"},
                                  text=f"event: message\ndata: {json.dumps(body)}\n\n")
        return httpx.Response(200, json=body, headers={"mcp-session-id": "s1"})


def client(fake, **kw):
    return vidiq.Vidiq("key-1", "https://mcp.test/mcp", transport=httpx.MockTransport(fake.handler), **kw)


async def test_call_sends_the_key_and_reads_outlier_videos():
    fake = FakeMcp()
    items = await client(fake).call("outliers", {"keyword": "marketing automation"})
    assert fake.calls == [{"name": "vidiq_outliers", "arguments": {"keyword": "marketing automation"}}]
    assert all(h["authorization"] == "Bearer key-1" for h in fake.headers)
    assert fake.headers[-1]["mcp-session-id"] == "s1", "the session from initialize is reused"
    assert items == [{
        "kind": "youtube", "title": "Cafe Google Marketing", "url": "https://www.youtube.com/watch?v=XQGUCvHLBEg",
        "text": "", "published_at": "2026-09-22T13:18:51+00:00",
        "metrics": {"viewCount": 189581, "breakoutScore": 198.3, "vph": 305.8, "engagementRate": 0.004,
                    "subscriberCount": 1300}}]


async def test_trending_videos_come_from_structured_content():
    items = await client(FakeMcp(sse=True)).call("trending_videos", {"videoFormat": "short"})
    assert [(i["title"], i["published_at"]) for i in items] == [
        ("Happy Small Business Saturday!", "2026-11-28T16:07:24.000Z")]


async def test_keyword_rows_keep_unknown_values_out_of_the_numbers():
    seed, related = await client(FakeMcp()).call("keyword_research", {"keyword": "marketing automation"})
    assert (seed["kind"], seed["title"], seed["url"]) == ("keywords", "keyword: marketing automation", "")
    assert seed["metrics"] == {"volume": 78.7, "competition": 45.4, "estimatedMonthlySearch": 186989,
                               "searchDemandGrowthPct": -33.7}
    assert "searchDemandGrowthPct" not in related["metrics"], "null is unknown, not zero"
    assert related["metrics"]["volume"] == 0, "a real zero is kept"


async def test_instagram_reels_carry_their_own_breakdown_text():
    (reel,) = await client(FakeMcp()).call("instagram_tiktok_outlier_search", {"query": "x", "audienceQuery": "y"})
    assert (reel["kind"], reel["url"]) == ("instagram", REEL_URL)
    assert reel["title"] == "@martakopec_: A stack of folders lands on my desk."
    assert "pitches herself against a big agency" in reel["text"] and "Unrelated" not in reel["text"]
    assert reel["metrics"] == {"views": 564277, "likes": 5294, "followers": 282955, "outlierScore": 2.1,
                               "medianViews": 263840}
    assert reel["published_at"] == "2026-11-25T14:21:40.000Z"


async def test_write_and_unknown_tools_are_refused_without_a_request():
    fake = FakeMcp()
    v = client(fake)
    for tool in ("reply_to_comment", "vidiq_bookmarks_save", "generate_thumbnail", "video_upload"):
        with pytest.raises(PermanentError, match="not allowed"):
            await v.call(tool, {})
    assert fake.headers == [], "refused before anything is sent"


async def test_calls_are_capped_and_credits_come_from_the_response():
    fake = FakeMcp()
    v = client(fake, max_calls=2)
    await v.call("outliers", {})
    await v.call("keyword_research", {})
    with pytest.raises(PermanentError, match="call cap"):
        await v.call("outliers", {})
    assert len(fake.calls) == 2
    assert v.credits == 5 + vidiq.CREDITS_PER_CALL, "reported spend, else the observed 5 per call"


@pytest.mark.parametrize(("status", "error"), [(401, PermanentError), (403, PermanentError), (400, PermanentError),
                                                (429, TransientError), (503, TransientError)])
async def test_http_errors_map_to_retry_or_never_retry(status, error):
    with pytest.raises(error):
        await client(FakeMcp(status=status)).call("outliers", {})


async def test_network_failure_is_transient():
    def boom(request):
        raise httpx.ConnectError("down")

    v = vidiq.Vidiq("k", "https://mcp.test/mcp", transport=httpx.MockTransport(boom))
    with pytest.raises(TransientError):
        await v.call("outliers", {})


async def test_tool_error_about_credits_is_budget_exhausted():
    fake = FakeMcp({"vidiq_outliers": {"isError": True, "content": [{"type": "text", "text": "Not enough credits"}]}})
    with pytest.raises(PermanentError) as e:
        await client(fake).call("outliers", {})
    assert e.value.code == "budget_exhausted"


async def test_evidence_for_a_youtube_job_is_keywords_plus_shorts_outliers():
    fake = FakeMcp()
    docs = await vidiq.evidence(client(fake), "marketing automation", ["youtube"], "D2C operators")
    assert [c["name"] for c in fake.calls] == ["vidiq_keyword_research", "vidiq_outliers"]
    assert fake.calls[1]["arguments"] == {"keyword": "marketing automation", "contentType": "short", "limit": 5}
    assert [(d.source_id, d.license) for d in docs] == [
        ("src-1", "vidiq:keywords"), ("src-2", "vidiq:keywords"), ("src-3", "vidiq:youtube")]
    assert docs[0].excerpt == ("keyword: marketing automation. volume: 78.7. competition: 45.4. "
                               "estimatedMonthlySearch: 186989. searchDemandGrowthPct: -33.7.")
    assert docs[0].url == "https://vidiq.com"
    assert docs[2].url == "https://www.youtube.com/watch?v=XQGUCvHLBEg" and not docs[2].synthetic
    assert docs[2].excerpt.startswith("Cafe Google Marketing. viewCount: 189581.")


async def test_evidence_for_an_instagram_job_uses_real_reels():
    fake = FakeMcp()
    docs = await vidiq.evidence(client(fake), "marketing automation", ["instagram"], "D2C operators")
    assert [c["name"] for c in fake.calls] == ["vidiq_keyword_research", "vidiq_instagram_tiktok_outlier_search"]
    assert fake.calls[1]["arguments"] == {
        "query": "marketing automation", "platforms": ["instagram"], "resultsPerPlatform": 5,
        "audienceQuery": "Culture/Region: any; Global: true; Demographics: D2C operators;"}
    assert docs[-1].license == "vidiq:instagram" and docs[-1].url == REEL_URL
    assert docs[-1].excerpt.startswith("@martakopec_: A stack of folders lands on my desk. views: 564277."), (
        "a short citable sentence comes first; the long reel breakdown follows")
    assert "reel_concept" in docs[-1].excerpt


async def test_no_usable_results_is_a_permanent_error():
    empty = {"content": [{"type": "text", "text": ""}], "_meta": {"widgetData": {"videos": []}}}
    fake = FakeMcp({"vidiq_outliers": empty, "vidiq_keyword_research": empty})
    with pytest.raises(PermanentError) as e:
        await vidiq.evidence(client(fake), "x", [], "anyone")
    assert e.value.code == "no_evidence"


def test_from_env_is_off_without_a_key(monkeypatch):
    monkeypatch.delenv("VIDIQ_API_KEY", raising=False)
    assert vidiq.from_env() is None
    monkeypatch.setenv("VIDIQ_API_KEY", "k")
    monkeypatch.setenv("VIDIQ_INR_PER_CREDIT", "0.5")
    v = vidiq.from_env()
    assert v is not None
    v.credits = 10
    assert v.usage().model_dump() == {"provider": "vidiq", "units": 10.0, "cost_minor": 500, "currency": "INR"}
