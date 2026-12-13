"""Evidence sources. Mock mode uses deterministic synthetic documents; the
SSRF-guarded fetcher is for real research sources (not enabled in mock mode).

Fetched text is untrusted data: it is length-limited, stripped of markup and
fenced before it reaches a prompt.
"""

from __future__ import annotations

import asyncio
import hashlib
import ipaddress
import socket
import time
import zlib
from collections.abc import Awaitable, Callable
from dataclasses import dataclass
from datetime import UTC, datetime
from html.parser import HTMLParser
from urllib.parse import urljoin, urlsplit

import httpx

from .errors import PermanentError, TransientError
from .schemas import EvidenceDoc

MAX_BYTES = 2_000_000
MAX_REDIRECTS = 3
ALLOWED_TYPES = ("text/html", "text/plain", "application/json", "application/xhtml+xml")

_MOCK_TEMPLATES = [
    "Teams that document {t} as a repeatable workflow spend less time on manual data collection. "
    "The workflow usually starts with a scheduled trigger and a single source of truth.",
    "A common failure in {t} is copying numbers between tools by hand. "
    "Manual copying introduces errors that are only noticed after decisions are made.",
    "Automating {t} works best when each step has an owner and a fallback. "
    "Without an owner, automated workflows tend to break silently.",
    "In the synthetic sample, operators reported saving 4 hours per week after automating {t}. "
    "This figure is illustrative test data, not a measured result.",
]


def mock_evidence(topic: str) -> list[EvidenceDoc]:
    t = topic.strip().lower()
    h = hashlib.sha256(t.encode()).hexdigest()[:8]
    docs = []
    for i, tmpl in enumerate(_MOCK_TEMPLATES, start=1):
        docs.append(EvidenceDoc(
            source_id=f"src-{i}", url=f"https://example.invalid/mock/{h}/{i}",
            title=f"Synthetic evidence {i}: {topic}", retrieved_at="2026-01-01T00:00:00Z",
            license="synthetic-test-data-not-for-publication", excerpt=tmpl.format(t=t), synthetic=True,
        ))
    return docs


# ---------------- SSRF-guarded fetch ----------------

Resolver = Callable[[str, int], Awaitable[list[str]]]


async def system_resolver(host: str, port: int) -> list[str]:
    infos = await asyncio.get_running_loop().getaddrinfo(host, port, type=socket.SOCK_STREAM)
    return sorted({i[4][0] for i in infos})


NAT64 = ipaddress.ip_network("64:ff9b::/96")  # some networks turn these into the IPv4 address at the end


def is_public_ip(ip: str) -> bool:
    addr = ipaddress.ip_address(ip)
    if isinstance(addr, ipaddress.IPv6Address) and addr.ipv4_mapped:
        addr = addr.ipv4_mapped
    if isinstance(addr, ipaddress.IPv6Address) and addr in NAT64:
        addr = ipaddress.IPv4Address(int(addr) & 0xFFFFFFFF)
    return addr.is_global and not (addr.is_multicast or addr.is_reserved or addr.is_loopback
                                   or addr.is_link_local or addr.is_private or addr.is_unspecified)


async def validate_url(url: str, resolver: Resolver) -> None:
    parts = urlsplit(url)
    if parts.scheme not in ("http", "https"):
        raise PermanentError("unsafe_url", f"scheme not allowed: {parts.scheme!r}")
    if not parts.hostname or parts.username or parts.password:
        raise PermanentError("unsafe_url", "URL must have a host and no credentials")
    port = parts.port or (443 if parts.scheme == "https" else 80)
    if port not in (80, 443):
        raise PermanentError("unsafe_url", f"port not allowed: {port}")
    try:
        ips = [parts.hostname] if _is_ip(parts.hostname) else await resolver(parts.hostname, port)
    except OSError as e:
        raise TransientError("dns_error", f"cannot resolve {parts.hostname}: {e}") from e
    if not ips or not all(is_public_ip(ip) for ip in ips):
        raise PermanentError("unsafe_url", f"{parts.hostname} resolves to a non-public address")


def _is_ip(host: str) -> bool:
    try:
        ipaddress.ip_address(host.strip("[]"))
        return True
    except ValueError:
        return False


