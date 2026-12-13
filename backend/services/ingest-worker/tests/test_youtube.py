"""YouTube connector against fixtures shaped like the documented v3 responses.
No live call: the transport is a MockTransport and YOUTUBE_API_KEY is removed
for every test by the repo-wide conftest guard."""

from datetime import UTC, datetime

import httpx
import pytest

from contentos_worker.errors import PermanentError, TransientError
from ingest_worker.connectors.youtube import YouTubeConnector, parse_duration

NOW = datetime(2026, 12, 9, 12, 0, tzinfo=UTC)


def video(vid, channel, views="1000", likes="50", comments="5", duration="PT45S"):
    stats = {"viewCount": views}
    if likes is not None:
        stats["likeCount"] = likes
    if comments is not None:
        stats["commentCount"] = comments
    return {"id": vid, "snippet": {"channelId": channel, "title": f"Title {vid}", "description": "d",
                                   "publishedAt": "2026-12-05T10:00:00Z", "categoryId": "26",
                                   "defaultAudioLanguage": "en"},
            "statistics": stats, "contentDetails": {"duration": duration}}


CHANNEL = {"id": "UC1", "snippet": {"title": "Chan One", "customUrl": "@chanone"},
           "statistics": {"subscriberCount": "12000", "hiddenSubscriberCount": False},
           "contentDetails": {"relatedPlaylists": {"uploads": "UU1"}}}


class FakeYT:
    def __init__(self, error=None):
        self.calls: list[tuple[str, dict]] = []
        self.error = error

    def handler(self, req: httpx.Request) -> httpx.Response:
        path = req.url.path.rsplit("/", 1)[-1]
        params = dict(req.url.params)
        self.calls.append((path, params))
        assert params.get("key") == "test-key"
        if self.error:
            return self.error
        if path == "search":
            return httpx.Response(200, json={"items": [{"id": {"kind": "youtube#video", "videoId": "v1"}},
                                                       {"id": {"kind": "youtube#video", "videoId": "v2"}}]})
        if path == "videos":
            ids = params["id"].split(",")
            pool = {"v1": video("v1", "UC1", "90000"), "v2": video("v2", "UC1", likes=None, comments=None),
                    "u1": video("u1", "UC1", "800", duration="PT12M3S"), "u2": video("u2", "UC1", "900")}
            return httpx.Response(200, json={"items": [pool[i] for i in ids if i in pool]})
        if path == "channels":
            return httpx.Response(200, json={"items": [CHANNEL]})
        if path == "playlistItems":
            return httpx.Response(200, json={"items": [{"contentDetails": {"videoId": i}} for i in ("u1", "u2", "v1")]})
        return httpx.Response(404)


def conn(fake: FakeYT) -> YouTubeConnector:
    return YouTubeConnector("test-key", transport=httpx.MockTransport(fake.handler), now=NOW)


SOURCE = {"source_type": "search", "source_key": "home workouts",
          "configuration": {"region": "IN", "language": "en", "max_results": 10}}


async def test_search_collects_videos_creators_and_baseline_uploads_within_quota():
    fake = FakeYT()
    batch = await conn(fake).collect(SOURCE)
    ids = sorted(i["external_id"] for i in batch.items)
    assert ids == ["u1", "u2", "v1", "v2"], "search hits plus the creator's recent uploads, no duplicates"
    assert batch.creators == [{"platform": "youtube", "external_id": "UC1", "handle": "@chanone",
                               "display_name": "Chan One", "profile_url": "https://www.youtube.com/channel/UC1",
                               "followers": 12000}]
    # 1 search (100) + videos (1) + channels (1) + playlistItems (1) + videos for uploads (1)
    assert batch.quota_units == 104
    assert [c[0] for c in fake.calls].count("search") == 1
    search = next(p for n, p in fake.calls if n == "search")
    assert (search["regionCode"], search["relevanceLanguage"], search["maxResults"]) == ("IN", "en", "10")
    assert search["publishedAfter"] == "2026-12-02T12:00:00Z"


async def test_items_are_normalised_and_hidden_counts_stay_unknown():
    batch = await conn(FakeYT()).collect(SOURCE)
    by = {i["external_id"]: i for i in batch.items}
    v1 = by["v1"]
    assert v1["url"] == "https://www.youtube.com/watch?v=v1"
    assert v1["format"] == "short" and v1["duration_seconds"] == 45
    assert by["u1"]["format"] == "long"
    assert v1["observations"] == [{"captured_at": "2026-12-09T12:00:00Z", "views": 90000, "likes": 50,
                                   "comments": 5}]
    v2 = by["v2"]["observations"][0]
    assert v2["likes"] is None and v2["comments"] is None, "disabled likes/comments are unknown, not 0"


async def test_snapshot_marks_missing_videos_and_costs_one_unit_per_50():
    fake = FakeYT()
    out = await conn(fake).snapshot([{"item_id": "a", "external_id": "v1"},
                                     {"item_id": "b", "external_id": "gone"}])
    assert out.quota_units == 1
    assert out.results[0]["observation"]["views"] == 90000
    assert out.results[1] == {"item_id": "b", "missing": True}


@pytest.mark.parametrize("resp,exc,code", [
    (httpx.Response(403, json={"error": {"code": 403, "errors": [{"reason": "quotaExceeded"}]}}),
     PermanentError, "quota_exhausted"),
    (httpx.Response(400, json={"error": {"code": 400, "errors": [{"reason": "keyInvalid"}]}}),
     PermanentError, "access_denied"),
    (httpx.Response(403, json={"error": {"code": 403, "errors": [{"reason": "forbidden"}]}}),
     PermanentError, "access_denied"),
    (httpx.Response(429, headers={"retry-after": "30"}, json={}), TransientError, "rate_limited"),
    (httpx.Response(503, text="unavailable"), TransientError, "upstream_error"),
    (httpx.Response(404, json={}), PermanentError, "invalid_source"),
])
async def test_errors_map_to_retry_classes(resp, exc, code):
    with pytest.raises(exc) as e:
        await conn(FakeYT(error=resp)).collect(SOURCE)
    assert e.value.code == code


async def test_channel_sources_read_uploads_and_unsupported_types_fail_permanently():
    batch = await conn(FakeYT()).collect({"source_type": "channel", "source_key": "UC1", "configuration": {}})
    assert sorted(i["external_id"] for i in batch.items) == ["u1", "u2", "v1"]
    assert batch.quota_units == 3
    with pytest.raises(PermanentError):
        await conn(FakeYT()).collect({"source_type": "page", "source_key": "x", "configuration": {}})


def test_key_is_required_and_durations_parse():
    with pytest.raises(PermanentError):
        YouTubeConnector("")
    assert parse_duration("PT1M5S") == 65
    assert parse_duration("PT2H") == 7200
    assert parse_duration("P1DT1S") == 86401
    assert parse_duration("") is None and parse_duration("garbage") is None
