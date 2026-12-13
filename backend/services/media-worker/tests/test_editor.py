"""Slices E2 and E4 (ADR 0012): the Creator Editor runner and creator memory.
Uses a throwaway EDITOR_HOME with stub scripts, so no footage or real engine is needed."""

import json
import sys
from datetime import UTC, datetime, timedelta
from uuid import uuid4

import pytest

from contentos_worker import PermanentError, brain
from contentos_worker.skills import SkillEnvelope
from media_worker.editor import run_editor

ALL_TOOLS = ["storage.read", "ffmpeg.probe", "ffmpeg.render", "storage.write"]
# Each stub appends its own argv to calls.jsonl; qc_reel.py fails for a video named *bad*.
STUB = """import json, pathlib, sys
with open(pathlib.Path(__file__).parent / "calls.jsonl", "a", encoding="utf-8") as f:
    f.write(json.dumps([pathlib.Path(__file__).name, *sys.argv[1:]]) + "\\n")
print("ran", pathlib.Path(__file__).name)
sys.exit(1 if any("bad" in a for a in sys.argv[1:]) or "--fail" in " ".join(sys.argv) else 0)
"""


@pytest.fixture
def home(tmp_path, monkeypatch):
    h = tmp_path / "Editor"
    review = h / "creators" / "Being Happy" / "Nykaa Land" / "edited" / "review"
    review.mkdir(parents=True)
    for s in ("edit_reel.py", "qc_reel.py", "promote.py", "transcribe_raw.py", "make_thumbnails.py",
              "audit_cuts.py", "make_tracker.py"):
        (h / s).write_text(STUB, encoding="utf-8")
    project = review.parent.parent
    (project / "project.json").write_text(json.dumps({"title": "Nykaa haul", "brand": "Nykaa"}), encoding="utf-8")
    (project / "parts").mkdir()
    (project / "parts" / "part2.py").write_text("", encoding="utf-8")
    (project / "raw").mkdir()
    (project / "raw" / "IMG_1.mov").write_text("", encoding="utf-8")
    v = project / "edited" / "versions" / "part2-v3"
    v.mkdir(parents=True)
    (v / "version.json").write_text(json.dumps({"outputs": {"clean": {}, "motion": {}}}), encoding="utf-8")
    (v / "qc.json").write_text(json.dumps({
        "haul_clean_part2-v3.mp4": {"pass": True, "checks": {"loudness": {"pass": True}}},
        "haul_motion_part2-v3.mp4": {"pass": False, "checks": {"loudness": {"pass": False}, "av_sync": {"pass": True}}},
    }), encoding="utf-8")
    (project / "edited" / "versions" / "published.json").write_text(json.dumps({"v6": {}}), encoding="utf-8")
    (project / "edited" / "versions" / "changelog.json").write_text(json.dumps(
        [{"version": "part2-v3", "date": "2026-10-24", "change": "Tighter hook", "reason": "Too slow",
          "source": "creator"}]), encoding="utf-8")
    (project / "edited" / "Part 2 - FINAL").mkdir()
    (h / "creators" / "Being Happy" / "creator.json").write_text(
        json.dumps({"person": "K", "brain_workspace": "Being Happy"}), encoding="utf-8")
    monkeypatch.setenv("EDITOR_HOME", str(h))
    monkeypatch.setenv("EDITOR_PYTHON", sys.executable)
    monkeypatch.delenv("QEVIORA_BRAIN", raising=False)
    return h


def calls(home):
    f = home / "calls.jsonl"
    return [json.loads(line) for line in f.read_text(encoding="utf-8").splitlines()] if f.exists() else []


def env(tools=ALL_TOOLS, **params):
    return SkillEnvelope.model_validate({
        "run_id": str(uuid4()), "workspace_id": str(uuid4()), "skill": "tony", "capability": "media",
        "input": {"request": "Editor run", "params": params}, "attempt": 1, "lease_token": str(uuid4()),
        "lease_until": (datetime.now(UTC) + timedelta(seconds=60)).isoformat(),
        "agent": {"slug": "tony", "version": 1, "allowed_tools": tools, "prompt_versions": {}, "timeout_seconds": 60},
    })


WS = {"creator": "Being Happy", "project": "Nykaa Land"}


async def test_scan_lists_creators_projects_versions_and_qc(home):
    out, cost, provider = await run_editor(env(op="scan"))
    assert (cost, provider) == (0, "editor")
    creator = out["creators"][0]
    assert creator["name"] == "Being Happy" and creator["memory"] is None and out["brain_connected"] is False
    p = creator["projects"][0]
    assert p["title"] == "Nykaa haul" and p["raw_clips"] == 1 and p["parts"] == ["part2"]
    assert p["folders"] == ["Part 2 - FINAL"]
    assert p["changes"][0]["source"] == "creator"
    v = p["versions"][0]
    assert v["version"] == "part2-v3" and v["styles"] == ["clean", "motion"] and v["qc"] == "failed"
    assert v["published"] is False
    assert {x["file"]: x["failed_checks"] for x in v["videos"]} == {
        "haul_clean_part2-v3.mp4": [], "haul_motion_part2-v3.mp4": ["loudness"]}
    assert calls(home) == []  # a scan runs nothing


