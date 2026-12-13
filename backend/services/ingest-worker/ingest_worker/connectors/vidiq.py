"""vidIQ discovery connector (plan §6.4). Read-only research tools through
contentos_worker.vidiq, so publish/edit tools can never be reached. NOT verified
live: tests use a fake MCP transport; a live call needs VIDIQ_API_KEY and approval.

A `search` source's key is a keyword. configuration.platforms picks the tools:
youtube → outliers (Shorts), instagram/tiktok → instagram_tiktok_outlier_search.
Credits are paid per call, so Rust caps them per UTC day (VIDIQ_DAILY_CREDITS)
and the spend is written to usage_ledger as cost_minor, even when a call fails.
vidIQ has no per-item lookup, so snapshot refreshes nothing (items are re-seen
on the next collect instead)."""

from __future__ import annotations

from collections.abc import Callable
from datetime import UTC, datetime
from typing import Any

from contentos_worker.errors import PermanentError
from contentos_worker.vidiq import Vidiq, instagram_args

from .base import Batch, SnapshotOut, iso


def _int(m: dict[str, Any], *keys: str) -> int | None:
    for k in keys:
        if isinstance(m.get(k), int | float):
            return int(m[k])
    return None  # unknown, never zero


class VidiqConnector:
    name = "vidiq"
    is_mock = False
    snapshots = False

    def __init__(self, make: Callable[[], Vidiq], *, inr_per_credit: float = 0.0, now: datetime | None = None):
        # A fresh client per run: Vidiq's call cap and credit counter are per run, not per process.
        self._make, self._inr, self._now = make, inr_per_credit, now
        self.spent_minor = self.units = 0

    async def collect(self, source: dict[str, Any]) -> Batch:
        self.spent_minor = self.units = 0
        if source["source_type"] != "search":
            raise PermanentError("invalid_source", f"vidiq does not support source_type {source['source_type']}")
        cfg = source.get("configuration") or {}
        key = source["source_key"]
        platforms = cfg.get("platforms") or ["youtube"]
        v = self._make()
        try:
            rows: list[dict[str, Any]] = []
            if "youtube" in platforms:
                rows += await v.call("outliers", {"keyword": key, "contentType": cfg.get("content_type", "short"),
                                                        "limit": min(int(cfg.get("max_results", 10)), 25)})
            if "instagram" in platforms or "tiktok" in platforms:
                args = instagram_args(key, cfg.get("audience", "any"))
                args["platforms"] = [p for p in platforms if p in ("instagram", "tiktok")]
                rows += await v.call("instagram_tiktok_outlier_search", args)
        finally:
            used = self.units = v.credits
            self.spent_minor = round(used * self._inr * 100)
        now = (self._now or datetime.now(UTC))
        items = [self._item(r, now) for r in rows if r.get("url") and r["kind"] in ("youtube", "instagram", "tiktok")]
        return Batch(items=items, quota_units=used, cost_minor=self.spent_minor)

    @staticmethod
    def _item(r: dict[str, Any], now: datetime) -> dict[str, Any]:
        url, m = r["url"], r.get("metrics") or {}
        ext = url.split("v=", 1)[1] if r["kind"] == "youtube" and "v=" in url else url.rstrip("/").rsplit("/", 1)[-1]
        return {
            "platform": r["kind"], "external_id": ext, "url": url, "title": r["title"][:500],
            "description": (r.get("text") or "")[:5000] or None, "published_at": r.get("published_at") or None,
            "raw_fields": {"vidiq_metrics": m},
            "observations": [{"captured_at": iso(now), "views": _int(m, "viewCount", "views"),
                              "likes": _int(m, "likes"), "source_metrics": m or None}],
        }

    async def snapshot(self, items: list[dict[str, Any]]) -> SnapshotOut:
        return SnapshotOut()
