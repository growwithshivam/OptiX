"""ADR 0025: payment links in test mode. Rust decides what is due and what a payment becomes;
this module only talks to Razorpay and, when Razorpay does not answer, to Cashfree."""

from __future__ import annotations

import asyncio
import json
import logging
import os
from collections.abc import Callable
from decimal import Decimal
from typing import Any

import httpx

from contentos_worker.client import CoreClient
from contentos_worker.errors import LeaseLost

log = logging.getLogger("contentos.payments")
CASHFREE_VERSION = "2026-01-01"


class Refused(Exception):
    """The provider said no; the same question gets the same answer."""


class Unavailable(Exception):
    """No answer, or a fault at the provider's side."""


def _message(body: Any) -> str:
    if not isinstance(body, dict):
        return "no reason given"
    error = body.get("error")  # Razorpay; Cashfree has a plain message
    text = error.get("description") if isinstance(error, dict) else body.get("message")
    return str(text or "no reason given")[:200]


class _Provider:
    id: str
    name: str

    def __init__(self, http: httpx.AsyncClient):
        self._http = http

    async def _call(self, method: str, path: str, **kw: Any) -> Any:
        try:
            r = await self._http.request(method, path, **kw)
        except httpx.HTTPError as e:
            raise Unavailable(f"{self.name} did not answer ({type(e).__name__})") from e
        if r.status_code >= 500 or r.status_code == 429:
            raise Unavailable(f"{self.name} answered {r.status_code}")
        try:
            body = r.json()
        except ValueError as e:
            raise Unavailable(f"{self.name} sent an answer that is not JSON") from e
        if r.status_code == 401:
            raise Unavailable(f"{self.name} refused the key")
        if r.status_code >= 400:
            raise Refused(f"{self.name}: {_message(body)}")
        return body


class Razorpay(_Provider):
    id, name = "razorpay", "Razorpay"
    _STATES = {"paid": "paid", "expired": "expired", "cancelled": "cancelled"}

    async def create(self, item: dict[str, Any]) -> tuple[str, str]:
        # An earlier try may have made the link although its answer got lost.
        old = await self._call("GET", "payment_links/", params={"reference_id": item["id"]})
        for link in old.get("payment_links") or []:
            if link.get("reference_id") == item["id"] and link.get("status") == "created":
                return link["id"], link["short_url"]
        link = await self._call("POST", "payment_links/", json={
            "amount": item["amount_minor"], "currency": "INR", "accept_partial": False,
            "reference_id": item["id"], "description": item["purpose"],
            # We send nobody a message; the owner shares the link.
            "notify": {"sms": False, "email": False}, "reminder_enable": False})
        return link["id"], link["short_url"]

    def _state(self, link: dict[str, Any]) -> dict[str, Any]:
        paid = link.get("payments") or []
        return {"state": self._STATES.get(link["status"], "open"), "paid_minor": int(link["amount_paid"]),
                "payment_id": paid[0]["payment_id"] if paid else None}

    async def check(self, item: dict[str, Any]) -> dict[str, Any]:
        return self._state(await self._call("GET", f"payment_links/{item['link_id']}"))

    async def cancel(self, item: dict[str, Any]) -> dict[str, Any]:
        return self._state(await self._call("POST", f"payment_links/{item['link_id']}/cancel"))


class Cashfree(_Provider):
    id, name = "cashfree", "Cashfree"
    _STATES = {"PAID": "paid", "EXPIRED": "expired", "CANCELLED": "cancelled"}

    async def create(self, item: dict[str, Any]) -> tuple[str, str]:
        if not item.get("payer_phone"):
            raise Refused("Cashfree needs the payer's phone number")
        try:
            link = await self._call("POST", "links", json={
                "link_id": item["id"], "link_currency": "INR", "link_purpose": item["purpose"],
                "link_amount": float(Decimal(item["amount_minor"]) / 100), "link_partial_payments": False,
                "customer_details": {"customer_phone": item["payer_phone"]},
                "link_notify": {"send_sms": False, "send_email": False}, "link_auto_reminders": False})
        except Refused:
            # Made by an earlier try whose answer got lost? Otherwise the refusal stands.
            try:
                link = await self._call("GET", f"links/{item['id']}")
            except Refused:
                link = {}
            if link.get("link_status") != "ACTIVE":
                raise
        return link["link_id"], link["link_url"]

    def _state(self, link: dict[str, Any]) -> dict[str, Any]:
        return {"state": self._STATES.get(link["link_status"], "open"),
                "paid_minor": int(Decimal(str(link["link_amount_paid"])) * 100), "payment_id": None}

    async def check(self, item: dict[str, Any]) -> dict[str, Any]:
        return self._state(await self._call("GET", f"links/{item['link_id']}"))

    async def cancel(self, item: dict[str, Any]) -> dict[str, Any]:
        return self._state(await self._call("POST", f"links/{item['link_id']}/cancel"))


