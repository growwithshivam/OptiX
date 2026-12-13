import asyncio
import io
import json
import shutil
import sys
from datetime import UTC, datetime, timedelta

import httpx
import pytest
from PIL import Image

from contentos_worker import PermanentError, TaskEnvelope, TransientError
from contentos_worker.contracts import StyleInput
from media_worker import handlers
from media_worker.handlers import HANDLERS
from media_worker.media import duration_seconds, run
from media_worker.providers.speech import ElevenLabsTTS, LocalEspeakTTS, speech_provider_from_env
from media_worker.providers.visuals import SAFE_BOTTOM, SAFE_TOP, HuggingFaceImage, render_visual
from media_worker.storage import LocalStore, sha256_file

BRAND = {"name": "Test brand", "language": "en", "audience": "D2C operators", "voice": "direct",
         "style": "explainer"}
JOB = "00000000-0000-4000-8000-00000000000a"
HAS_MEDIA = bool(shutil.which("espeak-ng") and shutil.which("ffprobe"))
needs_media = pytest.mark.skipif(not HAS_MEDIA, reason="espeak-ng/ffprobe not installed (run in media image)")

SCENES = [
    {"scene_id": "s1", "narration": "Your team is still doing this by hand every week.", "visual_type": "text_card",
     "visual_prompt": "card", "on_screen_text": "Still doing this by hand?", "estimated_seconds": 3.6},
    {"scene_id": "s2", "narration": "-rf Manual copying introduces errors.", "visual_type": "diagram",
     "visual_prompt": "flow", "on_screen_text": "Manual copying = errors", "estimated_seconds": 2.0},
    {"scene_id": "s3", "narration": "Example: one sheet, one trigger.", "visual_type": "generated_image",
     "visual_prompt": "abstract dashboard, no people", "on_screen_text": "One sheet. One trigger.",
     "estimated_seconds": 2.0},
]


def env(stage, upstream):
    return TaskEnvelope.model_validate({
        "schema_version": 1, "task_id": "00000000-0000-4000-8000-0000000000aa", "job_id": JOB,
        "workspace_id": "00000000-0000-4000-8000-0000000000ab", "stage": stage, "capability": "media",
        "attempt": 1, "lease_token": "00000000-0000-4000-8000-0000000000ac",
        "lease_until": (datetime.now(UTC) + timedelta(seconds=30)).isoformat(),
        "input": {"brand": BRAND, "topic": "t t t", "format": "short", "language": "en", "target_seconds": 45,
                  "upstream": upstream},
        "idempotency_key": "k",
    })


@pytest.fixture
def local_store(tmp_path):
    s = LocalStore(tmp_path / "bucket")
    handlers.configure(s, LocalEspeakTTS())
    yield s
    handlers.configure(None, None)


@needs_media
async def test_assets_stage_produces_measured_audio_and_visuals(local_store, tmp_path, monkeypatch):
    monkeypatch.setenv("TMPDIR", str(tmp_path))
    import tempfile
    tempfile.tempdir = None
    r = await HANDLERS["assets"](env("assets", {"storyboard": {"scenes": SCENES}}))
    tempfile.tempdir = None
    out = r.output
    assert len(out["assets"]) == 2 * len(SCENES)
    for a in out["assets"]:
        assert a["object_key"].startswith(f"jobs/{JOB}/assets/")
        stored = local_store.root / a["object_key"]
        assert stored.exists() and sha256_file(stored) == a["checksum"] and stored.stat().st_size == a["bytes"]
        if a["kind"] == "audio":
            assert a["duration_seconds"] == pytest.approx(await duration_seconds(stored), abs=0.01)
            assert a["duration_seconds"] > 0.5
        else:
            with Image.open(stored) as im:
                assert im.size == (1080, 1920)
    tl = out["timeline"]
    assert [t["scene_id"] for t in tl] == ["s1", "s2", "s3"]
    assert tl[0]["start"] == 0 and all(tl[i]["end"] == tl[i + 1]["start"] for i in range(len(tl) - 1))
    assert out["voice"]["duration_seconds"] == pytest.approx(tl[-1]["end"])
    providers = {u.provider: u for u in r.usage}
    assert set(providers) == {"local-espeak", "programmatic-visuals", "mock-image"}
    assert providers["local-espeak"].units == sum(len(s["narration"]) for s in SCENES)
    assert all(u.cost_minor == 0 for u in r.usage)
    gen = next(a for a in out["assets"] if a["scene_id"] == "s3" and a["kind"] == "image")
    assert gen["provenance"]["synthetic"] is True and out["synthetic"] is True
    assert not list(tmp_path.glob("assets-*")), "temp files cleaned"
    json.dumps(out)


