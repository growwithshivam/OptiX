import os

from .base import ProviderJob, TextProvider, TextRequest, TextResult, TextUsage
from .mock_text import MockTextProvider
from .openrouter import OpenRouterProvider


def text_provider_from_env() -> TextProvider:
    """Mock unless MOCK_PROVIDERS is explicitly 'false' and TEXT_PROVIDER=openrouter."""
    if os.environ.get("MOCK_PROVIDERS", "true").lower() != "false":
        return MockTextProvider()
    name = os.environ.get("TEXT_PROVIDER", "openrouter")
    if name == "openrouter":
        return OpenRouterProvider.from_env()
    raise RuntimeError(f"unsupported TEXT_PROVIDER '{name}'")


__all__ = ["MockTextProvider", "OpenRouterProvider", "ProviderJob", "TextProvider", "TextRequest",
           "TextResult", "TextUsage", "text_provider_from_env"]
