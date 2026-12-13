"""Speech providers.

LocalEspeakTTS: free, offline, deterministic (espeak-ng). Robotic but real
audio, used as the mock/default voice. Labelled synthetic.
ElevenLabsTTS: UNVERIFIED against the live API; exercised only with a fake
transport. Requires an authorized voice and commercial plan (spec §8).
"""

from __future__ import annotations

import asyncio
import os
import pathlib
from abc import ABC, abstractmethod
from dataclasses import dataclass, field

import httpx

from contentos_worker import PermanentError, TransientError, Usage, spend

from ..media import run


@dataclass
class Speech:
    path: pathlib.Path
    mime: str
    usage: Usage
    provenance: dict = field(default_factory=dict)


class SpeechProvider(ABC):
    name = "abstract"

    @abstractmethod
    async def synthesize(self, text: str, out_dir: pathlib.Path, stem: str, language: str) -> Speech: ...


class LocalEspeakTTS(SpeechProvider):
    name = "local-espeak"

    def __init__(self, words_per_minute: int = 165):
        self.wpm = words_per_minute

    async def synthesize(self, text: str, out_dir: pathlib.Path, stem: str, language: str) -> Speech:
        out = out_dir / f"{stem}.wav"
        voice = {"en": "en-us", "hi": "hi"}.get(language, "en-us")
        # Text goes via stdin so it can never be parsed as a CLI flag.
        await run(["espeak-ng", "-v", voice, "-s", str(self.wpm), "-w", str(out), "--stdin"],
                  stdin=text.encode("utf-8"), time_limit=60)
        return Speech(out, "audio/wav", Usage(provider=self.name, units=len(text), cost_minor=0),
                      {"provider": self.name, "voice": voice, "license": "self-generated", "synthetic": True})


class ElevenLabsTTS(SpeechProvider):
    name = "elevenlabs"

    def __init__(self, api_key: str, voice_id: str, *, model_id: str = "eleven_multilingual_v2",
                 base_url: str = "https://api.elevenlabs.io", price_minor_per_1k_chars: int | None = None,
                 transport: httpx.AsyncBaseTransport | None = None):
        if not api_key or not voice_id:
            raise PermanentError("auth_error", "ELEVENLABS_API_KEY and ELEVENLABS_VOICE_ID are required")
        self.voice_id, self.model_id, self.price = voice_id, model_id, price_minor_per_1k_chars
        self._http = httpx.AsyncClient(base_url=base_url, headers={"xi-api-key": api_key},
                                       timeout=httpx.Timeout(120.0), transport=transport)

    @classmethod
    def from_env(cls) -> ElevenLabsTTS:
        p = os.environ.get("ELEVENLABS_PRICE_MINOR_PER_1K_CHARS")
        return cls(os.environ.get("ELEVENLABS_API_KEY", ""), os.environ.get("ELEVENLABS_VOICE_ID", ""),
                   price_minor_per_1k_chars=int(p) if p else None)

    async def synthesize(self, text: str, out_dir: pathlib.Path, stem: str, language: str) -> Speech:
        try:
            r = await self._http.post(f"/v1/text-to-speech/{self.voice_id}",
                                      params={"output_format": "mp3_44100_128"},
                                      json={"text": text, "model_id": self.model_id})
        except httpx.TimeoutException as e:
            raise TransientError("timeout", "elevenlabs timeout") from e
        except httpx.TransportError as e:
            raise TransientError("network_error", repr(e)) from e
        if r.status_code in (401, 403):
            raise PermanentError("auth_error", f"elevenlabs {r.status_code}")
        if r.status_code in (400, 404, 422):
            raise PermanentError("invalid_request", f"elevenlabs {r.status_code}: {r.text[:200]}")
        if r.status_code == 429 or r.status_code >= 500:
            ra = r.headers.get("retry-after")
            raise TransientError("rate_limited" if r.status_code == 429 else "upstream_error",
                                 f"elevenlabs {r.status_code}", float(ra) if ra and ra.isdigit() else None)
        if r.status_code >= 400 or not r.headers.get("content-type", "").startswith("audio/"):
            raise PermanentError("bad_response", f"elevenlabs {r.status_code} {r.headers.get('content-type')}")
        cost = -(-len(text) * self.price // 1000) if self.price is not None else 0
        usage = Usage(provider=self.name, units=len(text), cost_minor=cost)
        spend.add(usage)
        out = out_dir / f"{stem}.mp3"
        await asyncio.to_thread(out.write_bytes, r.content)
        return Speech(out, "audio/mpeg", usage,
                      {"provider": self.name, "voice_id": self.voice_id, "model_id": self.model_id,
                       "request_id": r.headers.get("request-id", ""), "priced": self.price is not None})


def speech_provider_from_env() -> SpeechProvider:
    if os.environ.get("MOCK_PROVIDERS", "true").lower() != "false":
        return LocalEspeakTTS()
    if os.environ.get("SPEECH_PROVIDER", "elevenlabs") == "elevenlabs":
        return ElevenLabsTTS.from_env()
    return LocalEspeakTTS()
