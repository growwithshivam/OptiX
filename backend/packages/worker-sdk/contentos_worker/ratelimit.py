"""Per-domain politeness for web collection (plan §10): one request at a time
per host, at least `min_interval` seconds apart (default 5 s), and a host that
answered 429/503 with Retry-After is left alone for that long, up to an hour.

Waiting is for politeness only: one loop serves every workspace, so a host that
asks for a longer pause is reported as busy instead of being waited for."""

from __future__ import annotations

import asyncio
import time
from collections.abc import Awaitable, Callable
from contextlib import asynccontextmanager

from .errors import TransientError

MAX_BACK_OFF = 3600.0


class DomainLimiter:
    def __init__(self, min_interval: float = 5.0, *, max_wait: float = 60.0,
                 clock: Callable[[], float] = time.monotonic,
                 sleep: Callable[[float], Awaitable[None]] = asyncio.sleep):
        self.min_interval, self.max_wait = min_interval, max_wait
        self._clock, self._sleep = clock, sleep
        self._locks: dict[str, asyncio.Lock] = {}
        self._next_ok: dict[str, float] = {}

    def _lock(self, host: str) -> asyncio.Lock:
        return self._locks.setdefault(host.lower(), asyncio.Lock())

    def back_off(self, host: str, seconds: float) -> None:
        """Honour a Retry-After from this host."""
        h = host.lower()
        self._next_ok[h] = max(self._next_ok.get(h, 0.0), self._clock() + min(MAX_BACK_OFF, max(0.0, seconds)))

    @asynccontextmanager
    async def slot(self, host: str):
        h = host.lower()
        async with self._lock(h):
            wait = self._next_ok.get(h, 0.0) - self._clock()
            if wait > self.max_wait:
                raise TransientError("rate_limited", "this site asked us to come back later", wait)
            if wait > 0:
                await self._sleep(wait)
            try:
                yield
            finally:
                self._next_ok[h] = max(self._next_ok.get(h, 0.0), self._clock() + self.min_interval)
