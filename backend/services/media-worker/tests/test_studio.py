"""Creator Studios (ADR 0019): real FFmpeg on small generated videos, with a folder instead of a bucket."""

import asyncio
import base64
import json
import pathlib
import shutil
from datetime import UTC, datetime
from uuid import uuid4

import httpx
import pytest

from contentos_worker import PermanentError, TransientError
from contentos_worker.errors import LeaseLost
from contentos_worker.skills import SkillEnvelope
from media_worker import studio
from media_worker.media import probe, run

WS = "11111111-1111-1111-1111-111111111111"
ASS = """[Script Info]
ScriptType: v4.00+
PlayResX: 1080
PlayResY: 1920
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, OutlineColour, Bold, BorderStyle, Outline, Alignment
Style: Caption,Anton,400,&H00FFFFFF,&H00000000,0,1,0,5
[Events]
Format: Layer, Start, End, Style, Text
Dialogue: 0,0:00:00.50,0:00:01.00,Caption,HELLO
"""


class Folder:
    """Same calls as studio.Bucket."""

    root: pathlib.Path

    def __init__(self, _ws):
        pass

    async def size(self, key):
        return (self.root / key).stat().st_size

    async def has(self, key):
        return (self.root / key).is_file()

    async def delete(self, key):
        (self.root / key).unlink(missing_ok=True)

    async def get(self, key, dest):
        return pathlib.Path(shutil.copyfile(self.root / key, dest))

    async def put(self, key, path, _mime):
        (self.root / key).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, self.root / key)
        return key


class Core:
    def __init__(self, cancelled=False):
        self.sent, self.cancelled = [], cancelled

    async def progress_skill(self, _run, _token, percent):
        if self.cancelled:
            raise LeaseLost("cancelled")
        self.sent.append(percent)


@pytest.fixture
def store(tmp_path, monkeypatch):
    Folder.root = tmp_path / "bucket"
    (Folder.root / f"incoming/{WS}").mkdir(parents=True)
    monkeypatch.setattr(studio, "Bucket", Folder)
    return Folder.root


def speech(provider="gemini", **more):
    return env(op="speak", asset_id="v", key=f"studio/{WS}/v/voice.wav", provider=provider, text="Hello there.",
               voice="Kore", style="calm", hindi=False, paise_per_minute=270, transcribe="en", **more)


def env(**params):
    return SkillEnvelope.model_validate({
        "run_id": uuid4(), "workspace_id": WS, "skill": "studio", "capability": "media", "attempt": 1,
        "input": {"request": params["op"], "params": params}, "lease_token": uuid4(), "lease_until": datetime.now(UTC),
        "agent": {"slug": "studio", "version": 1, "timeout_seconds": 60,
                  "allowed_tools": ["storage.read", "ffmpeg.probe", "ffmpeg.render", "storage.write"]}})


async def video(path, *, size="180x320", seconds=2, codec=("-c:v", "libx264", "-pix_fmt", "yuv420p"), sound=True):
    await run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"color=c=navy:s={size}:r=30:d={seconds}",
               *(["-f", "lavfi", "-i", f"sine=440:d={seconds}", "-c:a", "aac"] if sound else []), *codec, str(path)])


async def test_ingest_describes_the_file_and_files_it_away(store, tmp_path):
    await video(tmp_path / "a.mp4")
    shutil.move(tmp_path / "a.mp4", store / f"incoming/{WS}/x")
    size = (store / f"incoming/{WS}/x").stat().st_size
    out, cost, _ = await studio.run_studio(
        env(op="ingest", asset_id="x", key=f"incoming/{WS}/x", bytes=size, transcribe=None), Core())
    assert (out["width"], out["height"], out["fps"], out["has_audio"], cost) == (180, 320, 30.0, True, 0)
    assert abs(out["duration_ms"] - 2000) < 60
    assert out["key"] == f"studio/{WS}/x/original.mp4" and (store / out["key"]).is_file()
    assert (store / out["thumb_key"]).is_file() and out["play_key"] is None
    assert len(out["peaks"]) == 50 and max(out["peaks"]) > 5
    assert not list((store / "incoming" / WS).iterdir())


