import os

from contentos_worker import skills
from contentos_worker.app import build_app

from . import discovery, payments, radar
from .handlers import HANDLERS, provider, run_skill


async def _discovery(client, stop):
    await discovery.loop(client, provider, stop, float(os.environ.get("DISCOVERY_INTERVAL_SECONDS", "60")))


async def _skills(client, stop):
    await skills.loop(client, stop, "ai", run_skill, f"ai-worker-skills-{os.getpid()}")


async def _radar(client, stop):
    await radar.loop(client, provider, stop)


async def _payments(client, stop):
    await payments.loop(client, stop)


app = build_app("ai-worker", HANDLERS, background=[_discovery, _skills, _radar, _payments])
