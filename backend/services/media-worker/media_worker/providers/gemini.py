"""Gemini speech for Creator Studios (ADR 0029).

UNVERIFIED against the live API: built from Google's documentation and exercised only with a fake
transport. Only the typed script, the voice and the style are sent, never a file.
"""

from __future__ import annotations

import asyncio
import base64
import binascii
import os
import pathlib

import httpx

from contentos_worker import PermanentError, TransientError

MODEL = "gemini-3.8-flash-tts"
MAYBE_BILLED = "maybe_billed"  # core-api counts the cost of a run that fails with this


class GeminiTTS:
    def __init__(self, api_key: str, *, transport: httpx.AsyncBaseTransport | None = None):
        if not api_key:
            raise PermanentError("auth_error", "GEMINI_API_KEY is not set on this server")
        self._key, self._transport = api_key, transport

    @classmethod
    def from_env(cls) -> GeminiTTS:
        return cls(os.environ.get("GEMINI_API_KEY", "").strip())

    async def synthesize(self, text: str, voice: str, style: str, out: pathlib.Path) -> None:
        """Write the spoken text to `out` as WAV. Any error but `maybe_billed` means Google charged nothing."""
        part: dict = {"type": "text", "text": text}
        if style:
            part["annotations"] = [{"type": "speech_metadata", "style": style}]
        body = {"model": MODEL, "input": [{"type": "user_input", "content": [part]}],
                "response_format": {"type": "audio"}, "generation_config": {"speech_config": [{"voice": voice}]},
                "store": False}  # Google must not keep the script
        async with httpx.AsyncClient(base_url="https://generativelanguage.googleapis.com",
                                     headers={"x-goog-api-key": self._key}, transport=self._transport,
                                     timeout=httpx.Timeout(900.0, connect=15.0)) as http:
            try:
                r = await http.post("/v1beta/interactions", json=body)
            except (httpx.ConnectError, httpx.ConnectTimeout) as e:
                raise TransientError("network_error", "could not reach Google") from e  # nothing was sent
            except httpx.TransportError as e:
                raise PermanentError(MAYBE_BILLED, "Google did not answer; it may have charged for this") from e
        if r.status_code in (401, 403):
            raise PermanentError("auth_error", "Google refused this server's key")
        if r.status_code == 429 or r.status_code >= 500:
            raise TransientError("rate_limited" if r.status_code == 429 else "upstream_error",
                                 f"Google answered {r.status_code}; try again in a few minutes")
        if r.status_code != 200:
            raise PermanentError("invalid_request", f"Google refused this script ({r.status_code})")
        try:
            sound = [c["data"] for s in r.json()["steps"] if s["type"] == "model_output"
                     for c in s["content"] if c["type"] == "audio"]
            wav = base64.b64decode(sound[-1], validate=True)
        except (ValueError, KeyError, TypeError, IndexError, binascii.Error) as e:
            raise PermanentError(MAYBE_BILLED, "Google sent no voice back for this script") from e
        if not wav.startswith(b"RIFF"):
            raise PermanentError(MAYBE_BILLED, "Google sent a sound format this server does not know")
        await asyncio.to_thread(out.write_bytes, wav)