async def test_the_file_that_was_checked_is_the_file_that_is_kept(store, tmp_path, monkeypatch):
    await video(tmp_path / "a.mp4")
    good, upload = (tmp_path / "a.mp4").read_bytes(), store / f"incoming/{WS}/x"
    upload.write_bytes(good)
    check = studio.probe

    async def swap(path, *limits):
        upload.write_bytes(b"#EXTM3U".ljust(len(good)))  # the upload link works for an hour
        return await check(path, *limits)

    monkeypatch.setattr(studio, "probe", swap)
    out, *_ = await studio.run_studio(env(op="ingest", asset_id="x", key=f"incoming/{WS}/x", bytes=len(good)), Core())
    assert (store / out["key"]).read_bytes() == good and not upload.exists()


async def test_a_run_that_stopped_after_filing_the_upload_can_start_again(store, tmp_path):
    await video(tmp_path / "a.mp4")
    size = shutil.copyfile(tmp_path / "a.mp4", store / f"incoming/{WS}/x").stat().st_size
    again = env(op="ingest", asset_id="x", key=f"incoming/{WS}/x", bytes=size)
    first, *_ = await studio.run_studio(again, Core())
    second, *_ = await studio.run_studio(again, Core())
    assert first["key"] == second["key"]


async def test_an_export_has_a_limited_amount_of_disk(store, tmp_path, monkeypatch):
    await video(store / f"studio-{WS}.mp4")
    key = f"studio/{WS}/x/original.mp4"
    (store / key).parent.mkdir(parents=True)
    shutil.move(store / f"studio-{WS}.mp4", store / key)
    monkeypatch.setattr(studio, "WORK_BYTES", 100_000)
    clip = {"key": key, "in": 0, "out": 2000, "audio": True}
    with pytest.raises(PermanentError) as e:
        await studio.run_studio(env(op="export", width=720, height=1280, fps=30, fit="fill", clips=[clip] * 3, ass=ASS),
                                Core())
    assert e.value.code == "export_too_large"


async def test_no_more_than_the_limit_is_read_from_a_file(tmp_path, monkeypatch):
    await video(tmp_path / "a.mp4", seconds=4)
    monkeypatch.setattr(studio, "READ", ("-t", "1"))
    _, ms = await studio.sound_peaks(tmp_path / "a.mp4")
    assert abs(ms - 1000) < 60


async def test_a_file_browsers_cannot_play_gets_an_h264_copy(store, tmp_path):
    await video(tmp_path / "a.mp4", codec=("-c:v", "libx265", "-x265-params", "log-level=error"))
    size = shutil.copyfile(tmp_path / "a.mp4", store / f"incoming/{WS}/x").stat().st_size
    out, *_ = await studio.run_studio(env(op="ingest", asset_id="x", key=f"incoming/{WS}/x", bytes=size), Core())
    copy = await probe(store / out["play_key"])
    assert {s["codec_name"] for s in copy["streams"]} == {"h264", "aac"}


async def test_files_that_are_not_videos_are_refused_for_good(store):
    (store / f"incoming/{WS}/x").write_bytes(b"<html>not a video</html>")
    with pytest.raises(PermanentError):
        await studio.run_studio(env(op="ingest", asset_id="x", key=f"incoming/{WS}/x", bytes=24), Core())
    with pytest.raises(PermanentError, match="did not finish"):
        await studio.run_studio(env(op="ingest", asset_id="x", key=f"incoming/{WS}/x", bytes=999), Core())
    # A playlist would make FFmpeg open other files, so it is refused by its format.
    inside = store / "inside.ts"
    playlist = f"#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1,\n{inside.as_posix()}\n#EXT-X-ENDLIST\n".encode()
    (store / f"incoming/{WS}/x").write_bytes(playlist)
    with pytest.raises(PermanentError) as e:
        await studio.run_studio(env(op="ingest", asset_id="x", key=f"incoming/{WS}/x", bytes=len(playlist)), Core())
    assert e.value.code == "unsupported_file"


