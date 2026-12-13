"""Claim → execute → report loop with heartbeats and cooperative cancellation."""

from __future__ import annotations

import asyncio
import contextlib
import json
import logging
import random
from collections.abc import Awaitable, Callable
from datetime import UTC, datetime
from typing import Any

import httpx
from pydantic import ValidationError

from . import spend
from .client import CoreClient
from .contracts import StageResult, TaskEnvelope, TaskFailure
from .errors import LeaseLost, PermanentError, TransientError

log = logging.getLogger("contentos.worker")
Handler = Callable[[TaskEnvelope], Awaitable[StageResult]]


def _log(event: str, **fields: Any) -> None:
    log.info(json.dumps({"event": event, **fields}, default=str))


class Worker:
    def __init__(
        self,
        client: CoreClient,
        worker_id: str,
        handlers: dict[str, Handler],
        *,
        poll_interval: float = 1.0,
    ):
        self.client = client
        self.worker_id = worker_id
        self.handlers = handlers
        self.capabilities = sorted({_capability_for(s) for s in handlers})
        self.poll_interval = poll_interval
        self.stats: dict[str, Any] = {"completed": 0, "failed": 0, "lease_lost": 0, "last_poll_at": None}
        self._stop = asyncio.Event()

    def stop(self) -> None:
        self._stop.set()

    async def run_forever(self) -> None:
        backoff = self.poll_interval
        while not self._stop.is_set():
            try:
                did_work = await self.run_once()
                backoff = self.poll_interval
                if not did_work:
                    await self._sleep(self.poll_interval)
            except (httpx.HTTPError, ValidationError) as e:
                # Core API unavailable or contract mismatch: back off, keep going.
                _log("poll_error", error=repr(e))
                backoff = min(backoff * 2, 30.0)
                await self._sleep(backoff * (0.5 + random.random() / 2))

    async def _sleep(self, s: float) -> None:
        with contextlib.suppress(TimeoutError):
            await asyncio.wait_for(self._stop.wait(), timeout=s)

    async def run_once(self) -> bool:
        self.stats["last_poll_at"] = datetime.now(UTC).isoformat()
        env = await self.client.claim(self.worker_id, self.capabilities)
        if env is None:
            return False
        await self.execute(env)
        return True

    async def execute(self, env: TaskEnvelope) -> None:
        ids = {"task_id": env.task_id, "job_id": env.job_id, "workspace_id": env.workspace_id,
               "stage": env.stage, "attempt": env.attempt}
        _log("task_claimed", **ids)
        handler = self.handlers.get(env.stage)
        spend.start()
        work = asyncio.create_task(self._run_handler(handler, env))
        hb = asyncio.create_task(self._heartbeat(env, work))
        try:
            result_or_failure = await work
        except asyncio.CancelledError:
            if hb.done() and isinstance(hb.exception(), LeaseLost):
                self.stats["lease_lost"] += 1
                _log("lease_lost_abandoned", **ids)
                await self._report_spend(env)
                return
            raise
        finally:
            hb.cancel()
            with contextlib.suppress(asyncio.CancelledError, LeaseLost):
                await hb
        try:
            if isinstance(result_or_failure, StageResult):
                out = await self.client.complete(env.task_id, env.lease_token, result_or_failure)
                self.stats["completed"] += 1
                _log("task_completed", **ids, outcome=out.get("outcome"))
            else:
                result_or_failure.usage = spend.total()
                out = await self.client.fail(env.task_id, env.lease_token, result_or_failure)
                self.stats["failed"] += 1
                _log("task_failed", **ids, code=result_or_failure.code, outcome=out.get("outcome"))
        except LeaseLost:
            self.stats["lease_lost"] += 1
            _log("lease_lost_on_report", **ids)

    async def _report_spend(self, env: TaskEnvelope) -> None:
        """Work stopped by a cancel still cost money. Refused when another worker holds the task now."""
        if not (usage := spend.total()):
            return
        stopped = TaskFailure(code="cancelled", message="stopped while working", retryable=False, usage=usage)
        with contextlib.suppress(LeaseLost, httpx.HTTPError):
            await self.client.fail(env.task_id, env.lease_token, stopped)

    async def _run_handler(self, handler: Handler | None, env: TaskEnvelope) -> StageResult | TaskFailure:
        if handler is None:
            return TaskFailure(code="unsupported_stage", message=f"no handler for {env.stage}", retryable=False)
        if env.agent is not None:
            missing = [t for t in STAGE_TOOLS.get(env.stage, []) if t not in env.agent.allowed_tools]
            if missing:
                # The agent definition, not the worker, decides what a stage may use.
                return TaskFailure(code="tool_not_permitted", retryable=False,
                                   message=f"agent {env.agent.slug} v{env.agent.version} lacks {', '.join(missing)}")
        try:
            if env.agent is not None:
                return await asyncio.wait_for(handler(env), timeout=env.agent.timeout_seconds)
            return await handler(env)
        except TransientError as e:
            return TaskFailure(code=e.code, message=str(e), retryable=True,
                               retry_after_seconds=e.retry_after_seconds)
        except PermanentError as e:
            return TaskFailure(code=e.code, message=str(e), retryable=False)
        except ValidationError as e:
            return TaskFailure(code="invalid_output", message=str(e)[:500], retryable=False)
        except TimeoutError:
            return TaskFailure(code="timeout", message="handler timed out", retryable=True)
        except Exception as e:  # noqa: BLE001 - unknown errors are treated as transient
            log.exception("handler crashed")
            return TaskFailure(code="internal_error", message=repr(e)[:500], retryable=True)

    async def _heartbeat(self, env: TaskEnvelope, work: asyncio.Task[Any]) -> None:
        lease_s = max((env.lease_until - datetime.now(UTC)).total_seconds(), 3.0)
        interval = max(lease_s / 3, 1.0)
        while True:
            await asyncio.sleep(interval)
            try:
                await self.client.heartbeat(env.task_id, env.lease_token)
            except LeaseLost:
                work.cancel()  # cooperative cancel: stop side effects
                raise
            except httpx.HTTPError as e:
                _log("heartbeat_error", task_id=env.task_id, error=repr(e))


MEDIA_STAGES = ("assets", "render", "qc")

# Tools each stage needs; the pinned agent must allow all of them (ADR 0002).
STAGE_TOOLS: dict[str, list[str]] = {
    "research": ["llm.text"],
    "script": ["llm.text"],
    "storyboard": ["llm.text"],
    "assets": ["tts.speech", "image.render", "storage.write"],
    "render": ["storage.read", "ffmpeg.render", "storage.write"],
    "qc": ["storage.read", "ffmpeg.probe"],
}


def prompt_version(env: TaskEnvelope, prompt_id: str, default: int) -> int:
    """The prompt version pinned by the task's agent, else the worker default."""
    if env.agent is not None and prompt_id in env.agent.prompt_versions:
        return env.agent.prompt_versions[prompt_id]
    return default


def _capability_for(stage: str) -> str:
    return "media" if stage in MEDIA_STAGES else "ai"
