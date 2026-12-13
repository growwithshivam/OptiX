# Opti X (AI Content OS)

Owned, automated faceless-video production platform. Spec: [AI_Content_OS_Implementation.md](AI_Content_OS_Implementation.md)
(authoritative), with the later AaaS/RaaS layer in [AI_Content_OS_AaaS_RaaS_Upgrade.md](AI_Content_OS_AaaS_RaaS_Upgrade.md).

**Status:** works in practice mode. Start with the [project readme](docs/project/README.md), which links every document.
Open items are in [Task.md](Task.md).

## Layout

| Path | What |
|---|---|
| `frontend` | Everything people see: landing page, sign-in and the app (React, Vite, Tailwind) |
| `backend/services/core-api` | Rust/Axum API. Owns auth, job state machine, Postgres lease queue, budget ledger, SSE |
| `backend/services/ai-worker` | Python worker: research, script, storyboard, text agents |
| `backend/services/media-worker` | Python worker: voice, visuals, render, quality check, Creator Studios |
| `backend/services/ingest-worker` | Python worker: collects posts for Sources and Trend Radar |
| `backend/packages/worker-sdk` | Shared Python runtime: claim/heartbeat/complete/fail loop, contracts, deterministic mocks |
| `backend/packages/contracts` | OpenAPI + JSON Schema (TS types are generated from it) |
| `backend/prompts` | Versioned prompts. A released one is never edited |
| `backend/neon` | Neon settings and the hourly upload clean-up |
| `backend/database/migrations` | SQL migrations (applied by core-api on startup) |
| `backend/tests/e2e` | Stack-level end-to-end test |
| `infrastructure/` | Dockerfiles, nginx config |
| `scripts/` | Start, stop, check, release, backup |
| `docs/` | `project` (how it works today), `pending` (open plans), `archive` (finished) |
| `editor`, `Opti Brain`, `assets`, `skills` | Material beside the code, mostly kept out of git |

## Run locally

On this Windows PC, without Docker: `scripts\dev-native.ps1 start`, `stop` or `status` ([setup](docs/project/SETUP.md)).
`scripts\check.ps1` runs every check. `scripts\release.ps1 deploy` runs the checks, makes a backup, builds and restarts.

With Docker (not used on this PC, and not tried since the folders moved):

Prereqs: Docker with Compose. (Rust/Node/Python toolchains are optional; everything builds in containers.)

```bash
./scripts/dev-env.sh            # writes .env with random dev secrets (never commit it)
docker compose up -d --build --wait
open http://localhost:8088      # sign in, or create an account (needs NEON_AUTH_BASE_URL and AUTH_DATABASE_URL in .env)
```

Services: web `127.0.0.1:8088`, core-api `127.0.0.1:8080`, Postgres `127.0.0.1:55432`, S3 (SeaweedFS) `127.0.0.1:8333`.
Stop with `docker compose down` (add `-v` to wipe data).

Create a job from the CLI:

```bash
TOKEN=$(grep ^DEV_API_TOKEN .env | cut -d= -f2)
BRAND=$(curl -s -H "Authorization: Bearer $TOKEN" localhost:8080/api/v1/me | python3 -c 'import sys,json;print(json.load(sys.stdin)["brands"][0]["id"])')
curl -s -X POST localhost:8080/api/v1/jobs -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  -d "{\"brand_id\":\"$BRAND\",\"topic\":\"Automate competitor research\",\"format\":\"short\",\"language\":\"en\",\"target_seconds\":45,\"platforms\":[\"youtube\"]}"
```

Swipe file (slice R1): open **Swipe file** in the UI, paste a reel's transcript (the link is stored, never fetched), then **Remix** to create a job whose script follows the reel's structure in new words. API: `POST/GET /api/v1/references`, `GET /api/v1/references/{id}`, and `reference_id` on `POST /api/v1/jobs`.

## Tests

```bash
# Rust: fmt, clippy, unit + Postgres integration tests (needs a disposable DB; it is TRUNCATEd)
docker network create contentos-test; docker run -d --name contentos-testdb --network contentos-test \
  -e POSTGRES_PASSWORD=test -e POSTGRES_DB=contentos_test postgres:17-alpine
docker run --rm --network contentos-test -v "$PWD":/src -w /src/backend/services/core-api \
  -e TEST_DATABASE_URL=postgres://postgres:test@contentos-testdb/contentos_test rust:1-bookworm \
  bash -c "rustup component add clippy rustfmt && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test -- --test-threads=1"

# Python: ruff + pytest
docker run --rm -v "$PWD":/src -w /src python:3.12-slim bash -c \
  "pip install -r backend/packages/worker-sdk/requirements-dev.lock && pip install --no-deps -e backend/packages/worker-sdk && ruff check --config backend/pyproject.toml backend \
   && python -m pytest -q backend/packages/worker-sdk/tests \
   && PYTHONPATH=backend/services/ai-worker python -m pytest -q backend/services/ai-worker/tests"

# Media tests need espeak-ng + ffmpeg: run them in the media image
docker compose build media-worker && docker run --rm --user 0 -v "$PWD":/src -w /src --entrypoint bash contentos-media-worker -c \
  "pip install pytest pytest-asyncio && PYTHONPATH=backend/services/media-worker python -m pytest -q backend/services/media-worker/tests"

# Web
cd frontend && npm ci && npm run typecheck && npm run lint && npm test && npm run build

# End-to-end (stack must be up; kills/restarts containers)
python3 backend/tests/e2e/run_e2e.py
```

