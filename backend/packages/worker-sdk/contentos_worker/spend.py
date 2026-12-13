"""What the work in progress has spent so far, so that a failure can report it too.

Paid adapters call `add` as soon as the provider has answered. The runners call `start` before a piece of work
and read `total` when it fails; a success reports its own usage.
"""

from __future__ import annotations

from contextvars import ContextVar

from .contracts import Usage

# A list shared with child tasks: they get a copy of the context, but the same list.
_spent: ContextVar[list[Usage] | None] = ContextVar("spent", default=None)


def start() -> None:
    _spent.set([])


def add(usage: Usage) -> None:
    items = _spent.get()
    if items is not None and usage.cost_minor > 0:
        items.append(usage)


def total() -> list[Usage]:
    """One row per provider."""
    out: dict[str, Usage] = {}
    for u in _spent.get() or []:
        row = out.setdefault(u.provider, Usage(provider=u.provider, currency=u.currency))
        row.units += u.units
        row.cost_minor += u.cost_minor
    return list(out.values())


def one() -> tuple[int, str]:
    """Cost and provider names for runs that keep a single total."""
    rows = total()
    return sum(u.cost_minor for u in rows), "+".join(u.provider for u in rows)
