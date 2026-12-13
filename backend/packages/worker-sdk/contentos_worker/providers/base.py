"""Provider adapter interface: submit / status / result / cancel.

Synchronous providers complete inside submit() and return a finished job.
Errors are normalized to TransientError (retry) or PermanentError (never retry).
"""

from __future__ import annotations

from abc import ABC, abstractmethod
from typing import Any, Literal

from pydantic import BaseModel, Field


class TextRequest(BaseModel):
    prompt_ref: dict[str, Any]
    model: str
    messages: list[dict[str, str]]
    schema_name: str
    json_schema: dict[str, Any]
    temperature: float = 0.0
    max_tokens: int = 2000
    # Structured context for deterministic mocks only; never sent to real providers.
    mock_context: dict[str, Any] = Field(default_factory=dict, exclude=True)


class TextUsage(BaseModel):
    input_tokens: int = 0
    output_tokens: int = 0
    cost_minor: int = 0
    currency: str = "INR"
    priced: bool = False


class TextResult(BaseModel):
    text: str
    provider: str
    model: str
    external_id: str
    usage: TextUsage
    mock: bool = False


class ProviderJob(BaseModel):
    external_id: str
    status: Literal["running", "succeeded", "failed", "cancelled"]


class TextProvider(ABC):
    name: str = "abstract"
    is_mock: bool = False

    @abstractmethod
    async def submit(self, req: TextRequest) -> ProviderJob: ...

    @abstractmethod
    async def status(self, job: ProviderJob) -> ProviderJob: ...

    @abstractmethod
    async def result(self, job: ProviderJob) -> TextResult: ...

    async def cancel(self, job: ProviderJob) -> bool:
        """Best effort. Cancelled calls may still be billed."""
        return False

    async def generate(self, req: TextRequest) -> TextResult:
        job = await self.submit(req)
        # Sync providers complete in submit(); async ones would poll status() here.
        return await self.result(job)


class SyncResultStore:
    """Holds results of synchronous calls between submit() and result()."""

    def __init__(self) -> None:
        self._results: dict[str, TextResult] = {}

    def put(self, r: TextResult) -> ProviderJob:
        self._results[r.external_id] = r
        return ProviderJob(external_id=r.external_id, status="succeeded")

    def pop(self, job: ProviderJob) -> TextResult:
        return self._results.pop(job.external_id)
