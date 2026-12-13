"""HTTP client for the core API's internal task endpoints."""

from __future__ import annotations

import asyncio
from typing import Any
from uuid import UUID

import httpx

from .contracts import StageResult, TaskEnvelope, TaskFailure
from .errors import LeaseLost

# Waits before a report is sent again. The work is done and may have been paid for, so one lost message must not
# throw it away. The server ignores a second copy (AlreadyCompleted or 409).
REPORT_RETRY_DELAYS = (1.0, 2.0, 4.0)


class CoreClient:
    def __init__(self, base_url: str, token: str, *, transport: httpx.AsyncBaseTransport | None = None):
        self._http = httpx.AsyncClient(
            base_url=base_url.rstrip("/"),
            headers={"Authorization": f"Bearer {token}"},
            timeout=httpx.Timeout(10.0),
            transport=transport,
        )

    async def aclose(self) -> None:
        await self._http.aclose()

    async def claim(self, worker_id: str, capabilities: list[str]) -> TaskEnvelope | None:
        r = await self._http.post(
            "/internal/tasks/claim", json={"worker_id": worker_id, "capabilities": capabilities}
        )
        if r.status_code == 204:
            return None
        r.raise_for_status()
        return TaskEnvelope.model_validate(r.json())

    async def _lease_call(self, path: str, body: dict[str, Any], *,
                          delays: tuple[float, ...] | None = None) -> dict[str, Any]:
        for delay in (*(REPORT_RETRY_DELAYS if delays is None else delays), None):
            try:
                r = await self._http.post(path, json=body)
                if r.status_code < 500 or delay is None:
                    break
            except httpx.TransportError:
                if delay is None:
                    raise
            await asyncio.sleep(delay)
        if r.status_code == 409:
            raise LeaseLost(r.text)
        r.raise_for_status()
        return r.json()

    async def heartbeat(self, task_id: UUID, lease_token: UUID) -> dict[str, Any]:
        return await self._lease_call(f"/internal/tasks/{task_id}/heartbeat", {"lease_token": str(lease_token)},
                                      delays=())  # the caller beats again soon anyway

    async def complete(self, task_id: UUID, lease_token: UUID, result: StageResult) -> dict[str, Any]:
        body: dict[str, Any] = {"lease_token": str(lease_token), "output": result.output}
        if isinstance(result.usage, list):
            body["usage"] = [u.model_dump() for u in result.usage]
        elif result.usage is not None:
            body["usage"] = result.usage.model_dump()
        return await self._lease_call(f"/internal/tasks/{task_id}/complete", body)

    async def fail(self, task_id: UUID, lease_token: UUID, failure: TaskFailure) -> dict[str, Any]:
        return await self._lease_call(
            f"/internal/tasks/{task_id}/fail",
            {"lease_token": str(lease_token), "error": failure.model_dump(exclude_none=True)},
        )

    async def claim_skill(self, worker_id: str, capabilities: list[str]) -> dict[str, Any] | None:
        """Lease the next skill run (ADR 0012) for one of `capabilities`."""
        r = await self._http.post("/internal/skill-runs/claim",
                                  json={"worker_id": worker_id, "capabilities": capabilities})
        if r.status_code == 204:
            return None
        r.raise_for_status()
        return r.json()

    async def complete_skill(self, run_id: str, lease_token: str, output: dict[str, Any], cost_minor: int,
                             provider: str) -> dict[str, Any]:
        return await self._lease_call(f"/internal/skill-runs/{run_id}/complete",
                                      {"lease_token": lease_token, "output": output, "cost_minor": cost_minor,
                                       "provider": provider})

    async def fail_skill(self, run_id: str, lease_token: str, code: str, message: str,
                         retryable: bool, cost_minor: int = 0, provider: str = "") -> dict[str, Any]:
        return await self._lease_call(f"/internal/skill-runs/{run_id}/fail",
                                      {"lease_token": lease_token, "code": code, "message": message,
                                       "retryable": retryable, "cost_minor": cost_minor, "provider": provider})

    async def progress_skill(self, run_id: str, lease_token: str, percent: int) -> dict[str, Any]:
        """Report progress and keep the lease. LeaseLost means the run was cancelled or taken over."""
        return await self._lease_call(f"/internal/skill-runs/{run_id}/progress",
                                      {"lease_token": lease_token, "percent": percent}, delays=())

    async def claim_payments(self) -> list[dict[str, Any]]:
        """Payments with something to do at a provider (ADR 0025)."""
        r = await self._http.post("/internal/payments/claim")
        r.raise_for_status()
        return r.json()["items"]

    async def report_payment(self, payment_id: str, lease_token: str, report: dict[str, Any]) -> None:
        r = await self._http.post(f"/internal/payments/{payment_id}/report",
                                  json={"lease_token": lease_token, **report})
        if r.status_code == 409:
            raise LeaseLost(r.text)
        r.raise_for_status()

    async def claim_discovery(self, limit: int = 5) -> list[dict[str, Any]]:
        """Lease brands whose topic discovery is due (Rust owns the schedule)."""
        r = await self._http.post("/internal/discovery/claim", json={"limit": limit})
        r.raise_for_status()
        return r.json()["items"]

    async def submit_discovery(self, brand_id: str, lease_token: str, topics: list[dict[str, Any]]) -> dict[str, Any]:
        return await self._lease_call(f"/internal/discovery/{brand_id}/results",
                                      {"lease_token": lease_token, "topics": topics})

    # ---- viral intelligence ingestion (ADR 0014): Rust schedules, the ingest-worker collects ----

    async def claim_analysis(self, tasks: list[str]) -> dict[str, Any] | None:
        """Lease the next Radar analysis run (ADR 0015) for one of `tasks`."""
        r = await self._http.post("/internal/analysis/claim", json={"tasks": tasks})
        if r.status_code == 204:
            return None
        r.raise_for_status()
        return r.json()

    async def complete_analysis(self, run_id: str, body: dict[str, Any]) -> dict[str, Any]:
        """Rust validates the result; 422 (bad result, forged evidence) raises HTTPStatusError."""
        return await self._lease_call(f"/internal/analysis/{run_id}/complete", body)

    async def fail_analysis(self, run_id: str, lease_token: str, code: str, message: str,
                            retryable: bool, cost_minor: int = 0, provider: str = "") -> dict[str, Any]:
        return await self._lease_call(f"/internal/analysis/{run_id}/fail",
                                      {"lease_token": lease_token, "code": code, "message": message,
                                       "retryable": retryable, "cost_minor": cost_minor, "provider": provider})

    async def claim_ingestion(self, connectors: list[str], limit: int = 5) -> list[dict[str, Any]]:
        r = await self._http.post("/internal/ingestion/claim", json={"connectors": connectors, "limit": limit})
        r.raise_for_status()
        return r.json()["items"]

    async def submit_ingestion(self, run_id: str, body: dict[str, Any]) -> dict[str, Any]:
        return await self._lease_call(f"/internal/ingestion/runs/{run_id}/results", body)

    async def fail_ingestion(self, run_id: str, body: dict[str, Any]) -> dict[str, Any]:
        return await self._lease_call(f"/internal/ingestion/runs/{run_id}/fail", body)

    async def claim_snapshots(self, connector: str, limit: int = 50) -> dict[str, Any]:
        r = await self._http.post("/internal/snapshots/claim", json={"connector": connector, "limit": limit})
        r.raise_for_status()
        return r.json()

    async def submit_snapshots(self, body: dict[str, Any]) -> dict[str, Any]:
        return await self._lease_call("/internal/snapshots/results", body)
