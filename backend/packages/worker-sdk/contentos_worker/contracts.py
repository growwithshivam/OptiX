"""Pydantic mirrors of backend/packages/contracts/schemas/*.json (schema_version 1)."""

from __future__ import annotations

from datetime import datetime
from typing import Any, Literal
from uuid import UUID

from pydantic import BaseModel, ConfigDict, Field

SCHEMA_VERSION = 1
Stage = Literal["research", "script", "storyboard", "assets", "render", "qc"]
Capability = Literal["ai", "media"]


class Simulate(BaseModel):
    model_config = ConfigDict(extra="forbid")
    fail_stage: Stage
    fail_times: int = Field(default=1, ge=0, le=10)
    permanent: bool = False


class Brand(BaseModel):
    """Brand profile snapshot taken when the job was created."""

    model_config = ConfigDict(extra="forbid")
    name: str
    language: str
    audience: str = ""
    voice: str = ""
    style: str = ""
    policy: dict[str, Any] = {}


class ReferenceInput(BaseModel):
    """Swipe-file reference snapshot (slice R1). transcript/caption are untrusted."""

    model_config = ConfigDict(extra="forbid")
    id: UUID
    title: str
    source_url: str | None = None
    transcript: str
    caption: str | None = None


class StyleInput(BaseModel):
    """Style-kit version snapshotted into the job (slice R3). Part of the artifact hash."""

    model_config = ConfigDict(extra="forbid")
    kit_id: str
    name: str
    version: int
    theme: Literal["clean", "midnight", "paper", "neon", "chalkboard"]
    pace: int = Field(ge=0, le=100)
    text_density: Literal["minimal", "moderate", "max"]
    elements: list[Literal["motion_graphics", "charts", "big_type", "screens"]] = []


class JobInput(BaseModel):
    """Job parameters carried in every task input, plus upstream stage outputs."""

    model_config = ConfigDict(extra="forbid")
    brand: Brand
    topic: str
    format: str
    language: str
    target_seconds: int
    platforms: list[str] = []
    simulate: Simulate | None = None
    reference: ReferenceInput | None = None
    style: StyleInput | None = None
    draft: str | None = None  # the script the creator wrote on the idea; the script stage follows it
    upstream: dict[str, dict[str, Any]] = {}


class AgentRef(BaseModel):
    """The agent version Rust pinned to this task (ADR 0002). Never carries secrets."""

    model_config = ConfigDict(extra="forbid")
    version_id: UUID
    agent_id: UUID
    slug: str
    version: int = Field(ge=1)
    allowed_tools: list[str]
    prompt_versions: dict[str, int] = {}
    timeout_seconds: int = Field(ge=1)


class TaskEnvelope(BaseModel):
    model_config = ConfigDict(extra="forbid")
    schema_version: Literal[1]
    task_id: UUID
    job_id: UUID
    workspace_id: UUID
    stage: Stage
    capability: Capability
    attempt: int = Field(ge=1)
    lease_token: UUID
    lease_until: datetime
    input: JobInput
    idempotency_key: str
    agent: AgentRef | None = None  # None: task enqueued before the agent registry (legacy)


class Usage(BaseModel):
    model_config = ConfigDict(extra="forbid")
    provider: str
    units: float = 0.0
    cost_minor: int = Field(default=0, ge=0)
    currency: str = "INR"


class StageResult(BaseModel):
    output: dict[str, Any]
    usage: Usage | list[Usage] | None = None


class TaskFailure(BaseModel):
    model_config = ConfigDict(extra="forbid")
    code: str
    message: str
    retryable: bool
    retry_after_seconds: float | None = None
    usage: list[Usage] = []  # spent before it failed
