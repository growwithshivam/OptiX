"""ADR 0025: the adapters against the answers the Razorpay and Cashfree documentation shows. No live call."""

import json

import httpx
import pytest

from ai_worker import payments
from contentos_worker.client import CoreClient

ID = "00000000-0000-4000-8000-0000000000c1"
KEYS = {"RAZORPAY_KEY_ID": "rzp_test_k", "RAZORPAY_KEY_SECRET": "s", "CASHFREE_APP_ID": "app",
        "CASHFREE_SECRET_KEY": "cfsk_ma_test_s"}
ITEM = {"id": ID, "lease_token": "l", "purpose": "DEMO hold", "amount_minor": 199998, "provider": None,
        "link_id": None, "todo": "create", "payer_phone": "+919876543210"}
RZP = {"id": "plink_1", "amount": 199998, "amount_paid": 0, "reference_id": ID, "status": "created",
       "short_url": "https://rzp.io/i/x", "payments": None}
CF = {"link_id": ID, "link_status": "ACTIVE", "link_amount": 1999.98, "link_amount_paid": 0,
      "link_url": "https://payments-test.cashfree.com/links/x"}


def world(answer, keys=KEYS):
    """`answer(method, url)` gives (status, body) or raises; every request is kept."""
    seen = []

    def handler(r: httpx.Request) -> httpx.Response:
        seen.append(r)
        status, body = answer(r.method, str(r.url))
        return httpx.Response(status, json=body)

    return payments.from_env(keys.get, httpx.MockTransport(handler)), seen


async def test_razorpay_is_first_and_its_link_is_made_once():
    made = []

    def answer(method, url):
        if method == "GET":
            return 200, {"payment_links": made}
        made.append(RZP)
        return 200, RZP

    ps, seen = world(answer)
    want = {"outcome": "link", "provider": "razorpay", "link_id": "plink_1", "url": RZP["short_url"], "note": None}
    assert await payments.handle(ps, ITEM) == want
    assert await payments.handle(ps, ITEM) == want, "a try whose answer got lost finds its link again"
    posts = [r for r in seen if r.method == "POST"]
    assert len(posts) == 1
    assert str(posts[0].url) == "https://api.razorpay.com/v1/payment_links/"
    assert posts[0].headers["authorization"].startswith("Basic ")
    body = json.loads(posts[0].content)
    assert (body["amount"], body["currency"], body["reference_id"]) == (199998, "INR", ID)
    assert body["notify"] == {"sms": False, "email": False}, "nobody gets a message from us"


@pytest.mark.parametrize("fault", [httpx.ReadTimeout("slow"), 503, 429, 401])
async def test_cashfree_takes_over_when_razorpay_does_not_answer(fault):
    def answer(method, url):
        if "razorpay" in url:
            if isinstance(fault, Exception):
                raise fault
            return fault, {"error": {"description": "x"}}
        return 200, CF

    ps, seen = world(answer)
    out = await payments.handle(ps, ITEM)
    assert (out["outcome"], out["provider"], out["url"]) == ("link", "cashfree", CF["link_url"])
    assert "Razorpay" in out["note"] and "Cashfree was used" in out["note"]
    last = seen[-1]
    assert str(last.url) == "https://sandbox.cashfree.com/pg/links"
    assert (last.headers["x-client-id"], last.headers["x-api-version"]) == ("app", "2026-01-01")
    assert json.loads(last.content)["link_amount"] == 1999.98

    out = await payments.handle(ps, {**ITEM, "payer_phone": None})
    assert out["outcome"] == "unavailable", "no phone number, no Cashfree: Razorpay is tried again later"


async def test_a_refusal_is_not_taken_to_the_other_provider():
    ps, seen = world(lambda m, u: (200, {"payment_links": []}) if m == "GET"
                     else (400, {"error": {"description": "amount is too low"}}))
    assert await payments.handle(ps, ITEM) == {"outcome": "refused", "message": "Razorpay: amount is too low"}
    assert all("razorpay" in str(r.url) for r in seen)


async def test_states_and_money_are_read_from_both():
    paid = {**RZP, "status": "paid", "amount_paid": 199998, "payments": [{"payment_id": "pay_1"}]}
    ps, _ = world(lambda m, u: (200, paid if "razorpay" in u else
                                {**CF, "link_status": "PAID", "link_amount_paid": "1999.98"}))
    rzp = {**ITEM, "todo": "check", "provider": "razorpay", "link_id": "plink_1"}
    assert await payments.handle(ps, rzp) == {
        "outcome": "state", "state": "paid", "paid_minor": 199998, "payment_id": "pay_1"}
    out = await payments.handle(ps, {**ITEM, "todo": "check", "provider": "cashfree", "link_id": ID})
    assert (out["state"], out["paid_minor"]) == ("paid", 199998)


async def test_cancelling_a_link_that_was_just_paid_finds_the_payment():
    ps, _ = world(lambda m, u: (400, {"error": {"description": "already paid"}}) if m == "POST"
                  else (200, {**RZP, "status": "paid", "amount_paid": 199998}))
    out = await payments.handle(ps, {**ITEM, "todo": "cancel", "provider": "razorpay", "link_id": "plink_1"})
    assert out["state"] == "paid"


def test_only_test_keys_and_this_machine():
    live = {**KEYS, "RAZORPAY_KEY_ID": "rzp_live_k", "CASHFREE_SECRET_KEY": "cfsk_ma_prod_s"}
    assert payments.from_env(live.get) == []
    assert payments.from_env({}.get) == []
    assert [p.id for p in payments.from_env(KEYS.get)] == ["razorpay", "cashfree"]
    with pytest.raises(ValueError):
        payments.from_env({**KEYS, "PAYMENTS_TEST_URL": "https://evil.example"}.get)


async def test_every_claimed_payment_is_reported_also_after_a_strange_answer():
    reports = []

    def core(r: httpx.Request) -> httpx.Response:
        if r.url.path.endswith("/claim"):
            return httpx.Response(200, json={"items": [ITEM]})
        reports.append(json.loads(r.content))
        return httpx.Response(204)

    client = CoreClient("http://core", "t", transport=httpx.MockTransport(core))
    ps, _ = world(lambda m, u: (200, {}))
    assert await payments.run_once(client, ps) == 1
    assert reports == [{"lease_token": "l", "outcome": "unavailable",
                        "message": "an answer had an unexpected form (KeyError)"}]
