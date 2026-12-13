"""Deterministic mock text provider. No network. Builds schema-valid JSON from
the structured mock_context so the evidence chain is exercised end to end."""

from __future__ import annotations

import hashlib
import json
from typing import Any

from ..schemas import WORDS_PER_SECOND, word_count
from .base import ProviderJob, SyncResultStore, TextProvider, TextRequest, TextResult, TextUsage

HOOKS = [
    "Your team is still doing this by hand every week.",
    "This manual task is quietly eating your Monday.",
    "Here is a workflow that replaces a weekly spreadsheet ritual.",
]


def _first_sentence(text: str) -> str:
    for end in (". ", "? ", "! "):
        if end in text:
            return text.split(end, 1)[0] + end.strip()
    return text.strip()


class MockTextProvider(TextProvider):
    name = "mock"
    is_mock = True

    def __init__(self) -> None:
        self._store = SyncResultStore()
        self.calls: list[TextRequest] = []

    async def submit(self, req: TextRequest) -> ProviderJob:
        self.calls.append(req)
        prompt_id = req.prompt_ref["prompt_id"]
        # Every skill agent shares one output schema, so one builder serves them all.
        builder = self._build_skill if prompt_id.startswith("skill-") else getattr(self, f"_build_{prompt_id}", None)
        if builder is None:
            raise ValueError(f"mock has no builder for {req.prompt_ref['prompt_id']}")
        payload = builder(req.mock_context)
        text = json.dumps(payload, ensure_ascii=False)
        digest = hashlib.sha256((req.model + text).encode()).hexdigest()[:16]
        prompt_tokens = sum(len(m["content"].split()) for m in req.messages)
        r = TextResult(text=text, provider=self.name, model="mock-text-v1", external_id=f"mock-{digest}",
                       usage=TextUsage(input_tokens=prompt_tokens, output_tokens=len(text.split())), mock=True)
        return self._store.put(r)

    async def status(self, job: ProviderJob) -> ProviderJob:
        return job

    async def result(self, job: ProviderJob) -> TextResult:
        return self._store.pop(job)

    # ----- builders -----

    @staticmethod
    def _build_skill(ctx: dict[str, Any]) -> dict[str, Any]:
        """A labelled placeholder: it proves the path, it is not the skill's real writing."""
        request = " ".join(ctx["request"].split())
        basis = "your request and the source you gave" if ctx.get("source") else "your request"
        return {
            "title": f"[MOCK] {ctx['skill']}: {request[:60]}",
            "summary": f"Mock output for the {ctx['skill']} agent, built from {basis}. "
                       "Connect an AI provider to get the real work.",
            "sections": [{"heading": "What was asked", "body": request},
                         {"heading": "Source used",
                          "body": _first_sentence(ctx["source"])[:300] if ctx.get("source") else "No source given."}],
            "deliverables": [{"label": "Draft",
                              "text": f"Mock draft for {ctx.get('brand') or 'your brand'}: {request[:200]}"}],
            "next_steps": ["Connect an AI provider in settings, then run this agent again."],
        }

    @staticmethod
    def _build_reference_breakdown(ctx: dict[str, Any]) -> dict[str, Any]:
        first = _first_sentence(ctx["transcript"])
        return {
            "hook_type": "question" if first.endswith("?") else "bold_claim",
            "hook_seconds": round(min(word_count(first) / WORDS_PER_SECOND, 10), 2),
            "beats": ["Open on the problem", "Show one proof point", "Give the fix"],
            "why_it_works": ["The hook lands before the first scroll", "One idea per line"],
            "cta_type": "comment",
        }

    @staticmethod
    def _build_research(ctx: dict[str, Any]) -> dict[str, Any]:
        claims = []
        for i, doc in enumerate(ctx["evidence"], start=1):
            quote = _first_sentence(doc["excerpt"])
            claims.append({"claim_id": f"c{i}", "text": quote, "quote": quote, "source_id": doc["source_id"]})
        return {"claims": claims, "unsupported": []}

    @staticmethod
    def _build_script(ctx: dict[str, Any]) -> dict[str, Any]:
        topic, claims, target = ctx["topic"], ctx["claims"], ctx["target_seconds"]
        hook = HOOKS[int(hashlib.sha256(topic.encode()).hexdigest(), 16) % len(HOOKS)]
        cta = "Follow for one practical automation every week."
        example = f"Example: a D2C team applies {topic.lower()} to its weekly reporting."
        budget = target * WORDS_PER_SECOND - word_count(hook) - word_count(cta)
        body = []
        for c in claims:
            if body and budget - word_count(c["text"]) < 0:
                break
            body.append({"text": c["text"], "claim_ids": [c["claim_id"]]})
            budget -= word_count(c["text"])
        return {"hook": hook, "body": body, "example": example, "cta": cta}

    @staticmethod
    def _build_topic_score(ctx: dict[str, Any]) -> dict[str, Any]:
        dims = ("relevance", "business", "momentum", "originality", "feasibility", "monetization")
        items = []
        for i, title in enumerate(ctx["titles"]):
            h = hashlib.sha256(title.lower().encode()).digest()
            # Deterministic 3–10 per dimension so different topics rank differently.
            items.append({"index": i, **{d: 3 + h[k] % 8 for k, d in enumerate(dims)},
                          "rationale": f"Mock score for '{title[:60]}'."})
        return {"items": items}

    @staticmethod
    def _build_storyboard(ctx: dict[str, Any]) -> dict[str, Any]:
        scenes = []
        for i, line in enumerate(ctx["lines"]):
            scenes.append({
                "scene_id": f"s{i + 1}", "narration": line,
                "visual_type": "text_card" if i == 0 else ("diagram" if i % 2 else "text_card"),
                "visual_prompt": f"Clean vertical motion graphic, no people, illustrating: {line[:80]}",
                "on_screen_text": line[:ctx.get("max_text", 42)].rstrip(),
                "estimated_seconds": round(max(word_count(line) / WORDS_PER_SECOND, 0.5), 2),
            })
        return {"scenes": scenes}

    # ----- Radar (ADR 0015): placeholders that cite the pack, never invent numbers -----

    @staticmethod
    def _build_topic_label(ctx: dict[str, Any]) -> dict[str, Any]:
        niche = (ctx.get("niche") or "").lower()
        titles = [(it.get("title") or "").lower().split() for it in ctx["items"]]
        # Words in most titles are the shared niche, not the topic (as the prompt asks of a real model).
        common = {w for w in {w for t in titles for w in t} if sum(w in t for t in titles) > 0.6 * len(titles)}
        items = []
        for it, words in zip(ctx["items"], titles, strict=True):
            label = " ".join([w for w in words if w not in common][:6] or words[:6]) or "untitled"
            relevant = bool(niche) and any(w in label for w in niche.split() if len(w) > 3)
            items.append({"id": it["id"], "labels": [label], "relevance": 7 if relevant else 4})
        return {"items": items}

    @staticmethod
    def _build_opportunity_brief(ctx: dict[str, Any]) -> dict[str, Any]:
        ids = [e["id"] for e in ctx["evidence"]]
        topic = ctx["topic"]
        return {
            "summary": f"[MOCK] Collected items on '{topic[:80]}' are doing better than their creators usually do. "
                       "Connect an AI provider for a real brief.",
            "audience_promise": f"A practical take on {topic[:80].lower()}",
            "format": "45-second short",
            "hook_patterns": ["Open on the result, then show how", "Name the mistake most people make"],
            "angles": [{"angle": f"The one-step version of {topic[:60].lower()}",
                        "why_original": "Mock angle; the real one comes from a provider"}],
            "hypotheses": [{"hypothesis": "Several creators breaking out on one topic points at demand, not luck",
                            "confidence": 0.5, "evidence_ids": ids[:2]}],
            "limitations": ["Mock output", "Built only from the collected evidence shown"],
        }

    @staticmethod
    def _build_idea_generate(ctx: dict[str, Any]) -> dict[str, Any]:
        # Only the first three words are echoed, so the mock passes the originality guard.
        title = " ".join(ctx["title"].split()[:3])
        ids = [e["id"] for e in ctx["evidence"] if e["id"].startswith("ci:")] or [ctx["evidence"][0]["id"]]
        return {
            "title": f"[MOCK] A new angle on {title}",
            "angle": ctx.get("angle") or "Show the smallest working version",
            "hooks": ["Stop doing this by hand.", "This took me five minutes, not five hours.",
                      "Here is the version nobody shows you."],
            "outline": ["The problem in one line", "The setup", "The result", "One thing that went wrong",
                        "What to try first"],
            "script": f"[MOCK] Draft script about {title.lower()}. Connect an AI provider for a real draft.",
            "evidence_ids": ids[:3],
        }

    @staticmethod
    def _build_idea_edit(ctx: dict[str, Any]) -> dict[str, Any]:
        if ctx["target"] == "script":
            return {"texts": [f"[MOCK] Edited: {ctx['selection']}"[:8000]]}
        title = " ".join(ctx["title"].split()[:3])
        return {"texts": [f"[MOCK] You are doing {title} the hard way.", f"[MOCK] Nobody told me this about {title}."]}

    @staticmethod
    def _build_content_analysis(ctx: dict[str, Any]) -> dict[str, Any]:
        item = ctx["item"]
        return {
            "hook": "[MOCK] Opens on the outcome before explaining it",
            "promise": "A practical result the viewer can repeat",
            "structure": ["Outcome first", "Setup", "Walkthrough", "Call to action"],
            "format": "screen_recording" if (item.get("duration_seconds") or 0) <= 60 else "tutorial",
            "why_it_may_work": [{"point": "Performed above baseline for this creator; the opening shows the payoff",
                                 "evidence_ids": [item["id"]]}],
            "confidence": 0.3,
            "limitations": ["Mock output", "Only the title and description were available, not the video"],
            "evidence_ids": [item["id"]],
        }
