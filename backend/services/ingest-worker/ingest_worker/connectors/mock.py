"""Deterministic synthetic connector (the default while MOCK_PROVIDERS=true).

It invents a small niche: four creators of very different size, each uploading
every two days for four weeks. Planted signal, so scoring can be tested end to
end:
- one theme is *rising*: recent uploads from three creators on it run 6–12×
  their creator's typical views;
- each creator has one older one-off outlier at about 15×.
Everything else is ordinary noise around the creator's baseline. Every row is
synthetic and Rust stores it with `synthetic = true`."""

from __future__ import annotations

import hashlib
import math
from datetime import UTC, datetime, timedelta
from typing import Any

from .base import Batch, SnapshotOut, iso

THEMES = [
    "{n} mistakes beginners make",
    "{n} on a tight budget",
    "AI tools that change {n}",
    "{n} myths that waste your time",
    "A 30-day {n} challenge",
    "What nobody tells you about {n}",
    "{n} routine that actually works",
    "The {n} trend everyone is copying",
]
CHECKPOINTS_H = [1, 6, 24, 72, 168, 336, 504, 672]
TAU_H = 30.0  # short-form views saturate within a few days
CREATORS = 4
DAYS = 28


def _h(*parts: object) -> int:
    return int(hashlib.sha256("|".join(map(str, parts)).encode()).hexdigest(), 16)


def _unit(*parts: object) -> float:
    return (_h(*parts) % 1_000_000) / 1_000_000


def _noise(*parts: object) -> float:
    """A multiplier around 1 (roughly log-normal, sigma about 0.35)."""
    u = sum(_unit(*parts, k) for k in range(4)) / 4 - 0.5  # ~N(0, 0.144)
    return math.exp(u * 2.4)


def views_at(final: int, age_h: float) -> int:
    return int(final * (1 - math.exp(-max(age_h, 0.0) / TAU_H)))


def _niche(source: dict[str, Any]) -> str:
    brand = source.get("brand") or {}
    n = (brand.get("niche") or source.get("source_key") or "content").strip()
    return n[:60] or "content"


def _parse(external_id: str) -> tuple[datetime, int]:
    # mock-<hash>-<epoch>-<final views>
    _, _, epoch, final = external_id.split("-")
    return datetime.fromtimestamp(int(epoch), UTC), int(final)


class MockConnector:
    name = "mock"
    is_mock = True

    def __init__(self, now: datetime | None = None):
        self._now = now

    def now(self) -> datetime:
        return self._now or datetime.now(UTC)

    def plan(self, source: dict[str, Any]) -> list[dict[str, Any]]:
        """Every upload of the synthetic niche visible now (deterministic per source and day)."""
        now = self.now()
        key = source.get("source_key", "")
        niche = _niche(source)
        platform = (source.get("configuration") or {}).get("platform", "youtube")
        rising = _h(key, niche, "rising") % len(THEMES)
        today = now.replace(hour=0, minute=0, second=0, microsecond=0)
        out = []
        for c in range(CREATORS):
            base = int(2000 * 3**c * _noise(key, c, "base"))
            spike_day = 8 + 2 * (_h(key, c, "spike") % 8)
            for d in range(0, DAYS, 2):
                published = today - timedelta(days=d) + timedelta(hours=7 + 3 * c)
                if published > now - timedelta(minutes=30):
                    continue
                theme = _h(key, c, d, "theme") % len(THEMES)
                mult = _noise(key, c, d)
                if c < 3 and d <= 6:
                    theme, mult = rising, 6 + 6 * _unit(key, c, d, "rise")
                elif d == spike_day:
                    mult = 15.0
                elif theme == rising:
                    theme = (theme + 1) % len(THEMES)
                final = max(50, int(base * mult))
                epoch = int(published.timestamp())
                out.append({
                    "creator": f"mockch{_h(key, c) % 10**8:08d}",
                    "creator_name": f"Mock creator {c + 1}",
                    "followers": base * 40,
                    "external_id": f"mock-{_h(key, c, d) % 16**10:010x}-{epoch}-{final}",
                    "title": THEMES[theme].format(n=niche).capitalize(),
                    "theme": theme,
                    "published": published,
                    "final": final,
                    "platform": platform,
                })
        return out

    async def collect(self, source: dict[str, Any]) -> Batch:
        now = self.now()
        rows = self.plan(source)
        creators = {r["creator"]: {"platform": r["platform"], "external_id": r["creator"],
                                   "handle": "@" + r["creator"], "display_name": r["creator_name"],
                                   "profile_url": f"https://example.invalid/mock-channel/{r['creator']}",
                                   "followers": r["followers"]} for r in rows}
        items = []
        for r in rows:
            age = (now - r["published"]).total_seconds() / 3600
            obs = [self._obs(r["final"], r["published"] + timedelta(hours=h), h)
                   for h in CHECKPOINTS_H if h <= age]
            obs.append(self._obs(r["final"], now, age))
            items.append({
                "platform": r["platform"], "external_id": r["external_id"],
                "url": f"https://example.invalid/mock-video/{r['external_id']}",
                "creator_external_id": r["creator"], "title": r["title"],
                "description": f"Synthetic {r['platform']} video about {r['title'].lower()}.",
                "published_at": iso(r["published"]), "duration_seconds": 45,
                "format": "reel" if r["platform"] == "instagram" else "short", "language": "en",
                "raw_fields": {"mock": True, "theme": r["theme"]}, "observations": obs,
            })
        return Batch(items=items, creators=list(creators.values()))

    @staticmethod
    def _obs(final: int, at: datetime, age_h: float) -> dict[str, Any]:
        v = views_at(final, age_h)
        return {"captured_at": iso(at), "views": v, "likes": v * 4 // 100, "comments": v * 4 // 1000,
                "source_metrics": {"mock": True}}

    async def snapshot(self, items: list[dict[str, Any]]) -> SnapshotOut:
        now = self.now()
        results = []
        for it in items:
            try:
                published, final = _parse(it.get("external_id") or "")
            except ValueError:
                results.append({"item_id": it["item_id"], "missing": True})
                continue
            age = (now - published).total_seconds() / 3600
            results.append({"item_id": it["item_id"], "observation": self._obs(final, now, age)})
        return SnapshotOut(results=results)
