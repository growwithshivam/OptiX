"""Slice R3: style-kit themes in programmatic visuals."""

import pytest
from PIL import Image

from media_worker.providers.visuals import PALETTE, THEMES, render_visual

SCENE = {"scene_id": "s1", "narration": "x", "visual_type": "text_card", "visual_prompt": "card",
         "on_screen_text": "Hook", "estimated_seconds": 2}


def bg(path):
    with Image.open(path) as im:
        return im.getpixel((5, 5))


@pytest.mark.parametrize("theme", sorted(THEMES))
async def test_theme_sets_background(tmp_path, theme):
    await render_visual(SCENE, tmp_path / "v.png", 0, theme=theme)
    assert bg(tmp_path / "v.png") == THEMES[theme][0][0]


async def test_unknown_theme_falls_back(tmp_path):
    await render_visual(SCENE, tmp_path / "v.png", 0, theme="vaporwave-x")
    assert bg(tmp_path / "v.png") == PALETTE[0][0]


def test_theme_set_is_closed():
    assert set(THEMES) == {"clean", "midnight", "paper", "neon", "chalkboard"}
