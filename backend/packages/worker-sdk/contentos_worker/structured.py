"""Structured LLM generation: render prompt -> call provider -> parse JSON ->
validate schema + content checks -> at most ONE repair attempt."""

from __future__ import annotations

import json
from collections.abc import Callable
from dataclasses import dataclass, field
from typing import Any

from pydantic import BaseModel, ValidationError

from .errors import PermanentError
from .prompts import Prompt
from .providers.base import TextProvider, TextRequest, TextResult, TextUsage
from .schemas import ContentIssues

MAX_REPAIRS = 1


@dataclass
class Generation:
    value: Any
    attempts: int
    usage: TextUsage
    provenance: dict[str, Any] = field(default_factory=dict)
    warnings: list[str] = field(default_factory=list)


def _parse(text: str) -> Any:
    t = text.strip()
    if t.startswith("```"):
        t = t.split("\n", 1)[1] if "\n" in t else ""
        t = t.rsplit("```", 1)[0]
    return json.loads(t)


def _errors(e: Exception) -> list[str]:
    if isinstance(e, ValidationError):
        return [f"{'.'.join(map(str, err['loc']))}: {err['msg']}" for err in e.errors()][:20]
    if isinstance(e, ContentIssues):
        return e.issues[:20]
    return [f"invalid JSON: {e}"]


async def generate_structured[T: BaseModel](
    provider: TextProvider,
    prompt: Prompt,
    variables: dict[str, str],
    model_cls: type[T],
    *,
    check: Callable[[T], list[str] | None] | None = None,
    mock_context: dict[str, Any] | None = None,
    model: str | None = None,
) -> Generation:
    messages = prompt.render(**variables)
    total = TextUsage()
    last: TextResult | None = None
    errors: list[str] = []
    for attempt in range(1, MAX_REPAIRS + 2):
        req = TextRequest(prompt_ref=prompt.ref, model=model or prompt.model, messages=messages,
                          schema_name=model_cls.__name__, json_schema=model_cls.model_json_schema(),
                          temperature=prompt.temperature, mock_context=mock_context or {})
        last = await provider.generate(req)
        for k in ("input_tokens", "output_tokens", "cost_minor"):
            setattr(total, k, getattr(total, k) + getattr(last.usage, k))
        total.priced = total.priced or last.usage.priced
        try:
            value = model_cls.model_validate(_parse(last.text))
            warnings = (check(value) if check else None) or []
            prov = {**prompt.ref, "provider": last.provider, "model": last.model, "external_ids": [last.external_id],
                    "attempts": attempt, "mock": last.mock}
            return Generation(value=value, attempts=attempt, usage=total, provenance=prov, warnings=warnings)
        except (json.JSONDecodeError, ValidationError, ContentIssues) as e:
            errors = _errors(e)
            messages = [*messages, {"role": "assistant", "content": last.text[:8000]},
                        {"role": "user", "content": "Your previous output was invalid:\n- " + "\n- ".join(errors)
                         + "\nReturn only the corrected JSON object matching the schema."}]
    raise PermanentError("invalid_llm_output",
                         f"{prompt.id} v{prompt.version}: output invalid after {MAX_REPAIRS} repair: {errors}")