def from_env(env: Callable[[str], str | None] = os.environ.get,
             transport: httpx.AsyncBaseTransport | None = None) -> list[_Provider]:
    """The connected providers, first choice first. Live keys are left out (core-api says so on the page)."""
    get = lambda k: (env(k) or "").strip()  # noqa: E731
    # For tests of the whole flow: a stand-in on this machine, never another address.
    local = get("PAYMENTS_TEST_URL")
    if local and not local.startswith("http://127.0.0.1:"):
        raise ValueError("PAYMENTS_TEST_URL must be on 127.0.0.1")
    out: list[_Provider] = []
    key, secret = get("RAZORPAY_KEY_ID"), get("RAZORPAY_KEY_SECRET")
    if key.startswith("rzp_test_") and secret:
        out.append(Razorpay(httpx.AsyncClient(base_url=f"{local}/v1/" if local else "https://api.razorpay.com/v1/",
                                              auth=(key, secret), timeout=15, transport=transport)))
    app, secret = get("CASHFREE_APP_ID"), get("CASHFREE_SECRET_KEY")
    if app and secret and "_prod_" not in secret:
        out.append(Cashfree(httpx.AsyncClient(
            base_url=f"{local}/pg/" if local else "https://sandbox.cashfree.com/pg/", timeout=15, transport=transport,
            headers={"x-client-id": app, "x-client-secret": secret, "x-api-version": CASHFREE_VERSION})))
    return out


async def handle(providers: list[_Provider], item: dict[str, Any]) -> dict[str, Any]:
    """One due payment; returns the report for Rust."""
    if item["todo"] == "create":
        passed_over: list[str] = []
        for p in providers:
            if p.id == "cashfree" and passed_over and not item.get("payer_phone"):
                # Without a phone number there is no second choice, so Razorpay is tried again later.
                break
            try:
                link_id, url = await p.create(item)
            except Unavailable as e:
                # Its link, if one was made after all, is never shown to anybody, so it can not be paid.
                passed_over.append(str(e))
                continue
            except Refused as e:
                return {"outcome": "refused", "message": str(e)}
            note = f"{'; '.join(passed_over)}; {p.name} was used" if passed_over else None
            return {"outcome": "link", "provider": p.id, "link_id": link_id, "url": url, "note": note}
        return {"outcome": "unavailable", "message": "; ".join(passed_over) or "no payment provider is connected"}
    p = next((p for p in providers if p.id == item["provider"]), None)
    if p is None:
        return {"outcome": "unavailable", "message": f"{item['provider']} is not connected any more"}
    try:
        try:
            state = await (p.cancel(item) if item["todo"] == "cancel" else p.check(item))
        except Refused:
            if item["todo"] != "cancel":
                raise
            state = await p.check(item)  # already paid, expired or cancelled there
        return {"outcome": "state", **state}
    except Unavailable as e:
        return {"outcome": "unavailable", "message": str(e)}
    except Refused as e:
        return {"outcome": "refused", "message": str(e)}


async def run_once(client: CoreClient, providers: list[_Provider]) -> int:
    done = 0
    for item in await client.claim_payments():
        try:
            report = await handle(providers, item)
        except (KeyError, TypeError, ValueError, ArithmeticError) as e:
            report = {"outcome": "unavailable", "message": f"an answer had an unexpected form ({type(e).__name__})"}
        try:
            await client.report_payment(item["id"], item["lease_token"], report)
            done += 1
        except LeaseLost:
            log.info(json.dumps({"event": "payment_lease_lost", "payment_id": item["id"]}))
    return done


async def loop(client: CoreClient, stop: asyncio.Event, interval: float = 3.0) -> None:
    """Does nothing at all while no provider is connected."""
    providers = from_env()
    if not providers:
        log.info(json.dumps({"event": "payments_not_connected"}))
        return
    while not stop.is_set():
        try:
            await run_once(client, providers)
        except Exception as e:  # noqa: BLE001 - keep the worker alive; Rust offers unfinished leases again
            log.warning(json.dumps({"event": "payments_error", "error": type(e).__name__}))
        try:
            await asyncio.wait_for(stop.wait(), timeout=interval)
        except TimeoutError:
            pass
