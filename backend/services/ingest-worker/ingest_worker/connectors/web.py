"""Web connector (plan §5): permitted public pages and feeds only.

Fetching uses the SDK's SSRF-guarded `safe_fetch_raw` (public IPs only, each
redirect re-validated, size and type limits), after a robots.txt check and
inside a per-domain rate limit. Scrapling is used **only as a parser**
(`scrapling.parser.Selector`); its fetchers are never imported, and a CI test
fails if any browser or stealth fetcher appears in the code.

No raw HTML is stored: only the extracted fields plus a hash and fetch facts.
Missing fields stay null; each item carries `extraction_confidence`, the
share of configured fields that were found."""

from __future__ import annotations

import hashlib
import os
import xml.etree.ElementTree as ET
from datetime import UTC, datetime
from email.utils import parsedate_to_datetime
from typing import Any
from urllib.parse import urljoin, urlsplit

import httpx

from contentos_worker.errors import PermanentError
from contentos_worker.evidence import FetchedPage, Resolver, safe_fetch_raw, system_resolver
from contentos_worker.ratelimit import DomainLimiter
from contentos_worker.robots import RobotsCache

from .base import Batch, SnapshotOut

PARSER_VERSION = "web/v1"
TOKEN = "OptiXBot"
DEFAULT_FIELDS = {"title", "url", "description", "published"}


def user_agent() -> str:
    base = os.environ.get("APP_BASE_URL", "").rstrip("/")
    return f"{TOKEN}/1.0" + (f" (+{base}/bot)" if base.startswith("https://") else "")


def parse_date(s: str | None) -> str | None:
    """ISO 8601 or RFC 2822 to UTC ISO; anything else is unknown (None), never guessed."""
    if not s or not s.strip():
        return None
    s = s.strip()
    for parse in (lambda v: datetime.fromisoformat(v.replace("Z", "+00:00")), parsedate_to_datetime):
        try:
            d = parse(s)
        except (ValueError, TypeError, IndexError):
            continue
        if d.tzinfo is None:
            return None  # a time without a zone would be a guess
        return d.astimezone(UTC).isoformat().replace("+00:00", "Z")
    return None


def _clean(s: str | None, limit: int) -> str | None:
    if s is None:
        return None
    s = " ".join(str(s).split())
    return s[:limit] or None


def extract_page(html: str, page_url: str, selectors: dict[str, str], max_items: int) -> tuple[list[dict], int]:
    """Items from an HTML page with per-source CSS selectors (Scrapling's parser)."""
    from scrapling.parser import Selector

    item_sel = selectors.get("item")
    if not item_sel:
        raise PermanentError("invalid_source", "configuration.selectors.item is required for a page source")
    fields = {k: v for k, v in selectors.items() if k != "item"}
    if not fields:
        raise PermanentError("invalid_source", "configure at least one field selector (title, url, …)")
    root = Selector(html, url=page_url)
    items, rejected = [], 0
    for node in root.css(item_sel)[:max_items]:
        got: dict[str, Any] = {}
        for name, sel in fields.items():
            val = node.css(sel).get()
            got[name] = val.strip() if isinstance(val, str) and val.strip() else None
        url = urljoin(page_url, got["url"]) if got.get("url") else None
        if not url or urlsplit(url).scheme not in ("http", "https"):
            rejected += 1
            continue
        found = sum(1 for v in got.values() if v)
        items.append({"title": _clean(got.get("title"), 500), "url": url,
                      "description": _clean(got.get("description"), 5000),
                      "published_at": parse_date(got.get("published")),
                      "extraction_confidence": round(found / len(fields), 3)})
    return items, rejected


