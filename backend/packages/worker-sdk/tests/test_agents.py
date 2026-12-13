"""M04: the pinned agent in the task envelope constrains what a worker does."""

import asyncio

from test_runner import FakeCore, envelope, kinds, make_worker

from contentos_worker import StageResult, TaskEnvelope, Usage
from contentos_worker.runner import STAGE_TOOLS, prompt_version


def agent(tools, prompt_versions=None, timeout_seconds=120, slug="research-agent"):
    return {"version_id": "00000000-0000-4000-8000-0000000000a1", "agent_id": "00000000-0000-4000-8000-0000000000a2",
            "slug": slug, "version": 3, "allowed_tools": tools, "prompt_versions": prompt_versions or {},
            "timeout_seconds": timeout_seconds}


def with_agent(env, a):
    env["agent"] = a
    return env


async def ok(_env):
    return StageResult(output={"ok": True}, usage=Usage(provider="mock"))


def test_envelope_accepts_an_optional_agent_and_rejects_unknown_agent_fields():
    TaskEnvelope.model_validate(envelope())  # legacy tasks carry no agent
    env = TaskEnvelope.model_validate(with_agent(envelope(), agent(["llm.text"])))
    assert env.agent.slug == "research-agent" and env.agent.version == 3
    bad = agent(["llm.text"]) | {"api_key": "nope"}
    try:
        TaskEnvelope.model_validate(with_agent(envelope(), bad))
    except Exception:
        pass
    else:
        raise AssertionError("an agent block with extra fields (e.g. a secret) must be rejected")


async def test_a_stage_whose_required_tool_is_not_allowed_fails_permanently_without_running():
    ran = []

    async def handler(env):
        ran.append(env.stage)
        return await ok(env)

    fake = FakeCore([with_agent(envelope("assets"), agent(["tts.speech"], slug="voice-visual-agent"))])
    w = make_worker(fake, {"assets": handler})
    assert await w.run_once()
    assert ran == []
    fail = next(b for k, b in fake.calls if k == "fail")
    assert fail["error"]["code"] == "tool_not_permitted"
    assert fail["error"]["retryable"] is False
    assert "image.render" in fail["error"]["message"]


async def test_allowed_tools_let_the_stage_run():
    fake = FakeCore([with_agent(envelope("research"), agent(STAGE_TOOLS["research"]))])
    w = make_worker(fake, {"research": ok})
    assert await w.run_once()
    assert "complete" in kinds(fake)


async def test_the_agent_timeout_bounds_the_handler():
    async def slow(_env):
        await asyncio.sleep(5)
        return await ok(_env)

    env = with_agent(envelope("research"), agent(STAGE_TOOLS["research"], timeout_seconds=1))
    fake = FakeCore([env])
    w = make_worker(fake, {"research": slow})
    await asyncio.wait_for(w.run_once(), timeout=4)
    fail = next(b for k, b in fake.calls if k == "fail")
    assert fail["error"]["code"] == "timeout" and fail["error"]["retryable"] is True


def test_pinned_prompt_version_overrides_the_worker_default():
    pinned = TaskEnvelope.model_validate(with_agent(envelope("script"), agent(["llm.text"], {"script": 7})))
    assert prompt_version(pinned, "script", default=2) == 7
    assert prompt_version(pinned, "storyboard", default=1) == 1
    legacy = TaskEnvelope.model_validate(envelope("script"))
    assert prompt_version(legacy, "script", default=2) == 2
