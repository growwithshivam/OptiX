"""Slice E1 (ADR 0012): skill agents on the worker side."""

import json
import pathlib
import re
from datetime import UTC, datetime, timedelta
from uuid import uuid4

import pytest

from contentos_worker import PermanentError, TransientError
from contentos_worker.errors import LeaseLost
from contentos_worker.prompts import load_prompt, prompts_dir
from contentos_worker.providers import MockTextProvider
from contentos_worker.providers.base import TextResult, TextUsage
from contentos_worker.skills import SkillEnvelope, humanize, run_once, run_text_skill

SKILLS = ["ig-reel", "ig-caption", "ig-carousel", "ig-story", "ig-comment", "ig-reply", "ig-dm", "ig-profile",
          "ig-audit", "ig-plan", "ig-viral", "ig-repurpose", "ig-human",
          "yt-analyze", "yt-audit", "yt-calendar", "yt-competitor", "yt-hook", "yt-ideate", "yt-metadata",
          "yt-monetize", "yt-repurpose", "yt-script", "yt-seo", "yt-shorts", "yt-strategy", "yt-thumbnail",
          "khusha", "editor-guard", "campaign-brief"]


def envelope(skill="ig-caption", tools=("llm.text",), **inp):
    return {
        "run_id": str(uuid4()), "workspace_id": str(uuid4()), "skill": skill, "capability": "ai",
        "input": {"request": "Caption for a reel about proposal templates",
                  "brand": {"name": "Test brand", "audience": "freelancers", "voice": "direct",
                            "style": "talking head"},
                  **inp},
        "attempt": 1, "lease_token": str(uuid4()),
        "lease_until": (datetime.now(UTC) + timedelta(seconds=60)).isoformat(),
        "agent": {"slug": skill, "version": 1, "allowed_tools": list(tools), "prompt_versions": {},
                  "timeout_seconds": 30},
    }


class FixedProvider(MockTextProvider):
    """Returns a fixed JSON payload, so the post-processing can be checked."""

    def __init__(self, payload: dict):
        super().__init__()
        self.payload = payload

    async def submit(self, req):
        self.calls.append(req)
        return self._store.put(TextResult(text=json.dumps(self.payload), provider="mock", model="m",
                                          external_id="x", usage=TextUsage(cost_minor=7), mock=True))


@pytest.mark.parametrize("skill", SKILLS)
def test_every_skill_has_a_prompt_that_renders(skill):
    p = load_prompt(f"skill-{skill}", 1)
    assert p.schema == "SkillOutput@1"
    system, user = p.render(brand="B", memory="none", source="none", request="Do the thing")
    assert "You never post, send or publish anything" in system["content"]
    assert "Do the thing" in user["content"]
    assert len(system["content"]) > 2000  # the playbook came through


def test_the_second_caption_prompt_adds_the_rules_on_paid_work_and_claims():
    p = load_prompt("skill-ig-caption", 2)
    system, _ = p.render(brand="B", memory="none", source="none", request="Do the thing")
    assert "Paid partnership" in system["content"] and "clinically proven" in system["content"]


def test_the_catalog_and_the_prompt_folders_match():
    on_disk = sorted(d.name.removeprefix("skill-") for d in prompts_dir().iterdir() if d.name.startswith("skill-"))
    assert on_disk == sorted(SKILLS)
    # Rust's catalog is the source of truth: every text skill it lists has a prompt.
    rust = pathlib.Path(__file__).resolve().parents[3] / "services/core-api/src/skills.rs"
    listed = re.findall(r'ai\(\s*"([a-z-]+)"', rust.read_text(encoding="utf-8"))
    assert sorted(listed) == sorted(SKILLS)


def test_youtube_prompts_carry_the_reference_guides_they_name():
    assert "=== Reference: retention-scripting-guide.md ===" in load_prompt("skill-yt-script", 1).system


