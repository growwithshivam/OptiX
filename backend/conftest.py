"""Repo-wide pytest guard: no test may reach a live provider.

`.env` can hold real keys (vidIQ, OpenRouter, ElevenLabs, Hugging Face) and the
check script loads it, so a test that builds a client from the environment would
call the real service and could spend credits. Every test starts with those keys
removed; a test that needs one sets a fake with monkeypatch.
"""

import pytest

PROVIDER_KEYS = ("VIDIQ_API_KEY", "OPENROUTER_API_KEY", "ELEVENLABS_API_KEY", "HF_TOKEN", "HUGGINGFACE_API_KEY",
                 "YOUTUBE_API_KEY", "ANTHROPIC_API_KEY", "OPENAI_API_KEY", "GEMINI_API_KEY")


@pytest.fixture(autouse=True)
def _no_live_provider_keys(monkeypatch):
    for key in PROVIDER_KEYS:
        monkeypatch.delenv(key, raising=False)
