"""YouTube Data API v3 connector (plan §6.2–6.3). Public metadata and
statistics only, with an API key (no OAuth). NOT verified live: the tests use
fixtures shaped like the documented responses, and a live call needs your key
and approval (slice VI9).

Quota (default 10,000 units/day per key; Rust enforces YT_DAILY_UNITS):
search.list = 100 units, so at most one search per collect run;
videos.list, channels.list and playlistItems.list = 1 unit per call of up to 50 IDs.
A search run also reads the recent uploads of up to `max_channels` creators,
so their typical video can be measured (the outlier baseline)."""

from __future__ import annotations

import re
from datetime import UTC, datetime, timedelta
from typing import Any

import httpx

from contentos_worker.errors import PermanentError, TransientError

from .base import Batch, SnapshotOut, iso

API = "https://www.googleapis.com/youtube/v3"
COST = {"search": 100, "videos": 1, "channels": 1, "playlistItems": 1}
_DUR = re.compile(r"^P(?:(\d+)D)?T?(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?$")


def parse_duration(s: str | None) -> int | None:
    m = _DUR.match(s or "")
    if not m or not s or s in ("P", "PT"):
        return None
    d, h, mi, se = (int(x) if x else 0 for x in m.groups())
    return d * 86400 + h * 3600 + mi * 60 + se


def _count(stats: dict[str, Any], key: str) -> int | None:
    """Hidden or disabled counts are absent from the API response: unknown, never zero."""
    v = stats.get(key)
    try:
        return int(v) if v is not None else None
    except (TypeError, ValueError):
        return None


def _chunks(xs: list[str], n: int = 50) -> list[list[str]]:
    return [xs[i:i + n] for i in range(0, len(xs), n)]


