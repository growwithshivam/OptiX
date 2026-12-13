"""Web connector: extraction from fixtures, robots.txt, per-domain rate limits,
SSRF guards and template drift. All HTTP goes to a MockTransport; DNS goes to
a fake resolver, so nothing leaves the test."""

import asyncio
import pathlib

import httpx
import pytest

from contentos_worker.errors import PermanentError, TransientError
from contentos_worker.ratelimit import DomainLimiter
from contentos_worker.robots import RobotsCache
from ingest_worker.connectors.web import WebConnector, extract_feed, extract_page, parse_date

PUBLIC = "93.184.216.34"

PAGE = """<html><head><title>Blog</title></head><body>
<article><h2>  Five AI tools for D2C  </h2><a href="/posts/ai-tools?utm_source=x">read</a>
  <p>Short summary.</p><time datetime="2026-12-01T08:00:00Z">Dec 1</time></article>
<article><h2>Cart recovery flows</h2><a href="https://blog.example.com/posts/cart">read</a><p>More.</p></article>
<article><h2>No link here</h2><p>Orphan.</p></article>
<script>ignore()</script></body></html>"""

CHANGED = """<html><body><div class="card"><span class="t">Five AI tools</span></div></body></html>"""

RSS = """<?xml version="1.0"?><rss version="2.0"><channel><title>F</title>
<item><title>Post A</title><link>https://blog.example.com/a</link><description>A d</description>
<pubDate>Mon, 07 Dec 2026 10:00:00 +0000</pubDate></item>
<item><title>Post B</title><link>https://blog.example.com/b</link></item></channel></rss>"""

ATOM = """<?xml version="1.0"?><feed xmlns="http://www.w3.org/2005/Atom"><title>F</title>
<entry><title>Entry</title><link rel="alternate" href="https://blog.example.com/e"/>
<updated>2026-12-08T09:00:00Z</updated><summary>S</summary></entry></feed>"""

SELECTORS = {"item": "article", "title": "h2::text", "url": "a::attr(href)", "description": "p::text",
             "published": "time::attr(datetime)"}


async def public(host, port):
    return [PUBLIC]


def site(pages: dict[str, httpx.Response], calls: list[str] | None = None) -> httpx.MockTransport:
    def handler(req: httpx.Request) -> httpx.Response:
        if calls is not None:
            calls.append(str(req.url))
        resp = pages.get(req.url.path)
        return resp if resp is not None else httpx.Response(404, text="nope")
    return httpx.MockTransport(handler)


def html(body: str) -> httpx.Response:
    return httpx.Response(200, text=body, headers={"content-type": "text/html; charset=utf-8"})


def connector(transport, *, limiter=None) -> WebConnector:
    return WebConnector(resolver=public, transport=transport, limiter=limiter or DomainLimiter(0.0))


def test_page_extraction_with_configured_selectors():
    items, rejected = extract_page(PAGE, "https://blog.example.com/", SELECTORS, 30)
    assert rejected == 1, "an item without a link cannot be identified"
    assert [i["url"] for i in items] == ["https://blog.example.com/posts/ai-tools?utm_source=x",
                                         "https://blog.example.com/posts/cart"]
    a, b = items
    assert a["title"] == "Five AI tools for D2C"
    assert a["published_at"] == "2026-12-01T08:00:00Z" and a["extraction_confidence"] == 1.0
    assert b["published_at"] is None, "no date on the page: unknown, not invented"
    assert b["extraction_confidence"] == 0.75
    with pytest.raises(PermanentError):
        extract_page(PAGE, "https://blog.example.com/", {"title": "h2::text"}, 30)