@needs_media
async def test_tts_text_cannot_inject_flags(tmp_path):
    sp = await LocalEspeakTTS().synthesize("--help -w /etc/passwd", tmp_path, "x", "en")
    assert sp.path == tmp_path / "x.wav" and await duration_seconds(sp.path) > 0.3


@needs_media
async def test_subprocess_timeout_and_failure_are_classified():
    with pytest.raises(TransientError):
        await run([sys.executable, "-c", "import time; time.sleep(5)"], time_limit=0.2)  # portable sleep
    with pytest.raises(PermanentError, match="exited"):
        await run(["ffprobe", "/nonexistent.wav"])
    with pytest.raises(PermanentError, match="not installed"):
        await run(["definitely-not-a-binary"])


async def test_visuals_fit_safe_area_and_route_types(tmp_path):
    long = {**SCENES[0], "on_screen_text": "word " * 60}
    v = await render_visual(long, tmp_path / "a.png", 0)
    with Image.open(v.path) as im:
        assert im.size == (1080, 1920)
        # Platform UI zones stay background-coloured (no text drawn there).
        bottom = im.crop((0, 1920 - SAFE_BOTTOM + 40, 1080, 1920))
        assert len(set(bottom.getdata())) == 1
        top = im.crop((0, 0, 1080, SAFE_TOP - 10))
        assert len(set(top.getdata())) == 1
    g = await render_visual(SCENES[2], tmp_path / "g.png", 2)
    assert g.provenance["synthetic"] is True and g.provenance["license"] == "mock-not-for-publication"
    with pytest.raises(PermanentError):
        await render_visual({**SCENES[0], "visual_type": "celebrity"}, tmp_path / "x.png", 0)


def test_storage_rejects_unsafe_keys(tmp_path):
    s = LocalStore(tmp_path)
    f = tmp_path / "f"
    f.write_bytes(b"x")
    for key in ["../x", "/etc/x", "jobs/../../x", "other/x", "jobs//x"]:
        with pytest.raises(ValueError):
            asyncio.run(s.put_file(key, f, "text/plain"))


async def test_assets_requires_storyboard(local_store):
    with pytest.raises(PermanentError):
        await HANDLERS["assets"](env("assets", {}))


def test_speech_factory_defaults_to_local(monkeypatch):
    monkeypatch.delenv("MOCK_PROVIDERS", raising=False)
    monkeypatch.setenv("ELEVENLABS_API_KEY", "should-not-be-used")
    assert isinstance(speech_provider_from_env(), LocalEspeakTTS)


# ----- ElevenLabs / Hugging Face adapters: fake transport only -----

def eleven(status=200, ctype="audio/mpeg", seen=None):
    def h(req: httpx.Request):
        if seen is not None:
            seen.append(req)
        assert req.url.host == "eleven.test"
        return httpx.Response(status, content=b"ID3fakeaudio", headers={"content-type": ctype, "request-id": "r1"})
    return ElevenLabsTTS("xi-test", "voice123", base_url="https://eleven.test", price_minor_per_1k_chars=200,
                         transport=httpx.MockTransport(h))


async def test_elevenlabs_request_and_pricing(tmp_path):
    seen = []
    sp = await eleven(seen=seen).synthesize("a" * 1500, tmp_path, "s1", "en")
    req = seen[0]
    assert req.url.path == "/v1/text-to-speech/voice123" and req.headers["xi-api-key"] == "xi-test"
    assert req.url.params["output_format"] == "mp3_44100_128"
    assert json.loads(req.content) == {"text": "a" * 1500, "model_id": "eleven_multilingual_v2"}
    assert sp.path.read_bytes() == b"ID3fakeaudio" and sp.mime == "audio/mpeg"
    assert sp.usage.cost_minor == 300 and sp.provenance["request_id"] == "r1"


@pytest.mark.parametrize("status,exc", [(401, PermanentError), (422, PermanentError), (429, TransientError),
                                        (503, TransientError)])
async def test_elevenlabs_errors(tmp_path, status, exc):
    with pytest.raises(exc):
        await eleven(status=status, ctype="application/json").synthesize("hi", tmp_path, "s", "en")


async def test_elevenlabs_rejects_non_audio(tmp_path):
    with pytest.raises(PermanentError):
        await eleven(ctype="text/html").synthesize("hi", tmp_path, "s", "en")


