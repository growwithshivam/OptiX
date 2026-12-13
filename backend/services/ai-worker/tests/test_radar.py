"""Radar analysis worker (ADR 0015): mock runs cite only the pack, the
originality guard refuses copied wording, and Rust's 422 is not retried."""

import json

import httpx
import pytest

from ai_worker import radar
from contentos_worker.client import CoreClient
from contentos_worker.providers import MockTextProvider

LEASE = "11111111-1111-4111-8111-111111111111"
EVIDENCE = [
    {"id": "ci:a", "title": "Claude code agents for weekly reports", "excerpt": "Synthetic video.", "views": 9000,
     "ratio": 8.2, "platform": "youtube"},
    {"id": "ci:b", "title": "Claude code agents in support", "excerpt": "", "views": 4000, "ratio": 5.0,
     "platform": "youtube"},
    {"id": "ts:c", "kind": "trend_score", "score": 71.0, "confidence_label": "medium", "lifecycle": "emerging"},
]


def env(task, inp, ids):
    prompt_id = task
    return {"run_id": "r1", "task": task, "input": inp, "evidence_ids": ids, "lease_token": LEASE,
            "prompt": {"id": prompt_id, "version": 1}}


async def test_labels_cover_every_item_and_only_known_ids():
    items = [{"id": "ci:a", "title": "Claude code agents for weekly reports", "description": ""},
             {"id": "ci:b", "title": "Pricing tests", "description": ""}]
    result, prov = await radar.run_analysis(
        env("topic_label", {"brand": {"niche": "AI automation agents"}, "items": items}, ["ci:a", "ci:b"]),
        MockTextProvider())
    assert [r["id"] for r in result["items"]] == ["ci:a", "ci:b"]
    assert result["items"][0]["relevance"] == 7
    assert prov["mock"] is True


async def test_mock_labels_drop_the_shared_niche_words():
    items = [{"id": f"ci:{i}", "title": f"AI automation for d2c {t}", "description": ""}
             for i, t in enumerate(["on a tight budget", "on a tight budget", "mistakes beginners make",
                                      "a 30-day challenge", "myths that waste time"])]
    result, _ = await radar.run_analysis(env("topic_label", {"brand": {}, "items": items}, [i["id"] for i in items]),
                                         MockTextProvider())
    labels = [r["labels"][0] for r in result["items"]]
    assert labels[:3] == ["on a tight budget"] * 2 + ["mistakes beginners make"]


async def test_brief_and_idea_cite_only_the_pack():
    brief, _ = await radar.run_analysis(
        env("opportunity_brief", {"brand": {}, "topic": {"title": "Claude code agents"}, "evidence": EVIDENCE},
            [e["id"] for e in EVIDENCE]), MockTextProvider())
    assert all(i in {"ci:a", "ci:b", "ts:c"} for h in brief["hypotheses"] for i in h["evidence_ids"])
    idea, _ = await radar.run_analysis(
        env("idea_generate", {"brand": {}, "idea": {"title": "Claude code agents for weekly reports"},
                              "evidence": EVIDENCE}, [e["id"] for e in EVIDENCE]), MockTextProvider())
    assert idea["evidence_ids"] and all(i.startswith("ci:") for i in idea["evidence_ids"])


async def test_copied_wording_is_repaired_once_then_shipped_with_a_warning():
    class Copier(MockTextProvider):
        @staticmethod
        @staticmethod
        def _build_idea_generate(ctx):
            out = MockTextProvider._build_idea_generate(ctx)
            out["hooks"] = ["Claude code agents for weekly reports, finally"]  # 6 words copied
            return out

    provider = Copier()
    idea, _ = await radar.run_analysis(
        env("idea_generate", {"brand": {}, "idea": {"title": "x"}, "evidence": EVIDENCE}, ["ci:a", "ci:b"]), provider)
    assert len(provider.calls) == 2, "one repair"
    assert idea["originality"]["max_shared_run"] == 6
    assert any("originality" in w for w in idea["originality"]["warnings"])


async def test_an_idea_citing_outside_the_pack_is_refused():
    class Forger(MockTextProvider):
        @staticmethod
        def _build_idea_generate(ctx):
            return {**MockTextProvider._build_idea_generate(ctx), "evidence_ids": ["ci:zzz"]}

    with pytest.raises(Exception, match="not in the evidence"):
        await radar.run_analysis(
            env("idea_generate", {"brand": {}, "idea": {"title": "x"}, "evidence": EVIDENCE}, ["ci:a"]), Forger())