class _Text(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.parts: list[str] = []
        self.title = ""
        self._skip = 0
        self._in_title = False

    def handle_starttag(self, tag, attrs):
        if tag in ("script", "style", "noscript", "template"):
            self._skip += 1
        self._in_title = tag == "title"

    def handle_endtag(self, tag):
        if tag in ("script", "style", "noscript", "template") and self._skip:
            self._skip -= 1
        self._in_title = False

    def handle_data(self, data):
        if self._in_title:
            self.title += data
        elif not self._skip and data.strip():
            self.parts.append(data.strip())


@dataclass(frozen=True)
class FetchedPage:
    """Raw bytes of a fetched page, for parsers (the web connector) that need markup."""
    url: str
    status: int
    content_type: str
    body: bytes
    encoding: str
    elapsed_ms: int

    def text(self) -> str:
        return self.body.decode(self.encoding or "utf-8", errors="replace")


async def safe_fetch_raw(url: str, *, resolver: Resolver = system_resolver,
                         transport: httpx.AsyncBaseTransport | None = None, request_timeout: float = 15.0,
                         user_agent: str = "ContentOS-Research/0.1", max_bytes: int = MAX_BYTES) -> FetchedPage:
    """Fetch a public URL with SSRF guards. Each redirect hop is re-validated.

    Residual risk: DNS can change between validation and connect (rebinding);
    workers must also run with egress restricted at the network layer.

    Error codes: 401/403 → `access_denied`, 404/410 → `invalid_source`, other
    4xx → `fetch_failed` (all permanent); 429/5xx/timeouts are transient.
    """
    started = time.monotonic()
    async with httpx.AsyncClient(follow_redirects=False, timeout=request_timeout, transport=transport,
                                 # Uncompressed: a small packed page can unpack to far more than max_bytes.
                                 headers={"User-Agent": user_agent, "Accept-Encoding": "identity"}) as client:
        current = url
        for _ in range(MAX_REDIRECTS + 1):
            await validate_url(current, resolver)
            try:
                async with client.stream("GET", current) as r:
                    if r.is_redirect:
                        loc = r.headers.get("location")
                        if not loc:
                            raise PermanentError("bad_redirect", "redirect without location")
                        current = urljoin(current, loc)
                        continue
                    if r.status_code == 429 or r.status_code >= 500:
                        after = r.headers.get("retry-after", "")
                        raise TransientError("fetch_upstream", f"{r.status_code} from source",
                                             min(float(after), 86_400.0) if after.isdigit() else None)
                    if r.status_code in (401, 403):
                        raise PermanentError("access_denied", f"{r.status_code} from source")
                    if r.status_code in (404, 410):
                        raise PermanentError("invalid_source", f"{r.status_code} from source")
                    if r.status_code >= 400:
                        raise PermanentError("fetch_failed", f"{r.status_code} from source")
                    ctype = r.headers.get("content-type", "").split(";")[0].strip().lower()
                    if ctype not in ALLOWED_TYPES:
                        raise PermanentError("unsupported_content", f"content-type {ctype!r} not allowed")
                    packed = r.headers.get("content-encoding", "identity").strip().lower()
                    if packed not in ("", "identity", "gzip"):
                        raise PermanentError("compressed_page", f"the page was sent as {packed[:40]!r}")
                    declared = int(r.headers.get("content-length") or 0)
                    if declared > max_bytes:
                        raise PermanentError("too_large", f"{declared} bytes exceeds {max_bytes}")
                    buf = bytearray()
                    # Some sites send gzip whatever we ask for. It is unpacked here, never past the limit.
                    unpack = zlib.decompressobj(wbits=31) if packed == "gzip" else None
                    async for chunk in r.aiter_raw() if unpack else r.aiter_bytes():
                        buf += unpack.decompress(chunk, max_bytes + 1 - len(buf)) if unpack else chunk
                        if len(buf) > max_bytes:
                            raise PermanentError("too_large", f"body exceeds {max_bytes} bytes")
            except zlib.error as e:
                raise PermanentError("compressed_page", "the page could not be unpacked") from e
            except httpx.TimeoutException as e:
                raise TransientError("fetch_timeout", str(e)) from e
            except httpx.TransportError as e:
                raise TransientError("fetch_network", str(e)) from e
            return FetchedPage(url=current, status=r.status_code, content_type=ctype, body=bytes(buf),
                               encoding=r.encoding or "utf-8",
                               elapsed_ms=int((time.monotonic() - started) * 1000))
        raise PermanentError("too_many_redirects", f"more than {MAX_REDIRECTS} redirects")


async def safe_fetch(url: str, source_id: str, *, resolver: Resolver = system_resolver,
                     transport: httpx.AsyncBaseTransport | None = None, request_timeout: float = 15.0,
                     excerpt_chars: int = 4000) -> EvidenceDoc:
    """Fetch a public URL (see `safe_fetch_raw`) and reduce it to an evidence excerpt."""
    page = await safe_fetch_raw(url, resolver=resolver, transport=transport, request_timeout=request_timeout)
    text, title = page.text(), ""
    if page.content_type in ("text/html", "application/xhtml+xml"):
        p = _Text()
        p.feed(text)
        text, title = " ".join(p.parts), p.title.strip()
    return EvidenceDoc(source_id=source_id, url=page.url, title=title[:200] or page.url,
                       retrieved_at=datetime.now(UTC).isoformat(), license="unknown-review-required",
                       excerpt=" ".join(text.split())[:excerpt_chars])
