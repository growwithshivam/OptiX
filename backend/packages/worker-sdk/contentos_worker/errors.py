class TransientError(Exception):
    """Retryable failure (timeouts, 429, 5xx)."""

    def __init__(self, code: str, message: str, retry_after_seconds: float | None = None):
        super().__init__(message)
        self.code = code
        self.retry_after_seconds = retry_after_seconds


class PermanentError(Exception):
    """Non-retryable failure (validation, auth, policy). Never retried."""

    def __init__(self, code: str, message: str):
        super().__init__(message)
        self.code = code


class LeaseLost(Exception):
    """Core API rejected our lease token (expired, reclaimed or job cancelled)."""