async def test_content_analysis_cites_the_item_and_virality_claims_get_one_repair():
    item = {"id": "ci:a", "title": "Claude code agents for weekly reports", "description": "", "views": 9000,
            "ratio": 8.2, "duration_seconds": 40}
    out, _ = await radar.run_analysis(env("content_analysis", {"item": item}, ["ci:a"]), MockTextProvider())
    assert out["evidence_ids"] == ["ci:a"] and out["format"] == "screen_recording"

    class Hype(MockTextProvider):
        @staticmethod
        def _build_content_analysis(ctx):
            return {**MockTextProvider._build_content_analysis(ctx), "hook": "This will go viral"}

    provider = Hype()
    with pytest.raises(Exception, match="factual"):
        await radar.run_analysis(env("content_analysis", {"item": item}, ["ci:a"]), provider)
    assert len(provider.calls) == 2


def test_ai_routes_pick_a_model_per_task(monkeypatch):
    monkeypatch.setenv("AI_ROUTES", '{"topic_label": "small-model"}')
    assert radar.model_for("topic_label") == "small-model"
    assert radar.model_for("idea_generate") is None
    monkeypatch.setenv("AI_ROUTES", "not json")
    assert radar.model_for("topic_label") is None


class FakeCore:
    def __init__(self, run, complete_status=200):
        self.run, self.complete_status, self.calls = run, complete_status, []

    def handler(self, request: httpx.Request) -> httpx.Response:
        body = json.loads(request.content or b"{}")
        self.calls.append((request.url.path, body))
        if request.url.path.endswith("/claim"):
            run, self.run = self.run, None
            return httpx.Response(200, json=run) if run else httpx.Response(204)
        if request.url.path.endswith("/complete"):
            return httpx.Response(self.complete_status, json={"code": "invalid_result"})
        return httpx.Response(200, json={"outcome": "failed"})


async def test_one_pass_completes_with_the_lease_and_a_refusal_is_not_retried():
    run = env("opportunity_brief", {"brand": {}, "topic": {"title": "t"}, "evidence": EVIDENCE},
              [e["id"] for e in EVIDENCE])
    fake = FakeCore(run)
    client = CoreClient("http://core", "secret", transport=httpx.MockTransport(fake.handler))
    assert await radar.run_once(client, MockTextProvider()) is True
    path, body = fake.calls[-1]
    assert path == "/internal/analysis/r1/complete"
    assert body["lease_token"] == LEASE and body["synthetic"] is True and body["provider"] == "mock"
    assert await radar.run_once(client, MockTextProvider()) is False

    fake = FakeCore(run, complete_status=422)
    client = CoreClient("http://core", "secret", transport=httpx.MockTransport(fake.handler))
    assert await radar.run_once(client, MockTextProvider()) is True
    assert not any(p.endswith("/fail") for p, _ in fake.calls), "Rust already failed the run"


async def test_a_script_follows_the_vault_style_without_copying_it():
    style = "So here is the thing nobody tells you about your first hire."

    class Copier(MockTextProvider):
        @staticmethod
        def _build_idea_generate(ctx):
            return {**MockTextProvider._build_idea_generate(ctx), "script": f"{style} Then do the rest."}

    run = env("idea_generate", {"brand": {}, "idea": {"title": "First hire", "points": ["Hire for attitude"]},
                                "style": style, "evidence": [{"id": "note:idea", "kind": "note", "title": "Notes",
                                                              "excerpt": "Hire for attitude"}]}, ["note:idea"])
    run["prompt"]["version"] = 2
    provider = MockTextProvider()
    ok, _ = await radar.run_analysis(run, provider)
    assert ok["evidence_ids"] == ["note:idea"] and ok["originality"]["warnings"] == []
    copied, _ = await radar.run_analysis(run, Copier())
    assert copied["originality"]["warnings"], "copied style wording is reported"


async def test_edits_return_one_passage_or_two_hooks():
    def run(target, selection=""):
        return env("idea_edit", {"brand": {}, "idea": {"title": "First hire"}, "target": target,
                                 "instruction": "Make it shorter", "selection": selection}, [])
    script, _ = await radar.run_analysis(run("script", "The middle line."), MockTextProvider())
    assert len(script["texts"]) == 1
    hooks, _ = await radar.run_analysis(run("hooks"), MockTextProvider())
    assert len(hooks["texts"]) == 2
    assert radar.edit_issues(radar.IdeaEdit(texts=["a", "b"]), "script")
    assert radar.edit_issues(radar.IdeaEdit(texts=["a"]), "hooks")
