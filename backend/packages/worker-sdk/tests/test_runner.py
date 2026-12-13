import asyncio
import json
from datetime import UTC, datetime, timedelta
from uuid import uuid4

import httpx
import pytest
from pydantic import ValidationError

from contentos_worker import PermanentError, StageResult, TaskEnvelope, TransientError, Usage, spend
from contentos_worker.client import CoreClient
from contentos_worker.runner import Worker

BRAND = {"name": "Test brand", "language": "en", "audience": "D2C operators", "voice": "direct",
         "style": "explainer"}


def envelope(stage="research", lease_s=30, **input_overrides):
    inp = {"brand": BRAND, "topic": "Automate competitor research", "format": "short", "language": "en",
           "target_seconds": 45, "platforms": ["youtube"], "simulate": None, "upstream": {}}
    inp.update(input_overrides)
    return {
        "schema_version": 1, "task_id": str(uuid4()), "job_id": str(uuid4()), "workspace_id": str(uuid4()),
        "stage": stage, "capability": "media" if stage in ("render", "qc") else "ai", "attempt": 1,
        "lease_token": str(uuid4()),
        "lease_until": (datetime.now(UTC) + timedelta(seconds=lease_s)).isoformat(),
        "input": inp, "idempotency_key": "k",
    }


class FakeCore:
    """In-memory stand-in for the core API internal endpoints."""

    def __init__(self, tasks, complete_status=200, heartbeat_status=200):
        self.tasks = list(tasks)
        self.calls = []
        self.complete_status = complete_status
        self.heartbeat_status = heartbeat_status

    def handler(self, request: httpx.Request) -> httpx.Response:
        body = json.loads(request.content or b"{}")
        path = request.url.path
        self.calls.append((path.rsplit("/", 1)[-1], body))
        assert request.headers["authorization"] == "Bearer secret"
        if path.endswith("/claim"):
            return httpx.Response(200, json=self.tasks.pop(0)) if self.tasks else httpx.Response(204)
        if path.endswith("/heartbeat"):
            return httpx.Response(self.heartbeat_status, json={"lease_until": datetime.now(UTC).isoformat()})
        if path.endswith("/complete"):
            return httpx.Response(self.complete_status, json={"outcome": "advanced"})
        if path.endswith("/fail"):
            return httpx.Response(200, json={"outcome": "retry_scheduled"})
        return httpx.Response(404)


def make_worker(fake, handlers):
    client = CoreClient("http://core", "secret", transport=httpx.MockTransport(fake.handler))
    return Worker(client, "w-test", handlers, poll_interval=0.01)


def kinds(fake):
    return [c[0] for c in fake.calls]


def test_envelope_contract_is_strict():
    TaskEnvelope.model_validate(envelope())
    bad = envelope()
    bad["schema_version"] = 2
    with pytest.raises(ValidationError):
        TaskEnvelope.model_validate(bad)
    extra = envelope()
    extra["surprise"] = True
    with pytest.raises(ValidationError):
        TaskEnvelope.model_validate(extra)
    with pytest.raises(ValidationError):
        TaskEnvelope.model_validate(envelope(stage="publish"))


async def test_success_reports_complete_with_usage():
    fake = FakeCore([envelope()])

    async def ok(env):
        return StageResult(output={"x": 1}, usage=Usage(provider="mock", units=1))

    w = make_worker(fake, {"research": ok})
    assert w.capabilities == ["ai"]
    assert await w.run_once() is True
    assert kinds(fake) == ["claim", "complete"]
    assert fake.calls[1][1]["output"] == {"x": 1}
    assert fake.calls[1][1]["usage"]["provider"] == "mock"
    assert await w.run_once() is False