def extract_feed(xml: str, page_url: str, max_items: int) -> tuple[list[dict], int]:
    """Items from RSS 2.0 or Atom. Entity expansion is bounded by the stdlib
    parser's protections and the 2 MB body limit."""
    try:
        root = ET.fromstring(xml)
    except ET.ParseError as e:
        raise PermanentError("invalid_source", f"feed is not valid XML: {e}") from e
    atom = "{http://www.w3.org/2005/Atom}"
    nodes = root.findall(".//item") or root.findall(f".//{atom}entry")
    items, rejected = [], 0
    for n in nodes[:max_items]:
        if n.tag == "item":
            title, link = n.findtext("title"), n.findtext("link")
            desc, pub = n.findtext("description"), n.findtext("pubDate")
        else:
            title = n.findtext(f"{atom}title")
            el = n.find(f"{atom}link[@rel='alternate']")
            if el is None:
                el = n.find(f"{atom}link")
            link = el.get("href") if el is not None else None
            desc = n.findtext(f"{atom}summary")
            pub = n.findtext(f"{atom}published") or n.findtext(f"{atom}updated")
        url = urljoin(page_url, link.strip()) if link and link.strip() else None
        if not url or urlsplit(url).scheme not in ("http", "https"):
            rejected += 1
            continue
        vals = [title, url, desc, pub]
        items.append({"title": _clean(title, 500), "url": url, "description": _clean(desc, 5000),
                      "published_at": parse_date(pub),
                      "extraction_confidence": round(sum(1 for v in vals if v) / len(vals), 3)})
    return items, rejected


class WebConnector:
    name = "web"
    is_mock = False

    def __init__(self, *, resolver: Resolver = system_resolver, transport: httpx.AsyncBaseTransport | None = None,
                 limiter: DomainLimiter | None = None, robots: RobotsCache | None = None):
        self._resolver, self._transport = resolver, transport
        self._limiter = limiter or DomainLimiter(float(os.environ.get("WEB_MIN_INTERVAL_SECONDS", "5")))
        self._robots = robots or RobotsCache(user_agent(), TOKEN, resolver=resolver, transport=transport)

    async def _fetch(self, url: str) -> FetchedPage:
        await self._robots.require(url)
        host = urlsplit(url).hostname or ""
        async with self._limiter.slot(host):
            try:
                return await safe_fetch_raw(url, resolver=self._resolver, transport=self._transport,
                                            user_agent=user_agent())
            except Exception as e:
                after = getattr(e, "retry_after_seconds", None)
                if after:
                    self._limiter.back_off(host, after)
                raise

    async def collect(self, source: dict[str, Any]) -> Batch:
        kind, url = source["source_type"], source["source_key"]
        cfg = source.get("configuration") or {}
        max_items = max(1, min(int(cfg.get("max_items", 30)), 200))
        if kind not in ("page", "feed"):
            raise PermanentError("invalid_source", f"web does not support source_type {kind}")
        page = await self._fetch(url)
        text = page.text()
        if kind == "feed":
            found, rejected = extract_feed(text, page.url, max_items)
        else:
            if page.content_type not in ("text/html", "application/xhtml+xml"):
                raise PermanentError("invalid_source", f"page source returned {page.content_type}")
            found, rejected = extract_page(text, page.url, cfg.get("selectors") or {}, max_items)
        fetch = {"status": page.status, "ms": page.elapsed_ms, "bytes": len(page.body),
                 "sha256": hashlib.sha256(page.body).hexdigest(), "parser": PARSER_VERSION}
        items = [{"platform": "web", "url": f["url"], "title": f["title"], "description": f["description"],
                  "published_at": f["published_at"], "format": cfg.get("content_type", "article"),
                  "language": cfg.get("language"), "region": cfg.get("region"),
                  "extraction_confidence": f["extraction_confidence"], "raw_fields": {"fetch": fetch},
                  "observations": []} for f in found]
        mean_conf = sum(i["extraction_confidence"] for i in items) / len(items) if items else 0.0
        # Template drift: nothing extracted, or most configured fields missing.
        return Batch(items=items, rejected=rejected, degraded=not items or mean_conf < 0.5)

    async def snapshot(self, items: list[dict[str, Any]]) -> SnapshotOut:
        # Web pages carry no metrics; Rust never schedules snapshots for them.
        return SnapshotOut(results=[{"item_id": i["item_id"], "missing": True} for i in items])