async def test_export_matches_the_timeline_and_draws_captions_on_time(store, tmp_path, monkeypatch):
    await video(tmp_path / "a.mp4")
    await video(tmp_path / "b.mp4", size="320x180", sound=False)
    for n in "ab":
        await Folder(WS).put(f"studio/{WS}/{n}.mp4", tmp_path / f"{n}.mp4", "")
    clips = [{"key": f"studio/{WS}/a.mp4", "in": 250, "out": 1017, "audio": True},
             {"key": f"studio/{WS}/b.mp4", "in": 0, "out": 733, "audio": False},
             {"key": f"studio/{WS}/a.mp4", "in": 100, "out": 600, "audio": True}]
    monkeypatch.setattr(studio, "REPORT_EVERY", 0.05)
    core = Core()
    out, *_ = await studio.run_studio(
        env(op="export", width=720, height=1280, fps=30, fit="fill", clips=clips, ass=ASS, rev=1), core)
    info = await probe(store / out["key"])
    v, a = (next(s for s in info["streams"] if s["codec_type"] == t) for t in ("video", "audio"))
    assert (v["width"], v["height"], v["codec_name"], a["codec_name"]) == (720, 1280, "h264", "aac")
    assert int(v["nb_frames"]) == 60  # 2.0 seconds exactly: odd clip lengths do not add up to drift
    assert core.sent == sorted(core.sent) and core.sent[-1] > 20

    async def brightness(at):
        raw = await run(["ffmpeg", "-v", "error", "-i", str(store / out["key"]), "-vf",
                         f"select=eq(n\\,{at}),crop=400:200,scale=1:1,format=gray", "-frames:v", "1", "-f", "rawvideo",
                         "pipe:1"])
        return raw[0]
    # The caption is shown from 0.5 to 1.0 seconds: frame 15 is its first, frame 30 is after it.
    assert await brightness(14) < 60 < await brightness(15)
    assert await brightness(29) > 60 > await brightness(30)


async def test_cancelling_stops_the_work(store, monkeypatch):
    stopped = asyncio.Event()

    async def slow(*_):
        try:
            await asyncio.sleep(30)
        except asyncio.CancelledError:
            stopped.set()
            raise

    monkeypatch.setattr(studio, "export", slow)
    monkeypatch.setattr(studio, "REPORT_EVERY", 0.01)
    with pytest.raises(LeaseLost):
        await studio.run_studio(env(op="export"), Core(cancelled=True))
    assert stopped.is_set()


def test_a_run_can_only_touch_its_own_workspace(monkeypatch):
    for k in ("ENDPOINT", "BUCKET", "ACCESS_KEY", "SECRET_KEY"):
        monkeypatch.setenv(f"STUDIO_S3_{k}", "http://127.0.0.1:1")
    b = studio.Bucket(WS)
    assert b._check(f"studio/{WS}/a/") == f"studio/{WS}/a/"
    for key in ("studio/", f"studio/{uuid4()}/a", f"studio/{WS}/../x", "jobs/1"):
        with pytest.raises(PermanentError):
            b._check(key)


def test_clip_lengths_round_on_the_total():
    clips = [{"in": 0, "out": 110}] * 10  # 3.3 frames each
    assert sum(studio.cut_frames(clips, 30)) == 33


def test_sideways_phone_video_is_described_upright():
    info = {"format": {"duration": "3"}, "streams": [{"codec_type": "video", "width": 1920, "height": 1080,
            "avg_frame_rate": "30000/1001", "side_data_list": [{"rotation": -90}]}]}
    d = studio.describe(info)
    assert (d["width"], d["height"], d["fps"], d["has_audio"]) == (1080, 1920, 29.97, False)
    info["streams"][0] |= {"width": 20_000, "height": 20_000}
    with pytest.raises(PermanentError, match="8K"):
        studio.describe(info)


async def test_a_practice_voice_is_free_and_stored_with_its_waveform(store):
    out, cost, _ = await studio.run_studio(speech("practice"), Core())
    assert cost == 0 and "cost_minor" not in out
    assert 400 < out["duration_ms"] < 5000 and max(out["peaks"]) > 5
    assert (store / out["key"]).stat().st_size == out["bytes"]


@pytest.fixture
def google(store, tmp_path, monkeypatch):
    """A fake Google that answers with one second of sound, or with whatever `answer` is set to."""
    class Google:
        asked: list[httpx.Request] = []
        answer = None

        def reply(self, request):
            self.asked.append(request)
            if isinstance(self.answer, Exception):
                raise self.answer
            if self.answer is not None:
                return self.answer
            data = base64.b64encode((tmp_path / "s.wav").read_bytes()).decode()
            return httpx.Response(200, json={"steps": [{"type": "thought", "content": []}, {
                "type": "model_output", "content": [{"type": "audio", "mime_type": "audio/wav", "data": data}]}]})

    g = Google()
    g.asked = []
    fake = studio.GeminiTTS("test-key", transport=httpx.MockTransport(g.reply))
    monkeypatch.setattr(studio.GeminiTTS, "from_env", classmethod(lambda _: fake))
    return g


