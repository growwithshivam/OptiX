"""OpenRouter chat-completions adapter (OpenAI-compatible API).

UNVERIFIED against the live API: request/response shapes follow OpenRouter's
public OpenAI-compatible docs and are exercised only with a fake transport in
tests. Model IDs, structured-output support and prices must be validated
before enabling (spec §8). Workers refuse to run with MOCK_PROVIDERS=false, so
this adapter cannot make a paid call until that gate is lifted deliberately.
"""

from __future__ import annotations

import os

import httpx

from .. import spend
from ..contracts import Usage
from ..errors import PermanentError, TransientError
from .base import ProviderJob, SyncResultStore, TextProvider, TextRequest, TextResult, TextUsage

DEFAULT_BASE_URL = "https://openrouter.ai/api/v1"


class OpenRouterProvider(TextProvider):
    name = "openrouter"

    def __init__(
        self,
        api_key: str,
        *,
        base_url: str = DEFAULT_BASE_URL,
        price_in_minor_per_mtok: int | None = None,
        price_out_minor_per_mtok: int | None = None,
        timeout: float = 60.0,
        transport: httpx.AsyncBaseTransport | None = None,
    ):
        if not api_key:
            raise PermanentError("auth_error", "OPENROUTER_API_KEY is not configured")
        self._http = httpx.AsyncClient(
            base_url=base_url.rstrip("/"),
            headers={"Authorization": f"Bearer {api_key}", "X-Title": "AI Content OS"},
            timeout=httpx.Timeout(timeout),
            transport=transport,
        )
        self._price_in = price_in_minor_per_mtok
        self._price_out = price_out_minor_per_mtok
        self._store = SyncResultStore()

    @classmethod
    def from_env(cls) -> OpenRouterProvider:
        def opt_int(name: str) -> int | None:
            v = os.environ.get(name)
            return int(v) if v else None

        return cls(
            os.environ.get("OPENROUTER_API_KEY", ""),
            base_url=os.environ.get("OPENROUTER_BASE_URL", DEFAULT_BASE_URL),
            price_in_minor_per_mtok=opt_int("OPENROUTER_PRICE_IN_MINOR_PER_MTOK"),
            price_out_minor_per_mtok=opt_int("OPENROUTER_PRICE_OUT_MINOR_PER_MTOK"),
        )

    async def aclose(self) -> None:
        await self._http.aclose()

    def _body(self, req: TextRequest) -> dict:
        return {
            "model": req.model,
            "messages": req.messages,
            "temperature": req.temperature,
            "max_tokens": req.max_tokens,
            "response_format": {
                "type": "json_schema",
                "json_schema": {"name": req.schema_name, "strict": True, "schema": req.json_schema},
            },
        }

    async def submit(self, req: TextRequest) -> ProviderJob:
        try:
            r = await self._http.post("/chat/completions", json=self._body(req))
        except httpx.TimeoutException as e:
            raise TransientError("timeout", f"openrouter timeout: {e!r}") from e
        except httpx.TransportError as e:
            raise TransientError("network_error", f"openrouter transport error: {e!r}") from e
        _raise_for_status(r)
        try:
            data = r.json()
            usage = self._usage(data.get("usage") or {})
            choice = data["choices"][0]
            text = choice["message"]["content"] or ""
        except (ValueError, KeyError, IndexError, TypeError) as e:
            raise TransientError("malformed_response", "openrouter returned an unexpected body") from e
        if choice.get("finish_reason") == "length":
            raise PermanentError("output_truncated", "model hit max_tokens; raise the limit or shorten input")
        result = TextResult(text=text, provider=self.name, model=data.get("model", req.model),
                            external_id=str(data.get("id", "")), usage=usage)
        return self._store.put(result)

    def _usage(self, u: dict) -> TextUsage:
        """Counted as soon as there is an answer: a cut-off or unreadable one was paid for too."""
        usage = TextUsage(input_tokens=int(u.get("prompt_tokens", 0)), output_tokens=int(u.get("completion_tokens", 0)))
        if self._price_in is not None and self._price_out is not None:
            usage.cost_minor = -(-(usage.input_tokens * self._price_in + usage.output_tokens * self._price_out)
                                 // 1_000_000)
            usage.priced = True
        spend.add(Usage(provider=self.name, units=usage.input_tokens + usage.output_tokens,
                        cost_minor=usage.cost_minor, currency=usage.currency))
        return usage

    async def status(self, job: ProviderJob) -> ProviderJob:
        return job

    async def result(self, job: ProviderJob) -> TextResult:
        return self._store.pop(job)


def _retry_after(r: httpx.Response) -> float | None:
    v = r.headers.get("retry-after")
    try:
        return float(v) if v is not None else None
    except ValueError:
        return None


def _raise_for_status(r: httpx.Response) -> None:
    if r.status_code < 400:
        return
    detail = r.text[:300]
    if r.status_code in (401, 403):
        raise PermanentError("auth_error", f"openrouter {r.status_code}: {detail}")
    if r.status_code == 402:
        raise PermanentError("insufficient_credits", f"openrouter 402: {detail}")
    if r.status_code in (400, 404, 413, 422):
        raise PermanentError("invalid_request", f"openrouter {r.status_code}: {detail}")
    if r.status_code in (408, 409, 425, 429) or r.status_code >= 500:
        raise TransientError("rate_limited" if r.status_code == 429 else "upstream_error",
                             f"openrouter {r.status_code}: {detail}", _retry_after(r))
    raise PermanentError("http_error", f"openrouter {r.status_code}: {detail}")