def test_feeds_rss_and_atom():
    items, _ = extract_feed(RSS, "https://blog.example.com/feed", 10)
    assert [i["title"] for i in items] == ["Post A", "Post B"]
    assert items[0]["published_at"] == "2026-12-07T10:00:00Z"
    assert items[1]["published_at"] is None and items[1]["extraction_confidence"] == 0.5
    atom, _ = extract_feed(ATOM, "https://blog.example.com/feed", 10)
    assert atom == [{"title": "Entry", "url": "https://blog.example.com/e", "description": "S",
                     "published_at": "2026-12-08T09:00:00Z", "extraction_confidence": 1.0}]
    with pytest.raises(PermanentError):
        extract_feed("<rss><broken", "https://x.example.com", 10)


def test_dates_without_a_zone_are_not_guessed():
    assert parse_date("2026-12-01T08:00:00") is None
    assert parse_date("2026-12-01T08:00:00+05:30") == "2026-12-01T02:30:00Z"
    assert parse_date("yesterday") is None and parse_date(None) is None


async def test_collect_respects_robots_and_stores_fetch_facts_not_html():
    calls: list[str] = []
    t = site({"/robots.txt": httpx.Response(200, text="User-agent: *\nAllow: /\n"), "/blog": html(PAGE)}, calls)
    batch = await connector(t).collect({"source_type": "page", "source_key": "https://blog.example.com/blog",
                                        "configuration": {"selectors": SELECTORS, "language": "en"}})
    assert calls[0].endswith("/robots.txt")
    assert len(batch.items) == 2 and batch.rejected == 1 and not batch.degraded
    it = batch.items[0]
    assert it["platform"] == "web" and it["format"] == "article" and it["language"] == "en"
    assert it["observations"] == [], "web pages carry no metrics"
    fetch = it["raw_fields"]["fetch"]
    assert set(fetch) == {"status", "ms", "bytes", "sha256", "parser"} and fetch["parser"] == "web/v1"
    assert "<article>" not in str(batch.items), "no raw HTML kept"


async def test_robots_disallow_and_forbidden_robots_block_collection():
    disallow = site({"/robots.txt": httpx.Response(200, text="User-agent: OptiXBot\nDisallow: /blog\n"),
                     "/blog": html(PAGE)})
    with pytest.raises(PermanentError) as e:
        await connector(disallow).collect({"source_type": "page", "source_key": "https://blog.example.com/blog",
                                           "configuration": {"selectors": SELECTORS}})
    assert e.value.code == "robots_disallowed"
    forbidden = site({"/robots.txt": httpx.Response(403), "/blog": html(PAGE)})
    with pytest.raises(PermanentError):
        await connector(forbidden).collect({"source_type": "page", "source_key": "https://blog.example.com/blog",
                                            "configuration": {"selectors": SELECTORS}})
    # No robots.txt at all (404): allowed.
    absent = site({"/blog": html(PAGE)})
    batch = await connector(absent).collect({"source_type": "page", "source_key": "https://blog.example.com/blog",
                                             "configuration": {"selectors": SELECTORS}})
    assert batch.items


async def test_robots_is_cached_per_host():
    calls: list[str] = []
    t = site({"/robots.txt": httpx.Response(200, text=""), "/blog": html(PAGE)}, calls)
    c = connector(t)
    for _ in range(3):
        await c.collect({"source_type": "page", "source_key": "https://blog.example.com/blog",
                         "configuration": {"selectors": SELECTORS}})
    assert sum(1 for u in calls if u.endswith("/robots.txt")) == 1


async def test_template_drift_marks_the_run_degraded():
    t = site({"/blog": html(CHANGED)})
    batch = await connector(t).collect({"source_type": "page", "source_key": "https://blog.example.com/blog",
                                        "configuration": {"selectors": SELECTORS}})
    assert batch.items == [] and batch.degraded


async def test_ssrf_private_addresses_and_redirects_to_them_are_refused():
    async def private(host, port):
        return ["10.0.0.5"] if host == "internal.example.com" else [PUBLIC]

    redirect = httpx.MockTransport(lambda req: httpx.Response(302, headers={"location": "http://internal.example.com/x"})
                                   if req.url.path == "/go" else httpx.Response(404))
    c = WebConnector(resolver=private, transport=redirect, limiter=DomainLimiter(0.0))
    with pytest.raises(PermanentError) as e:
        await c.collect({"source_type": "page", "source_key": "https://blog.example.com/go",
                         "configuration": {"selectors": SELECTORS}})
    assert e.value.code == "unsafe_url"
    with pytest.raises(PermanentError) as e:
        await c.collect({"source_type": "page", "source_key": "https://internal.example.com/x",
                         "configuration": {"selectors": SELECTORS}})
    assert e.value.code == "unsafe_url"