async def test_huggingface_image_adapter(tmp_path):
    buf = io.BytesIO()
    Image.new("RGB", (64, 96)).save(buf, "PNG")

    def h(req):
        assert req.url.host == "hf.test" and req.headers["authorization"] == "Bearer hf_x"
        assert json.loads(req.content) == {"inputs": "abstract dashboard, no people"}
        return httpx.Response(200, content=buf.getvalue(), headers={"content-type": "image/png"})
    p = HuggingFaceImage("hf_x", "org/model", base_url="https://hf.test", transport=httpx.MockTransport(h))
    v = await render_visual(SCENES[2], tmp_path / "hf.png", 0, image_provider=p)
    assert (v.width, v.height) == (64, 96) and v.provenance["license"] == "verify-model-licence"
    bad = HuggingFaceImage("hf_x", "m", base_url="https://hf.test",
                           transport=httpx.MockTransport(lambda r: httpx.Response(401)))
    with pytest.raises(PermanentError):
        await bad.generate(SCENES[2], tmp_path / "x.png")


# ----- Week 5: real render + QC -----

RESEARCH = {
    "sources": [{"source_id": "src-2", "url": "https://example.invalid/2", "title": "t",
                 "retrieved_at": "2026-01-01T00:00:00Z", "license": "synthetic",
                 "excerpt": "Manual copying introduces errors that are noticed late.", "synthetic": True}],
    "claims": [{"claim_id": "c1", "text": "Manual copying introduces errors.",
                "quote": "Manual copying introduces errors", "source_id": "src-2"}],
}
SCRIPT = {"hook": SCENES[0]["narration"], "body": [{"text": SCENES[1]["narration"], "claim_ids": ["c1"]}],
          "example": SCENES[2]["narration"], "cta": "Follow for more."}


async def _chain(upstream_overrides=None):
    up = {"research": RESEARCH, "script": SCRIPT, "storyboard": {"scenes": SCENES}}
    up["assets"] = (await HANDLERS["assets"](env("assets", up))).output
    up["render"] = (await HANDLERS["render"](env("render", up))).output
    up.update(upstream_overrides or {})
    return up


@needs_media
async def test_render_produces_valid_vertical_video_and_qc_passes(local_store):
    from media_worker.media import probe
    up = await _chain()
    r = up["render"]
    mp4 = local_store.root / r["video"]["object_key"]
    info = await probe(mp4)
    v = next(s for s in info["streams"] if s["codec_type"] == "video")
    a = next(s for s in info["streams"] if s["codec_type"] == "audio")
    assert (v["width"], v["height"], v["codec_name"], v["pix_fmt"]) == (1080, 1920, "h264", "yuv420p")
    assert a["codec_name"] == "aac"
    assert abs(r["video"]["duration_seconds"] - up["assets"]["voice"]["duration_seconds"]) < 0.5
    kinds = sorted(x["kind"] for x in r["assets"])
    assert kinds == ["captions", "thumbnail", "video"]
    for x in r["assets"]:
        assert sha256_file(local_store.root / x["object_key"]) == x["checksum"]
    with Image.open(local_store.root / r["thumbnail"]["object_key"]) as im:
        assert im.size == (1080, 1920)
    q = await HANDLERS["qc"](env("qc", up))
    assert q.output["passed"] is True
    rep = q.output["report"]
    assert rep["audio_max_db"] <= -0.1 and rep["audio_mean_db"] > -40 and rep["caption_cues"] >= 3
    ret = q.output["retention"]
    assert ret["calibrated"] is False and 0 <= ret["score"] <= 100 and "retention" in q.output["checks"]


@needs_media
async def test_qc_detects_corrupted_video(local_store):
    up = await _chain()
    (local_store.root / up["render"]["video"]["object_key"]).write_bytes(b"tampered")
    with pytest.raises(PermanentError, match="checksum mismatch"):
        await HANDLERS["qc"](env("qc", up))


@needs_media
async def test_qc_editorial_rules_are_independent_of_producer(local_store):
    up = await _chain()
    bad_script = {**SCRIPT, "body": [{"text": "Teams lose 37 hours to copying.", "claim_ids": ["c1"]},
                                     {"text": "Teams lose 37 hours to copying.", "claim_ids": ["c1"]}]}
    with pytest.raises(PermanentError) as e:
        await HANDLERS["qc"](env("qc", {**up, "script": bad_script}))
    msg = str(e.value)
    assert "number '37'" in msg and "repeated line" in msg and e.value.code == "qc_failed"
    tampered = {**RESEARCH, "claims": [{**RESEARCH["claims"][0], "quote": "a quote nobody wrote"}]}
    with pytest.raises(PermanentError, match="quote not found"):
        await HANDLERS["qc"](env("qc", {**up, "research": tampered}))


@needs_media
async def test_qc_detects_missing_scene_asset_and_duration_mismatch(local_store):
    up = await _chain()
    (local_store.root / up["assets"]["assets"][0]["object_key"]).unlink()
    wrong = {**up["assets"], "voice": {**up["assets"]["voice"], "duration_seconds": 99.0}}
    with pytest.raises(PermanentError) as e:
        await HANDLERS["qc"](env("qc", {**up, "assets": wrong}))
    assert "missing scene asset" in str(e.value) and "differs from narration" in str(e.value)


