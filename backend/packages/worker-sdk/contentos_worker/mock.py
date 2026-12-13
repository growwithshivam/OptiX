"""Deterministic mock providers. No network calls. Outputs are labelled mock."""

from __future__ import annotations

import asyncio
import hashlib
import os

from .contracts import StageResult, TaskEnvelope, Usage
from .errors import PermanentError, TransientError

MOCK_LABEL = {"mock": True, "provider": "mock", "synthetic": True}


def seed(*parts: str) -> int:
    return int(hashlib.sha256("|".join(parts).encode()).hexdigest()[:8], 16)


def stage_delay() -> float:
    return float(os.environ.get("MOCK_STAGE_DELAY_SECONDS", "0"))


def maybe_simulate_failure(env: TaskEnvelope) -> None:
    sim = env.input.simulate
    if sim is None or sim.fail_stage != env.stage or env.attempt > sim.fail_times:
        return
    if sim.permanent:
        raise PermanentError("simulated_permanent", f"simulated permanent failure at {env.stage}")
    raise TransientError("simulated_transient", f"simulated transient failure at {env.stage}", 0.5)


def usage(units: float) -> Usage:
    return Usage(provider="mock", units=units, cost_minor=0, currency="INR")


async def run_mock(env: TaskEnvelope, build) -> StageResult:
    """Common wrapper: optional delay, simulated failures, then deterministic output."""
    delay = stage_delay()
    if delay > 0:
        await asyncio.sleep(delay)
    maybe_simulate_failure(env)
    output = build(env)
    output.update(MOCK_LABEL)
    output["stage"] = env.stage
    return StageResult(output=output, usage=usage(1.0))


async def prelude(env: TaskEnvelope) -> None:
    """Optional mock delay and simulated failure, shared by provider-backed handlers."""
    delay = stage_delay()
    if delay > 0:
        await asyncio.sleep(delay)
    maybe_simulate_failure(env)
