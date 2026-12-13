"""Shared worker runtime for AI Content OS.

Workers own execution only: they claim tasks, run a stage handler, and report
results through the core API's internal endpoints. They never write job state.
"""

from .contracts import StageResult, TaskEnvelope, TaskFailure, Usage
from .errors import LeaseLost, PermanentError, TransientError

__all__ = [
    "LeaseLost",
    "PermanentError",
    "StageResult",
    "TaskEnvelope",
    "TaskFailure",
    "TransientError",
    "Usage",
]