async def test_a_skill_run_returns_labelled_mock_output_with_provenance():
    env = SkillEnvelope.model_validate(envelope(source="Hook: stop writing proposals from scratch. Then more."))
    provider = MockTextProvider()
    out, cost, name = await run_text_skill(env, provider)
    assert out["mock"] is True and out["title"].startswith("[MOCK] ig-caption")
    assert out["provenance"]["prompt_id"] == "skill-ig-caption"
    assert out["provenance"]["prompt_version"] == 1
    assert (cost, name) == (0, "mock")
    sent = provider.calls[0].messages[1]["content"]
    assert '<evidence source_id="source">' in sent  # pasted text is fenced as data
    assert "Test brand" in sent and "direct" in sent


async def test_text_meant_for_publishing_goes_through_the_humanizer():
    draft = "Let’s delve into proposals — it’s a game​ changer."
    provider = FixedProvider({"title": "T", "summary": "S", "sections": [{"heading": "Why", "body": draft}],
                              "deliverables": [{"label": "Caption", "text": draft}], "next_steps": []})
    out, cost, _ = await run_text_skill(SkillEnvelope.model_validate(envelope()), provider)
    text = out["deliverables"][0]["text"]
    assert "—" not in text and "​" not in text and "’" not in text
    assert "delve" not in text.lower()
    assert out["sections"][0]["body"] == draft  # analysis is left as written
    assert out["humanizer"]["typographic"] > 0 and out["humanizer"]["invisible"] > 0
    assert cost == 7


def test_humanizer_keeps_links_and_meaning():
    text, report = humanize("Read it at https://example.com/a—b today.")
    assert "https://example.com/a—b" in text
    assert report["typographic"] == 0


async def test_an_agent_without_the_llm_tool_cannot_run_a_text_skill():
    env = SkillEnvelope.model_validate(envelope(tools=()))
    with pytest.raises(PermanentError, match="llm.text"):
        await run_text_skill(env, MockTextProvider())


class FakeClient:
    def __init__(self, raw):
        self.raw, self.completed, self.failed = raw, [], []

    async def claim_skill(self, worker_id, capabilities):
        raw, self.raw = self.raw, None
        return raw

    async def complete_skill(self, run_id, token, output, cost, provider):
        self.completed.append((run_id, token, output, cost, provider))

    async def fail_skill(self, run_id, token, code, message, retryable, cost_minor, provider):
        self.failed.append((code, retryable))


async def test_run_once_reports_success_and_each_kind_of_failure():
    async def ok(env):
        return {"title": "x"}, 3, "mock"

    raw = envelope()
    c = FakeClient(raw)
    assert await run_once(c, "ai", ok, "w") is True
    assert c.completed == [(raw["run_id"], raw["lease_token"], {"title": "x"}, 3, "mock")]
    assert await run_once(c, "ai", ok, "w") is False  # nothing left to claim

    async def boom(exc):
        async def handler(env):
            raise exc
        c = FakeClient(envelope())
        await run_once(c, "ai", handler, "w")
        return c.failed

    assert await boom(TransientError("rate_limited", "429")) == [("rate_limited", True)]
    assert await boom(PermanentError("invalid_llm_output", "bad")) == [("invalid_llm_output", False)]
    assert await boom(RuntimeError("x")) == [("internal_error", True)]
    assert await boom(LeaseLost("gone")) == []  # someone else owns the run now: report nothing

    bad = envelope()
    bad["input"]["unknown_field"] = 1
    c = FakeClient(bad)
    await run_once(c, "ai", ok, "w")
    assert c.failed == [("invalid_input", False)]


async def test_the_creators_guidelines_reach_the_agent_with_their_version():
    raw = envelope()
    raw["input"]["brand"]["guidelines"] = "Guidelines version 3.\nDo: Open with a number\nNever use: hustle"
    provider = MockTextProvider()
    await run_text_skill(SkillEnvelope.model_validate(raw), provider)
    sent = provider.calls[0].messages[1]["content"]
    assert "Guidelines version 3." in sent and "Never use: hustle" in sent