async def tone(path, seconds=1):
    await run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"sine=440:r=24000:d={seconds}", str(path)])


async def test_google_gets_the_script_and_nothing_else(store, tmp_path, google):
    await tone(tmp_path / "s.wav", 20)
    (store / f"studio/{WS}/v").mkdir(parents=True)
    (store / f"studio/{WS}/v/private.mp4").write_bytes(b"a private video")
    out, cost, _ = await studio.run_studio(speech(), Core())
    assert (out["duration_ms"], cost) == (20_000, 90)  # a third of 270 paise
    [asked] = google.asked
    assert str(asked.url) == "https://generativelanguage.googleapis.com/v1beta/interactions"
    assert json.loads(asked.content) == {
        "model": "gemini-3.8-flash-tts", "response_format": {"type": "audio"}, "store": False,
        "generation_config": {"speech_config": [{"voice": "Kore"}]},
        "input": [{"type": "user_input", "content": [{
            "type": "text", "text": "Hello there.", "annotations": [{"type": "speech_metadata", "style": "calm"}]}]}]}
    # A worker that died before reporting finds the stored voice and does not buy it again.
    again, cost, _ = await studio.run_studio(speech(), Core())
    assert (again, cost, len(google.asked)) == (out, 90, 1)


@pytest.mark.parametrize("answer", [httpx.ReadTimeout("slow"), httpx.RemoteProtocolError("cut"),
                                    httpx.Response(200, json={"steps": []}), httpx.Response(200, text="?")])
async def test_an_unclear_answer_counts_as_paid_and_is_never_sent_again(google, answer):
    google.answer = answer
    for _ in range(2):
        with pytest.raises(PermanentError) as e:
            await studio.run_studio(speech(), Core())
        assert e.value.code == "maybe_billed"
    assert len(google.asked) == 1


@pytest.mark.parametrize(("answer", "error"), [
    (httpx.ConnectError("down"), TransientError), (httpx.Response(429), TransientError),
    (httpx.Response(503), TransientError), (httpx.Response(400, text="secret detail"), PermanentError),
    (httpx.Response(403), PermanentError)])
async def test_a_refusal_is_free_and_can_be_tried_again(google, tmp_path, answer, error):
    google.answer = answer
    with pytest.raises(error) as e:
        await studio.run_studio(speech(), Core())
    assert e.value.code != "maybe_billed" and "secret" not in str(e.value)
    google.answer = None
    await tone(tmp_path / "s.wav")
    _, cost, _ = await studio.run_studio(speech(), Core())
    assert cost == 5 and len(google.asked) == 2


async def test_without_a_key_nothing_is_sent_or_marked(store):
    with pytest.raises(PermanentError, match="GEMINI_API_KEY"):
        await studio.run_studio(speech(), Core())
    assert not (store / f"studio/{WS}/v").exists()


@pytest.mark.parametrize(("seconds", "keep"), [(1, 0), (4, 0), (1, 100)])
async def test_an_export_mixes_the_voice_and_keeps_the_videos_length(store, tmp_path, seconds, keep):
    await video(tmp_path / "a.mp4")  # two seconds of a 440 Hz tone
    await run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"sine=2000:r=24000:d={seconds}",
               str(tmp_path / "v.wav")])
    await Folder(WS).put(f"studio/{WS}/a.mp4", tmp_path / "a.mp4", "")
    await Folder(WS).put(f"studio/{WS}/v.wav", tmp_path / "v.wav", "")
    out, *_ = await studio.run_studio(
        env(op="export", width=720, height=1280, fps=30, fit="fill", ass=ASS, rev=1,
            clips=[{"key": f"studio/{WS}/a.mp4", "in": 0, "out": 2000, "audio": True}],
            voice={"key": f"studio/{WS}/v.wav", "keep": keep}), Core())
    assert abs(out["duration_ms"] - 2000) < 60

    async def loud(hz, start):
        raw = await run(["ffmpeg", "-v", "error", "-ss", str(start), "-t", "0.5", "-i", str(store / out["key"]),
                         "-af", f"bandpass=f={hz}:width_type=h:w=100", "-ac", "1", "-ar", "8000", "-f", "s16le",
                         "pipe:1"])
        return max(studio.peaks(raw, 4)[1:])
    assert await loud(2000, 0.2) > 5
    assert (await loud(2000, 1.4) > 5) == (seconds > 2)
    assert (await loud(440, 0.2) > 5) == (keep > 0)
