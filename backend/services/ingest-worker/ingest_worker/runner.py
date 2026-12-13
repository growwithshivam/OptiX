"""Claim → collect → submit, and claim → snapshot → submit. Rust owns every
schedule and lease; this loop only executes and reports back."""

from __future__ import annotations

import asyncio
import json
import logging
from typing import Any

from contentos_worker.client import CoreClient
from contentos_worker.errors import LeaseLost, PermanentError, TransientError

from .connectors.base import Connector

log = logging.getLogger("contentos.ingest")

# One loop serves every workspace, so no source may hold it for long. Five sources are leased at once for 600 seconds.
SOURCE_SECONDS = 100.0


# A failed call may still be billed (vidIQ credits) or counted (YouTube units), so failures report both.
def _failure(lease: str, code: str, message: str, retryable: bool, retry_after: float | None = None,
             conn: Connector | None = None) -> dict[str, Any]:
    body: dict[str, Any] = {"lease_token": lease, "code": code[:64], "message": message[:500], "retryable": retryable,
                            "cost_minor": int(getattr(conn, "spent_minor", 0)),
                            "quota_units": int(getattr(conn, "units", 0))}
    if retry_after:
        body["retry_after_seconds"] = int(min(retry_after, 86_400))
    return body


async def collect_once(client: CoreClient, connectors: dict[str, Connector], limit: int = 5) -> int:
    """One pass over due sources. Returns the number of runs submitted."""
    done = 0
    for due in await client.claim_ingestion(sorted(connectors), limit):
        run, lease = due["run_id"], due["lease_token"]
        conn = connectors[due["connector"]]
        try:
            batch = await asyncio.wait_for(conn.collect(due), SOURCE_SECONDS)
            out = await client.submit_ingestion(run, batch.body(lease))
            log.info(json.dumps({"event": "ingest_submitted", "run_id": run, "connector": conn.name, **out}))
            done += 1
        except LeaseLost:
            log.info(json.dumps({"event": "ingest_lease_lost", "run_id": run}))
        except TransientError as e:
            await _report(client, run, _failure(lease, e.code, str(e), True, e.retry_after_seconds, conn))
        except PermanentError as e:
            await _report(client, run, _failure(lease, e.code, str(e), False, conn=conn))
        except TimeoutError:
            await _report(client, run, _failure(lease, "source_timeout", f"over {SOURCE_SECONDS:.0f} seconds", True,
                                                conn=conn))
        except Exception as e:  # noqa: BLE001 - an unexpected connector bug must not kill the loop
            await _report(client, run, _failure(lease, "connector_error", repr(e), True, conn=conn))
    return done


async def _report(client: CoreClient, run: str, body: dict[str, Any]) -> None:
    try:
        out = await client.fail_ingestion(run, body)
        log.warning(json.dumps({"event": "ingest_failed", "run_id": run, "code": body["code"], **out}, default=str))
    except LeaseLost:
        log.info(json.dumps({"event": "ingest_lease_lost", "run_id": run}))
    except Exception as e:  # noqa: BLE001 - one report that fails must not stop the other sources
        log.warning(json.dumps({"event": "ingest_report_failed", "run_id": run, "error": repr(e)}))


async def snapshots_once(client: CoreClient, connectors: dict[str, Connector]) -> int:
    """Refresh metrics for due items, one batch (≤50) per connector. Returns observations stored."""
    stored = 0
    for name, conn in sorted(connectors.items()):
        if not getattr(conn, "snapshots", True):
            continue  # no per-item lookup (vidIQ): items refresh when the next collect sees them
        batch = await client.claim_snapshots(name, 50)
        if not batch["items"]:
            continue
        try:
            out = await asyncio.wait_for(conn.snapshot(batch["items"]), SOURCE_SECONDS)
        except (TransientError, PermanentError, TimeoutError) as e:
            # The snapshot lease lapses and the items are offered again later.
            log.warning(json.dumps({"event": "snapshot_failed", "connector": name,
                                    "code": getattr(e, "code", "source_timeout")}))
            continue
        try:
            res = await client.submit_snapshots({"lease_token": batch["lease_token"], "connector": name,
                                                 "results": out.results,
                                                 "quota_units": out.quota_units})
            stored += res["stored"]
        except LeaseLost:
            log.info(json.dumps({"event": "snapshot_lease_lost", "connector": name}))
    return stored


async def loop(client: CoreClient, connectors: dict[str, Connector], stop: asyncio.Event,
               interval: float = 30.0) -> None:
    while not stop.is_set():
        try:
            await collect_once(client, connectors)
            await snapshots_once(client, connectors)
        except Exception as e:  # noqa: BLE001 - keep the worker alive; Rust re-offers unfinished leases
            log.warning(json.dumps({"event": "ingest_loop_error", "error": repr(e)}))
        try:
            await asyncio.wait_for(stop.wait(), timeout=interval)
        except TimeoutError:
            pass
