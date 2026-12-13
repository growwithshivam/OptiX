"""Connector contract (plan §6.1). A connector turns one leased source into raw
items, creators and observations; Rust validates, de-duplicates and scores.

Errors use the SDK's TransientError (retry later) and PermanentError (never
retried). Codes Rust acts on: `quota_exhausted` (wait for the next UTC day),
`access_denied` (three in a row disable the source), `invalid_source`."""

from __future__ import annotations

from dataclasses import dataclass, field
from datetime import datetime
from typing import Any, Protocol


@dataclass
class Batch:
    items: list[dict[str, Any]] = field(default_factory=list)
    creators: list[dict[str, Any]] = field(default_factory=list)
    quota_units: int = 0
    degraded: bool = False
    rejected: int = 0
    cost_minor: int = 0  # paid providers only (vidIQ credits), recorded in usage_ledger

    def body(self, lease_token: str) -> dict[str, Any]:
        return {"lease_token": lease_token, "items": self.items, "creators": self.creators,
                "quota_units": self.quota_units, "degraded": self.degraded, "rejected": self.rejected,
                "cost_minor": self.cost_minor}


@dataclass
class SnapshotOut:
    results: list[dict[str, Any]] = field(default_factory=list)
    quota_units: int = 0


class Connector(Protocol):
    name: str
    is_mock: bool

    async def collect(self, source: dict[str, Any]) -> Batch: ...

    async def snapshot(self, items: list[dict[str, Any]]) -> SnapshotOut: ...


def iso(t: datetime) -> str:
    return t.isoformat().replace("+00:00", "Z")