class YouTubeConnector:
    name = "youtube_data"
    is_mock = False

    def __init__(self, api_key: str, *, transport: httpx.AsyncBaseTransport | None = None,
                 now: datetime | None = None):
        if not api_key:
            raise PermanentError("not_configured", "YOUTUBE_API_KEY is not set")
        self._key = api_key
        self._http = httpx.AsyncClient(base_url=API, timeout=httpx.Timeout(15.0), transport=transport,
                                       headers={"Accept": "application/json"})
        self._now = now
        self.units = 0

    def now(self) -> datetime:
        return self._now or datetime.now(UTC)

    async def _get(self, resource: str, params: dict[str, Any]) -> dict[str, Any]:
        self.units += COST[resource]
        try:
            r = await self._http.get(f"/{resource}", params={**params, "key": self._key})
        except httpx.TimeoutException as e:
            raise TransientError("timeout", f"{resource}: timeout") from e
        except httpx.TransportError as e:
            raise TransientError("network", f"{resource}: {e!r}") from e
        if r.status_code == 200:
            return r.json()
        reason = ""
        try:
            errs = r.json().get("error", {}).get("errors") or [{}]
            reason = errs[0].get("reason", "")
        except ValueError:
            pass
        if reason in ("quotaExceeded", "dailyLimitExceeded"):
            raise PermanentError("quota_exhausted", f"{resource}: {reason}")
        if r.status_code == 429 or reason in ("rateLimitExceeded", "userRateLimitExceeded") or r.status_code >= 500:
            after = r.headers.get("retry-after")
            raise TransientError("rate_limited" if r.status_code < 500 else "upstream_error",
                                 f"{resource}: HTTP {r.status_code} {reason}",
                                 min(float(after), 86_400.0) if after and after.isdigit() else None)
        if r.status_code in (401, 403) or reason in ("keyInvalid", "forbidden", "accessNotConfigured"):
            raise PermanentError("access_denied", f"{resource}: HTTP {r.status_code} {reason}")
        if r.status_code == 404:
            raise PermanentError("invalid_source", f"{resource}: not found")
        raise PermanentError("bad_request", f"{resource}: HTTP {r.status_code} {reason}")

    # ---- collect ----

    async def collect(self, source: dict[str, Any]) -> Batch:
        self.units = 0
        cfg = source.get("configuration") or {}
        kind, key = source["source_type"], source["source_key"]
        video_ids: list[str] = []
        channel_ids: list[str] = []
        max_channels = int(cfg.get("max_channels", 5))  # before the search, which costs 100 units
        if kind == "search":
            video_ids = await self._search(key, cfg)
        elif kind == "channel":
            channel_ids = [key]
        elif kind == "playlist":
            video_ids = await self._playlist(key, int(cfg.get("per_channel", 20)))
        else:
            raise PermanentError("invalid_source", f"youtube_data does not support source_type {kind}")
        videos = await self._videos(video_ids)
        channel_ids += [v["snippet"]["channelId"] for v in videos if v.get("snippet", {}).get("channelId")]
        channels = await self._channels(list(dict.fromkeys(channel_ids)))
        # Baselines: recent uploads of the creators found (capped), so outliers can be measured.
        if kind != "search":
            max_channels = len(channels)
        seen = {v["id"] for v in videos}
        for ch in channels[:max_channels]:
            uploads = ch.get("contentDetails", {}).get("relatedPlaylists", {}).get("uploads")
            if uploads:
                more = [i for i in await self._playlist(uploads, int(cfg.get("per_channel", 20))) if i not in seen]
                seen.update(more)
                videos += await self._videos(more)
        now = self.now()
        return Batch(items=[self._item(v, now) for v in videos],
                     creators=[self._creator(c) for c in channels], quota_units=self.units)

    async def _search(self, q: str, cfg: dict[str, Any]) -> list[str]:
        params = {"part": "id", "type": "video", "q": q, "maxResults": min(int(cfg.get("max_results", 25)), 50),
                  "order": cfg.get("order", "viewCount"),
                  "publishedAfter": iso(self.now() - timedelta(days=int(cfg.get("window_days", 7))))}
        for k, p in (("region", "regionCode"), ("language", "relevanceLanguage"), ("duration", "videoDuration")):
            if cfg.get(k):
                params[p] = cfg[k]
        data = await self._get("search", params)
        return [it["id"]["videoId"] for it in data.get("items", []) if it.get("id", {}).get("videoId")]

    async def _playlist(self, playlist_id: str, limit: int) -> list[str]:
        data = await self._get("playlistItems", {"part": "contentDetails", "playlistId": playlist_id,
                                                 "maxResults": max(1, min(limit, 50))})
        return [it["contentDetails"]["videoId"] for it in data.get("items", [])
                if it.get("contentDetails", {}).get("videoId")]

    async def _videos(self, ids: list[str]) -> list[dict[str, Any]]:
        out: list[dict[str, Any]] = []
        for chunk in _chunks(ids):
            data = await self._get("videos", {"part": "snippet,statistics,contentDetails", "id": ",".join(chunk),
                                              "maxResults": 50})
            out += data.get("items", [])
        return out

    async def _channels(self, ids: list[str]) -> list[dict[str, Any]]:
        out: list[dict[str, Any]] = []
        for chunk in _chunks(ids):
            data = await self._get("channels", {"part": "snippet,statistics,contentDetails", "id": ",".join(chunk),
                                                "maxResults": 50})
            out += data.get("items", [])
        return out

    @staticmethod
    def _obs(stats: dict[str, Any], at: datetime) -> dict[str, Any]:
        return {"captured_at": iso(at), "views": _count(stats, "viewCount"), "likes": _count(stats, "likeCount"),
                "comments": _count(stats, "commentCount")}

    def _item(self, v: dict[str, Any], now: datetime) -> dict[str, Any]:
        sn, cd = v.get("snippet", {}), v.get("contentDetails", {})
        dur = parse_duration(cd.get("duration"))
        return {
            "platform": "youtube", "external_id": v["id"], "url": f"https://www.youtube.com/watch?v={v['id']}",
            "creator_external_id": sn.get("channelId"), "title": sn.get("title"),
            "description": (sn.get("description") or "")[:5000] or None, "published_at": sn.get("publishedAt"),
            "duration_seconds": dur,
            "format": None if dur is None else ("short" if dur <= 180 else "long"),
            "language": sn.get("defaultAudioLanguage") or sn.get("defaultLanguage"),
            "raw_fields": {"category_id": sn.get("categoryId"), "tags": (sn.get("tags") or [])[:20]},
            "observations": [self._obs(v.get("statistics", {}), now)],
        }

    @staticmethod
    def _creator(c: dict[str, Any]) -> dict[str, Any]:
        sn, st = c.get("snippet", {}), c.get("statistics", {})
        return {"platform": "youtube", "external_id": c["id"], "handle": sn.get("customUrl"),
                "display_name": sn.get("title"), "profile_url": f"https://www.youtube.com/channel/{c['id']}",
                "followers": None if st.get("hiddenSubscriberCount") else _count(st, "subscriberCount")}

    # ---- snapshot ----

    async def snapshot(self, items: list[dict[str, Any]]) -> SnapshotOut:
        self.units = 0
        by_ext = {it["external_id"]: it["item_id"] for it in items if it.get("external_id")}
        found = {v["id"]: v for v in await self._videos(list(by_ext))}
        now = self.now()
        results = [{"item_id": iid, "observation": self._obs(found[ext].get("statistics", {}), now)}
                   if ext in found else {"item_id": iid, "missing": True} for ext, iid in by_ext.items()]
        return SnapshotOut(results=results, quota_units=self.units)
