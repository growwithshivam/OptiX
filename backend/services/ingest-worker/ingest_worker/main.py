"""Ingest worker (ADR 0014): collects from leased sources and refreshes metric
snapshots. The mock connector always runs; a live connector runs only when it
is named in INGEST_LIVE_CONNECTORS *and* its credentials are present, so no
test or default setup can reach a real platform."""

from __future__ import annotations

import asyncio
import logging
import os
from contextlib import asynccontextmanager

from fastapi import FastAPI

from contentos_worker.client import CoreClient

from . import runner
from .connectors import build_connectors

log = logging.getLogger("contentos.ingest")


def _app() -> FastAPI:
    logging.basicConfig(level=os.environ.get("LOG_LEVEL", "INFO"), format="%(message)s")
    # httpx logs every address it calls, and YouTube's address carries the API key.
    logging.getLogger("httpx").setLevel(logging.WARNING)
    connectors = build_connectors(os.environ)
    state: dict = {}

    @asynccontextmanager
    async def lifespan(_: FastAPI):
        client = CoreClient(os.environ.get("CORE_API_URL", "http://core-api:8080"), os.environ["INTERNAL_WORKER_TOKEN"])
        stop = asyncio.Event()
        task = asyncio.create_task(runner.loop(client, connectors, stop,
                                               float(os.environ.get("INGEST_INTERVAL_SECONDS", "30"))))
        state["task"] = task
        try:
            yield
        finally:
            stop.set()
            await asyncio.wait([task], timeout=5)
            await client.aclose()

    app = FastAPI(title="ingest-worker", lifespan=lifespan)

    @app.get("/health")
    async def health() -> dict:
        return {"status": "ok", "service": "ingest-worker", "connectors": sorted(connectors),
                "live": sorted(n for n, c in connectors.items() if not c.is_mock)}

    return app


app = _app()
