"""robots.txt checks for web collection (plan §10). Necessary, not sufficient:
a source also needs a recorded terms review before it can be enabled.

Rules (conservative reading of RFC 9309):
- 2xx: parse and obey for our user-agent token.
- 404/410 (no robots.txt): allowed.
- 401/403: disallowed (we don't treat an access-controlled robots.txt as consent).
- 5xx, timeouts, network errors: disallowed for now (TransientError, retried later).
Results are cached per scheme+host for 24 hours."""

from __future__ import annotations

import time
from collections.abc import Callable
from urllib.parse import urlsplit
from urllib.robotparser import RobotFileParser

import httpx

from .errors import PermanentError
from .evidence import Resolver, safe_fetch_raw, system_resolver

TTL_SECONDS = 24 * 3600


class RobotsCache:
    def __init__(self, user_agent: str, token: str, *, resolver: Resolver = system_resolver,
                 transport: httpx.AsyncBaseTransport | None = None, clock: Callable[[], float] = time.monotonic):
        self.user_agent, self.token = user_agent, token
        self._resolver, self._transport, self._clock = resolver, transport, clock
        self._cache: dict[str, tuple[float, RobotFileParser | bool]] = {}

    async def _rules(self, origin: str) -> RobotFileParser | bool:
        hit = self._cache.get(origin)
        if hit and self._clock() - hit[0] < TTL_SECONDS:
            return hit[1]
        try:
            page = await safe_fetch_raw(f"{origin}/robots.txt", resolver=self._resolver, transport=self._transport,
                                        user_agent=self.user_agent, max_bytes=500_000)
            rp = RobotFileParser()
            rp.parse(page.text().splitlines())
            rules: RobotFileParser | bool = rp
        except PermanentError as e:
            if e.code == "invalid_source":
                rules = True  # no robots.txt: allowed
            elif e.code in ("access_denied", "fetch_failed"):
                rules = False
            elif e.code == "unsupported_content":
                rules = True  # served as HTML/other: treat as absent
            else:
                raise
        self._cache[origin] = (self._clock(), rules)
        return rules

    async def allowed(self, url: str) -> bool:
        parts = urlsplit(url)
        origin = f"{parts.scheme}://{parts.netloc}"
        rules = await self._rules(origin)
        if isinstance(rules, bool):
            return rules
        return rules.can_fetch(self.token, url)

    async def require(self, url: str) -> None:
        """Raise PermanentError("robots_disallowed") if robots.txt forbids `url`."""
        if not await self.allowed(url):
            raise PermanentError("robots_disallowed", f"robots.txt disallows {url}")
