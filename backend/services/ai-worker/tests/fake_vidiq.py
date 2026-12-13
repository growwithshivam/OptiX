"""A fake vidIQ MCP server for worker tests; no live calls."""

import json

import httpx

from contentos_worker import vidiq

# Shapes match the live server (see backend/packages/worker-sdk/tests/test_vidiq.py).
VIDEOS = {"videos": [{"videoId": "abc123", "videoTitle": "I automated my reports", "viewCount": 1200000,
                      "videoPublishedAt": "2026-11-20T10:00:00Z"}], "_credits": {"used": 5}}
KEYWORDS = {"seedKeyword": {"keyword": "report automation", "volume": 60, "competition": 31}}
REEL = "https://www.instagram.com/reel/R1"
REELS = {"instagram": {"items": [{"url": REEL, "creatorHandle": "maker", "description": "One team stopped copying.",
                                  "views": 90000, "datePosted": "2026-11-21T10:00:00Z"}]}}


def client(calls: list | None = None, **kw) -> vidiq.Vidiq:
    def handler(request: httpx.Request) -> httpx.Response:
        msg = json.loads(request.content)
        if "id" not in msg:
            return httpx.Response(202)
        result = {}
        if msg["method"] == "tools/call":
            name = msg["params"]["name"]
            if calls is not None:
                calls.append(name)
            if name == "vidiq_keyword_research":
                result = {"content": [], "_meta": {"widgetData": KEYWORDS}}
            elif name == "vidiq_instagram_tiktok_outlier_search":
                text = f"## Instagram\n\n**@maker** x\n   {REEL}\n   **reel_concept**: One team stopped copying."
                result = {"content": [{"type": "text", "text": text}], "_meta": {"widgetData": REELS}}
            else:
                result = {"content": [], "structuredContent": VIDEOS}
        return httpx.Response(200, json={"jsonrpc": "2.0", "id": msg["id"], "result": result})

    return vidiq.Vidiq("k", "https://mcp.test/mcp", transport=httpx.MockTransport(handler), **kw)
