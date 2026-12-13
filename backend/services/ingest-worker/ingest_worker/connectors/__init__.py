"""Connector registry. Live connectors are opt-in per name and need their keys."""

from __future__ import annotations

from collections.abc import Mapping

from .base import Batch, Connector, SnapshotOut
from .mock import MockConnector

__all__ = ["Batch", "Connector", "SnapshotOut", "MockConnector", "build_connectors"]


def build_connectors(env: Mapping[str, str]) -> dict[str, Connector]:
    connectors: dict[str, Connector] = {"mock": MockConnector()}
    live = {n.strip() for n in env.get("INGEST_LIVE_CONNECTORS", "").split(",") if n.strip()}
    unknown = live - {"youtube_data", "web", "vidiq"}
    if unknown:
        raise RuntimeError(f"unknown live connectors: {sorted(unknown)}")
    if "youtube_data" in live:
        from .youtube import YouTubeConnector

        key = env.get("YOUTUBE_API_KEY", "")
        if not key:
            raise RuntimeError("youtube_data is enabled in INGEST_LIVE_CONNECTORS but YOUTUBE_API_KEY is empty")
        connectors["youtube_data"] = YouTubeConnector(key)
    if "web" in live:
        # No key: each web source still needs an owner to enable it with a terms review.
        from .web import WebConnector

        connectors["web"] = WebConnector()
    if "vidiq" in live:
        from contentos_worker.vidiq import from_env

        from .vidiq import VidiqConnector

        if from_env() is None:
            raise RuntimeError("vidiq is enabled in INGEST_LIVE_CONNECTORS but VIDIQ_API_KEY is empty")
        connectors["vidiq"] = VidiqConnector(from_env, inr_per_credit=float(env.get("VIDIQ_INR_PER_CREDIT") or 0))
    return connectors
