"""vidIQ MCP research source (docs/archive/plans/vidiq-mcp-research.md). Read-only:
only the research tools in ALLOWED can be called, so vidIQ's publish/edit tools
can never bypass core-api's approval-bound publishing. Results are untrusted
data; callers fence them before they reach a prompt.

Off unless VIDIQ_API_KEY is set. Check a new key with:
    python -m contentos_worker.vidiq            # lists the tools the key exposes
"""

from __future__ import annotations

import asyncio
import json
import os
from datetime import UTC, datetime
from typing import Any

import httpx

from . import spend
from .contracts import Usage
from .errors import PermanentError, TransientError
from .schemas import EvidenceDoc

URL = "https://mcp.vidiq.com/mcp"
# Verified against the live server on 2026-11-30: real names carry a vidiq_ prefix.
ALLOWED = {"keyword_research", "outliers", "trending_videos", "instagram_tiktok_outlier_search"}
CREDITS_PER_CALL = 5  # observed on every research call; used when a response does not report its spend
_METRICS = ("viewCount", "breakoutScore", "vph", "engagementRate", "subscriberCount", "volume", "competition",
            "estimatedMonthlySearch", "searchDemandGrowthPct", "views", "likes", "followers", "outlierScore",
            "medianViews")


def _base(tool: str) -> str:
    return tool.removeprefix("vidiq_")


class Vidiq:
    def __init__(self, api_key: str, url: str = URL, *, transport: httpx.AsyncBaseTransport | None = None,
                 max_calls: int = 6, inr_per_credit: float = 0.0) -> None:
        self._key, self._url, self._transport = api_key, url, transport
        self._max_calls, self._inr = max_calls, inr_per_credit
        self._session: str | None = None
        self._ready = False
        self._id = 0
        self._calls = 0
        self.credits = 0

    async def _rpc(self, method: str, params: dict[str, Any] | None = None, *, notify: bool = False) -> Any:
        self._id += 1
        msg: dict[str, Any] = {"jsonrpc": "2.0", "method": method, "params": params or {}}
        if not notify:
            msg["id"] = self._id
        # shortcut: Bearer is assumed for the read-only API key, confirm on the first live call
        headers = {"Authorization": f"Bearer {self._key}", "Accept": "application/json, text/event-stream"}
        if self._session:
            headers["Mcp-Session-Id"] = self._session
        try:
            async with httpx.AsyncClient(timeout=30.0, transport=self._transport) as c:
                r = await c.post(self._url, json=msg, headers=headers)
        except httpx.TransportError as e:  # includes timeouts
            raise TransientError("vidiq_network", str(e)) from e
        if r.status_code in (401, 403):
            raise PermanentError("vidiq_auth", f"vidIQ rejected the API key ({r.status_code})")
        if r.status_code == 429 or r.status_code >= 500:
            raise TransientError("vidiq_upstream", f"{r.status_code} from vidIQ")
        if r.status_code >= 400:
            raise PermanentError("vidiq_request", f"{r.status_code} from vidIQ")
        self._session = r.headers.get("mcp-session-id") or self._session
        if notify:
            return None
        if r.headers.get("content-type", "").startswith("text/event-stream"):
            frames = [json.loads(ln[5:]) for ln in r.text.splitlines() if ln.startswith("data:")]
            body = next((f for f in frames if f.get("id") == msg["id"]), {})
        else:
            body = r.json()
        if "result" not in body:
            raise PermanentError("vidiq_protocol", str(body.get("error") or "no result from vidIQ")[:300])
        return body["result"]

    async def _init(self) -> None:
        if not self._ready:
            await self._rpc("initialize", {"protocolVersion": "2025-03-26", "capabilities": {},
                                           "clientInfo": {"name": "contentos-research", "version": "0.1"}})
            await self._rpc("notifications/initialized", notify=True)
            self._ready = True

    async def tools(self) -> list[dict[str, Any]]:
        """Every tool the key exposes (for the CLI check below)."""
        await self._init()
        return (await self._rpc("tools/list"))["tools"]

    async def call(self, tool: str, args: dict[str, Any]) -> list[dict[str, Any]]:
        base = _base(tool)
        if base not in ALLOWED:
            raise PermanentError("vidiq_tool_not_allowed", f"vidIQ tool {tool!r} is not allowed (read-only research)")
        if self._calls >= self._max_calls:
            raise PermanentError("vidiq_call_cap", f"vidIQ call cap of {self._max_calls} reached")
        await self._init()
        self._calls += 1
        self._spend(CREDITS_PER_CALL)  # counted before the call: a failed call may still be billed
        result = await self._rpc("tools/call", {"name": f"vidiq_{base}", "arguments": args})
        text = "\n".join(c.get("text", "") for c in result.get("content", []) if c.get("type") == "text")
        if result.get("isError"):
            code = "budget_exhausted" if "credit" in text.lower() else "vidiq_tool_error"
            raise PermanentError(code, f"vidIQ {base}: {text[:300]}")
        structured = result.get("structuredContent") or {}
        self._spend((structured.get("_credits") or {}).get("used", CREDITS_PER_CALL) - CREDITS_PER_CALL)
        rows: list[dict[str, Any]] = []
        for data in ((result.get("_meta") or {}).get("widgetData"), structured):
            if not rows:
                _rows(data, text, rows)
        return rows

    def _spend(self, credits: float) -> None:
        self.credits += credits
        if credits > 0:
            spend.add(self._usage(credits))

    def _usage(self, credits: float) -> Usage:
        return Usage(provider="vidiq", units=credits, cost_minor=round(credits * self._inr * 100))

    def usage(self) -> Usage:
        return self._usage(self.credits)