@needs_media
async def test_audio_level_checks_catch_clipping_and_silence(tmp_path):
    from media_worker.media import run
    from media_worker.qc import audio_levels
    loud, quiet = tmp_path / "loud.m4a", tmp_path / "quiet.m4a"
    await run(["ffmpeg", "-y", "-loglevel", "error", "-f", "lavfi", "-i", "sine=f=440:d=1", "-af", "volume=20",
               "-c:a", "aac", str(loud)])
    await run(["ffmpeg", "-y", "-loglevel", "error", "-f", "lavfi", "-i", "anullsrc=d=1", "-c:a", "aac", str(quiet)])
    assert (await audio_levels(loud))["max_db"] > -0.1
    assert (await audio_levels(quiet))["mean_db"] < -40


def test_captions_bounds_alignment_and_roundtrip():
    from media_worker.captions import build_cues, check_cues, parse_srt, to_srt
    long = "word " * 40
    tl = [{"scene_id": "s1", "start": 0.0, "end": 4.0}, {"scene_id": "s2", "start": 4.0, "end": 20.0}]
    cues = build_cues(tl, {"s1": "Short hook here.", "s2": long})
    assert cues[0].start == 0 and cues[-1].end == 20.0
    assert all(len(line) <= 42 for c in cues for line in c.text.splitlines())
    assert all(len(c.text.splitlines()) <= 2 for c in cues)
    back = parse_srt(to_srt(cues))
    assert [(c.start, c.end, c.text) for c in back] == [(c.start, c.end, c.text) for c in cues]
    assert check_cues(back, 20.0, "Short hook here. " + long) == []
    assert any("ends after video" in i for i in check_cues(back, 10.0, "Short hook here. " + long))
    assert any("do not match" in i for i in check_cues(back, 20.0, "different words"))
    with pytest.raises(ValueError):
        parse_srt("1\nnot a timestamp\ntext")


def test_render_args_are_an_argv_array_and_reject_unsafe_paths(tmp_path):
    import pathlib

    from media_worker.render import build_render_args
    sc = [{"image": tmp_path / "a.png", "audio": tmp_path / "a.wav", "duration": 1.5}]
    args = build_render_args(sc, tmp_path / "c.srt", tmp_path / "o.mp4")
    assert args[0] == "ffmpeg" and "-filter_complex" in args and "1080:1920" in args[args.index("-filter_complex") + 1]
    with pytest.raises(ValueError):
        build_render_args(sc, pathlib.Path("/tmp/x';evil=1.srt"), tmp_path / "o.mp4")


@needs_media
async def test_low_score_is_warning_not_failure(local_store, monkeypatch):
    from media_worker import handlers as h
    up = await _chain()
    monkeypatch.setattr(h, "estimate_retention", lambda tl, sc: {
        "model": "heuristic-v1", "calibrated": False, "score": 10, "below_threshold": True, "warn_below": 60,
        "fixes": [{"at_seconds": 0, "issue": "Hook lands late", "fix": "Shorten"}], "curve": [100.0, 10.0],
        "avg_watch_seconds": 1.0, "duration_seconds": 2.0})
    q = await HANDLERS["qc"](env("qc", up))
    assert q.output["passed"] is True
    assert any(w.startswith("retention") for w in q.output["warnings"])


@needs_media
async def test_retention_crash_is_a_warning_not_a_failure(local_store, monkeypatch):
    from media_worker import handlers as h
    up = await _chain()

    def boom(tl, sc):
        raise ValueError("bad timeline")

    monkeypatch.setattr(h, "estimate_retention", boom)
    q = await HANDLERS["qc"](env("qc", up))
    assert q.output["passed"] is True and q.output["retention"] is None
    assert any("retention estimate unavailable" in w for w in q.output["warnings"])


@needs_media
async def test_assets_render_with_the_kit_theme(local_store, monkeypatch):
    seen = []
    real = handlers.render_visual

    async def spy(scene, out, index, image_provider=None, theme=None):
        seen.append(theme)
        return await real(scene, out, index, image_provider, theme)

    monkeypatch.setattr(handlers, "render_visual", spy)
    e = env("assets", {"storyboard": {"scenes": SCENES[:1]}})
    styled = e.model_copy(update={"input": e.input.model_copy(update={"style": StyleInput(
        kit_id="k", name="Paper", version=1, theme="paper", pace=50, text_density="moderate", elements=[])})})
    await HANDLERS["assets"](styled)
    await HANDLERS["assets"](e)
    assert seen == ["paper", None], "the kit theme reaches the renderer; no kit keeps the default"
