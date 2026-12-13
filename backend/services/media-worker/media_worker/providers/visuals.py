"""Visual adapters, routed by scene visual_type.

- text_card / diagram -> ProgrammaticVisuals (Pillow, self-generated, licence-safe)
- generated_image / stock_footage / screen_recording -> image provider:
    mock: SyntheticPlaceholder (clearly watermarked, not for publication)
    real: HuggingFaceImage (UNVERIFIED; fake-transport tests only).
  Licensed stock footage and approved screen recordings are not wired yet.
"""

from __future__ import annotations

import asyncio
import hashlib
import os
import pathlib
import textwrap
from dataclasses import dataclass, field

import httpx
from PIL import Image, ImageDraw, ImageFont

from contentos_worker import PermanentError, TransientError, Usage

W, H = 1080, 1920
SAFE_TOP, SAFE_BOTTOM, SAFE_X = 260, 420, 90  # keep clear of platform UI overlays
FONT_PATHS = ["/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
              "C:/Windows/Fonts/arialbd.ttf"]  # last entry: native Windows dev runs
PALETTE = [((15, 23, 42), (129, 140, 248)), ((17, 24, 39), (52, 211, 153)), ((30, 27, 75), (251, 191, 36))]
# Style-kit themes (slice R3): (background, accent) per scene, cycled. Text stays light-on-dark or dark-on-light.
THEMES = {
    "clean": [((24, 32, 28), (14, 110, 92)), ((30, 38, 34), (90, 170, 150))],
    "midnight": PALETTE,
    "paper": [((242, 238, 228), (160, 60, 40)), ((236, 230, 216), (40, 90, 140))],
    "neon": [((10, 6, 24), (255, 64, 160)), ((6, 10, 26), (0, 230, 255))],
    "chalkboard": [((28, 48, 40), (240, 236, 200)), ((32, 52, 44), (250, 200, 120))],
}
LIGHT_THEMES = {"paper"}


def palette(theme: str | None) -> list:
    return THEMES.get(theme or "", PALETTE)


@dataclass
class Visual:
    path: pathlib.Path
    mime: str
    width: int
    height: int
    usage: Usage
    provenance: dict = field(default_factory=dict)


def _font(size: int) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    for p in FONT_PATHS:
        if os.path.exists(p):
            return ImageFont.truetype(p, size)
    return ImageFont.load_default(size=size)