def _num(v: float) -> float:
    return v if isinstance(v, int) else round(v, 1 if abs(v) >= 1 else 3)


def _when(v: Any) -> str:
    return datetime.fromtimestamp(v, UTC).isoformat() if isinstance(v, int | float) else str(v or "")


def _rows(data: Any, text: str, out: list[dict[str, Any]]) -> None:
    """Collect video, keyword and reel rows from anywhere in a tool result."""
    if isinstance(data, list):
        for x in data:
            _rows(x, text, out)
    if not isinstance(data, dict):
        return
    if "videoId" in data and data.get("videoTitle"):
        row = {"kind": "youtube", "title": str(data["videoTitle"]), "text": "",
               "url": f"https://www.youtube.com/watch?v={data['videoId']}",
               "published_at": _when(data.get("videoPublishedAt"))}
    elif data.get("keyword") and "competition" in data:
        row = {"kind": "keywords", "title": f"keyword: {data['keyword']}", "text": "", "url": "",
               "published_at": ""}
    elif data.get("creatorHandle") and data.get("url"):
        url = str(data["url"])
        first = (str(data.get("description") or "").strip().splitlines() or [""])[0]
        # vidIQ's per-reel breakdown (concept, hook, format) is only in the markdown text, one block per reel.
        block = next((b for b in text.split("\n\n**@") if url in b), "")
        row = {"kind": "instagram" if "instagram.com" in url else "tiktok",
               "title": f"@{data['creatorHandle']}: {first}"[:200], "text": block and f"@{block}".strip(), "url": url,
               "published_at": _when(data.get("datePosted"))}
    else:
        for x in data.values():
            _rows(x, text, out)
        return
    # A null metric is unknown, not zero, so it is left out.
    row["metrics"] = {k: _num(data[k]) for k in _METRICS
                      if isinstance(data.get(k), int | float) and not isinstance(data[k], bool)}
    out.append(row)


def metrics_text(item: dict[str, Any]) -> str:
    return " ".join(f"{k}: {v}." for k, v in item["metrics"].items())


def instagram_args(query: str, audience: str) -> dict[str, Any]:
    return {"query": query, "platforms": ["instagram"], "resultsPerPlatform": 5,
            "audienceQuery": f"Culture/Region: any; Global: true; Demographics: {audience};"}


async def evidence(v: Vidiq, topic: str, platforms: list[str], audience: str) -> list[EvidenceDoc]:
    """Search demand plus breakout Shorts and/or Reels for a topic, as citable evidence docs."""
    items = await v.call("keyword_research", {"keyword": topic, "limit": 3})
    if "youtube" in platforms or "instagram" not in platforms:
        items += await v.call("outliers", {"keyword": topic, "contentType": "short", "limit": 5})
    if "instagram" in platforms:
        items += await v.call("instagram_tiktok_outlier_search", instagram_args(topic, audience))
    now = datetime.now(UTC).isoformat()
    docs = [EvidenceDoc(source_id=f"src-{i}", url=it["url"] or "https://vidiq.com", title=it["title"][:200],
                        retrieved_at=now, license=f"vidiq:{it['kind']}",
                        # A short sentence first, so there is always something brief to quote verbatim.
                        excerpt=" ".join(filter(None, [it["title"].rstrip(".") + ".", metrics_text(it),
                                                       it["text"]]))[:4000])
            for i, it in enumerate(items[:14], start=1)]
    if not docs:
        raise PermanentError("no_evidence", f"vidIQ returned nothing usable for {topic!r}")
    return docs


def from_env() -> Vidiq | None:
    key = os.environ.get("VIDIQ_API_KEY", "").strip()
    if not key:
        return None
    return Vidiq(key, os.environ.get("VIDIQ_MCP_URL") or URL,
                 max_calls=int(os.environ.get("VIDIQ_MAX_CALLS_PER_JOB") or 6),
                 inr_per_credit=float(os.environ.get("VIDIQ_INR_PER_CREDIT") or 0))


async def _main() -> None:
    v = from_env()
    if v is None:
        raise SystemExit("set VIDIQ_API_KEY first")
    for t in await v.tools():
        print(("USED " if _base(t["name"]) in ALLOWED else "     ") + t["name"])

if __name__ == "__main__":
    asyncio.run(_main())