@pytest.mark.parametrize(
    "exc,retryable,code",
    [
        (TransientError("rate_limited", "429", 2.0), True, "rate_limited"),
        (PermanentError("auth_error", "401"), False, "auth_error"),
        (RuntimeError("boom"), True, "internal_error"),
        (TimeoutError(), True, "timeout"),
    ],
)
async def test_errors_are_classified(exc, retryable, code):
    fake = FakeCore([envelope()])

    async def bad(env):
        raise exc

    w = make_worker(fake, {"research": bad})
    await w.run_once()
    name, body = fake.calls[-1]
    assert name == "fail"
    assert body["error"]["retryable"] is retryable
    assert body["error"]["code"] == code


async def test_unknown_stage_is_permanent():
    fake = FakeCore([envelope(stage="script")])

    async def ok(env):
        return StageResult(output={})

    await make_worker(fake, {"research": ok}).run_once()
    assert fake.calls[-1][1]["error"] == {"code": "unsupported_stage", "message": "no handler for script",
                                         "retryable": False, "usage": []}


async def test_stale_lease_on_complete_is_not_fatal():
    fake = FakeCore([envelope()], complete_status=409)

    async def ok(env):
        return StageResult(output={})

    w = make_worker(fake, {"research": ok})
    await w.run_once()
    assert w.stats["lease_lost"] == 1
    assert w.stats["completed"] == 0


async def test_lost_heartbeat_cancels_work_cooperatively():
    fake = FakeCore([envelope(lease_s=3)], heartbeat_status=409)
    reached_end = False

    async def slow(env):
        nonlocal reached_end
        spend.add(Usage(provider="llm", cost_minor=7))
        await asyncio.sleep(5)
        reached_end = True
        return StageResult(output={})

    w = make_worker(fake, {"research": slow})
    await asyncio.wait_for(w.run_once(), timeout=4)
    assert reached_end is False
    assert "complete" not in kinds(fake)
    assert [b["error"]["usage"][0]["cost_minor"] for k, b in fake.calls if k == "fail"] == [7]  # already paid for
    assert w.stats["lease_lost"] == 1


async def test_run_forever_survives_core_outage():
    calls = 0

    def down(request):
        nonlocal calls
        calls += 1
        raise httpx.ConnectError("down")

    client = CoreClient("http://core", "secret", transport=httpx.MockTransport(down))
    w = Worker(client, "w", {}, poll_interval=0.01)
    t = asyncio.create_task(w.run_forever())
    await asyncio.sleep(0.2)
    w.stop()
    await asyncio.wait_for(t, timeout=2)
    assert calls >= 2


async def test_a_finished_result_survives_a_lost_message(monkeypatch):
    monkeypatch.setattr("contentos_worker.client.REPORT_RETRY_DELAYS", (0, 0))
    fake, seen = FakeCore([envelope()]), []

    def flaky(request):
        if request.url.path.endswith("/complete"):
            seen.append(1)
            if len(seen) == 1:
                raise httpx.ConnectError("lost")
            if len(seen) == 2:
                return httpx.Response(503)
        return fake.handler(request)

    async def ok(env):
        return StageResult(output={})

    w = Worker(CoreClient("http://core", "secret", transport=httpx.MockTransport(flaky)), "w", {"research": ok})
    await w.run_once()
    assert (len(seen), w.stats["completed"]) == (3, 1)


async def test_a_failure_reports_what_was_spent():
    async def handler(env):
        spend.add(Usage(provider="llm", units=10, cost_minor=3))
        await asyncio.create_task(_paid_child())
        raise TransientError("timeout", "slow")

    async def _paid_child():
        spend.add(Usage(provider="llm", units=5, cost_minor=4))

    fake = FakeCore([envelope(), envelope()])
    worker = make_worker(fake, {"research": handler})
    await worker.run_once()
    await worker.run_once()
    reports = [b["error"]["usage"] for p, b in fake.calls if p == "fail"]
    one = [{"provider": "llm", "units": 15.0, "cost_minor": 7, "currency": "INR"}]
    assert reports == [one, one]  # the second task starts from nothing