async def test_access_denied_and_rate_limits_map_to_rust_codes():
    t = site({"/blog": httpx.Response(403, text="captcha")})
    with pytest.raises(PermanentError) as e:
        await connector(t).collect({"source_type": "page", "source_key": "https://blog.example.com/blog",
                                    "configuration": {"selectors": SELECTORS}})
    assert e.value.code == "access_denied"
    limiter = DomainLimiter(0.0)
    t = site({"/blog": httpx.Response(429, headers={"retry-after": "120"})})
    with pytest.raises(TransientError):
        await connector(t, limiter=limiter).collect({"source_type": "page",
                                                     "source_key": "https://blog.example.com/blog",
                                                     "configuration": {"selectors": SELECTORS}})
    assert limiter._next_ok["blog.example.com"] > 100, "Retry-After is honoured for the host"


async def test_domain_limiter_spaces_requests_per_host():
    now = [0.0]
    slept: list[float] = []

    async def sleep(s):
        slept.append(s)
        now[0] += s

    lim = DomainLimiter(5.0, clock=lambda: now[0], sleep=sleep)
    for _ in range(3):
        async with lim.slot("a.example.com"):
            pass
    async with lim.slot("b.example.com"):
        pass
    assert slept == [5.0, 5.0], "same host waits; another host does not"
    lim.back_off("a.example.com", 60)
    async with lim.slot("A.example.com"):
        pass
    assert slept[-1] == pytest.approx(60.0)


async def test_robots_cache_expires():
    now = [0.0]
    calls: list[str] = []
    rc = RobotsCache("UA", "OptiXBot", resolver=public, transport=site({}, calls), clock=lambda: now[0])
    await rc.allowed("https://blog.example.com/a")
    await rc.allowed("https://blog.example.com/b")
    now[0] += 25 * 3600
    await rc.allowed("https://blog.example.com/c")
    assert len(calls) == 2


def test_unsupported_source_types():
    with pytest.raises(PermanentError):
        asyncio.run(connector(site({})).collect({"source_type": "search", "source_key": "q", "configuration": {}}))


def test_no_browser_or_stealth_fetchers_anywhere():
    """Plan §5.2: Scrapling is a parser here. Stealth/browser fetchers are banned in code, not just policy."""
    root = pathlib.Path(__file__).resolve().parents[3]
    banned = ("StealthyFetcher", "DynamicFetcher", "PlayWrightFetcher", "StealthySession", "DynamicSession",
              "scrapling.fetchers", "camoufox", "patchright")
    offenders = []
    for base in ("services", "packages"):
        for p in (root / base).rglob("*.py"):
            if p.resolve() == pathlib.Path(__file__).resolve() or "site-packages" in p.parts:
                continue
            text = p.read_text(errors="ignore")
            offenders += [f"{p.relative_to(root)}: {b}" for b in banned if b in text]
    assert offenders == []


async def test_a_site_cannot_make_the_collector_wait_for_years():
    async def never(s):
        raise AssertionError(f"slept {s} seconds")

    busy = httpx.Response(429, headers={"retry-after": "999999999"})
    web = connector(site({"/blog": busy}), limiter=DomainLimiter(0.0, clock=lambda: 0.0, sleep=never))
    source = {"source_type": "page", "source_key": "https://blog.example.com/blog", "configuration": {}}
    with pytest.raises(TransientError):
        await web.collect(source)
    with pytest.raises(TransientError) as e:
        await web.collect(source)
    assert e.value.code == "rate_limited" and e.value.retry_after_seconds == 3600
