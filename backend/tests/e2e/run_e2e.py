#!/usr/bin/env python3
"""End-to-end test against the running Compose stack (mock providers only).

Scenarios:
  1. Job runs every stage; ai-worker is SIGKILLed mid-task and restarted; the
     expired lease is reclaimed and the job still reaches AWAITING_APPROVAL.
     Then it's approved with the exact version + artifact hash.
  2. core-api restart mid-job: persisted state survives, job finishes.
  3. Simulated transient failure is retried automatically.
  4. Simulated permanent failure -> FAILED -> manual retry resumes that stage only.
  5. Cancel mid-run stops the pipeline.
  6. Web proxy serves the UI and the public API, but not /internal.
  10. Viral intelligence: a mock source is collected across an ingest-worker
      SIGKILL, scored on the Radar, saved as an idea, written from evidence and
      made into a video job. Set RADAR_INTERVAL_SECONDS=20 for a fast run.

Usage: python3 backend/tests/e2e/run_e2e.py   (stdlib only; needs docker compose + .env)
Nothing is published anywhere; all outputs are labelled mock.
"""

from __future__ import annotations

import json
import os
import pathlib
import subprocess
import sys
import time
import urllib.error
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parents[3]
API = os.environ.get("E2E_API", "http://127.0.0.1:8080")
WEB = os.environ.get("E2E_WEB", "http://127.0.0.1:8088")


def env_file() -> dict[str, str]:
    out = {}
    for line in (ROOT / ".env").read_text().splitlines():
        if "=" in line and not line.lstrip().startswith("#"):
            k, v = line.split("=", 1)
            out[k.strip()] = v.strip()
    return out


ENV = env_file()
TOKEN = ENV["DEV_API_TOKEN"]
RESULTS: list[tuple[str, bool, str]] = []