Regenerate TS API types after editing `backend/packages/contracts/openapi.yaml`: `cd frontend && npm run gen:api`.

## Safety defaults

- `MOCK_PROVIDERS=true` is the only supported mode; workers refuse to start otherwise.
- No provider keys are needed. Publishing works against a practice channel only; live channels are refused.
- Spending stops at `MONTHLY_BUDGET_INR` for each workspace and `SERVER_MONTHLY_BUDGET_INR` for all of them together.
- `/internal/*` is not proxied by the web server and requires `INTERNAL_WORKER_TOKEN`.
- `DEV_API_TOKEN` seeds a dev workspace; leave it empty outside local dev.

## Trend Radar, Ideas and Sources (ADRs 0014–0016)

In the UI: **Sources** → add "Sample data" with a niche → **Turn on** (owner only; mock sources carry their terms note).
The `ingest-worker` collects every ~30 s; every 5 minutes core-api queues topic labelling and rescores. Then open
**Trend Radar** (Opportunities / Outliers / Discover), **Write a brief**, **Save as idea**, **Write from evidence**,
**Make the video**. Everything from the mock connector is labelled synthetic.

API: `/api/v1/sources`, `/api/v1/sources/{id}/run`, `/api/v1/ingestion/runs`, `/api/v1/radar`, `/api/v1/radar/{id}`,
`POST /api/v1/radar/{id}/brief`, `/api/v1/outliers`, `/api/v1/content/{id}`, `/api/v1/clusters`,
`POST /api/v1/discovery/search`, `/api/v1/ideas` (+ `/{id}`, `/{id}/generate`, `/{id}/job`), `/api/v1/analysis-runs/{id}`.
ADR 0017 adds `/api/v1/ingestion/health`, `/api/v1/content/{id}/report`, `/api/v1/clusters/{id}`,
`/api/v1/radar/{id}/plan`, `/api/v1/radar/{id}/report`, `/api/v1/radar/backtest?days=21&horizon_days=7`,
`/api/v1/external-creators`, `/api/v1/alerts` and `/api/v1/alert-rules`. In the UI: **Alerts & Watchlist**,
Radar **Topic Explorer**, outlier sparklines and item pages with a cached analysis.

Fast local loop: `RADAR_INTERVAL_SECONDS=20 docker compose up -d core-api`, then
`E2E_ONLY=s10 python3 backend/tests/e2e/run_e2e.py` (ingest across an ingest-worker SIGKILL → Radar → idea → job).
What is built and what still needs keys: [Task.md](Task.md).

Live YouTube, web and vidIQ collection are **not verified** and stay off unless `INGEST_LIVE_CONNECTORS` names them
(`youtube_data,web,vidiq`) and their keys are set (see `docs/ops/live-provider-readiness.md`). Rust test file: `tests/viral.rs`; Python:
`backend/services/ingest-worker/tests`, `backend/services/ai-worker/tests/test_radar.py`.

## Skill agents, Creator Editor and Opti Brain (ADR 0012)

- **Skill agents.** The 13 Instagram skills and 14 YouTube skills in `skills/` are converted into versioned prompts (`backend/prompts/skill-<slug>/v1.prompt`) by `python scripts/convert_skills.py`. Each is a registry agent; a run goes through the `skill_runs` queue and the ai-worker. Dashboard: **Skill agents**. After changing a skill source, convert again with `--version 2` (released prompts are never edited) and pin the new version on the agent.
- **Creator Editor.** The Qeviora Creator Editor stays in `Editor/` (`EDITOR_HOME`). Tony, a media agent, runs its scripts: scan, transcribe, render, audit, QC, thumbnails, promote, tracker. Editor Guard checks every run first: a render needs the change, its reason and who asked; a promotion needs a passed QC and an owner. Dashboard: **Creator editor**. The Editor needs its own Python with its packages (`EDITOR_PYTHON`, default `python`); see `Editor/README.md`.
- **Opti Brain.** `QEVIORA_BRAIN` points at the Brain folder. Agents read only `vault/Creators/<Creator>/README.md` and `LOG.md`.
- `Editor/creators`, `Editor/ref videos`, `Editor/outputs`, `Editor/fonts` and `Opti Brain/` are in `.gitignore` and must stay out of git.
- Until an AI provider is connected the text agents return labelled mock output. Editor operations other than `scan` have only been run against stub scripts in tests.
