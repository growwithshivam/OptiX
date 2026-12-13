"""FastAPI wrapper exposing /health while the worker loop runs in the background."""

from __future__ import annotations

import asyncio
import logging
import os
import socket
from contextlib import asynccontextmanager

from fastapi import FastAPI

from .client import CoreClient
from .runner import Handler, Worker


def build_app(service: str, handlers: dict[str, Handler], background=()) -> FastAPI:
    """`background`: extra loops `fn(client, stop_event)` run for the app's lifetime (e.g. discovery)."""
    logging.basicConfig(level=os.environ.get("LOG_LEVEL", "INFO"), format="%(message)s")
    if os.environ.get("MOCK_PROVIDERS", "true").lower() != "true":
        # Real adapters are not implemented yet; refuse to run rather than pretend.
        raise RuntimeError(f"{service}: only MOCK_PROVIDERS=true is supported in this milestone")
    base = os.environ.get("CORE_API_URL", "http://core-api:8080")
    token = os.environ["INTERNAL_WORKER_TOKEN"]
    worker_id = f"{service}-{socket.gethostname()}-{os.getpid()}"
    poll = float(os.environ.get("POLL_INTERVAL_SECONDS", "1.0"))

    state: dict = {}

    @asynccontextmanager
    async def lifespan(_: FastAPI):
        client = CoreClient(base, token)
        worker = Worker(client, worker_id, handlers, poll_interval=poll)
        task = asyncio.create_task(worker.run_forever())
        stop = asyncio.Event()
        extra = [asyncio.create_task(fn(client, stop)) for fn in background]
        state["worker"] = worker
        try:
            yield
        finally:
            worker.stop()
            stop.set()
            await asyncio.wait([task, *extra], timeout=5)
            await client.aclose()

    app = FastAPI(title=service, lifespan=lifespan)

    @app.get("/health")
    async def health() -> dict:
        w: Worker = state["worker"]
        return {"status": "ok", "service": service, "worker_id": worker_id,
                "capabilities": w.capabilities, "mock_providers": True, **w.stats}

    return app
