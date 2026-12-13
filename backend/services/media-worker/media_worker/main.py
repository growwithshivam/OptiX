import os

from contentos_worker import skills
from contentos_worker.app import build_app

from .editor import run_editor
from .handlers import HANDLERS
from .studio import run_studio


async def _media(client, stop, n: int):
    """Tony's runs of the Creator Editor (ADR 0012) and the studio's uploads, captions and exports (ADR 0019)."""

    async def handle(env):
        return await (run_studio(env, client) if env.skill == "studio" else run_editor(env))

    await skills.loop(client, stop, "media", handle, f"media-worker-skills-{os.getpid()}-{n}")


# Two loops, so an export does not wait behind a long transcription. core-api limits what may overlap.
app = build_app("media-worker", HANDLERS,
                background=[lambda c, s: _media(c, s, 1), lambda c, s: _media(c, s, 2)])