async def test_render_calls_the_engine_with_an_argument_array(home):
    note = 'Tighten the hook"; & del /s *'
    out, _, _ = await run_editor(env(op="render", part=2, version="part2-v4", note=note,
                                     feedback_source="creator", **WS))
    assert out["passed"] is True and out["steps"][0]["exit_code"] == 0
    assert "ran edit_reel.py" in out["steps"][0]["log"]
    # The note reaches the script as one argument, whatever characters it holds.
    assert calls(home) == [["edit_reel.py", "--creator", "Being Happy", "--project", "Nykaa Land", "--part", "2",
                            "--style", "all", "--version", "part2-v4", "--note", f"{note} (source: creator)"]]


async def test_qc_checks_every_review_video_and_a_failed_check_is_a_result(home):
    review = home / "creators" / "Being Happy" / "Nykaa Land" / "edited" / "review"
    with pytest.raises(PermanentError, match="no part2-v4 videos"):
        await run_editor(env(op="qc", version="part2-v4", **WS))
    for name in ("haul_clean_part2-v4.mp4", "haul_bad_part2-v4.mp4", "haul_clean_part2-v3.mp4"):
        (review / name).write_text("", encoding="utf-8")
    out, _, _ = await run_editor(env(op="qc", version="part2-v4", **WS))
    assert out["passed"] is False
    assert [s["exit_code"] for s in out["steps"]] == [1, 0]  # bad, then clean; v3 is not this version
    (review / "haul_bad_part2-v4.mp4").unlink()
    out, _, _ = await run_editor(env(op="qc", version="part2-v4", **WS))
    assert out["passed"] is True


async def test_promote_passes_the_published_flag_only_when_asked(home):
    await run_editor(env(op="promote", version="part2-v3", **WS))
    await run_editor(env(op="promote", version="part2-v3", published=True, **WS))
    assert [c[-2:] for c in calls(home)] == [["Nykaa Land", "part2-v3"], ["part2-v3", "--published"]]


async def test_a_crashed_script_fails_the_run_with_its_log(home):
    with pytest.raises(PermanentError, match="edit_reel.py exited 1") as e:
        await run_editor(env(op="render", version="v1", note="x --fail", feedback_source="team", **WS))
    assert e.value.code == "editor_failed"


async def test_refusals(home, monkeypatch):
    with pytest.raises(PermanentError, match="project_not_found|no project"):
        await run_editor(env(op="transcribe", creator="Being Happy", project="Missing"))
    with pytest.raises(PermanentError, match="no project"):
        await run_editor(env(op="transcribe", creator="..", project=".."))
    with pytest.raises(PermanentError, match="lacks ffmpeg.render") as e:
        await run_editor(env(tools=["storage.read"], op="render", version="v1", **WS))
    assert e.value.code == "tool_not_permitted"
    with pytest.raises(PermanentError, match="cannot run 'delete'"):
        await run_editor(env(op="delete", **WS))
    assert calls(home) == []
    monkeypatch.setenv("EDITOR_HOME", str(home / "nope"))
    with pytest.raises(PermanentError) as e:
        await run_editor(env(op="scan"))
    assert e.value.code == "editor_not_configured"


# ---------- Opti Brain (E4) ----------

@pytest.fixture
def vault(tmp_path, monkeypatch):
    b = tmp_path / "Brain"
    c = b / "vault" / "Creators" / "Being Happy"
    c.mkdir(parents=True)
    (c / "README.md").write_text("# Being Happy\n\n## Standing rules\n- Never cut mid-word.\n", encoding="utf-8")
    (c / "LOG.md").write_text("# log\n\n| When | Editor |\n|---|---|\n"
                              + "".join(f"| 2026-10-{d:02d} | Creator Editor | render v{d} |\n" for d in range(1, 21)),
                              encoding="utf-8")
    private = b / "vault" / "Business"
    private.mkdir()
    (private / "README.md").write_text("PRIVATE BUSINESS NOTES", encoding="utf-8")
    (b / "MEMORY.md").write_text("PRIVATE MEMORY", encoding="utf-8")
    monkeypatch.setenv("QEVIORA_BRAIN", str(b))
    return b


def test_creator_memory_is_the_rules_and_the_recent_log_only(vault):
    m = brain.creator_memory("Being Happy")
    assert "Never cut mid-word." in m
    assert "render v20" in m and "render v6" in m and "render v5 " not in m  # last 15 events
    assert "PRIVATE" not in m


@pytest.mark.parametrize("name", ["../Business", "..", "Business", "", "Being Happy/../../Business", "C:"])
def test_creator_memory_never_leaves_the_creators_folder(vault, name):
    assert brain.creator_memory(name) is None


def test_no_brain_configured_means_no_memory(monkeypatch):
    monkeypatch.delenv("QEVIORA_BRAIN", raising=False)
    assert brain.creator_memory("Being Happy") is None
    assert brain.log_event("Being Happy", "brief", "x") is False


async def test_scan_carries_creator_memory_when_the_brain_is_connected(home, vault):
    out, _, _ = await run_editor(env(op="scan"))
    assert out["brain_connected"] is True
    assert "Never cut mid-word." in out["creators"][0]["memory"]
    assert "PRIVATE" not in json.dumps(out)