def fit_text(draw: ImageDraw.ImageDraw, text: str, max_w: int, max_h: int) -> tuple[ImageFont.ImageFont, str]:
    """Largest font size whose wrapped text fits the safe box."""
    for size in range(96, 27, -4):
        font = _font(size)
        avg = max(draw.textlength("abcdefghij", font=font) / 10, 1)
        wrapped = textwrap.fill(text, width=max(int(max_w / avg), 8))
        left, top, right, bottom = draw.multiline_textbbox((0, 0), wrapped, font=font, spacing=size // 3)
        if right - left <= max_w and bottom - top <= max_h:
            return font, wrapped
    font = _font(28)
    return font, textwrap.shorten(text, width=200)


class ProgrammaticVisuals:
    name = "programmatic-visuals"

    def render(self, scene: dict, out: pathlib.Path, index: int, theme: str | None = None) -> Visual:
        pal = palette(theme)
        bg, accent = pal[index % len(pal)]
        ink = (23, 32, 28) if theme in LIGHT_THEMES else (248, 250, 252)
        img = Image.new("RGB", (W, H), bg)
        d = ImageDraw.Draw(img)
        if scene["visual_type"] == "diagram":
            # Simple three-step flow: trigger -> logic -> action.
            labels = ["Trigger", "Logic", "Action"]
            box_w, box_h, y = 760, 150, SAFE_TOP + 40
            for i, label in enumerate(labels):
                x0 = (W - box_w) // 2
                d.rounded_rectangle([x0, y, x0 + box_w, y + box_h], radius=28, outline=accent, width=8)
                f = _font(64)
                tw = d.textlength(label, font=f)
                d.text(((W - tw) / 2, y + 38), label, font=f, fill=(241, 245, 249))
                if i < len(labels) - 1:
                    d.line([W // 2, y + box_h, W // 2, y + box_h + 70], fill=accent, width=8)
                y += box_h + 70
            text_top = y + 40
        else:
            d.rectangle([SAFE_X, SAFE_TOP, SAFE_X + 140, SAFE_TOP + 14], fill=accent)
            text_top = SAFE_TOP + 80
        text = scene.get("on_screen_text") or scene["narration"]
        max_w, max_h = W - 2 * SAFE_X, H - SAFE_BOTTOM - text_top
        font, wrapped = fit_text(d, text, max_w, max_h)
        d.multiline_text((SAFE_X, text_top), wrapped, font=font, fill=ink, spacing=font.size // 3)
        img.save(out, "PNG", optimize=True)
        return Visual(out, "image/png", W, H, Usage(provider=self.name, units=1),
                      {"provider": self.name, "license": "self-generated", "template": scene["visual_type"]})


class SyntheticPlaceholder:
    """Mock generated image: deterministic gradient + SYNTHETIC watermark."""

    name = "mock-image"

    def render(self, scene: dict, out: pathlib.Path, index: int) -> Visual:
        seed = int(hashlib.sha256(scene["visual_prompt"].encode()).hexdigest()[:6], 16)
        c1 = ((seed >> 16) & 0x7F, (seed >> 8) & 0x7F, seed & 0x7F)
        img = Image.new("RGB", (W, H), c1)
        d = ImageDraw.Draw(img)
        for y in range(0, H, 8):
            shade = int(60 * y / H)
            d.rectangle([0, y, W, y + 8], fill=(c1[0] + shade, c1[1] + shade, c1[2] + shade))
        f = _font(72)
        d.text((SAFE_X, SAFE_TOP), "SYNTHETIC", font=f, fill=(255, 255, 255))
        d.text((SAFE_X, SAFE_TOP + 90), "placeholder - not for publication", font=_font(36), fill=(255, 255, 255))
        font, wrapped = fit_text(d, scene.get("on_screen_text") or "", W - 2 * SAFE_X, 600)
        d.multiline_text((SAFE_X, H // 2), wrapped, font=font, fill=(255, 255, 255))
        img.save(out, "PNG", optimize=True)
        return Visual(out, "image/png", W, H, Usage(provider=self.name, units=1),
                      {"provider": self.name, "license": "mock-not-for-publication", "synthetic": True,
                       "prompt": scene["visual_prompt"]})


class HuggingFaceImage:
    """Text-to-image via Hugging Face inference. UNVERIFIED (endpoint, model
    licence and pricing must be validated before use)."""

    name = "huggingface"

    def __init__(self, token: str, model: str, *, base_url: str = "https://router.huggingface.co/hf-inference",
                 transport: httpx.AsyncBaseTransport | None = None):
        if not token or not model:
            raise PermanentError("auth_error", "HF_TOKEN and HF_IMAGE_MODEL are required")
        self.model = model
        self._http = httpx.AsyncClient(base_url=base_url, headers={"Authorization": f"Bearer {token}"},
                                       timeout=httpx.Timeout(120.0), transport=transport)

    async def generate(self, scene: dict, out: pathlib.Path) -> Visual:
        try:
            r = await self._http.post(f"/models/{self.model}", json={"inputs": scene["visual_prompt"]})
        except httpx.TimeoutException as e:
            raise TransientError("timeout", "huggingface timeout") from e
        if r.status_code in (401, 403):
            raise PermanentError("auth_error", f"huggingface {r.status_code}")
        if r.status_code == 429 or r.status_code >= 500:
            raise TransientError("upstream_error", f"huggingface {r.status_code}")
        if r.status_code >= 400 or not r.headers.get("content-type", "").startswith("image/"):
            raise PermanentError("bad_response", f"huggingface {r.status_code} {r.headers.get('content-type')}")
        w, h = await asyncio.to_thread(_save_and_measure, out, r.content)
        return Visual(out, r.headers["content-type"], w, h, Usage(provider=self.name, units=1),
                      {"provider": self.name, "model": self.model, "license": "verify-model-licence"})


def _save_and_measure(out: pathlib.Path, data: bytes) -> tuple[int, int]:
    out.write_bytes(data)
    with Image.open(out) as im:
        return im.size


PROGRAMMATIC = {"text_card", "diagram"}
GENERATED = {"generated_image", "stock_footage", "screen_recording"}


async def render_visual(scene: dict, out: pathlib.Path, index: int, image_provider=None,
                        theme: str | None = None) -> Visual:
    vt = scene.get("visual_type")
    if vt in PROGRAMMATIC:
        # Pillow is CPU-bound: keep the event loop free so heartbeats keep flowing.
        return await asyncio.to_thread(ProgrammaticVisuals().render, scene, out, index, theme)
    if vt in GENERATED:
        if image_provider is None:
            return await asyncio.to_thread(SyntheticPlaceholder().render, scene, out, index)
        return await image_provider.generate(scene, out)
    raise PermanentError("unsupported_visual", f"unknown visual_type {vt!r}")