def http(method: str, url: str, body: dict | None = None, token: str | None = TOKEN) -> tuple[int, dict | str]:
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(url, data=data, method=method)
    req.add_header("content-type", "application/json")
    if token:
        req.add_header("authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(req, timeout=10) as r:
            raw = r.read().decode()
            status = r.status
    except urllib.error.HTTPError as e:
        raw = e.read().decode()
        status = e.code
    try:
        return status, json.loads(raw) if raw else {}
    except json.JSONDecodeError:
        return status, raw


def compose(*args: str) -> None:
    subprocess.run(["docker", "compose", *args], cwd=ROOT, check=True, capture_output=True)


def wait_healthy(service: str, timeout: float = 90) -> None:
    deadline = time.time() + timeout
    while time.time() < deadline:
        out = subprocess.run(["docker", "compose", "ps", "--format", "json", service], cwd=ROOT,
                             capture_output=True, text=True).stdout
        if '"Health":"healthy"' in out.replace(" ", ""):
            return
        time.sleep(1)
    raise AssertionError(f"{service} not healthy after {timeout}s")


def job(jid: str) -> dict:
    s, b = http("GET", f"{API}/api/v1/jobs/{jid}")
    assert s == 200, (s, b)
    return b  # type: ignore[return-value]


def wait_for(jid: str, pred, what: str, timeout: float = 120) -> dict:
    deadline = time.time() + timeout
    last = None
    while time.time() < deadline:
        last = job(jid)
        if pred(last):
            return last
        time.sleep(0.5)
    raise AssertionError(f"timed out waiting for {what}; last status={last and last['status']}")


def brand_id() -> str:
    s, me = http("GET", f"{API}/api/v1/me")
    assert s == 200, me
    return me["brands"][0]["id"]  # type: ignore[index]


def create(topic: str, target_seconds: int = 45, **extra) -> str:
    body = {"brand_id": brand_id(), "topic": topic, "format": "short", "language": "en",
            "target_seconds": target_seconds, "platforms": ["youtube", "instagram"], "budget_minor": 1000, **extra}
    s, b = http("POST", f"{API}/api/v1/jobs", body)
    assert s == 202, (s, b)
    return b["job_id"]  # type: ignore[index]


def events(jid: str) -> list[str]:
    out = subprocess.run(
        ["docker", "compose", "exec", "-T", "postgres", "psql", "-U", "contentos", "-d", "contentos", "-tAc",
         f"SELECT event_type FROM job_events WHERE job_id='{jid}' ORDER BY id"],
        cwd=ROOT, capture_output=True, text=True, check=True).stdout
    return [line for line in out.splitlines() if line]


def scenario(name):
    def deco(fn):
        def run():
            t0 = time.time()
            try:
                detail = fn() or ""
                RESULTS.append((name, True, f"{time.time() - t0:.1f}s {detail}"))
                print(f"PASS {name} ({time.time() - t0:.1f}s) {detail}", flush=True)
            except Exception as e:  # noqa: BLE001
                RESULTS.append((name, False, repr(e)))
                print(f"FAIL {name}: {e!r}", flush=True)
        return run
    return deco


def done(j: dict) -> bool:
    return j["status"] == "AWAITING_APPROVAL"


@scenario("worker SIGKILL mid-task -> lease reclaimed -> job completes -> hash-bound approval")
def s1():
    jid = create("E2E: automate competitor research")
    running = wait_for(jid, lambda j: any(t["status"] == "running" and t["capability"] == "ai"
                                          and t["stage"] in ("script", "storyboard") for t in j["tasks"]),
                       "an ai task to be running")
    killed_stage = next(t["stage"] for t in running["tasks"] if t["status"] == "running")
    compose("kill", "-s", "SIGKILL", "ai-worker")
    time.sleep(3)
    frozen = job(jid)
    assert frozen["status"] != "AWAITING_APPROVAL", "pipeline advanced with no ai worker alive"
    compose("start", "ai-worker")
    final = wait_for(jid, done, "AWAITING_APPROVAL after worker restart", timeout=150)
    t = next(t for t in final["tasks"] if t["stage"] == killed_stage)
    assert t["attempt"] >= 2, f"expected reclaimed task to have attempt>=2, got {t['attempt']}"
    evs = events(jid)
    assert "task.lease_expired" in evs, evs
    assert all(t["status"] == "succeeded" for t in final["tasks"]) and len(final["tasks"]) == 6
    assert all(t["output"]["mock"] is True for t in final["tasks"])
    assert final["artifact_hash"] and len(final["artifact_hash"]) == 64

    s, b = http("POST", f"{API}/api/v1/jobs/{jid}/approve", {"version": 1, "artifact_hash": "0" * 64})
    assert s == 409 and b["error"]["code"] == "artifact_mismatch", (s, b)
    s, b = http("POST", f"{API}/api/v1/jobs/{jid}/approve",
                {"version": final["version"], "artifact_hash": final["artifact_hash"]})
    assert s == 200 and b["status"] == "APPROVED", (s, b)
    return f"killed during '{killed_stage}', reclaimed at attempt {t['attempt']}"


@scenario("core-api restart mid-job -> persisted state survives")
def s2():
    jid = create("E2E: core restart survival")
    wait_for(jid, lambda j: j["status"] in ("SCRIPT", "STORYBOARD"), "job to reach SCRIPT")
    compose("restart", "core-api")
    wait_healthy("core-api")
    final = wait_for(jid, done, "AWAITING_APPROVAL after core-api restart", timeout=150)
    return f"{len(final['tasks'])} stages done"


@scenario("transient failure is retried automatically")
def s3():
    jid = create("E2E: transient retry", simulate={"fail_stage": "storyboard", "fail_times": 1})
    final = wait_for(jid, done, "AWAITING_APPROVAL despite transient failure")
    t = next(t for t in final["tasks"] if t["stage"] == "storyboard")
    assert t["attempt"] == 2, t
    assert "task.retry_scheduled" in events(jid)


@scenario("permanent failure -> FAILED -> retry resumes failed stage only")
def s4():
    jid = create("E2E: permanent failure", simulate={"fail_stage": "render", "fail_times": 1, "permanent": True})
    failed = wait_for(jid, lambda j: j["status"] == "FAILED", "FAILED")
    r = next(t for t in failed["tasks"] if t["stage"] == "render")
    assert r["attempt"] == 1 and r["error"]["retryable"] is False, r
    before = {t["stage"]: t["attempt"] for t in failed["tasks"]}
    s, b = http("POST", f"{API}/api/v1/jobs/{jid}/retry")
    assert s == 200 and b["status"] == "RENDER", (s, b)
    final = wait_for(jid, done, "AWAITING_APPROVAL after retry")
    after = {t["stage"]: t["attempt"] for t in final["tasks"]}
    for st in ("research", "script", "storyboard", "assets"):
        assert after[st] == before[st], f"{st} was re-run"
    assert after["render"] == 2


@scenario("cancel mid-run stops the pipeline and releases budget")
def s5():
    jid = create("E2E: cancel")
    wait_for(jid, lambda j: j["status"] in ("SCRIPT", "STORYBOARD"), "job running")
    s, b = http("POST", f"{API}/api/v1/jobs/{jid}/cancel")
    assert s == 200 and b["status"] == "CANCELLED", (s, b)
    time.sleep(6)
    j = job(jid)
    assert j["status"] == "CANCELLED"
    assert not any(t["status"] in ("queued", "running") for t in j["tasks"])
    assert j["costs"]["reserved_minor"] == 0, j["costs"]
    s, b = http("POST", f"{API}/api/v1/jobs/{jid}/cancel")
    assert s == 409


@scenario("web proxy: UI + public API served, /internal not exposed, auth enforced")
def s6():
    with urllib.request.urlopen(f"{WEB}/jobs", timeout=5) as r:
        assert r.status == 200 and '<div id="root">' in r.read().decode()
    s, _ = http("GET", f"{WEB}/api/v1/me")
    assert s == 200
    s, _ = http("GET", f"{WEB}/api/v1/me", token=None)
    assert s == 401
    s, _ = http("POST", f"{WEB}/internal/tasks/claim", {"worker_id": "x", "capabilities": ["ai"]},
                token=ENV["INTERNAL_WORKER_TOKEN"])
    assert s in (404, 405), f"/internal reachable through web proxy: {s}"
    s, _ = http("POST", f"{API}/internal/tasks/claim", {"worker_id": "x", "capabilities": ["ai"]})
    assert s == 401, "user token accepted on internal endpoint"


@scenario("Week 3: evidence-backed, versioned, brand-aware script")
def s7():
    jid = create("E2E: automate weekly ad reporting", target_seconds=30)
    final = wait_for(jid, done, "AWAITING_APPROVAL")
    out = {t["stage"]: t["output"] for t in final["tasks"]}
    sources = {s["source_id"]: s for s in out["research"]["sources"]}
    claims = {c["claim_id"]: c for c in out["research"]["claims"]}
    assert claims, "research produced no claims"
    for c in claims.values():
        assert c["quote"] in sources[c["source_id"]]["excerpt"], f"quote not verbatim: {c}"
    for line in out["script"]["body"]:
        assert line["claim_ids"] and set(line["claim_ids"]) <= set(claims), line
    assert set(out["script"]["citations"]) <= set(sources)
    assert out["script"]["estimated_seconds"] <= 30 * 1.4
    lines = [out["script"]["hook"], *[b["text"] for b in out["script"]["body"]], out["script"]["example"],
             out["script"]["cta"]]
    assert [s["narration"] for s in out["storyboard"]["scenes"]] == lines
    for st in ("research", "script", "storyboard"):
        p = out[st]["provenance"]
        # Prompts are versioned (script is at v3); any released version is fine here.
        assert p["prompt_id"] == st and p["prompt_version"] >= 1 and len(p["prompt_sha256"]) == 64, p
        assert p["provider"] == "mock" and p["mock"] is True
    assert all(s["synthetic"] for s in sources.values()), "mock evidence must be labelled synthetic"
    return f"{len(claims)} claims, {len(lines)} lines, ~{out['script']['estimated_seconds']}s"


S3_VERIFY = r"""
import hashlib, json, sys
from media_worker.storage import S3Store
s = S3Store.from_env()
out = []
for line in sys.stdin.read().split():
    body = s._s3.get_object(Bucket=s.bucket, Key=line)["Body"].read()
    out.append([line, "sha256:" + hashlib.sha256(body).hexdigest(), len(body)])
print(json.dumps(out))
"""


@scenario("Week 4: scene assets in object storage + per-provider usage ledger")
def s8():
    jid = create("E2E: automate weekly ad reporting assets", target_seconds=30)
    final = wait_for(jid, done, "AWAITING_APPROVAL")
    scenes = next(t for t in final["tasks"] if t["stage"] == "storyboard")["output"]["scenes"]
    assets = [a for a in final["assets"] if a["kind"] in ("audio", "image")]
    assert len(assets) == 2 * len(scenes), (len(assets), len(scenes))
    audio = [a for a in assets if a["kind"] == "audio"]
    assert all(a["duration_seconds"] and a["duration_seconds"] > 0.3 for a in audio)
    assert all(a["object_key"].startswith(f"jobs/{jid}/") for a in assets)
    keys = "\n".join(a["object_key"] for a in assets)
    res = subprocess.run(["docker", "compose", "exec", "-T", "media-worker", "python", "-c", S3_VERIFY], cwd=ROOT,
                         input=keys, capture_output=True, text=True, check=True)
    stored = {k: (c, n) for k, c, n in json.loads(res.stdout)}
    for a in assets:
        assert stored[a["object_key"]] == (a["checksum"], a["bytes"]), f"S3 object mismatch for {a['object_key']}"
    assets_out = next(t for t in final["tasks"] if t["stage"] == "assets")["output"]
    total = assets_out["voice"]["duration_seconds"]
    assert abs(total - sum(a["duration_seconds"] for a in audio)) < 0.05
    rows = subprocess.run(
        ["docker", "compose", "exec", "-T", "postgres", "psql", "-U", "contentos", "-d", "contentos", "-tAc",
         "SELECT l.provider FROM usage_ledger l JOIN tasks t ON t.id=l.task_id "
         f"WHERE t.job_id='{jid}' AND t.stage='assets' AND l.kind='actual' ORDER BY 1"],
        cwd=ROOT, capture_output=True, text=True, check=True).stdout.split()
    assert "local-espeak" in rows and "programmatic-visuals" in rows, rows
    return f"{len(assets)} objects verified in S3, narration {total:.1f}s measured, ledger={rows}"


@scenario("Week 5: reviewable 30–60s vertical video via signed preview URL")
def s9():
    import hashlib
    import tempfile
    jid = create("E2E: automate competitor research video", target_seconds=45)
    final = wait_for(jid, done, "AWAITING_APPROVAL")
    qc = next(t for t in final["tasks"] if t["stage"] == "qc")["output"]
    assert qc["passed"] is True and "evidence" in qc["checks"], qc
    video = next(a for a in final["assets"] if a["kind"] == "video")
    assert {a["kind"] for a in final["assets"]} >= {"video", "captions", "thumbnail"}
    s, link = http("GET", f"{API}/api/v1/jobs/{jid}/assets/{video['id']}/url")
    assert s == 200, link
    with urllib.request.urlopen(link["url"], timeout=30) as r:
        body = r.read()
    assert "sha256:" + hashlib.sha256(body).hexdigest() == video["checksum"], "preview bytes != stored checksum"
    with tempfile.NamedTemporaryFile(suffix=".mp4") as f:
        f.write(body)
        f.flush()
        info = json.loads(subprocess.run(["ffprobe", "-v", "error", "-print_format", "json", "-show_format",
                                          "-show_streams", f.name], capture_output=True, text=True,
                                         check=True).stdout)
    v = next(x for x in info["streams"] if x["codec_type"] == "video")
    a = next(x for x in info["streams"] if x["codec_type"] == "audio")
    dur = float(info["format"]["duration"])
    assert (v["width"], v["height"], v["codec_name"], v["pix_fmt"], a["codec_name"]) == \
        (1080, 1920, "h264", "yuv420p", "aac"), (v, a)
    assert 30 <= dur <= 60, f"duration {dur:.1f}s outside 30–60s"
    tampered = link["url"][:-4] + ("0000" if not link["url"].endswith("0000") else "1111")
    for bad in (tampered, link["url"].split("?")[0]):
        try:
            urllib.request.urlopen(bad, timeout=10)
            raise AssertionError(f"unsigned/tampered URL was accepted: {bad[:60]}")
        except urllib.error.HTTPError as e:
            assert e.code == 403, e.code
    s, _ = http("GET", f"{API}/api/v1/jobs/{jid}/assets/{video['id']}/url", token=None)
    assert s == 401
    return f"{dur:.1f}s {v['width']}x{v['height']} h264/aac, {len(body) // 1024} KB, QC passed"


@scenario("VI: ingest across ingest-worker SIGKILL -> Radar -> idea -> job")
def s10():
    brand = brand_id()
    key = f"e2e radar {int(time.time())}"
    s, src = http("POST", f"{API}/api/v1/sources", {"brand_id": brand, "connector": "mock", "source_type": "search",
                                                     "source_key": key, "display_name": "E2E mock source"})
    assert s == 201, (s, src)
    sid = src["id"]  # type: ignore[index]
    s, b = http("PATCH", f"{API}/api/v1/sources/{sid}", {"enabled": True, "permitted_use": "synthetic e2e data"})
    assert s == 200, (s, b)
    s, b = http("POST", f"{API}/api/v1/sources/{sid}/run")
    assert s == 200, (s, b)
    compose("kill", "-s", "SIGKILL", "ingest-worker")
    compose("up", "-d", "ingest-worker")
    wait_healthy("ingest-worker")
    deadline = time.time() + 180
    runs: list = []
    while time.time() < deadline:
        _, r = http("GET", f"{API}/api/v1/ingestion/runs?source_id={sid}")
        runs = r["items"]  # type: ignore[index]
        if any(x["status"] == "succeeded" and x["kind"] == "collect" for x in runs):
            break
        time.sleep(3)
    else:
        raise AssertionError(f"no succeeded collect run after restart: {runs}")
    saved = sum(x["saved"] + x["deduplicated"] for x in runs if x["status"] == "succeeded")
    deadline = time.time() + 720  # labels and scores land on the next radar ticks
    opps: list = []
    while time.time() < deadline:
        _, r = http("GET", f"{API}/api/v1/radar?brand_id={brand}&measured_only=true")
        opps = [o for o in r["items"] if o["status"] == "new"]  # type: ignore[index]
        if opps:
            break
        time.sleep(10)
    else:
        raise AssertionError("no measured opportunity on the Radar")
    top = opps[0]
    assert top["synthetic"] is True and top["scoring_version"] == "opp-v1", top
    s, idea = http("POST", f"{API}/api/v1/ideas", {"topic_id": top["id"], "platform": "youtube"})
    assert s == 201, (s, idea)
    iid = idea["id"]  # type: ignore[index]
    s, b = http("POST", f"{API}/api/v1/ideas/{iid}/generate")
    assert s == 202, (s, b)
    deadline = time.time() + 120
    while time.time() < deadline:
        _, idea = http("GET", f"{API}/api/v1/ideas/{iid}")
        if idea["status"] != "generating":  # type: ignore[index]
            break
        time.sleep(2)
    assert idea["status"] == "scripted" and idea["script"], idea  # type: ignore[index]
    s, made = http("POST", f"{API}/api/v1/ideas/{iid}/job", {})
    assert s == 201, (s, made)
    final = wait_for(made["job_id"], done, "AWAITING_APPROVAL from a Radar idea", timeout=180)  # type: ignore[index]
    _, t = http("GET", f"{API}/api/v1/radar/{top['id']}")
    assert t["opportunity"]["status"] == "used", t["opportunity"]["status"]  # type: ignore[index]
    return f"{saved} items, top '{top['title']}' score {round(top['opportunity_score'])}, job {final['id'][:8]}"


def main() -> int:
    for svc in ("postgres", "s3", "core-api", "ai-worker", "media-worker", "ingest-worker", "web"):
        wait_healthy(svc)
    print("all 7 services healthy", flush=True)
    order = {"s6": s6, "s7": s7, "s8": s8, "s9": s9, "s3": s3, "s4": s4, "s5": s5, "s1": s1, "s2": s2, "s10": s10}
    only = [n for n in os.environ.get("E2E_ONLY", "").split(",") if n]  # e.g. E2E_ONLY=s10
    for s in (order[n] for n in (only or order)):
        s()
    for svc in ("core-api", "ai-worker", "media-worker"):
        wait_healthy(svc)
    passed = sum(ok for _, ok, _ in RESULTS)
    print(f"\n{passed}/{len(RESULTS)} e2e scenarios passed")
    return 0 if passed == len(RESULTS) else 1


if __name__ == "__main__":
    sys.exit(main())
